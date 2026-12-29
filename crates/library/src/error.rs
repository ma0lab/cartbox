use std::path::{Path, PathBuf};
use std::{fmt, io};

use cartbox_core_api::SaveError;
use cartbox_text::text;

#[derive(Debug)]
pub enum Error {
    /// ファイルはあるが、読めない。
    Read(PathBuf, io::Error),
    /// 読めたが、このゲームのセーブではない。
    Load(PathBuf, SaveError),
    Write(PathBuf, io::Error),
    /// 元のセーブのバックアップを残せない。このときは、元のセーブを上書きしない。
    Backup(PathBuf, io::Error),
    /// 新しいセーブは保存したが、そのバックアップを残せない。
    BackupCopy(PathBuf, io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = |path: &Path| {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
        };
        match self {
            Self::Read(path, error) => {
                f.write_str(&text!("save.unreadable", name = name(path), error = error))
            }
            Self::Load(path, error) => {
                f.write_str(&text!("save.unusable", name = name(path), error = error))
            }
            Self::Write(path, error) => {
                f.write_str(&text!("save.not_written", name = name(path), error = error))
            }
            Self::Backup(path, error) => f.write_str(&text!(
                "save.no_backup",
                path = path.display(),
                error = error
            )),
            Self::BackupCopy(path, error) => f.write_str(&text!(
                "save.saved_without_backup",
                path = path.display(),
                error = error
            )),
        }
    }
}

impl std::error::Error for Error {}
