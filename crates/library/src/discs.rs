//! 吸い出したディスク。目次（.cue）と、中身のファイル（.bin）を読む。

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::{error, fmt};

use cartbox_core_api::{
    DATA_SIZE, Disc, LEAD_IN, SECTOR_SIZE, SECTORS_PER_SECOND, Track, TrackKind, disc_time,
};
use cartbox_text::text;

use crate::ahead::Ahead;

/// データのセクターの先頭にある印。
const SYNC: [u8; 12] = [0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0];
/// 印と、続く番地と種類の大きさ。
const HEADER_SIZE: usize = 16;

#[derive(Debug)]
pub enum DiscError {
    /// ファイルを読めない。
    Read(PathBuf, io::Error),
    /// 目次の書き方が違う。行の番号は1から。
    Invalid(usize, &'static str),
    /// 正しい目次だが、まだ対応していない。
    Unsupported(usize, String),
    /// トラックが1つも無い。
    Empty,
    /// ファイルが、トラックの始まりまで無い。
    Truncated { file: String, track: u8 },
}

impl fmt::Display for DiscError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(path, error) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                f.write_str(&text!(
                    "disc.unreadable",
                    name = name.to_string_lossy(),
                    error = error
                ))
            }
            Self::Invalid(line, reason) => {
                f.write_str(&text!("disc.bad_line", line = line, reason = reason))
            }
            Self::Unsupported(line, kind) => {
                f.write_str(&text!("disc.unknown_kind", line = line, kind = kind))
            }
            Self::Empty => f.write_str(text!("disc.empty_sheet")),
            Self::Truncated { file, track } => {
                f.write_str(&text!("disc.cut_off", file = file, track = track))
            }
        }
    }
}

impl error::Error for DiscError {}

/// 1セクターの、ファイルでの入り方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// 全部入っている。
    Whole,
    /// 利用者のデータだけが入っている。
    DataOnly,
    /// 先頭の印と番地だけが無い。
    WithoutHeader,
}

impl Layout {
    fn size(self) -> usize {
        match self {
            Self::Whole => SECTOR_SIZE,
            Self::DataOnly => DATA_SIZE,
            Self::WithoutHeader => SECTOR_SIZE - HEADER_SIZE,
        }
    }
}

/// 目次に書かれた1トラック。位置は、ファイルの先頭からのセクター数。
#[derive(Debug, PartialEq, Eq)]
struct Entry {
    file: usize,
    number: u8,
    kind: TrackKind,
    layout: Layout,
    /// ファイルに入っていない、前後の空き。
    pregap: u32,
    postgap: u32,
    /// 前の空きから入っているときの、その始まり。
    gap_start: Option<u32>,
    start: Option<u32>,
}

/// 続きの番号のセクターが、続けて入っている範囲。
struct Extent {
    lba: u32,
    sectors: u32,
    layout: Layout,
    file: usize,
    /// ファイルの中の位置（バイト）。
    offset: u64,
}

pub struct DiscImage {
    files: Vec<File>,
    /// それぞれのファイルの、場所と大きさ。
    places: Vec<(PathBuf, u64)>,
    /// 遊び始めてから作る。棚で調べるだけのときは、全体を読まない。
    ahead: Option<Ahead>,
    tracks: Vec<Track>,
    extents: Vec<Extent>,
}

impl DiscImage {
    /// `path` は、目次（.cue）。
    pub fn open(path: &Path) -> Result<Self, DiscError> {
        let read_error = |path: &Path| {
            let path = path.to_owned();
            move |error| DiscError::Read(path, error)
        };
        let sheet = fs::read(path).map_err(read_error(path))?;
        let (names, entries) = parse(&String::from_utf8_lossy(&sheet))?;
        let mut files = Vec::new();
        let mut places = Vec::new();
        let mut sizes = Vec::new();
        for name in &names {
            let place = locate(path, name, names.len() == 1);
            let file = File::open(&place).map_err(read_error(&place))?;
            let size = file.metadata().map_err(read_error(&place))?.len();
            sizes.push(size);
            files.push(file);
            places.push((place, size));
        }
        let (tracks, extents) = arrange(&entries, &names, &sizes)?;
        Ok(Self {
            files,
            places,
            ahead: None,
            tracks,
            extents,
        })
    }

