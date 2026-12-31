//! セーブのバックアップ。中身が変わるたびに、日時を名前にしたファイルを1つ足す。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::{fs, io};

use chrono::{Local, NaiveDateTime};

use crate::saves::write_atomically;

/// 日ごとの整理をせずに残す、新しいものの数。
const RECENT: usize = 30;

const NAME_FORMAT: &str = "%Y-%m-%d_%H%M%S";
/// `NAME_FORMAT` の、日付まで・時間まで・全体の長さ。
const DAY_LENGTH: usize = 10;
const HOUR_LENGTH: usize = 13;
const TIME_LENGTH: usize = 17;

/// 選んだ場所の中に作る、バックアップのフォルダの名前。
pub(crate) const FOLDER: &str = "cartbox-backups";

/// 失敗したファイルかフォルダと、その理由。
pub type Failure = (PathBuf, io::Error);

/// 全機種のバックアップの置き場。
///
/// いつも手元に残し、選んだ場所には、[`BackupPlace::send_waiting`] で写す。
/// 選んだ場所のディスクは、遅いことや、応答しないことがあるため。
#[derive(Debug, Clone)]
pub struct BackupPlace {
    /// 手元の置き場。場所を選んでいなければ、ここに残し続ける。
    local: PathBuf,
    /// 選んだ場所。
    chosen: Option<PathBuf>,
    locks: Arc<Locks>,
}

/// 両方を持つときは、先に `sending` を持つ。
#[derive(Debug, Default)]
struct Locks {
    /// 写す側どうしが、同じものを二重に写さないようにする。
    sending: Mutex<()>,
    /// 手元のフォルダを使う間だけ持つ。セーブの保存を待たせないよう、選んだ場所の読み書きの間は持たない。
    local: Mutex<()>,
}

impl BackupPlace {
    pub fn new(local: PathBuf, chosen: Option<PathBuf>) -> Self {
        // バックアップのフォルダそのものを選んでも、その中にもう1つ作らない。
        let chosen = chosen.map(|chosen| match chosen.parent() {
            Some(parent) if chosen.ends_with(FOLDER) => parent.to_owned(),
            _ => chosen,
        });
        Self {
            chosen: chosen.filter(|chosen| chosen.join(FOLDER) != local),
            local,
            locks: Arc::default(),
        }
    }

    /// 選んだ場所を変えたもの。前のものと同時に使っても、同じものを二重に写さない。
    pub fn with_chosen(&self, chosen: Option<PathBuf>) -> Self {
        Self {
            locks: self.locks.clone(),
            ..Self::new(self.local.clone(), chosen)
        }
    }

    /// 選んだ場所。選んでいなければ `None`。
    pub fn chosen(&self) -> Option<&Path> {
        self.chosen.as_deref()
    }

    /// バックアップのあるフォルダ。まだ無ければ、それを作る場所。
    pub fn folder(&self) -> PathBuf {
        let Some(chosen) = &self.chosen else {
            return self.local.clone();
        };
        let folder = chosen.join(FOLDER);
        if folder.is_dir() {
            folder
        } else {
            chosen.clone()
        }
    }

    /// `other` と同じディスクに残すか。選んだ場所が見つからない間は、`false`。
    pub fn is_on_disk_of(&self, other: &Path) -> bool {
        let chosen = self.chosen.as_deref().unwrap_or(&self.local);
        self.is_found() && disk(chosen).is_some_and(|chosen| disk(other) == Some(chosen))
    }

    /// 選んだ場所が見つかるか。選んでいなければ、いつも見つかる。
    pub fn is_found(&self) -> bool {
        self.chosen.as_deref().is_none_or(is_connected)
    }

    /// 選んだ場所に残せるかを、小さなファイルを書いて確かめる。見つからないときは、確かめない。
    pub fn check(&self) -> Result<(), Failure> {
        let _sending = lock(&self.locks.sending);
        let Some(place) = self.found() else {
            return Ok(());
        };
        let path = place.join("check.tmp");
        let written = fs::create_dir_all(&place).and_then(|()| fs::write(&path, [0]));
        let _ = fs::remove_file(path);
        written.map_err(|error| (place, error))
    }

