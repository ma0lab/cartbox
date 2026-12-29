//! MBC3 の時計。
//!
//! 進み方は [`Clock::set_time`] に渡した時刻だけで決まる。1秒より細かい位置は持たない。

/// 時計の値の数。秒・分・時・日の下位・日の上位と状態の順。
const VALUES: usize = 5;

/// それぞれの値で、実際にあるビット。
const MASKS: [u8; VALUES] = [0x3F, 0x3F, 0x1F, 0xFF, 0xC1];

const HALTED: u8 = 0x40;
/// 日数が511を超えた印。ゲームが消すまで残る。
const OVERFLOWED: u8 = 0x80;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Clock {
    live: [u8; VALUES],
    /// ゲームから読める値。写す操作をしたときだけ変わる。
    latched: [u8; VALUES],
    /// `live` を最後に進めた時刻（1970年からの秒数）。
    updated_at: Option<i64>,
}

impl Clock {
    /// セーブの末尾に付ける大きさ。多くのエミュレーターと吸い出し機で共通の形式。
    pub const SAVED_SIZE: usize = 48;
    /// 時刻が4バイトの、古い形式。
    pub const OLD_SAVED_SIZE: usize = 44;

    /// 現在の時刻を伝える。前に伝えた時刻との差だけ進む。
    pub fn set_time(&mut self, now: i64) {
        let before = self.updated_at.replace(now).unwrap_or(now);
        // パソコンの時計が戻されたときは、進めない。
        let elapsed = now.saturating_sub(before).max(0);
        if self.live[4] & HALTED == 0 {
            self.advance(elapsed as u64);
        }
    }

    pub fn latch(&mut self) {
        self.latched = self.live;
    }

    pub fn read(&self, index: usize) -> u8 {
        self.latched[index]
    }

    /// 値が変わったときに `true` を返す。
    pub fn write(&mut self, index: usize, value: u8) -> bool {
        let value = value & MASKS[index];
        std::mem::replace(&mut self.live[index], value) != value
    }

    fn advance(&mut self, mut seconds: u64) {
        // 61秒のような値も書き込める。その間は桁上がりが変わるので、1秒ずつ進める。
        while seconds > 0 && !self.is_valid() {
            self.tick();
            seconds -= 1;
        }
        if seconds == 0 {
            return;
        }
        let [second, minute, hour, ..] = self.live.map(u64::from);
        let total = ((self.days() * 24 + hour) * 60 + minute) * 60 + second + seconds;
        self.live[0] = (total % 60) as u8;
        self.live[1] = (total / 60 % 60) as u8;
        self.live[2] = (total / 3600 % 24) as u8;
        self.set_days(total / 86400);
    }

    fn is_valid(&self) -> bool {
        self.live[0] < 60 && self.live[1] < 60 && self.live[2] < 24
    }

    fn tick(&mut self) {
        for (index, limit) in [(0, 60), (1, 60), (2, 24)] {
            self.live[index] = (self.live[index] + 1) & MASKS[index];
            if self.live[index] != limit {
                return;
            }
            self.live[index] = 0;
        }
        self.set_days(self.days() + 1);
    }

    fn days(&self) -> u64 {
        u64::from(self.live[4] & 1) << 8 | u64::from(self.live[3])
    }

    fn set_days(&mut self, days: u64) {
        self.live[3] = days as u8;
        self.live[4] = self.live[4] & !1 | (days >> 8) as u8 & 1;
        if days > 511 {
            self.live[4] |= OVERFLOWED;
        }
    }

    pub fn to_saved(&self) -> [u8; Self::SAVED_SIZE] {
        let mut saved = [0; Self::SAVED_SIZE];
        for (index, value) in self.live.iter().chain(&self.latched).enumerate() {
            saved[index * 4] = *value;
        }
        saved[40..].copy_from_slice(&self.updated_at.unwrap_or(0).to_le_bytes());
        saved
    }

