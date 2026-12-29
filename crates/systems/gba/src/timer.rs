//! 4つのタイマー。
//!
//! 数えている値は、読むときと、あふれる時刻を決めるときだけに計算する。

/// 数える速さ。元のクロックを、2の何乗で割るか。
const SHIFTS: [u32; 4] = [0, 6, 8, 10];

const CONTROL_CASCADE: u16 = 1 << 2;
const CONTROL_INTERRUPT: u16 = 1 << 6;
const CONTROL_ENABLE: u16 = 1 << 7;
const CONTROL_MASK: u16 = 0xC7;

/// 数え始めるまでの遅れ。
const START_DELAY: u64 = 1;

#[derive(Default)]
struct Timer {
    reload: u16,
    control: u16,
    /// `since` の時刻での値。
    counter: u16,
    since: u64,
}

impl Timer {
    fn is_enabled(&self) -> bool {
        self.control & CONTROL_ENABLE != 0
    }

    /// 前のタイマーがあふれるたびに進む。
    fn is_cascade(&self) -> bool {
        self.control & CONTROL_CASCADE != 0
    }

    fn shift(&self) -> u32 {
        SHIFTS[usize::from(self.control & 3)]
    }

    /// `since` から進んだ数。分周は、全部のタイマーで共通の時計で決まる。
    fn elapsed(&self, now: u64) -> u64 {
        if !self.is_enabled() || self.is_cascade() || now <= self.since {
            return 0;
        }
        (now >> self.shift()) - (self.since >> self.shift())
    }

    fn overflow_time(&self) -> Option<u64> {
        if !self.is_enabled() || self.is_cascade() {
            return None;
        }
        let left = 0x1_0000 - u64::from(self.counter);
        Some(((self.since >> self.shift()) + left) << self.shift())
    }

    /// ここまでに進んだ分を、値に入れる。
    fn settle(&mut self, now: u64) {
        self.counter = self.counter.wrapping_add(self.elapsed(now) as u16);
        self.since = self.since.max(now);
    }
}

/// まだ効いていない書き込み。
#[derive(Clone, Copy)]
struct Write {
    index: usize,
    is_control: bool,
    value: u16,
}

#[derive(Default)]
pub struct Timers {
    timers: [Timer; 4],
    /// 次のクロックに効く書き込み。32ビットの書き込みで、2つになる。
    writes: [Option<Write>; 2],
}

/// あふれたタイマー。
pub struct Overflow {
    /// ビットごとの、あふれたタイマー。
    pub timers: u8,
    /// 割り込みを出すタイマー。
    pub interrupts: u8,
}

impl Timers {
    pub fn read(&self, address: u32, now: u64) -> u16 {
        let timer = &self.timers[index(address)];
        if address & 2 == 0 {
            timer.counter.wrapping_add(timer.elapsed(now) as u16)
        } else {
            timer.control
        }
    }

    /// 書き込みを受け取る。効くのは、[`Timers::apply_writes`] を呼んだとき。
    pub fn write(&mut self, address: u32, value: u16, mask: u16) {
        let index = index(address);
        let is_control = address & 2 != 0;
        let timer = &self.timers[index];
        let old = if is_control {
            timer.control
        } else {
            timer.reload
        };
        let write = Write {
            index,
            is_control,
            value: old & !mask | value & mask,
        };
        let slot = usize::from(self.writes[0].is_some());
        self.writes[slot] = Some(write);
    }

    /// 書き込みを効かせる。あふれたタイマーのうち、割り込みを出すものを返す。
    pub fn apply_writes(&mut self, now: u64) -> u8 {
        let mut interrupts = 0;
        for write in std::mem::take(&mut self.writes).into_iter().flatten() {
            let timer = &mut self.timers[write.index];
            if !write.is_control {
                timer.reload = write.value;
                continue;
            }
            let was_enabled = timer.is_enabled();
            timer.settle(now);
            timer.control = write.value & CONTROL_MASK;
            if write.index == 0 {
                timer.control &= !CONTROL_CASCADE;
            }
            if !was_enabled && timer.is_enabled() {
                // 最初の値が入る前に、前の値のまま1つ進む。
                let ticks = timer.shift() == 0 && !timer.is_cascade();
                if ticks && timer.counter == 0xFFFF && timer.control & CONTROL_INTERRUPT != 0 {
                    interrupts |= 1 << write.index;
                }
                timer.counter = timer.reload;
                timer.since = now + START_DELAY;
            }
        }
        interrupts
    }

