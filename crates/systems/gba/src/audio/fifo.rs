//! 録音した音を、順に送り出すところ。DMA が足し、タイマーが1つずつ取り出す。

/// ためられる数。1つに4つ分の音が入る。
const CAPACITY: usize = 7;
/// 残りがこれ以下になったら、次を頼む。DMA は、一度に4つ足す。
const LOW: usize = 3;

#[derive(Default)]
pub struct Fifo {
    words: [u32; CAPACITY],
    start: usize,
    count: usize,
    /// 最後に書かれた値。一部だけを書いたときは、残りにこれが使われる。
    written: u32,
    /// 取り出している途中の値と、残りの音の数。
    playing: u32,
    left: u32,
    /// いま鳴らしている高さ。
    sample: i8,
}

impl Fifo {
    /// `mask` のビットだけを書く。いっぱいのときは、空になる。
    pub fn write(&mut self, value: u32, mask: u32) {
        self.written = self.written & !mask | value & mask;
        if self.count == CAPACITY {
            self.count = 0;
            return;
        }
        self.words[(self.start + self.count) % CAPACITY] = self.written;
        self.count += 1;
    }

    /// ためた音を捨てる。
    pub fn clear(&mut self) {
        *self = Self {
            sample: self.sample,
            ..Self::default()
        };
    }

    /// 次の音へ進む。続きを頼むときに `true` を返す。
    pub fn advance(&mut self) -> bool {
        let is_low = self.count <= LOW;
        if self.left == 0 && self.count != 0 {
            self.playing = self.words[self.start];
            self.start = (self.start + 1) % CAPACITY;
            self.count -= 1;
            self.left = 4;
        }
        // 空になったあとは、0が続く。
        self.sample = self.playing as i8;
        self.playing >>= 8;
        self.left = self.left.saturating_sub(1);
        is_low
    }

    pub fn sample(&self) -> i8 {
        self.sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(fifo: &mut Fifo, count: usize) -> Vec<i8> {
        let advance = |_| {
            fifo.advance();
            fifo.sample()
        };
        (0..count).map(advance).collect()
    }

    #[test]
    fn samples_come_out_in_order() {
        let mut fifo = Fifo::default();
        // 端を越えて使い続ける。
        for round in 0..10 {
            let first = round * 8;
            let word = |first: u32| u32::from_le_bytes([0, 1, 2, 3].map(|i| (first + i) as u8));
            fifo.write(word(first), u32::MAX);
            fifo.write(word(first + 4), u32::MAX);
            let expected: Vec<i8> = (first..first + 8).map(|sample| sample as i8).collect();
            assert_eq!(play(&mut fifo, 8), expected);
        }
        fifo.write(0x0000_80FF, u32::MAX);
        assert_eq!(play(&mut fifo, 6), [-1, -128, 0, 0, 0, 0]);
    }

    #[test]
    fn partial_writes_keep_the_other_samples() {
        let mut fifo = Fifo::default();
        fifo.write(0x0403_0201, u32::MAX);
        fifo.write(0x0000_7F00, 0x0000_FF00);
        assert_eq!(play(&mut fifo, 8), [1, 2, 3, 4, 1, 0x7F, 3, 4]);
    }

    #[test]
    fn asks_for_more_when_half_empty() {
        let mut fifo = Fifo::default();
        for _ in 0..5 {
            fifo.write(0, u32::MAX);
        }
        let asked: Vec<bool> = (0..9).map(|_| fifo.advance()).collect();
        // 残りは、1つ目を取り出すと4、2つ目を取り出すと3になる。
        assert_eq!(
            asked,
            [false, false, false, false, false, true, true, true, true]
        );
    }

    #[test]
    fn writing_too_much_empties_it() {
        let mut fifo = Fifo::default();
        for _ in 0..8 {
            fifo.write(0x0101_0101, u32::MAX);
        }
        assert_eq!(play(&mut fifo, 2), [0, 0]);
        fifo.write(0x0202_0202, u32::MAX);
        assert_eq!(play(&mut fifo, 1), [2]);
    }

    #[test]
    fn clearing_keeps_the_current_sample() {
        let mut fifo = Fifo::default();
        fifo.write(0x0403_0201, u32::MAX);
        fifo.advance();
        fifo.clear();
        assert_eq!(fifo.sample(), 1);
        assert_eq!(play(&mut fifo, 1), [0]);
    }
}
