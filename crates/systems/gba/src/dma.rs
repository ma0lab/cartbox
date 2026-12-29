//! 4つの DMA。CPU を止めて、メモリからメモリへ写す。
//!
//! 実際の読み書きは、バスが行う。

const CONTROL_REPEAT: u16 = 1 << 9;
const CONTROL_WORD: u16 = 1 << 10;
const CONTROL_INTERRUPT: u16 = 1 << 14;
const CONTROL_ENABLE: u16 = 1 << 15;

/// 録音した音の、1つ目の通り道。
const FIFO_A: u32 = 0x0400_00A0;
/// 音の続きとして、一度に送る数。
const FIFO_LENGTH: u32 = 4;

/// 始まる合図。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Immediate,
    VBlank,
    HBlank,
    /// DMA1・2 は音、DMA3 は画面の取り込み。
    Special,
}

impl Trigger {
    fn of(control: u16) -> Self {
        match control >> 12 & 3 {
            0 => Self::Immediate,
            1 => Self::VBlank,
            2 => Self::HBlank,
            _ => Self::Special,
        }
    }
}

#[derive(Default)]
struct Channel {
    /// レジスタに書かれた値。`[読む番地, 書く番地]`。
    registers: [u32; 2],
    length: u16,
    control: u16,

    /// 動いている間の値。
    source: u32,
    destination: u32,
    left: u32,
    /// 最後に読んだ値。読めない番地からは、これが書かれる。
    latch: u32,
    /// 次の読み書きが、始まってから最初のものか。
    is_first: bool,
    /// 合図を受けていて、動き始める時刻。
    start_at: Option<u64>,
}

impl Channel {
    fn is_enabled(&self) -> bool {
        self.control & CONTROL_ENABLE != 0
    }

    fn is_word(&self, index: usize) -> bool {
        self.is_fifo(index) || self.control & CONTROL_WORD != 0
    }

    /// 録音した音を送る。数・大きさと、書く番地の動かし方の設定は、使われない。
    fn is_fifo(&self, index: usize) -> bool {
        matches!(index, 1 | 2) && Trigger::of(self.control) == Trigger::Special
    }
}

/// 1回分の読み書き。
#[derive(Debug, Clone, Copy)]
pub struct Unit {
    pub channel: usize,
    pub source: u32,
    pub destination: u32,
    pub is_word: bool,
    pub is_first: bool,
}

#[derive(Default)]
pub struct Dma {
    channels: [Channel; 4],
    /// 動ける DMA。ビットごとに DMA0〜3。
    running: u8,
    /// 画面の取り込みの途中。
    is_capturing: bool,
}

impl Dma {
    /// 制御のレジスタだけが読める。
    pub fn read(&self, address: u32) -> Option<u16> {
        let (index, offset) = locate(address);
        match offset {
            0x8 => Some(0),
            0xA => Some(self.channels[index].control),
            _ => None,
        }
    }

    /// 書き込む。すぐに動く設定なら、`start_at` の時刻に動き始める。
    pub fn write(&mut self, address: u32, value: u16, mask: u16, start_at: u64) {
        let (index, offset) = locate(address);
        let channel = &mut self.channels[index];
        let merge = |old: u16| old & !mask | value & mask;
        match offset {
            0x0..=0x7 => {
                let register = &mut channel.registers[(offset >> 2) as usize];
                let shift = 8 * (offset & 2);
                let half = merge((*register >> shift) as u16);
                *register = *register & !(0xFFFF << shift) | u32::from(half) << shift;
            }
            0x8 => channel.length = merge(channel.length),
            _ => {
                let old = channel.control;
                channel.control = merge(old) & if index == 3 { 0xFFE0 } else { 0xF7E0 };
                if !channel.is_enabled() {
                    channel.start_at = None;
                    self.running &= !(1 << index);
                } else if old & CONTROL_ENABLE == 0 {
                    self.load(index);
                    self.trigger_channel(index, Trigger::Immediate, start_at);
                }
            }
        }
    }

    /// 合図を待っている DMA が、`start_at` の時刻に動き始める。
    pub fn trigger(&mut self, trigger: Trigger, start_at: u64) {
        for index in 0..4 {
            self.trigger_channel(index, trigger, start_at);
        }
    }