    /// 選んだ場所の中のフォルダ。見つからなければ `None`。外したディスクの場所には、作らない。
    fn found(&self) -> Option<PathBuf> {
        let chosen = self.chosen.as_deref().filter(|chosen| is_connected(chosen));
        chosen.map(|chosen| chosen.join(FOLDER))
    }

    /// 手元に残したものを、選んだ場所に写し、写せたものを手元から消す。返すのは、写した数。
    ///
    /// 写せないものがあれば、飛ばして、残りを写してから、最初の失敗を返す。
    /// 途中で場所が見つからなくなるか、`is_stopped` が `true` を返したら、そこでやめる。残りは、次に呼んだときに写す。
    pub fn send_waiting(&self, is_stopped: &dyn Fn() -> bool) -> Result<usize, Failure> {
        if self.chosen.is_none() {
            return Ok(0);
        }
        let _sending = lock(&self.locks.sending);
        let mut count = 0;
        let mut skipped = None;
        // 機種・ゲーム・セーブのIDの、3段のフォルダに分かれている。
        let games = folders(&self.local)
            .into_iter()
            .flat_map(|system| folders(&system));
        for save in games.flat_map(|game| folders(&game)) {
            let waiting = {
                let _local = lock(&self.locks.local);
                names(&save)
            };
            match waiting {
                // 写すものが無ければ、遅いディスクには触らない。
                Ok(names) if names.is_empty() => {}
                Ok(names) => {
                    if is_stopped() {
                        break;
                    }
                    let Some(place) = self.found() else {
                        break;
                    };
                    // `save` は、手元の置き場の中を探したもの。
                    let to = place.join(save.strip_prefix(&self.local).unwrap_or(&save));
                    match self.send(&save, &names, &to, is_stopped) {
                        Ok((sent, failure)) => {
                            count += sent;
                            skipped = skipped.or(failure);
                        }
                        Err(error) if is_hopeless(error.kind()) => return Err((to, error)),
                        Err(error) => skipped = skipped.or(Some((to, error))),
                    }
                }
                Err(error) => skipped = skipped.or(Some((save.clone(), error))),
            }
            self.remove_empty(&save);
        }
        skipped.map_or(Ok(count), Err)
    }

    /// `from` の中の `names` を、`to` に移す。返すのは、移した数と、飛ばしたものがあったときの最初の失敗。
    fn send(
        &self,
        from: &Path,
        names: &[String],
        to: &Path,
        is_stopped: &dyn Fn() -> bool,
    ) -> io::Result<(usize, Option<Failure>)> {
        // リンクで同じフォルダになっているときに、写したつもりで消さない。
        if fs::canonicalize(to).is_ok_and(|to| fs::canonicalize(from).is_ok_and(|from| from == to))
        {
            return Ok((0, None));
        }
        let mut count = 0;
        let mut skipped = None;
        for name in names {
            if is_stopped() {
                return Ok((count, skipped));
            }
            let path = from.join(name);
            let read = {
                let _local = lock(&self.locks.local);
                fs::read(&path)
            };
            let data = match read {
                Ok(data) => data,
                // 保存する側の整理で、消えることがある。
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => {
                    skipped = skipped.or(Some((path, error)));
                    continue;
                }
            };
            let time = &name[..TIME_LENGTH];
            if !is_sent(to, &data, time) {
                fs::create_dir_all(to)?;
                let copy = write_new(to, &data, time)?;
                if fs::read(&copy)? != data {
                    let _ = fs::remove_file(copy);
                    return Err(io::Error::from(io::ErrorKind::InvalidData));
                }
            }
            let _local = lock(&self.locks.local);
            match fs::remove_file(&path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    skipped = skipped.or(Some((path, error)));
                }
                _ => count += 1,
            }
        }
        if let Some(newest) = names.last()
            && let Ok(time) = NaiveDateTime::parse_from_str(&newest[..TIME_LENGTH], NAME_FORMAT)
        {
            // 時計が進んでいた間のものを、いまとみなして整理しない。
            tidy(to, time.min(Local::now().naive_local()));
        }
        Ok((count, skipped))
    }

    /// 手元のセーブのフォルダと、その上のゲームと機種のフォルダを、空なら消す。
    fn remove_empty(&self, save: &Path) {
        // 保存する側が、作ってから書くまでの間に、消さないようにする。
        let _local = lock(&self.locks.local);
        for folder in save.ancestors().take(3) {
            let _ = fs::remove_dir(folder);
        }
    }
}