    /// `lba` のセクターが入っている範囲と、ファイルの中の位置。ファイルに入っていない空きは `None`。
    fn find(&self, lba: u32) -> Option<(&Extent, u64)> {
        let next = self.extents.partition_point(|extent| extent.lba <= lba);
        let extent = &self.extents[next.checked_sub(1)?];
        let index = lba - extent.lba;
        let offset = u64::from(index) * extent.layout.size() as u64;
        (index < extent.sectors).then_some((extent, extent.offset + offset))
    }

    /// 全体のセクター数。
    fn end(&self) -> u32 {
        let last = self.tracks.last();
        last.map_or(0, Track::end_lba)
    }
}

impl Disc for DiscImage {
    fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    fn read_sector(&mut self, lba: u32, buffer: &mut [u8; SECTOR_SIZE]) -> io::Result<()> {
        if lba >= self.end() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buffer.fill(0);
        let Some((extent, offset)) = self.find(lba) else {
            return Ok(());
        };
        let (index, layout) = (extent.file, extent.layout);
        if let Some(ahead) = &self.ahead {
            ahead.aim(index, offset);
        }
        let size = layout.size();
        let file = &mut self.files[index];
        file.seek(SeekFrom::Start(offset))?;
        let start = match layout {
            Layout::Whole => 0,
            Layout::DataOnly | Layout::WithoutHeader => HEADER_SIZE,
        };
        file.read_exact(&mut buffer[start..start + size])?;
        if start != 0 {
            let mode = if layout == Layout::DataOnly { 1 } else { 2 };
            buffer[..12].copy_from_slice(&SYNC);
            buffer[12..15].copy_from_slice(&disc_time(lba + LEAD_IN));
            buffer[15] = mode;
        }
        Ok(())
    }

    fn prepare(&mut self, lba: u32) {
        let Some((extent, offset)) = self.find(lba) else {
            return;
        };
        let file = extent.file;
        match &self.ahead {
            Some(ahead) => ahead.aim(file, offset),
            None => self.ahead = Some(Ahead::start(&self.places, file, offset)),
        }
    }

    fn rest(&mut self) {
        self.ahead = None;
    }
}

/// 目次に書かれたファイルの場所。
///
/// 名前の文字の種類が違うと読めないことがある。ファイルが1つなら、目次と同じ名前のものを探す。
fn locate(sheet: &Path, name: &str, is_only: bool) -> PathBuf {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let written = [sheet.with_file_name(name), sheet.with_file_name(base)];
    let same_name = is_only.then(|| sheet.with_extension("bin"));
    let fallback = written[1].clone();
    written
        .into_iter()
        .chain(same_name)
        .find(|path| path.is_file())
        .unwrap_or(fallback)
}

/// 空白で分ける。「"」で囲まれたところは、1つにまとめる。
fn words(line: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut rest = line.trim_start();
    while !rest.is_empty() {
        let (word, next) = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
        };
        words.push(word);
        rest = next.trim_start();
    }
    words
}

/// FILE の行の、名前と種類。「"」で囲まれていない名前には、空白が入っていることがある。
fn file_and_kind(line: &str) -> Option<(&str, &str)> {
    let (_, rest) = line.trim().split_once(char::is_whitespace)?;
    let rest = rest.trim_start();
    let (name, kind) = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
        None => rest.rsplit_once(char::is_whitespace).unwrap_or((rest, "")),
    };
    let kind = kind.split_whitespace().next().unwrap_or("BINARY");
    Some((name.trim_end(), kind))
}

/// 「分:秒:番号」を、セクター数にする。
fn sectors(text: &str) -> Option<u32> {
    let mut parts = text.split(':').map(|part| part.parse::<u32>().ok());
    let (minutes, seconds, rest) = (parts.next()??, parts.next()??, parts.next()??);
    let is_valid = minutes < 100 && seconds < 60 && rest < SECTORS_PER_SECOND;
    (parts.next().is_none() && is_valid)
        .then_some((minutes * 60 + seconds) * SECTORS_PER_SECOND + rest)
}

