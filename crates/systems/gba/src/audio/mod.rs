//! 音。GB と同じ4つの音と、録音した音を流す2つの通り道を混ぜて、左右のサンプルにする。
//!
//! 実機は、混ぜた音を SOUNDBIAS で選んだ細かさに丸めて出す。ここでは丸めない。

mod fifo;

use cartbox_gb_sound::{Model, Output, Sound, TICKS_PER_SECOND, TICKS_PER_STEP};

use crate::CYCLES_PER_SECOND;
use fifo::Fifo;

pub use cartbox_gb_sound::SAMPLE_RATE;

/// 4つの音を1回進めるクロック数。
const CLOCKS_PER_TICK: u64 = CYCLES_PER_SECOND / TICKS_PER_SECOND as u64;

/// 混ぜた音の、まん中の高さ。出口は 0〜3FF で、上下に同じだけ振れる。
const CENTER: i32 = 0x200;

const SOUNDCNT_H: u32 = 0x82;
const SOUNDBIAS: u32 = 0x88;
const WAVE_RAM: u32 = 0x90;

const SOUNDCNT_H_READABLE: u16 = 0x770F;
const SOUNDBIAS_MASK: u16 = 0xC3FE;

/// 060h からの番地にある、GB のレジスタの下位の番地。0は、何も無い番地。
const GB_REGISTERS: [u8; 0x26] = [
    0x10, 0, 0x11, 0x12, 0x13, 0x14, 0, 0, // 1番目
    0x16, 0x17, 0, 0, 0x18, 0x19, 0, 0, // 2番目
    0x1A, 0, 0x1B, 0x1C, 0x1D, 0x1E, 0, 0, // 3番目
    0x20, 0x21, 0, 0, 0x22, 0x23, 0, 0, // 4番目
    0x24, 0x25, 0, 0, 0x26, 0, // 全体
];

pub struct Audio {
    sound: Sound,
    fifos: [Fifo; 2],
    /// 混ぜ方（SOUNDCNT_H）。
    control: u16,
    bias: u16,
    /// ここまで進めた回数。電源を入れてからのクロック数を [`CLOCKS_PER_TICK`] で割ったもの。
    ticks: u64,
    output: Output,
}

impl Audio {
    /// 起動プログラムが終わった状態。
    pub fn after_boot() -> Self {
        Self {
            sound: Sound::new(Model::Advance),
            fifos: Default::default(),
            control: 0,
            bias: CENTER as u16,
            ticks: 0,
            output: Output::new(CENTER),
        }
    }

    /// 前に [`Audio::clear_samples`] を呼んでから出た音。左右交互。
    pub fn samples(&self) -> &[i16] {
        self.output.samples()
    }

    pub fn clear_samples(&mut self) {
        self.output.clear();
    }

    /// `now` の時刻まで、音を出す。レジスタを変える前と、状態を読む前に呼ぶ。
    pub fn catch_up(&mut self, now: u64) {
        let end = now / CLOCKS_PER_TICK;
        // 途中では、2つの通り道の高さは変わらない。
        let streams = self.streams();
        while self.ticks < end {
            self.ticks += 1;
            self.sound.tick();
            if self.ticks.is_multiple_of(TICKS_PER_STEP.into()) {
                self.sound.tick_step();
            }
            self.output.push(self.mix(streams));
        }
    }

    /// 書き込み専用のレジスタでは `None`。
    pub fn read(&self, address: u32) -> Option<u16> {
        let byte = |address| u16::from(self.read_gb(address));
        match address {
            SOUNDCNT_H => Some(self.control & SOUNDCNT_H_READABLE),
            SOUNDBIAS => Some(self.bias),
            0x8C.. if address < WAVE_RAM => None,
            0xA0.. => None,
            _ => Some(byte(address) | byte(address + 1) << 8),
        }
    }

