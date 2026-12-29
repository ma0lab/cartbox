//! アプリのデータの置き場。

use std::env;
use std::path::PathBuf;

/// このアプリのデータの置き場。
pub fn app() -> Option<PathBuf> {
    Some(data()?.join("cartbox"))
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