    /// 録音した音の続きを頼まれた。`fifos` は、ビットごとの通り道。
    ///
    /// DMA1・2 のうち、その通り道へ書く設定のものが、`start_at` の時刻に動き始める。
    pub fn trigger_fifos(&mut self, fifos: u8, start_at: u64) {
        for index in [1, 2] {
            let destination = self.channels[index].destination;
            let is_requested = [FIFO_A, FIFO_A + 4]
                .iter()
                .enumerate()
                .any(|(fifo, address)| fifos >> fifo & 1 != 0 && destination == *address);
            if is_requested {
                self.trigger_channel(index, Trigger::Special, start_at);
            }
        }
    }

    /// 画面の取り込み（DMA3）の、`line` 行目の分が、`start_at` の時刻に動き始める。
    ///
    /// 2行目に設定してあったときだけ、161行目まで続く。
    pub fn advance_capture(&mut self, line: u16, start_at: u64) {
        let channel = &mut self.channels[3];
        let is_ready = channel.is_enabled() && Trigger::of(channel.control) == Trigger::Special;
        match line {
            2 => self.is_capturing = is_ready,
            162 if is_ready && self.is_capturing => {
                channel.control &= !CONTROL_ENABLE;
                channel.start_at = None;
            }
            _ => {}
        }
        if self.is_capturing && (2..162).contains(&line) {
            self.trigger_channel(3, Trigger::Special, start_at);
        }
    }

    fn trigger_channel(&mut self, index: usize, trigger: Trigger, start_at: u64) {
        let channel = &mut self.channels[index];
        if channel.is_enabled() && Trigger::of(channel.control) == trigger {
            channel.start_at = Some(start_at);
        }
    }

    /// 次にどれかが動き始める時刻。
    pub fn next_start(&self) -> Option<u64> {
        self.channels
            .iter()
            .filter_map(|channel| channel.start_at)
            .min()
    }

    /// `now` までに動き始めるものを、動けるようにする。
    pub fn start(&mut self, now: u64) {
        for (index, channel) in self.channels.iter_mut().enumerate() {
            if channel.start_at.take_if(|time| *time <= now).is_some() {
                self.running |= 1 << index;
            }
        }
    }

    pub fn is_running(&self) -> bool {
        self.running != 0
    }

    /// いちばん番号の小さい、動ける DMA の、次の1回分。
    pub fn next(&self) -> Option<Unit> {
        if self.running == 0 {
            return None;
        }
        let index = self.running.trailing_zeros() as usize;
        let channel = &self.channels[index];
        Some(Unit {
            channel: index,
            source: channel.source,
            destination: channel.destination,
            is_word: channel.is_word(index),
            is_first: channel.is_first,
        })
    }

    pub fn latch(&self, channel: usize) -> u32 {
        self.channels[channel].latch
    }

    pub fn set_latch(&mut self, channel: usize, value: u32) {
        self.channels[channel].latch = value;
    }

    /// 1回分を写し終えた。全部終わって、割り込みを出すときに `true` を返す。
    pub fn finish(&mut self, unit: Unit) -> bool {
        let index = unit.channel;
        let channel = &mut self.channels[index];
        let size = if unit.is_word { 4 } else { 2 };
        let step = |address: u32, mode: u16| match mode & 3 {
            1 => address.wrapping_sub(size),
            2 => address,
            _ => address.wrapping_add(size),
        };
        [channel.source, channel.destination] = wrap(
            index,
            [
                step(unit.source, channel.control >> 7),
                step(
                    unit.destination,
                    if channel.is_fifo(index) {
                        2
                    } else {
                        channel.control >> 5
                    },
                ),
            ],
        );
        channel.is_first = false;
        channel.left -= 1;
        if channel.left != 0 {
            return false;
        }

        self.running &= !(1 << index);
        let interrupts = channel.control & CONTROL_INTERRUPT != 0;
        let repeats = channel.control & CONTROL_REPEAT != 0
            && Trigger::of(channel.control) != Trigger::Immediate;
        if repeats {
            // 数は入れ直す。番地は続きからで、書く番地だけは、入れ直す設定がある。
            let (source, destination) = (channel.source, channel.destination);
            let reloads_destination = channel.control >> 5 & 3 == 3;
            self.load(index);
            let channel = &mut self.channels[index];
            channel.source = source;
            if !reloads_destination {
                channel.destination = destination;
            }
        } else {
            channel.control &= !CONTROL_ENABLE;
            // 動いている間に来た合図は、無かったことになる。
            channel.start_at = None;
        }
        interrupts
    }

