//! ドライブの命令。

use std::ops::RangeInclusive;

use super::{
    ACKNOWLEDGE, CLOCKS_PER_SECOND, Drive, ERROR, Later, MODE_AFTER_INIT, MODE_KEEPS_SIZE,
    MODE_WHOLE_SECTOR, Motion, Position, SEEK_CYCLES, SKIP, SPIN_UP_CYCLES, STATUS_ERROR,
    STATUS_SEEK_ERROR, STATUS_SPINNING, Then,
};
use crate::media::position::from_bcd;
use cartbox_core_api::{Track, to_bcd};

const NOP: u8 = 0x01;
const SET_LOCATION: u8 = 0x02;
const PLAY: u8 = 0x03;
const FORWARD: u8 = 0x04;
const BACKWARD: u8 = 0x05;
const READ: u8 = 0x06;
const START_MOTOR: u8 = 0x07;
const STOP: u8 = 0x08;
const PAUSE: u8 = 0x09;
pub const INIT: u8 = 0x0A;
const MUTE: u8 = 0x0B;
const UNMUTE: u8 = 0x0C;
const SET_FILTER: u8 = 0x0D;
const SET_MODE: u8 = 0x0E;
const GET_SETTINGS: u8 = 0x0F;
const GET_DATA_LOCATION: u8 = 0x10;
const GET_LOCATION: u8 = 0x11;
const SET_SESSION: u8 = 0x12;
const GET_TRACKS: u8 = 0x13;
const GET_TRACK_START: u8 = 0x14;
const SEEK_DATA: u8 = 0x15;
const SEEK: u8 = 0x16;
const TEST: u8 = 0x19;
const IDENTIFY: u8 = 0x1A;
const READ_STREAM: u8 = 0x1B;
const RESET: u8 = 0x1C;
pub const READ_CONTENTS: u8 = 0x1E;

/// 失敗の理由。
const INVALID_VALUE: u8 = 0x10;
const WRONG_COUNT: u8 = 0x20;
const INVALID_COMMAND: u8 = 0x40;
const NOT_READY: u8 = 0x80;

/// 2つ目の答えまでの時間。
const INIT_CYCLES: u64 = 476_000;
pub const PAUSE_CYCLES: u64 = 1_030_000;
/// もう止まっているときの時間。
const STILL_CYCLES: u64 = 7_600;
const IDENTIFY_CYCLES: u64 = 18_944;
/// 1倍速と2倍速で回っているときに、止まるまでの時間。
const STOP_CYCLES: [u64; 2] = [13_863_000, 25_845_000];
const READ_CONTENTS_CYCLES: u64 = CLOCKS_PER_SECOND;

/// 最初にする命令のあとの場所。中身の始まりの、少し前。
const START: Position = Position(143);

/// ドライブを動かしている部品の、日付と版。
const VERSION: [u8; 4] = [0x95, 0x07, 0x24, 0xC1];

/// 命令に付ける材料の数。知らない命令は `None`。
fn parameter_counts(command: u8) -> Option<RangeInclusive<usize>> {
    Some(match command {
        SET_LOCATION => 3..=3,
        PLAY => 0..=1,
        SET_FILTER => 2..=2,
        SET_MODE | SET_SESSION | GET_TRACK_START => 1..=1,
        TEST => 1..=16,
        RESET => 0..=16,
        NOP..=GET_SETTINGS | GET_DATA_LOCATION..=SEEK | IDENTIFY | READ_STREAM | READ_CONTENTS => {
            0..=0
        }
        _ => return None,
    })
}

/// ディスクが入って、目次を読み終わるまで使えないか。
fn needs_disc(command: u8) -> bool {
    matches!(
        command,
        SET_LOCATION..=PAUSE | MUTE..=SET_FILTER | GET_DATA_LOCATION..=SEEK | IDENTIFY | READ_STREAM
    )
}

/// 前の命令の、まだ出していない2つ目の答えを消すか。
pub fn replaces_answer(command: u8) -> bool {
    matches!(
        command,
        PLAY | READ
            | STOP
            | PAUSE
            | SET_SESSION
            | SEEK_DATA
            | SEEK
            | IDENTIFY
            | READ_STREAM
            | READ_CONTENTS
    )
}

