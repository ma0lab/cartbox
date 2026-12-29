//! ps1-tests。実機で録った、VRAM の絵と文字に比べる。

mod console;

use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use cartbox_core_api::{Button, Buttons, Disc, Pad, PadKind};
use cartbox_test_support::{TestDisc, assert_no_failures, filter_map_parallel, read_png, testdata};
use console::{A, Console};

/// 実行ファイルの、先頭の情報の大きさ。
const HEADER_SIZE: usize = 0x800;
/// 先頭の情報のうち、プログラムを始める機能に渡す部分。
const START_INFORMATION: Range<usize> = 0x10..0x4C;
/// それを置く場所。ゲームのために空けてあるので、BIOS は使わない。
const INFORMATION: u32 = 0x8000_DF80;

const VRAM_WIDTH: usize = 1024;

/// 絵が揃うまでに待つ画面の数。描き直し続けるものは、途中で止めると揃わない。
const WARM_UP_FRAMES: u64 = 20;
const MATCH_FRAMES: u64 = 5;

impl Console {
    /// BIOS を起動し、プログラムを読み込んで、始めるところまで進める。
    fn load(path: &Path, discs: Vec<Box<dyn Disc>>) -> Self {
        let program = fs::read(path).unwrap();
        assert!(program.starts_with(b"PS-X EXE"));
        let (header, body) = program.split_at(HEADER_SIZE);
        let target = u32::from_le_bytes(header[0x18..0x1C].try_into().unwrap());
        let mut console = Self::new(discs);
        console.write(target, body);
        console.write(INFORMATION, &header[START_INFORMATION]);
        console.enter_function(A, 0x43, &[INFORMATION, 1, 0]);
        console
    }

    /// `is_done` になるか、`frames` 画面が終わるまで動かす。
    fn run(&mut self, frames: u64, is_done: impl Fn(&Self) -> bool) {
        let end = self.machine.bus.frames() + frames;
        while self.machine.bus.frames() < end && !is_done(self) {
            for _ in 0..1000 {
                self.step();
            }
        }
    }
}

fn load(name: &str) -> (Console, PathBuf) {
    load_with(name, Vec::new())
}

fn load_with(name: &str, discs: Vec<Box<dyn Disc>>) -> (Console, PathBuf) {
    let folder = testdata("ps1", &format!("ps1-tests/{name}"));
    let program = name.rsplit('/').next().unwrap();
    (
        Console::load(&folder.join(format!("{program}.exe")), discs),
        folder,
    )
}

/// 最後まで動かして、出した文字を返す。
fn run(name: &str) -> String {
    let (mut console, _) = load(name);
    console.run(3000, |console| console.output.contains("Done"));
    assert!(
        console.output.contains("Done"),
        "{name}\n{}",
        console.output
    );
    console.output
}

/// 実機の記録と、最後まで動かして出した文字。
fn run_with_log(name: &str) -> [String; 2] {
    let log = testdata("ps1", &format!("ps1-tests/{name}/psx.log"));
    [fs::read_to_string(log).unwrap(), run(name)]
}

/// 比べない場所。
fn is_ignored(name: &str, x: usize, y: usize) -> bool {
    match name {
        // 使っていない場所には、電源を入れたときの、でたらめな値が残っている。
        "transparency" => x >= 320 || y >= 240,
        // プログラムが、決めていない値を色に使っている線。
        "lines" => (140..172).contains(&y) && (x + 140 == y + 150 || x + 140 == y + 210),
        // 最後の1列は、読み終えたあとも次を待ち続けるので、画面に送られない。
        "frame-15bit" => x >= 304,
        _ => false,
    }
}

/// 15ビットの色の、赤・緑・青。
fn channels(color: u16) -> [u8; 3] {
    [0, 5, 10].map(|shift| (color >> shift & 31) as u8)
}

/// どの色の差も、`tolerance` まで。
fn is_near(expected: [u8; 3], actual: [u8; 3], tolerance: u8) -> bool {
    let mut pairs = expected.iter().zip(actual);
    pairs.all(|(expected, actual)| expected.abs_diff(actual) <= tolerance)
}

