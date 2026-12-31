//! 遊んでいるゲームのセーブを、ファイルに保存する。

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use cartbox_core_api::{CARTRIDGE_SAVE, Core};
use chrono::{Local, NaiveDateTime};

use crate::Error;
use crate::backups::{BackupPlace, Backups, Failure};

/// ゲームの書き込みが、これだけ止まったら保存する。書いている途中の状態を残さないため。
const QUIET: Duration = Duration::from_secs(1);
/// 書き込みが止まらなくても、最初の書き込みからこれだけたてば保存する。
/// 保存に失敗したときも、新しい書き込みが無ければ、これだけ待ってやり直す。
const LONGEST: Duration = Duration::from_secs(10);

/// ゲームとセーブを分けて置いてあるときの、ゲームのフォルダの名前。
pub const GAMES_FOLDER: &str = "games";
/// ゲームとセーブを分けて置いてあるときの、セーブのフォルダの名前。
pub const SAVES_FOLDER: &str = "saves";

/// セーブとバックアップの置き場。
#[derive(Debug, Clone)]
pub struct Places {
    /// 全機種のセーブのフォルダ。
    pub saves: PathBuf,
    pub backups: BackupPlace,
    /// 前に選んでいたゲームの置き場。新しいものが先。
    pub earlier_roots: Vec<PathBuf>,
}

/// ゲーム1本の場所。セーブは、機種と、ゲームの置き場の中の場所と名前で見分ける。
///
/// 置き場ごとほかのディスクに移しても、吸い出し直しても、続きから遊べる。
#[derive(Debug, Clone, Copy)]
pub struct GamePlace<'a> {
    /// 機種のID。
    pub system: &'a str,
    /// ゲームの置き場。
    pub root: Option<&'a Path>,
    pub file: &'a Path,
}

/// ゲームのセーブの場所。
struct OwnSave {
    path: PathBuf,
    /// 前の置き場で遊んだセーブ。まだ `path` には無い。
    earlier: Option<PathBuf>,
}

impl OwnSave {
    fn at(path: PathBuf) -> Self {
        Self {
            path,
            earlier: None,
        }
    }

    /// 前の置き場で遊んだセーブを、いまの場所に移し、使う場所を返す。
    ///
    /// 移しておくと、このあと置き場ごとほかのディスクに移しても、続きから遊べる。
    /// 写すだけだと、前の置き場に戻したときに、古いほうを読んでしまう。
    fn settle(self) -> PathBuf {
        let Some(earlier) = self.earlier else {
            return self.path;
        };
        // リンクは、移すと、つながらなくなることがある。
        let is_moved = !earlier.is_symlink()
            && create_parent(&self.path)
                .and_then(|()| fs::rename(&earlier, &self.path))
                .is_ok();
        if is_moved { self.path } else { earlier }
    }
}

