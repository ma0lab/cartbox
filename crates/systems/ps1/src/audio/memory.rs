//! 音の部品だけが使うメモリ。
//!
//! CPU からは直接見えない。決めた番地を部品のどこかが使うと、割り込みを出せる。

/// 16ビットずつ数えた大きさ。512KB。
pub const SIZE: usize = 1 << 18;

/// 番地のレジスタの1つ分。16ビットずつ数えて4つ、8バイトにあたる。
pub const UNIT: usize = 4;

pub struct Memory {
    data: Box<[i16]>,
    /// 使われるのを見張る番地。[`UNIT`] で割ったもの。
    pub watched: u16,
    was_touched: bool,
}

impl Default for Memory {
    fn default() -> Self {
        Self {
            data: vec![0; SIZE].into(),
            watched: 0,
            was_touched: false,
        }
    }
}

impl Memory {
    fn touch(&mut self, address: usize) {
        self.was_touched |= address / UNIT == usize::from(self.watched);
    }

    /// `address` は、16ビットずつ数えた番地。
    pub fn read(&mut self, address: usize) -> i16 {
        let address = address % SIZE;
        self.touch(address);
        self.data[address]
    }

    /// 使ったことにせずに読む。
    pub fn peek(&self, address: usize) -> i16 {
        self.data[address % SIZE]
    }

    pub fn write(&mut self, address: usize, value: i16) {
        let address = address % SIZE;
        self.touch(address);
        self.data[address] = value;
    }

    /// 見張っている番地が、前に呼んでから使われたか。
    pub fn take_touched(&mut self) -> bool {
        std::mem::take(&mut self.was_touched)
    }
}