/// VRAM の絵と違う、最初の場所。色の差が `tolerance` までは、同じとみなす。
fn picture_difference(
    console: &Console,
    name: &str,
    expected: &[[u8; 3]],
    tolerance: u8,
) -> Option<String> {
    let video = console.machine.bus.video();
    expected.iter().enumerate().find_map(|(index, color)| {
        let (x, y) = (index % VRAM_WIDTH, index / VRAM_WIDTH);
        let actual = channels(video.pixel(x as u32, y as u32));
        let expected = color.map(|channel| channel >> 3);
        (!is_near(expected, actual, tolerance) && !is_ignored(name, x, y))
            .then(|| format!("{name} ({x}, {y}) 期待 {expected:?} 実際 {actual:?}"))
    })
}

fn check_picture(name: &str) -> Option<String> {
    let (mut console, folder) = load(&format!("gpu/{name}"));
    let (width, _, expected) = read_png(&folder.join("vram.png"));
    assert_eq!(width, VRAM_WIDTH);
    let difference = |console: &Console| picture_difference(console, name, &expected, 0);
    console.run(WARM_UP_FRAMES, |_| false);
    console.run(MATCH_FRAMES, |console| difference(console).is_none());
    difference(&console)
}

#[test]
fn pictures_match_the_console() {
    let names = [
        "clipping",
        "clut-cache",
        "lines",
        "quad",
        "rectangles",
        "texture-flip",
        "texture-overflow",
        "transparency",
        "triangle",
        "uv-interpolation",
        "vram-to-vram-overlap",
    ];
    assert_no_failures(&filter_map_parallel(&names, |name| check_picture(name)));
}

#[test]
fn programs_report_success() {
    let names = [
        "cpu/code-in-io",
        "cpu/cop",
        "dma/otc-test",
        "gpu/gp0-e1",
        "gpu/mask-bit",
        "gte/test-all",
        "spu/memory-transfer",
        "timers",
    ];
    let failures = filter_map_parallel(&names, |name| {
        let output = run(name);
        let failed: Vec<_> = output
            .lines()
            .filter(|line| line.contains("fail"))
            .collect();
        let has_success = ["pass - ", "Failed tests: 0", "(ok)"]
            .iter()
            .any(|text| output.contains(text));
        (!failed.is_empty() || !has_success).then(|| format!("{name} {failed:?}"))
    });
    assert_no_failures(&failures);
}

/// 左と右の音を順に変えながら、同じ録音を鳴らし続けるプログラム。
#[test]
fn voices_are_heard_on_the_chosen_sides() {
    let (mut console, _) = load("spu/stereo");
    let has_started = |count: usize| {
        move |console: &Console| {
            console.output.matches("Voice ").count() == count && console.output.ends_with('\n')
        }
    };
    // 1つ鳴らすごとに、2秒ずつ待つ。
    for (count, side) in [(1, 0), (2, 1), (3, 0), (4, 1)] {
        console.run(300, has_started(count));
        assert!(has_started(count)(&console), "{}", console.output);
        console.machine.bus.audio_mut().clear_samples();
        console.run(30, |_| false);
        let samples = console.machine.bus.audio().samples().as_chunks::<2>().0;
        let loud = |side: usize| {
            let samples = samples
                .iter()
                .filter(|pair| pair[side].unsigned_abs() > 1000);
            samples.count()
        };
        let shortest = samples.len() / 3;
        assert!(loud(side) >= shortest, "{count} {}", loud(side));
        assert_eq!(loud(1 - side), 0, "{count}");
    }
}

/// DMA の1回ごとの、かかったクロック数。
fn dma_cycles(output: &str) -> Vec<(&str, f64)> {
    output
        .lines()
        .filter_map(|line| {
            let (name, rest) = line.split_once("... took")?;
            let (cycles, _) = rest.split_once(" CPU")?;
            Some((name.trim_end(), cycles.trim().parse().unwrap()))
        })
        .collect()
}

#[test]
fn dma_takes_as_long_as_on_the_console() {
    /// 実機から、これだけの割合までのずれは認める。
    const TOLERANCE: f64 = 0.12;

    let [log, output] = run_with_log("dma/chopping");
    let (expected, actual) = (dma_cycles(&log), dma_cycles(&output));
    assert_eq!((expected.len(), actual.len()), (130, 130));
    let failures: Vec<_> = expected
        .iter()
        .zip(&actual)
        .filter(|(expected, actual)| (actual.1 / expected.1 - 1.0).abs() > TOLERANCE)
        .map(|(expected, actual)| format!("{} 期待 {} 実際 {}", expected.0, expected.1, actual.1))
        .collect();
    assert_no_failures(&failures);
}

