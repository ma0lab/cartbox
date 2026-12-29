//! 操作の記録。同じ操作を、あとでもう一度動かして、起きたことを調べるために使う。
//!
//! 1行に1つの JSON を書く。最初の行は [`Header`]、続きは [`Line`]。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use cartbox_core_api::{Button, Buttons, Clock, Core, Input, MAX_PADS, Pad, PadKind, Stick, Tilt};
use cartbox_text::text;
use serde::{Deserialize, Serialize};

use crate::sets::GameFiles;
use crate::writer::Writer;
use crate::{labels, systems};

/// 記録の形の番号。形を変えたら、増やす。
const VERSION: u32 = 1;
/// 1つのファイルの大きさの上限。
const MAX_SIZE: usize = 20 << 20;

const BUTTONS: [Button; 16] = [
    Button::Up,
    Button::Down,
    Button::Left,
    Button::Right,
    Button::South,
    Button::East,
    Button::West,
    Button::North,
    Button::L1,
    Button::R1,
    Button::L2,
    Button::R2,
    Button::L3,
    Button::R3,
    Button::Start,
    Button::Select,
];
/// [`Line::Input`] の、コントローラーの前に並ぶ数と、1つのコントローラーの数。
const COMMON: usize = 5;
const PER_PAD: usize = 6;

/// 始めたときの状態。
#[derive(Debug, Serialize, Deserialize)]
struct Header {
    version: u32,
    app: String,
    game: PathBuf,
    /// 組の、2枚目からのディスク。
    others: Vec<PathBuf>,
    inserted: usize,
    /// 始めたときのセーブ。IDと、16進数の中身。
    saves: Vec<(String, String)>,
}

/// 始めてからのこと。最初の数は、それまでに進めたフレームの数。
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Line {
    /// 入力が変わった。
    Input(Vec<i64>),
    /// 画面の中身を確かめる値。
    Screen(u64, u32),
    Disc(u64, usize),
}

pub struct Recorder {
    writer: Writer,
    written: usize,
    last: Option<Input>,
}

impl Recorder {
    pub fn new(path: &Path, files: &GameFiles, core: &dyn Core) -> io::Result<Self> {
        let saves = core.saves().into_iter().filter_map(|save| {
            let data = core.save(save.id)?;
            Some((save.id.to_owned(), to_hex(data)))
        });
        let header = Header {
            version: VERSION,
            app: env!("CARGO_PKG_VERSION").to_owned(),
            game: files.first().to_owned(),
            others: files.others().to_vec(),
            inserted: files.inserted(),
            saves: saves.collect(),
        };
        let mut recorder = Self {
            writer: Writer::create(path)?,
            written: 0,
            last: None,
        };
        recorder.put(&header)?;
        Ok(recorder)
    }

    /// これから進めるフレームの入力。変わったときだけ書く。
    pub fn input(&mut self, frames: u64, input: &Input) -> io::Result<()> {
        if self.last.replace(*input) == Some(*input) {
            return Ok(());
        }
        self.put(&Line::Input(to_numbers(frames, input)))
    }

    pub fn disc(&mut self, frames: u64, index: usize) -> io::Result<()> {
        self.put(&Line::Disc(frames, index))
    }

    /// 画面の中身を確かめる値。
    pub fn screen(&mut self, frames: u64, checksum: u32) -> io::Result<()> {
        self.put(&Line::Screen(frames, checksum))
    }

    fn put(&mut self, line: &impl Serialize) -> io::Result<()> {
        let mut text = serde_json::to_vec(line)?;
        text.push(b'\n');
        self.written += text.len();
        if self.written > MAX_SIZE {
            return Err(io::Error::other(text!("replay.too_big")));
        }
        self.writer.write(text)
    }
}

/// 1秒ほどのフレームの数。画面の中身を確かめる間隔にする。
pub fn second(core: &dyn Core) -> u64 {
    core.frame_rate().round().max(1.0) as u64
}

