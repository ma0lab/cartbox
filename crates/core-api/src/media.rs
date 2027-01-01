use std::io;

/// CDの1セクターの大きさ（生データ）。
pub const SECTOR_SIZE: usize = 2352;
/// そのうち、利用者のデータの大きさ。
pub const DATA_SIZE: usize = 2048;

pub const SECTORS_PER_SECOND: u32 = 75;
/// 1つ目のトラックの前にある、2秒の空き。
pub const LEAD_IN: u32 = 2 * SECTORS_PER_SECOND;

/// 2桁の数を、10進数の1桁ずつ、4ビットに入れる。
pub fn to_bcd(value: u32) -> u8 {
    (value / 10 * 16 + value % 10) as u8
}

/// ディスクの先頭から `position` セクター目の、分・秒・その中の番号。どれも [`to_bcd`] の形。
///
/// データのセクターの先頭にも、同じものが書かれている。
pub fn disc_time(position: u32) -> [u8; 3] {
    let seconds = position / SECTORS_PER_SECOND;
    [seconds / 60, seconds % 60, position % SECTORS_PER_SECOND].map(to_bcd)
}

/// 読み込むゲーム。
pub enum Media {
    Cartridge(Vec<u8>),
    /// 複数枚組は、順番に並べる。最初の1枚が入った状態で始まる。
    Discs(Vec<Box<dyn Disc>>),
}

/// ディスク。容量が大きいので、必要なところだけ読む。
pub trait Disc: Send {
    fn tracks(&self) -> &[Track];

    /// `lba` は、1つ目のトラックの始まりを0とした番号。
    fn read_sector(&mut self, lba: u32, buffer: &mut [u8; SECTOR_SIZE]) -> io::Result<()>;

    /// もうすぐ `lba` から読み始める。先に読んでおくと、読むときに待たずに済む。
    fn prepare(&mut self, _lba: u32) {}

    /// 取り出された。次に [`Disc::prepare`] を呼ぶまで、先に読まなくてよい。
    fn rest(&mut self) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Track {
    pub number: u8,
    pub kind: TrackKind,
    pub start_lba: u32,
    pub sectors: u32,
}

impl Track {
    /// 最後のセクターの、次の番号。
    pub fn end_lba(&self) -> u32 {
        self.start_lba + self.sectors
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    Data,
    Audio,
}
