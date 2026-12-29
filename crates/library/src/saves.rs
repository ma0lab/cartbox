//! 遊んでいるゲームのセーブを、ファイルに保存する。

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use cartbox_core_api::{CARTRIDGE_SAVE, Core};
use chrono::{Local, NaiveDateTime};

use crate::Error;
use crate::backups::Backups;

/// ゲームの書き込みが、これだけ止まったら保存する。書いている途中の状態を残さないため。
const QUIET: Duration = Duration::from_secs(1);
/// 書き込みが止まらなくても、最初の書き込みからこれだけたてば保存する。
/// 保存に失敗したときも、新しい書き込みが無ければ、これだけ待ってやり直す。
const LONGEST: Duration = Duration::from_secs(10);

/// 置き場の中の、ゲームのフォルダの名前。
pub const GAMES_FOLDER: &str = "games";
/// 置き場の中の、セーブのフォルダの名前。
pub const SAVES_FOLDER: &str = "saves";

/// 遊んでいるゲームの、すべてのセーブ。
pub struct Saves {
    entries: Vec<Entry>,
}

struct Entry {
    id: &'static str,
    path: PathBuf,
    /// 保存するときに、無ければ作るフォルダ。
    folder: Option<SaveFolder>,
    backups: Backups,
    /// バックアップにもあると分かっている中身。
    backed_up: Option<Vec<u8>>,
    revision: u64,
    pending: Option<Pending>,
}

/// 保存するために写し取った中身。どの [`Entry`] のものかを、番号で持つ。
#[must_use]
pub struct Changes(Vec<(usize, Vec<u8>)>);

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// まだ保存していない変更。
struct Pending {
    since: Instant,
    due: Instant,
    /// 保存に失敗した中身。時計の付いたセーブは、写すたびに中身が変わる。
    /// 新しい書き込みが無ければ、同じものでやり直し、バックアップを増やさない。
    failed: Option<Vec<u8>>,
}

/// ゲーム1本分のバックアップの置き場。同じ名前の別のゲームと混ざらないよう、中身の番号を付ける。
pub fn backup_folder(root: &Path, system: &str, game: &Path, data: &[u8]) -> PathBuf {
    let stem = game.file_stem().unwrap_or_default().to_string_lossy();
    let checksum = crc32fast::hash(data);
    root.join(system).join(format!("{stem} [{checksum:08x}]"))
}

impl Saves {
    /// ゲームのセーブを読み込む。無ければ、最初から始める。`root` は、ゲームの置き場。
    ///
    /// 使えないセーブがあるときは失敗する。そのまま遊ぶと、上書きしてしまうため。
    pub fn open(
        core: &mut dyn Core,
        root: Option<&Path>,
        game: &Path,
        backups: &Path,
    ) -> Result<Self, Error> {
        let folder = root.and_then(|root| SaveFolder::new(root, game));
        if let Some(folder) = &folder {
            folder.check()?;
        }
        let mut entries = Vec::new();
        for info in core.saves() {
            let path = save_path(folder.as_ref(), game, info.id);
            let folder = folder
                .clone()
                .filter(|folder| path.starts_with(&folder.path));
            let path = follow_link(path)?;
            if let Some(data) = read(&path).map_err(|error| Error::Read(path.clone(), error))? {
                core.load_save(info.id, &data)
                    .map_err(|error| Error::Load(path.clone(), error))?;
            }
            entries.push(Entry {
                id: info.id,
                path,
                folder,
                backups: Backups::new(backups.join(info.id)),
                backed_up: None,
                revision: info.revision,
                pending: None,
            });
        }
        Ok(Self { entries })
    }

    /// ゲームが書き終えた変更を写し取る。ときどき呼び、返ったものを [`Saves::store`] に渡す。
    ///
    /// ファイルへの書き込みは時間がかかるので、その間ゲームを止めずに済むよう、分けている。
    pub fn finished(&mut self, core: &dyn Core, now: Instant) -> Changes {
        self.copy(core, now, |pending| pending.due <= now)
    }

    /// まだ保存していない変更を、書いている途中でも、すべて写し取る。ゲームを閉じる前に呼ぶ。
    pub fn unsaved(&mut self, core: &dyn Core, now: Instant) -> Changes {
        self.copy(core, now, |_| true)
    }

