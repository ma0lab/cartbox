//! 7つの DMA。CPU を通さずに、メモリと装置の間でデータを移す。
//!
//! 実際の読み書きは、バスが行う。

/// 動画の部品へ、圧縮された絵を渡す。
pub const MOVIE_INPUT: usize = 0;
/// 動画の部品から、ほどいた絵を受け取る。
pub const MOVIE_OUTPUT: usize = 1;
/// 画像の部品。
pub const GPU: usize = 2;
/// ディスクのドライブ。
pub const DISC: usize = 3;
/// 音の部品のメモリ。
pub const SOUND: usize = 4;
/// 描く順の表を作る。メモリに書くだけで、装置につながっていない。
pub const TABLE: usize = 6;

const CHANNELS: usize = 7;

const CONTROL_TO_DEVICE: u32 = 1 << 0;
const CONTROL_BACKWARD: u32 = 1 << 1;
/// 途中で止まって、CPU にメモリを譲る。
const CONTROL_CHOPPING: u32 = 1 << 8;
const CONTROL_ENABLE: u32 = 1 << 24;
/// 装置の合図を待たずに始める。
const CONTROL_FORCE: u32 = 1 << 28;
const CONTROL_MASK: u32 = 0x7177_0703;

const INTERRUPT_ERROR: u32 = 1 << 15;
const INTERRUPT_ENABLE: u32 = 1 << 23;
const INTERRUPT_SIGNAL: u32 = 1 << 31;
/// 書いた値がそのまま入る部分。
const INTERRUPT_MASK: u32 = 0x00FF_803F;
/// 終わったことを知らせる、チャンネルごとの印。
const INTERRUPT_FLAGS: u32 = 0x7F00_0000;

/// 番地として使うビット。
pub const ADDRESS_MASK: u32 = 0xFF_FFFF;
/// 一覧の終わりの印。次の番地の代わりに入っている。
pub const LIST_END: u32 = 0xFF_FFFF;

/// 移す単位。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 全部を続けて。
    Burst,
    /// 決まった大きさずつ。
    Slice,
    /// メモリに散らばったものを、順にたどって。
    List,
}

struct Channel {
    address: u32,
    /// 移す量。
    block: u32,
    control: u32,
    /// 一括の転送が、もう始まっている。残りは、装置の合図を待たずに移す。
    is_started: bool,
}

impl Channel {
    fn mode(&self) -> Mode {
        match self.control >> 9 & 3 {
            0 => Mode::Burst,
            2 => Mode::List,
            _ => Mode::Slice,
        }
    }

    fn is_chopping(&self) -> bool {
        self.mode() == Mode::Burst && self.control & CONTROL_CHOPPING != 0
    }

    /// 大きさの、下の16ビット。0は、いちばん大きい値を表す。
    fn length(&self) -> u32 {
        match self.block & 0xFFFF {
            0 => 0x1_0000,
            length => length,
        }
    }

    /// 次のまとまりの語数。一覧をたどるときは、読むまで分からないので、0。
    fn words(&self) -> u32 {
        match self.mode() {
            Mode::Burst if self.is_chopping() => self.length().min(1 << (self.control >> 16 & 7)),
            Mode::Burst | Mode::Slice => self.length(),
            Mode::List => 0,
        }
    }
}

/// 続けて移す、ひとまとまり。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunk {
    pub channel: usize,
    pub mode: Mode,
    pub address: u32,
    pub words: u32,
    pub is_to_device: bool,
    pub is_backward: bool,
}

pub struct Dma {
    channels: [Channel; CHANNELS],
    /// チャンネルごとの、許可と優先順位。
    control: u32,
    interrupt: u32,
}

impl Default for Dma {
    fn default() -> Self {
        Self {
            channels: std::array::from_fn(|index| Channel {
                address: 0,
                block: 0,
                control: if index == TABLE { CONTROL_BACKWARD } else { 0 },
                is_started: false,
            }),
            control: 0x0765_4321,
            interrupt: 0,
        }
    }
}

