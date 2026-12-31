//! 遊んだ時間と、遊んだ日。

use std::time::SystemTime;

use cartbox_text::text;
use chrono::{DateTime, Datelike, Local, NaiveDate};

use crate::records::Records;

/// ゲームごとの、遊んだ秒数。
pub type Playtimes = Records<u64>;

/// 画面に出す言い方。1分に満たなければ `None`。
fn in_words(seconds: u64) -> Option<String> {
    let minutes = seconds / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => None,
        (0, minutes) => Some(text!("playtime.minutes", minutes = minutes)),
        (hours, 0) => Some(text!("playtime.hours", hours = hours)),
        (hours, minutes) => Some(text!("playtime.both", hours = hours, minutes = minutes)),
    }
}

/// 秒まで伝える言い方。1時間を超えたら、分までにする。
pub fn length_in_words(seconds: u64) -> String {
    match (seconds / 60, seconds % 60) {
        (0, seconds) => text!("playtime.seconds", seconds = seconds),
        (minutes @ 1..60, seconds) => {
            text!(
                "playtime.with_seconds",
                minutes = minutes,
                seconds = seconds
            )
        }
        _ => in_words(seconds).unwrap_or_default(),
    }
}

/// 1分に満たないことも伝える言い方。遊んでいなければ `None`。
pub fn total_in_words(seconds: u64) -> Option<String> {
    let short = || text!("playtime.short").to_owned();
    (seconds > 0).then(|| in_words(seconds).unwrap_or_else(short))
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
        ..=0 => text!("date.today").to_owned(),
        1 => text!("date.yesterday").to_owned(),
        days @ 2..7 => text!("date.days_ago", days = days),
        _ if date.year() == today.year() => date.format(text!("date.this_year")).to_string(),
        _ => date.format(text!("date.full")).to_string(),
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
            (60, Some("1 min")),
            (3_599, Some("59 min")),
            (3_600, Some("1 hr")),
            (11_520, Some("3 hr 12 min")),
        ] {
            assert_eq!(in_words(seconds).as_deref(), expected, "{seconds}");
        }
    }

    #[test]
    fn lengths_are_written_in_words() {
        for (seconds, expected) in [
            (9, "9 sec"),
            (163, "2 min 43 sec"),
            (3_600, "1 hr"),
            (3_725, "1 hr 2 min"),
        ] {
            assert_eq!(length_in_words(seconds), expected);
        }
    }

    #[test]
    fn dates_are_written_in_words() {
        let date = |year, month, day| NaiveDate::from_ymd_opt(year, month, day).unwrap();
        for (played, expected) in [
            (date(2026, 12, 28), "Today"),
            (date(2026, 12, 27), "Today"),
            (date(2026, 12, 26), "Yesterday"),
            (date(2026, 12, 21), "6 days ago"),
            (date(2026, 12, 20), "Dec 20"),
            (date(2025, 4, 1), "Apr 1, 2025"),
        ] {
            assert_eq!(date_in_words(played, date(2026, 12, 27)), expected);
        }
    }
}