impl Drive {
    pub(super) fn execute(&mut self, command: u8, now: u64) {
        let parameters = self.port.take_parameters();
        // 終わらないうちにもう一度頼まれると、答えも返さない。
        if command == INIT && matches!(self.later, Some((Later::Initialized, _))) {
            return;
        }
        let status = self.status();
        match self.perform(command, &parameters, now) {
            Ok(answer) => self.port.send(ACKNOWLEDGE, &answer),
            Err(reason) => self.port.send(ERROR, &[status | STATUS_ERROR, reason]),
        }
    }

    /// 1つ目の答えか、失敗の理由を返す。
    fn perform(&mut self, command: u8, parameters: &[u8], now: u64) -> Result<Vec<u8>, u8> {
        let counts = parameter_counts(command).ok_or(INVALID_COMMAND)?;
        if !counts.contains(&parameters.len()) {
            return Err(WRONG_COUNT);
        }
        let is_ready = self.inserted.is_some() && !matches!(self.motion, Motion::SpinningUp { .. });
        if needs_disc(command) && !is_ready {
            return Err(NOT_READY);
        }
        // ほとんどの命令は、する前の状態だけを答える。
        let status = self.status();
        match (command, parameters) {
            // ふたが開いた印は、閉じたあとの、この命令で消える。
            (NOP, _) => self.was_opened &= self.inserted.is_none(),
            (SET_LOCATION, &[minutes, seconds, sectors]) => {
                let target = Position::from_time([minutes, seconds, sectors]);
                self.target = Some(target.ok_or(INVALID_VALUE)?);
            }
            (PLAY, _) => self.start_playing(parameters.first().copied(), now)?,
            (FORWARD | BACKWARD, _) => match &mut self.motion {
                Motion::Playing { step, .. } => {
                    *step = if command == FORWARD { SKIP } else { -SKIP };
                }
                _ => return Err(NOT_READY),
            },
            (READ | READ_STREAM, _) => {
                let is_reading = matches!(
                    self.motion,
                    Motion::Reading { .. }
                        | Motion::Seeking {
                            then: Then::Read,
                            ..
                        }
                );
                if self.target.is_some() || !is_reading {
                    self.seek(self.destination(), Then::Read, now);
                }
            }
            // もう回っているときの失敗は、材料の数が違うときと同じ番号になる。
            (START_MOTOR, _) if self.is_spinning => return Err(WRONG_COUNT),
            (START_MOTOR, _) => {
                self.halt();
                let end = now + SPIN_UP_CYCLES;
                self.motion = Motion::SpinningUp { end };
                self.later = Some((Later::Finished, end));
            }
            (STOP, _) => {
                self.halt();
                let cycles = if self.is_spinning {
                    STOP_CYCLES[usize::from(self.is_fast())]
                } else {
                    STILL_CYCLES
                };
                self.later = Some((Later::Stopped, now + cycles));
                return Ok(vec![self.status()]);
            }
            (PAUSE, _) => {
                let cycles = if self.motion == Motion::Still {
                    STILL_CYCLES
                } else {
                    PAUSE_CYCLES
                };
                if let Motion::Seeking { target, .. } = self.motion {
                    self.position = target;
                }
                self.halt();
                self.later = Some((Later::Paused, now + cycles));
            }
            (INIT, _) => {
                self.initialize();
                self.is_spinning = self.inserted.is_some();
                if self.header.is_some() {
                    self.load(START);
                }
                self.later = Some((Later::Initialized, now + INIT_CYCLES));
            }
            (MUTE | UNMUTE, _) => self.sound.is_muted = command == MUTE,
            (SET_FILTER, &[file, channel]) => self.filter = [file, channel],
            (SET_MODE, &[mode]) => self.set_mode(mode),
            (GET_SETTINGS, _) => {
                let [file, channel] = self.filter;
                return Ok(vec![status, self.mode, 0, file, channel]);
            }
            (GET_DATA_LOCATION, _) => {
                let is_seeking = matches!(self.motion, Motion::Seeking { .. });
                let header = self.header.filter(|_| !is_seeking && self.is_spinning);
                return Ok(header.ok_or(NOT_READY)?.to_vec());
            }
            (GET_LOCATION, _) => {
                if !self.is_spinning {
                    return Err(NOT_READY);
                }
                let place = self.contents.place(self.position);
                let mut answer = vec![place.track, place.index];
                answer.extend(place.relative.time());
                answer.extend(self.position.time());
                return Ok(answer);
            }
            (SET_SESSION, &[0]) => return Err(INVALID_VALUE),
            (SET_SESSION, _)
                if matches!(self.motion, Motion::Reading { .. } | Motion::Playing { .. }) =>
            {
                return Err(NOT_READY);
            }
            // 1枚に1回しか書かれていないディスクだけを扱う。
            (SET_SESSION, &[1]) => {
                let target = Position::from_lba(0);
                self.seek(target, Then::Finish { needs_data: false }, now);
            }
            (SET_SESSION, _) => {
                self.halt();
                let failed = Later::Failed {
                    status: STATUS_SEEK_ERROR,
                    reason: INVALID_COMMAND,
                };
                self.later = Some((failed, now + SEEK_CYCLES));
            }
            (GET_TRACKS, _) => {
                let number = |track: Option<&Track>| track.map_or(0, |track| track.number);
                let (first, last) = (self.contents.first(), self.contents.last());
                return Ok(vec![
                    status,
                    to_bcd(number(first).into()),
                    to_bcd(number(last).into()),
                ]);
            }
            (GET_TRACK_START, &[number]) => {
                let start = match from_bcd(number).ok_or(INVALID_VALUE)? {
                    0 => self.contents.end(),
                    number => self.contents.start(number).ok_or(INVALID_VALUE)?,
                };
                let [minutes, seconds, _] = start.time();
                return Ok(vec![status, minutes, seconds]);
            }
            (SEEK_DATA | SEEK, _) => {
                let needs_data = command == SEEK_DATA;
                let target = self.destination();
                self.seek(target, Then::Finish { needs_data }, now);
            }
            (TEST, &[function, ..]) => return self.test(function),
            (IDENTIFY, _) => self.later = Some((Later::Identified, now + IDENTIFY_CYCLES)),
            (RESET, _) => {
                self.initialize();
                self.filter = [0; 2];
                self.header = None;
            }
            (READ_CONTENTS, _) => {
                self.halt();
                self.later = Some((Later::Finished, now + READ_CONTENTS_CYCLES));
            }
            // 材料の数は、上で確かめてある。
            _ => return Err(INVALID_COMMAND),
        }
        Ok(vec![status])
    }