impl Dma {
    /// `address` は、レジスタの並びの先頭からのずれ。
    pub fn read(&self, address: u32) -> u32 {
        let index = address as usize >> 4;
        let register = address >> 2 & 3;
        match (self.channels.get(index), register) {
            (Some(channel), 0) => channel.address,
            (Some(channel), 1) => channel.block,
            (Some(channel), _) => channel.control,
            (None, 0) => self.control,
            (None, 1) => self.interrupt,
            // 本物でも、意味の分からない値が読める。
            (None, 2) => 0x7FFA_C68B,
            (None, _) => 0x00FF_FFF7,
        }
    }

    /// 割り込みの合図が、無しから有りに変わったときに `true` を返す。
    pub fn write(&mut self, address: u32, value: u32) -> bool {
        let index = address as usize >> 4;
        let register = address >> 2 & 3;
        match (self.channels.get_mut(index), register) {
            (Some(channel), 0) => channel.address = value & ADDRESS_MASK,
            (Some(channel), 1) => channel.block = value,
            (Some(channel), _) if index == TABLE => {
                channel.control = value & 0x5100_0000 | CONTROL_BACKWARD;
                channel.is_started = false;
            }
            (Some(channel), _) => {
                channel.control = value & CONTROL_MASK;
                channel.is_started = false;
            }
            (None, 0) => self.control = value,
            (None, 1) => {
                let flags = self.interrupt & !value & INTERRUPT_FLAGS;
                self.interrupt = self.interrupt & INTERRUPT_SIGNAL | value & INTERRUPT_MASK | flags;
                return self.update_signal();
            }
            (None, _) => {}
        }
        false
    }

    fn update_signal(&mut self) -> bool {
        let was_signaled = self.interrupt & INTERRUPT_SIGNAL != 0;
        let is_signaled = self.interrupt & INTERRUPT_ERROR != 0
            || self.interrupt & INTERRUPT_ENABLE != 0 && self.interrupt & INTERRUPT_FLAGS != 0;
        self.interrupt = self.interrupt & !INTERRUPT_SIGNAL | u32::from(is_signaled) << 31;
        is_signaled && !was_signaled
    }

    /// 動く設定になっているか。
    fn is_active(&self, channel: usize) -> bool {
        self.channels[channel].control & CONTROL_ENABLE != 0
            && self.control >> (4 * channel) & 8 != 0
    }

    /// 次に移すまとまりの語数。
    pub fn words(&self, channel: usize) -> u32 {
        self.channels[channel].words()
    }

    /// 次に移すまとまり。`is_ready` で、装置が合図を出しているかを答える。
    pub fn next(&self, is_ready: impl Fn(usize) -> bool) -> Option<Chunk> {
        let priority = |channel: &usize| self.control >> (4 * channel) & 7;
        let index = (0..CHANNELS)
            .rev()
            .filter(|index| {
                let channel = &self.channels[*index];
                let is_forced = channel.control & CONTROL_FORCE != 0;
                self.is_active(*index) && (is_forced || channel.is_started || is_ready(*index))
            })
            .min_by_key(priority)?;
        let channel = &self.channels[index];
        Some(Chunk {
            channel: index,
            mode: channel.mode(),
            address: channel.address & !3,
            words: channel.words(),
            is_to_device: channel.control & CONTROL_TO_DEVICE != 0,
            is_backward: channel.control & CONTROL_BACKWARD != 0,
        })
    }

    /// まとまりを移した後の、CPU がメモリを使えるクロック数。
    ///
    /// ps1-tests の dma/chopping で、実機が出した時間に合わせた。
    pub fn pause(&self, channel: usize) -> u64 {
        let channel = &self.channels[channel];
        if channel.is_chopping() {
            6 + (1 << (channel.control >> 20 & 7))
        } else {
            10
        }
    }

