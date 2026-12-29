//! 24ある音の1つ。圧縮された録音を、決めた速さと大きさで鳴らす。

use super::adpcm::{BLOCK_SAMPLES, History, Method};
use super::envelope::{Counter, Slope, Volume};
use super::interpolation::interpolate;
use super::memory::{Memory, UNIT};
use super::scale;

/// 1つの音のレジスタの数。
pub const REGISTERS: usize = 8;
const PITCH: usize = 2;
const START: usize = 3;
const ATTACK: usize = 4;
const SUSTAIN: usize = 5;
/// いまの大きさ。
const LEVEL: usize = 6;
/// 終わりまで鳴らしたあとに戻る番地。
const LOOP: usize = 7;

/// 録音のひとまとまり。先頭の1語が、ほどき方と印。
const BLOCK_WORDS: usize = 8;
/// 間をつなぐのに使う、前のまとまりの値の数。
const OLD_SAMPLES: usize = 3;

/// まとまりの印。
const FLAG_END: u8 = 1 << 0;
const FLAG_REPEAT: u8 = 1 << 1;
const FLAG_START: u8 = 1 << 2;

/// 1サンプルの間に、録音を1つ進める速さ。
const NORMAL_PITCH: u32 = 1 << 12;
const MAX_PITCH: u32 = 4 * NORMAL_PITCH;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    Attack,
    Decay,
    Sustain,
    #[default]
    Release,
}

pub struct Voice {
    /// 鳴らしているまとまりの番地と印。
    block: usize,
    flags: u8,
    history: History,
    /// 前のまとまりの終わりと、いまのまとまり。
    samples: [i16; OLD_SAMPLES + BLOCK_SAMPLES],
    /// まとまりの中の位置。1つ分が [`NORMAL_PITCH`]。
    position: u32,
    phase: Phase,
    counter: Counter,
    pub volumes: [Volume; 2],
    /// 左右に分ける前の音。
    pub output: i16,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            block: 0,
            flags: 0,
            history: History::default(),
            samples: [0; OLD_SAMPLES + BLOCK_SAMPLES],
            position: 0,
            phase: Phase::default(),
            counter: Counter::default(),
            volumes: Default::default(),
            output: 0,
        }
    }
}

impl Voice {
    /// 鳴らし始める。
    pub fn start(&mut self, registers: &mut [u16; REGISTERS], memory: &mut Memory) {
        self.block = usize::from(registers[START]) * UNIT;
        self.history = History::default();
        self.samples.fill(0);
        self.position = 0;
        self.enter(Phase::Attack);
        registers[LEVEL] = 0;
        self.load(registers, memory);
    }

    /// 鳴らし終え始める。
    pub fn release(&mut self) {
        // くり返し離しても、消えるまでの時間は延びない。
        if self.phase != Phase::Release {
            self.enter(Phase::Release);
        }
    }

    /// すぐに消す。
    pub fn cut(&mut self, registers: &mut [u16; REGISTERS]) {
        self.release();
        registers[LEVEL] = 0;
    }

    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.counter = Counter::default();
    }

    /// 1サンプル分進める。`modulator` は、速さを揺らす音。`noise` は、録音の代わりに鳴らす雑音。
    ///
    /// 録音の終わりの印に着いたら `true` を返す。聞こえない音も、進み続ける。
    pub fn advance(
        &mut self,
        registers: &mut [u16; REGISTERS],
        memory: &mut Memory,
        modulator: Option<i16>,
        noise: Option<i16>,
    ) -> bool {
        let sample = noise.unwrap_or_else(|| {
            let index = (self.position / NORMAL_PITCH) as usize;
            let recent = std::array::from_fn(|offset| self.samples[index + offset]);
            interpolate(recent, (self.position >> 4 & 0xFF) as usize)
        });
        let level = registers[LEVEL] as i16;
        self.output = scale(sample.into(), level) as i16;
        for (volume, setting) in self.volumes.iter_mut().zip(*registers) {
            volume.advance(setting);
        }
        self.advance_level(registers);

        self.position += speed(registers[PITCH], modulator);
        let length = BLOCK_SAMPLES as u32 * NORMAL_PITCH;
        if self.position < length {
            return false;
        }
        self.position -= length;
        let is_end = self.flags & FLAG_END != 0;
        if is_end {
            self.block = usize::from(registers[LOOP]) * UNIT;
            if self.flags & FLAG_REPEAT == 0 {
                self.cut(registers);
            }
        } else {
            self.block += BLOCK_WORDS;
        }
        self.load(registers, memory);
        is_end
    }

    /// まとまりを1つほどく。
    fn load(&mut self, registers: &mut [u16; REGISTERS], memory: &mut Memory) {
        let words: [i16; BLOCK_WORDS] =
            std::array::from_fn(|index| memory.read(self.block + index));
        let [header, flags] = words[0].to_le_bytes();
        self.flags = flags;
        if flags & FLAG_START != 0 {
            registers[LOOP] = (self.block / UNIT) as u16;
        }
        self.samples.copy_within(BLOCK_SAMPLES.., 0);
        let method = Method::new(header);
        for (index, sample) in self.samples[OLD_SAMPLES..].iter_mut().enumerate() {
            // 下の4ビットから順に入っている。
            let code = words[1 + index / 4] << (12 - 4 * (index % 4)) & !0xFFF;
            *sample = self.history.decode(code, method);
        }
    }

    fn advance_level(&mut self, registers: &mut [u16; REGISTERS]) {
        let (first, second) = (registers[ATTACK], registers[SUSTAIN]);
        let slope = match self.phase {
            Phase::Attack => Slope::new(first >> 8, first >> 15 != 0, false),
            Phase::Decay => Slope::fall(first >> 4 & 0xF, true),
            Phase::Sustain => Slope::new(second >> 6, second >> 15 != 0, second >> 14 & 1 != 0),
            Phase::Release => Slope::fall(second & 0x1F, second >> 5 & 1 != 0),
        };
        let level = self.counter.advance(slope, registers[LEVEL] as i16);
        registers[LEVEL] = level as u16;
        let sustained = (i32::from(first & 0xF) + 1) * 0x800;
        if self.phase == Phase::Attack && level == i16::MAX {
            self.enter(Phase::Decay);
        }
        // 上がりきったところがもう目標より小さければ、下がる間は無い。
        if self.phase == Phase::Decay && i32::from(level) <= sustained {
            self.enter(Phase::Sustain);
        }
    }
}

