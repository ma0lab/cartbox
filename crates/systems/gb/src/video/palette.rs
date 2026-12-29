/// GBカラーの、4色×8組のパレット。背景用とスプライト用が1つずつある。
pub struct Palettes {
    /// 1色2バイト。下位から赤・緑・青が5ビットずつ。
    data: [u8; 64],
    /// 次に読み書きする位置。ビット7が1なら、書くたびに進む。
    index: u8,
}

impl Palettes {
    /// すべて白。
    pub fn new() -> Self {
        Self {
            data: [0xFF; 64],
            index: 0,
        }
    }

    pub fn index(&self) -> u8 {
        self.index | 0x40
    }

    pub fn set_index(&mut self, value: u8) {
        self.index = value;
    }

    /// `is_locked` は、描画中で触れないかどうか。
    pub fn read(&self, is_locked: bool) -> u8 {
        if is_locked {
            0xFF
        } else {
            self.data[self.position()]
        }
    }

    /// 描画中は書けないが、位置は進む。
    pub fn write(&mut self, value: u8, is_locked: bool) {
        if !is_locked {
            self.data[self.position()] = value;
        }
        if self.index & 0x80 != 0 {
            self.index = 0x80 | self.index.wrapping_add(1) & 0x3F;
        }
    }

    /// 赤・緑・青（各8ビット）。
    pub fn color(&self, palette: u8, color: u8) -> [u8; 3] {
        let position = usize::from(palette * 8 + color * 2);
        let value = u16::from_le_bytes([self.data[position], self.data[position + 1]]);
        [0, 5, 10].map(|shift| {
            let level = (value >> shift & 0x1F) as u8;
            level << 3 | level >> 2
        })
    }

    fn position(&self) -> usize {
        usize::from(self.index & 0x3F)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writing_advances_only_when_asked() {
        let mut palettes = Palettes::new();
        palettes.set_index(0x80 | 63);
        palettes.write(0x12, false);
        palettes.write(0x34, false);
        assert_eq!(palettes.index(), 0xC1);
        palettes.set_index(0);
        assert_eq!(palettes.read(false), 0x34);
        palettes.write(0x56, false);
        assert_eq!((palettes.index(), palettes.read(false)), (0x40, 0x56));
        palettes.set_index(63);
        assert_eq!(palettes.read(false), 0x12);
    }

    #[test]
    fn position_wraps_when_every_index_bit_is_set() {
        let mut palettes = Palettes::new();
        palettes.set_index(0xFF);
        palettes.write(0x12, false);
        assert_eq!(palettes.index(), 0xC0);
        palettes.set_index(63);
        assert_eq!(palettes.read(false), 0x12);
    }

    #[test]
    fn locked_writes_only_advance() {
        let mut palettes = Palettes::new();
        palettes.set_index(0x80);
        palettes.write(0x12, true);
        assert_eq!((palettes.index(), palettes.read(true)), (0xC1, 0xFF));
        palettes.set_index(0);
        assert_eq!(palettes.read(false), 0xFF);
    }

    #[test]
    fn colors_are_expanded_to_eight_bits() {
        let mut palettes = Palettes::new();
        // 3番目の組の2色目に、赤31・緑16・青1を書く。
        palettes.set_index(0x80 | (3 * 8 + 2 * 2));
        for value in (31_u16 | 16 << 5 | 1 << 10).to_le_bytes() {
            palettes.write(value, false);
        }
        assert_eq!(palettes.color(3, 2), [255, 132, 8]);
        assert_eq!(palettes.color(3, 1), [255; 3]);
    }
}
