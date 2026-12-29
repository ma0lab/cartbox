//! 圧縮された絵をほどく部品。動画の1コマを、四角いまとまりごとに受け取って、ドットにして返す。

mod block;
mod picture;

use std::collections::VecDeque;

use block::{AREA, Block, Reader, Waves};
use picture::Format;
pub use picture::Word;

/// レジスタの番地。バスの、部品のレジスタの先頭からのずれ。
pub const DATA: u32 = 0x820;
pub const CONTROL: u32 = 0x824;

const CONTROL_RESET: u32 = 1 << 31;
const CONTROL_INPUT_DMA: u32 = 1 << 30;
const CONTROL_OUTPUT_DMA: u32 = 1 << 29;

const STATUS_EMPTY: u32 = 1 << 31;
const STATUS_FULL: u32 = 1 << 30;
const STATUS_BUSY: u32 = 1 << 29;
const STATUS_INPUT: u32 = 1 << 28;
const STATUS_OUTPUT: u32 = 1 << 27;

/// 受け取る側にためておける語数。
const INPUT_WORDS: usize = 32;
/// DMA が、一度に受け取る語数。
const DMA_WORDS: usize = 32;

/// 前の命令が終わるまで、ためておける語数。命令1つと、一番長い続き。
const PENDING_WORDS: usize = 1 + 0xFFFF;

/// 1つのブロックをほどくのにかかるクロック数。1秒に、6つ組を9000個ほどける。
const BLOCK_CYCLES: u64 = crate::CLOCKS_PER_SECOND / (9000 * 6);

/// 出す側に残っているのが、この語数までになると、次のブロックを出し始める。
///
/// ここから下の3つは、ps1-tests の mdec/step-by-step-log で、実機の状態が変わった所。
const OUTPUT_ROOM: usize = 17;
/// 小さいブロックは、合わせてこの語数になるまで、続けて出す。
const OUTPUT_WORDS: usize = 49;
/// 色のブロックは、出すものが無いので、早めに片づく。
const COLOR_ROOM: usize = 41;

/// 赤と青の強さのブロックと、明るさの最初のブロックの番号。状態のレジスタに出る。
const RED: u8 = 4;
const BLUE: u8 = 5;
const LIGHT: u8 = 0;
const LAST_LIGHT: u8 = 3;

/// 続きの値を受け取る命令。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Decode,
    /// 明るさと色の、粗さの表。
    SetTables,
    SetWaves,
}

pub struct Movie {
    /// 明るさと、色の、粗さの表。
    tables: [[u8; AREA]; 2],
    waves: Waves,
    command: Command,
    /// 命令の続きの、まだ受け取っていない語数。
    left: u32,
    /// 状態のレジスタに出る、残りの語数。
    count: u16,
    format: Format,
    allows_input: bool,
    allows_output: bool,
    /// 受け取った値。[`INPUT_WORDS`] たまるまでは、読み始めない。
    input: VecDeque<u16>,
    /// 読み始めてよい。全部読むと、次がたまるのを待つ。
    is_full: bool,
    reader: Reader,
    /// 読んでいるブロックの番号。
    read_block: u8,
    /// 読み終えて、前のブロックを待っているもの。
    waiting: Option<Block>,
    /// ほどいているブロックの番号。
    block: u8,
    /// ほどいているブロックと、終わる時刻。
    current: Option<(Block, u64)>,
    red: Block,
    blue: Block,
    output: VecDeque<Word>,
    /// 前の命令が終わるのを待っている、命令と続きの値。
    pending: VecDeque<u32>,
}

impl Default for Movie {
    fn default() -> Self {
        Self {
            tables: [[0; AREA]; 2],
            waves: Waves::new(&[0; AREA]),
            command: Command::Decode,
            left: 0,
            count: 0,
            format: Format::default(),
            allows_input: false,
            allows_output: false,
            input: VecDeque::new(),
            is_full: false,
            reader: Reader::default(),
            read_block: RED,
            waiting: None,
            block: RED,
            current: None,
            red: [0; AREA],
            blue: [0; AREA],
            output: VecDeque::new(),
            pending: VecDeque::new(),
        }
    }
}

impl Movie {
    pub fn status(&self) -> u32 {
        let is_busy = self.left > 0 || !self.is_decoded() || !self.output.is_empty();
        let flag = |is_on: bool, bit: u32| if is_on { bit } else { 0 };
        flag(self.output.is_empty(), STATUS_EMPTY)
            | flag(self.is_full, STATUS_FULL)
            | flag(is_busy, STATUS_BUSY)
            | flag(self.accepts_dma(), STATUS_INPUT)
            | flag(self.allows_output && self.has_output(), STATUS_OUTPUT)
            | self.format.bits() << 23
            | u32::from(self.block) << 16
            | u32::from(self.count)
    }

    pub fn control(&mut self, value: u32) {
        if value & CONTROL_RESET != 0 {
            *self = Self {
                tables: self.tables,
                waves: self.waves,
                ..Self::default()
            };
        }
        self.allows_input = value & CONTROL_INPUT_DMA != 0;
        self.allows_output = value & CONTROL_OUTPUT_DMA != 0;
    }

    /// 命令か、その続きの値を受け取る。
    pub fn write(&mut self, value: u32, now: u64) {
        if self.pending.len() < PENDING_WORDS {
            self.pending.push_back(value);
        }
        self.advance(now);
    }

    /// ドットを1語取り出す。
    pub fn read(&mut self, now: u64) -> Word {
        let word = self.output.pop_front();
        self.advance(now);
        word.unwrap_or(Word { value: 0, shift: 0 })
    }

