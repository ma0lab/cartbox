use std::fmt;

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
            Self::WrongMedia => write!(f, "この機種では使えない種類のゲームです"),
            Self::Invalid(reason) => write!(f, "ゲームのデータを読めません: {reason}"),
            Self::Unsupported(reason) => write!(f, "まだ対応していないゲームです: {reason}"),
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
            Self::Unsupported => write!(f, "この機種は、どこでもセーブに対応していません"),
            Self::VersionMismatch => write!(f, "別の版で作られた、どこでもセーブです"),
            Self::Invalid => write!(f, "どこでもセーブのデータが壊れています"),
        }
    }
}

impl std::error::Error for StateError {}
