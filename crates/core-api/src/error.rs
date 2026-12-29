use std::fmt;

use cartbox_text::text;

/// ゲームを読み込めなかった理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// カセットの機種にディスクを渡した、など。
    WrongMedia,
    /// データが壊れている、または別の機種のもの。
    Invalid(String),
    /// 正しいデータだが、まだ対応していない。
    Unsupported(String),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongMedia => f.write_str(text!("game.wrong_media")),
            Self::Invalid(reason) => f.write_str(&text!("game.unreadable", reason = reason)),
            Self::Unsupported(reason) => f.write_str(&text!("game.unsupported", reason = reason)),
        }
    }
}

impl std::error::Error for LoadError {}

/// どこでもセーブを読めなかった理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    /// この機種は、どこでもセーブに対応していない。
    Unsupported,
    /// 別の版のコアで作られた。
    VersionMismatch,
    Invalid,
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str(text!("state.unsupported")),
            Self::VersionMismatch => f.write_str(text!("state.other_version")),
            Self::Invalid => f.write_str(text!("state.broken")),
        }
    }
}

impl std::error::Error for StateError {}