    /// `saved` は [`Self::SAVED_SIZE`] か [`Self::OLD_SAVED_SIZE`] の長さ。
    pub fn from_saved(saved: &[u8]) -> Self {
        let value = |index: usize| saved[index * 4] & MASKS[index % VALUES];
        let mut time = [0; 8];
        time[..saved.len() - 40].copy_from_slice(&saved[40..]);
        Self {
            live: std::array::from_fn(value),
            latched: std::array::from_fn(|index| value(VALUES + index)),
            // 時刻の無いセーブは、読み込んだときから進める。
            updated_at: Some(i64::from_le_bytes(time)).filter(|time| *time > 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;

    fn clock(live: [u8; VALUES]) -> Clock {
        Clock {
            live,
            updated_at: Some(1_000),
            ..Clock::default()
        }
    }

    fn after(live: [u8; VALUES], seconds: i64) -> [u8; VALUES] {
        let mut clock = clock(live);
        clock.set_time(1_000 + seconds);
        clock.live
    }

    #[test]
    fn carries_to_the_next_digit() {
        assert_eq!(after([59, 59, 23, 0xFF, 0], 1), [0, 0, 0, 0, 1]);
        assert_eq!(after([0; 5], 3 * DAY + 3_725), [5, 2, 1, 3, 0]);
    }

    #[test]
    fn overflow_stays_until_cleared() {
        assert_eq!(after([59, 59, 23, 0xFF, 1], 1), [0, 0, 0, 0, 0x80]);
        assert_eq!(after([0, 0, 0, 0, 0x80], DAY), [0, 0, 0, 1, 0x80]);
        assert_eq!(after([0; 5], 1_025 * DAY), [0, 0, 0, 1, 0x80]);
    }

    #[test]
    fn stops_while_halted_and_when_time_goes_back() {
        assert_eq!(after([1, 2, 3, 4, HALTED], DAY), [1, 2, 3, 4, HALTED]);
        assert_eq!(after([1, 2, 3, 4, 0], -DAY), [1, 2, 3, 4, 0]);

        // 止めていた間の時間は、動かしたあとに足さない。
        let mut clock = clock([0, 0, 0, 0, HALTED]);
        clock.set_time(5_000);
        clock.write(4, 0);
        clock.set_time(5_001);
        assert_eq!(clock.live, [1, 0, 0, 0, 0]);
    }

    #[test]
    fn values_out_of_range_wrap_without_a_carry() {
        assert_eq!(after([63, 5, 0, 0, 0], 1), [0, 5, 0, 0, 0]);
        assert_eq!(after([63, 5, 0, 0, 0], 61), [0, 6, 0, 0, 0]);
        assert_eq!(after([0, 0, 31, 7, 0], 3_600), [0, 0, 0, 7, 0]);
    }

    #[test]
    fn one_jump_equals_many_small_steps() {
        let start = [58, 61, 30, 0xFE, 1];
        let mut stepped = clock(start);
        let end = 3 * DAY + 12_345;
        for second in 1..=end {
            stepped.set_time(1_000 + second);
        }
        assert_eq!(stepped.live, after(start, end));
    }

    #[test]
    fn games_read_the_latched_values() {
        let mut clock = clock([0; 5]);
        clock.set_time(1_010);
        assert_eq!(clock.read(0), 0);
        clock.latch();
        clock.set_time(1_020);
        assert_eq!(clock.read(0), 10);
    }

    #[test]
    fn saved_form_can_be_restored() {
        let mut clock = clock([1, 2, 3, 4, 0x81]);
        clock.latch();
        clock.set_time(1_005);
        let saved = clock.to_saved();
        assert_eq!(saved[..4], [6, 0, 0, 0]);
        assert_eq!(saved[20..24], [1, 0, 0, 0]);
        assert_eq!(saved[40..], [0xED, 0x03, 0, 0, 0, 0, 0, 0]);
        assert_eq!(Clock::from_saved(&saved), clock);
        assert_eq!(Clock::from_saved(&saved[..Clock::OLD_SAVED_SIZE]), clock);
    }

    #[test]
    fn a_save_without_a_time_starts_from_now() {
        let mut clock = Clock::from_saved(&[0; Clock::SAVED_SIZE]);
        clock.set_time(1_800_000_000);
        assert_eq!(clock.live, [0; 5]);
    }
}
