//! 音。24の音と残響とディスクの音を混ぜて、左右のサンプルにする。

pub mod adpcm;
mod envelope;
mod interpolation;
mod memory;
mod noise;
mod reverb;
mod voice;

use std::collections::VecDeque;

use envelope::Volume;
use memory::{Memory, UNIT};
use noise::Noise;
use reverb::Reverb;
use voice::Voice;

const VOICES: usize = 24;

/// レジスタの番地。バスの、部品のレジスタの先頭からのずれ。
pub const START: u32 = 0xC00;
pub const END: u32 = 0x1000;
const MAIN_VOLUME: u32 = 0xD80;
const REVERB_VOLUME: u32 = 0xD84;
const KEY_ON: u32 = 0xD88;
const KEY_OFF: u32 = 0xD8C;
/// 速さを、前の音で揺らす。
const MODULATED: u32 = 0xD90;
const NOISY: u32 = 0xD94;
const REVERBERATED: u32 = 0xD98;
/// 録音の終わりの印に着いた。
const ENDED: u32 = 0xD9C;
const REVERB_START: u32 = 0xDA2;
const WATCHED: u32 = 0xDA4;
const TRANSFER_ADDRESS: u32 = 0xDA6;
const TRANSFER_DATA: u32 = 0xDA8;
const CONTROL: u32 = 0xDAA;
const STATUS: u32 = 0xDAE;
const DISC_VOLUME: u32 = 0xDB0;
const CURRENT_MAIN_VOLUME: u32 = 0xDB8;
const REVERB: u32 = 0xDC0;
const CURRENT_VOLUMES: u32 = 0xE00;
const CURRENT_VOLUMES_END: u32 = CURRENT_VOLUMES + 4 * VOICES as u32;

const CONTROL_DISC: u16 = 1 << 0;
const CONTROL_DISC_REVERB: u16 = 1 << 2;
const CONTROL_INTERRUPT: u16 = 1 << 6;
const CONTROL_REVERB: u16 = 1 << 7;
const CONTROL_UNMUTED: u16 = 1 << 14;
const CONTROL_ON: u16 = 1 << 15;
/// 設定のうち、次のサンプルで、状態に出る部分。
const CONTROL_MODE: u16 = 0x3F;

const STATUS_INTERRUPT: u16 = 1 << 6;
const STATUS_DMA: u16 = 1 << 7;
const STATUS_DMA_WRITE: u16 = 1 << 8;
const STATUS_DMA_READ: u16 = 1 << 9;
const STATUS_BUSY: u16 = 1 << 10;
const STATUS_SECOND_HALF: u16 = 1 << 11;

/// メモリの先頭に、直前の音を残しておく。1つ分の長さと、残す音の並び。
const CAPTURE_LENGTH: usize = 0x200;
const CAPTURED_VOICES: [usize; 2] = [1, 3];

/// 手で送る値を、ためておける数。
const QUEUE: usize = 32;
/// メモリへは、1サンプルの間に、16ビットずつ24回送れる。
const TRANSFERS_PER_SAMPLE: usize = 24;
/// DMA で32ビット送るのに、メモリの側でかかるクロック数。
const TRANSFER_CYCLES: u64 = 2 * crate::SAMPLE_CYCLES / TRANSFERS_PER_SAMPLE as u64;
/// 前のまとまりが片づくより、これだけ早く次を受け取る。送り終えるまで、途中の印が消えない。
const REFILL_CYCLES: u64 = QUEUE as u64 / 4 * TRANSFER_CYCLES;

/// メモリとのやり取りのしかた。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    Stopped,
    Manual,
    DmaWrite,
    DmaRead,
}

const fn index(address: u32) -> usize {
    (address - START) as usize / 2
}

/// 16ビットに入るように、はみ出した分を切る。
pub fn saturate(value: i32) -> i16 {
    value.clamp(i16::MIN.into(), i16::MAX.into()) as i16
}

/// 値に重みを掛けて、全部足す。
pub fn weigh(samples: &[i16], weights: &[i16]) -> i32 {
    let parts = samples.iter().zip(weights);
    parts
        .map(|(sample, weight)| i32::from(*sample) * i32::from(*weight))
        .sum()
}

/// 音量や重みを掛ける。1の大きさは、8000h。
fn scale(sample: i32, volume: i16) -> i32 {
    (sample * i32::from(volume)) >> 15
}

