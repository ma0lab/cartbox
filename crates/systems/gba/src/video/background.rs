//! 背景の1行を、ドットごとの色にする。

use super::{WIDTH, registers::Registers};
use crate::memory::load;

/// 透明なドット。色は15ビットなので、重ならない。
pub const TRANSPARENT: u16 = 1 << 15;

/// 背景に使えるメモリの大きさ。ここから先はスプライト用。
const TILE_AREA: usize = 0x1_0000;

/// 1行分の色。
pub type Line = [u16; WIDTH];

/// 描くのに使うもの。`line` は画面の行。
pub struct Source<'a> {
    pub registers: &'a Registers,
    pub palette: &'a [u8; 0x400],
    pub vram: &'a [u8; 0x1_8000],
    pub line: u16,
}

impl Source<'_> {
    fn color(&self, index: usize) -> u16 {
        load(self.palette, 2 * index, 2) as u16 & 0x7FFF
    }

    /// 文字を並べる背景を、`out` の長さだけ描く。
    pub fn draw_text(&self, index: usize, x: usize, out: &mut [u16]) {
        let control = self.registers.background(index);
        let (width, height) = control.mosaic;
        let scroll = |offset| usize::from(self.registers.get(0x10 + 4 * index as u32 + offset));
        let (scroll_x, scroll_y) = (scroll(0), scroll(2));
        let line = usize::from(self.line);
        let y = line - line % height + scroll_y;
        // 512ドットの向きには、256ドットの表が2つ並ぶ。
        let is_wide = control.size & 1 != 0;
        let mut row_map = control.map + (y >> 3 & 31) * 64;
        if control.size & 2 != 0 && y & 256 != 0 {
            row_map += if is_wide { 0x1000 } else { 0x800 };
        }

        let mut column = usize::MAX;
        let mut dots = 0_u64;
        let mut bank = 0;
        for (dot, x) in out.iter_mut().zip(x..) {
            let x = x - x % width + scroll_x;
            if x >> 3 != column {
                column = x >> 3;
                let mut map = row_map + (column & 31) * 2;
                if is_wide && x & 256 != 0 {
                    map += 0x800;
                }
                // 表が端からはみ出す設定では、スプライト用のメモリに当たる。
                let entry = if map < TILE_AREA {
                    load(self.vram, map, 2) as usize
                } else {
                    0
                };
                let row = if entry & 0x800 != 0 {
                    7 - (y & 7)
                } else {
                    y & 7
                };
                let tile = entry & 0x3FF;
                (dots, bank) = if control.is_256_colors {
                    (self.row_of_256(control.tiles + tile * 64 + row * 8), 0)
                } else {
                    let dots = self.row_of_16(control.tiles + tile * 32 + row * 4);
                    (dots, entry >> 12 << 4)
                };
                if entry & 0x400 != 0 {
                    dots = dots.swap_bytes();
                }
            }
            let color = (dots >> (8 * (x & 7))) as usize & 0xFF;
            *dot = if color == 0 {
                TRANSPARENT
            } else {
                self.color(bank + color)
            };
        }
    }

    /// 8ドット分の、色の番号。左のドットから、8ビットずつ。
    fn row_of_256(&self, address: usize) -> u64 {
        if address >= TILE_AREA {
            return 0;
        }
        u64::from(load(self.vram, address, 4)) | u64::from(load(self.vram, address + 4, 4)) << 32
    }

    fn row_of_16(&self, address: usize) -> u64 {
        if address >= TILE_AREA {
            return 0;
        }
        spread(load(self.vram, address, 4))
    }

    /// 拡大・回転する背景と、1ドットずつ色を持つ背景を描く。
    ///
    /// `origin` は、行の左端に当たる絵の位置（小数8ビット）。
    pub fn draw_affine(&self, index: usize, origin: [i32; 2], x: usize, out: &mut [u16]) {
        let control = self.registers.background(index);
        let width = control.mosaic.0;
        let base = 0x20 + 0x10 * (index as u32 - 2);
        let step = [0, 4].map(|offset| i32::from(self.registers.get(base + offset) as i16));
        let mode = self.registers.mode();
        for (dot, x) in out.iter_mut().zip(x..) {
            let x = (x - x % width) as i32;
            let [x, y] = [0, 1].map(|axis| (origin[axis] + step[axis] * x) >> 8);
            *dot = match mode {
                3 => self.bitmap_color(x, y, 240, 160, 0),
                4 => self.bitmap_index(x, y),
                5 => self.bitmap_color(x, y, 160, 128, self.registers.frame_offset()),
                _ => {
                    let size = 128 << control.size;
                    if control.wraps || (0..size).contains(&x) && (0..size).contains(&y) {
                        let (x, y) = ((x & (size - 1)) as usize, (y & (size - 1)) as usize);
                        let map = control.map + (y >> 3) * (size as usize >> 3) + (x >> 3);
                        self.affine_tile(control.tiles, map, x & 7, y & 7)
                    } else {
                        TRANSPARENT
                    }
                }
            };
        }
    }

    fn affine_tile(&self, tiles: usize, map: usize, x: usize, y: usize) -> u16 {
        if map >= TILE_AREA {
            return TRANSPARENT;
        }
        let address = tiles + usize::from(self.vram[map]) * 64 + y * 8 + x;
        if address >= TILE_AREA {
            return TRANSPARENT;
        }
        self.indexed(self.vram[address])
    }

    fn indexed(&self, index: u8) -> u16 {
        if index == 0 {
            TRANSPARENT
        } else {
            self.color(index.into())
        }
    }

    fn bitmap_color(&self, x: i32, y: i32, width: i32, height: i32, base: usize) -> u16 {
        if !(0..width).contains(&x) || !(0..height).contains(&y) {
            return TRANSPARENT;
        }
        load(self.vram, base + 2 * (y * width + x) as usize, 2) as u16 & 0x7FFF
    }

    fn bitmap_index(&self, x: i32, y: i32) -> u16 {
        if !(0..240).contains(&x) || !(0..160).contains(&y) {
            return TRANSPARENT;
        }
        self.indexed(self.vram[self.registers.frame_offset() + (y * 240 + x) as usize])
    }
}

/// 4ビットずつの8個を、8ビットずつに広げる。
fn spread(dots: u32) -> u64 {
    let dots = u64::from(dots);
    let dots = (dots | dots << 16) & 0x0000_FFFF_0000_FFFF;
    let dots = (dots | dots << 8) & 0x00FF_00FF_00FF_00FF;
    (dots | dots << 4) & 0x0F0F_0F0F_0F0F_0F0F
}