    /// 次にどれかがあふれる時刻。
    pub fn next_overflow(&self) -> Option<u64> {
        self.timers.iter().filter_map(Timer::overflow_time).min()
    }

    /// いまの時刻にあふれるものを、処理する。
    pub fn overflow(&mut self, now: u64) -> Overflow {
        let mut result = Overflow {
            timers: 0,
            interrupts: 0,
        };
        let mut previous = false;
        for (index, timer) in self.timers.iter_mut().enumerate() {
            let overflows = if timer.is_enabled() && timer.is_cascade() {
                let (counter, overflows) = timer.counter.overflowing_add(previous.into());
                timer.counter = counter;
                overflows
            } else {
                timer.overflow_time().is_some_and(|time| time <= now)
            };
            if overflows {
                timer.counter = timer.reload;
                timer.since = now;
                result.timers |= 1 << index;
                if timer.control & CONTROL_INTERRUPT != 0 {
                    result.interrupts |= 1 << index;
                }
            }
            previous = overflows;
        }
        result
    }
}

fn index(address: u32) -> usize {
    (address >> 2 & 3) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENABLE: u16 = CONTROL_ENABLE;

    /// `now` に書いて、すぐに効かせる。
    fn write(timers: &mut Timers, address: u32, value: u16, now: u64) {
        timers.write(address, value, 0xFFFF);
        timers.apply_writes(now);
    }

    #[test]
    fn prescaler_selects_the_speed() {
        for (control, shift) in [(0, 0), (1, 6), (2, 8), (3, 10)] {
            let mut timers = Timers::default();
            write(&mut timers, 0x102, ENABLE | control, 0);
            // 数え始めるのは、動き始めてから。分周は、共通の時計で決まる。
            let start = START_DELAY >> shift;
            let time = |count: u64| (start + count) << shift;
            assert_eq!(timers.read(0x100, time(10) - 1), 9);
            assert_eq!(timers.read(0x100, time(10)), 10);
            assert_eq!(timers.next_overflow(), Some(time(0x1_0000)));
        }
    }

    #[test]
    fn overflow_loads_the_reload_value() {
        let mut timers = Timers::default();
        write(&mut timers, 0x100, 0xFFF0, 0);
        write(&mut timers, 0x102, ENABLE | CONTROL_INTERRUPT, 0);
        let time = timers.next_overflow().unwrap();
        assert_eq!(time, START_DELAY + 0x10);
        // 動いている間に書いた値は、次にあふれたときに入る。
        write(&mut timers, 0x100, 0xFF00, time - 1);
        assert_eq!(timers.read(0x100, time - 1), 0xFFFF);
        let overflow = timers.overflow(time);
        assert_eq!((overflow.timers, overflow.interrupts), (1, 1));
        assert_eq!(timers.read(0x100, time), 0xFF00);
        assert_eq!(timers.next_overflow(), Some(time + 0x100));
    }

    #[test]
    fn stopped_timer_keeps_its_value() {
        let mut timers = Timers::default();
        write(&mut timers, 0x102, ENABLE, 0);
        write(&mut timers, 0x102, 0, 101);
        assert_eq!(timers.read(0x100, 500), 100);
        assert_eq!(timers.next_overflow(), None);
        // 動かし直すと、最初の値に戻る。
        write(&mut timers, 0x102, ENABLE, 500);
        assert_eq!(timers.read(0x100, 501), 0);
    }

    #[test]
    fn cascade_counts_overflows_of_the_previous_timer() {
        let mut timers = Timers::default();
        write(&mut timers, 0x100, 0xFFFF, 0);
        write(&mut timers, 0x104, 0xFFFE, 0);
        write(
            &mut timers,
            0x106,
            ENABLE | CONTROL_CASCADE | CONTROL_INTERRUPT,
            0,
        );
        write(&mut timers, 0x102, ENABLE, 0);
        let mut results = Vec::new();
        for _ in 0..2 {
            let overflow = timers.overflow(timers.next_overflow().unwrap());
            results.push((overflow.timers, overflow.interrupts));
        }
        assert_eq!(results, [(0b01, 0), (0b11, 0b10)]);
        assert_eq!(timers.read(0x104, 100), 0xFFFE);
    }

    #[test]
    fn first_timer_cannot_cascade() {
        let mut timers = Timers::default();
        write(&mut timers, 0x102, ENABLE | CONTROL_CASCADE, 0);
        assert_eq!(timers.read(0x102, 0), ENABLE);
        assert!(timers.next_overflow().is_some());
    }
}