    /// ゲームが書いたものを、すべて保存し終えたか。
    pub fn is_saved(&self) -> bool {
        self.entries.iter().all(|entry| entry.pending.is_none())
    }

    /// 1つが失敗しても、残りは保存する。返すのは最初の失敗。
    pub fn store(&mut self, changes: Changes, now: Instant) -> Result<(), Error> {
        let mut result = Ok(());
        for (index, data) in changes.0 {
            let entry = &mut self.entries[index];
            match entry.store(&data) {
                Ok(()) => entry.pending = None,
                Err(error) => {
                    entry.pending = Some(Pending {
                        since: now,
                        due: now + LONGEST,
                        failed: Some(data),
                    });
                    result = result.and(Err(error));
                }
            }
        }
        result
    }

    fn copy(
        &mut self,
        core: &dyn Core,
        now: Instant,
        is_due: impl Fn(&Pending) -> bool,
    ) -> Changes {
        self.track(core, now);
        let entries = self.entries.iter().enumerate();
        let changes = entries.filter_map(|(index, entry)| {
            let pending = entry.pending.as_ref().filter(|pending| is_due(pending))?;
            let failed = pending.failed.as_deref();
            let data = failed.or_else(|| core.save(entry.id))?;
            Some((index, data.to_vec()))
        });
        Changes(changes.collect())
    }

    fn track(&mut self, core: &dyn Core, now: Instant) {
        for info in core.saves() {
            let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == info.id) else {
                continue;
            };
            if entry.revision != info.revision {
                entry.revision = info.revision;
                let since = entry.pending.as_ref().map_or(now, |pending| pending.since);
                entry.pending = Some(Pending {
                    since,
                    due: (now + QUIET).min(since + LONGEST),
                    failed: None,
                });
            }
        }
    }
}

impl Entry {
    /// 上書きで失われる中身と、新しい中身の両方を、先にバックアップへ残す。
    /// 新しい中身のバックアップだけに失敗したときは、保存してから知らせる。
    fn store(&mut self, data: &[u8]) -> Result<(), Error> {
        let now = Local::now().naive_local();
        let current = match read(&self.path) {
            Ok(current) => current,
            Err(error) => {
                // 上書きはできないので、新しい中身をバックアップにだけ残す。
                let _ = self.back_up_new(data, now);
                return Err(Error::Read(self.path.clone(), error));
            }
        };
        if current.as_deref() == Some(data) {
            return Ok(());
        }
        if let Some(current) = current {
            self.back_up_current(&current, now)
                .map_err(|error| Error::Backup(self.backups.folder().to_owned(), error))?;
        }
        let backed_up = self.back_up_new(data, now);
        let created = self.folder.as_ref().map_or(Ok(()), SaveFolder::create);
        created
            .and_then(|()| write_atomically(&self.path, data))
            .map_err(|error| Error::Write(self.path.clone(), error))?;
        backed_up.map_err(|error| Error::BackupCopy(self.backups.folder().to_owned(), error))
    }

    fn back_up_current(&self, current: &[u8], now: NaiveDateTime) -> io::Result<()> {
        if self.backed_up.as_deref() != Some(current) && !self.backups.contains(current, now) {
            self.backups.add(current, now)?;
        }
        Ok(())
    }

    fn back_up_new(&mut self, data: &[u8], now: NaiveDateTime) -> io::Result<()> {
        // 保存だけに失敗して、やり直すときは、もう残っている。
        if self.backed_up.as_deref() != Some(data) {
            self.backups.add(data, now)?;
            self.backed_up = Some(data.to_vec());
        }
        Ok(())
    }
}

/// ゲームと別にした、セーブのフォルダ。
#[derive(Clone)]
struct SaveFolder {
    /// ゲームの置き場。
    root: PathBuf,
    path: PathBuf,
}

