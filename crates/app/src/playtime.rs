//! 遊んだ時間と、遊んだ日。

use std::time::SystemTime;

use chrono::{DateTime, Datelike, Local, NaiveDate};

use crate::records::Records;

/// ゲームごとの、遊んだ秒数。
pub type Playtimes = Records<u64>;

/// 画面に出す言い方。1分に満たなければ `None`。
pub fn in_words(seconds: u64) -> Option<String> {
    let minutes = seconds / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => None,
        (0, minutes) => Some(format!("{minutes}分")),
        (hours, 0) => Some(format!("{hours}時間")),
        (hours, minutes) => Some(format!("{hours}時間{minutes}分")),
    }
}

/// 今日から見た、日付の言い方。
pub fn day_in_words(time: SystemTime) -> String {
    let date = DateTime::<Local>::from(time).date_naive();
    date_in_words(date, Local::now().date_naive())
}

/// 日付と時刻の言い方。
pub fn moment_in_words(time: SystemTime) -> String {
    let clock = DateTime::<Local>::from(time).format("%-H:%M");
    format!("{} {clock}", day_in_words(time))
}

fn date_in_words(date: NaiveDate, today: NaiveDate) -> String {
    match (today - date).num_days() {
        // パソコンの時計が戻ったときは、先の日付になる。
        ..=0 => "きょう".to_owned(),
        1 => "きのう".to_owned(),
        days @ 2..7 => format!("{days}日前"),
        _ if date.year() == today.year() => date.format("%-m月%-d日").to_string(),
        _ => date.format("%Y年%-m月%-d日").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_in_words() {
        for (seconds, expected) in [
            (0, None),
            (59, None),
            (60, Some("1分")),
            (3_599, Some("59分")),
            (3_600, Some("1時間")),
            (11_520, Some("3時間12分")),
        ] {
            assert_eq!(in_words(seconds).as_deref(), expected, "{seconds}");
        }
    }

    #[test]
    fn dates_are_written_in_words() {
        let date = |year, month, day| NaiveDate::from_ymd_opt(year, month, day).unwrap();
        for (played, expected) in [
            (date(2026, 12, 28), "きょう"),
            (date(2026, 12, 27), "きょう"),
            (date(2026, 12, 26), "きのう"),
            (date(2026, 12, 21), "6日前"),
            (date(2026, 12, 20), "12月20日"),
            (date(2025, 4, 1), "2025年4月1日"),
        ] {
            assert_eq!(date_in_words(played, date(2026, 12, 27)), expected);
        }
    }
}
