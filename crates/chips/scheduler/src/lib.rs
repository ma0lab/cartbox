//! 決まった時刻に起きることの予定表。時刻は、電源を入れてからのクロック数。

/// 予定の種類。
pub trait Event: Copy + 'static {
    /// 全部の種類。同じ時刻なら、前から順に起きる。
    const ALL: &'static [Self];

    /// [`Event::ALL`] の中での位置。
    fn index(self) -> usize;
}

/// `N` 種類の予定を、1つずつ持つ。`N` は、[`Event::ALL`] の数と同じにする。
pub struct Scheduler<E: Event, const N: usize> {
    times: [u64; N],
    next: u64,
    events: &'static [E],
}

impl<E: Event, const N: usize> Default for Scheduler<E, N> {
    fn default() -> Self {
        const { assert!(E::ALL.len() == N) }
        Self {
            times: [u64::MAX; N],
            next: u64::MAX,
            events: E::ALL,
        }
    }
}

impl<E: Event, const N: usize> Scheduler<E, N> {
    /// 予定を入れ直す。`None` なら、予定を消す。
    pub fn set(&mut self, event: E, time: Option<u64>) {
        self.times[event.index()] = time.unwrap_or(u64::MAX);
        self.next = self.times.into_iter().min().unwrap_or(u64::MAX);
    }

    /// 一番近い予定の時刻。
    pub fn next(&self) -> u64 {
        self.next
    }

    /// `now` までに起きることを1つ取り出す。
    pub fn take_due(&mut self, now: u64) -> Option<E> {
        if self.next > now {
            return None;
        }
        let index = self.times.iter().position(|time| *time == self.next)?;
        let event = self.events[index];
        self.set(event, None);
        Some(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Test {
        First,
        Second,
    }

    impl Event for Test {
        const ALL: &'static [Self] = &[Self::First, Self::Second];

        fn index(self) -> usize {
            self as usize
        }
    }

    #[test]
    fn events_come_out_in_order() {
        let mut scheduler = Scheduler::<Test, 2>::default();
        assert_eq!(scheduler.next(), u64::MAX);
        scheduler.set(Test::First, Some(20));
        scheduler.set(Test::Second, Some(10));
        assert_eq!(scheduler.take_due(9), None);
        assert_eq!(scheduler.take_due(30), Some(Test::Second));
        assert_eq!(scheduler.next(), 20);
        // 同じ時刻なら、種類の順に出る。
        scheduler.set(Test::Second, Some(20));
        assert_eq!(scheduler.take_due(20), Some(Test::First));
        scheduler.set(Test::Second, None);
        assert_eq!(scheduler.take_due(u64::MAX - 1), None);
    }
}
