use crate::{Button, Core, LoadError, Media};

/// 機種の情報。`app` は、これだけを見て一覧や設定を出す。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SystemInfo {
    /// フォルダ名やセーブの置き場にも使うID（例: `gba`）。
    pub id: &'static str,
    /// 名前の、`cartbox_text` のキー。
    pub name: &'static str,
    /// 対応する拡張子。小文字で、点は付けない。
    pub extensions: &'static [&'static str],
    /// カセットかディスクの幅と高さ（ミリ）。一覧に、この形で並べる。
    pub cartridge_size: (f32, f32),
    pub cartridge_shape: CartridgeShape,
    /// カセットの標準の色の名前（例: `gray`）。
    pub cartridge_color: &'static str,
    /// 操作とセーブができ、遊べるか。まだなら、一覧から始められない。
    pub is_playable: bool,
    /// 十字キーのほかに使うボタンと、本体に書かれている名前。
    pub buttons: &'static [(Button, &'static str)],
    /// セーブのID。読み込んだゲームの [`Core::saves`] が返すのは、このうちのどれか。
    pub saves: &'static [&'static str],
    /// 任意で指定できる本物のBIOS。無ければ互換BIOSで動く。
    pub firmware: &'static [FirmwareInfo],
}

/// 一覧で描く、カセットの形。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CartridgeShape {
    /// ただの四角。
    Plain,
    /// 縦長で、右上の角が欠けている。
    Notched,
    /// 横長で、下のほうが少し細い。
    Shouldered,
    /// 丸いディスク。
    Disc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirmwareInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub size: usize,
}

/// ユーザーが自分で吸い出したBIOS。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Firmware {
    /// [`FirmwareInfo::id`] と同じ値。
    pub id: String,
    pub data: Vec<u8>,
}

/// [`System::title`] に渡す、カセットの始めの大きさ。
pub const HEADER_SIZE: usize = 0x200;

/// 番号とタイトルの表 `table` から、`key` のタイトルを探す。
/// 1行に、番号とタイトルが、タブで区切って並ぶ。`#` の行は説明。
pub fn find_title(table: &'static str, key: &str) -> Option<&'static str> {
    let mut titles = table.lines().filter_map(|line| line.split_once('\t'));
    titles.find_map(|(other, title)| (other == key).then_some(title))
}

/// ゲーム機。機種ごとに1つ実装し、`app` の一覧に登録する。
pub trait System: Sync {
    fn info(&self) -> &'static SystemInfo;

    /// ゲームのタイトル。知らないゲームなら `None`。
    ///
    /// `name` は、拡張子を除いたファイルの名前。`header` は、カセットの始めの [`HEADER_SIZE`] バイトで、
    /// ディスクのときと、それより短いカセットのときは、足りないまま渡す。
    fn title(&self, _name: &str, _header: &[u8]) -> Option<&'static str> {
        None
    }

    /// ゲームを読み込み、電源を入れた直後の状態で返す。
    fn load(&self, media: Media, firmware: &[Firmware]) -> Result<Box<dyn Core>, LoadError>;
}