fn lock(mutex: &Mutex<()>) -> MutexGuard<'_, ()> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// ほかのフォルダにも書けない失敗か。
fn is_hopeless(error: io::ErrorKind) -> bool {
    matches!(
        error,
        io::ErrorKind::StorageFull | io::ErrorKind::ReadOnlyFilesystem
    )
}

/// `time` のバックアップ `data` を、`folder` にもう写してあるか。手元から消せずにくり返しても、増やさない。
///
/// その時刻までで一番新しいものと同じときも、写してあるとみなす。
/// 手元には残っていないので、遊び始めるたびに、同じものがまた足されるため。
fn is_sent(folder: &Path, data: &[u8], time: &str) -> bool {
    let mut names = names(folder).unwrap_or_default();
    names.retain(|name| name[..TIME_LENGTH] <= *time);
    let mut recent = names
        .iter()
        .rev()
        .enumerate()
        .take_while(|(index, name)| *index == 0 || name.starts_with(time));
    recent.any(|(_, name)| fs::read(folder.join(name)).is_ok_and(|sent| sent == data))
}

/// `path` のあるディスクの番号。まだ無いフォルダは、それを作る場所で調べる。
#[cfg(unix)]
fn disk(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;

    let found = path.ancestors().find_map(|path| fs::metadata(path).ok());
    found.map(|file| file.dev())
}

#[cfg(not(unix))]
fn disk(_: &Path) -> Option<u64> {
    None
}

/// 場所が見つかるか。外したディスクの名前のフォルダだけが残っているときは、見つからないとみなす。
///
/// 同じ名前の別のディスクとは、見分けない。
pub fn is_connected(folder: &Path) -> bool {
    // リンクを選んだときは、リンク先で確かめる。
    fs::canonicalize(folder)
        .is_ok_and(|folder| folder.is_dir() && !is_left_behind(Path::new("/Volumes"), &folder))
}

/// ディスクをつなぐ場所 `volumes` の中の `folder` が、ディスクの中ではなく、`volumes` と同じディスクにあるか。
#[cfg(target_os = "macos")]
fn is_left_behind(volumes: &Path, folder: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    let Ok(inside) = folder.strip_prefix(volumes) else {
        return false;
    };
    let Some(volume) = inside.iter().next().map(|name| volumes.join(name)) else {
        return false;
    };
    let device = |path: &Path| fs::symlink_metadata(path).map(|file| file.dev()).ok();
    // 起動したディスクは、リンクになっている。
    !volume.is_symlink() && device(&volume) == device(volumes)
}

#[cfg(not(target_os = "macos"))]
fn is_left_behind(_: &Path, _: &Path) -> bool {
    false
}

/// `folder` の中のフォルダ。読めなければ空。
fn folders(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let folders = entries.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()));
    folders.map(|entry| entry.path()).collect()
}

/// セーブ1つ分のバックアップ。
pub struct Backups {
    place: BackupPlace,
    /// 置き場の中の、このセーブのフォルダ。
    inside: PathBuf,
}

impl Backups {
    pub fn new(place: BackupPlace, inside: PathBuf) -> Self {
        Self { place, inside }
    }

    /// 手元のフォルダ。保存する側は、選んだ場所には触らない。
    fn folder(&self) -> PathBuf {
        self.place.local.join(&self.inside)
    }

    /// 新しい方の半分だけを見る。古いものは、次に足したときの整理で消えることがあるため。
    /// 読めないものは、一致しないとみなす。
    pub fn contains(&self, data: &[u8], time: NaiveDateTime) -> bool {
        let _local = lock(&self.place.locks.local);
        let folder = self.folder();
        let names = names_until(&folder, time);
        let mut recent = names.iter().rev().take(RECENT / 2);
        recent.any(|name| fs::read(folder.join(name)).is_ok_and(|backup| backup == data))
    }

