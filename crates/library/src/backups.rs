//! セーブ1つ分のバックアップ。中身が変わるたびに、日時を名前にしたファイルを1つ足す。

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;

/// 日ごとの整理をせずに残す、新しいものの数。
const RECENT: usize = 30;

const NAME_FORMAT: &str = "%Y-%m-%d_%H%M%S";
/// `NAME_FORMAT` の、日付まで・時間まで・全体の長さ。
const DAY_LENGTH: usize = 10;
const HOUR_LENGTH: usize = 13;
const TIME_LENGTH: usize = 17;

pub struct Backups {
    folder: PathBuf,
}

impl Backups {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// 新しい方の半分だけを見る。古いものは、次に足したときの整理で消えることがあるため。
    /// 読めないものは、一致しないとみなす。
    pub fn contains(&self, data: &[u8], time: NaiveDateTime) -> bool {
        self.names_until(time)
            .iter()
            .rev()
            .take(RECENT / 2)
            .any(|name| fs::read(self.folder.join(name)).is_ok_and(|backup| backup == data))
    }

    pub fn add(&self, data: &[u8], time: NaiveDateTime) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        write_new(&self.folder, data, &time.format(NAME_FORMAT).to_string())?;
        self.tidy(time);
        Ok(())
    }

    /// 失敗しても、バックアップは残っているので、エラーにしない。
    fn tidy(&self, time: NaiveDateTime) {
        for name in unneeded(&self.names_until(time)) {
            let _ = fs::remove_file(self.folder.join(name));
        }
    }

    /// `time` より後の名前を除いたもの。パソコンの時計が進んでいた間のものがあると、
    /// 今足したものが古い方に数えられ、消えるため。
    fn names_until(&self, time: NaiveDateTime) -> Vec<String> {
        let time = time.format(NAME_FORMAT).to_string();
        let mut names = self.names().unwrap_or_default();
        names.retain(|name| name[..TIME_LENGTH] <= time[..]);
        names
    }

    /// 古い順。自分で付けた形の名前だけを数え、ほかのファイルには触らない。
    fn names(&self) -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.folder)? {
            if let Ok(name) = entry?.file_name().into_string()
                && is_backup(&name)
            {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }
}

/// 同じ秒のものがあれば、名前の後ろに番号を付ける。
fn write_new(folder: &Path, data: &[u8], stem: &str) -> io::Result<()> {
    let mut name = format!("{stem}.sav");
    for number in 2.. {
        let path = folder.join(&name);
        match File::create_new(&path) {
            Ok(mut file) => {
                let written = file.write_all(data).and_then(|()| file.sync_all());
                if written.is_err() {
                    // 途中までのファイルを、正しいバックアップと間違えないようにする。
                    let _ = fs::remove_file(&path);
                }
                return written;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                name = format!("{stem}_{number}.sav");
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!()
}

fn is_backup(name: &str) -> bool {
    let Some((time, rest)) = name.split_at_checked(TIME_LENGTH) else {
        return false;
    };
    let number = rest.strip_suffix(".sav");
    let has_number = |number: &str| {
        number
            .strip_prefix('_')
            .is_some_and(|number| number.parse::<u32>().is_ok())
    };
    NaiveDateTime::parse_from_str(time, NAME_FORMAT).is_ok()
        && number.is_some_and(|number| number.is_empty() || has_number(number))
}

/// 消してよいもの。最初の1つ・各日の最後の1つ・新しい [`RECENT`] 個は残す。
/// 一番新しいものと同じ日は、各時間の最後の1つも残す。
///
/// 最初の1つは、カセットから吸い出したセーブのことがある。
fn unneeded(names: &[String]) -> Vec<&String> {
    let Some(newest) = names.last() else {
        return Vec::new();
    };
    names
        .windows(2)
        .take(names.len().saturating_sub(RECENT))
        .skip(1)
        .filter(|pair| {
            let same = |length| pair[0][..length] == pair[1][..length];
            if pair[0][..DAY_LENGTH] == newest[..DAY_LENGTH] {
                same(HOUR_LENGTH)
            } else {
                same(DAY_LENGTH)
            }
        })
        .map(|pair| &pair[0])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_test_support::TestFolder;

    fn time(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, NAME_FORMAT).unwrap()
    }

    #[test]
    fn keeps_every_version_in_the_same_second() {
        let folder = TestFolder::new();
        let backups = Backups::new(folder.path().join("a/b"));
        let now = time("2026-01-02_030405");
        assert!(!backups.contains(&[1], now));
        for value in 1..=3 {
            backups.add(&[value], now).unwrap();
        }
        assert_eq!(
            backups.names().unwrap(),
            [
                "2026-01-02_030405.sav",
                "2026-01-02_030405_2.sav",
                "2026-01-02_030405_3.sav"
            ]
        );
        assert!((1..=3).all(|value| backups.contains(&[value], now)));
    }

    #[test]
    fn keeps_the_first_the_last_of_each_day_or_hour_and_recent_ones() {
        let folder = TestFolder::new();
        let backups = Backups::new(folder.path().to_owned());
        for (day, hour, count) in [(1, 12, 3), (2, 11, 3), (2, 12, 3), (3, 11, 3), (3, 12, 40)] {
            for minute in 0..count {
                let name = format!("2026-01-{day:02}_{hour}{minute:02}00");
                backups.add(&[day, minute], time(&name)).unwrap();
            }
        }
        let names = backups.names().unwrap();
        assert_eq!(names.len(), 4 + RECENT);
        assert_eq!(
            names[..5],
            [
                "2026-01-01_120000.sav",
                "2026-01-01_120200.sav",
                "2026-01-02_120200.sav",
                "2026-01-03_110200.sav",
                "2026-01-03_121000.sav"
            ]
        );
    }

    #[test]
    fn a_broken_backup_does_not_stop_the_others() {
        let folder = TestFolder::new();
        let backups = Backups::new(folder.path().to_owned());
        backups.add(&[0], time("2026-01-01_120000")).unwrap();
        // 同じ名前のフォルダは、読むことも消すこともできない。
        let broken = ["2026-01-01_120001.sav", "2026-01-01_130000.sav"];
        for name in broken {
            fs::create_dir(folder.path().join(name)).unwrap();
        }
        for second in 2..50 {
            let name = format!("2026-01-01_1200{second:02}");
            backups.add(&[second], time(&name)).unwrap();
        }
        let names = backups.names().unwrap();
        assert_eq!(names.len(), 3 + RECENT);
        assert!(broken.iter().all(|name| names.iter().any(|n| n == name)));
        let now = time("2026-01-01_130000");
        assert!(backups.contains(&[49], now));
        assert!(!backups.contains(&[0], now));
    }

    #[test]
    fn leaves_other_files_alone() {
        for name in [
            "メモ.txt",
            "2026-01-01_120000.txt",
            "2026-01-01_120000 のコピー.sav",
            "2026-13-01_120000.sav",
            "ゲームのセーブを取っておく.sav",
        ] {
            assert!(!is_backup(name), "{name}");
        }
        assert!(is_backup("2026-01-01_120000.sav"));
        assert!(is_backup("2026-01-01_120000_12.sav"));
    }
}