pub struct Audio {
    /// 書いた値。音ごとの、いまの大きさと戻る番地だけは、部品の側でも書きかえる。
    registers: [u16; index(END)],
    memory: Memory,
    voices: [Voice; VOICES],
    noise: Noise,
    reverb: Reverb,
    main_volumes: [Volume; 2],
    /// 次のサンプルで鳴らし始める音と、離す音。
    pressed: u32,
    released: u32,
    ended: u32,
    /// いま状態に出ている [`CONTROL_MODE`] の部分。
    mode: u16,
    has_interrupt: bool,
    is_requested: bool,
    /// 直前の音を残す位置。
    capture: usize,
    transfer_address: usize,
    queue: VecDeque<u16>,
    /// DMA で受け取ったものが、全部片づく時刻。
    transfer_end: u64,
    samples: Vec<i16>,
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            registers: [0; index(END)],
            memory: Memory::default(),
            voices: Default::default(),
            noise: Noise::default(),
            reverb: Reverb::default(),
            main_volumes: Default::default(),
            pressed: 0,
            released: 0,
            ended: 0,
            mode: 0,
            has_interrupt: false,
            is_requested: false,
            capture: 0,
            transfer_address: 0,
            queue: VecDeque::new(),
            transfer_end: 0,
            samples: Vec::new(),
        }
    }
}

impl Audio {
    /// 前に [`Audio::clear_samples`] を呼んでから出た音。左右交互。
    pub fn samples(&self) -> &[i16] {
        &self.samples
    }

    pub fn clear_samples(&mut self) {
        self.samples.clear();
    }

    fn register(&self, address: u32) -> u16 {
        self.registers[index(address)]
    }

    /// 左右の設定。
    fn pair(&self, address: u32) -> [u16; 2] {
        [self.register(address), self.register(address + 2)]
    }

    /// 音ごとに1ビットの設定。
    fn flags(&self, address: u32) -> u32 {
        let [low, high] = self.pair(address);
        u32::from(low) | u32::from(high) << 16
    }

    /// CONTROL に書くと、すぐに変わる。
    pub fn transfer(&self) -> Transfer {
        match self.register(CONTROL) >> 4 & 3 {
            0 => Transfer::Stopped,
            1 => Transfer::Manual,
            2 => Transfer::DmaWrite,
            _ => Transfer::DmaRead,
        }
    }

    pub fn read(&self, address: u32, now: u64) -> u16 {
        let half = |value: u32| (value >> (8 * (address & 2))) as u16;
        let side = address as usize / 2 % 2;
        match address & !1 {
            ENDED..REVERB_START if address < ENDED + 4 => half(self.ended),
            STATUS => self.status(now),
            CURRENT_MAIN_VOLUME..REVERB if address < CURRENT_MAIN_VOLUME + 4 => {
                self.main_volumes[side].level as u16
            }
            CURRENT_VOLUMES..CURRENT_VOLUMES_END => {
                let voice = &self.voices[(address - CURRENT_VOLUMES) as usize / 4];
                voice.volumes[side].level as u16
            }
            _ => self.register(address),
        }
    }

    fn status(&self, now: u64) -> u16 {
        let bit = |value: bool, bit: u16| if value { bit } else { 0 };
        let requests = self.requests_dma(now);
        let transfer = self.transfer();
        self.mode
            | bit(self.has_interrupt, STATUS_INTERRUPT)
            | bit(requests, STATUS_DMA)
            | bit(requests && transfer == Transfer::DmaWrite, STATUS_DMA_WRITE)
            | bit(requests && transfer == Transfer::DmaRead, STATUS_DMA_READ)
            | bit(self.is_transferring(now), STATUS_BUSY)
            | bit(self.capture >= CAPTURE_LENGTH / 2, STATUS_SECOND_HALF)
    }

    fn is_transferring(&self, now: u64) -> bool {
        now < self.transfer_end || self.transfer() == Transfer::Manual && !self.queue.is_empty()
    }

    pub fn write(&mut self, address: u32, value: u16) {
        let old = std::mem::replace(&mut self.registers[index(address)], value);
        let flags = u32::from(value) << (8 * (address & 2));
        match address & !1 {
            KEY_ON..KEY_OFF => self.pressed |= flags,
            KEY_OFF..MODULATED => self.released |= flags,
            REVERB_START => self.reverb.rewind(),
            WATCHED => self.memory.watched = value,
            TRANSFER_ADDRESS => self.transfer_address = usize::from(value) * UNIT,
            TRANSFER_DATA if self.queue.len() < QUEUE => self.queue.push_back(value),
            CONTROL => {
                self.has_interrupt &= value & CONTROL_INTERRUPT != 0;
                if old & !value & CONTROL_ON != 0 {
                    self.cut_voices();
                }
            }
            _ => {}
        }
    }

    fn cut_voices(&mut self) {
        let (registers, _) = self.registers.as_chunks_mut();
        for (voice, registers) in self.voices.iter_mut().zip(registers) {
            voice.cut(registers);
        }
    }

    /// DMA を始めてほしいか。
    pub fn requests_dma(&self, now: u64) -> bool {
        matches!(self.transfer(), Transfer::DmaWrite | Transfer::DmaRead) && now >= self.ready_at()
    }

    /// DMA の次のまとまりを受け取れる時刻。
    pub fn ready_at(&self) -> u64 {
        self.transfer_end.saturating_sub(REFILL_CYCLES)
    }

    /// DMA で `words` 語を移し始めた。
    pub fn start_transfer(&mut self, words: u32, now: u64) {
        self.transfer_end = self.transfer_end.max(now) + u64::from(words) * TRANSFER_CYCLES;
    }

