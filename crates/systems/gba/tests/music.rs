//! 互換BIOSの、音楽の再生のテスト。
//!
//! 呼び出し方と音量の変わり方は、GBATEK の説明と比べる。本物の音とは比べていない。

use std::f64::consts::TAU;

use cartbox_core_api::{Core, Input};
use cartbox_gba::Machine;
use cartbox_gba::cpu::{Bus, Timing};

const N: Timing = Timing::NonSequential;
/// ROM の中の、波形を置くところ。
const WAVE_OFFSET: usize = 0x100;
const WAVE: u32 = 0x0800_0000 + WAVE_OFFSET as u32;
const AREA: u32 = 0x0300_0000;
const CHANNELS: u32 = AREA + 0x14;
const CHANNEL_SIZE: u32 = 0x30;
const MAX_CHANNELS: u32 = 12;
/// 音の入れ物の大きさ（片側）。
const BUFFER_SIZE: u32 = 1408;
/// 混ぜている途中の、作業領域の目印。
const IDENT_BUSY: u32 = 0x5842_4D44;
/// 音量を測るときに鳴らす高さ（Hz）。
const PITCH: f64 = 1000.0;

/// R0 の作業領域を用意し、R5 の設定で、画面ごとに音を作り続けるソフト。
/// R6 に番号を入れると、その機能を1度だけ呼ぶ。
const PLAYER: [u32; 23] = [
    0xE3A0_4301, // MOV R4, #04000000
    0xEF1A_0000, // SWI 1A
    0xE1A0_0005, // MOV R0, R5
    0xEF1B_0000, // SWI 1B
    0xE1D4_10B6, // LDRH R1, [R4, #6]
    0xE351_00A0, // CMP R1, #160
    0x1AFF_FFFC, // BNE 4
    0xEF1D_0000, // SWI 1D
    0xE1A0_0005, // MOV R0, R5
    0xE356_001B, // CMP R6, #1B
    0x0F1B_0000, // SWIEQ 1B
    0xE356_001E, // CMP R6, #1E
    0x0F1E_0000, // SWIEQ 1E
    0xE356_0028, // CMP R6, #28
    0x0F28_0000, // SWIEQ 28
    0xE356_0029, // CMP R6, #29
    0x0F29_0000, // SWIEQ 29
    0xE3A0_6000, // MOV R6, #0
    0xEF1C_0000, // SWI 1C
    0xE1D4_10B6, // LDRH R1, [R4, #6]
    0xE351_00A0, // CMP R1, #160
    0x0AFF_FFFC, // BEQ 19
    0xEAFF_FFEC, // B 4
];

/// R0 の作業領域を用意し、R5 の行に来るたびに音を作るソフト。V-Blank の割り込みで 1Dh を呼ぶ。
const INTERRUPTED_PLAYER: [u32; 20] = [
    0xE3A0_4301, // MOV R4, #04000000
    0xEF1A_0000, // SWI 1A
    0xE28F_102C, // ADR R1, 15
    0xE504_1004, // STR R1, [R4, #-4]
    0xE3A0_1008, // MOV R1, #8
    0xE1C4_10B4, // STRH R1, [R4, #4]
    0xE3A0_1001, // MOV R1, #1
    0xE284_2C02, // ADD R2, R4, #200
    0xE1C2_10B0, // STRH R1, [R2]
    0xE1C2_10B8, // STRH R1, [R2, #8]
    0xE1D4_10B6, // LDRH R1, [R4, #6]
    0xE151_0005, // CMP R1, R5
    0x1AFF_FFFC, // BNE 10
    0xEF1C_0000, // SWI 1C
    0xEAFF_FFFA, // B 10
    0xE280_1C02, // ADD R1, R0, #200
    0xE3A0_2001, // MOV R2, #1
    0xE1C1_20B2, // STRH R2, [R1, #2]
    0xEF1D_0000, // SWI 1D
    0xE12F_FF1E, // BX LR
];

struct Player {
    machine: Machine,
    left: Vec<i16>,
    right: Vec<i16>,
}

/// 1つの音。`sf` と波形の番地のほかの、ソフトが決める値。
#[derive(Clone, Copy)]
struct Note {
    right: u8,
    left: u8,
    /// アタック・ディケイ・サステイン・リリース。
    envelope: [u8; 4],
    frequency: u32,
}

/// すぐに一番大きくなり、そのまま鳴り続ける音。
const STEADY: Note = Note {
    right: 255,
    left: 255,
    envelope: [255, 0, 255, 0],
    frequency: 64_000,
};

