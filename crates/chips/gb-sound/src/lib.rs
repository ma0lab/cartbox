//! GB と GBA にある、4つの音を出す部品。
//!
//! レジスタの番地は、GB のもので表す。左右への振り分けと音量は、ここで決める。
//! 4つの音の高さの表し方は、機種ごとに違うので、機種の側で決めて [`Sound::mix`] に渡す。

mod envelope;
mod length;
mod noise;
mod output;
mod square;
mod wave;

use length::Length;
use noise::Noise;
pub use output::{Output, SAMPLE_RATE};
use square::Square;
use wave::Wave;

/// 1秒に [`Sound::tick`] を呼ぶ回数。
pub const TICKS_PER_SECOND: u32 = 1_048_576;
/// [`Sound::tick_step`] を呼ぶ間隔。1秒に512回になる。
pub const TICKS_PER_STEP: u32 = TICKS_PER_SECOND / 512;

const FIRST: u16 = 0xFF10;
const NR50: u16 = 0xFF24;
const NR51: u16 = 0xFF25;
const NR52: u16 = 0xFF26;
const WAVE_RAM: u16 = 0xFF30;

/// NR10〜NR51 の数。
const REGISTERS: usize = 0x16;

/// NR10〜NR51 を GB で読んだときに、必ず1になるビット。
const UNREADABLE: [u8; REGISTERS] = [
    0x80, 0x3F, 0x00, 0xFF, 0xBF, // 1番目
    0xFF, 0x3F, 0x00, 0xFF, 0xBF, // 2番目
    0x7F, 0xFF, 0x9F, 0xFF, 0xBF, // 3番目
    0xFF, 0xFF, 0x00, 0x00, 0xBF, // 4番目
    0x00, 0x00, // 全体
];

/// NR10〜NR51 を GBA で読んだときに、書いた値が見えるビット。残りは0になる。
const ADVANCE_READABLE: [u8; REGISTERS] = [
    0x7F, 0xC0, 0xFF, 0x00, 0x40, // 1番目
    0x00, 0xC0, 0xFF, 0x00, 0x40, // 2番目
    0xE0, 0x00, 0xE0, 0x00, 0x40, // 3番目
    0x00, 0x00, 0xFF, 0xFF, 0x40, // 4番目
    0x77, 0xFF, // 全体
];

/// GBカラーの起動直後の、波の形のメモリ。
const COLOR_WAVE_RAM: [u8; 16] = [
    0x00, 0xFF, 0x00, 0xFF, 0x00, 0xFF, 0x00, 0xFF, 0x00, 0xFF, 0x00, 0xFF, 0x00, 0xFF, 0x00, 0xFF,
];

/// 部品の入っている本体。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    /// 初代 GB。
    Original,
    /// GBカラー。
    Color,
    /// GBA。
    Advance,
}

pub struct Sound {
    model: Model,
    is_on: bool,
    /// NR10〜NR51 に書かれた値。
    registers: [u8; REGISTERS],
    square1: Square,
    square2: Square,
    wave: Wave,
    noise: Noise,
    /// 次に進める段（0〜7）。長さ・高さ・音量の変化を、決まった段で進める。
    step: u8,
}

impl Sound {
    /// 電源を切った状態。
    pub fn new(model: Model) -> Self {
        let wave_ram = match model {
            Model::Color => COLOR_WAVE_RAM,
            Model::Original | Model::Advance => [0; 16],
        };
        Self {
            model,
            is_on: false,
            registers: [0; REGISTERS],
            square1: Square::new(Length::new(64)),
            square2: Square::new(Length::new(64)),
            wave: Wave::new(model, Length::new(256), [wave_ram; 2]),
            noise: Noise::new(Length::new(64)),
            step: 0,
        }
    }

    /// GB が、起動音を鳴らし終えた状態。
    pub fn after_boot(model: Model) -> Self {
        let mut sound = Self::new(model);
        for (address, value) in [
            (NR52, 0x80),
            (0xFF11, 0x80),
            (0xFF12, 0xF3),
            (0xFF13, 0xC1),
            (0xFF14, 0x87),
            (NR50, 0x77),
            (NR51, 0xF3),
        ] {
            sound.write(address, value);
        }
        // 起動音が消えるまで、音量を下げる。
        for _ in 0..15 * 3 {
            sound.square1.envelope.tick();
        }
        sound
    }

    pub fn is_on(&self) -> bool {
        self.is_on
    }

    /// 1秒に [`TICKS_PER_SECOND`] 回進める。
    pub fn tick(&mut self) {
        self.square1.tick();
        self.square2.tick();
        self.wave.tick();
        self.noise.tick();
    }

