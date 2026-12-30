//! ゲームごとに覚えておくもの。1つのファイルに、まとめて書く。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{fs, io};

use cartbox_library::write_with_folder;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::labels;

#[derive(Debug, Default)]
pub struct Records<T> {
    /// 覚えておくファイル。
    path: Option<PathBuf>,
    records: BTreeMap<String, T>,
}

impl<T: Clone + Default + PartialEq + Serialize + DeserializeOwned> Records<T> {
    /// 無いときと読めないときは、何も覚えていない状態にする。
    pub fn load(path: PathBuf) -> Self {
        Self {
            records: read(&path).unwrap_or_default(),
            path: Some(path),
        }
    }

    pub fn get(&self, system: &str, game: &Path) -> T {
        let record = self.records.get(&labels::id(system, game));
        record.cloned().unwrap_or_default()
    }

    /// `change` で変えて、ファイルに書く。最初の値に戻したものは、ファイルから消す。
    /// 同時に動いているほかの cartbox が書いたものを消さないよう、読み直してから変える。
    pub fn update(
        &mut self,
        system: &str,
        game: &Path,
        change: impl FnOnce(&mut T),
    ) -> io::Result<()> {
        if let Some(path) = &self.path {
            self.records = read(path)?;
        }
        let id = labels::id(system, game);
        let mut record = self.records.remove(&id).unwrap_or_default();
        change(&mut record);
        if record != T::default() {
            self.records.insert(id, record);
        }
        match &self.path {
            Some(path) => write_with_folder(path, &serde_json::to_vec_pretty(&self.records)?),
            None => Ok(()),
        }
    }
}

/// 壊れたファイルは、名前を変えて残す。読めない・残せないときは、上書きしないよう失敗にする。
fn read<T: DeserializeOwned>(path: &Path) -> io::Result<BTreeMap<String, T>> {
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error),
    };
    if let Ok(records) = serde_json::from_slice(&data) {
        return Ok(records);
    }
    fs::rename(path, path.with_extension("json.bak"))?;
    Ok(BTreeMap::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_test_support::TestFolder;

    #[test]
    fn changes_by_another_window_are_kept() {
        let folder = TestFolder::new();
        let path = folder.path().join("playtimes.json");
        let [a, b] = ["a.gb", "b.gb"].map(Path::new);
        let mut first = Records::<u64>::load(path.clone());
        let mut second = Records::<u64>::load(path.clone());
        first.update("gb", a, |total| *total += 60).unwrap();
        second.update("gb", b, |total| *total += 5).unwrap();
        second.update("gb", a, |total| *total += 30).unwrap();
        first.update("gb", a, |total| *total += 1).unwrap();
        let records = Records::<u64>::load(path);
        assert_eq!((records.get("gb", a), records.get("gb", b)), (91, 5));
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_files_are_not_overwritten() {
        use std::os::unix::fs::PermissionsExt;

        let folder = TestFolder::new();
        let path = folder.path().join("playtimes.json");
        let [a, b] = ["a.gb", "b.gb"].map(Path::new);
        let mut records = Records::<u64>::load(path.clone());
        records.update("gb", a, |total| *total = 60).unwrap();
        let before = fs::read(&path).unwrap();

        let set_mode = |mode| fs::set_permissions(&path, fs::Permissions::from_mode(mode));
        set_mode(0o000).unwrap();
        let mut records = Records::<u64>::load(path.clone());
        let result = records.update("gb", b, |total| *total = 5);
        set_mode(0o600).unwrap();
        assert!(result.is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