impl Player {
    /// `mode` で始めて、1画面目の V-Blank まで進める。波形は [`wave`] で作る。
    fn new(mode: u32, wave: Vec<u8>) -> Self {
        Self::with_area(AREA, mode, wave)
    }

    fn with_area(area: u32, mode: u32, wave: Vec<u8>) -> Self {
        let mut player = Self::with_code(&PLAYER, area, mode, wave);
        player.run(2);
        player
    }

    /// `code` を、R0 と R5 の値を決めて、始めるところまで用意する。
    fn with_code(code: &[u32], r0: u32, r5: u32, wave: Vec<u8>) -> Self {
        let mut rom: Vec<u8> = code.iter().flat_map(|word| word.to_le_bytes()).collect();
        rom.resize(WAVE_OFFSET, 0);
        rom.extend(wave);
        // カセットは2バイトずつ読むので、半端があると、最後の1つを読めない。
        rom.resize(rom.len().next_multiple_of(4), 0);
        let mut machine = Machine::new(rom);
        machine.cpu.regs.r[0] = r0;
        machine.cpu.regs.r[5] = r5;
        Self {
            machine,
            left: Vec::new(),
            right: Vec::new(),
        }
    }

    /// `frames` 画面分を進めて、その間の音を `left` と `right` に入れる。
    fn run(&mut self, frames: u32) {
        self.left.clear();
        self.right.clear();
        for _ in 0..frames {
            self.run_frame();
            // 1画面のうちに、作り終えている。
            assert!(self.machine.cpu.regs.r[15] >= 0x4000, "遅い");
        }
    }

    /// 1画面分を進めて、その間の音を `left` と `right` に足す。
    fn run_frame(&mut self) {
        self.machine.run_frame(&Input::default());
        for pair in self.machine.audio().samples.chunks_exact(2) {
            self.left.push(pair[0]);
            self.right.push(pair[1]);
        }
    }

    /// 次の画面で、`number` の機能を1度だけ呼ぶ。
    fn call(&mut self, number: u32) {
        self.machine.cpu.regs.r[6] = number;
    }

    /// ROM にある波形を鳴らす。
    fn start(&mut self, channel: u32, note: Note) {
        let address = channel_address(channel);
        let bus = &mut self.machine.bus;
        bus.write8(address + 2, note.right, N);
        bus.write8(address + 3, note.left, N);
        bus.write32(address + 4, u32::from_le_bytes(note.envelope), N);
        bus.write32(address + 0xC, note.frequency, N);
        bus.write32(address + 0x10, WAVE, N);
        bus.write8(address, 0x80, N);
    }

    fn flags(&mut self, channel: u32) -> u8 {
        self.machine.bus.read8(channel_address(channel), N)
    }

    fn key_off(&mut self, channel: u32) {
        let flags = self.flags(channel) | 0x40;
        self.machine.bus.write8(channel_address(channel), flags, N);
    }

    /// 1画面進めて、その間に鳴っていた [`PITCH`] の波の、左と右の振れ（8ビット）。
    fn levels(&mut self) -> [f64; 2] {
        self.run(1);
        [&self.left, &self.right].map(|side| {
            // 変わり目は、画面の始まりより少しあとになる。
            strength(&side[side.len() / 4..], PITCH) / 256.0
        })
    }

    /// 1画面進めて、8ビットの1つ分も鳴っていないことを確かめる。
    fn is_silent(&mut self) -> bool {
        self.run(1);
        loudness(&self.left).max(loudness(&self.right)) < 64.0
    }

    /// 変えたことが、音に出るまで待つ。
    fn settle(&mut self) {
        self.run(3);
    }
}

fn channel_address(channel: u32) -> u32 {
    CHANNELS + channel * CHANNEL_SIZE
}

/// 振れが `level` の、[`PITCH`] の波形。[`STEADY`] の周波数で鳴らす。
fn tone(level: f64) -> Vec<i8> {
    sine(64, level)
}

/// 左と右の振れが、`expected` と、8ビットの1つ分くらいしか違わないことを確かめる。
fn assert_levels(actual: [f64; 2], expected: [f64; 2], name: &str) {
    for (actual, expected) in actual.iter().zip(expected) {
        let margin = 1.0 + expected * 0.02;
        assert!(
            (actual - expected).abs() < margin,
            "{name}: {actual} {expected}"
        );
    }
}