    /// `mask` のビットだけを書く。
    pub fn write(&mut self, address: u32, value: u16, mask: u16) {
        match address {
            SOUNDCNT_H => {
                self.control = self.control & !mask | value & mask;
                for (index, fifo) in self.fifos.iter_mut().enumerate() {
                    if value & mask & 0x0800 << (4 * index) != 0 {
                        fifo.clear();
                    }
                }
            }
            SOUNDBIAS => self.bias = (self.bias & !mask | value & mask) & SOUNDBIAS_MASK,
            _ => {
                for (offset, value) in (0..).zip(value.to_le_bytes()) {
                    if mask >> (8 * offset) & 0xFF != 0
                        && let Some(register) = gb_register(address + offset)
                    {
                        self.sound.write(register, value);
                    }
                }
                if !self.sound.is_on() {
                    self.fifos = Default::default();
                }
            }
        }
    }

    /// 通り道の `index` 番目（A・B の順）に、音を足す。電源を切っている間は、たまらない。
    pub fn write_fifo(&mut self, index: usize, value: u32, mask: u32) {
        if self.sound.is_on() {
            self.fifos[index].write(value, mask);
        }
    }

    /// タイマーがあふれたので、通り道の音を進める。`timers` は、ビットごとのタイマー。
    /// 続きを頼む通り道を、ビットごとに返す。
    pub fn advance_fifos(&mut self, timers: u8, now: u64) -> u8 {
        if !self.sound.is_on() || timers & 3 == 0 {
            return 0;
        }
        self.catch_up(now);
        let mut requests = 0;
        for (index, fifo) in self.fifos.iter_mut().enumerate() {
            let timer = self.control >> (10 + 4 * index) & 1;
            if timers >> timer & 1 != 0 && fifo.advance() {
                requests |= 1 << index;
            }
        }
        requests
    }

    /// 2つの通り道が、いま鳴らしている高さ。
    #[cfg(test)]
    pub fn stream_samples(&self) -> [i8; 2] {
        [0, 1].map(|index: usize| self.fifos[index].sample())
    }

    fn read_gb(&self, address: u32) -> u8 {
        gb_register(address).map_or(0, |register| self.sound.read(register))
    }

    /// 左と右の、2つの通り道を合わせた高さ。
    fn streams(&self) -> [i32; 2] {
        // 左は9ビット目、右は8ビット目から。
        [9, 8].map(|side| {
            let samples = self.fifos.iter().enumerate();
            let on = samples.filter(|(index, _)| self.control >> (side + 4 * index) & 1 != 0);
            on.map(|(index, fifo)| {
                let is_full = self.control >> (2 + index) & 1 != 0;
                i32::from(fifo.sample()) * if is_full { 4 } else { 2 }
            })
            .sum()
        })
    }

    /// 左と右の波の高さ。まん中が0になる。
    fn mix(&self, streams: [i32; 2]) -> [i32; 2] {
        let bias = i32::from(self.bias & 0x3FF);
        let clip = |level: i32| (level + bias).clamp(0, 0x3FF) - CENTER;
        if !self.sound.is_on() {
            return [clip(0); 2];
        }
        // 3は、使ってはいけない設定。
        let quarters = [1, 2, 4, 0][usize::from(self.control & 3)];
        let sides = self.sound.mix(self.sound.swings());
        [0, 1].map(|side| clip(sides[side] * quarters / 4 + streams[side]))
    }
}