/// 目次を読み、ファイルの名前とトラックを返す。
fn parse(sheet: &str) -> Result<(Vec<String>, Vec<Entry>), DiscError> {
    let mut files: Vec<String> = Vec::new();
    let mut entries: Vec<Entry> = Vec::new();
    for (index, line) in sheet.trim_start_matches('\u{FEFF}').lines().enumerate() {
        let line_number = index + 1;
        let invalid = |reason| DiscError::Invalid(line_number, reason);
        let words = words(line);
        let Some(command) = words.first() else {
            continue;
        };
        let word = |index: usize| words.get(index).copied();
        let command = command.to_ascii_uppercase();
        let time = |index| {
            word(index)
                .and_then(sectors)
                .ok_or(invalid(text!("cue.bad_time")))
        };
        match command.as_str() {
            "FILE" => {
                let (name, kind) = file_and_kind(line).ok_or(invalid(text!("cue.no_file_name")))?;
                if !kind.eq_ignore_ascii_case("BINARY") {
                    return Err(DiscError::Unsupported(line_number, kind.to_owned()));
                }
                // 1つのファイルでも、トラックごとに書かれていることがある。
                if files.last().is_none_or(|last| last != name) {
                    files.push(name.to_owned());
                }
            }
            "TRACK" => {
                let number = word(1)
                    .and_then(|number| number.parse().ok())
                    .filter(|number| (1..=99).contains(number))
                    .ok_or(invalid(text!("cue.bad_track")))?;
                if entries.last().is_some_and(|last| last.number >= number) {
                    return Err(invalid(text!("cue.track_order")));
                }
                let kind = word(2).unwrap_or_default().to_ascii_uppercase();
                let (kind, layout) = match kind.as_str() {
                    "AUDIO" => (TrackKind::Audio, Layout::Whole),
                    "MODE1/2352" | "MODE2/2352" | "CDI/2352" => (TrackKind::Data, Layout::Whole),
                    "MODE1/2048" => (TrackKind::Data, Layout::DataOnly),
                    "MODE2/2336" | "CDI/2336" => (TrackKind::Data, Layout::WithoutHeader),
                    _ => return Err(DiscError::Unsupported(line_number, kind)),
                };
                entries.push(Entry {
                    file: files
                        .len()
                        .checked_sub(1)
                        .ok_or(invalid(text!("cue.no_file")))?,
                    number,
                    kind,
                    layout,
                    pregap: 0,
                    postgap: 0,
                    gap_start: None,
                    start: None,
                });
            }
            "PREGAP" | "POSTGAP" | "INDEX" => {
                let entry = entries.last_mut().ok_or(invalid(text!("cue.no_track")))?;
                match (command.as_str(), word(1).and_then(|n| n.parse().ok())) {
                    ("PREGAP", _) => entry.pregap = time(1)?,
                    ("POSTGAP", _) => entry.postgap = time(1)?,
                    (_, Some(0)) => entry.gap_start = Some(time(2)?),
                    (_, Some(1)) => entry.start = Some(time(2)?),
                    // 曲の中の区切り。使うゲームは無い。
                    (_, Some(2..=99)) => {}
                    _ => return Err(invalid(text!("cue.bad_index"))),
                }
                let is_ordered = entry.gap_start <= entry.start || entry.start.is_none();
                if !is_ordered {
                    return Err(invalid(text!("cue.index_order")));
                }
            }
            // 題名や注釈など。
            _ => {}
        }
    }
    if entries.is_empty() {
        return Err(DiscError::Empty);
    }
    let line_count = sheet.lines().count();
    let mut end = (0, 0);
    for entry in &entries {
        let invalid = |reason| DiscError::Invalid(line_count, reason);
        let start = entry.start.ok_or(invalid(text!("cue.no_start")))?;
        let first = (entry.file, entry.gap_start.unwrap_or(start));
        if first < end {
            return Err(invalid(text!("cue.position_order")));
        }
        end = (entry.file, start);
    }
    Ok((files, entries))
}