impl SaveFolder {
    /// 置き場 `root` の `games/<機種>/` にあるゲームのセーブは、`saves/<機種>/` に置く。
    /// ほかの所にあるゲームでは `None`。
    fn new(root: &Path, game: &Path) -> Option<Self> {
        // 同じゲームを、ほかの書き方の場所で開いても、同じ答えにする。
        let game = std::path::absolute(game).ok()?;
        let folder = fs::canonicalize(game.parent()?).ok()?;
        let games = fs::canonicalize(root.join(GAMES_FOLDER)).ok()?;
        let inside = folder.strip_prefix(games).ok()?;
        Some(Self {
            root: root.to_owned(),
            path: root.join(SAVES_FOLDER).join(inside),
        })
    }

    /// リンク先の無いフォルダを、まだセーブが無いのと間違えない。最初から始めて、上書きしてしまうため。
    fn check(&self) -> Result<(), Error> {
        let folders = self.path.ancestors();
        let mut folders = folders.take_while(|folder| *folder != self.root);
        match folders.find(|folder| folder.is_symlink() && !folder.is_dir()) {
            Some(folder) => {
                let error = io::Error::from(io::ErrorKind::NotFound);
                Err(Error::Read(folder.to_owned(), error))
            }
            None => Ok(()),
        }
    }

    /// 置き場が残っているときだけ作る。外したディスクの場所に、作り直さないため。
    fn create(&self) -> io::Result<()> {
        if self.root.join(GAMES_FOLDER).is_dir() {
            fs::create_dir_all(&self.path)?;
        }
        Ok(())
    }
}

/// カセットのセーブは `<ゲーム>.sav`。ほかのエミュレーターや吸い出し機と同じ形にする。
///
/// `folder` があれば、その中に置く。前からゲームの隣にあるものは、そのまま使う。
fn save_path(folder: Option<&SaveFolder>, game: &Path, id: &str) -> PathBuf {
    let beside = match id {
        CARTRIDGE_SAVE => game.with_extension("sav"),
        id => game.with_extension(format!("{id}.sav")),
    };
    let apart = folder.and_then(|folder| Some(folder.path.join(beside.file_name()?)));
    match apart {
        Some(apart) if is_there(&apart) || !is_there(&beside) => apart,
        _ => beside,
    }
}