/// 波形のデータ。`repeat` があれば、そこから終わりまでをくり返す。
fn wave(data: &[i8], repeat: Option<u32>) -> Vec<u8> {
    let last = repeat.map_or(0, |start| data[start as usize]);
    let header = [
        if repeat.is_some() { 0x4000_0000 } else { 0 },
        0,
        repeat.unwrap_or(0),
        data.len() as u32,
    ];
    let samples = data.iter().chain([&last]).map(|sample| *sample as u8);
    header
        .iter()
        .flat_map(|word: &u32| word.to_le_bytes())
        .chain(samples)
        .collect()
}

/// 1周が `length` 個の、なめらかな波。
fn sine(length: usize, level: f64) -> Vec<i8> {
    (0..length)
        .map(|index| (level * (TAU * index as f64 / length as f64).sin()).round() as i8)
        .collect()
}

/// `samples` に含まれる、`pitch` Hz の波の振れ。
fn strength(samples: &[i16], pitch: f64) -> f64 {
    let (mut real, mut imaginary, mut total) = (0.0, 0.0, 0.0);
    for (index, sample) in samples.iter().enumerate() {
        let place = index as f64 / samples.len() as f64;
        // 端を弱めて、ほかの高さの波が混ざらないようにする。
        let window = 0.5 - 0.5 * (TAU * place).cos();
        let angle = TAU * pitch * index as f64 / 48_000.0;
        real += window * f64::from(*sample) * angle.cos();
        imaginary += window * f64::from(*sample) * angle.sin();
        total += window;
    }
    2.0 * real.hypot(imaginary) / total
}

/// `samples` の、2乗の平均の平方根。
fn loudness(samples: &[i16]) -> f64 {
    let total: f64 = samples
        .iter()
        .map(|sample| f64::from(*sample).powi(2))
        .sum();
    (total / samples.len() as f64).sqrt()
}

#[test]
fn every_rate_plays_the_right_pitch_without_gaps() {
    let rates = [
        5734, 7884, 10512, 13379, 15768, 18157, 21024, 26758, 31536, 36314, 40137, 42048,
    ];
    for (number, rate) in (1..).zip(rates) {
        let mut player = Player::new(number << 16, wave(&sine(32, 100.0), Some(0)));
        // 32個で1周なので、500Hz になる。
        let frequency = 16_000;
        player.start(
            0,
            Note {
                frequency,
                ..STEADY
            },
        );
        player.settle();
        player.run(60);
        for side in [&player.left, &player.right] {
            let level = strength(side, 500.0);
            assert!((level / 25_600.0 - 1.0).abs() < 0.03, "{rate}: {level}");
            // 次の音まで同じ高さが続くため、階段の形の分だけは、必ずずれる。
            let steps = level / 2_f64.sqrt() * (TAU / 2.0 * 500.0 / f64::from(rate)) / 3_f64.sqrt();
            let noise = loudness(side).powi(2) - level.powi(2) / 2.0;
            let noise = noise.max(0.0).sqrt();
            assert!(noise < steps + 200.0, "{rate}: {noise} {steps}");
        }
    }
}

#[test]
fn volumes_are_multiplied() {
    for (master, right, left) in [(0, 255, 255), (15, 255, 64), (7, 255, 0), (1, 128, 255)] {
        let mut player = Player::new(master << 12, wave(&tone(100.0), Some(0)));
        player.start(
            0,
            Note {
                right,
                left,
                ..STEADY
            },
        );
        player.settle();
        // 0は、始めの値（15）のまま。
        let master = if master == 0 { 15 } else { master };
        let expected = [left, right]
            .map(|side| 100.0 * f64::from(master + 1) / 16.0 * f64::from(side) / 256.0);
        assert_levels(player.levels(), expected, &master.to_string());
    }
}

#[test]
fn envelope_follows_the_four_values() {
    let mut player = Player::new(0, wave(&tone(127.0), Some(0)));
    let envelope = [64, 128, 50, 128];
    player.start(0, Note { envelope, ..STEADY });
    let listen = |player: &mut Player, volumes: &[u32]| {
        for volume in volumes {
            let expected = 127.0 * f64::from(*volume) / 256.0;
            assert_levels(player.levels(), [expected; 2], &volume.to_string());
        }
    };
    // 作った音は、次の V-Blank から鳴る。
    listen(&mut player, &[0, 64, 128, 192, 255, 127, 63, 50, 50]);
    player.key_off(0);
    listen(&mut player, &[50, 25, 12, 6, 3, 1, 0, 0]);
    assert_eq!(player.flags(0), 0);
}

