//! フォルダの中のゲームを探す。

use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::backups::FOLDER;

/// 中を探す深さ。間違えて大きなフォルダを選んでも、いつまでも探し続けないようにする。
const MAX_DEPTH: usize = 5;

/// `folder` とその中のフォルダから、`is_game` に合うファイルを、名前の順に集める。
///
/// 中のフォルダが読めないときは、飛ばす。`folder` 自体が読めないときだけ失敗する。
pub fn find_games(folder: &Path, is_game: impl Fn(&Path) -> bool) -> io::Result<Vec<PathBuf>> {
    let mut games = Vec::new();
    let mut folders = Vec::new();
    collect(folder, 1, &is_game, &mut games, &mut folders)?;
    while let Some((folder, depth)) = folders.pop() {
        let _ = collect(&folder, depth, &is_game, &mut games, &mut folders);
    }
    games.sort_by_cached_key(|path| name_order(path));
    Ok(games)
}

/// ゲームを名前の順に並べるときに、比べるもの。
pub fn name_order(path: &Path) -> (String, PathBuf) {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    (name.to_lowercase(), path.to_owned())
}

fn collect(
    folder: &Path,
    depth: usize,
    is_game: &impl Fn(&Path) -> bool,
    games: &mut Vec<PathBuf>,
    folders: &mut Vec<(PathBuf, usize)>,
) -> io::Result<()> {
    for entry in fs::read_dir(folder)?.flatten() {
        // 「.」で始まるものは、OS が作る見えないファイル。バックアップの中には、ゲームは無い。
        if entry.file_name().to_string_lossy().starts_with('.') || entry.file_name() == FOLDER {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        // リンクのフォルダは、同じ場所を回り続けることがあるので、たどらない。
        if kind.is_dir() {
            if depth < MAX_DEPTH {
                folders.push((path, depth + 1));
            }
        } else if is_game(&path) && (kind.is_file() || kind.is_symlink() && path.is_file()) {
            games.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_test_support::TestFolder;

    fn names(folder: &Path) -> Vec<String> {
        find_games(folder, |path| {
            path.extension().is_some_and(|kind| kind == "gb")
        })
        .unwrap()
        .iter()
        .map(|path| path.file_stem().unwrap().to_string_lossy().into_owned())
        .collect()
    }

    #[test]
    fn games_are_found_in_folders_by_name() {
        let folder = TestFolder::new();
        let inner = folder.path().join("中/さらに中");
        fs::create_dir_all(&inner).unwrap();
        for name in ["b.gb", "C.gb", "a.sav", ".hidden.gb"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        fs::write(inner.join("a.gb"), "").unwrap();
        fs::create_dir(folder.path().join("folder.gb")).unwrap();
        assert_eq!(names(folder.path()), ["a", "b", "C"]);
    }

    #[test]
    fn deep_folders_are_not_searched() {
        let folder = TestFolder::new();
        let mut path = folder.path().to_owned();
        for depth in 1..=MAX_DEPTH + 1 {
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join(format!("{depth}.gb")), "").unwrap();
            path.push("中");
        }
        assert_eq!(names(folder.path()), ["1", "2", "3", "4", "5"]);
    }

    #[cfg(unix)]
    #[test]
    fn links_to_files_are_found_but_links_to_folders_are_not_followed() {
        use std::os::unix::fs::symlink;

        let (folder, other) = (TestFolder::new(), TestFolder::new());
        let game = other.path().join("本体.gb");
        fs::write(&game, "").unwrap();
        symlink(&game, folder.path().join("a.gb")).unwrap();
        symlink(other.path(), folder.path().join("b.gb")).unwrap();
        symlink(other.path().join("無い"), folder.path().join("c.gb")).unwrap();
        assert_eq!(names(folder.path()), ["a"]);
    }

    #[test]
    fn missing_folder_is_an_error() {
        let folder = TestFolder::new();
        assert!(find_games(&folder.path().join("無い"), |_| true).is_err());
    }
}