/// 画面の中身を確かめる値。
pub fn checksum(core: &dyn Core) -> u32 {
    crc32fast::hash(core.frame().pixels)
}

fn to_hex(data: &[u8]) -> String {
    data.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let pairs = text.as_bytes().chunks(2);
    let byte = |pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok();
    pairs.map(byte).collect()
}

fn to_numbers(frames: u64, input: &Input) -> Vec<i64> {
    let mut numbers = vec![
        frames as i64,
        input.clock.unix_seconds,
        input.clock.utc_offset_seconds.into(),
        input.tilt.x.into(),
        input.tilt.y.into(),
    ];
    let used = input.pads.iter().rposition(|pad| *pad != Pad::default());
    for pad in &input.pads[..used.map_or(0, |last| last + 1)] {
        numbers.extend([
            pad.kind as i64,
            pad.buttons.bits(&BUTTONS).into(),
            pad.left.x.into(),
            pad.left.y.into(),
            pad.right.x.into(),
            pad.right.y.into(),
        ]);
    }
    numbers
}

/// フレームの数と入力。形が違えば `None`。
fn from_numbers(numbers: &[i64]) -> Option<(u64, Input)> {
    let (common, pads) = numbers.split_at_checked(COMMON)?;
    let small = |number: i64| i16::try_from(number).ok();
    let mut input = Input {
        tilt: Tilt {
            x: small(common[3])?,
            y: small(common[4])?,
        },
        clock: Clock {
            unix_seconds: common[1],
            utc_offset_seconds: common[2].try_into().ok()?,
        },
        ..Input::default()
    };
    if pads.len() % PER_PAD != 0 || pads.len() / PER_PAD > MAX_PADS {
        return None;
    }
    for (pad, numbers) in input.pads.iter_mut().zip(pads.chunks_exact(PER_PAD)) {
        let kinds = [PadKind::Disconnected, PadKind::Buttons, PadKind::Sticks];
        let pressed = BUTTONS.iter().enumerate();
        let pressed = pressed.filter(|(index, _)| numbers[1] >> index & 1 != 0);
        *pad = Pad {
            kind: kinds.into_iter().find(|kind| *kind as i64 == numbers[0])?,
            buttons: pressed.map(|(_, button)| *button).collect::<Buttons>(),
            left: Stick {
                x: small(numbers[2])?,
                y: small(numbers[3])?,
            },
            right: Stick {
                x: small(numbers[4])?,
                y: small(numbers[5])?,
            },
        };
    }
    Some((common[0].try_into().ok()?, input))
}

/// 記録を、画面を出さずに、もう一度動かす。`cartbox --replay <記録> <出力するフォルダ> [間隔]`
///
/// 記録と同じ画面になったかを確かめ、終わりの状態と画面を出す。間隔（秒）を付けると、途中の画面も出す。
/// セーブのファイルには、触らない。
pub fn replay(arguments: &[String]) -> Result<(), String> {
    let [recording, folder, interval @ ..] = arguments else {
        return Err(text!("replay.usage").to_owned());
    };
    let interval = match interval {
        [] => None,
        [seconds, ..] => Some(seconds.parse().map_err(|_| text!("replay.bad_interval"))?),
    };
    let folder = Path::new(folder);
    fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    let result = Replay::open(Path::new(recording))?.run(|core, frames| {
        let every: Option<u64> = interval.map(|seconds: u64| seconds.max(1) * second(core));
        if every.is_some_and(|every| frames.is_multiple_of(every)) {
            save_screen(core, folder, &frames.to_string())?;
        }
        Ok(())
    })?;
    save_screen(result.core.as_ref(), folder, "end")?;
    let Replayed {
        frames, recorded, ..
    } = result;
    println!(
        "{}",
        text!(
            "replay.finished",
            recorded = recorded,
            more = frames - recorded
        )
    );
    match (result.difference, result.checks) {
        (Some(frames), _) => println!("{}", text!("replay.different", frames = frames)),
        (None, 0) => println!("{}", text!("replay.unchecked")),
        (None, checks) => println!("{}", text!("replay.same", checks = checks)),
    }
    for line in result.core.status() {
        println!("{line}");
    }
    Ok(())
}