/// 表の名前と、行の先頭の名前と、行。表の外の行は含まない。
fn table_rows(output: &str) -> Vec<(&str, &str, &str)> {
    let mut table = "";
    let mut rows = Vec::new();
    for line in output.lines().map(str::trim_end) {
        if line.starts_with("Reading as ") {
            table = line;
        } else if let Some((name, _)) = line.split_once(' ')
            && line.contains("(0x")
        {
            rows.push((table, name, line));
        }
    }
    rows
}

#[test]
fn registers_ignore_the_access_size_like_the_console() {
    let is_compared = |(table, name, _): &(&str, &str, &str)| match *name {
        "RAM" | "SCRATCHPAD" | "EXPANSION2" | "DMA0_ADDR" | "DMAC_CTRL" | "DMAC_INTR"
        | "GPUSTAT" => true,
        // 32ビットで読んだときの上の16ビットは、実機では決まっていない。
        "I_MASK" | "T0_TARGET" => !table.starts_with("Reading as 32bit"),
        _ => false,
    };
    let texts = run_with_log("cpu/io-access-bitwidth");
    let [expected, actual] = texts.each_ref().map(|text| {
        let rows = table_rows(text).into_iter();
        rows.filter(is_compared).collect::<Vec<_>>()
    });
    assert_eq!((expected.len(), actual.len()), (25, 25));
    // GPUSTAT の一番上のビットは、走査線ごとに変わるので、読んだ時刻で決まる。
    let is_same = |(expected, actual): &(&(&str, &str, &str), &(&str, &str, &str))| {
        let hide_line = |line: &str| line.replace("0x94802000", "0x14802000");
        (expected.0, expected.1) == (actual.0, actual.1)
            && hide_line(expected.2) == hide_line(actual.2)
    };
    let failures: Vec<_> = expected
        .iter()
        .zip(&actual)
        .filter(|rows| !is_same(rows))
        .map(|(expected, actual)| {
            format!("{}\n  期待 {}\n  実際 {}", expected.0, expected.2, actual.2)
        })
        .collect();
    assert_no_failures(&failures);
}

/// 終わったかと、割り込みが出たか。かかった時間は含まない。書きかけの行も含まない。
fn chain_results(output: &str) -> Vec<&str> {
    let (output, _) = output.rsplit_once('\n').unwrap_or_default();
    let results = output
        .lines()
        .filter_map(|line| line.split_once("finished = "));
    results.map(|(_, result)| result.trim_end()).collect()
}

#[test]
fn endless_lists_do_not_finish() {
    let (mut console, folder) = load("dma/chain-looping");
    console.run(3000, |console| chain_results(&console.output).len() == 3);
    let log = fs::read_to_string(folder.join("psx.log")).unwrap();
    let expected = chain_results(&log);
    assert_eq!(expected.len(), 3);
    assert_eq!(chain_results(&console.output), expected);
}

#[test]
fn pressed_buttons_reach_the_program() {
    let (mut console, _) = load("input/pad");
    let mut press = |buttons: &[Button]| {
        let pad = Pad {
            kind: PadKind::Buttons,
            buttons: buttons.iter().copied().collect::<Buttons>(),
            ..Pad::default()
        };
        console.machine.bus.set_pads(&[pad]);
        console.output.clear();
        console.run(4, |_| false);
        console.output.trim().to_string()
    };
    // 始まるまでは、全部を押しているように見える。
    press(&[]);
    press(&[]);
    for (button, name) in [
        (Button::Up, "PAD_UP"),
        (Button::Down, "PAD_DOWN"),
        (Button::Left, "PAD_LEFT"),
        (Button::Right, "PAD_RIGHT"),
        (Button::West, "PAD_SQUARE"),
        (Button::North, "PAD_TRIANGLE"),
        (Button::South, "PAD_X"),
        (Button::East, "PAD_CIRCLE"),
        (Button::Select, "PAD_SEL"),
        (Button::Start, "PAD_START"),
        (Button::L1, "PAD_L1"),
        (Button::R1, "PAD_R1"),
        (Button::L2, "PAD_L2"),
        (Button::R2, "PAD_R2"),
        // スティックの無いコントローラーには、このボタンも無い。
        (Button::L3, ""),
        (Button::R3, ""),
    ] {
        assert_eq!(press(&[button]), name);
        assert_eq!(press(&[]), "");
    }
}

/// 実機で録ったときと同じ長さのディスク。
fn long_disc() -> Vec<Box<dyn Disc>> {
    vec![Box::new(TestDisc::new((70 * 60 + 25) * 75 + 16 - 150))]
}