/// `address` にある GB のレジスタ。
fn gb_register(address: u32) -> Option<u16> {
    let low = match address {
        WAVE_RAM..=0x9F => 0x30 + (address - WAVE_RAM) as u8,
        _ => *GB_REGISTERS.get(address.checked_sub(0x60)? as usize)?,
    };
    (low != 0).then_some(0xFF00 | u16::from(low))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOUNDCNT_X: u32 = 0x84;

    /// 音の電源を入れ、書き込みを順に行う。
    fn audio(writes: &[(u32, u16)]) -> Audio {
        let mut audio = Audio::after_boot();
        audio.write(SOUNDCNT_X, 0x80, 0xFFFF);
        for (address, value) in writes {
            audio.write(*address, *value, 0xFFFF);
        }
        audio
    }

    /// 0.5秒分の左右のサンプル。1024クロック（16384Hz）ごとに、タイマー0があふれる。
    /// 通り道に続きを頼まれたら、`next` が作る音を足す。
    fn play(audio: &mut Audio, stream: usize, mut next: impl FnMut() -> i8) -> [Vec<i16>; 2] {
        audio.clear_samples();
        let start = audio.ticks * CLOCKS_PER_TICK;
        for now in (start..start + CYCLES_PER_SECOND / 2).step_by(1024) {
            if audio.advance_fifos(1, now) >> stream & 1 != 0 {
                for _ in 0..4 {
                    let word = [(); 4].map(|()| next() as u8);
                    audio.write_fifo(stream, u32::from_le_bytes(word), u32::MAX);
                }
            }
        }
        audio.catch_up(start + CYCLES_PER_SECOND / 2);
        [0, 1].map(|side| {
            let samples = audio.samples().iter().skip(side);
            samples.step_by(2).copied().collect()
        })
    }

    /// 波の振れが、出口の幅に対して `level` 倍で、高さが `pitch` Hz であることを確かめる。
    /// 鳴らし始めのずれが収まってからの、0.4秒分を調べる。
    fn assert_wave(samples: &[i16], level: f64, pitch: f64, name: &str) {
        assert_eq!(samples.len(), 24_000);
        let samples = &samples[SAMPLE_RATE as usize / 10..];
        let peak = samples.iter().map(|sample| i32::from(*sample).abs()).max();
        // 角ばった波は、出口の特性で、少し大きめに振れる。
        let expected = level * f64::from(i16::MAX);
        let range = expected * 0.95..=expected * 1.4;
        let peak = f64::from(peak.unwrap());
        assert!(range.contains(&peak), "{name}: 振れ {peak}");
        if level > 0.0 {
            let rises = samples
                .windows(2)
                .filter(|pair| pair[0] < 0 && pair[1] >= 0);
            let rises = rises.count() as f64;
            assert!((rises - 0.4 * pitch).abs() <= 1.5, "{name}: {rises}回");
        }
    }

    fn silence() -> i8 {
        0
    }

    const LEFT_AND_RIGHT: u16 = 0xFF77;
    /// 2番目の音を、440Hz・一番大きな音量で鳴らす。
    const TONE: [(u32, u16); 3] = [(0x80, LEFT_AND_RIGHT), (0x68, 0xF080), (0x6C, 0x86D6)];

    #[test]
    fn tones_have_the_requested_pitch_and_volume() {
        for (control, expected) in [(0, 0.25), (1, 0.5), (2, 1.0), (3, 0.0)] {
            let mut audio = audio(&TONE);
            audio.write(SOUNDCNT_H, control, 0xFFFF);
            for side in play(&mut audio, 0, silence) {
                // 1つの音は、出口の幅の約4分の1まで振れる。
                let level = 120.0 / 512.0 * expected;
                assert_wave(&side, level, 440.0, &control.to_string());
            }
        }
    }

    #[test]
    fn streams_play_the_given_samples() {
        for (stream, control, expected) in [
            (0, 0x0300, [0.25, 0.25]),
            (0, 0x0304, [0.5, 0.5]),
            (0, 0x0204, [0.5, 0.0]),
            (0, 0x0104, [0.0, 0.5]),
            (1, 0x3000, [0.25, 0.25]),
            (1, 0x2008, [0.5, 0.0]),
            (0, 0x0000, [0.0, 0.0]),
            // 1番のタイマーで進める設定なので、鳴らない。
            (0, 0x0704, [0.0, 0.0]),
        ] {
            let mut audio = audio(&[(SOUNDCNT_H, control)]);
            // 半分の高さの、32個で1周する四角い波。16384Hz で進めると、512Hz になる。
            let mut index = 0;
            let square = || {
                index += 1;
                if index % 32 < 16 { 64 } else { -64 }
            };
            let sides = play(&mut audio, stream, square);
            for (side, expected) in sides.iter().zip(expected) {
                assert_wave(side, expected, 512.0, &format!("{control:04X}"));
            }
        }
    }

    #[test]
    fn stream_settings_are_separate() {
        // 混ぜ方、あふれたタイマー、左右の高さ。
        for (control, timers, expected) in [
            (0x330C, 1, 12),
            // 片方だけ、ためた音を捨てる。
            (0x3B0C, 1, 8),
            (0xB30C, 1, 4),
            // 2つ目の通り道だけ、1番のタイマーで進める。
            (0x730C, 1, 4),
            (0x730C, 2, 8),
        ] {
            let mut audio = audio(&[]);
            audio.write_fifo(0, 1, u32::MAX);
            audio.write_fifo(1, 2, u32::MAX);
            audio.write(SOUNDCNT_H, control, 0xFFFF);
            audio.advance_fifos(timers, 0);
            assert_eq!(audio.streams(), [expected; 2], "{control:04X} {timers}");
        }
    }

    #[test]
    fn loud_sounds_are_clipped() {
        // 2つの通り道を、どちらも一番大きくする。
        let mut audio = audio(&[(SOUNDCNT_H, 0x330C)]);
        for index in [0, 1] {
            audio.write_fifo(index, 0x807F_807F, u32::MAX);
        }
        let mut levels = Vec::new();
        for _ in 0..2 {
            audio.advance_fifos(1, 0);
            levels.push(audio.mix(audio.streams()));
        }
        assert_eq!(levels, [[0x1FF; 2], [-0x200; 2]]);
        // まん中をずらすと、振れる幅も変わる。
        audio.write(SOUNDBIAS, 0x0100, 0xFFFF);
        assert_eq!(audio.mix([0x200; 2]), [0x100; 2]);
    }

    #[test]
    fn nothing_sounds_while_off() {
        let mut audio = audio(&TONE);
        audio.write(SOUNDCNT_H, 0x330E, 0xFFFF);
        audio.write_fifo(0, 0x7F7F_7F7F, u32::MAX);
        audio.advance_fifos(1, 0);
        audio.write(SOUNDCNT_X, 0, 0xFFFF);
        assert_eq!(audio.advance_fifos(1, 100), 0);
        for side in play(&mut audio, 0, silence) {
            assert!(side.iter().all(|sample| *sample == 0));
        }
        // 混ぜ方の設定は残る。
        assert_eq!(audio.read(SOUNDCNT_H), Some(0x330E));
        assert_eq!(audio.read(0x80), Some(0));
        // 入れ直しても、前に鳴らしていた高さには戻らない。
        audio.write(SOUNDCNT_X, 0x80, 0xFFFF);
        assert_eq!(audio.streams(), [0; 2]);
    }

    #[test]
    fn registers_read_the_documented_bits() {
        let mut audio = audio(&[]);
        for (address, expected) in [
            (0x60, 0x007F),
            (0x62, 0xFFC0),
            (0x64, 0x4000),
            (0x66, 0),
            (0x68, 0xFFC0),
            (0x6A, 0),
            (0x6C, 0x4000),
            (0x6E, 0),
            (0x70, 0x00E0),
            (0x72, 0xE000),
            (0x74, 0x4000),
            (0x76, 0),
            (0x78, 0xFF00),
            (0x7A, 0),
            (0x7C, 0x40FF),
            (0x7E, 0),
            (0x80, 0xFF77),
            (0x82, 0x770F),
            (0x86, 0),
            (0x88, 0xC3FE),
            (0x8A, 0),
        ] {
            audio.write(address, 0xFFFF, 0xFFFF);
            assert_eq!(audio.read(address), Some(expected), "{address:02X}");
        }
        for address in [0x8C, 0x8E, 0xA0, 0xA2, 0xA4, 0xA6] {
            assert_eq!(audio.read(address), None, "{address:02X}");
        }
        audio.write(0x90, 0x1234, 0xFF00);
        // 鳴らすほうに選んだメモリは、CPU からは見えない。
        assert_eq!(audio.read(0x90), Some(0x1200));
        audio.write(0x70, 0x0000, 0xFFFF);
        assert_eq!(audio.read(0x90), Some(0));
    }

    #[test]
    fn active_sounds_are_visible() {
        let mut audio = audio(&TONE);
        assert_eq!(audio.read(SOUNDCNT_X), Some(0x82));
        // 長さを決めると、時間がたつと止まる。
        audio.write(0x68, 0xF0BF, 0xFFFF);
        audio.write(0x6C, 0xC6D6, 0xFFFF);
        audio.catch_up(CYCLES_PER_SECOND / 100);
        assert_eq!(audio.read(SOUNDCNT_X), Some(0x80));
    }
}
