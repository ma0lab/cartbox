//! 3つのタイマー。
//!
//! 数えている値は、読み書きするときと、区切りの時刻だけに計算する。

use crate::interrupt;

/// 画面の空き時間に合わせて動かす。
const MODE_SYNC: u32 = 1 << 0;
/// 目標の値に着いたら、0に戻す。
const MODE_RESET_AT_TARGET: u32 = 1 << 3;
const MODE_TARGET_INTERRUPT: u32 = 1 << 4;
const MODE_MAX_INTERRUPT: u32 = 1 << 5;
const MODE_REPEAT: u32 = 1 << 6;
const MODE_TOGGLE: u32 = 1 << 7;
/// 割り込みを出していないときに1になる。
const MODE_NOT_REQUESTED: u32 = 1 << 10;
const MODE_TARGET_REACHED: u32 = 1 << 11;
const MODE_MAX_REACHED: u32 = 1 << 12;
/// 書き込める部分。
const MODE_MASK: u32 = 0x3FF;

const MAX: u64 = 0xFFFF;
/// CPU のクロックを数えるとき、値を入れ直してから数え始めるまでの遅れ。
const START_DELAY: u64 = 1;
/// CPU のクロックを数えるとき、目標の値から0に戻って、数え始めるまでのクロック数。
const RESET_DELAY: u64 = 2;

/// 数えるもの。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Clock,
    ClockBy8,
    /// 画面の横のドット。
    Dot,
    /// 画面の行。
    Line,
}

/// ある時刻に、数えるものがいくつ進んでいるか。
#[derive(Debug, Clone, Copy)]
pub struct Moment {
    /// 電源を入れてからの、CPU のクロック数。
    pub clock: u64,
    pub dots: u64,
    pub lines: u64,
    /// 1ドットの長さ。CPU のクロック数で、`(分子, 分母)`。
    pub dot_length: (u64, u64),
}

impl Moment {
    fn position(&self, source: Source) -> u64 {
        match source {
            Source::Clock => self.clock,
            Source::ClockBy8 => self.clock / 8,
            Source::Dot => self.dots,
            Source::Line => self.lines,
        }
    }

    /// `position` まで進む時刻。早いことはあるが、遅くはならない。PAL の横320ドットだけは、
    /// 1行を少し多く数えるので、最大で1クロック遅れる。行は、いつ進むか分からない。
    fn time_of(&self, source: Source, position: u64) -> Option<u64> {
        let left = position.saturating_sub(self.position(source));
        match source {
            Source::Clock => Some(position),
            Source::ClockBy8 => Some(8 * position),
            Source::Dot => {
                let (cycles, dots) = self.dot_length;
                Some(self.clock + (left.saturating_sub(1) * cycles / dots).max(1))
            }
            Source::Line => None,
        }
    }
}

#[derive(Default)]
struct Timer {
    mode: u32,
    target: u64,
    /// 数えるものが `since` まで進んだときの値。
    counter: u64,
    since: u64,
    is_blank: bool,
    /// 設定してから、画面の空き時間になったことがあるか。
    was_blank: bool,
    /// 1回だけの割り込みを、もう出した。
    is_spent: bool,
}

impl Timer {
    fn source(&self, index: usize) -> Source {
        match (index, self.mode >> 8 & 3) {
            (0, 1 | 3) => Source::Dot,
            (1, 1 | 3) => Source::Line,
            (2, 2 | 3) => Source::ClockBy8,
            _ => Source::Clock,
        }
    }

    fn sync(&self) -> Option<u32> {
        (self.mode & MODE_SYNC != 0).then_some(self.mode >> 1 & 3)
    }

    fn is_paused(&self, index: usize) -> bool {
        match (index, self.sync()) {
            (_, None) => false,
            (2, Some(sync)) => matches!(sync, 0 | 3),
            (_, Some(0)) => self.is_blank,
            (_, Some(1)) => false,
            (_, Some(2)) => !self.is_blank,
            (_, Some(_)) => !self.was_blank,
        }
    }

    /// 割り込みを出すことがあるか。
    fn is_armed(&self) -> bool {
        self.mode & (MODE_TARGET_INTERRUPT | MODE_MAX_INTERRUPT) != 0 && !self.is_spent
    }

    /// 目標の値に着いていて、次に0へ戻る。
    fn is_resetting(&self) -> bool {
        self.mode & MODE_RESET_AT_TARGET != 0 && self.counter == self.target
    }

    /// 読んだときの値。CPU のクロックのほかを数えているときは、目標の値に着くと、すぐ0になる。
    fn value(&self, source: Source) -> u64 {
        if self.is_resetting() && source != Source::Clock {
            0
        } else {
            self.counter
        }
    }

    /// 次の区切り（目標の値か、最大の値）までに数える数。
    fn distance(&self, source: Source) -> u64 {
        let Self {
            counter, target, ..
        } = *self;
        if self.is_resetting() {
            (reset_delay(source) + target).max(1)
        } else if counter < target {
            target - counter
        } else if counter < MAX {
            MAX - counter
        } else {
            1 + target
        }
    }