#[test]
fn disc_locations_match_the_console() {
    let (mut console, folder) = load_with("cdrom/getloc", long_disc());
    console.run(3000, |console| {
        console.output.contains("\nTest ") && console.output.ends_with('\n')
    });
    let log = fs::read_to_string(folder.join("psx.log")).unwrap();
    // 頭が止まる場所は、実機では毎回少しずつ違う。
    let lines = |text: &str| -> Vec<String> {
        text.lines()
            .skip_while(|line| !line.starts_with("cdrom/"))
            .map(|line| line.split(" [").next().unwrap().trim_end().to_owned())
            .filter(|line| !line.is_empty())
            .collect()
    };
    assert_eq!(lines(&console.output), lines(&log));
}

/// 行の中の数を、順に集める。
fn numbers(line: &str) -> Vec<f64> {
    line.split(|letter: char| !letter.is_ascii_digit())
        .filter_map(|number| number.parse().ok())
        .collect()
}

#[test]
fn disc_commands_take_as_long_as_on_the_console() {
    /// 実機の記録の範囲から、これだけの割合までのずれは認める。
    const TOLERANCE: f64 = 0.02;
    /// 5回ずつ測る行のうち、比べる数と、その名前。
    const STEPS: [(usize, &str); 6] = [
        (0, "行き先を決める"),
        (1, "読み始める"),
        (2, "最初のセクター"),
        (5, "続きのセクター"),
        (6, "止め始める"),
        (7, "止まる"),
    ];

    let (mut console, folder) = load_with("cdrom/timing", long_disc());
    console.run(1500, |console| {
        console.output.matches("double-speed").count() == 5 && console.output.ends_with('\n')
    });
    let log = fs::read_to_string(folder.join("psx.log")).unwrap();
    let mut failures = Vec::new();
    let mut compare = |name: &str, [low, high]: [f64; 2], actual: f64| {
        let range = low * (1.0 - TOLERANCE)..=high * (1.0 + TOLERANCE);
        if !range.contains(&actual) {
            failures.push(format!("{name} 期待 {low}〜{high} 実際 {actual}"));
        }
    };
    let value = |text: &str, name: &str| -> Vec<Vec<f64>> {
        let lines = text.lines().filter_map(|line| line.strip_prefix(name));
        lines.map(numbers).collect()
    };
    for name in [
        "init ack:",
        "init complete:",
        "CdlNop:",
        "CdlMute:",
        "CdlDemute:",
        "CdlSetloc:",
        "CdlSetmode:",
    ] {
        let (expected, actual) = (value(&log, name), value(&console.output, name));
        compare(name, [expected[0][0], expected[0][1]], actual[0][2]);
    }
    for speed in ["single-speed", "double-speed"] {
        let (expected, actual) = (value(&log, speed), value(&console.output, speed));
        assert_eq!((expected.len(), actual.len()), (5, 5));
        for (index, name) in STEPS {
            let all = expected.iter().map(|line| line[index]);
            let range = [
                all.clone().fold(f64::MAX, f64::min),
                all.fold(0.0, f64::max),
            ];
            for line in &actual {
                compare(&format!("{speed} {name}"), range, line[index]);
            }
        }
    }
    assert_no_failures(&failures);
}

#[test]
fn programs_notice_that_the_disc_was_swapped() {
    let (mut console, _) = load_with("cdrom/disc-swap", long_disc());
    console.run(600, |console| console.output.contains("Open the shell now"));
    assert!(console.machine.bus.insert_disc(None));
    console.run(600, |console| {
        console.output.contains("Close the shell now")
    });
    assert!(console.output.contains("Got IRQ 5"), "{}", console.output);
    assert!(console.machine.bus.insert_disc(Some(0)));
    console.run(600, |console| console.output.contains("Disc detected"));
    assert!(
        console.output.contains("Disc detected"),
        "{}",
        console.output
    );
}

/// 圧縮された絵をほどくプログラムと、実機の絵。
fn load_movie(name: &str, picture: &str) -> (Console, Vec<[u8; 3]>) {
    let folder = testdata("ps1", "ps1-tests/mdec");
    let program = folder.join(format!("{name}.exe"));
    let (_, _, expected) = read_png(&program.with_file_name(picture));
    (Console::load(&program, Vec::new()), expected)
}