    fn write_memory(&mut self, value: u16) {
        self.memory.write(self.transfer_address, value as i16);
        self.transfer_address += 1;
    }

    /// DMA から1語を受け取る。
    pub fn write_word(&mut self, word: u32) {
        self.write_memory(word as u16);
        self.write_memory((word >> 16) as u16);
    }

    /// DMA に1語を渡す。
    pub fn read_word(&mut self) -> u32 {
        let mut read = || {
            let value = self.memory.read(self.transfer_address) as u16;
            self.transfer_address += 1;
            u32::from(value)
        };
        read() | read() << 16
    }

    /// CPU への合図が、無しから有りに変わっていれば、一度だけ `true` を返す。
    pub fn take_request(&mut self) -> bool {
        std::mem::take(&mut self.is_requested)
    }

    /// 1サンプル分進める。`disc` は、ディスクから届いた左右の音。
    pub fn advance(&mut self, disc: [i16; 2]) {
        let control = self.register(CONTROL);
        let has = |bit: u16| control & bit != 0;
        self.mode = control & CONTROL_MODE;
        if self.transfer() == Transfer::Manual {
            let count = self.queue.len().min(TRANSFERS_PER_SAMPLE);
            for _ in 0..count {
                let value = self.queue.pop_front().unwrap_or_default();
                self.write_memory(value);
            }
        }

        let [mut dry, mut wet] = self.advance_voices(control);
        let volumes = self.pair(DISC_VOLUME);
        for side in 0..2 {
            let sample = scale(disc[side].into(), volumes[side] as i16);
            dry[side] += if has(CONTROL_DISC) { sample } else { 0 };
            wet[side] += if has(CONTROL_DISC_REVERB) { sample } else { 0 };
        }
        self.capture(disc);

        let settings = self.registers[index(REVERB)..].first_chunk();
        let echo = self.reverb.advance(
            wet.map(saturate),
            settings.expect("残響の設定のあとにも、レジスタがある"),
            self.registers[index(REVERB_START)],
            has(CONTROL_REVERB),
            &mut self.memory,
        );
        let echo_volumes = self.pair(REVERB_VOLUME);
        let main_volumes = self.pair(MAIN_VOLUME);
        for side in 0..2 {
            let echo = scale(echo[side].into(), echo_volumes[side] as i16);
            let volume = &mut self.main_volumes[side];
            volume.advance(main_volumes[side]);
            let sample = volume.apply(saturate(dry[side] + echo).into());
            self.samples.push(saturate(sample));
        }

        let was_touched = self.memory.take_touched();
        if was_touched && has(CONTROL_ON) && has(CONTROL_INTERRUPT) && !self.has_interrupt {
            self.has_interrupt = true;
            self.is_requested = true;
        }
    }

    /// 24の音を進める。そのまま出す音と、残響に送る音を、それぞれ左右で返す。
    fn advance_voices(&mut self, control: u16) -> [[i32; 2]; 2] {
        let noise = self
            .noise
            .advance((control >> 10 & 0xF).into(), (control >> 8 & 3).into());
        let pressed = std::mem::take(&mut self.pressed);
        let released = std::mem::take(&mut self.released);
        let [modulated, noisy, reverberated] =
            [MODULATED, NOISY, REVERBERATED].map(|address| self.flags(address));
        let is_audible = control & CONTROL_ON != 0 && control & CONTROL_UNMUTED != 0;
        let (mut dry, mut wet) = ([0; 2], [0; 2]);
        let mut previous = None;
        let (registers, _) = self.registers.as_chunks_mut();
        for (index, (voice, registers)) in self.voices.iter_mut().zip(registers).enumerate() {
            let has = |flags: u32| flags >> index & 1 != 0;
            if has(released) {
                voice.release();
            }
            if has(pressed) {
                voice.start(registers, &mut self.memory);
                self.ended &= !(1 << index);
            }
            let modulator = previous.filter(|_| has(modulated));
            let noise = has(noisy).then_some(noise);
            if voice.advance(registers, &mut self.memory, modulator, noise) {
                self.ended |= 1 << index;
            }
            previous = Some(voice.output);
            if !is_audible {
                continue;
            }
            for (side, volume) in voice.volumes.iter().enumerate() {
                let sample = volume.apply(voice.output.into());
                dry[side] += sample;
                wet[side] += if has(reverberated) { sample } else { 0 };
            }
        }
        [dry, wet]
    }

    /// ディスクの左右と、2つの音を、メモリの先頭に残す。
    fn capture(&mut self, disc: [i16; 2]) {
        let voices = CAPTURED_VOICES.map(|index| self.voices[index].output);
        for (index, sample) in disc.into_iter().chain(voices).enumerate() {
            self.memory
                .write(index * CAPTURE_LENGTH + self.capture, sample);
        }
        self.capture = (self.capture + 1) % CAPTURE_LENGTH;
    }
}

#[cfg(test)]
mod tests;