/// トラックを、ディスクの上の番号に並べる。`names` と `sizes` は、ファイルの名前と大きさ。
fn arrange(
    entries: &[Entry],
    names: &[String],
    sizes: &[u64],
) -> Result<(Vec<Track>, Vec<Extent>), DiscError> {
    let mut tracks = Vec::new();
    let mut extents: Vec<Extent> = Vec::new();
    let mut lba = 0;
    // いま見ているファイルと、読み終えた位置（セクター数とバイト）。
    let (mut file, mut position, mut offset) = (0, 0, 0);
    for (index, entry) in entries.iter().enumerate() {
        let start = entry.start.unwrap_or_default();
        let size = entry.layout.size() as u64;
        if entry.file != file {
            (file, position, offset) = (entry.file, 0, 0);
        }
        // 1つ目のトラックの前の空きは、いつもある2秒のこと。番号は、その後ろから数える。
        if index == 0 {
            (position, offset) = (start, u64::from(start) * size);
        } else {
            lba += entry.pregap;
        }
        // 前のトラックが無いのに空いているところも、このトラックの前の空きとして数える。
        let before = start - position;
        if offset + u64::from(before + 1) * size > sizes[file] {
            return Err(DiscError::Truncated {
                file: names[file].clone(),
                track: entry.number,
            });
        }
        let next = entries.get(index + 1).filter(|next| next.file == file);
        let sectors = match next {
            Some(next) => next.gap_start.or(next.start).unwrap_or_default() - position,
            None => (sizes[file].saturating_sub(offset) / size) as u32,
        };
        extents.push(Extent {
            lba,
            sectors,
            layout: entry.layout,
            file,
            offset,
        });
        tracks.push(Track {
            number: entry.number,
            kind: entry.kind,
            start_lba: lba + before,
            sectors: sectors - before + entry.postgap,
        });
        lba += sectors + entry.postgap;
        position += sectors;
        offset += u64::from(sectors) * size;
    }
    Ok((tracks, extents))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_test_support::TestFolder;

    /// セクターごとに、番号を中身にしたファイル。
    fn write_sectors(path: &Path, count: u32, size: usize) {
        let data: Vec<u8> = (0..count)
            .flat_map(|index| vec![index as u8 + 1; size])
            .collect();
        fs::write(path, data).unwrap();
    }

    fn open(folder: &TestFolder, sheet: &str) -> Result<DiscImage, DiscError> {
        let path = folder.path().join("game.cue");
        fs::write(&path, sheet).unwrap();
        DiscImage::open(&path)
    }

    fn read(disc: &mut DiscImage, lba: u32) -> [u8; SECTOR_SIZE] {
        let mut buffer = [0xAA; SECTOR_SIZE];
        disc.read_sector(lba, &mut buffer).unwrap();
        buffer
    }

    fn track(number: u8, kind: TrackKind, start_lba: u32, sectors: u32) -> Track {
        Track {
            number,
            kind,
            start_lba,
            sectors,
        }
    }

    /// 棚で調べるだけのときは、先に読まない。遊んでいる間は、ゲームが読む場所についていく。
    #[test]
    fn reading_ahead_follows_the_game() {
        let folder = TestFolder::new();
        for name in ["a.bin", "b.bin"] {
            write_sectors(&folder.path().join(name), 10, SECTOR_SIZE);
        }
        let sheet = r#"
            FILE "a.bin" BINARY
              TRACK 01 MODE2/2352
                INDEX 01 00:00:00
            FILE "b.bin" BINARY
              TRACK 02 AUDIO
                PREGAP 00:00:03
                INDEX 01 00:00:00
        "#;
        let mut disc = open(&folder, sheet).unwrap();
        let aim = |disc: &DiscImage| disc.ahead.as_ref().map(Ahead::aimed);
        assert_eq!(read(&mut disc, 4), [5; SECTOR_SIZE]);
        // ファイルに入っていない空きと、終わりの後ろ。
        disc.prepare(11);
        disc.prepare(1000);
        assert_eq!(aim(&disc), None);
        disc.prepare(2);
        assert_eq!(aim(&disc), Some(0));
        disc.prepare(13);
        assert_eq!(aim(&disc), Some(1));
        assert_eq!(read(&mut disc, 2), [3; SECTOR_SIZE]);
        assert_eq!(aim(&disc), Some(0));
        assert_eq!(read(&mut disc, 14), [2; SECTOR_SIZE]);
        assert_eq!(aim(&disc), Some(1));
        disc.rest();
        assert_eq!(aim(&disc), None);
        assert_eq!(read(&mut disc, 13), [1; SECTOR_SIZE]);
    }

    #[test]
    fn one_file_holds_data_and_audio() {
        let folder = TestFolder::new();
        write_sectors(&folder.path().join("a b.bin"), 20, SECTOR_SIZE);
        let sheet = r#"
            REM comment
            FILE "a b.bin" BINARY
              TRACK 01 MODE2/2352
                INDEX 01 00:00:00
              TRACK 02 AUDIO
                PREGAP 00:00:03
                INDEX 01 00:00:10
              TRACK 03 AUDIO
                INDEX 00 00:00:15
                INDEX 01 00:00:17
        "#;
        let mut disc = open(&folder, sheet).unwrap();
        assert_eq!(
            disc.tracks(),
            [
                track(1, TrackKind::Data, 0, 10),
                track(2, TrackKind::Audio, 13, 5),
                track(3, TrackKind::Audio, 20, 3),
            ]
        );
        // 前の空きのうち、ファイルに入っていないところは無音。
        for (lba, expected) in [(0, 1), (9, 10), (10, 0), (12, 0), (13, 11), (18, 16)] {
            assert_eq!(read(&mut disc, lba), [expected; SECTOR_SIZE], "{lba}");
        }
        assert_eq!(read(&mut disc, 22), [20; SECTOR_SIZE]);
        let mut buffer = [0; SECTOR_SIZE];
        assert!(disc.read_sector(23, &mut buffer).is_err());
    }

    #[test]
    fn every_track_can_have_its_own_file() {
        let folder = TestFolder::new();
        write_sectors(&folder.path().join("1.bin"), 4, SECTOR_SIZE);
        write_sectors(&folder.path().join("2.bin"), 6, SECTOR_SIZE);
        let sheet = "FILE 1.bin BINARY\r\nTRACK 1 MODE2/2352\r\nINDEX 1 00:00:00\r\n\
            FILE \"C:\\cd\\2.bin\" BINARY\r\nTRACK 2 AUDIO\r\n\
            INDEX 0 00:00:00\r\nINDEX 1 00:00:02\r\n";
        let mut disc = open(&folder, sheet).unwrap();
        assert_eq!(
            disc.tracks(),
            [
                track(1, TrackKind::Data, 0, 4),
                track(2, TrackKind::Audio, 6, 4)
            ]
        );
        assert_eq!(read(&mut disc, 3)[0], 4);
        assert_eq!(read(&mut disc, 4)[0], 1);
        assert_eq!(read(&mut disc, 9)[0], 6);
    }

    #[test]
    fn missing_parts_of_sectors_are_made() {
        let folder = TestFolder::new();
        for (kind, size, mode) in [("MODE1/2048", 2048, 1), ("MODE2/2336", 2336, 2)] {
            write_sectors(&folder.path().join("game.bin"), 2, size);
            // 名前が違っていても、目次と同じ名前のファイルを使う。
            let sheet = format!("FILE \"違う.bin\" BINARY\nTRACK 01 {kind}\nINDEX 01 00:00:00");
            let mut disc = open(&folder, &sheet).unwrap();
            assert_eq!(disc.tracks(), [track(1, TrackKind::Data, 0, 2)]);
            let sector = read(&mut disc, 1);
            assert_eq!(sector[..12], SYNC);
            assert_eq!(sector[12..16], [0x00, 0x02, 0x01, mode]);
            assert_eq!(sector[16..16 + size], vec![2; size]);
            assert!(sector[16 + size..].iter().all(|byte| *byte == 0));
        }
    }

    #[test]
    fn numbers_start_after_the_first_gap() {
        let folder = TestFolder::new();
        write_sectors(&folder.path().join("a.bin"), 160, SECTOR_SIZE);
        let sheet = "FILE a.bin BINARY\nTRACK 01 MODE2/2352\n\
            INDEX 00 00:00:00\nINDEX 01 00:02:00\n\
            TRACK 02 AUDIO\nINDEX 01 00:02:04";
        let mut disc = open(&folder, sheet).unwrap();
        assert_eq!(
            disc.tracks(),
            [
                track(1, TrackKind::Data, 0, 4),
                track(2, TrackKind::Audio, 4, 6)
            ]
        );
        assert_eq!(read(&mut disc, 0)[0], 151);
        assert_eq!(read(&mut disc, 9)[0], 160);
    }

    #[test]
    fn names_without_quotes_can_have_spaces() {
        let folder = TestFolder::new();
        let track = "TRACK 01 AUDIO\nINDEX 01 00:00:00";
        write_sectors(&folder.path().join("my  game.bin"), 1, SECTOR_SIZE);
        write_sectors(&folder.path().join("b.bin"), 2, SECTOR_SIZE);
        for (file, sectors) in [
            ("FILE my  game.bin BINARY", 1),
            ("  file\tmy  game.bin   binary ", 1),
            ("FILE \"my  game.bin\"", 1),
            ("FILE b.bin", 2),
        ] {
            let disc = open(&folder, &format!("{file}\n{track}")).unwrap();
            assert_eq!(disc.tracks()[0].sectors, sectors, "{file}");
        }
    }

    #[test]
    fn one_file_can_be_written_for_every_track() {
        let folder = TestFolder::new();
        write_sectors(&folder.path().join("game.bin"), 10, SECTOR_SIZE);
        // 名前が違っていても、1つのファイルとして探す。
        let sheet = "FILE \"違う.bin\" BINARY\nTRACK 01 MODE2/2352\nINDEX 01 00:00:00\n\
            FILE \"違う.bin\" BINARY\nTRACK 02 AUDIO\n\
            INDEX 00 00:00:04\nINDEX 01 00:00:06";
        let mut disc = open(&folder, sheet).unwrap();
        assert_eq!(
            disc.tracks(),
            [
                track(1, TrackKind::Data, 0, 4),
                track(2, TrackKind::Audio, 6, 4)
            ]
        );
        assert_eq!(read(&mut disc, 6)[0], 7);
    }

    #[test]
    fn files_that_end_too_early_are_refused() {
        let folder = TestFolder::new();
        let sheet = "FILE a.bin BINARY\nTRACK 01 MODE2/2352\nINDEX 01 00:00:00\n\
            TRACK 02 AUDIO\nINDEX 00 00:00:02\nINDEX 01 00:00:04";
        for (sectors, expected) in [
            (0, Some("Track 1 ")),
            (2, Some("Track 2 ")),
            (4, Some("Track 2 ")),
            (5, None),
        ] {
            write_sectors(&folder.path().join("a.bin"), sectors, SECTOR_SIZE);
            let error = open(&folder, sheet).err().map(|error| error.to_string());
            match expected {
                Some(expected) => {
                    let error = error.unwrap();
                    assert!(error.contains("“a.bin” is cut off"), "{error}");
                    assert!(error.contains(expected), "{error}");
                }
                None => assert_eq!(error, None),
            }
        }
    }

    #[test]
    fn broken_sheets_are_explained() {
        let folder = TestFolder::new();
        write_sectors(&folder.path().join("a.bin"), 1, SECTOR_SIZE);
        let start = "FILE a.bin BINARY\nTRACK 01 AUDIO\n";
        for (sheet, expected) in [
            ("".to_owned(), "is empty"),
            ("TRACK 01 AUDIO".to_owned(), "line 1 "),
            ("INDEX 01 00:00:00".to_owned(), "line 1 "),
            ("FILE a.wav WAVE".to_owned(), "“WAVE”"),
            (start.to_owned(), "no start position"),
            (format!("{start}INDEX 01 00:60:00"), "line 3 "),
            (
                format!("{start}INDEX 01 00:00:01\nINDEX 00 00:00:02"),
                "line 4 ",
            ),
            (
                format!("{start}INDEX 01 00:00:05\nTRACK 02 AUDIO\nINDEX 01 00:00:01"),
                "out of order",
            ),
            (
                format!("{start}INDEX 01 00:00:00\nTRACK 01 AUDIO"),
                "line 4 ",
            ),
            (
                "FILE b.bin BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n\
                 FILE c.bin BINARY\nTRACK 02 AUDIO\nINDEX 01 00:00:00"
                    .to_owned(),
                "“b.bin”",
            ),
        ] {
            let error = open(&folder, &sheet).err().unwrap().to_string();
            assert!(error.contains(expected), "{sheet}\n{error}");
        }
    }
}
