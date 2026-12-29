use std::path::{Path, PathBuf};
use std::{fmt, io};

use cartbox_core_api::SaveError;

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
            Self::Read(path, error) => write!(f, "セーブ「{}」を読めません: {error}", name(path)),
            Self::Load(path, error) => write!(f, "セーブ「{}」を使えません: {error}", name(path)),
            Self::Write(path, error) => {
                write!(f, "セーブ「{}」を保存できません: {error}", name(path))
            }
            Self::Backup(path, error) => write!(
                f,
                "バックアップを残せないため、セーブを保存していません（{}）: {error}",
                path.display()
            ),
            Self::BackupCopy(path, error) => write!(
                f,
                "セーブは保存しましたが、バックアップを残せません（{}）: {error}",
                path.display()
            ),
        }
    }
}

impl std::error::Error for Error {}