#[test]
fn one_shot_wave_ends_by_itself() {
    // 100ミリ秒分
    let mut player = Player::new(0, wave(&tone(100.0).repeat(100), None));
    player.start(0, STEADY);
    player.run(12);
    let is_loud = |sample: &i16| sample.unsigned_abs() > 50 * 256;
    let first = player.left.iter().position(is_loud).unwrap();
    let last = player.left.iter().rposition(is_loud).unwrap();
    assert!((last - first).abs_diff(4800) < 48, "{first} {last}");
    assert!(player.is_silent());
    assert_eq!(player.flags(0), 0);
}

#[test]
fn stopped_note_does_not_return_at_key_off() {
    let note = Note {
        envelope: [255, 0, 255, 250],
        ..STEADY
    };
    // 終わりまで大きい波形。
    let square = [[100; 8], [-100; 8]].concat().repeat(500);
    for (name, wave, number) in [
        ("終わった音", wave(&square, None), 0),
        ("1Eh で止めた音", wave(&tone(100.0), Some(0)), 0x1E),
    ] {
        let mut player = Player::new(0, wave);
        player.start(0, note);
        player.settle();
        assert!(!player.is_silent(), "{name}");
        player.call(number);
        player.run(12);
        assert!(player.is_silent(), "{name}");
        player.key_off(0);
        for _ in 0..4 {
            assert!(player.is_silent(), "{name}");
        }
        assert_eq!(player.flags(0), 0, "{name}");
    }
}

#[test]
fn looped_wave_repeats_only_the_end() {
    // 始めだけ、2倍の高さで鳴る。
    let data = [sine(32, 100.0).repeat(10), tone(60.0)].concat();
    let mut player = Player::new(0, wave(&data, Some(320)));
    player.start(0, STEADY);
    player.settle();
    player.run(20);
    let level = strength(&player.left, PITCH) / 256.0;
    assert!((level - 60.0).abs() < 2.0, "{level}");
    assert!(strength(&player.left, PITCH * 2.0) < 256.0);
}

#[test]
fn loud_notes_are_clipped_and_extra_channels_are_silent() {
    // 振り切れた波は、四角に近づいて、元の波より4/π倍まで大きくなる。
    for (count, level, expected) in [(12, 127.0, 161.0), (8, 10.0, 80.0), (1, 10.0, 10.0)] {
        let mut player = Player::new(count << 8, wave(&tone(level), Some(0)));
        for channel in 0..MAX_CHANNELS {
            player.start(channel, STEADY);
        }
        player.settle();
        assert_levels(player.levels(), [expected; 2], &count.to_string());
    }
}

#[test]
fn reverb_fades_to_silence() {
    for (mode, has_tail) in [(0, false), (0x7F, false), (0x80 | 0x7F, true)] {
        let mut player = Player::new(mode, wave(&tone(100.0).repeat(75), None));
        player.start(0, STEADY);
        player.run(8);
        let mut previous = f64::INFINITY;
        // 区切りが6つあるので、6画面ごとに、約半分になる。
        for round in 0..3 {
            player.run(6);
            let level = loudness(&player.left);
            assert_eq!(level > 500.0, has_tail, "{mode:X} {round}: {level}");
            assert!(level <= previous * 0.55, "{mode:X} {round}: {level}");
            previous = level;
        }
        player.run(60);
        assert!(player.is_silent(), "{mode:X}");
    }
}

#[test]
fn sound_can_be_stopped_and_resumed() {
    let mut player = Player::new(0, wave(&tone(100.0), Some(0)));
    player.start(0, STEADY);
    player.settle();
    assert_levels(player.levels(), [100.0; 2], "始め");

    player.call(0x28);
    player.settle();
    assert!(player.is_silent());
    player.call(0x29);
    player.settle();
    assert_levels(player.levels(), [100.0; 2], "再開");

    // 鳴らしながら、周波数と音量を変える。
    player.machine.cpu.regs.r[5] = 0x0007_7000;
    player.call(0x1B);
    player.settle();
    assert_levels(player.levels(), [50.0; 2], "変更");

    player.call(0x1E);
    player.settle();
    assert!(player.is_silent());
    assert_eq!(player.flags(0), 0);
}

