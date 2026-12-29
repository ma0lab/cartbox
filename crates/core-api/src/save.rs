use std::fmt;

/// カセットのセーブのID。
pub const CARTRIDGE_SAVE: &str = "cartridge";

/// ゲーム本来のセーブ1つ分の情報。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveInfo {
    /// 例: [`CARTRIDGE_SAVE`]、`memcard1`。
    pub id: &'static str,
    /// 今の [`crate::Core::save`] の長さ。遊んでいる途中で変わることがある。
    pub size: usize,
    /// ゲームがセーブの中身を変えるたびに増える。`library` は、これが変わったときに保存する。
    /// カセットの時計が進んだときと、[`crate::Core::load_save`] では増やさない。
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    UnknownId,
    /// `expected` は代表の大きさ。ほかの大きさも読める機種がある。
    WrongSize {
        expected: usize,
        actual: usize,
    },
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownId => write!(f, "このゲームに無いセーブです"),
            Self::WrongSize { expected, actual } => write!(
                f,
                "セーブの大きさが違います（必要: {expected}バイト、実際: {actual}バイト）"
            ),
        }
    }
}

impl std::error::Error for SaveError {}