    /// 読み方と場所を、最初に戻す。
    fn initialize(&mut self) {
        self.halt();
        self.set_mode(MODE_AFTER_INIT);
        self.sound.is_muted = false;
        self.target = None;
        self.position = START;
    }

    /// 次に動く先。動いている途中なら、その行き先。
    fn destination(&self) -> Position {
        self.target.unwrap_or(match self.motion {
            Motion::Seeking { target, .. } => target,
            _ => self.position,
        })
    }

    fn set_mode(&mut self, mode: u8) {
        self.mode = mode;
        if mode & MODE_KEEPS_SIZE == 0 {
            self.reads_whole_sector = mode & MODE_WHOLE_SECTOR != 0;
        }
    }

    fn start_playing(&mut self, track: Option<u8>, now: u64) -> Result<(), u8> {
        let track = from_bcd(track.unwrap_or(0)).ok_or(INVALID_VALUE)?;
        let target = if track == 0 {
            self.target
        } else {
            // 無い番号なら、いまのトラックの始めから。
            let current = self.contents.place(self.position).track;
            let current = from_bcd(current).and_then(|current| self.contents.start(current));
            self.contents.start(track).or(current)
        };
        if let Motion::Playing { step, .. } = &mut self.motion
            && target.is_none()
        {
            // 早送りや早戻しをやめる。
            *step = 1;
            return Ok(());
        }
        let is_starting = matches!(
            self.motion,
            Motion::Seeking {
                then: Then::Play,
                ..
            }
        );
        if target.is_none() && is_starting {
            return Ok(());
        }
        let target = target.unwrap_or_else(|| self.destination());
        self.seek(target, Then::Play, now);
        Ok(())
    }

    /// 部品を調べる命令。ゲームが使うものだけに答える。
    fn test(&self, function: u8) -> Result<Vec<u8>, u8> {
        match function {
            // 地域の文字を読み始める命令と、読んだ回数。改造した本体を見つけるために使われる。
            0x04 => Ok(vec![self.status() | STATUS_SPINNING]),
            0x05 => Ok(vec![0, 0]),
            0x20 => Ok(VERSION.to_vec()),
            0x21 => Ok(vec![u8::from(self.inserted.is_none()) << 1]),
            0x22 => Ok(b"for Japan".to_vec()),
            _ => Err(INVALID_VALUE),
        }
    }
}
