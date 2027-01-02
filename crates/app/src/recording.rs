//! 操作の記録。同じ操作をもう一度動かすと、同じ画面と音になる。
//! 遊んだあとで動画にするときと、起きたことを調べるときに使う。
//!
//! 1行に1つの JSON を書く。最初の行は [`Header`]、次の行は [`StartingSaves`]、続きは [`Line`]。

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Lines, Read, Seek, SeekFrom};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::time::Duration;

use cartbox_core_api::{Button, Buttons, Clock, Core, Input, MAX_PADS, Pad, PadKind, Stick, Tilt};
use cartbox_text::text;
use serde::{Deserialize, Serialize};

use crate::sets::{GameFiles, stem};
use crate::writer::Writer;
use crate::{labels, systems};

/// 記録の形の番号。形を変えたら、増やす。
const VERSION: u32 = 2;
/// 記録の長さを調べるために、ファイルの終わりから読む大きさ。約1秒ごとの [`Line::Screen`] は、
/// ふつうは最初の大きさに入る。操作が細かく変わり続けて入らなければ、次の大きさで読む。
const TAILS: [u64; 2] = [4 << 10, 64 << 10];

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
}

impl Header {
    /// 遊んだときと同じ組のファイル。`current` は、いまの組。ゲームを移していれば、そこから探す。
    fn files(&self, current: Option<&GameFiles>) -> Result<GameFiles, String> {
        let find = |played: &PathBuf| {
            if played.exists() {
                return Ok(played.clone());
            }
            let discs = || current.into_iter().flat_map(GameFiles::iter);
            // 別のフォルダに、同じ名前のディスクがあることもある。
            let folder = |disc: &Path| {
                disc.parent()
                    .and_then(Path::file_name)
                    .map(ToOwned::to_owned)
            };
            let is_same = |disc: &&Path| disc.file_name() == played.file_name();
            let found = discs()
                .find(|disc| is_same(disc) && folder(disc) == folder(played))
                .or_else(|| discs().find(is_same))
                // 1枚だけなら、名前が変わっていても、同じゲーム。
                .or_else(|| discs().next().filter(|_| self.others.is_empty()));
            found
                .map(Path::to_owned)
                .ok_or_else(|| text!("replay.no_disc", name = stem(played)))
        };
        let others = self.others.iter().map(find).collect::<Result<_, _>>()?;
        Ok(GameFiles::restored(
            find(&self.game)?,
            others,
            self.inserted,
        ))
    }
}

/// 記録の形の番号だけ。ほかの版の [`Header`] は、読めないことがある。
#[derive(Deserialize)]
struct Version {
    version: u32,
}

/// 始めたときのセーブ。IDと、16進数の中身。長いので、[`Header`] だけを読めるように分ける。
type StartingSaves = Vec<(String, String)>;

/// 始めてからのこと。最初の数は、それまでに進めたフレームの数。
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Line {
    /// 入力が変わった。
    Input(Vec<i64>),
    /// 遊んだ長さ（ミリ秒）と、画面の中身を確かめる値。
    Screen(u64, u64, u32),
    Disc(u64, usize),
}

pub struct Recorder {
    writer: Writer,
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
        };
        let mut recorder = Self {
            writer: Writer::create(path)?,
            last: None,
        };
        recorder.put(&header)?;
        recorder.put(&saves.collect::<StartingSaves>())?;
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

    /// 遊んだ長さと、画面の中身を確かめる値。
    pub fn screen(&mut self, frames: u64, played: Duration, checksum: u32) -> io::Result<()> {
        self.put(&Line::Screen(frames, played.as_millis() as u64, checksum))
    }

    fn put(&mut self, line: &impl Serialize) -> io::Result<()> {
        let mut text = serde_json::to_vec(line)?;
        text.push(b'\n');
        self.writer.write(text)
    }
}

/// 記録の長さ。操作の記録でなければ `None`。長い記録でも、始めと終わりだけを読む。
pub fn length(path: &Path) -> Option<Duration> {
    let mut file = BufReader::new(File::open(path).ok()?);
    let mut first = String::new();
    file.read_line(&mut first).ok()?;
    let Version { version } = serde_json::from_str(&first).ok()?;
    if version != VERSION {
        return None;
    }
    let length = file.seek(SeekFrom::End(0)).ok()?;
    let mut played = None;
    for size in TAILS {
        file.seek(SeekFrom::Start(length.saturating_sub(size)))
            .ok()?;
        let mut tail = Vec::new();
        file.read_to_end(&mut tail).ok()?;
        // 異常終了したときは、最後の行が途中で切れている。
        let mut lines = tail.rsplit(|byte| *byte == b'\n');
        played = lines.find_map(|line| match serde_json::from_slice(line) {
            Ok(Line::Screen(_, played, _)) => Some(played),
            _ => None,
        });
        if played.is_some() {
            break;
        }
    }
    Some(Duration::from_millis(played.unwrap_or(0)))
}

