//! 圧縮された音をほどく。音の部品と、ディスクの音の両方で使う。

use super::saturate;

/// ひとまとまりから作られる値の数。
pub const BLOCK_SAMPLES: usize = 28;

/// 前の2つの値に掛ける重み。1の大きさは64。
const WEIGHTS: [[i32; 2]; 5] = [[0, 0], [60, 0], [115, -52], [98, -55], [122, -60]];

/// 決められていない縮め方は、これと同じになる。
const RESERVED_SHIFT: u8 = 9;
const MAX_SHIFT: u8 = 12;

/// ひとまとまりに共通の、ほどき方。
#[derive(Debug, Clone, Copy)]
pub struct Method {
    shift: u8,
    weights: [i32; 2],
}

impl Method {
    /// `header` は、まとまりの先頭の1バイト。
    pub fn new(header: u8) -> Self {
        let shift = header & 0xF;
        let filter = usize::from(header >> 4 & 7);
        Self {
            shift: if shift > MAX_SHIFT {
                RESERVED_SHIFT
            } else {
                shift
            },
            weights: WEIGHTS[filter.min(WEIGHTS.len() - 1)],
        }
    }
}

/// 直前の2つの値。新しい順。
#[derive(Debug, Clone, Copy, Default)]
pub struct History([i16; 2]);

impl History {
    /// 次の値をほどく。`code` は、圧縮された値を上に詰めたもの。
    pub fn decode(&mut self, code: i16, method: Method) -> i16 {
        let [last, older] = self.0;
        let [a, b] = method.weights;
        let base = (i32::from(last) * a + i32::from(older) * b + 32) >> 6;
        let sample = saturate(i32::from(code >> method.shift) + base);
        self.0 = [sample, last];
        sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_built_on_the_previous_ones() {
        let mut history = History::default();
        let mut decode = |code: u16, header| history.decode(code as i16, Method::new(header));
        assert_eq!(decode(0x7000, 0x00), 0x7000);
        // 60 / 64 だけ残る。
        assert_eq!(decode(0, 0x10), 0x6900);
        // 115 * 6900h - 52 * 7000h を、64で割って丸める。
        let expected = (0x6900 * 115 - 0x7000 * 52 + 32) / 64;
        assert_eq!(i32::from(decode(0, 0x20)), expected);
        assert_eq!(decode(0x7000, 0x0C), 7);
        assert_eq!(decode(0x8000, 0x0C), -8);
        assert_eq!(decode(0x7000, 0x0D), 0x38);
    }

    #[test]
    fn values_do_not_overflow() {
        let mut history = History::default();
        let method = Method::new(0x10);
        (0..20).for_each(|_| _ = history.decode(0x7000, method));
        assert_eq!(history.decode(0x7000, method), i16::MAX);
    }
}