    /// レジスタの値を、動かすための値に写す。
    fn load(&mut self, index: usize) {
        let channel = &mut self.channels[index];
        let align = if channel.is_word(index) { !3 } else { !1 };
        [channel.source, channel.destination] =
            wrap(index, channel.registers).map(|address| address & align);
        let max = if index == 3 { 0x1_0000 } else { 0x4000 };
        channel.left = match u32::from(channel.length) & (max - 1) {
            _ if channel.is_fifo(index) => FIFO_LENGTH,
            0 => max,
            length => length,
        };
        channel.is_first = true;
    }
}

/// `[読む番地, 書く番地]` を、使える範囲に収める。
fn wrap(index: usize, [source, destination]: [u32; 2]) -> [u32; 2] {
    // DMA0 だけは読む側、DMA3 以外は書く側で、カセットを使えない。
    let source_mask = if index == 0 { 0x07FF_FFFF } else { 0x0FFF_FFFF };
    let destination_mask = if index == 3 { 0x0FFF_FFFF } else { 0x07FF_FFFF };
    [source & source_mask, destination & destination_mask]
}

/// DMA の番号と、その中の位置。
fn locate(address: u32) -> (usize, u32) {
    let offset = address - 0xB0;
    ((offset / 12) as usize, offset % 12)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENABLE: u16 = CONTROL_ENABLE;

    /// `index` の DMA のレジスタをすべて書く。
    fn set(dma: &mut Dma, index: u32, source: u32, destination: u32, length: u16, control: u16) {
        let base = 0xB0 + 12 * index;
        for (offset, value) in [
            (0, source as u16),
            (2, (source >> 16) as u16),
            (4, destination as u16),
            (6, (destination >> 16) as u16),
            (8, length),
            (10, control),
        ] {
            dma.write(base + offset, value, 0xFFFF, 0);
        }
    }

    /// 動ける DMA を最後まで動かし、`(DMA の番号, 読む番地, 書く番地)` を並べる。
    fn run(dma: &mut Dma) -> Vec<(usize, u32, u32)> {
        dma.start(0);
        let mut units = Vec::new();
        while let Some(unit) = dma.next() {
            units.push((unit.channel, unit.source, unit.destination));
            dma.finish(unit);
        }
        units
    }

    #[test]
    fn addresses_move_as_selected() {
        // 書く番地は減り、読む番地は変わらない。
        let mut dma = Dma::default();
        set(
            &mut dma,
            0,
            0x0200_0000,
            0x0300_0010,
            3,
            ENABLE | 1 << 5 | 2 << 7,
        );
        assert_eq!(
            run(&mut dma),
            [
                (0, 0x0200_0000, 0x0300_0010),
                (0, 0x0200_0000, 0x0300_000E),
                (0, 0x0200_0000, 0x0300_000C),
            ]
        );
        assert_eq!(dma.read(0xBA), Some(1 << 5 | 2 << 7), "終わると止まる");
    }

    #[test]
    fn lower_channel_goes_first() {
        let mut dma = Dma::default();
        set(&mut dma, 3, 0x0200_0000, 0x0300_0000, 1, ENABLE);
        set(&mut dma, 1, 0x0200_0000, 0x0300_0000, 1, ENABLE);
        let order: Vec<_> = run(&mut dma).iter().map(|unit| unit.0).collect();
        assert_eq!(order, [1, 3]);
    }

    #[test]
    fn zero_length_means_the_maximum() {
        for (index, length) in [(0, 0x4000), (3, 0x1_0000)] {
            let mut dma = Dma::default();
            set(&mut dma, index, 0x0200_0000, 0x0300_0000, 0, ENABLE);
            assert_eq!(run(&mut dma).len(), length);
        }
    }

    #[test]
    fn repeating_dma_waits_for_the_next_trigger() {
        for (mode, second) in [(0, 0x0300_0008), (3, 0x0300_0000)] {
            let mut dma = Dma::default();
            let control = ENABLE | CONTROL_REPEAT | CONTROL_WORD | 2 << 12 | mode << 5;
            set(&mut dma, 0, 0x0200_0000, 0x0300_0000, 2, control);
            assert_eq!(run(&mut dma), []);
            dma.trigger(Trigger::VBlank, 0);
            assert_eq!(run(&mut dma), []);
            dma.trigger(Trigger::HBlank, 0);
            assert_eq!(run(&mut dma).len(), 2);
            dma.trigger(Trigger::HBlank, 0);
            assert_eq!(run(&mut dma)[0], (0, 0x0200_0008, second));
            assert_eq!(dma.read(0xBA), Some(control));
        }
    }

    #[test]
    fn sound_dma_always_sends_four_words() {
        // 大きさは16ビット、数は1、書く番地は増やす設定。どれも使われない。
        let control = ENABLE | CONTROL_REPEAT | 3 << 12;
        let mut dma = Dma::default();
        set(&mut dma, 1, 0x0200_0002, FIFO_A, 1, control);
        set(&mut dma, 2, 0x0200_0100, FIFO_A + 4, 1, control);
        dma.trigger_fifos(0b01, 0);
        let first = [0x0200_0000, 0x0200_0004, 0x0200_0008, 0x0200_000C];
        assert_eq!(run(&mut dma), first.map(|source| (1, source, FIFO_A)));
        dma.trigger_fifos(0b11, 0);
        let units = run(&mut dma);
        assert_eq!(units.len(), 8);
        assert_eq!(units[0], (1, 0x0200_0010, FIFO_A));
        assert_eq!(units[7], (2, 0x0200_010C, FIFO_A + 4));
    }

    #[test]
    fn only_dma_writing_to_the_sound_is_triggered() {
        let mut dma = Dma::default();
        let control = ENABLE | CONTROL_REPEAT | 3 << 12;
        set(&mut dma, 0, 0x0200_0000, FIFO_A, 1, control);
        set(&mut dma, 1, 0x0200_0000, 0x0300_0000, 1, control);
        // 音の続きではなく、V-Blank を待つ。
        set(&mut dma, 2, 0x0200_0000, FIFO_A, 1, ENABLE | 1 << 12);
        dma.trigger_fifos(0b11, 0);
        assert_eq!(run(&mut dma), []);
    }

    #[test]
    fn trigger_during_the_last_run_is_ignored() {
        let mut dma = Dma::default();
        set(&mut dma, 0, 0x0200_0000, 0x0300_0000, 2, ENABLE | 2 << 12);
        dma.trigger(Trigger::HBlank, 0);
        dma.start(0);
        dma.trigger(Trigger::HBlank, 0);
        while let Some(unit) = dma.next() {
            dma.finish(unit);
        }
        assert_eq!(run(&mut dma), []);
    }

    #[test]
    fn only_some_channels_can_use_the_cartridge() {
        for (index, source, destination) in [
            (0, 0x0000_0000, 0x0000_0000),
            (1, 0x0800_0000, 0x0000_0000),
            (3, 0x0800_0000, 0x0800_0000),
        ] {
            let mut dma = Dma::default();
            set(&mut dma, index, 0x0800_0000, 0x0800_0000, 1, ENABLE);
            assert_eq!(run(&mut dma), [(index as usize, source, destination)]);
        }
    }

    #[test]
    fn moving_addresses_do_not_enter_the_cartridge() {
        let mut dma = Dma::default();
        set(&mut dma, 0, 0x07FF_FFFE, 0x07FF_FFFE, 2, ENABLE);
        assert_eq!(
            run(&mut dma),
            [(0, 0x07FF_FFFE, 0x07FF_FFFE), (0, 0x0000_0000, 0x0000_0000)]
        );
    }

    #[test]
    fn each_channel_starts_at_its_own_time() {
        let mut dma = Dma::default();
        for (index, start_at) in [(0, 5), (1, 3)] {
            dma.write(0xB8 + 12 * index, 1, 0xFFFF, start_at);
            dma.write(0xBA + 12 * index, ENABLE, 0xFFFF, start_at);
        }
        assert_eq!(dma.next_start(), Some(3));
        dma.start(3);
        assert_eq!(dma.next().map(|unit| unit.channel), Some(1));
        assert_eq!(dma.next_start(), Some(5));
    }

    #[test]
    fn disabling_cancels_a_waiting_start() {
        let mut dma = Dma::default();
        set(&mut dma, 0, 0x0200_0000, 0x0300_0000, 1, ENABLE);
        dma.write(0xBA, 0, 0xFFFF, 0);
        assert_eq!(dma.next_start(), None);
        assert_eq!(run(&mut dma), []);
    }
}