fn save_screen(core: &dyn Core, folder: &Path, name: &str) -> Result<(), String> {
    let frame = core.frame();
    labels::encode(frame.width as u32, frame.height as u32, frame.pixels)
        .and_then(|data| fs::write(folder.join(format!("{name}.png")), data))
        .map_err(|error| error.to_string())
}

struct Replay {
    core: Box<dyn Core>,
    lines: Vec<Line>,
}

struct Replayed {
    core: Box<dyn Core>,
    frames: u64,
    /// 記録にある分のフレームの数。
    recorded: u64,
    /// 画面を確かめた回数。
    checks: u32,
    /// 記録と違う画面になった、最初のフレーム。
    difference: Option<u64>,
}

impl Replay {
    fn open(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
        let mut lines = text.lines();
        let header: Header = serde_json::from_str(lines.next().unwrap_or_default())
            .map_err(|error| text!("replay.not_recording", error = error))?;
        if header.version != VERSION {
            return Err(text!("replay.other_version").to_owned());
        }
        let files = GameFiles::restored(header.game, header.others, header.inserted);
        let mut core = systems::load(&files)?;
        for (id, data) in &header.saves {
            let data = from_hex(data).ok_or(text!("replay.bad_save"))?;
            core.load_save(id, &data)
                .map_err(|error| error.to_string())?;
        }
        if header.app != env!("CARGO_PKG_VERSION") {
            println!("{}", text!("replay.made_by", version = header.app));
        }
        let texts: Vec<&str> = lines.collect();
        let lines = texts
            .iter()
            .map_while(|line| serde_json::from_str(line).ok());
        let lines: Vec<Line> = lines.collect();
        // 異常終了したときは、最後の行だけが途中で切れている。
        if lines.len() + 1 < texts.len() {
            println!("{}", text!("replay.cut_off", line = lines.len() + 2));
        }
        Ok(Self { core, lines })
    }