    /// 1秒に512回進める。
    pub fn tick_step(&mut self) {
        if !self.is_on {
            return;
        }
        if self.step.is_multiple_of(2) {
            self.square1.tick_length();
            self.square2.tick_length();
            self.wave.tick_length();
            self.noise.tick_length();
        }
        if matches!(self.step, 2 | 6) {
            self.square1.tick_sweep();
        }
        if self.step == 7 {
            self.square1.envelope.tick();
            self.square2.envelope.tick();
            self.noise.envelope.tick();
        }
        self.step = (self.step + 1) & 7;
    }

    pub fn read(&self, address: u16) -> u8 {
        let is_advance = self.model == Model::Advance;
        match address {
            FIRST..=NR51 => {
                let index = usize::from(address - FIRST);
                if is_advance {
                    self.registers[index] & ADVANCE_READABLE[index]
                } else {
                    self.registers[index] | UNREADABLE[index]
                }
            }
            NR52 => {
                let active = [
                    self.square1.is_active(),
                    self.square2.is_active(),
                    self.wave.is_active(),
                    self.noise.is_active(),
                ];
                let unused = if is_advance { 0 } else { 0x70 };
                active.into_iter().enumerate().fold(
                    u8::from(self.is_on) << 7 | unused,
                    |value, (bit, active)| value | u8::from(active) << bit,
                )
            }
            WAVE_RAM.. => self.wave.read_ram(usize::from(address - WAVE_RAM)),
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, address: u16, value: u8) {
        match address {
            FIRST..=NR51 if self.is_on => {
                self.registers[usize::from(address - FIRST)] = value;
                self.write_channel(address, value);
            }
            FIRST..=NR51 => self.write_while_off(address, value),
            NR52 => self.set_power(value & 0x80 != 0),
            WAVE_RAM..=0xFF3F => self.wave.write_ram(usize::from(address - WAVE_RAM), value),
            _ => {}
        }
    }

    /// 初代 GB では、電源を切っていても、長さだけは書ける。
    fn write_while_off(&mut self, address: u16, value: u8) {
        if self.model != Model::Original {
            return;
        }
        match address {
            0xFF11 => self.square1.length.set(value),
            0xFF16 => self.square2.length.set(value),
            0xFF1B => self.wave.length.set(value),
            0xFF20 => self.noise.length.set(value),
            _ => {}
        }
    }

    fn write_channel(&mut self, address: u16, value: u8) {
        let extra_length = !self.step.is_multiple_of(2);
        match address {
            0xFF10..=0xFF14 => self.square1.write(address - 0xFF10, value, extra_length),
            0xFF16..=0xFF19 => self.square2.write(address - 0xFF15, value, extra_length),
            0xFF1A..=0xFF1E => self.wave.write(address - 0xFF1A, value, extra_length),
            0xFF20..=0xFF23 => self.noise.write(address - 0xFF1F, value, extra_length),
            _ => {}
        }
    }

    fn set_power(&mut self, is_on: bool) {
        if self.is_on && !is_on {
            self.registers = [0; REGISTERS];
            let length = |length: Length| length.powered_off(self.model);
            self.square1 = Square::new(length(self.square1.length));
            self.square2 = Square::new(length(self.square2.length));
            self.wave = Wave::new(self.model, length(self.wave.length), self.wave.ram());
            self.noise = Noise::new(length(self.noise.length));
        }
        if !self.is_on && is_on {
            self.step = 0;
        }
        self.is_on = is_on;
    }

    /// 4つの音の、今の高さ（0〜15）。音の出口が切れているものは `None`。
    pub fn levels(&self) -> [Option<u8>; 4] {
        [
            self.square1.level(),
            self.square2.level(),
            self.wave.level(),
            self.noise.level(),
        ]
    }

    /// 4つの音の、波のまん中を0にした高さ（-15〜15）。鳴っていないものは0。
    pub fn swings(&self) -> [i32; 4] {
        [
            self.square1.swing(),
            self.square2.swing(),
            self.wave.swing(),
            self.noise.swing(),
        ]
    }

    /// 4つの音の高さを、左と右に振り分けて足し、それぞれの音量（1〜8）を掛ける。
    pub fn mix(&self, heights: [i32; 4]) -> [i32; 2] {
        let volume = self.registers[usize::from(NR50 - FIRST)];
        let panning = self.registers[usize::from(NR51 - FIRST)];
        // 上位4ビットが左、下位4ビットが右。
        [4, 0].map(|side| {
            let played = heights.iter().enumerate();
            let sum: i32 = played
                .filter(|(channel, _)| panning >> (side + channel) & 1 != 0)
                .map(|(_, height)| height)
                .sum();
            sum * (i32::from(volume >> side & 7) + 1)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// すべて消した状態から、書き込みを順に行う。
    fn sound_of(model: Model, writes: &[(u16, u8)]) -> Sound {
        let mut sound = Sound::new(model);
        for (address, value) in [(NR52, 0x80), (NR50, 0x77), (NR51, 0xFF)] {
            sound.write(address, value);
        }
        for (address, value) in writes {
            sound.write(*address, *value);
        }
        sound
    }

    fn sound(writes: &[(u16, u8)]) -> Sound {
        sound_of(Model::Original, writes)
    }

    #[test]
    fn duty_changes_the_width_of_the_wave() {
        for (duty, eighths) in [(0x00, 1), (0x40, 2), (0x80, 4), (0xC0, 6)] {
            let mut sound = sound(&[(0xFF11, duty), (0xFF12, 0xF0), (0xFF14, 0x87)]);
            let mut high = 0;
            for _ in 0..8 * 256 {
                high += u32::from(sound.square1.level() == Some(15));
                sound.tick();
            }
            assert_eq!(high, eighths * 256, "{duty:02X}");
        }
    }

    #[test]
    fn envelope_changes_the_volume() {
        // 音量の設定、進める回数、そのあとの音量。
        for (setting, ticks, volume) in [
            (0xF1, 1, 14),
            (0xF1, 20, 0),
            (0x0A, 1, 0),
            (0x0A, 2, 1),
            (0x09, 20, 15),
            (0x58, 20, 5),
            (0xF7, 6, 15),
            (0xF7, 7, 14),
        ] {
            let mut sound = sound(&[(0xFF17, setting), (0xFF19, 0x80)]);
            // 音量は8段に1回だけ変わる。
            for _ in 0..ticks * 8 {
                sound.tick_step();
            }
            let actual = sound.square2.envelope.volume();
            assert_eq!(actual, volume, "{setting:02X} {ticks}");
        }
    }

    #[test]
    fn rewriting_the_envelope_raises_the_volume() {
        // 鳴らしたときの設定、続けて書く設定、書く回数、そのあとの音量。
        for (setting, value, count, volume) in [
            (0x58, 0x08, 1, 6),
            (0x58, 0x08, 10, 15),
            (0x58, 0x08, 11, 0),
            (0x50, 0x50, 1, 5),
        ] {
            let mut sound = sound(&[(0xFF17, setting), (0xFF19, 0x80)]);
            for _ in 0..count {
                sound.write(0xFF17, value);
            }
            let actual = sound.square2.envelope.volume();
            assert_eq!(actual, volume, "{setting:02X} {value:02X} {count}");
        }
    }

    #[test]
    fn noise_repeats_after_the_expected_length() {
        for (setting, length) in [(0x00, 32_767), (0x08, 127)] {
            let mut sound = sound(&[(0xFF21, 0xF0), (0xFF22, setting), (0xFF23, 0x80)]);
            let mut levels = Vec::new();
            for _ in 0..length * 2 {
                // 一番速い設定では、2サイクルごとに進む。
                sound.tick();
                sound.tick();
                levels.push(sound.noise.level());
            }
            let (first, second) = levels.split_at(length);
            // 短い並びは、最初の7個を過ぎてから繰り返す。
            assert_eq!(first[7..], second[7..], "{setting:02X}");
            let highs = first.iter().filter(|level| **level == Some(15)).count();
            assert_eq!(highs.abs_diff(length / 2), 0, "{setting:02X}");
        }
    }

    #[test]
    fn noise_speed_follows_the_setting() {
        for (setting, cycles) in [
            (0x00, 2),
            (0x01, 4),
            (0x07, 28),
            (0x13, 24),
            (0xD0, 2 << 13),
        ] {
            let mut sound = sound(&[(0xFF21, 0xF0), (0xFF22, setting), (0xFF23, 0x80)]);
            let before = sound.noise.level();
            // 最初の15回は、同じ高さが続く。
            for _ in 0..15 * cycles - 1 {
                sound.tick();
            }
            assert_eq!(sound.noise.level(), before, "{setting:02X}");
            sound.tick();
            assert_ne!(sound.noise.level(), before, "{setting:02X}");
        }
    }

    #[test]
    fn noise_speeds_up_at_once() {
        let mut sound = sound(&[(0xFF21, 0xF0), (0xFF22, 0xD0), (0xFF23, 0x80)]);
        let before = sound.noise.level();
        sound.write(0xFF22, 0x00);
        // 最初の15回は同じ高さが続き、一番速い設定では、2サイクルごとに進む。
        for _ in 0..15 * 2 {
            sound.tick();
        }
        assert_ne!(sound.noise.level(), before);
    }

    /// 3番目の音の、これから出る高さ。同じ高さが続く間は、1つにまとめる。
    fn wave_swings(sound: &mut Sound, count: usize) -> Vec<i32> {
        let mut swings = Vec::new();
        while swings.len() < count {
            sound.tick();
            let swing = sound.swings()[2];
            if swings.last() != Some(&swing) {
                swings.push(swing);
            }
        }
        swings
    }

    /// 2つのメモリに、`0, 1, …, 15` を2回ずつと、`15, 14, …, 0` を2回ずつ入れる。
    fn advance_wave(control: u8, volume: u8) -> Sound {
        let mut sound = sound_of(Model::Advance, &[]);
        for bank in [0, 1] {
            // 鳴らしていないほうに書く。
            sound.write(0xFF1A, (bank ^ 1) << 6);
            for index in 0..16_u8 {
                let high = index % 8 * 2;
                let digits = high << 4 | (high + 1);
                let value = if bank == 0 { digits } else { !digits };
                sound.write(WAVE_RAM + u16::from(index), value);
            }
        }
        for (address, value) in [
            (0xFF1A, 0x80 | control),
            (0xFF1C, volume),
            (0xFF1D, 0x00),
            (0xFF1E, 0x80),
        ] {
            sound.write(address, value);
        }
        sound
    }

    #[test]
    fn advance_plays_the_selected_wave_memories() {
        let up: Vec<i32> = (0..16).map(|digit| 2 * digit - 15).collect();
        let down: Vec<i32> = up.iter().rev().copied().collect();
        for (control, expected) in [
            (0x00, [&up, &up, &up, &up]),
            (0x40, [&down, &down, &down, &down]),
            // 選んだほうから始めて、続けて鳴らす。
            (0x20, [&up, &up, &down, &down]),
            (0x60, [&down, &down, &up, &up]),
        ] {
            let expected: Vec<i32> = expected.into_iter().flatten().copied().collect();
            let mut expected: Vec<i32> = expected.repeat(2);
            expected.dedup();
            let mut sound = advance_wave(control, 0x20);
            // 最初の1個は、前に読んだものが出る。
            let swings = wave_swings(&mut sound, 80);
            let start = swings
                .iter()
                .position(|swing| *swing == expected[1])
                .unwrap();
            assert_eq!(swings[start..60], expected[1..61 - start], "{control:02X}");
        }
    }

    #[test]
    fn advance_has_a_three_quarters_volume() {
        for (volume, peak) in [(0x00, 0), (0x20, 15), (0x40, 7), (0x60, 3), (0x80, 11)] {
            let mut sound = advance_wave(0x00, volume);
            let mut highest = 0;
            for _ in 0..40_000 {
                sound.tick();
                highest = highest.max(sound.swings()[2]);
            }
            assert_eq!(highest, peak, "{volume:02X}");
        }
        // GB では、上のビットは無視する。
        let mut sound = sound(&[(0xFF1A, 0x80), (0xFF1C, 0x80), (0xFF1E, 0x80)]);
        sound.tick();
        assert_eq!(sound.swings()[2], 0);
    }

    #[test]
    fn swings_are_centered() {
        let mut sound = sound(&[(0xFF11, 0x80), (0xFF12, 0xA0), (0xFF14, 0x87)]);
        let swings: Vec<i32> = (0..8 * 256)
            .map(|_| {
                sound.tick();
                sound.swings()[0]
            })
            .collect();
        assert_eq!(swings.iter().sum::<i32>(), 0);
        assert!(swings.iter().all(|swing| swing.abs() == 10));
        // 出口はつながっていても、鳴っていない。
        assert_eq!((sound.levels()[1], sound.swings()[1]), (None, 0));
        sound.write(0xFF17, 0xF0);
        assert_eq!((sound.levels()[1], sound.swings()[1]), (Some(0), 0));
    }

    #[test]
    fn advance_reads_only_the_documented_bits() {
        let mut sound = sound_of(Model::Advance, &[]);
        for address in FIRST..=NR51 {
            sound.write(address, 0xFF);
        }
        let read: Vec<u8> = (FIRST..=NR51).map(|address| sound.read(address)).collect();
        assert_eq!(read, ADVANCE_READABLE);
        assert_eq!(sound.read(NR52) & 0xF0, 0x80);
        sound.write(NR52, 0);
        assert_eq!(sound.read(NR52), 0);
        assert!((FIRST..=NR51).all(|address| sound.read(address) == 0));
    }
}