#[test]
fn other_sounds_are_not_clipped_while_stopped() {
    let levels = [0, 127].map(|sample| {
        let mut player = Player::new(0, wave(&[sample; 64], Some(0)));
        let bus = &mut player.machine.bus;
        // GB音源の2番目の音を、440Hz で、一番大きく鳴らす。
        bus.write16(0x0400_0080, 0xFF77, N);
        let control = bus.read16(0x0400_0082, N);
        bus.write16(0x0400_0082, control | 2, N);
        bus.write16(0x0400_0068, 0xF080, N);
        bus.write16(0x0400_006C, 0x86D6, N);
        player.start(0, STEADY);
        player.settle();
        player.call(0x28);
        player.settle();
        player.run(20);
        strength(&player.left, 440.0)
    });
    assert!(levels[0] > 1000.0, "{levels:?}");
    assert!((levels[1] / levels[0] - 1.0).abs() < 0.01, "{levels:?}");
}

#[test]
fn vblank_can_interrupt_the_mixing() {
    // V-Blank の少し前の行から、作り始める。
    let mut player = Player::with_code(&INTERRUPTED_PLAYER, AREA, 155, wave(&tone(100.0), Some(0)));
    player.run_frame();
    for channel in 0..8 {
        let (right, left) = (32, 32);
        player.start(
            channel,
            Note {
                right,
                left,
                ..STEADY
            },
        );
    }
    for _ in 0..4 {
        player.run_frame();
    }
    player.left.clear();
    for _ in 0..30 {
        player.run_frame();
        assert_eq!(player.machine.bus.read32(AREA, N), IDENT_BUSY);
    }
    let level = strength(&player.left, PITCH);
    // 音量の端数は切り捨てるので、8音を合わせても、100より少し小さい。
    assert!((level / 25_600.0 - 1.0).abs() < 0.05, "{level}");
    // 途切れると、ほかの高さの音が混ざる。
    let noise = loudness(&player.left).powi(2) - level.powi(2) / 2.0;
    let noise = noise.max(0.0).sqrt();
    assert!(noise < level * 0.1, "{noise}");
}

#[test]
fn registers_are_kept() {
    let numbers = [0x1A, 0x1B, 0x1D, 0x1C, 0x1E, 0x28, 0x29];
    let code = numbers.map(|number| 0xEF00_0000 | number << 16);
    let mut player = Player::with_code(&code, 0, 0, wave(&tone(100.0), Some(0)));
    for number in numbers {
        let regs = &mut player.machine.cpu.regs;
        regs.r[0] = match number {
            0x1A => AREA,
            // 残響・12音・音量・周波数・細かさを、すべて変える。
            0x1B => 0x0095_7CFF,
            _ => 0,
        };
        for index in (2..13).chain([14]) {
            regs.r[index] = 0x1111_1111 * index as u32;
        }
        let before = regs.clone();
        player.machine.step();
        while player.machine.cpu.regs.r[15] < 0x4000 {
            player.machine.step();
        }
        let after = &player.machine.cpu.regs;
        assert_eq!(after.r[2], before.r[2], "{number:X}");
        assert_eq!(after.r[4..15], before.r[4..15], "{number:X}");
        assert_eq!(after.cpsr() & 0xFF, before.cpsr() & 0xFF, "{number:X}");
        match number {
            0x1B => (0..MAX_CHANNELS).for_each(|channel| player.start(channel, STEADY)),
            // 音を作るところまで、進んでいる。
            0x1C => assert_eq!(player.flags(0), 2),
            _ => (),
        }
    }
}

#[test]
fn mode_sets_the_resolution() {
    for (mode, expected) in [(0, 0x4200), (8 << 20, 0x0200), (11 << 20, 0xC200)] {
        let mut player = Player::new(mode, wave(&tone(0.0), None));
        assert_eq!(player.machine.bus.read16(0x0400_0088, N), expected);
    }
}

#[test]
fn unusable_work_area_is_ignored() {
    for area in [0, 2, 0x0300_0002, 0x0400_0000, 0x0800_0000] {
        let mut player = Player::with_area(area, 0, Vec::new());
        player.run(4);
        assert_eq!(player.machine.bus.read32(0x0300_7FF0, N), 0);
        assert!(player.is_silent());
    }
}

#[test]
fn work_area_is_not_exceeded() {
    // 0300_7FF0 のほかに、作業領域の外へは書かない。
    let size = channel_address(MAX_CHANNELS) - AREA + 2 * BUFFER_SIZE;
    let area = 0x0200_1000;
    for rate in 1..=12 {
        let mut player = Player::with_area(area, rate << 16 | 0xFF, Vec::new());
        for address in [area - 4, area + size] {
            player.machine.bus.write32(address, 0x1234_5678, N);
        }
        player.run(8);
        for address in [area - 4, area + size] {
            assert_eq!(player.machine.bus.read32(address, N), 0x1234_5678);
        }
    }
}
