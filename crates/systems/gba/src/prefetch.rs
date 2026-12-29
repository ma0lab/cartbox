//! カセットの先読み。CPU がカセットを使わない間に、続きの命令を読んでおく。

use crate::media::PAGE_MASK;

/// ためておける数（16ビットずつ）。
const CAPACITY: u32 = 8;

#[derive(Default)]
pub struct Prefetch {
    is_active: bool,
    /// CPU がカセットを使わない間に、先へ進んだことがある。
    is_ahead: bool,
    /// ためた中の、先頭の番地。
    head: u32,
    count: u32,
    /// いま読んでいるものが、読み終わるまでのクロック数。0なら、読んでいない。
    countdown: u32,
    /// 1つ読むのにかかるクロック数。
    cycles: u32,
}

impl Prefetch {
    /// `address` から先を、読み始める。
    pub fn start(&mut self, address: u32, cycles: u32) {
        *self = Self {
            is_active: true,
            is_ahead: false,
            head: address,
            count: 0,
            countdown: cycles,
            cycles,
        };
    }

    /// カセットをほかの読み書きに使うので、ためたものを捨てる。
    ///
    /// ちょうど読み終わるところなら、終わるのを1クロック待つ。待つときに `true` を返す。
    pub fn stop(&mut self) -> bool {
        let waits = self.is_active && self.countdown == 1;
        self.is_active = false;
        self.countdown = 0;
        waits
    }

    pub fn advance(&mut self, mut cycles: u32) {
        while self.countdown != 0 && cycles >= self.countdown {
            cycles -= self.countdown;
            if !self.is_blocked() {
                self.count += 1;
            }
            self.countdown = if self.count == CAPACITY {
                0
            } else {
                self.cycles
            };
        }
        if self.countdown != 0 {
            self.countdown -= cycles;
        }
    }

    /// 128KB の境目まで読んだ。読む動きは続くが、ためられない。
    fn is_blocked(&self) -> bool {
        self.head.wrapping_add(2 * self.count) & PAGE_MASK == 0
    }

    pub fn is_active(&self) -> bool {
        self.is_active
    }

    /// `address` から `count` 個を取り出せるまでのクロック数。先読みに無ければ `None`。
    pub fn wait(&mut self, address: u32, count: u32, is_sequential: bool) -> Option<u32> {
        if !self.is_active || address != self.head {
            return None;
        }
        self.is_ahead |= self.count != 0 || self.countdown != self.cycles;
        // まだ先へ進んでいないところへ飛ぶと、CPU が自分で読み直す。
        if !is_sequential && !self.is_ahead {
            return None;
        }
        match count.saturating_sub(self.count) {
            0 => Some(0),
            _ if self.countdown == 0 || self.is_blocked() => None,
            missing => Some(self.countdown + (missing - 1) * self.cycles),
        }
    }

    /// 先頭の `count` 個を取り出す。
    pub fn take(&mut self, count: u32) {
        self.head = self.head.wrapping_add(2 * count);
        self.count -= count;
    }
}