    /// DMA で、続きの値を受け取れるか。
    pub fn accepts_dma(&self) -> bool {
        self.allows_input && self.left > 0 && !self.is_full
    }

    /// DMA で、`words` 語のまとまりを渡せるか。最後のまとまりは、足りなくても渡す。
    ///
    /// 場所が空くのを待っているブロックがあれば、渡している間に続きが出るので、足りなくてもよい。
    pub fn offers_dma(&self, words: u32, now: u64) -> bool {
        let is_enough = self.output.len() >= DMA_WORDS.min(words as usize);
        let is_last = self.is_finished() && !self.output.is_empty();
        let is_decoded = matches!(self.current, Some((_, end)) if end <= now);
        self.allows_output && (is_enough || is_last || is_decoded && !self.has_room())
    }

    /// 渡せるものがあると、状態のレジスタに出るか。続きが無いと、ブロックの途中で早めに消える。
    fn has_output(&self) -> bool {
        let rest = if self.current.is_some() {
            0
        } else if self.is_finished() {
            1
        } else {
            self.format.block_words().min(DMA_WORDS) - 7
        };
        self.output.len() > rest
    }

    /// 受け取ったものを、全部ほどいた。
    fn is_decoded(&self) -> bool {
        self.input.is_empty() && self.waiting.is_none() && self.current.is_none()
    }

    /// 命令の続きを全部受け取って、もう新しいドットは出ない。
    fn is_finished(&self) -> bool {
        self.left == 0 && self.is_decoded()
    }

    /// 次に、ひとりでに進む時刻。
    pub fn next_time(&self, now: u64) -> Option<u64> {
        let (_, end) = self.current.as_ref()?;
        (*end > now).then_some(*end)
    }

    /// `now` までに進められることを、全部進める。
    pub fn advance(&mut self, now: u64) {
        loop {
            self.read_input();
            if (self.left > 0 || self.is_finished())
                && let Some(value) = self.pending.pop_front()
            {
                self.accept(value);
                continue;
            }
            if self.current.is_none()
                && let Some(block) = self.waiting.take()
            {
                self.current = Some((block, now + BLOCK_CYCLES));
                continue;
            }
            if let Some((block, end)) = &self.current
                && *end <= now
                && self.has_room()
            {
                let values = self.waves.transform(block);
                self.current = None;
                self.finish_block(values);
                continue;
            }
            return;
        }
    }

    /// 続きの値を待っていれば続きとして、いなければ命令として受け取る。
    fn accept(&mut self, value: u32) {
        if self.left == 0 {
            self.start(value);
            return;
        }
        self.input.extend([value as u16, (value >> 16) as u16]);
        self.left -= 1;
        self.count = self.left.wrapping_sub(1) as u16;
        self.is_full |= self.left == 0 || self.input.len() >= 2 * INPUT_WORDS;
    }

    fn start(&mut self, value: u32) {
        self.format = Format::new(value >> 25);
        let command = match value >> 29 {
            1 => Some((Command::Decode, value & 0xFFFF)),
            2 => Some((Command::SetTables, if value & 1 != 0 { 32 } else { 16 })),
            3 => Some((Command::SetWaves, 32)),
            _ => None,
        };
        let Some((command, left)) = command else {
            self.count = value as u16;
            return;
        };
        self.command = command;
        self.left = left;
        self.count = left.wrapping_sub(1) as u16;
        self.reader = Reader::default();
        self.read_block = RED;
        self.block = RED;
    }

    /// たまった値を読む。次のブロックが揃ったら、前のブロックが片づくまで止まる。
    fn read_input(&mut self) {
        if !self.is_full {
            return;
        }
        match self.command {
            Command::Decode => {
                while self.waiting.is_none()
                    && let Some(code) = self.input.pop_front()
                {
                    let table = &self.tables[usize::from(self.is_tint(self.read_block))];
                    self.waiting = self.reader.push(code, table);
                    if self.waiting.is_some() {
                        self.read_block = self.following(self.read_block);
                    }
                }
            }
            Command::SetTables => {
                let bytes = self.input.drain(..).flat_map(u16::to_le_bytes);
                let places = self.tables.iter_mut().flatten();
                places.zip(bytes).for_each(|(place, byte)| *place = byte);
            }
            Command::SetWaves => {
                let values: Vec<_> = self.input.drain(..).map(|value| value as i16).collect();
                self.waves = Waves::new(&std::array::from_fn(|index| values[index]));
            }
        }
        self.is_full = !self.input.is_empty();
    }

    /// 赤か青の強さのブロックか。白黒のときは、無い。
    fn is_tint(&self, block: u8) -> bool {
        self.format.is_color() && block >= RED
    }

    /// 次のブロックの番号。白黒のときは、変わらない。
    fn following(&self, block: u8) -> u8 {
        match block {
            _ if !self.format.is_color() => RED,
            RED => BLUE,
            BLUE => LIGHT,
            LAST_LIGHT => RED,
            _ => block + 1,
        }
    }

    /// ほどいたブロックを、出す場所があるか。
    fn has_room(&self) -> bool {
        let room = if self.is_tint(self.block) {
            COLOR_ROOM
        } else {
            OUTPUT_ROOM.max(OUTPUT_WORDS.saturating_sub(self.format.block_words()))
        };
        self.output.len() <= room
    }

    fn finish_block(&mut self, values: Block) {
        match self.block {
            _ if !self.format.is_color() => self.output.extend(self.format.gray(&values)),
            RED => self.red = values,
            BLUE => self.blue = values,
            corner => {
                let words = self
                    .format
                    .color(&values, &self.red, &self.blue, corner.into());
                self.output.extend(words);
            }
        }
        self.block = self.following(self.block);
    }
}

#[cfg(test)]
mod tests;
