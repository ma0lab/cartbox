//! 画像のメモリ。横1024・縦512の、16ビットのドットが並ぶ。

use std::ops::Range;

pub const WIDTH: u32 = 1024;
pub const HEIGHT: u32 = 512;

/// 書き込みを防ぐ印。
pub const MASK: u16 = 0x8000;

pub struct Vram(Box<[u16]>);

impl Default for Vram {
    fn default() -> Self {
        Self(vec![0; (WIDTH * HEIGHT) as usize].into())
    }
}

/// 端を越えた位置は、反対の端に回る。
fn index(x: u32, y: u32) -> usize {
    ((y % HEIGHT) * WIDTH + x % WIDTH) as usize
}

impl Vram {
    pub fn get(&self, x: u32, y: u32) -> u16 {
        self.0[index(x, y)]
    }

    pub fn get_mut(&mut self, x: u32, y: u32) -> &mut u16 {
        &mut self.0[index(x, y)]
    }

    /// `y` 行目の、`columns` のドット。横は、端を越えない範囲で渡す。
    pub fn row_mut(&mut self, y: u32, columns: Range<u32>) -> &mut [u16] {
        let start = index(0, y);
        &mut self.0[start..start + WIDTH as usize][columns.start as usize..columns.end as usize]
    }
}
