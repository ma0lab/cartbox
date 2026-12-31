//! アプリのデータの置き場。

use std::env;
use std::path::{Path, PathBuf};

/// このアプリのデータの置き場。
pub fn app() -> Option<PathBuf> {
    Some(data()?.join("cartbox"))
}

/// このアプリのデータの置き場 `data` の中の、全機種のセーブのフォルダ。
pub fn saves(data: &Path) -> PathBuf {
    data.join("saves")
}

/// ゲームの置き場に、このパソコンの中を選んだときのフォルダ。
pub fn games(data: &Path) -> PathBuf {
    data.join("games")
}

/// このアプリのデータの置き場 `data` の中の、全機種のプレイの記録のフォルダ。
pub fn plays(data: &Path) -> PathBuf {
    data.join("plays")
}

/// 選んだ場所 `place` の中の、作った動画のフォルダ。そのフォルダを選んだときは、中にもう1つ作らない。
pub fn videos(place: &Path) -> PathBuf {
    const NAME: &str = "cartbox-videos";
    if place.ends_with(NAME) {
        place.to_owned()
    } else {
        place.join(NAME)
    }
}

fn data() -> Option<PathBuf> {
    let absolute = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    if cfg!(target_os = "macos") {
        Some(env::home_dir()?.join("Library/Application Support"))
    } else if cfg!(windows) {
        absolute("LOCALAPPDATA")
    } else {
        absolute("XDG_DATA_HOME").or_else(|| Some(env::home_dir()?.join(".local/share")))
    }
}