/// 1秒ほどのフレームの数。画面の中身を確かめる間隔にする。
pub fn second(core: &dyn Core) -> u64 {
    core.frame_rate().round().max(1.0) as u64
}

/// 1フレームの長さ。
pub fn frame_length(core: &dyn Core) -> Duration {
    Duration::from_secs_f64(1.0 / core.frame_rate())
}

/// 画面の中身を確かめる値。
pub fn checksum(core: &dyn Core) -> u32 {
    crc32fast::hash(core.frame().pixels)
}

fn to_hex(data: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(data.len() * 2);
    for byte in data {
        text.push(DIGITS[usize::from(byte >> 4)].into());
        text.push(DIGITS[usize::from(byte & 0xF)].into());
    }
    text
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
    let replay = Replay::open(Path::new(recording), None)?;
    if let Some(version) = &replay.other_app {
        println!("{}", text!("replay.made_by", version = version));
    }
    let result = replay.run(true, |core, frames| {
        let every: Option<u64> = interval.map(|seconds: u64| seconds.max(1) * second(core));
        if every.is_some_and(|every| frames.is_multiple_of(every)) {
            save_screen(core, folder, &frames.to_string())?;
        }
        Ok(ControlFlow::Continue(()))
    })?;
    if let Some(line) = result.cut_off {
        println!("{}", text!("replay.cut_off", line = line));
    }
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
        (Some(Difference { frames, .. }), _) => {
            println!("{}", text!("replay.different", frames = frames));
        }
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

/// 記録のとおりに動かす用意ができたゲーム。
pub struct Replay {
    core: Box<dyn Core>,
    /// まだ動かしていない行。長い記録でも、全部は読み込まない。
    lines: Lines<BufReader<File>>,
    /// 記録した cartbox の版。いまと同じなら `None`。
    other_app: Option<String>,
}

/// 記録のとおりに動かし終えたゲーム。
pub struct Replayed {
    core: Box<dyn Core>,
    frames: u64,
    /// 記録にある分のフレームの数。
    recorded: u64,
    /// 画面を確かめた回数。
    checks: u32,
    /// 記録と違う画面になった、最初のところ。
    pub difference: Option<Difference>,
    /// ここ（行の番号）から後ろを、読めなかった。
    pub cut_off: Option<usize>,
}

/// 記録と違う画面になったところ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Difference {
    frames: u64,
    /// 遊び始めてからの長さ（秒）。
    pub seconds: u64,
}

impl Replay {
    /// `files` は、いまのゲームのファイル。`None` なら、記録したときの場所のものを使う。
    pub fn open(path: &Path, files: Option<&GameFiles>) -> Result<Self, String> {
        let file = File::open(path).map_err(|error| error.to_string())?;
        let mut lines = BufReader::new(file).lines();
        let mut next = || lines.next().and_then(Result::ok).unwrap_or_default();
        let first = next();
        let not_recording = |error| text!("replay.not_recording", error = error);
        let Version { version } = serde_json::from_str(&first).map_err(not_recording)?;
        if version != VERSION {
            return Err(text!("replay.other_version").to_owned());
        }
        let header: Header = serde_json::from_str(&first).map_err(not_recording)?;
        let files = header.files(files)?;
        let mut core = systems::load(&files)?;
        let saves: StartingSaves =
            serde_json::from_str(&next()).map_err(|_| text!("replay.bad_save"))?;
        for (id, data) in &saves {
            let data = from_hex(data).ok_or(text!("replay.bad_save"))?;
            core.load_save(id, &data)
                .map_err(|error| error.to_string())?;
        }
        let other_app = (header.app != env!("CARGO_PKG_VERSION")).then_some(header.app);
        Ok(Self {
            core,
            lines,
            other_app,
        })
    }