impl GamePlace<'_> {
    /// バックアップの置き場の中の、このゲームのフォルダ。
    /// `number` は、同じ名前のゲームと見分けるための、中身の番号（[`content_number`]）。
    pub fn backup_folder(&self, number: u32) -> PathBuf {
        Path::new(self.system).join(self.numbered_name(number))
    }

    /// `top` の中の、このゲームだけのフォルダ。ゲームは、セーブと同じように見分ける。
    ///
    /// 最初のものを使う。続きは、前の置き場や、置き場を選ぶ前に使っていたかもしれないもの。
    pub fn folders_in(&self, top: &Path, earlier_roots: &[PathBuf]) -> Vec<PathBuf> {
        let top = top.join(self.system);
        let stem = self.file.file_stem().unwrap_or_default();
        let folder = |root: &Path| Some(top.join(self.inside_root(root)?).join(stem));
        let earlier = earlier_roots.iter().map(PathBuf::as_path);
        let earlier = earlier.filter(|root| self.may_be_in(root) && !self.is_anothers(root));
        let mut folders: Vec<_> = self
            .root
            .into_iter()
            .chain(earlier)
            .filter_map(folder)
            .collect();
        folders.push(top.join(self.apart_name()));
        let mut seen = BTreeSet::new();
        folders.retain(|folder| seen.insert(folder.clone()));
        folders
    }

    /// `ゲーム [cbf43926]` の形の名前。
    fn numbered_name(&self, number: u32) -> String {
        let stem = self.file.file_stem().unwrap_or_default();
        format!("{} [{number:08x}]", stem.to_string_lossy())
    }

    /// このゲームのセーブ。まだ無ければ、作る場所。
    ///
    /// 置き場を、いまのものの上や中のフォルダに変えても続くよう、前の置き場で遊んだセーブを探す。
    fn own_save(&self, places: &Places, id: &str) -> Result<OwnSave, Error> {
        let own = self.root.and_then(|root| self.save_in(root, places, id));
        // リンク先の無いリンクも、あるとみなす。
        let exists = |path: &Path| path.symlink_metadata().is_ok();
        if let Some(own) = own.as_ref().filter(|own| exists(own)) {
            return Ok(OwnSave::at(own.clone()));
        }
        if let Some(own) = &own {
            refuse_broken_links(&places.saves, own)?;
        }
        let roots = places.earlier_roots.iter();
        for root in roots.filter(|root| self.may_be_in(root)) {
            let Some(path) = self.save_in(root, places, id) else {
                continue;
            };
            refuse_broken_links(&places.saves, &path)?;
            if exists(&path) && !self.is_anothers(root) {
                return Ok(match own {
                    Some(own) => OwnSave {
                        path: own,
                        earlier: Some(path),
                    },
                    None => OwnSave::at(path),
                });
            }
        }
        Ok(OwnSave::at(
            own.unwrap_or_else(|| self.apart_save(places, id)),
        ))
    }

    /// 置き場が `root` だったときのセーブを、いまの置き場では、同じ名前の別のゲームが使うか。
    fn is_anothers(&self, root: &Path) -> bool {
        let (Some(now), Some(inside)) = (self.root, self.inside_root(root)) else {
            return false;
        };
        let own = self.folder();
        let folders = [now.join(GAMES_FOLDER).join(&inside), now.join(&inside)];
        folders.iter().any(|folder| {
            let is_same = |path: PathBuf| {
                path.file_stem() == self.file.file_stem()
                    && path.extension().is_some_and(|extension| extension != "sav")
            };
            let mut entries = fs::read_dir(folder).into_iter().flatten().flatten();
            fs::canonicalize(folder).ok() != own && entries.any(|entry| is_same(entry.path()))
        })
    }

    /// 前の置き場 `root` の中にありそうか。もう使っていない遅いディスクを調べないよう、書いてある場所だけで決める。
    fn may_be_in(&self, root: &Path) -> bool {
        let is_inside = |path: Option<PathBuf>| path.is_some_and(|path| path.starts_with(root));
        is_inside(std::path::absolute(self.file).ok()) || is_inside(self.folder())
    }

    /// 置き場 `root` の中の、ゲームのあるフォルダの場所。外にあれば `None`。
    ///
    /// `games` の中と外は、同じ場所とみなす。ゲームを `games` に移しても、続きから遊べる。
    fn inside_root(&self, root: &Path) -> Option<PathBuf> {
        self.inside(&root.join(GAMES_FOLDER))
            .or_else(|| self.inside(root))
    }

    /// 置き場が `root` のときのセーブ。外にあれば `None`。
    fn save_in(&self, root: &Path, places: &Places, id: &str) -> Option<PathBuf> {
        let folder = places.saves.join(self.system).join(self.inside_root(root)?);
        Some(folder.join(self.save_name(id)))
    }

    /// 置き場の外にあるときの名前。同じ名前のゲームとは、ファイルの場所の番号で分ける。
    fn apart_name(&self) -> String {
        let folder = self.folder().unwrap_or_default();
        let path = folder.join(self.file.file_name().unwrap_or_default());
        self.numbered_name(content_number(path.as_os_str().as_encoded_bytes()))
    }

    /// 置き場の外にあるときのセーブ。
    fn apart_save(&self, places: &Places, id: &str) -> PathBuf {
        let name = format!("{}.{}", self.apart_name(), extension(id));
        places.saves.join(self.system).join(name)
    }

    /// まだ [`GamePlace::own_save`] が無いときに、セーブを探す場所。先にあるものを優先する。
    ///
    /// 置き場を選ぶ前に遊んでいれば、そのセーブ。
    /// ゲームの置き場の `games/<機種>/` にあるゲームでは、`saves/<機種>/` を先に見る。
    /// どこにあるゲームでも、ゲームの隣を見る。
    fn earlier_saves(&self, places: &Places, id: &str) -> Vec<PathBuf> {
        let dumped = self.inside_games().zip(self.root).map(|(inside, root)| {
            let folder = root.join(SAVES_FOLDER).join(inside);
            folder.join(self.save_name(id))
        });
        let beside = self.file.with_extension(extension(id));
        let paths = [Some(self.apart_save(places, id)), dumped, Some(beside)];
        paths.into_iter().flatten().collect()
    }

    /// `ids` のセーブを、最後に保存した時刻。1つも無ければ `None`。
    pub fn saved_at(&self, places: &Places, ids: &[&str]) -> Option<SystemTime> {
        let time = |path: PathBuf| fs::metadata(path).ok()?.modified().ok();
        let times = ids.iter().filter_map(|id| {
            let own = self.own_save(places, id).ok()?;
            let own = time(own.earlier.unwrap_or(own.path));
            own.or_else(|| self.earlier_saves(places, id).into_iter().find_map(time))
        });
        times.max()
    }

    fn save_name(&self, id: &str) -> PathBuf {
        let name = Path::new(self.file.file_name().unwrap_or_default());
        name.with_extension(extension(id))
    }

    /// ゲームとセーブを分けて置いてあるときの、ゲームのフォルダの中の場所。
    fn inside_games(&self) -> Option<PathBuf> {
        self.inside(&self.root?.join(GAMES_FOLDER))
    }

    /// ゲームのあるフォルダの、`top` の中の場所。外にあれば `None`。
    fn inside(&self, top: &Path) -> Option<PathBuf> {
        let folder = self.folder()?;
        let inside = folder.strip_prefix(fs::canonicalize(top).ok()?).ok()?;
        Some(inside.to_owned())
    }

    /// ゲームのあるフォルダ。同じゲームを、ほかの書き方の場所で開いても、同じ答えにする。
    fn folder(&self) -> Option<PathBuf> {
        let file = std::path::absolute(self.file).ok()?;
        fs::canonicalize(file.parent()?).ok()
    }
}

/// 中身で見分けるための番号。
pub fn content_number(data: &[u8]) -> u32 {
    crc32fast::hash(data)
}

