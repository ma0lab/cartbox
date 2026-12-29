//! 画面のレジスタ（0400_0000〜0400_0057）。

/// DISPCNT のビット。
pub mod control {
    pub const FRAME: u16 = 1 << 4;
    /// H-Blank の間、スプライトの用意を止めて、OAM を空ける。
    pub const HBLANK_FREE: u16 = 1 << 5;
    /// スプライトの文字が、番号の順に並ぶ。
    pub const LINEAR_OBJECTS: u16 = 1 << 6;
    /// 何も描かず、白くする。
    pub const BLANK: u16 = 1 << 7;
    pub const OBJECTS: u16 = 1 << 12;
    pub const WINDOW0: u16 = 1 << 13;
    pub const OBJECT_WINDOW: u16 = 1 << 15;
    pub const ANY_WINDOW: u16 = 7 << 13;
}

pub struct Registers {
    values: [u16; 0x2C],
}

/// 背景1枚の設定。
pub struct Background {
    /// 画面用メモリの中の、文字の絵の位置。
    pub tiles: usize,
    /// 文字の番号の表の位置。
    pub map: usize,
    pub size: usize,
    pub is_256_colors: bool,
    /// 端からはみ出したとき、反対側に戻る。
    pub wraps: bool,
    /// モザイクの1マスの、横と縦のドット数。
    pub mosaic: (usize, usize),
}

impl Registers {
    /// 起動プログラムが終わった直後。拡大も回転もしない。
    pub fn after_boot() -> Self {
        let mut values = [0; 0x2C];
        for address in [0x20, 0x26, 0x30, 0x36] {
            values[address / 2] = 0x100;
        }
        Self { values }
    }

    pub fn get(&self, address: u32) -> u16 {
        self.values[(address >> 1) as usize]
    }

    /// `mask` のビットだけを書く。使われていないビットは、0のまま。
    pub fn set(&mut self, address: u32, value: u16, mask: u16) {
        let mask = mask
            & match address {
                0x00 => 0xFFF7,
                0x08 | 0x0A => 0xDFFF,
                0x10..=0x1E => 0x01FF,
                0x48 | 0x4A => 0x3F3F,
                0x50 => 0x3FFF,
                0x52 => 0x1F1F,
                _ => 0xFFFF,
            };
        if let Some(register) = self.values.get_mut((address >> 1) as usize) {
            *register = *register & !mask | value & mask;
        }
    }

    pub fn control(&self) -> u16 {
        self.values[0]
    }

    pub fn mode(&self) -> u16 {
        self.values[0] & 7
    }

    /// 絵を1ドットずつ持つ画面モードか。
    pub fn is_bitmap(&self) -> bool {
        self.mode() >= 3
    }

    /// 画面用メモリの中の、スプライト用の始まり。
    pub fn object_area(&self) -> usize {
        if self.is_bitmap() { 0x1_4000 } else { 0x1_0000 }
    }

    /// 2枚の絵を切り替える画面モードで、出しているほうの位置。
    pub fn frame_offset(&self) -> usize {
        if self.control() & control::FRAME != 0 {
            0xA000
        } else {
            0
        }
    }

    pub fn background(&self, index: usize) -> Background {
        let value = usize::from(self.values[4 + index]);
        Background {
            tiles: (value >> 2 & 3) * 0x4000,
            map: (value >> 8 & 31) * 0x800,
            size: value >> 14,
            is_256_colors: value & 0x80 != 0,
            wraps: value & 0x2000 != 0,
            mosaic: if value & 0x40 != 0 {
                self.mosaic(0)
            } else {
                (1, 1)
            },
        }
    }

    pub fn object_mosaic(&self) -> (usize, usize) {
        self.mosaic(8)
    }

    fn mosaic(&self, shift: u32) -> (usize, usize) {
        let value = usize::from(self.get(0x4C)) >> shift;
        ((value & 15) + 1, (value >> 4 & 15) + 1)
    }

    /// 拡大・回転の、絵の基準の位置。28ビットの符号付き。
    pub fn reference(&self, index: usize) -> [i32; 2] {
        [0x28, 0x2C].map(|address| {
            let address = address + 0x10 * index as u32;
            let value = u32::from(self.get(address)) | u32::from(self.get(address + 2)) << 16;
            (value << 4) as i32 >> 4
        })
    }
}