/// 1サンプルの間に進める量。
fn speed(pitch: u16, modulator: Option<i16>) -> u32 {
    let speed = modulator.map_or(pitch, |sample| {
        let factor = i32::from(sample) + 0x8000;
        // 実機では、速さの一番上のビットが、負の印として扱われてしまう。
        scale(factor, pitch as i16) as u16
    });
    u32::from(speed).min(MAX_PITCH)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOUDEST: u16 = 0x000F;

    /// `address` に、同じ値が続くまとまりを書く。
    fn write_block(memory: &mut Memory, address: usize, flags: u8, code: i16) {
        memory.write(address, i16::from(flags) << 8);
        let word = (0..4).fold(0, |word, index| word | code << (4 * index));
        (1..BLOCK_WORDS).for_each(|index| memory.write(address + index, word));
    }

    fn registers(pitch: u16) -> [u16; REGISTERS] {
        [0x3FFF, 0x3FFF, pitch, 0x200, LOUDEST, 0, 0, 0]
    }

    #[test]
    fn recording_plays_until_the_end_mark() {
        let mut memory = Memory::default();
        write_block(&mut memory, 0x800, 0, 7);
        write_block(&mut memory, 0x808, FLAG_END, 7);
        let (mut voice, mut registers) = (Voice::default(), registers(0x1000));
        voice.start(&mut registers, &mut memory);
        let mut outputs = Vec::new();
        let ended = (1..100).find(|_| {
            let is_end = voice.advance(&mut registers, &mut memory, None, None);
            outputs.push(voice.output);
            is_end
        });
        assert_eq!(ended, Some(56));
        // 大きさが上がりきったあとは、録音の値がほぼそのまま出る。
        assert!((0x6F00..=0x7000).contains(&outputs[20]), "{:x?}", outputs);
        assert_eq!(registers[LEVEL], 0);
        voice.advance(&mut registers, &mut memory, None, None);
        assert_eq!(voice.output, 0);
    }

    #[test]
    fn loops_return_to_the_marked_block() {
        let mut memory = Memory::default();
        write_block(&mut memory, 0x800, 0, 1);
        write_block(&mut memory, 0x808, FLAG_START, 2);
        write_block(&mut memory, 0x810, FLAG_END | FLAG_REPEAT, 3);
        let (mut voice, mut registers) = (Voice::default(), registers(0x4000));
        voice.start(&mut registers, &mut memory);
        let mut blocks = Vec::new();
        for _ in 0..7 * 5 {
            blocks.push(voice.block);
            voice.advance(&mut registers, &mut memory, None, None);
        }
        blocks.dedup();
        assert_eq!(blocks, [0x800, 0x808, 0x810, 0x808, 0x810]);
        assert_eq!(registers[LOOP], 0x202);
        assert_ne!(registers[LEVEL], 0);
    }

    #[test]
    fn level_follows_the_four_phases() {
        let mut memory = Memory::default();
        write_block(&mut memory, 0x800, FLAG_START | FLAG_END | FLAG_REPEAT, 7);
        let (mut voice, mut registers) = (Voice::default(), registers(0));
        registers[ATTACK] = 0x0003;
        // 鳴っている間は変わらず、離すとゆっくり消える。
        registers[SUSTAIN] = 0x1FC0 | 13;
        voice.start(&mut registers, &mut memory);
        let mut advance = |voice: &mut Voice, count| {
            (0..count).for_each(|_| _ = voice.advance(&mut registers, &mut memory, None, None));
            registers[LEVEL]
        };
        assert_eq!(advance(&mut voice, 3), 0x7FFF);
        let sustained = advance(&mut voice, 10);
        assert!(sustained <= 0x2000, "{sustained:x}");
        assert_eq!(advance(&mut voice, 1000), sustained);
        voice.release();
        assert_eq!(advance(&mut voice, 4), sustained - 8);
        assert_eq!(advance(&mut voice, 0x8000), 0);
    }

    #[test]
    fn speed_can_be_shaken_by_another_voice() {
        assert_eq!(speed(0x1000, None), 0x1000);
        assert_eq!(speed(0x5000, None), 0x4000);
        assert_eq!(speed(0x1000, Some(0)), 0x1000);
        assert_eq!(speed(0x1000, Some(i16::MIN)), 0);
        assert_eq!(speed(0x1000, Some(i16::MAX)), 0x1FFF);
    }
}