/// セーブのファイルの拡張子。カセットのセーブは、ほかのエミュレーターや吸い出し機と同じ `sav` にする。
fn extension(id: &str) -> String {
    match id {
        CARTRIDGE_SAVE => "sav".to_owned(),
        id => format!("{id}.sav"),
    }
}

/// 遊んでいるゲームの、すべてのセーブ。
pub struct Saves {
    entries: Vec<Entry>,
}

struct Entry {
    id: &'static str,
    path: PathBuf,
    backups: Backups,
    /// 起動中にバックアップへ残した、最後の中身。
    /// 選んだ場所に写し終わると、手元には残らないので、ここで覚えておく。
    backed_up: Option<Vec<u8>>,
    /// バックアップにもあると分かっている、上書きされる中身。
    replaced: Option<Vec<u8>>,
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

impl Saves {
    /// ゲームのセーブを読み込む。無ければ、最初から始める。
    /// `backups` は、バックアップの置き場の中の、ゲームのフォルダ（[`GamePlace::backup_folder`]）。
    ///
    /// 置き場にまだ無く、ゲームの隣などにあれば、写してから使う。元のファイルは変えない。
    /// 使えないセーブがあるときは失敗する。そのまま遊ぶと、続きから始められないことに気づけないため。
    pub fn open(
        core: &mut dyn Core,
        places: &Places,
        game: GamePlace<'_>,
        backups: &Path,
    ) -> Result<Self, Error> {
        let mut entries = Vec::new();
        for info in core.saves() {
            let own = game.own_save(places, info.id)?.settle();
            refuse_broken_links(&places.saves, &own)?;
            let path = follow_link(own)?;
            let load = |core: &mut dyn Core, path: &Path, data: &[u8]| {
                let loaded = core.load_save(info.id, data);
                loaded.map_err(|error| Error::Load(path.to_owned(), error))
            };
            if let Some(data) = read_save(&path)? {
                load(core, &path, &data)?;
            } else if let Some((from, data)) = earlier_save(game, places, info.id)? {
                load(core, &from, &data)?;
                copy_in(&from, &path, &data).map_err(|error| Error::Write(path.clone(), error))?;
            }
            entries.push(Entry {
                id: info.id,
                path,
                backups: Backups::new(places.backups.clone(), backups.join(info.id)),
                backed_up: None,
                replaced: None,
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
            self.back_up_current(current, now)
                .map_err(|(folder, error)| Error::Backup(folder, error))?;
        }
        let backed_up = self.back_up_new(data, now);
        write_with_folder(&self.path, data)
            .map_err(|error| Error::Write(self.path.clone(), error))?;
        backed_up.map_err(|(folder, error)| Error::BackupCopy(folder, error))
    }

    fn back_up_current(&mut self, current: Vec<u8>, now: NaiveDateTime) -> Result<(), Failure> {
        let known = [&self.backed_up, &self.replaced];
        let is_known = known.iter().any(|data| data.as_ref() == Some(&current));
        if !is_known && !self.backups.contains(&current, now) {
            self.backups.add(&current, now)?;
        }
        self.replaced = Some(current);
        Ok(())
    }

    fn back_up_new(&mut self, data: &[u8], now: NaiveDateTime) -> Result<(), Failure> {
        // 保存だけに失敗して、やり直すときは、もう残っている。
        if self.backed_up.as_deref() != Some(data) {
            self.backups.add(data, now)?;
            self.backed_up = Some(data.to_vec());
        }
        Ok(())
    }
}

/// ほかの場所の `from` にあったセーブを、置き場の `path` に写す。最後に保存した時刻も引き継ぐ。
fn copy_in(from: &Path, path: &Path, data: &[u8]) -> io::Result<()> {
    write_with_folder(path, data)?;
    // 時刻は、棚に出すだけなので、引き継げなくてもよい。
    if let Ok(time) = fs::metadata(from).and_then(|file| file.modified())
        && let Ok(file) = File::options().write(true).open(path)
    {
        let _ = file.set_modified(time);
    }
    Ok(())
}

/// 写して使うセーブの、場所と中身。吸い出したセーブや、ほかのエミュレーターのセーブなど。
fn earlier_save(
    game: GamePlace<'_>,
    places: &Places,
    id: &str,
) -> Result<Option<(PathBuf, Vec<u8>)>, Error> {
    for path in game.earlier_saves(places, id) {
        if let Some(root) = game.root {
            refuse_broken_links(&root.join(SAVES_FOLDER), &path)?;
        }
        let path = follow_link(path)?;
        if let Some(data) = read_save(&path)? {
            return Ok(Some((path, data)));
        }
    }
    Ok(None)
}

/// `top` から、その中の `path` までのフォルダに、リンク先の無いリンクがあれば失敗する。
/// セーブが無いのと間違えると、最初から始まり、続きに気づけないため。
fn refuse_broken_links(top: &Path, path: &Path) -> Result<(), Error> {
    let folders = path.ancestors().skip(1);
    let mut folders = folders.take_while(|folder| folder.starts_with(top));
    match folders.find(|folder| folder.is_symlink() && !folder.exists()) {
        Some(link) => {
            let error = io::Error::from(io::ErrorKind::NotFound);
            Err(Error::Read(link.to_owned(), error))
        }
        None => Ok(()),
    }
}

/// リンクのときは、リンク先を返す。保存で、リンクを普通のファイルに変えないため。
fn follow_link(path: PathBuf) -> Result<PathBuf, Error> {
    if !path.is_symlink() {
        return Ok(path);
    }
    fs::canonicalize(&path).map_err(|error| Error::Read(path, error))
}

fn read_save(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    read(path).map_err(|error| Error::Read(path.to_owned(), error))
}

/// ファイルが無いときは `None`。
fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// 置き場のフォルダが無ければ、作ってから [`write_atomically`] で書く。
pub fn write_with_folder(path: &Path, data: &[u8]) -> io::Result<()> {
    create_parent(path)?;
    write_atomically(path, data)
}

fn create_parent(path: &Path) -> io::Result<()> {
    path.parent().map_or(Ok(()), fs::create_dir_all)
}

/// 途中で止まっても、前の中身か新しい中身のどちらかが残る。
///
/// フォルダは作らない。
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

    /// ゲームの中身の番号。
    const NUMBER: u32 = 0xCBF4_3926;

    fn place<'a>(root: Option<&'a Path>, file: &'a Path) -> GamePlace<'a> {
        GamePlace {
            system: "gb",
            root,
            file,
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

        fn path(&self, name: &str) -> PathBuf {
            self.folder.path().join(name)
        }

        fn save(&self) -> PathBuf {
            self.path("data/saves/gb/ゲーム.sav")
        }

        /// 前から残っているセーブを作る。
        fn put_save(&self, data: &[u8]) {
            self.make_save_folder();
            fs::write(self.save(), data).unwrap();
        }

        fn make_save_folder(&self) {
            fs::create_dir_all(self.save().parent().unwrap()).unwrap();
        }

        fn backups(&self) -> PathBuf {
            self.path("data/backups/gb/ゲーム [cbf43926]/cartridge")
        }

        fn places(&self) -> Places {
            Places {
                saves: self.path("data/saves"),
                backups: BackupPlace::new(self.path("data/backups"), None),
                earlier_roots: Vec::new(),
            }
        }

        fn open(&self, core: &mut Game) -> Result<Saves, Error> {
            self.open_game(core, "", "ゲーム.gb")
        }

        /// `root` は、ゲームの置き場。
        fn open_game(&self, core: &mut Game, root: &str, file: &str) -> Result<Saves, Error> {
            let (root, file) = (self.path(root), self.path(file));
            let game = place(Some(&root), &file);
            Saves::open(core, &self.places(), game, &game.backup_folder(NUMBER))
        }

        /// 選んだ場所「外付け」にも、バックアップを写す置き場。
        fn places_with_chosen(&self) -> Places {
            let chosen = Some(self.path("外付け"));
            Places {
                backups: BackupPlace::new(self.path("data/backups"), chosen),
                ..self.places()
            }
        }

        /// 遊び始めて、`save` を書いて保存する。
        fn play(&self, places: &Places, save: [u8; 2]) {
            let (root, file) = (self.path(""), self.path("ゲーム.gb"));
            let game = place(Some(&root), &file);
            let mut core = Game::default();
            let backups = game.backup_folder(NUMBER);
            let mut saves = Saves::open(&mut core, places, game, &backups).unwrap();
            core.write(save);
            saves.flush(&core, Instant::now()).unwrap();
        }

        /// 選んだ場所に写したバックアップの中身。古い順。
        fn sent(&self) -> Vec<Vec<u8>> {
            let folder = "外付け/cartbox-backups/gb/ゲーム [cbf43926]/cartridge";
            Self::contents(&self.path(folder))
        }

        /// 前から残っているバックアップを作る。
        fn add_backup(&self, data: &[u8], time: &str) {
            let time = NaiveDateTime::parse_from_str(time, "%Y-%m-%d %H:%M:%S").unwrap();
            let inside = PathBuf::from("gb/ゲーム [cbf43926]/cartridge");
            let backups = Backups::new(self.places().backups, inside);
            backups.add(data, time).unwrap();
        }

        /// バックアップの中身。古い順。
        fn backed_up(&self) -> Vec<Vec<u8>> {
            Self::contents(&self.backups())
        }

        fn contents(folder: &Path) -> Vec<Vec<u8>> {
            let Ok(entries) = fs::read_dir(folder) else {
                return Vec::new();
            };
            let mut paths: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
            paths.sort();
            paths.iter().map(|path| fs::read(path).unwrap()).collect()
        }
    }

    #[test]
    fn the_last_save_is_the_newest_one() {
        let files = Files::new();
        let saves = files.path("data");
        fs::create_dir_all(saves.join("ps1")).unwrap();
        let (root, file) = (files.path(""), files.path("a.cue"));
        let game = GamePlace {
            system: "ps1",
            ..place(Some(&root), &file)
        };
        let places = Places {
            saves: saves.clone(),
            ..files.places()
        };
        let last = || game.saved_at(&places, &["memcard1", "memcard2"]);
        assert_eq!(last(), None);
        let now = SystemTime::now();
        let put = |path: PathBuf, ago| {
            let file = File::create(path).unwrap();
            file.set_modified(now - Duration::from_secs(ago)).unwrap();
        };
        // 置き場に写す前は、ゲームの隣のもの。
        put(files.path("a.memcard1.sav"), 5);
        assert_eq!(last(), Some(now - Duration::from_secs(5)));
        // 知らないIDや、似た名前のゲームのものは、数えない。
        for (name, ago) in [
            ("a.memcard1.sav", 10),
            ("a.memcard2.sav", 20),
            ("a.2.sav", 5),
            ("a.sav", 5),
            ("a b.memcard1.sav", 5),
        ] {
            put(saves.join("ps1").join(name), ago);
        }
        assert_eq!(last(), Some(now - Duration::from_secs(10)));
        assert_eq!(game.saved_at(&places, &["3"]), None);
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
        files.put_save(&[9, 9]);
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
        files.put_save(&[9, 9]);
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
        files.put_save(&[1, 1]);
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
        files.put_save(&[9, 9]);
        // 書き込みだけが失敗し、やり直す。
        files.make_save_folder();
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
        files.put_save(&[9, 9]);
        // 書きかけのファイルと同じ名前のフォルダがあり、書き込みだけが失敗する。
        files.make_save_folder();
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
        files.make_save_folder();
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
        fs::create_dir_all(files.save()).unwrap();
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
        files.make_save_folder();
        let target = files.path("別の場所.sav");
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
        files.make_save_folder();
        let target = files.path("無い.sav");
        std::os::unix::fs::symlink(target, files.save()).unwrap();
        let result = files.open(&mut Game::default());
        assert!(matches!(result, Err(Error::Read(..))));
        assert!(files.save().is_symlink());
    }

    #[test]
    fn refuses_a_save_that_does_not_fit() {
        let files = Files::new();
        files.put_save(&[1, 2, 3]);
        let result = files.open(&mut Game::default());
        assert!(matches!(result, Err(Error::Load(..))));
        assert_eq!(fs::read(files.save()).unwrap(), [1, 2, 3]);
    }

    #[test]
    fn does_not_overwrite_without_a_backup_and_tries_again() {
        let files = Files::new();
        files.put_save(&[9, 9]);
        // 置き場と同じ名前のファイルがあり、フォルダを作れない。
        let blocked = files.path("data/backups");
        fs::create_dir_all(files.path("data")).unwrap();
        fs::write(&blocked, []).unwrap();
        let mut core = Game::default();
        let mut saves = files.open(&mut core).unwrap();
        core.write([1, 1]);
        let start = Instant::now();
        assert!(matches!(saves.flush(&core, start), Err(Error::Backup(..))));
        assert_eq!(fs::read(files.save()).unwrap(), [9, 9]);

        fs::remove_file(&blocked).unwrap();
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
        let blocked = files.path("data/backups");
        fs::create_dir_all(files.path("data")).unwrap();
        fs::write(&blocked, []).unwrap();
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

        fs::remove_file(&blocked).unwrap();
        saves.flush(&core, Instant::now()).unwrap();
        assert_eq!(fs::read(files.save()).unwrap(), [2, 2]);
        assert_eq!(files.backed_up(), [[1, 1], [2, 2]]);
    }

    /// ゲームの隣などにあったセーブは、写して使い、元のファイルは変えない。
    #[test]
    fn saves_outside_the_place_are_copied_in() {
        let files = Files::new();
        let root = files.folder.path();
        fs::create_dir_all(root.join("games/GB")).unwrap();
        fs::create_dir_all(root.join("saves/GB")).unwrap();
        let beside = root.join("games/GB/ゲーム.sav");
        let apart = root.join("saves/GB/ゲーム.sav");
        let old = SystemTime::now() - Duration::from_secs(86_400);
        // 両方にあれば、`saves` のほうを使う。
        for (path, save) in [(&beside, [1, 1]), (&apart, [2, 2])] {
            fs::write(path, save).unwrap();
            let file = File::options().write(true).open(path).unwrap();
            file.set_modified(old).unwrap();
            drop(file);
            let own = files.path("data/saves/gb/GB/ゲーム.sav");
            let _ = fs::remove_file(&own);
            let mut core = Game::default();
            // ほかの書き方の場所で開いても、同じセーブになる。
            let game = "games/../games/GB/ゲーム.gb";
            let mut saves = files.open_game(&mut core, "", game).unwrap();
            assert_eq!(core.save, save);
            assert_eq!(fs::read(&own).unwrap(), save);
            let copied = fs::metadata(&own).unwrap().modified().unwrap();
            assert_eq!(copied, old);

            core.write([9, save[0]]);
            saves.flush(&core, Instant::now()).unwrap();
            assert_eq!(fs::read(&own).unwrap(), [9, save[0]]);
            assert_eq!(fs::read(path).unwrap(), save);
        }
        // 置き場にあれば、外のものは、もう見ない。
        fs::write(&apart, [3, 3]).unwrap();
        let mut core = Game::default();
        files
            .open_game(&mut core, "", "games/GB/ゲーム.gb")
            .unwrap();
        assert_eq!(core.save, [9, 2]);
    }

    #[test]
    fn an_outside_save_that_does_not_fit_is_refused() {
        let files = Files::new();
        fs::write(files.path("ゲーム.sav"), [1, 2, 3]).unwrap();
        let result = files.open(&mut Game::default());
        assert!(matches!(result, Err(Error::Load(path, _)) if path == files.path("ゲーム.sav")));
        assert!(!files.save().exists());
    }

    /// セーブは、ゲームの置き場の中の場所と名前で決まる。中身が変わっても、置き場ごと移しても続く。
    #[test]
    fn saves_belong_to_the_place_in_the_library() {
        let files = Files::new();
        for folder in ["前/games/GB", "前/2周目", "後/games/GB"] {
            fs::create_dir_all(files.path(folder)).unwrap();
        }
        let play = |root: &str, file: &str, save| {
            let mut core = Game::default();
            let mut saves = files.open_game(&mut core, root, file).unwrap();
            let before = core.save;
            core.write(save);
            saves.flush(&core, Instant::now()).unwrap();
            before
        };
        let first = "前/games/GB/a.gb";
        assert_eq!(play("前", first, [1, 1]), [0, 0]);
        // 同じ名前でも、別のフォルダのものと、置き場の外のものは、別のゲーム。
        assert_eq!(play("前", "前/2周目/a.gb", [2, 2]), [0, 0]);
        assert_eq!(play("後", "前/2周目/a.gb", [3, 3]), [0, 0]);
        assert_eq!(play("後", first, [4, 4]), [0, 0]);
        assert_eq!(play("前", "前/games/GB/b.gb", [5, 5]), [0, 0]);
        // 置き場を移しても、`games` のほうを選んでも、同じゲーム。
        assert_eq!(play("後", "後/games/GB/a.gb", [6, 6]), [1, 1]);
        assert_eq!(play("後/games", "後/games/GB/a.gb", [7, 7]), [6, 6]);
        assert_eq!(play("前", "前/2周目/a.gb", [8, 8]), [2, 2]);
        assert_eq!(play("後", "前/2周目/a.gb", [9, 9]), [3, 3]);
    }

    #[test]
    fn folders_of_games_are_told_apart_like_saves() {
        let files = Files::new();
        for folder in ["前/games/GB", "前/2周目", "後/games/GB"] {
            fs::create_dir_all(files.path(folder)).unwrap();
        }
        let folder = |root: &str, file: &str| {
            let (root, file) = (files.path(root), files.path(file));
            let folders = place(Some(&root), &file).folders_in(Path::new("top"), &[]);
            folders[0].clone()
        };
        let first = folder("前", "前/games/GB/a.gb");
        assert!(first.starts_with("top") && first.ends_with("GB/a"));
        // 置き場を移しても、同じゲーム。
        assert_eq!(folder("後", "後/games/GB/a.gb"), first);
        assert_ne!(folder("前", "前/2周目/a.gb"), first);
        assert_ne!(folder("前", "前/games/GB/b.gb"), first);
        // 置き場の外にある、同じ名前のゲーム。
        let outside = ["前/games/GB/a.gb", "前/2周目/a.gb"].map(|file| folder("後", file));
        assert!(outside[0] != first && outside[0] != outside[1]);

        // 置き場を、中のフォルダに選び直しても、前のものが分かる。
        let (root, file) = (files.path("前/games/GB"), files.path("前/games/GB/a.gb"));
        let earlier = [files.path("前")];
        let folders = place(Some(&root), &file).folders_in(Path::new("top"), &earlier);
        assert!(folders[0] != first && folders.contains(&first));
        // 選ぶ前に遊んだものも分かる。
        let before = place(None, &file).folders_in(Path::new("top"), &[]);
        assert!(before.len() == 1 && folders.contains(&before[0]));
    }

    /// 置き場を、上や中のフォルダに選び直しても、続きから始まる。戻しても、同じセーブを使う。
    #[test]
    fn saves_go_on_after_another_folder_is_chosen() {
        let files = Files::new();
        fs::create_dir_all(files.path("roms/GB")).unwrap();
        fs::write(files.path("roms/GB/a.sav"), [1, 1]).unwrap();
        let play = |root: &str, earlier: &[&str], save| {
            let (root, file) = (files.path(root), files.path("roms/GB/a.gb"));
            let places = Places {
                earlier_roots: earlier.iter().map(|root| files.path(root)).collect(),
                ..files.places()
            };
            let game = place(Some(&root), &file);
            let mut core = Game::default();
            let backups = game.backup_folder(NUMBER);
            let mut saves = Saves::open(&mut core, &places, game, &backups).unwrap();
            let before = core.save;
            core.write(save);
            saves.flush(&core, Instant::now()).unwrap();
            assert!(game.saved_at(&places, &[CARTRIDGE_SAVE]).is_some());
            before
        };
        assert_eq!(play("roms", &[], [2, 2]), [1, 1]);
        assert_eq!(play("roms/GB", &["roms"], [3, 3]), [2, 2]);
        assert_eq!(play("", &["roms/GB", "roms"], [4, 4]), [3, 3]);
        assert_eq!(play("roms", &["", "roms/GB"], [5, 5]), [4, 4]);
        // 置き場の外になっても、前の置き場にあったゲームなら続く。
        assert_eq!(play("ほか", &["roms"], [6, 6]), [5, 5]);
        assert_eq!(play("roms", &["ほか"], [7, 7]), [6, 6]);

        // 選び直したあとに、フォルダをほかのディスクへ移しても続く。
        assert_eq!(play("roms/GB", &["roms"], [8, 8]), [7, 7]);
        fs::create_dir(files.path("外付け")).unwrap();
        fs::rename(files.path("roms/GB"), files.path("外付け/GB")).unwrap();
        let mut core = Game::default();
        files
            .open_game(&mut core, "外付け/GB", "外付け/GB/a.gb")
            .unwrap();
        assert_eq!(core.save, [8, 8]);
    }

    /// 置き場を選ぶ前に遊んだ古いセーブより、置き場で遊んだ新しいものを使う。
    #[test]
    fn the_save_of_an_earlier_library_is_newer() {
        let files = Files::new();
        fs::create_dir(files.path("roms")).unwrap();
        let play = |root: &str, earlier: &[&str], save| {
            let (root, file) = (files.path(root), files.path("roms/a.gb"));
            let places = Places {
                earlier_roots: earlier.iter().map(|root| files.path(root)).collect(),
                ..files.places()
            };
            let game = place(Some(&root), &file);
            let mut core = Game::default();
            let backups = game.backup_folder(NUMBER);
            let mut saves = Saves::open(&mut core, &places, game, &backups).unwrap();
            let before = core.save;
            core.write(save);
            saves.flush(&core, Instant::now()).unwrap();
            before
        };
        assert_eq!(play("無い", &[], [1, 1]), [0, 0]);
        assert_eq!(play("roms", &[], [2, 2]), [1, 1]);
        assert_eq!(play("ほか", &["roms"], [3, 3]), [2, 2]);
        assert_eq!(play("roms", &["ほか"], [4, 4]), [3, 3]);
    }

    /// 置き場を選び直しても、同じ名前の別のゲームのセーブは使わない。
    #[test]
    fn saves_of_games_with_the_same_name_are_not_mixed() {
        let files = Files::new();
        for file in ["roms/a.gb", "roms/GB/a.gb", "ほか/a.gb"] {
            fs::create_dir_all(files.path(file).parent().unwrap()).unwrap();
            fs::write(files.path(file), "").unwrap();
        }
        let play = |file: &str, save| {
            let (root, file) = (files.path("roms"), files.path(file));
            let places = Places {
                earlier_roots: vec![files.path("roms/GB"), files.path("ほか")],
                ..files.places()
            };
            let game = place(Some(&root), &file);
            let mut core = Game::default();
            let backups = game.backup_folder(NUMBER);
            let mut saves = Saves::open(&mut core, &places, game, &backups).unwrap();
            let before = core.save;
            core.write(save);
            saves.flush(&core, Instant::now()).unwrap();
            before
        };
        assert_eq!(play("roms/a.gb", [1, 1]), [0, 0]);
        assert_eq!(play("roms/GB/a.gb", [2, 2]), [0, 0]);
        assert_eq!(play("ほか/a.gb", [3, 3]), [0, 0]);
        assert_eq!(play("roms/a.gb", [4, 4]), [1, 1]);
        assert_eq!(play("roms/GB/a.gb", [5, 5]), [2, 2]);
        assert_eq!(play("ほか/a.gb", [6, 6]), [3, 3]);
    }

    /// 前の置き場のセーブがリンク切れのとき、最初から始めない。
    #[cfg(unix)]
    #[test]
    fn a_broken_link_to_an_earlier_save_is_told() {
        let files = Files::new();
        fs::create_dir_all(files.path("roms/GB")).unwrap();
        fs::create_dir_all(files.path("data/saves/gb")).unwrap();
        let link = files.path("data/saves/gb/GB");
        std::os::unix::fs::symlink(files.path("外したディスク"), &link).unwrap();
        let places = Places {
            earlier_roots: vec![files.path("roms")],
            ..files.places()
        };
        let (root, file) = (files.path("roms/GB"), files.path("roms/GB/a.gb"));
        let game = place(Some(&root), &file);
        let backups = game.backup_folder(NUMBER);
        let result = Saves::open(&mut Game::default(), &places, game, &backups);
        assert!(matches!(result, Err(Error::Read(path, _)) if path == link));
    }

    /// ゲームの置き場を選ぶ前に遊んだゲームは、選んだあとも続きから始まる。
    #[test]
    fn games_go_on_after_the_library_is_chosen() {
        let files = Files::new();
        fs::create_dir(files.path("roms")).unwrap();
        fs::write(files.path("roms/a.sav"), [1, 1]).unwrap();
        let play = |root, save| {
            let mut core = Game::default();
            let mut saves = files.open_game(&mut core, root, "roms/a.gb").unwrap();
            let before = core.save;
            core.write(save);
            saves.flush(&core, Instant::now()).unwrap();
            before
        };
        assert_eq!(play("無い", [3, 3]), [1, 1]);
        assert_eq!(play("roms", [4, 4]), [3, 3]);
        assert_eq!(play("roms", [5, 5]), [4, 4]);
        assert_eq!(fs::read(files.path("roms/a.sav")).unwrap(), [1, 1]);
    }

    #[cfg(unix)]
    #[test]
    fn a_broken_link_to_the_saves_is_told() {
        use std::os::unix::fs::symlink;

        let files = Files::new();
        fs::create_dir_all(files.path("games/GB")).unwrap();
        fs::create_dir_all(files.path("data/saves")).unwrap();
        let open = |file| files.open_game(&mut Game::default(), "", file);
        for link in ["saves", "saves/GB", "data/saves/gb"] {
            let link = files.path(link);
            symlink(files.path("外したディスク"), &link).unwrap();
            let result = open("games/GB/a.gb");
            assert!(matches!(result, Err(Error::Read(path, _)) if path == link));
            // 分けて置いていないゲームは、`saves` を使わない。
            assert_eq!(open("a.gb").is_ok(), !link.starts_with(files.path("data")));
            fs::remove_file(&link).unwrap();
            let _ = fs::create_dir(files.path("saves"));
        }
        assert!(open("games/GB/a.gb").is_ok());
    }

    /// バックアップのディスクが外れていても、保存は止まらない。
    #[test]
    fn saves_are_kept_while_the_backups_wait() {
        let files = Files::new();
        let places = files.places_with_chosen();
        let (root, file) = (files.path(""), files.path("ゲーム.gb"));
        let game = place(Some(&root), &file);
        let mut core = Game::default();
        let backups = game.backup_folder(NUMBER);
        let mut saves = Saves::open(&mut core, &places, game, &backups).unwrap();
        for value in 1..=2 {
            core.write([value; 2]);
            saves.flush(&core, Instant::now()).unwrap();
        }
        assert_eq!(fs::read(files.save()).unwrap(), [2, 2]);
        assert_eq!(files.backed_up(), [[1, 1], [2, 2]]);
        fs::create_dir(files.path("外付け")).unwrap();
        assert_eq!(places.backups.send_waiting(&|| false).unwrap(), 2);
        assert!(files.backed_up().is_empty());
    }

    /// 書けない場所を選んでいても、手元に残し、遊ぶたびに同じものを増やさない。
    #[test]
    fn a_place_that_cannot_be_written_does_not_add_backups() {
        let files = Files::new();
        let places = files.places_with_chosen();
        fs::create_dir(files.path("外付け")).unwrap();
        let blocked = files.path("外付け/cartbox-backups");
        fs::write(&blocked, "").unwrap();
        for value in 1..=3 {
            files.play(&places, [value; 2]);
            assert!(places.backups.send_waiting(&|| false).is_err());
        }
        assert_eq!(files.backed_up(), [[1, 1], [2, 2], [3, 3]]);
        // 写せるようになり、手元に残らなくなっても、増えない。
        fs::remove_file(&blocked).unwrap();
        for value in 4..=6 {
            assert!(places.backups.send_waiting(&|| false).unwrap() > 0);
            files.play(&places, [value; 2]);
        }
        places.backups.send_waiting(&|| false).unwrap();
        assert!(files.backed_up().is_empty());
        assert_eq!(files.sent(), [1, 2, 3, 4, 5, 6].map(|value| [value; 2]));
    }

    /// 書き込みに失敗してやり直す間に、手元のバックアップが写されても、同じものを足し直さない。
    #[test]
    fn retrying_after_the_backups_are_sent_does_not_add_backups() {
        let files = Files::new();
        let places = files.places_with_chosen();
        fs::create_dir(files.path("外付け")).unwrap();
        files.put_save(&[9, 9]);
        let (root, file) = (files.path(""), files.path("ゲーム.gb"));
        let game = place(Some(&root), &file);
        let mut core = Game::default();
        let backups = game.backup_folder(NUMBER);
        let mut saves = Saves::open(&mut core, &places, game, &backups).unwrap();
        core.write([1, 1]);
        saves.flush(&core, Instant::now()).unwrap();
        assert_eq!(places.backups.send_waiting(&|| false).unwrap(), 2);

        // 書きかけのファイルと同じ名前のフォルダがあり、書き込みだけが失敗する。
        let temporary = files.save().with_extension("sav.tmp");
        fs::create_dir(&temporary).unwrap();
        core.write([2, 2]);
        saves.flush(&core, Instant::now()).unwrap_err();
        assert_eq!(places.backups.send_waiting(&|| false).unwrap(), 1);
        for _ in 0..2 {
            saves.flush(&core, Instant::now()).unwrap_err();
            assert!(files.backed_up().is_empty());
        }
        fs::remove_dir(temporary).unwrap();
        saves.flush(&core, Instant::now()).unwrap();
        assert!(files.backed_up().is_empty());
        assert_eq!(files.sent(), [[9, 9], [1, 1], [2, 2]]);
    }

    /// 手元に残せないときは、手元のフォルダを知らせる。
    #[test]
    fn the_folder_that_failed_is_told() {
        let files = Files::new();
        fs::create_dir(files.path("外付け")).unwrap();
        fs::create_dir_all(files.path("data")).unwrap();
        fs::write(files.path("data/backups"), "").unwrap();
        let places = files.places_with_chosen();
        let file = files.path("ゲーム.gb");
        let game = place(None, &file);
        let mut core = Game::default();
        let backups = game.backup_folder(NUMBER);
        let mut saves = Saves::open(&mut core, &places, game, &backups).unwrap();
        core.write([1, 1]);
        let result = saves.flush(&core, Instant::now());
        assert!(matches!(result, Err(Error::BackupCopy(path, _)) if path == files.backups()));
    }

    #[test]
    fn names_follow_the_game() {
        let folder = TestFolder::new();
        let file = folder.path().join("ゲーム v1.1.gb");
        let game = place(Some(folder.path()), &file);
        let places = Places {
            saves: "saves".into(),
            backups: BackupPlace::new("backups".into(), None),
            earlier_roots: Vec::new(),
        };
        let save = |id| game.own_save(&places, id).unwrap().path;
        assert_eq!(save(CARTRIDGE_SAVE), Path::new("saves/gb/ゲーム v1.1.sav"));
        assert_eq!(
            save("memcard1"),
            Path::new("saves/gb/ゲーム v1.1.memcard1.sav")
        );
        assert_eq!(
            game.backup_folder(NUMBER),
            Path::new("gb/ゲーム v1.1 [cbf43926]")
        );
        assert_eq!(content_number(b"123456789"), NUMBER);
    }
}
