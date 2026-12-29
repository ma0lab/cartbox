//! テストのために、その場で作るディスク。

use std::collections::BTreeMap;
use std::io;

use cartbox_core_api::{DATA_SIZE, Disc, LEAD_IN, SECTOR_SIZE, Track, TrackKind, disc_time};

const DATA_START: usize = 24;

/// 書いていないところは0のディスク。
pub struct TestDisc {
    tracks: Vec<Track>,
    data: BTreeMap<u32, Vec<u8>>,
    /// セクターの種類を表す4バイト。
    marks: BTreeMap<u32, [u8; 4]>,
}

impl TestDisc {
    /// 長さが `sectors` の、データのトラックが1つあるディスク。
    pub fn new(sectors: u32) -> Self {
        let mut disc = Self {
            tracks: Vec::new(),
            data: BTreeMap::new(),
            marks: BTreeMap::new(),
        };
        disc.add_track(TrackKind::Data, 0, sectors);
        disc
    }

    /// `gap` セクターあけて、トラックを足す。
    pub fn add_track(&mut self, kind: TrackKind, gap: u32, sectors: u32) {
        let last = self.tracks.last();
        let end = last.map_or(0, Track::end_lba);
        self.tracks.push(Track {
            number: self.tracks.len() as u8 + 1,
            kind,
            start_lba: end + gap,
            sectors,
        });
    }

    /// `lba` から続けて、データを書く。音楽のトラックでは、音をそのまま書く。
    pub fn write(&mut self, lba: u32, data: &[u8]) {
        for (lba, part) in (lba..).zip(data.chunks(DATA_SIZE)) {
            self.data.insert(lba, part.to_vec());
        }
    }

    /// セクターの種類を表す4バイトを書く。
    pub fn mark(&mut self, lba: u32, mark: [u8; 4]) {
        self.marks.insert(lba, mark);
    }
}

impl Disc for TestDisc {
    fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    fn read_sector(&mut self, lba: u32, buffer: &mut [u8; SECTOR_SIZE]) -> io::Result<()> {
        buffer.fill(0);
        let mut tracks = self.tracks.iter();
        let track = tracks.find(|track| (track.start_lba..track.end_lba()).contains(&lba));
        let data = self.data.get(&lba);
        match track.map(|track| track.kind) {
            Some(TrackKind::Data) => {}
            Some(TrackKind::Audio) => {
                if let Some(data) = data {
                    buffer[..data.len()].copy_from_slice(data);
                }
                return Ok(());
            }
            None => return Ok(()),
        }
        buffer[1..11].fill(0xFF);
        buffer[12..15].copy_from_slice(&disc_time(lba + LEAD_IN));
        buffer[15] = 2;
        let mark = self.marks.get(&lba).copied().unwrap_or([0, 0, 8, 0]);
        buffer[16..20].copy_from_slice(&mark);
        buffer[20..24].copy_from_slice(&mark);
        if let Some(data) = data {
            buffer[DATA_START..DATA_START + data.len()].copy_from_slice(data);
        }
        Ok(())
    }
}