    /// まとまりを移し終えた。`next` は、次に続ける番地。
    ///
    /// 割り込みの合図が、無しから有りに変わったときに `true` を返す。
    pub fn finish(&mut self, chunk: &Chunk, next: u32) -> bool {
        let channel = &mut self.channels[chunk.channel];
        let next = next & ADDRESS_MASK;
        channel.control &= !CONTROL_FORCE;
        let is_done = match chunk.mode {
            Mode::Burst if channel.is_chopping() => {
                channel.address = next;
                let left = channel.length() - chunk.words;
                channel.block = channel.block & 0xFFFF_0000 | left;
                left == 0
            }
            Mode::Burst => true,
            Mode::Slice => {
                channel.address = next;
                channel.block = channel.block.wrapping_sub(1 << 16);
                channel.block >> 16 == 0
            }
            Mode::List => {
                channel.address = next;
                next == LIST_END
            }
        };
        channel.is_started = !is_done && chunk.mode == Mode::Burst;
        if is_done {
            channel.control &= !CONTROL_ENABLE;
        }
        // まとまりごとに知らせる設定もある。
        let notifies = is_done || self.interrupt >> chunk.channel & 1 != 0;
        let is_enabled = self.interrupt >> (16 + chunk.channel) & 1 != 0
            && self.interrupt & INTERRUPT_ENABLE != 0;
        if notifies && is_enabled {
            self.interrupt |= 1 << (24 + chunk.channel);
        }
        self.update_signal()
    }

    /// メモリの無い番地を使ったので、止める。返す値は、[`Dma::finish`] と同じ。
    pub fn fail(&mut self, channel: usize) -> bool {
        let channel = &mut self.channels[channel];
        channel.control &= !(CONTROL_ENABLE | CONTROL_FORCE);
        channel.is_started = false;
        self.interrupt |= INTERRUPT_ERROR;
        self.update_signal()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS: u32 = 0x20;
    const BLOCK: u32 = 0x24;
    const CONTROL: u32 = 0x28;
    const PRIORITY: u32 = 0x70;
    /// 1語ずつ、休みながら移す。
    const CHOPPED: u32 = CONTROL_ENABLE | CONTROL_CHOPPING | 4 << 20;

    fn start(control: u32) -> Dma {
        let mut dma = Dma::default();
        dma.write(PRIORITY, 8 << (4 * GPU));
        dma.write(ADDRESS, 0x1000);
        dma.write(BLOCK, 5);
        dma.write(CONTROL, control);
        dma
    }

    /// 装置が合図を出さないまま、まとまりを1つ移す。
    fn step(dma: &mut Dma) -> Option<Chunk> {
        let chunk = dma.next(|_| false)?;
        dma.finish(&chunk, chunk.address + 4 * chunk.words);
        Some(chunk)
    }

    #[test]
    fn chopped_burst_finishes_without_a_signal() {
        let mut dma = start(CHOPPED | CONTROL_FORCE);
        for index in 0..5 {
            assert_ne!(dma.read(CONTROL) & CONTROL_ENABLE, 0);
            let chunk = step(&mut dma).unwrap();
            assert_eq!((chunk.address, chunk.words), (0x1000 + 4 * index, 1));
        }
        assert_eq!(step(&mut dma), None);
        assert_eq!(dma.read(BLOCK) & 0xFFFF, 0);
        assert_eq!(dma.read(CONTROL) & CONTROL_ENABLE, 0);
    }

    #[test]
    fn stopped_burst_waits_for_a_signal_again() {
        assert_eq!(step(&mut start(CHOPPED)), None);
        let mut dma = start(CHOPPED | CONTROL_FORCE);
        step(&mut dma).unwrap();
        dma.write(CONTROL, CHOPPED);
        assert_eq!(step(&mut dma), None);

        let mut dma = start(CHOPPED | CONTROL_FORCE);
        step(&mut dma).unwrap();
        dma.fail(GPU);
        assert_eq!(step(&mut dma), None);
    }

    #[test]
    fn slices_wait_for_a_signal_each_time() {
        let mut dma = start(CONTROL_ENABLE | CONTROL_FORCE | 1 << 9);
        dma.write(BLOCK, 2 << 16 | 4);
        step(&mut dma).unwrap();
        assert_eq!(step(&mut dma), None);
        assert!(dma.next(|channel| channel == GPU).is_some());
    }
}