    /// 記録の最後のあとも、同じ入力のまま、1秒ほど進める。落ちたフレームは、記録には残らないため。
    ///
    /// `watch` は、1フレームごとに、進めたフレームの数と一緒に呼ぶ。
    fn run(
        mut self,
        mut watch: impl FnMut(&dyn Core, u64) -> Result<(), String>,
    ) -> Result<Replayed, String> {
        let (mut frames, mut input) = (0, Input::default());
        let (mut difference, mut checks) = (None, 0);
        let mut advance = |core: &mut dyn Core, input: &Input, until: u64| {
            while frames < until {
                core.run_frame(input);
                frames += 1;
                watch(core, frames)?;
            }
            Ok::<u64, String>(frames)
        };
        let mut recorded = 0;
        for line in &self.lines {
            let (until, next) = match line {
                Line::Input(numbers) => {
                    let (until, input) = from_numbers(numbers).ok_or(text!("replay.unreadable"))?;
                    (until, Some(input))
                }
                Line::Screen(until, _) | Line::Disc(until, _) => (*until, None),
            };
            recorded = advance(self.core.as_mut(), &input, until)?;
            input = next.unwrap_or(input);
            match line {
                Line::Screen(_, expected) => {
                    checks += 1;
                    let is_same = checksum(self.core.as_ref()) == *expected;
                    difference = difference.or((!is_same).then_some(recorded));
                }
                Line::Disc(_, index) => {
                    self.core.insert_disc(Some(*index));
                }
                Line::Input(_) => {}
            }
        }
        let end = recorded + second(self.core.as_ref());
        let frames = advance(self.core.as_mut(), &input, end)?;
        Ok(Replayed {
            core: self.core,
            frames,
            recorded,
            checks,
            difference,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_test_support::TestFolder;

    /// すべての値が、ふつうと違う入力。
    fn input() -> Input {
        let mut input = Input {
            tilt: Tilt { x: -5, y: 6 },
            clock: Clock {
                unix_seconds: 1_800_000_000,
                utc_offset_seconds: -3600,
            },
            ..Input::default()
        };
        input.pads[1] = Pad {
            kind: PadKind::Sticks,
            buttons: Buttons::from_iter([Button::Up, Button::Select, Button::West]),
            left: Stick {
                x: i16::MIN,
                y: i16::MAX,
            },
            right: Stick { x: 1, y: -1 },
        };
        input
    }

    #[test]
    fn inputs_are_restored_from_the_numbers() {
        for input in [Input::default(), input()] {
            assert_eq!(from_numbers(&to_numbers(7, &input)), Some((7, input)));
        }
        assert_eq!(from_numbers(&[1; 4]), None);
        assert_eq!(from_numbers(&[1; 6]), None);
        assert_eq!(
            from_hex(&to_hex(&[0, 0x1F, 0xFF])),
            Some(vec![0, 0x1F, 0xFF])
        );
        assert_eq!(from_hex("0g"), None);
    }

    /// 押しているボタンと、セーブの先頭を、背景の色に出し続けるゲーム。
    fn put_game(folder: &TestFolder) -> GameFiles {
        let mut rom = vec![0; 0x8000];
        let program = [
            0x3E, 0x0A, 0xEA, 0x00, 0x00, // RAMを使えるようにする
            0x3E, 0x10, 0xE0, 0x00, // A などのボタンを選ぶ
            0xF0, 0x00, // ボタンを読む
            0x21, 0x00, 0xA0, 0xAE, // セーブの先頭と混ぜる
            0xE0, 0x47, // 背景の色に書く
            0x18, 0xF6, // ボタンを読む所へ戻る
        ];
        rom[0x0100..][..program.len()].copy_from_slice(&program);
        rom[0x0147] = 0x1B;
        rom[0x0149] = 2;
        let path = folder.path().join("a.gb");
        fs::write(&path, rom).unwrap();
        GameFiles::single(path)
    }

    #[test]
    fn a_recording_shows_the_same_screens() {
        let folder = TestFolder::new();
        let files = put_game(&folder);
        let path = folder.path().join("a.input");
        let mut core = systems::load(&files).unwrap();
        core.load_save("cartridge", &[0x1B; 0x2000]).unwrap();
        let mut recorder = Recorder::new(&path, &files, core.as_ref()).unwrap();
        let mut input = Input::default();
        for frames in 0..200 {
            input.pads[0].buttons.set(Button::East, frames >= 90);
            recorder.input(frames, &input).unwrap();
            core.run_frame(&input);
            if (frames + 1) % 60 == 0 {
                let checksum = checksum(core.as_ref());
                recorder.screen(frames + 1, checksum).unwrap();
            }
        }
        drop(recorder);
        // 変わった入力だけを書く。
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(
            text.lines().filter(|line| line.contains("input")).count(),
            2
        );

        let run = || Replay::open(&path).unwrap().run(|_, _| Ok(())).unwrap();
        let result = run();
        // 記録の最後のあとも、1秒ほど進める。
        assert_eq!((result.recorded, result.frames), (180, 240));
        assert_eq!((result.difference, result.checks), (None, 3));
        assert!(!folder.path().join("a.sav").exists());

        // 途中で切れた行は、使わない。
        fs::write(&path, format!("{text}{{\"scr")).unwrap();
        assert_eq!(run().difference, None);
        // 操作が違えば、違う画面になる。
        let changed = text.replace(",0,32,", ",0,0,");
        assert_ne!(changed, text);
        fs::write(&path, changed).unwrap();
        assert_eq!(run().difference, Some(120));
        // 1秒より短い記録では、確かめられない。
        let short: Vec<_> = text.lines().take(2).collect();
        fs::write(&path, short.join("\n")).unwrap();
        assert_eq!((run().difference, run().checks), (None, 0));
        fs::write(&path, "違うもの").unwrap();
        assert!(Replay::open(&path).is_err());
    }
}
