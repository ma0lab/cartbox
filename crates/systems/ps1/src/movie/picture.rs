//! ほどいた明るさと色を、メモリに置く形のドットにする。

use super::block::{AREA, Block, SIZE};

/// 出すドットの形。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Depth {
    /// 白黒の16段階。
    Gray4,
    /// 白黒の256段階。
    Gray8,
    Color24,
    Color15,
}

/// 命令で決まる、ドットの出し方。状態のレジスタの、ビット23〜26と同じ並び。
#[derive(Debug, Clone, Copy, Default)]
pub struct Format(u8);

/// 出てくる1語と、メモリでの置き場所。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Word {
    pub value: u32,
    /// DMA が1語をメモリに置くとき、続きの番地から何語ずらすか。
    ///
    /// ブロックは1つずつ出てくるので、4つを縦横に並べるために使う。
    pub shift: i32,
}

impl Format {
    pub fn new(bits: u32) -> Self {
        Self(bits as u8 & 0xF)
    }

    pub fn bits(self) -> u32 {
        self.0.into()
    }

    fn depth(self) -> Depth {
        match self.0 >> 2 {
            0 => Depth::Gray4,
            1 => Depth::Gray8,
            2 => Depth::Color24,
            _ => Depth::Color15,
        }
    }

    pub fn is_color(self) -> bool {
        matches!(self.depth(), Depth::Color24 | Depth::Color15)
    }

    /// 1つのブロックの、1行の語数。
    fn row_words(self) -> usize {
        match self.depth() {
            Depth::Gray4 => 1,
            Depth::Gray8 => 2,
            Depth::Color24 => 6,
            Depth::Color15 => 4,
        }
    }

    pub fn block_words(self) -> usize {
        self.row_words() * SIZE
    }

    /// 明るさか色を、`bits` ビットに丸める。符号無しのときは、真ん中を0から半分の高さにずらす。
    ///
    /// 資料では、白黒は先に符号付き9ビットに切る。実機の記録には、はみ出す値が無くて
    /// 確かめられないので、切らずに収める。
    fn quantize(self, value: i32, bits: u32) -> u32 {
        let cut = 8 - bits;
        let half = 1 << (bits - 1);
        let value = (value.clamp(-0x80, 0x7F) + (1 << cut >> 1)) >> cut;
        let value = value.min(half - 1);
        let is_signed = self.0 & 2 != 0;
        let value = if is_signed { value } else { value + half };
        value as u32 & ((1 << bits) - 1)
    }

    /// 白黒のブロックを、語にする。
    pub fn gray(self, light: &Block) -> impl Iterator<Item = Word> {
        let bits = if self.depth() == Depth::Gray4 { 4 } else { 8 };
        light.chunks(32 / bits as usize).map(move |dots| {
            let value = dots.iter().rev().fold(0, |word, light| {
                word << bits | self.quantize((*light).into(), bits)
            });
            Word { value, shift: 0 }
        })
    }

    /// 明るさのブロックに色を付けて、語にする。`corner` は、左上・右上・左下・右下の順。
    ///
    /// `red` と `blue` は、4つのブロックで共通の、縦横が半分の細かさの色。
    pub fn color(
        self,
        light: &Block,
        red: &Block,
        blue: &Block,
        corner: usize,
    ) -> impl Iterator<Item = Word> {
        let origin = corner / 2 * (AREA / 2) + corner % 2 * (SIZE / 2);
        let mut words = vec![0; self.block_words()];
        for (index, light) in light.iter().enumerate() {
            let (x, y) = (index % SIZE, index / SIZE);
            let place = origin + y / 2 * SIZE + x / 2;
            let colors = mix((*light).into(), red[place].into(), blue[place].into());
            if self.depth() == Depth::Color15 {
                let [red, green, blue] = colors.map(|color| self.quantize(color, 5));
                let mask = u32::from(self.0 & 1) << 15;
                let dot = red | green << 5 | blue << 10 | mask;
                words[index / 2] |= dot << (16 * (index % 2));
            } else {
                for (channel, color) in colors.into_iter().enumerate() {
                    let byte = 3 * index + channel;
                    words[byte / 4] |= self.quantize(color, 8) << (8 * (byte % 4));
                }
            }
        }
        let row = self.row_words();
        words.into_iter().enumerate().map(move |(index, value)| {
            let line = corner / 2 * SIZE + index / row;
            let target = line * 2 * row + corner % 2 * row + index % row;
            let source = corner * SIZE * row + index;
            Word {
                value,
                shift: target as i32 - source as i32,
            }
        })
    }
}