    /// 値を入れ直す。
    fn set(&mut self, counter: u64, index: usize, now: &Moment) {
        let source = self.source(index);
        self.counter = counter;
        self.since = now.position(source);
        if source == Source::Clock {
            self.since += START_DELAY;
        }
    }

    /// ここまでに数えた分を、値に入れる。割り込みを出すときに `true` を返す。
    fn settle(&mut self, index: usize, now: &Moment) -> bool {
        let source = self.source(index);
        let position = now.position(source);
        let mut left = position.saturating_sub(self.since);
        self.since = self.since.max(position);
        if self.is_paused(index) {
            return false;
        }

        let mut requests = false;
        while left > 0 {
            let distance = self.distance(source);
            if left < distance {
                self.advance(left, source);
                break;
            }
            left -= distance;
            requests |= self.reach();
            // 誰にも知らせない間の、同じくり返しを飛ばす。
            if self.is_resetting() && !self.is_armed() {
                left %= self.distance(source);
            }
        }
        requests
    }

    /// 次の区切りより手前まで進む。
    fn advance(&mut self, count: u64, source: Source) {
        if self.is_resetting() {
            let delay = reset_delay(source);
            self.counter = count.saturating_sub(delay);
            self.since += delay.saturating_sub(count);
        } else {
            self.counter = (self.counter + count) & MAX;
        }
    }

    /// 次の区切りに着く。
    fn reach(&mut self) -> bool {
        let is_next_target =
            self.is_resetting() || self.counter < self.target || self.counter == MAX;
        self.counter = if is_next_target { self.target } else { MAX };
        let mut requests = false;
        if self.counter == self.target {
            self.mode |= MODE_TARGET_REACHED;
            requests |= self.fire(MODE_TARGET_INTERRUPT);
        }
        if self.counter == MAX {
            self.mode |= MODE_MAX_REACHED;
            requests |= self.fire(MODE_MAX_INTERRUPT);
        }
        requests
    }

    /// `condition` の割り込みが許可されていれば出す。
    fn fire(&mut self, condition: u32) -> bool {
        if self.mode & condition == 0 || self.is_spent {
            return false;
        }
        self.is_spent = self.mode & MODE_REPEAT == 0;
        if self.mode & MODE_TOGGLE == 0 {
            return true;
        }
        self.mode ^= MODE_NOT_REQUESTED;
        self.mode & MODE_NOT_REQUESTED == 0
    }

    /// 次に区切りに着く時刻。割り込みを出さないなら、無い。
    fn next_time(&self, index: usize, now: &Moment) -> Option<u64> {
        if !self.is_armed() || self.is_paused(index) {
            return None;
        }
        let source = self.source(index);
        now.time_of(source, self.since + self.distance(source))
    }
}

fn reset_delay(source: Source) -> u64 {
    if source == Source::Clock {
        RESET_DELAY
    } else {
        0
    }
}

#[derive(Default)]
pub struct Timers {
    timers: [Timer; 3],
    requested: u32,
}

/// 番地から、タイマーの番号とレジスタの番号を出す。
fn locate(address: u32) -> (usize, u32) {
    ((address >> 4 & 3) as usize, address >> 2 & 3)
}

impl Timers {
    pub fn read(&mut self, address: u32, now: &Moment) -> u32 {
        let (index, register) = locate(address);
        if index == self.timers.len() {
            return 0;
        }
        self.settle(index, now);
        let timer = &mut self.timers[index];
        match register {
            0 => timer.value(timer.source(index)) as u32,
            1 => {
                let mode = timer.mode;
                timer.mode &= !(MODE_TARGET_REACHED | MODE_MAX_REACHED);
                mode
            }
            2 => timer.target as u32,
            _ => 0,
        }
    }

    pub fn write(&mut self, address: u32, value: u32, now: &Moment) {
        let (index, register) = locate(address);
        if index == self.timers.len() {
            return;
        }
        self.settle(index, now);
        let timer = &mut self.timers[index];
        let value = u64::from(value) & MAX;
        match register {
            0 => timer.set(value, index, now),
            1 => {
                timer.mode = value as u32 & MODE_MASK | MODE_NOT_REQUESTED;
                timer.is_spent = false;
                timer.was_blank = false;
                timer.set(0, index, now);
            }
            2 => timer.target = value,
            _ => {}
        }
    }

    /// 横（タイマー0）か縦（タイマー1）の、画面の空き時間が、始まったか終わった。
    pub fn set_blank(&mut self, index: usize, is_blank: bool, now: &Moment) {
        self.settle(index, now);
        let timer = &mut self.timers[index];
        timer.is_blank = is_blank;
        if is_blank {
            timer.was_blank = true;
            if matches!(timer.sync(), Some(1 | 2)) {
                timer.counter = 0;
            }
        }
    }

    /// `now` までに着いた区切りを処理する。
    pub fn settle_all(&mut self, now: &Moment) {
        for index in 0..self.timers.len() {
            self.settle(index, now);
        }
    }