/// 確かめられないときは、あるとみなす。読むときに失敗して、知らせる。
fn is_there(path: &Path) -> bool {
    !matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

/// `ids` のセーブを、最後に保存した時刻。1つも無ければ `None`。`root` は、ゲームの置き場。
pub fn saved_at(root: Option<&Path>, game: &Path, ids: &[&str]) -> Option<SystemTime> {
    let folder = root.and_then(|root| SaveFolder::new(root, game));
    let saves = ids
        .iter()
        .map(|id| fs::metadata(save_path(folder.as_ref(), game, id)));
    saves.filter_map(|save| save.ok()?.modified().ok()).max()
}

/// リンクのときは、リンク先を返す。保存で、リンクを普通のファイルに変えないため。
fn follow_link(path: PathBuf) -> Result<PathBuf, Error> {
    if !path.is_symlink() {
        return Ok(path);
    }
    fs::canonicalize(&path).map_err(|error| Error::Read(path, error))
}

/// ファイルが無いときは `None`。
fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// 途中で止まっても、前の中身か新しい中身のどちらかが残る。
///
/// フォルダは作らない。消えたゲームのフォルダを、セーブの保存で作り直さないため。
pub fn write_atomically(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let written = File::create(&temporary)
        .and_then(|mut file| {
            file.write_all(data)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temporary, path));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_core_api::{Audio, Frame, Input, SaveError, SaveInfo};
    use cartbox_test_support::TestFolder;

    /// 2バイトのセーブを持つ仮のゲーム。
    #[derive(Default)]
    struct Game {
        save: [u8; 2],
        revision: u64,
    }

    impl Game {
        fn write(&mut self, save: [u8; 2]) {
            self.save = save;
            self.revision += 1;
        }
    }

    impl Core for Game {
        fn reset(&mut self) {}

        fn run_frame(&mut self, _: &Input) {}

        fn frame_rate(&self) -> f64 {
            60.0
        }

        fn frame(&self) -> Frame<'_> {
            unimplemented!()
        }

        fn audio(&self) -> Audio<'_> {
            Audio {
                sample_rate: 48_000,
                samples: &[],
            }
        }

        fn saves(&self) -> Vec<SaveInfo> {
            vec![SaveInfo {
                id: CARTRIDGE_SAVE,
                size: 2,
                revision: self.revision,
            }]
        }

        fn save(&self, _: &str) -> Option<&[u8]> {
            Some(&self.save)
        }

        fn load_save(&mut self, _: &str, data: &[u8]) -> Result<(), SaveError> {
            self.save = data.try_into().map_err(|_| SaveError::WrongSize {
                expected: 2,
                actual: data.len(),
            })?;
            Ok(())
        }
    }

    impl Saves {
        fn update(&mut self, core: &Game, now: Instant) -> Result<(), Error> {
            let changes = self.finished(core, now);
            self.store(changes, now)
        }

        fn flush(&mut self, core: &Game, now: Instant) -> Result<(), Error> {
            let changes = self.unsaved(core, now);
            self.store(changes, now)
        }
    }

    struct Files {
        folder: TestFolder,
    }

    impl Files {
        fn new() -> Self {
            Self {
                folder: TestFolder::new(),
            }
        }

        fn save(&self) -> PathBuf {
            self.folder.path().join("ゲーム.sav")
        }

        fn backups(&self) -> PathBuf {
            self.folder.path().join("backups")
        }

        fn open(&self, core: &mut Game) -> Result<Saves, Error> {
            self.open_game(core, None, "ゲーム.gb")
        }

        fn open_game(
            &self,
            core: &mut Game,
            root: Option<&Path>,
            game: &str,
        ) -> Result<Saves, Error> {
            Saves::open(core, root, &self.folder.path().join(game), &self.backups())
        }

        /// 前から残っているバックアップを作る。
        fn add_backup(&self, data: &[u8], time: &str) {
            let time = NaiveDateTime::parse_from_str(time, "%Y-%m-%d %H:%M:%S").unwrap();
            let backups = Backups::new(self.backups().join(CARTRIDGE_SAVE));
            backups.add(data, time).unwrap();
        }

        /// バックアップの中身。古い順。
        fn backed_up(&self) -> Vec<Vec<u8>> {
            let Ok(entries) = fs::read_dir(self.backups().join(CARTRIDGE_SAVE)) else {
                return Vec::new();
            };
            let mut paths: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
            paths.sort();
            paths.iter().map(|path| fs::read(path).unwrap()).collect()
        }
    }

    #[test]
    fn the_last_save_is_the_newest_one() {
        let folder = TestFolder::new();
        let game = folder.path().join("a.cue");
        let ids = ["memcard1", "memcard2"];
        assert_eq!(saved_at(None, &game, &ids), None);
        let now = SystemTime::now();
        // 知らないIDのファイルは、数えない。
        for (name, ago) in [("memcard1", 10), ("memcard2", 20), ("2", 5)] {
            let file = File::create(save_path(None, &game, name)).unwrap();
            file.set_modified(now - Duration::from_secs(ago)).unwrap();
        }
        assert_eq!(
            saved_at(None, &game, &ids),
            Some(now - Duration::from_secs(10))
        );
    }

    #[test]
    fn saves_after_the_game_stops_writing() {
        let files = Files::new();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);

        saves.update(&core, at(0)).unwrap();
        core.write([1, 0]);
        saves.update(&core, at(100)).unwrap();
        core.write([1, 2]);
        saves.update(&core, at(900)).unwrap();
        saves.update(&core, at(1_800)).unwrap();
        assert!(!files.save().exists());
        saves.update(&core, at(1_900)).unwrap();
        assert_eq!(fs::read(files.save()).unwrap(), [1, 2]);
        assert_eq!(files.backed_up(), [[1, 2]]);
        assert!(!files.save().with_extension("sav.tmp").exists());
    }

    #[test]
    fn saves_even_if_the_game_never_stops_writing() {
        let files = Files::new();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        let start = Instant::now();
        for tenths in 0..=100 {
            assert!(!files.save().exists());
            core.write([tenths, 0]);
            let now = start + Duration::from_millis(100) * u32::from(tenths);
            saves.update(&core, now).unwrap();
        }
        assert_eq!(fs::read(files.save()).unwrap(), [100, 0]);
    }

    #[test]
    fn saves_what_the_game_writes_while_storing() {
        let files = Files::new();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        let start = Instant::now();
        core.write([1, 1]);
        let changes = saves.unsaved(&core, start);
        core.write([2, 2]);
        saves.store(changes, start).unwrap();
        assert_eq!(fs::read(files.save()).unwrap(), [1, 1]);

        saves
            .update(&core, start + Duration::from_millis(100))
            .unwrap();
        assert!(!saves.is_saved());
        saves.update(&core, start + Duration::from_secs(2)).unwrap();
        assert!(saves.is_saved());
        assert_eq!(fs::read(files.save()).unwrap(), [2, 2]);
    }

    #[test]
    fn flush_saves_at_once() {
        let files = Files::new();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        saves.flush(&core, Instant::now()).unwrap();
        assert!(!files.save().exists());
        core.write([1, 2]);
        saves.flush(&core, Instant::now()).unwrap();
        assert_eq!(fs::read(files.save()).unwrap(), [1, 2]);
    }

    #[test]
    fn keeps_the_save_that_was_there_before() {
        let files = Files::new();
        fs::write(files.save(), [9, 9]).unwrap();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        assert_eq!(core.save, [9, 9]);
        for value in 1..=2 {
            core.write([value; 2]);
            saves.flush(&core, Instant::now()).unwrap();
        }
        assert_eq!(files.backed_up(), [[9, 9], [1, 1], [2, 2]]);

        // 次に開いたときは、もう残っているので、増やさない。
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        core.write([3, 3]);
        saves.flush(&core, Instant::now()).unwrap();
        assert_eq!(files.backed_up().len(), 4);
    }

    #[test]
    fn keeps_a_save_replaced_by_another_program() {
        let files = Files::new();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        core.write([1, 1]);
        saves.flush(&core, Instant::now()).unwrap();
        fs::write(files.save(), [7, 7]).unwrap();
        core.write([2, 2]);
        saves.flush(&core, Instant::now()).unwrap();
        assert_eq!(fs::read(files.save()).unwrap(), [2, 2]);
        assert!(files.backed_up().contains(&vec![7, 7]));
    }

    #[test]
    fn keeps_an_old_save_when_there_are_many_backups() {
        let files = Files::new();
        for day in 0..40 {
            let (month, day) = (day / 20 + 1, day % 20 + 1);
            files.add_backup(&[0, 0], &format!("1970-{month:02}-{day:02} 23:59:59"));
        }
        fs::write(files.save(), [9, 9]).unwrap();
        let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(5 * 86_400 + 43_200);
        let file = File::options().write(true).open(files.save()).unwrap();
        file.set_modified(modified).unwrap();
        drop(file);

        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        core.write([1, 1]);
        saves.flush(&core, Instant::now()).unwrap();
        assert!(files.backed_up().ends_with(&[vec![9, 9], vec![1, 1]]));
    }

    #[test]
    fn keeps_a_save_whose_old_backup_is_about_to_be_removed() {
        let files = Files::new();
        for value in 0..=30 {
            files.add_backup(&[value; 2], &format!("2026-01-01 12:00:{value:02}"));
        }
        // 次に足すと、残す数からはみ出す。
        fs::write(files.save(), [1, 1]).unwrap();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        core.write([99, 99]);
        saves.flush(&core, Instant::now()).unwrap();
        assert!(files.backed_up().ends_with(&[vec![1, 1], vec![99, 99]]));
    }

    #[test]
    fn keeps_both_saves_when_there_are_backups_from_the_future() {
        let files = Files::new();
        files.add_backup(&[0, 0], "2000-01-01 12:00:00");
        for second in 0..40 {
            files.add_backup(&[0, 0], &format!("9999-01-01 12:00:{second:02}"));
        }
        fs::write(files.save(), [9, 9]).unwrap();
        // 書き込みだけが失敗し、やり直す。
        let temporary = files.save().with_extension("sav.tmp");
        fs::create_dir(&temporary).unwrap();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        core.write([1, 1]);
        for _ in 0..3 {
            saves.flush(&core, Instant::now()).unwrap_err();
        }
        fs::remove_dir(temporary).unwrap();
        saves.flush(&core, Instant::now()).unwrap();
        assert_eq!(fs::read(files.save()).unwrap(), [1, 1]);
        let mut backed_up = files.backed_up();
        backed_up.retain(|data| *data != [0, 0]);
        assert_eq!(backed_up, [[9, 9], [1, 1]]);
    }

    #[test]
    fn retrying_a_failed_write_does_not_add_backups() {
        let files = Files::new();
        fs::write(files.save(), [9, 9]).unwrap();
        // 書きかけのファイルと同じ名前のフォルダがあり、書き込みだけが失敗する。
        let temporary = files.save().with_extension("sav.tmp");
        fs::create_dir(&temporary).unwrap();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        core.write([1, 1]);
        for _ in 0..3 {
            let result = saves.flush(&core, Instant::now());
            assert!(matches!(result, Err(Error::Write(..))));
            assert!(!saves.is_saved());
        }
        assert_eq!(files.backed_up(), [[9, 9], [1, 1]]);

        fs::remove_dir(temporary).unwrap();
        saves.flush(&core, Instant::now()).unwrap();
        assert!(saves.is_saved());
        assert_eq!(fs::read(files.save()).unwrap(), [1, 1]);
        assert_eq!(files.backed_up(), [[9, 9], [1, 1]]);
    }

    #[test]
    fn retrying_does_not_add_backups_when_only_the_clock_moves() {
        let files = Files::new();
        // 書きかけのファイルと同じ名前のフォルダがあり、書き込みだけが失敗する。
        let temporary = files.save().with_extension("sav.tmp");
        fs::create_dir(&temporary).unwrap();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        core.write([1, 0]);
        for time in 1..=3 {
            // 2バイト目を時計とみなす。進んでも、書き込みには数えない。
            core.save[1] = time;
            saves.flush(&core, Instant::now()).unwrap_err();
        }
        assert_eq!(files.backed_up(), [[1, 1]]);

        // 新しい書き込みがあれば、新しい中身を使う。
        core.write([2, 4]);
        saves.flush(&core, Instant::now()).unwrap_err();
        fs::remove_dir(temporary).unwrap();
        saves.flush(&core, Instant::now()).unwrap();
        assert!(saves.is_saved());
        assert_eq!(fs::read(files.save()).unwrap(), [2, 4]);
        assert_eq!(files.backed_up(), [[1, 1], [2, 4]]);
    }

    #[test]
    fn backs_up_the_new_save_when_the_old_one_cannot_be_read() {
        let files = Files::new();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        // 同じ名前のフォルダは、ファイルとして読めない。
        fs::create_dir(files.save()).unwrap();
        core.write([1, 1]);
        for _ in 0..3 {
            let result = saves.flush(&core, Instant::now());
            assert!(matches!(result, Err(Error::Read(..))));
        }
        assert_eq!(files.backed_up(), [[1, 1]]);
    }

    #[test]
    fn a_failed_write_leaves_no_temporary_file() {
        let folder = TestFolder::new();
        let path = folder.path().join("a.sav");
        // フォルダには、ファイルを上書きできない。
        fs::create_dir(&path).unwrap();
        assert!(write_atomically(&path, &[1]).is_err());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn missing_folders_are_not_created() {
        let folder = TestFolder::new();
        let inner = folder.path().join("無い");
        assert!(write_atomically(&inner.join("a.sav"), &[1]).is_err());
        assert!(!inner.exists());
    }

    #[cfg(unix)]
    #[test]
    fn writes_through_a_link() {
        let files = Files::new();
        let target = files.folder.path().join("別の場所.sav");
        fs::write(&target, [9, 9]).unwrap();
        std::os::unix::fs::symlink(&target, files.save()).unwrap();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        assert_eq!(core.save, [9, 9]);
        core.write([1, 1]);
        saves.flush(&core, Instant::now()).unwrap();
        assert!(files.save().is_symlink());
        assert_eq!(fs::read(target).unwrap(), [1, 1]);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_link_to_nowhere() {
        let files = Files::new();
        let target = files.folder.path().join("無い.sav");
        std::os::unix::fs::symlink(target, files.save()).unwrap();
        let result = files.open(&mut Game::default());
        assert!(matches!(result, Err(Error::Read(..))));
        assert!(files.save().is_symlink());
    }

    #[test]
    fn refuses_a_save_that_does_not_fit() {
        let files = Files::new();
        fs::write(files.save(), [1, 2, 3]).unwrap();
        let result = files.open(&mut Game::default());
        assert!(matches!(result, Err(Error::Load(..))));
        assert_eq!(fs::read(files.save()).unwrap(), [1, 2, 3]);
    }

    #[test]
    fn does_not_overwrite_without_a_backup_and_tries_again() {
        let files = Files::new();
        fs::write(files.save(), [9, 9]).unwrap();
        // 置き場と同じ名前のファイルがあり、フォルダを作れない。
        fs::write(files.backups(), []).unwrap();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        core.write([1, 1]);
        let start = Instant::now();
        assert!(matches!(saves.flush(&core, start), Err(Error::Backup(..))));
        assert_eq!(fs::read(files.save()).unwrap(), [9, 9]);

        fs::remove_file(files.backups()).unwrap();
        saves.update(&core, start + LONGEST / 2).unwrap();
        assert_eq!(fs::read(files.save()).unwrap(), [9, 9]);
        saves.update(&core, start + LONGEST).unwrap();
        assert_eq!(fs::read(files.save()).unwrap(), [1, 1]);
        assert_eq!(files.backed_up(), [[9, 9], [1, 1]]);
    }

    #[test]
    fn saves_without_a_backup_when_nothing_would_be_lost() {
        let files = Files::new();
        // 置き場と同じ名前のファイルがあり、フォルダを作れない。
        fs::write(files.backups(), []).unwrap();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        core.write([1, 1]);
        let result = saves.flush(&core, Instant::now());
        assert!(matches!(result, Err(Error::BackupCopy(..))));
        assert_eq!(fs::read(files.save()).unwrap(), [1, 1]);
        saves.flush(&core, Instant::now()).unwrap();
        assert!(saves.is_saved());

        // 次の上書きでは、バックアップの無い [1, 1] が失われる。
        core.write([2, 2]);
        let result = saves.flush(&core, Instant::now());
        assert!(matches!(result, Err(Error::Backup(..))));
        assert_eq!(fs::read(files.save()).unwrap(), [1, 1]);

        fs::remove_file(files.backups()).unwrap();
        saves.flush(&core, Instant::now()).unwrap();
        assert_eq!(fs::read(files.save()).unwrap(), [2, 2]);
        assert_eq!(files.backed_up(), [[1, 1], [2, 2]]);
    }

    /// 置き場の `games` の中にあるゲームは、`saves` の同じ所に保存する。
    #[test]
    fn games_and_saves_are_kept_apart() {
        let files = Files::new();
        let root = files.folder.path();
        fs::create_dir_all(root.join("games/GB")).unwrap();
        let place = root.join("saves/GB/a.sav");
        let play = |game: &str, save| {
            let mut core = Game::default();
            let mut saves = files.open_game(&mut core, Some(root), game).unwrap();
            let before = core.save;
            core.write(save);
            saves.flush(&core, Instant::now()).unwrap();
            before
        };
        // 遊んだだけでは、フォルダを作らない。
        files
            .open_game(&mut Game::default(), Some(root), "games/GB/a.gb")
            .unwrap();
        assert!(!root.join("saves").exists());
        assert_eq!(play("games/GB/a.gb", [1, 1]), [0, 0]);
        assert_eq!(fs::read(&place).unwrap(), [1, 1]);
        // ほかの書き方の場所で開いても、同じセーブになる。
        assert_eq!(play("games/../games/GB/a.gb", [2, 2]), [1, 1]);
        assert_eq!(fs::read(&place).unwrap(), [2, 2]);
        let modified = fs::metadata(&place).unwrap().modified().unwrap();
        let game = root.join("games/GB/a.gb");
        assert_eq!(
            saved_at(Some(root), &game, &[CARTRIDGE_SAVE]),
            Some(modified)
        );
        assert_eq!(saved_at(None, &game, &[CARTRIDGE_SAVE]), None);
        // 中のフォルダの名前が `saves` でも、同じ形で分ける。
        fs::create_dir_all(root.join("games/中/saves")).unwrap();
        play("games/中/saves/c.gb", [4, 4]);
        assert_eq!(fs::read(root.join("saves/中/saves/c.sav")).unwrap(), [4, 4]);
        // `games` の外にあるゲームは、隣に保存する。
        play("b.gb", [3, 3]);
        assert_eq!(fs::read(root.join("b.sav")).unwrap(), [3, 3]);
    }

    #[test]
    fn saves_beside_the_game_are_still_used() {
        let files = Files::new();
        let root = files.folder.path();
        fs::create_dir_all(root.join("games/GB")).unwrap();
        let beside = root.join("games/GB/a.sav");
        fs::write(&beside, [1, 1]).unwrap();
        let open = |core: &mut Game| files.open_game(core, Some(root), "games/GB/a.gb").unwrap();
        let mut core = Game::default();
        let mut saves = open(&mut core);
        assert_eq!(core.save, [1, 1]);
        core.write([2, 2]);
        saves.flush(&core, Instant::now()).unwrap();
        assert_eq!(fs::read(&beside).unwrap(), [2, 2]);
        assert!(!root.join("saves").exists());
        // 両方にあれば、`saves` のほうを使う。
        fs::create_dir_all(root.join("saves/GB")).unwrap();
        fs::write(root.join("saves/GB/a.sav"), [3, 3]).unwrap();
        open(&mut core);
        assert_eq!(core.save, [3, 3]);
    }

    #[cfg(unix)]
    #[test]
    fn a_broken_link_to_the_saves_is_told() {
        use std::os::unix::fs::symlink;

        let files = Files::new();
        let root = files.folder.path();
        fs::create_dir_all(root.join("games/GB")).unwrap();
        symlink(root.join("外したディスク"), root.join("saves")).unwrap();
        let open = || files.open_game(&mut Game::default(), Some(root), "games/GB/a.gb");
        assert!(matches!(open(), Err(Error::Read(path, _)) if path == root.join("saves")));
        fs::create_dir(root.join("外したディスク")).unwrap();
        assert!(open().is_ok());
    }

    /// 遊んでいる間に外したディスクの場所に、フォルダを作らない。
    #[test]
    fn a_missing_root_is_not_made_again() {
        let files = Files::new();
        let root = files.folder.path().join("置き場");
        fs::create_dir_all(root.join("games")).unwrap();
        let mut core = Game::default();
        let mut saves = files
            .open_game(&mut core, Some(&root), "置き場/games/a.gb")
            .unwrap();
        fs::remove_dir_all(&root).unwrap();
        core.write([1, 1]);
        // ディスクをつなぐ場所のフォルダだけが、空で残ることもある。
        for is_left in [false, true] {
            if is_left {
                fs::create_dir(&root).unwrap();
            }
            let result = saves.flush(&core, Instant::now());
            assert!(matches!(result, Err(Error::Write(..))));
            assert!(!root.join("saves").exists() && !saves.is_saved());
            assert_eq!(root.exists(), is_left);
        }
        // つなぎ直すと、保存できる。
        fs::create_dir(root.join("games")).unwrap();
        saves.flush(&core, Instant::now()).unwrap();
        assert_eq!(fs::read(root.join("saves/a.sav")).unwrap(), [1, 1]);
    }

    #[test]
    fn names_follow_the_game() {
        let game = Path::new("a/ゲーム v1.1.gb");
        assert_eq!(
            save_path(None, game, CARTRIDGE_SAVE),
            Path::new("a/ゲーム v1.1.sav")
        );
        assert_eq!(
            save_path(None, game, "memcard1"),
            Path::new("a/ゲーム v1.1.memcard1.sav")
        );
        let folder = |data| backup_folder(Path::new("root"), "gb", game, data);
        assert_eq!(
            folder(b"123456789"),
            Path::new("root/gb/ゲーム v1.1 [cbf43926]")
        );
        assert_ne!(folder(b"1"), folder(b"2"));
    }
}
