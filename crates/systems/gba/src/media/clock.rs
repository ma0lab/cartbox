//! カセットの時計（S-3511A）の、日付・時刻・設定。
//!
//! 進み方は [`Clock::set_time`] に渡した時刻だけで決まる。1秒より細かい位置は持たない。
//! 毎分の割り込みとアラームには、対応していない。

use cartbox_core_api::Clock as Time;

/// 2000年1月1日0時（UTC）の、1970年からの秒数。
const START: i64 = 946_684_800;
const DAY: i64 = 86_400;
/// 表せる日数。2000年から2099年までで、4年に1回は必ずうるう年になる。
const DAYS: i64 = 36_525;

/// 設定の、24時間で表す印。
const IS_24_HOUR: u8 = 1 << 6;
/// 設定のうち、書けるビット。
const STATUS_MASK: u8 = 0x6A;
/// 時の、午後の印。24時間で表すときも立つ。
const IS_PM: u8 = 1 << 7;

/// 年・月・日・曜日・時・分・秒。時計の中と同じ順。
pub type Registers = [u8; 7];

pub struct Clock {
    status: u8,
    /// 最後に伝えられた時刻（1970年からの秒数）。
    now: i64,
    /// 時計の値と、`now` との差（秒）。最初に時刻が伝わったときに、その土地の時刻に合わせる。
    offset: Option<i64>,
    /// 2000年1月1日の曜日。ゲームが、日付とは別に決められる。
    first_weekday: i64,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            status: IS_24_HOUR,
            now: 0,
            offset: None,
            // 日曜を0とする。2000年1月1日は土曜。
            first_weekday: 6,
        }
    }
}

impl Clock {
    /// セーブの末尾に付ける大きさ。mGBA と同じ形式。
    pub const SAVED_SIZE: usize = 16;

    pub fn set_time(&mut self, time: Time) {
        self.now = time.unix_seconds;
        self.offset
            .get_or_insert_with(|| time.utc_offset_seconds.into());
    }

    pub fn status(&self) -> u8 {
        self.status
    }

    pub fn set_status(&mut self, value: u8) {
        self.status = value & STATUS_MASK;
    }

    /// 2000年1月1日0時に戻し、設定を消す。
    pub fn reset(&mut self) {
        self.status = 0;
        self.first_weekday = 0;
        self.set_seconds(0);
    }

    pub fn registers(&self) -> Registers {
        let mut registers = self.registers_in_24_hours();
        let hour = self.seconds() / 3600 % 24;
        if self.status & IS_24_HOUR == 0 {
            registers[4] = to_bcd(hour % 12);
        }
        if hour >= 12 {
            registers[4] |= IS_PM;
        }
        registers
    }

    /// 日付と時刻を書く。
    pub fn set_registers(&mut self, registers: Registers) {
        let mut hour = from_bcd(registers[4] & 0x3F);
        if self.status & IS_24_HOUR == 0 {
            hour = hour % 12 + 12 * i64::from(registers[4] & IS_PM != 0);
        }
        let days = days(registers[0], registers[1], registers[2]);
        let time = hour * 3600 + from_bcd(registers[5]) * 60 + from_bcd(registers[6]);
        self.set_seconds(days * DAY + time);
        self.first_weekday = (i64::from(registers[3] & 7) - days).rem_euclid(7);
    }

    /// 2000年1月1日0時からの秒数。
    fn seconds(&self) -> i64 {
        (self.now + self.offset.unwrap_or(0) - START).rem_euclid(DAYS * DAY)
    }

    fn set_seconds(&mut self, seconds: i64) {
        self.offset = Some(seconds + START - self.now);
    }

    fn registers_in_24_hours(&self) -> Registers {
        let seconds = self.seconds();
        let days = seconds / DAY;
        let (mut year, mut month, mut day) = (0, 1, days);
        while day >= year_length(year) {
            day -= year_length(year);
            year += 1;
        }
        while day >= month_length(year, month) {
            day -= month_length(year, month);
            month += 1;
        }
        [
            year,
            month,
            day + 1,
            (days + self.first_weekday) % 7,
            seconds / 3600 % 24,
            seconds / 60 % 60,
            seconds % 60,
        ]
        .map(to_bcd)
    }

    pub fn to_saved(&self) -> [u8; Self::SAVED_SIZE] {
        let mut saved = [0; Self::SAVED_SIZE];
        saved[..7].copy_from_slice(&self.registers_in_24_hours());
        saved[7] = self.status;
        saved[8..].copy_from_slice(&self.now.to_le_bytes());
        saved
    }

    /// 時刻の無いものと壊れたものは、読み込んだときの時刻に合わせる。
    pub fn from_saved(saved: [u8; Self::SAVED_SIZE]) -> Self {
        let mut registers: Registers = std::array::from_fn(|index| saved[index]);
        registers[4] &= !IS_PM;
        let now = i64::from_le_bytes(std::array::from_fn(|index| saved[8 + index]));
        let mut clock = Self {
            now,
            ..Self::default()
        };
        // 範囲の外の時刻では、計算があふれることがある。
        let is_valid = (START..START + DAYS * DAY).contains(&now) && {
            clock.set_registers(registers);
            // 正しい日付なら、同じ値に戻る。
            clock.registers_in_24_hours() == registers
        };
        if !is_valid {
            clock = Self::default();
        }
        clock.set_status(saved[7]);
        clock
    }
}

fn year_length(year: i64) -> i64 {
    if year % 4 == 0 { 366 } else { 365 }
}