/// 明るさと、赤と青の強さから、赤・緑・青を作る。重みの1の大きさは256。
fn mix(light: i32, red: i32, blue: i32) -> [i32; 3] {
    let round = |value: i32| (value + 0x80) >> 8;
    [
        light + round(359 * red),
        light + round(-88 * blue - 183 * red),
        light + round(454 * blue),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 深さと、符号と、一番上のビット。
    fn format(depth: u32, is_signed: bool, has_mask: bool) -> Format {
        Format::new(depth << 2 | u32::from(is_signed) << 1 | u32::from(has_mask))
    }

    #[test]
    fn brightness_is_limited_and_rounded() {
        let mut light = [0; AREA];
        light[..8].copy_from_slice(&[-300, -128, -121, -120, 0, 119, 120, 300]);
        let first = |format: Format| format.gray(&light).next().unwrap().value;
        assert_eq!(first(format(0, false, false)), 0xFFF8_1000);
        assert_eq!(first(format(0, true, false)), 0x7770_9888);
        assert_eq!(first(format(1, false, false)), 0x0807_0000);
        assert_eq!(first(format(1, true, false)), 0x8887_8080);
        assert_eq!(format(0, false, false).gray(&light).count(), 8);
        assert_eq!(format(1, false, false).gray(&light).count(), 16);
    }

    #[test]
    fn colors_are_mixed_from_the_matching_corner() {
        let mut red = [0; AREA];
        // 右下のブロックの、左上の2つずつ。
        red[4 * SIZE + 4] = 100;
        let words = |format: Format, corner| -> Vec<Word> {
            format.color(&[0; AREA], &red, &[0; AREA], corner).collect()
        };
        let words15 = words(format(3, false, true), 3);
        let red_dot = 0x8000 | 16 << 10 | 7 << 5 | 31;
        assert_eq!(words15[0].value, red_dot << 16 | red_dot);
        assert_eq!(words15[4].value, red_dot << 16 | red_dot);
        assert_eq!(words15[1].value, 0xC210_C210);
        assert_eq!(words(format(3, false, true), 0)[0].value, 0xC210_C210);
        let words24 = words(format(2, false, false), 3);
        assert_eq!(words24[0].value, 0xFF80_39FF);
        assert_eq!(words24[1].value, 0x8080_8039);
    }

    #[test]
    fn four_blocks_fill_one_square() {
        for (depth, row) in [(3, 8), (2, 12)] {
            let format = format(depth, false, false);
            let count = 4 * format.block_words();
            let mut order = vec![0; count];
            for corner in 0..4 {
                let words = format.color(&[0; AREA], &[0; AREA], &[0; AREA], corner);
                for (index, word) in words.enumerate() {
                    let source = corner * format.block_words() + index;
                    order[(source as i32 + word.shift) as usize] = source;
                }
            }
            // 1行目は、左上の1行目のあとに、右上の1行目が続く。
            let half = row / 2;
            let right = format.block_words();
            assert_eq!(order[half - 1..=half], [half - 1, right]);
            assert_eq!(order[row], half);
            let mut sorted = order.clone();
            sorted.sort_unstable();
            assert!(sorted.into_iter().eq(0..count));
        }
    }
}
