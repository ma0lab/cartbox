//! 遊ぶたびに残る、操作の記録の置き場。ゲームごとのフォルダに、始めた時刻の名前で置く。

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use cartbox_library::write_with_folder;
use chrono::{Local, NaiveDateTime};

use crate::recording;
use crate::writer::{STARTED, create_dated};

const EXTENSION: &str = "input";
/// これより短いプレイは、遊んだうちに入れない。
const LEAST: Duration = Duration::from_secs(1);

/// 1回分のプレイ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Play {
    pub path: PathBuf,
    pub started_at: NaiveDateTime,
    pub length: Duration,
}

impl Play {
    /// 見分ける名前。
    pub fn name(&self) -> &str {
        let name = self.path.file_stem().and_then(OsStr::to_str);
        name.unwrap_or_default()
    }

    /// 終わったときの画面の画像。
    pub fn picture(&self) -> PathBuf {
        picture(&self.path)
    }

    pub fn started_at(&self) -> SystemTime {
        let time = self.started_at.and_local_timezone(Local).earliest();
        time.map_or(SystemTime::UNIX_EPOCH, SystemTime::from)
    }
}

/// `folder` の中に、いまから始めるプレイの記録を、`create` で作る。
pub fn create<T>(
    folder: &Path,
    create: impl Fn(&Path) -> io::Result<T>,
) -> io::Result<(PathBuf, T)> {
    fs::create_dir_all(folder)?;
    let (_, path, created) = create_dated(folder, EXTENSION, create)?;
    Ok((path, created))
}

/// 記録 `path` の、終わったときの画面の画像 `data` を残す。1色だけの画面（`None`）は残さない。
pub fn save_picture(path: &Path, data: Option<&[u8]>) -> io::Result<()> {
    data.map_or(Ok(()), |data| write_with_folder(&picture(path), data))
}

/// `folders` にあるプレイを、古い順に返す。[`LEAST`] より短いものは除く。
pub fn find(folders: &[PathBuf]) -> Vec<Play> {
    let entries = folders.iter().flat_map(fs::read_dir).flatten().flatten();
    let mut plays: Vec<_> = entries
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_stem()?.to_str()?;
            let started_at = NaiveDateTime::parse_from_str(name, STARTED).ok()?;
            let is_recording = path.extension().is_some_and(|kind| kind == EXTENSION);
            let length = is_recording.then(|| recording::length(&path))??;
            (length >= LEAST).then_some(Play {
                path,
                started_at,
                length,
            })
        })
        .collect();
    plays.sort_by_key(|play| play.started_at);
    plays
}

fn picture(path: &Path) -> PathBuf {
    path.with_extension("png")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::labels;
    use crate::recording::tests::recorded;
    use cartbox_core_api::Frame;
    use cartbox_test_support::TestFolder;
    use std::cell::Cell;
    use std::fs::File;

    #[test]
    fn plays_are_listed_from_the_oldest() {
        let folder = TestFolder::new();
        for (name, time) in [
            ("2026-12-30 16.02.54.input", 120_000),
            ("2026-12-31 09.00.00.input", 10_000),
            // 1秒に満たない。
            ("2026-12-31 10.00.00.input", 999),
            ("メモ.input", 10_000),
            ("2026-12-31 11.00.00.txt", 10_000),
        ] {
            let text = recorded(Duration::from_millis(time));
            fs::write(folder.path().join(name), text).unwrap();
        }
        fs::write(folder.path().join("2026-12-31 12.00.00.input"), "違うもの").unwrap();
        let plays = find(&[folder.path().join("無い"), folder.path().to_owned()]);
        let found: Vec<_> = plays
            .iter()
            .map(|play| {
                (
                    play.started_at.format("%d %H").to_string(),
                    play.length.as_secs(),
                )
            })
            .collect();
        assert_eq!(found, [("30 16".to_owned(), 120), ("31 09".to_owned(), 10)]);
    }

    #[test]
    fn plays_started_at_once_do_not_share_a_file() {
        let folder = TestFolder::new();
        let inside = folder.path().join("gb/a");
        let start = || create(&inside, |path| File::create_new(path)).unwrap().0;
        assert_ne!(start(), start());
        // ほかの失敗では、くり返さない。
        let count = Cell::new(0);
        let failed = create(&inside, |_| {
            count.set(count.get() + 1);
            Err::<(), _>(io::Error::other("失敗"))
        });
        assert!(failed.is_err() && count.get() == 1);
    }

    #[test]
    fn blank_screens_are_not_kept() {
        let folder = TestFolder::new();
        let path = folder.path().join("a.input");
        let save = |pixels: &[u8]| {
            let picture = labels::picture(Frame::square(2, 1, pixels)).unwrap();
            save_picture(&path, picture.as_deref()).unwrap();
        };
        save(&[9; 8]);
        assert!(!picture(&path).exists());
        save(&[1, 2, 3, 255, 4, 5, 6, 255]);
        assert!(picture(&path).exists());
    }
}