fn month_length(year: i64, month: i64) -> i64 {
    match month {
        2 => year_length(year) - 337,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// 2000年1月1日から数えた日数。月が無い値なら、1月とみなす。
fn days(year: u8, month: u8, day: u8) -> i64 {
    let (year, month) = (from_bcd(year), from_bcd(month));
    let month = if (1..=12).contains(&month) { month } else { 1 };
    let years: i64 = (0..year).map(year_length).sum();
    let months: i64 = (1..month).map(|month| month_length(year, month)).sum();
    years + months + (from_bcd(day) - 1).max(0)
}

/// 10進の2桁を、4ビットずつに入れた形。
fn to_bcd(value: i64) -> u8 {
    (value / 10 * 16 + value % 10) as u8
}

fn from_bcd(value: u8) -> i64 {
    i64::from(value >> 4) * 10 + i64::from(value & 0x0F)
}

#[cfg(test)]
mod tests {
    use super::*;

    const JAPAN: i32 = 32_400;

    fn at(unix_seconds: i64) -> Time {
        Time {
            unix_seconds,
            utc_offset_seconds: JAPAN,
        }
    }

    fn clock(unix_seconds: i64) -> Clock {
        let mut clock = Clock::default();
        clock.set_time(at(unix_seconds));
        clock
    }

    #[test]
    fn starts_at_the_local_time() {
        // 2026年12月27日（日曜）16時11分20秒。
        let mut clock = clock(1_798_355_480);
        assert_eq!(
            clock.registers(),
            [0x26, 0x12, 0x27, 0, 0x16 | IS_PM, 0x11, 0x20]
        );
        clock.set_status(0);
        assert_eq!(clock.registers()[4], 0x04 | IS_PM);
        clock.set_time(at(1_798_355_480 + 8 * 3600));
        assert_eq!(clock.registers(), [0x26, 0x12, 0x28, 1, 0x00, 0x11, 0x20]);
    }

    #[test]
    fn leap_days_are_counted() {
        let mut clock = clock(0);
        clock.set_registers([0x24, 0x02, 0x28, 3, 0x23, 0x59, 0x59]);
        for (seconds, date) in [
            (1, [0x24, 0x02, 0x29, 4]),
            (1 + DAY, [0x24, 0x03, 0x01, 5]),
            (1 + 365 * DAY, [0x25, 0x02, 0x28, 5]),
            (1 + 366 * DAY, [0x25, 0x03, 0x01, 6]),
        ] {
            clock.set_time(at(seconds));
            assert_eq!(clock.registers()[..4], date);
        }
    }

    #[test]
    fn every_day_can_be_written_and_read_back() {
        let mut clock = clock(START);
        for day in 0..DAYS {
            clock.set_seconds(day * DAY);
            let registers = clock.registers();
            clock.set_registers(registers);
            assert_eq!(clock.seconds(), day * DAY);
            assert_eq!(clock.registers(), registers);
        }
        assert_eq!(clock.registers()[..3], [0x99, 0x12, 0x31]);
        clock.set_time(at(START + DAY));
        assert_eq!(clock.registers()[..3], [0x00, 0x01, 0x01], "一周する");
    }

    #[test]
    fn hours_can_be_written_in_both_forms() {
        for (status, written, hour) in [
            (IS_24_HOUR, 0x00, 0),
            (IS_24_HOUR, 0x13, 13),
            (IS_24_HOUR, 0x13 | IS_PM, 13),
            (0, 0x00, 0),
            (0, 0x11, 11),
            (0, IS_PM, 12),
            (0, 0x11 | IS_PM, 23),
        ] {
            let mut clock = clock(START);
            clock.set_status(status);
            clock.set_registers([0, 1, 1, 0, written, 0, 0]);
            assert_eq!(clock.seconds(), hour * 3600, "{status:02x} {written:02x}");
        }
    }

    #[test]
    fn reset_goes_back_to_the_first_day() {
        let mut clock = clock(1_798_355_480);
        clock.reset();
        assert_eq!(clock.registers(), [0, 1, 1, 0, 0, 0, 0]);
        assert_eq!(clock.status(), 0);
        clock.set_time(at(1_798_355_485));
        assert_eq!(clock.registers()[6], 5);
    }

    #[test]
    fn saved_form_keeps_the_difference() {
        let mut clock = clock(1_798_355_480);
        clock.set_registers([0x10, 0x05, 0x06, 2, 0x20, 0x30, 0x40]);
        clock.set_status(0xFF);
        let saved = clock.to_saved();
        assert_eq!(
            saved[..8],
            [0x10, 0x05, 0x06, 2, 0x20, 0x30, 0x40, STATUS_MASK]
        );
        let mut restored = Clock::from_saved(saved);
        // 時差が変わっても、時計はそのまま進む。
        restored.set_time(Time {
            unix_seconds: 1_798_355_490,
            utc_offset_seconds: 0,
        });
        assert_eq!(restored.registers_in_24_hours()[6], 0x50);
        assert_eq!(restored.registers()[..4], [0x10, 0x05, 0x06, 2]);
        assert_eq!(restored.status(), STATUS_MASK);
    }

    #[test]
    fn broken_saves_start_from_now() {
        let mut broken = clock(1_798_355_480).to_saved();
        broken[1] = 0x13;
        let mut too_old = clock(1_798_355_480).to_saved();
        too_old[8..].copy_from_slice(&i64::MIN.to_le_bytes());
        for saved in [[0; 16], [0xFF; 16], broken, too_old] {
            let mut restored = Clock::from_saved(saved);
            restored.set_time(at(1_798_355_480));
            assert_eq!(restored.registers()[..3], [0x26, 0x12, 0x27]);
        }
    }
}