    /// 記録のとおりに動かす。`goes_on` なら、記録の最後のあとも、同じ入力のまま、1秒ほど進める。
    /// 落ちたフレームは、記録には残らないため。
    ///
    /// `watch` は、1フレームごとに、進めたフレームの数と一緒に呼ぶ。`Break` を返すと、そこで終わる。
    pub fn run(
        mut self,
        goes_on: bool,
        mut watch: impl FnMut(&mut dyn Core, u64) -> Result<ControlFlow<()>, String>,
    ) -> Result<Replayed, String> {
        let (mut frames, mut input) = (0, Input::default());
        let (mut difference, mut checks) = (None, 0);
        let mut advance = |core: &mut dyn Core, input: &Input, until: u64| {
            let mut flow = ControlFlow::Continue(());
            while frames < until && flow.is_continue() {
                core.run_frame(input);
                frames += 1;
                flow = watch(core, frames)?;
            }
            Ok::<_, String>((frames, flow))
        };
        let mut recorded = 0;
        let mut number = 2;
        let (mut cut_off, mut is_stopped) = (None, false);
        while let Some(text) = self.lines.next() {
            number += 1;
            let Some(line) = text.ok().and_then(|text| serde_json::from_str(&text).ok()) else {
                // 異常終了したときは、最後の行だけが途中で切れている。
                cut_off = self.lines.next().map(|_| number);
                break;
            };
            let (until, next) = match &line {
                Line::Input(numbers) => {
                    let (until, input) = from_numbers(numbers).ok_or(text!("replay.unreadable"))?;
                    (until, Some(input))
                }
                Line::Screen(until, ..) | Line::Disc(until, _) => (*until, None),
            };
            let (reached, flow) = advance(self.core.as_mut(), &input, until)?;
            recorded = reached;
            if flow.is_break() {
                is_stopped = true;
                break;
            }
            input = next.unwrap_or(input);
            match line {
                Line::Screen(frames, played, expected) => {
                    checks += 1;
                    let is_same = checksum(self.core.as_ref()) == expected;
                    let seconds = played / 1000;
                    let here = Difference { frames, seconds };
                    difference = difference.or((!is_same).then_some(here));
                }
                Line::Disc(_, index) => {
                    self.core.insert_disc(Some(index));
                }
                Line::Input(_) => {}
            }
        }
        let more = if goes_on && !is_stopped {
            second(self.core.as_ref())
        } else {
            0
        };
        let end = recorded + more;
        let (frames, _) = advance(self.core.as_mut(), &input, end)?;
        Ok(Replayed {
            core: self.core,
            frames,
            recorded,
            checks,
            difference,
            cut_off,
        })
    }
}

#[cfg(test)]
impl Recorder {
    /// 書けなくなった記録。
    pub fn broken() -> Self {
        Self {
            writer: Writer::broken(),
            last: None,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use cartbox_test_support::TestFolder;

    /// `length` だけ遊んだ記録の中身。
    pub fn recorded(length: Duration) -> String {
        let header = Header {
            version: VERSION,
            app: String::new(),
            game: PathBuf::new(),
            others: Vec::new(),
            inserted: 0,
        };
        let header = serde_json::to_string(&header).unwrap();
        let end = Line::Screen(1, length.as_millis() as u64, 1);
        let end = serde_json::to_string(&end).unwrap();
        format!("{header}\n[]\n{end}\n")
    }

    /// 終わりの近くで、操作が細かく変わり続けたとき。
    #[test]
    fn lengths_are_found_before_many_inputs() {
        let folder = TestFolder::new();
        let path = folder.path().join("a.input");
        let length = Duration::from_millis(5500);
        for count in [0, 10, 1000] {
            let inputs = "{\"input\":[1,1800000000,32400,-12000,12000]}\n".repeat(count);
            fs::write(&path, recorded(length) + &inputs).unwrap();
            assert_eq!(super::length(&path), Some(length), "{count}");
        }
    }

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
                let played = Duration::from_secs(frames / 60 + 1);
                recorder.screen(frames + 1, played, checksum).unwrap();
            }
        }
        drop(recorder);
        // 変わった入力だけを書く。
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(
            text.lines().filter(|line| line.contains("input")).count(),
            2
        );

        assert_eq!(length(&path), Some(Duration::from_secs(3)));
        let open = || Replay::open(&path, None).unwrap();
        let run = || {
            open()
                .run(true, |_, _| Ok(ControlFlow::Continue(())))
                .unwrap()
        };
        let result = run();
        // 記録の最後のあとも、1秒ほど進める。
        assert_eq!((result.recorded, result.frames), (180, 240));
        assert_eq!((result.difference, result.checks), (None, 3));
        let result = open()
            .run(false, |_, _| Ok(ControlFlow::Continue(())))
            .unwrap();
        assert_eq!((result.recorded, result.frames), (180, 180));
        // 途中でやめられる。
        let stop = |_: &mut dyn Core, frames| match frames {
            130 => Ok(ControlFlow::Break(())),
            _ => Ok(ControlFlow::Continue(())),
        };
        let result = open().run(true, stop).unwrap();
        assert_eq!(
            (result.recorded, result.frames, result.checks),
            (130, 130, 2)
        );
        assert!(open().run(false, |_, _| Err(String::new())).is_err());
        // ゲームを移していても、いまのファイルで動かせる。
        let moved = folder.path().join("b.gb");
        fs::rename(files.first(), &moved).unwrap();
        assert!(Replay::open(&path, None).is_err());
        assert!(Replay::open(&path, Some(&GameFiles::single(moved.clone()))).is_ok());
        fs::rename(moved, files.first()).unwrap();
        assert!(!folder.path().join("a.sav").exists());