    /// 残せなければ、そのフォルダと、理由を返す。
    pub fn add(&self, data: &[u8], time: NaiveDateTime) -> Result<(), Failure> {
        let _local = lock(&self.place.locks.local);
        let folder = self.folder();
        let written = fs::create_dir_all(&folder)
            .and_then(|()| write_new(&folder, data, &time.format(NAME_FORMAT).to_string()));
        written.map_err(|error| (folder.clone(), error))?;
        tidy(&folder, time);
        Ok(())
    }
}

/// 失敗しても、バックアップは残っているので、エラーにしない。
fn tidy(folder: &Path, time: NaiveDateTime) {
    for name in unneeded(&names_until(folder, time)) {
        let _ = fs::remove_file(folder.join(name));
    }
}

/// `time` より後の名前を除いたもの。パソコンの時計が進んでいた間のものがあると、
/// 今足したものが古い方に数えられ、消えるため。
fn names_until(folder: &Path, time: NaiveDateTime) -> Vec<String> {
    let time = time.format(NAME_FORMAT).to_string();
    let mut names = names(folder).unwrap_or_default();
    names.retain(|name| name[..TIME_LENGTH] <= time[..]);
    names
}

/// 古い順。自分で付けた形の名前だけを数え、ほかのファイルには触らない。
fn names(folder: &Path) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(folder)? {
        if let Ok(name) = entry?.file_name().into_string()
            && is_backup(&name)
        {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// 同じ秒のものがあれば、名前の後ろに番号を付ける。書いたファイルの場所を返す。
///
/// 途中で止まっても、途中までのものを、バックアップの名前で残さない。
fn write_new(folder: &Path, data: &[u8], stem: &str) -> io::Result<PathBuf> {
    let mut path = folder.join(format!("{stem}.sav"));
    for number in 2.. {
        match fs::symlink_metadata(&path) {
            Ok(_) => path = folder.join(format!("{stem}_{number}.sav")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => break,
            Err(error) => return Err(error),
        }
    }
    write_atomically(&path, data)?;
    Ok(path)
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
    use std::thread;

    /// 場所を選んでいない、`folder` のバックアップ。
    fn backups(folder: PathBuf) -> Backups {
        Backups::new(BackupPlace::new(folder, None), PathBuf::new())
    }

    fn time(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, NAME_FORMAT).unwrap()
    }

    #[test]
    fn keeps_every_version_in_the_same_second() {
        let folder = TestFolder::new();
        let backups = backups(folder.path().join("a/b"));
        let now = time("2026-01-02_030405");
        assert!(!backups.contains(&[1], now));
        for value in 1..=3 {
            backups.add(&[value], now).unwrap();
        }
        assert_eq!(
            names(&backups.folder()).unwrap(),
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
        let backups = backups(folder.path().to_owned());
        for (day, hour, count) in [(1, 12, 3), (2, 11, 3), (2, 12, 3), (3, 11, 3), (3, 12, 40)] {
            for minute in 0..count {
                let name = format!("2026-01-{day:02}_{hour}{minute:02}00");
                backups.add(&[day, minute], time(&name)).unwrap();
            }
        }
        let names = names(&backups.folder()).unwrap();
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
        let backups = backups(folder.path().to_owned());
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
        let names = names(&backups.folder()).unwrap();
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

    fn send(place: &BackupPlace) -> Result<usize, Failure> {
        place.send_waiting(&|| false)
    }

    /// 手元の置き場と、選んだ場所の、[`SAVE`] のバックアップの名前。
    fn waiting_and_sent(folder: &TestFolder) -> [Vec<String>; 2] {
        let sent = Path::new("外付け").join(FOLDER);
        [Path::new("手元"), &sent]
            .map(|place| names(&folder.path().join(place).join(SAVE)).unwrap_or_default())
    }

    const SAVE: &str = "gb/a [00000000]/cartridge";

    #[test]
    fn backups_wait_until_the_chosen_place_is_found() {
        let folder = TestFolder::new();
        let (place, chosen) = two_places(&folder);
        let backups = Backups::new(place.clone(), SAVE.into());
        backups.add(&[1], time("2026-01-01_120000")).unwrap();
        backups.add(&[2], time("2026-01-01_120000")).unwrap();
        // 外したディスクの場所には、作らない。
        assert!(!place.is_found() && !chosen.exists());
        assert_eq!(send(&place).unwrap(), 0);
        let first = ["2026-01-01_120000.sav", "2026-01-01_120000_2.sav"];
        assert_eq!(waiting_and_sent(&folder), [first.to_vec(), vec![]]);
        assert!(backups.contains(&[2], time("2026-01-01_120001")));

        fs::create_dir(&chosen).unwrap();
        assert!(place.is_found());
        backups.add(&[3], time("2026-01-01_130000")).unwrap();
        // 見つかっていても、残すのは手元だけ。
        assert!(!chosen.join(FOLDER).exists());
        assert_eq!(send(&place).unwrap(), 3);
        let all = [&first[..], &["2026-01-01_130000.sav"]].concat();
        assert_eq!(waiting_and_sent(&folder), [vec![], all]);
        // 写し終わったら、手元には何も残らない。
        assert_eq!(fs::read_dir(folder.path().join("手元")).unwrap().count(), 0);
        assert_eq!(send(&place).unwrap(), 0);
    }

    #[test]
    fn backups_of_the_same_second_are_not_replaced() {
        let folder = TestFolder::new();
        let (place, chosen) = two_places(&folder);
        let backups = Backups::new(place.clone(), SAVE.into());
        fs::create_dir(&chosen).unwrap();
        // 前にあったものと同じなら、もう写してあるとみなす。
        for value in [1, 2, 1, 2, 3] {
            backups.add(&[value], time("2026-01-01_120000")).unwrap();
            assert_eq!(send(&place).unwrap(), 1);
        }
        let sent = chosen.join(FOLDER).join(SAVE);
        let names = names(&sent).unwrap();
        let data: Vec<_> = names
            .iter()
            .map(|name| fs::read(sent.join(name)).unwrap())
            .collect();
        assert_eq!(data, [[1], [2], [3]]);
    }

    /// 遊び始めるたびに、もう写したものが手元に足されても、選んだ場所では増えない。
    #[test]
    fn the_newest_backup_is_not_sent_again() {
        let folder = TestFolder::new();
        let (place, chosen) = two_places(&folder);
        let backups = Backups::new(place.clone(), SAVE.into());
        fs::create_dir(&chosen).unwrap();
        for (second, value) in [1, 1, 2, 2, 1].into_iter().enumerate() {
            let time = time(&format!("2026-01-01_12000{second}"));
            backups.add(&[value], time).unwrap();
            assert_eq!(send(&place).unwrap(), 1);
        }
        // 前の中身に戻ったときは、残す。
        let sent = [
            "2026-01-01_120000.sav",
            "2026-01-01_120002.sav",
            "2026-01-01_120004.sav",
        ];
        assert_eq!(waiting_and_sent(&folder), [vec![], sent.to_vec()]);
    }

    #[test]
    fn a_full_or_broken_place_does_not_lose_backups() {
        let folder = TestFolder::new();
        let (place, chosen) = two_places(&folder);
        let games = ["a", "b", "c"].map(|game| Path::new("gb").join(game).join("cartridge"));
        for inside in &games {
            let backups = Backups::new(place.clone(), inside.clone());
            backups.add(&[1], time("2026-01-01_120000")).unwrap();
        }
        // フォルダを作れない場所。
        fs::create_dir(&chosen).unwrap();
        let sent = chosen.join(FOLDER);
        fs::write(&sent, "").unwrap();
        assert!(send(&place).is_err());
        let count = |place: &Path| {
            let has =
                |inside: &&PathBuf| !names(&place.join(inside)).unwrap_or_default().is_empty();
            games.iter().filter(has).count()
        };
        let local = folder.path().join("手元");
        assert_eq!(count(&local), games.len());

        // 1つのゲームの写し先だけに書けないとき。
        fs::remove_file(&sent).unwrap();
        fs::create_dir_all(sent.join("gb")).unwrap();
        fs::write(sent.join("gb/a"), "").unwrap();
        let (path, _) = send(&place).unwrap_err();
        assert_eq!(path, sent.join(&games[0]));
        assert_eq!((count(&local), count(&sent)), (1, 2));
        fs::remove_file(sent.join("gb/a")).unwrap();
        assert_eq!(send(&place).unwrap(), 1);
        assert_eq!((count(&local), count(&sent)), (0, 3));
    }

    #[test]
    fn backups_stay_when_no_place_is_chosen() {
        let folder = TestFolder::new();
        let local = folder.path().join("手元").join(FOLDER);
        // 選んだ場所が、手元と同じになるときも、消さない。
        for chosen in [None, Some(folder.path().join("手元"))] {
            let place = BackupPlace::new(local.clone(), chosen);
            assert!(place.is_found());
            let backups = Backups::new(place.clone(), SAVE.into());
            backups.add(&[1], time("2026-01-01_120000")).unwrap();
            assert_eq!(send(&place).unwrap(), 0);
            assert!(!names(&local.join(SAVE)).unwrap().is_empty());
        }
    }

    /// 手元と、選んだ場所「外付け」。選んだ場所のフォルダは、まだ無い。
    fn two_places(folder: &TestFolder) -> (BackupPlace, PathBuf) {
        let chosen = folder.path().join("外付け");
        let place = BackupPlace::new(folder.path().join("手元"), Some(chosen.clone()));
        (place, chosen)
    }

    #[test]
    fn an_unreadable_backup_does_not_stop_the_others() {
        let folder = TestFolder::new();
        let (place, chosen) = two_places(&folder);
        let backups = Backups::new(place.clone(), SAVE.into());
        for second in [0, 2] {
            let time = time(&format!("2026-01-01_12000{second}"));
            backups.add(&[second], time).unwrap();
        }
        // 同じ形の名前のフォルダは、読めない。
        let broken = folder.path().join("手元").join(SAVE);
        fs::create_dir(broken.join("2026-01-01_120001.sav")).unwrap();
        fs::create_dir(&chosen).unwrap();
        for _ in 0..2 {
            // 失敗を知らせるのは、読めなかったもの。
            let (path, _) = send(&place).unwrap_err();
            assert_eq!(path, broken.join("2026-01-01_120001.sav"));
            let sent = ["2026-01-01_120000.sav", "2026-01-01_120002.sav"];
            let left = ["2026-01-01_120001.sav"];
            assert_eq!(waiting_and_sent(&folder), [left.to_vec(), sent.to_vec()]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn backups_linked_to_the_same_folder_are_not_removed() {
        let folder = TestFolder::new();
        let (place, chosen) = two_places(&folder);
        let backups = Backups::new(place.clone(), SAVE.into());
        backups.add(&[1], time("2026-01-01_120000")).unwrap();
        fs::create_dir(&chosen).unwrap();
        std::os::unix::fs::symlink(folder.path().join("手元"), chosen.join(FOLDER)).unwrap();
        assert_eq!(send(&place).unwrap(), 0);
        backups.add(&[2], time("2026-01-01_120001")).unwrap();
        assert_eq!(send(&place).unwrap(), 0);
        assert_eq!(waiting_and_sent(&folder)[0].len(), 2);
    }

    #[test]
    fn backups_from_the_future_do_not_tidy_the_others() {
        let folder = TestFolder::new();
        let (place, chosen) = two_places(&folder);
        let backups = Backups::new(place.clone(), SAVE.into());
        let now = Local::now().naive_local();
        let sent = chosen.join(FOLDER).join(SAVE);
        fs::create_dir_all(&sent).unwrap();
        for second in 0..RECENT as i64 {
            let time = now - chrono::TimeDelta::seconds(second);
            write_new(&sent, &[1], &time.format(NAME_FORMAT).to_string()).unwrap();
        }
        fs::rename(&chosen, folder.path().join("外した")).unwrap();
        for second in 0..RECENT {
            backups
                .add(
                    &[second as u8, 2],
                    time(&format!("9999-01-01_1200{second:02}")),
                )
                .unwrap();
        }
        fs::rename(folder.path().join("外した"), &chosen).unwrap();
        assert_eq!(send(&place).unwrap(), RECENT);
        assert_eq!(names(&sent).unwrap().len(), RECENT * 2);
    }

    #[test]
    fn a_place_that_cannot_be_written_is_found_out() {
        let folder = TestFolder::new();
        let (place, chosen) = two_places(&folder);
        // 見つからない場所には、何も作らない。
        assert!(place.check().is_ok() && !chosen.exists());
        fs::create_dir(&chosen).unwrap();
        assert!(place.check().is_ok());
        let inside = chosen.join(FOLDER);
        assert_eq!(fs::read_dir(&inside).unwrap().count(), 0);
        fs::remove_dir(&inside).unwrap();
        fs::write(&inside, "").unwrap();
        assert!(place.check().is_err());
    }

    /// 選んだ場所のディスクが応答しない間も、手元には、待たずに残せる。
    #[cfg(unix)]
    #[test]
    fn saving_does_not_wait_for_a_stuck_disk() {
        use std::sync::mpsc::channel;
        use std::time::Duration;

        let folder = TestFolder::new();
        let (place, chosen) = two_places(&folder);
        let backups = Backups::new(place.clone(), SAVE.into());
        backups.add(&[1], time("2026-01-01_120000")).unwrap();
        let sent = chosen.join(FOLDER).join(SAVE);
        fs::create_dir_all(&sent).unwrap();
        let stuck = sent.join("2026-01-01_120000.sav");
        cartbox_test_support::make_pipe(&stuck);
        let (sender, added) = channel();
        thread::scope(|scope| {
            let sending = scope.spawn(|| send(&place));
            // 写す側が読み始めるまで、開けない。
            let pipe = fs::File::options().write(true).open(&stuck).unwrap();
            scope.spawn(|| {
                let now = time("2026-01-01_120001");
                let is_added = !backups.contains(&[2], now) && backups.add(&[2], now).is_ok();
                sender.send(is_added).unwrap();
            });
            let is_added = added.recv_timeout(Duration::from_secs(60));
            drop(pipe);
            assert_eq!(is_added, Ok(true));
            assert_eq!(sending.join().unwrap().unwrap(), 1);
        });
        let waiting = ["2026-01-01_120001.sav"];
        assert_eq!(waiting_and_sent(&folder)[0], waiting);
    }

    #[test]
    fn sending_stops_before_the_next_file() {
        let folder = TestFolder::new();
        let (place, chosen) = two_places(&folder);
        let backups = Backups::new(place.clone(), SAVE.into());
        for second in 0..3 {
            let time = time(&format!("2026-01-01_12000{second}"));
            backups.add(&[second], time).unwrap();
        }
        fs::create_dir(&chosen).unwrap();
        let is_stopped = || waiting_and_sent(&folder)[1].len() == 1;
        assert_eq!(place.send_waiting(&is_stopped).unwrap(), 1);
        assert_eq!(waiting_and_sent(&folder)[0].len(), 2);
        assert_eq!(send(&place).unwrap(), 2);
    }

    /// 写している途中のものは、保存する側の整理で、手元から消えることがある。
    #[test]
    fn a_backup_tidied_away_while_sending_is_not_a_failure() {
        let folder = TestFolder::new();
        let (place, chosen) = two_places(&folder);
        let backups = Backups::new(place.clone(), SAVE.into());
        for second in 0..2 {
            let time = time(&format!("2026-01-01_12000{second}"));
            backups.add(&[second], time).unwrap();
        }
        fs::create_dir(&chosen).unwrap();
        let first = backups.folder().join("2026-01-01_120000.sav");
        let tidy = || {
            let _ = fs::remove_file(&first);
            false
        };
        assert_eq!(place.send_waiting(&tidy).unwrap(), 1);
        assert_eq!(
            waiting_and_sent(&folder),
            [vec![], vec!["2026-01-01_120001.sav"]]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_folder_left_behind_by_a_disk_is_not_the_disk() {
        let folder = TestFolder::new();
        let volumes = folder.path();
        let disk = volumes.join("外付け");
        fs::create_dir_all(disk.join("ゲーム")).unwrap();
        assert!(is_left_behind(volumes, &disk));
        assert!(is_left_behind(volumes, &disk.join("ゲーム")));
        // 起動したディスクへのリンク・ディスクをつなぐ場所の外。
        std::os::unix::fs::symlink("/", volumes.join("起動")).unwrap();
        assert!(!is_left_behind(volumes, &volumes.join("起動/Users")));
        assert!(!is_left_behind(&volumes.join("別"), &disk));
        // ほかのディスクがつながっている場所。
        assert!(!is_left_behind(Path::new("/"), Path::new("/dev")));
    }

    /// 場所を変えた直後のように、2つが同時に写しても、二重に写さず、失敗とも言わない。
    #[test]
    fn two_senders_do_not_disturb_each_other() {
        for _ in 0..20 {
            let folder = TestFolder::new();
            let (place, chosen) = two_places(&folder);
            for game in 0..10 {
                let inside = format!("gb/{game} [00000000]/cartridge");
                let backups = Backups::new(place.clone(), inside.into());
                backups.add(&[game], time("2026-01-01_120000")).unwrap();
            }
            fs::create_dir(&chosen).unwrap();
            let other = place.with_chosen(Some(chosen));
            let count = thread::scope(|scope| {
                let sent = [&place, &other].map(|place| scope.spawn(|| send(place)));
                sent.map(|sent| sent.join().unwrap().unwrap())
            });
            assert_eq!(count[0] + count[1], 10);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_backup_that_cannot_be_removed_does_not_stop_the_others() {
        use std::os::unix::fs::PermissionsExt;

        let folder = TestFolder::new();
        let (place, chosen) = two_places(&folder);
        let games = ["a [00000000]", "b [00000000]"];
        for game in games {
            let inside = Path::new("gb").join(game).join("cartridge");
            let backups = Backups::new(place.clone(), inside);
            backups.add(&[1], time("2026-01-01_120000")).unwrap();
        }
        // 同じ名前で、中身の違うものが、もうある。
        let sent = |game| chosen.join(FOLDER).join("gb").join(game).join("cartridge");
        fs::create_dir_all(sent(games[0])).unwrap();
        fs::write(sent(games[0]).join("2026-01-01_120000.sav"), [9]).unwrap();
        // 書けないフォルダの中のファイルは、消せない。
        let locked = folder
            .path()
            .join("手元/gb")
            .join(games[0])
            .join("cartridge");
        let allow = |mode| fs::set_permissions(&locked, fs::Permissions::from_mode(mode)).unwrap();
        allow(0o555);
        for _ in 0..3 {
            let (path, _) = send(&place).unwrap_err();
            assert!(path.starts_with(&locked));
            // くり返しても、増えない。
            assert_eq!(games.map(|game| names(&sent(game)).unwrap().len()), [2, 1]);
        }
        allow(0o755);
        assert_eq!(send(&place).unwrap(), 1);
    }

    #[test]
    fn the_backup_folder_itself_can_be_chosen() {
        let folder = TestFolder::new();
        let (place, chosen) = two_places(&folder);
        assert_eq!(place.folder(), chosen);
        let inside = chosen.join(FOLDER);
        fs::create_dir_all(&inside).unwrap();
        assert_eq!(place.folder(), inside);
        assert_eq!(place.with_chosen(Some(inside.clone())).folder(), inside);
        assert_eq!(place.with_chosen(None).folder(), folder.path().join("手元"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn places_on_the_same_disk_are_told() {
        let folder = TestFolder::new();
        let (place, chosen) = two_places(&folder);
        // まだ無い手元の置き場も、作る場所で調べる。
        assert!(place.with_chosen(None).is_on_disk_of(folder.path()));
        assert!(!place.is_on_disk_of(folder.path()));
        fs::create_dir(chosen).unwrap();
        assert!(place.is_on_disk_of(&folder.path().join("無い")));
        assert!(!place.is_on_disk_of(Path::new("/dev")));
    }
}
