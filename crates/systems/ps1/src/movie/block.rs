//! 圧縮された、縦横8つずつの値をほどく。

pub const SIZE: usize = 8;
pub const AREA: usize = SIZE * SIZE;

/// 縦横8つずつの値。左上から、横に並ぶ。
pub type Block = [i16; AREA];

/// ブロックの残りが、全部0の印。ブロックの前にあるものは、読みとばす。
const END: u16 = 0xFE00;

/// 圧縮された値の並び順。斜めに往復する。
const ORDER: [u8; AREA] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// 1つのブロックを、少しずつ読む。
#[derive(Default)]
pub struct Reader(Option<Progress>);

struct Progress {
    values: Block,
    position: usize,
    scale: i32,
}

impl Reader {
    /// 16ビットを1つ読む。ブロックが揃ったら、0.5刻みの値を返す。`table` は、並び順ごとの粗さ。
    pub fn push(&mut self, code: u16, table: &[u8; AREA]) -> Option<Block> {
        // 下の10ビットは、符号付きの値。
        let level = i32::from((code << 6) as i16 >> 6);
        let upper = code >> 10;
        let progress = match &mut self.0 {
            None if code == END => return None,
            None => {
                let mut values = [0; AREA];
                let step = if upper == 0 { 2 } else { i32::from(table[0]) };
                values[0] = limit(level * step * 2);
                self.0.insert(Progress {
                    values,
                    position: 0,
                    scale: upper.into(),
                })
            }
            Some(progress) => {
                progress.position += usize::from(upper) + 1;
                let position = progress.position;
                if position < AREA {
                    let (place, value) = if progress.scale == 0 {
                        (position, level * 4)
                    } else {
                        let product = level * i32::from(table[position]) * progress.scale;
                        (ORDER[position].into(), round_to_odd(product))
                    };
                    progress.values[place] = limit(value);
                }
                progress
            }
        };
        if progress.position < AREA - 1 {
            return None;
        }
        self.0.take().map(|progress| progress.values)
    }
}

/// 8で割って、0.5刻みにする。偶数になったら、0に近いほうの奇数にする。
///
/// ps1-tests の mdec/frame の、実機の絵に合わせた。
fn round_to_odd(product: i32) -> i32 {
    let value = product >> 2;
    if value % 2 == 0 {
        value - value.signum()
    } else {
        value
    }
}

fn limit(value: i32) -> i16 {
    value.clamp(-0x800, 0x7FF) as i16
}

/// 細かさごとの強さから、8つずつの並びを作るための波。
#[derive(Clone, Copy)]
pub struct Waves([i32; AREA]);

impl Waves {
    pub fn new(values: &Block) -> Self {
        // 下の3ビットは、使われない。
        Self(values.map(|value| i32::from(value / 8)))
    }

    /// 縦と横の細かさごとの強さを、場所ごとの値に戻す。
    ///
    /// 途中の丸め方は、ps1-tests の mdec/frame と mdec/8bit の、実機の値に一番近いもの。
    /// 256段階で、1つずれることがある。
    pub fn transform(&self, block: &Block) -> Block {
        let mut rows = [0; AREA];
        for (index, value) in rows.iter_mut().enumerate() {
            let (y, x) = (index / SIZE, index % SIZE);
            let parts = (0..SIZE).map(|z| self.0[z * SIZE + y] * i32::from(block[z * SIZE + x]));
            *value = parts.sum::<i32>() / 0x800;
        }
        std::array::from_fn(|index| {
            let (y, x) = (index / SIZE, index % SIZE);
            let parts = (0..SIZE).map(|z| self.0[z * SIZE + x] * rows[y * SIZE + z]);
            ((parts.sum::<i32>() + 0x8000) >> 16) as i16
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: [u8; AREA] = [16; AREA];

    fn read(codes: &[u16]) -> Option<Block> {
        let mut reader = Reader::default();
        codes.iter().find_map(|code| reader.push(*code, &TABLE))
    }

    #[test]
    fn values_are_placed_diagonally() {
        // 前の詰めものと、1つとばした値。
        let block = read(&[END, 0x0400 | 3, 0x0400 | 1, 0, 0x0400 | 0x3FF, END]).unwrap();
        let mut expected = [0; AREA];
        expected[0] = 3 * 16 * 2;
        expected[8] = 3;
        // -4 は、0に近いほうの奇数になる。
        expected[2] = -3;
        assert_eq!(block, expected);
    }

    #[test]
    fn full_blocks_need_no_end_mark() {
        let mut codes = vec![0x0400];
        codes.extend([1; AREA - 1]);
        assert!(read(&codes[..AREA - 1]).is_none());
        assert!(read(&codes).is_some());
        assert!(read(&[0x0400, 62 << 10]).is_some());
    }

    #[test]
    fn values_without_a_scale_skip_the_table() {
        let block = read(&[5, 0x0400 | 7, 0x1FF, END]).unwrap();
        assert_eq!(block[..4], [20, 0, 28, 0x1FF * 4]);
        let block = read(&[0x1FF, 0x200, END]).unwrap();
        assert_eq!(block[..2], [0x7FC, -0x800]);
    }

    #[test]
    fn halves_are_rounded_to_odd() {
        for (product, expected) in [
            (0, 0),
            (3, 0),
            (4, 1),
            (8, 1),
            (12, 3),
            (16, 3),
            (-1, -1),
            (-8, -1),
            (-9, -3),
            (-16, -3),
        ] {
            assert_eq!(round_to_odd(product), expected, "{product}");
        }
    }
}