        // 途中で切れた行は、使わない。
        fs::write(&path, format!("{text}{{\"scr")).unwrap();
        assert_eq!(length(&path), Some(Duration::from_secs(3)));
        assert_eq!(run().difference, None);
        // 操作が違えば、違う画面になる。
        let changed = text.replace(",0,32,", ",0,0,");
        assert_ne!(changed, text);
        fs::write(&path, changed).unwrap();
        let difference = run().difference.unwrap();
        assert_eq!((difference.frames, difference.seconds), (120, 2));
        // 1秒より短い記録では、確かめられない。
        let short: Vec<_> = text.lines().take(3).collect();
        fs::write(&path, short.join("\n")).unwrap();
        assert_eq!(length(&path), Some(Duration::from_secs(0)));
        assert_eq!((run().difference, run().checks), (None, 0));
        // 途中の行がこわれていれば、そこまでにする。
        let broken = text.replacen("{\"screen\":[120", "{\"scr", 1);
        assert_ne!(broken, text);
        fs::write(&path, broken).unwrap();
        let line = 1 + text.lines().position(|line| line.contains("[120")).unwrap();
        assert_eq!(run().cut_off, Some(line));
        assert!(run().recorded < 120);
        // 前の版の記録は、読まない。
        fs::write(&path, "{\"version\":1,\"saves\":[]}\n").unwrap();
        let error = Replay::open(&path, None).err().unwrap();
        assert_eq!(error, text!("replay.other_version"));
        assert_eq!(length(&path), None);
        fs::write(&path, "違うもの").unwrap();
        assert!(Replay::open(&path, None).is_err());
        assert_eq!(length(&path), None);
    }

    #[test]
    fn the_discs_of_the_play_are_used() {
        let folder = TestFolder::new();
        let disc = |name: &str| {
            let path = folder.path().join(name);
            fs::write(&path, "").unwrap();
            path
        };
        let [one, two, three] = ["a/1.cue", "a/2.cue", "a/3.cue"].map(PathBuf::from);
        let header = Header {
            version: VERSION,
            app: String::new(),
            game: one,
            others: vec![two, three],
            inserted: 1,
        };
        // 組の順番や枚数が変わっても、遊んだときの組にする。
        let now = [disc("3.cue"), disc("4.cue"), disc("1.cue"), disc("2.cue")];
        let current = GameFiles::restored(now[0].clone(), now[1..].to_vec(), 0);
        let files = header.files(Some(&current)).unwrap();
        assert_eq!(files.first(), now[2]);
        assert_eq!(
            (files.others(), files.inserted()),
            (&[now[3].clone(), now[0].clone()][..], 1)
        );
        // 組にする前に1枚だけで遊んだものは、組の中の、そのディスクにする。
        let alone = Header {
            version: VERSION,
            app: String::new(),
            game: "a/2.cue".into(),
            others: Vec::new(),
            inserted: 0,
        };
        assert_eq!(alone.files(Some(&current)).unwrap().first(), now[3]);
        // 同じ名前のディスクは、フォルダの名前で見分ける。
        let twins = Header {
            version: VERSION,
            app: String::new(),
            game: "無い/CD1/g.cue".into(),
            others: vec!["無い/CD2/g.cue".into()],
            inserted: 0,
        };
        let moved = GameFiles::restored("今/CD2/g.cue".into(), vec!["今/CD1/g.cue".into()], 0);
        let files = twins.files(Some(&moved)).unwrap();
        assert_eq!(files.first(), Path::new("今/CD1/g.cue"));
        assert_eq!(files.others(), [PathBuf::from("今/CD2/g.cue")]);
        // 無いディスクは、名前を知らせる。
        let current = GameFiles::restored(now[2].clone(), vec![now[3].clone()], 0);
        let error = header.files(Some(&current)).err().unwrap();
        assert!(error.contains("“3”"), "{error}");
    }
}
