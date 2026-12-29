//! ディスクの上の位置。

use cartbox_core_api::{LEAD_IN, SECTORS_PER_SECOND, Track, TrackKind, disc_time, to_bcd};

/// 中身が終わったあとに続く、何も無い部分のトラックの番号。
const LEAD_OUT_TRACK: u8 = 0xAA;

/// `to_bcd` の逆。10進数の形でなければ `None`。
pub fn from_bcd(value: u8) -> Option<u32> {
    let (high, low) = (value >> 4, value & 0xF);
    (high < 10 && low < 10).then(|| u32::from(high) * 10 + u32::from(low))
}

/// ディスクの先頭から数えた、セクターの番号。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position(pub u32);

impl Position {
    /// `lba` は、先頭のトラックの始まりを0とした番号。
    pub fn from_lba(lba: u32) -> Self {
        Self(lba + LEAD_IN)
    }

    /// 先頭のトラックより前なら `None`。
    pub fn lba(self) -> Option<u32> {
        self.0.checked_sub(LEAD_IN)
    }

    /// 分・秒・その中の番号から。
    pub fn from_time(time: [u8; 3]) -> Option<Self> {
        let [minutes, seconds, sectors] = time.map(from_bcd);
        let (minutes, seconds, sectors) = (minutes?, seconds?, sectors?);
        (seconds < 60 && sectors < SECTORS_PER_SECOND).then_some(Self(
            (minutes * 60 + seconds) * SECTORS_PER_SECOND + sectors,
        ))
    }

    pub fn time(self) -> [u8; 3] {
        disc_time(self.0)
    }
}

/// ある位置の、トラックの中での場所。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    /// トラックの番号。10進数の2桁を、4ビットずつに入れてある。
    pub track: u8,
    /// トラックの前の空きなら0。
    pub index: u8,
    /// トラックの始まりからの長さ。前の空きでは、始まりまでの長さ。
    pub relative: Position,
    pub kind: TrackKind,
}

/// ディスクの目次。
#[derive(Debug, Clone, Default)]
pub struct Contents(Vec<Track>);

impl Contents {
    /// `tracks` は、1つ以上のトラックを順に並べたもの。
    pub fn new(tracks: &[Track]) -> Self {
        Self(tracks.to_vec())
    }

    pub fn first(&self) -> Option<&Track> {
        self.0.first()
    }

    pub fn last(&self) -> Option<&Track> {
        self.0.last()
    }

    /// `number` 番のトラックの始まり。
    pub fn start(&self, number: u32) -> Option<Position> {
        let track = self.0.iter().find(|track| track.number == number as u8)?;
        Some(Position::from_lba(track.start_lba))
    }

    /// 最後のトラックの終わり。
    pub fn end(&self) -> Position {
        let last = self.0.last();
        Position::from_lba(last.map_or(0, Track::end_lba))
    }

    pub fn place(&self, position: Position) -> Place {
        let end = self.end();
        if position >= end {
            return Place {
                track: LEAD_OUT_TRACK,
                index: 1,
                relative: Position(position.0 - end.0),
                kind: self.0.last().map_or(TrackKind::Data, |track| track.kind),
            };
        }
        let end_of = |track: &Track| Position::from_lba(track.end_lba());
        let track = self.0.iter().find(|track| position < end_of(track));
        let track = track.expect("終わりより前の位置には、トラックがある");
        let start = Position::from_lba(track.start_lba);
        Place {
            track: to_bcd(track.number.into()),
            index: u8::from(position >= start),
            relative: Position(position.0.abs_diff(start.0)),
            kind: track.kind,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_decimal_digits() {
        let position = Position::from_time([0x12, 0x34, 0x56]).unwrap();
        assert_eq!(position, Position((12 * 60 + 34) * 75 + 56));
        assert_eq!(position.time(), [0x12, 0x34, 0x56]);
        assert_eq!(Position::from_lba(0).time(), [0, 2, 0]);
        for time in [[0, 0x60, 0], [0, 0, 0x75], [0x0A, 0, 0], [0, 0xA0, 0]] {
            assert_eq!(Position::from_time(time), None);
        }
    }

    #[test]
    fn gaps_belong_to_the_next_track() {
        let track = |number, kind, start_lba, sectors| Track {
            number,
            kind,
            start_lba,
            sectors,
        };
        let contents = Contents::new(&[
            track(1, TrackKind::Data, 0, 10),
            track(2, TrackKind::Audio, 15, 5),
        ]);
        for (position, track, index, relative) in [
            (0, 0x01, 0, 150),
            (149, 0x01, 0, 1),
            (150, 0x01, 1, 0),
            (159, 0x01, 1, 9),
            (160, 0x02, 0, 5),
            (165, 0x02, 1, 0),
            (170, 0xAA, 1, 0),
            (180, 0xAA, 1, 10),
        ] {
            let place = contents.place(Position(position));
            assert_eq!((place.track, place.index), (track, index), "{position}");
            assert_eq!(place.relative, Position(relative), "{position}");
        }
    }
}