#[test]
fn compressed_pictures_match_the_console() {
    // 1枚だけのものと、動画の途中の1枚。
    let programs = [
        ("frame/frame-15bit", 60),
        ("frame/frame-15bit-dma", 60),
        ("movie/movie-15bit", 400),
    ];
    let failures = filter_map_parallel(&programs, |(name, frames)| {
        let (mut console, expected) = load_movie(name, "vram-15bit.png");
        let short = name.rsplit('/').next().unwrap();
        let difference = |console: &Console| picture_difference(console, short, &expected, 1);
        console.run(*frames, |console| difference(console).is_none());
        difference(&console)
    });
    assert_no_failures(&failures);
}

/// 24ビットの色は、VRAM に1バイトずつ詰めて並ぶ。
#[test]
fn compressed_pictures_keep_all_the_colors() {
    let (mut console, expected) = load_movie("frame/frame-24bit-dma", "vram-24bit.png");
    console.run(60, |console| console.output.contains("Done"));
    let video = console.machine.bus.video();
    let mut counts = [0; 256];
    for (index, color) in expected.iter().enumerate() {
        let (x, y) = (index % VRAM_WIDTH, index / VRAM_WIDTH);
        if x >= 480 || y >= 240 {
            continue;
        }
        let [red, green, blue] = color.map(|channel| u16::from(channel >> 3));
        // 一番上のビットは、絵のファイルに残っていない。
        let expected = red | green << 5 | blue << 10;
        let actual = video.pixel(x as u32, y as u32);
        for (shift, mask) in [(0, 0xFF), (8, 0x7F)] {
            let distance = (actual >> shift).wrapping_sub(expected >> shift) & mask;
            counts[usize::from(distance.min(mask + 1 - distance))] += 1;
        }
    }
    let total: usize = counts.iter().sum();
    let near: usize = counts[..=2].iter().sum();
    assert!(near * 1000 >= total * 999, "{:?}", &counts[..8]);
}

/// 行の中の、16進の数。`digits` けたずつ区切る。
fn hex_values(line: &str, digits: usize) -> Vec<u32> {
    let letters = line.chars().filter(char::is_ascii_hexdigit);
    let letters: Vec<char> = letters.collect();
    let parts = letters.chunks(digits).map(|part| part.iter().collect());
    parts
        .map(|part: String| u32::from_str_radix(&part, 16).unwrap())
        .collect()
}

#[test]
fn gray_pictures_match_the_console() {
    for (name, digits) in [("4bit", 1), ("8bit", 2)] {
        let [log, output] = run_with_log(&format!("mdec/{name}"));
        let values = |text: &str| -> Vec<u32> {
            let lines = text.lines().filter_map(|line| line.split_once(": "));
            let lines = lines.filter(|(address, _)| address.starts_with(' '));
            lines
                .flat_map(|(_, line)| hex_values(line, digits))
                .collect()
        };
        let (expected, actual) = (values(&log), values(&output));
        assert_eq!((expected.len(), actual.len()), (64, 64), "{name}");
        for (index, (expected, actual)) in expected.iter().zip(&actual).enumerate() {
            assert!(
                expected.abs_diff(*actual) <= 1,
                "{name} {index} {expected} {actual}"
            );
        }
    }
}

/// 1語ずつ書いて読むたびの、状態のレジスタ。
#[test]
fn each_step_of_decoding_matches_the_console() {
    let [log, output] = run_with_log("mdec/step-by-step-log");
    let lines = |text: &str| -> Vec<String> {
        let lines = text.lines().filter(|line| line.contains("MDEC_"));
        let lines = lines.filter(|line| !line.starts_with("mdec_"));
        lines.map(str::to_owned).collect()
    };
    let (expected, actual) = (lines(&log), lines(&output));
    assert_eq!(expected.len(), actual.len());
    for (index, (expected, actual)) in expected.iter().zip(&actual).enumerate() {
        let is_same = match (expected.split_once("-> 0x"), actual.split_once("-> 0x")) {
            // 15ビットの色が2つ。
            (Some((_, expected)), Some((_, actual))) => {
                let [expected, actual] = [expected, actual]
                    .map(|value| u32::from_str_radix(value.trim_end(), 16).unwrap());
                [0, 16].iter().all(|shift| {
                    let [expected, actual] =
                        [expected, actual].map(|value| channels((value >> shift) as u16));
                    is_near(expected, actual, 1)
                })
            }
            _ => expected.trim_end() == actual.trim_end(),
        };
        assert!(is_same, "{index}\n  期待 {expected}\n  実際 {actual}");
    }
}