    fn settle(&mut self, index: usize, now: &Moment) {
        if self.timers[index].settle(index, now) {
            self.requested |= interrupt::TIMER0 << index;
        }
    }

    /// 前に呼んでから出した割り込み。
    pub fn take_requests(&mut self) -> u32 {
        std::mem::take(&mut self.requested)
    }

    /// 次に、割り込みを出すかもしれない時刻。
    pub fn next_time(&self, now: &Moment) -> Option<u64> {
        let timers = self.timers.iter().enumerate();
        timers
            .filter_map(|(index, timer)| timer.next_time(index, now))
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COUNTER: u32 = 0x20;
    const MODE: u32 = 0x24;
    const TARGET: u32 = 0x28;

    fn at(clock: u64) -> Moment {
        Moment {
            clock,
            dots: clock / 5,
            lines: 0,
            dot_length: (5, 1),
        }
    }

    fn start(mode: u32, target: u32) -> Timers {
        let mut timers = Timers::default();
        timers.write(TARGET, target, &at(0));
        timers.write(MODE, mode, &at(0));
        timers
    }

    #[test]
    fn zero_lasts_two_clocks_after_the_target() {
        let mut timers = start(MODE_RESET_AT_TARGET, 1);
        let values = [0, 1, 2, 3, 4, 5, 6, 7, 8].map(|clock| timers.read(COUNTER, &at(clock)));
        assert_eq!(values, [0, 0, 1, 0, 0, 1, 0, 0, 1]);
        // まとめて進めても、同じになる。
        let mut timers = start(MODE_RESET_AT_TARGET, 1);
        assert_eq!(timers.read(COUNTER, &at(3_000_002)), 1);
        assert_eq!(timers.read(MODE, &at(3_000_002)) >> 11, 0b01);
        assert_eq!(timers.read(MODE, &at(3_000_002)) >> 11, 0);
    }

    #[test]
    fn counter_wraps_after_the_maximum() {
        let mut timers = start(0, 0x100);
        assert_eq!(timers.read(COUNTER, &at(1 + 0xFFFF)), 0xFFFF);
        assert_eq!(timers.read(COUNTER, &at(1 + 0x1_0000)), 0);
        assert_eq!(timers.read(MODE, &at(1 + 0x1_0000)) >> 11, 0b11);
        // 目標より大きい値からは、一周してから着く。
        timers.write(COUNTER, 0x200, &at(0x2_0000));
        timers.read(MODE, &at(0x2_0000));
        assert_eq!(timers.read(MODE, &at(0x2_FD00)) >> 11, 0);
        assert_eq!(timers.read(MODE, &at(0x2_FF01)) >> 11, 0b11);
    }

    #[test]
    fn interrupt_is_sent_once_or_repeatedly() {
        for (mode, expected) in [
            (MODE_TARGET_INTERRUPT, [true, false, false, false]),
            (
                MODE_TARGET_INTERRUPT | MODE_REPEAT,
                [true, true, true, true],
            ),
            // 合図が反対になるたびに、2回に1回だけ出る。
            (
                MODE_TARGET_INTERRUPT | MODE_REPEAT | MODE_TOGGLE,
                [true, false, true, false],
            ),
        ] {
            let mut timers = start(mode | MODE_RESET_AT_TARGET, 8);
            let mut now = 0;
            let sent = [0; 4].map(|_| {
                if let Some(time) = timers.next_time(&at(now)) {
                    assert_eq!(time, if now == 0 { 9 } else { now + 10 });
                    now = time;
                } else {
                    now += 10;
                }
                timers.settle_all(&at(now));
                timers.take_requests() == interrupt::TIMER0 << 2
            });
            assert_eq!(sent, expected, "{mode:#x}");
        }
    }

    #[test]
    fn third_timer_stops_or_runs_by_the_mode() {
        for (sync, expected) in [(0, 0), (1, 99), (2, 99), (3, 0)] {
            let mut timers = start(MODE_SYNC | sync << 1, 0);
            assert_eq!(timers.read(COUNTER, &at(100)), expected);
        }
        let mut timers = start(1 << 9, 0);
        assert_eq!(timers.read(COUNTER, &at(80)), 10);
    }

    #[test]
    fn blank_periods_control_the_first_timer() {
        // 100から150と、200から250が、空き時間。
        for (sync, expected) in [
            (0, [99, 149, 149]),
            (1, [50, 0, 50]),
            (2, [50, 0, 50]),
            (3, [50, 100, 150]),
        ] {
            let mut timers = Timers::default();
            timers.write(4, MODE_SYNC | sync << 1, &at(0));
            let mut values = Vec::new();
            for (time, is_blank) in [(100, true), (150, false), (200, true), (250, false)] {
                timers.set_blank(0, is_blank, &at(time));
                if time != 100 {
                    values.push(timers.read(0, &at(time)));
                }
            }
            assert_eq!(values, expected, "{sync}");
        }
    }
}
