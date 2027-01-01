//! CD のドライブ。
//!
//! 命令を受け取ると、決まった時間のあとに答えと割り込みを返す。読み始めると、続きのセクターを
//! 一定の速さで送り続ける。CPU が受け取らないうちに次が届くと、古いものは無くなる。

mod command;
mod port;
mod position;
mod sound;

use crate::CLOCKS_PER_SECOND;
use cartbox_core_api::{DATA_SIZE, Disc, LEAD_IN, SECTOR_SIZE, SECTORS_PER_SECOND, TrackKind};
use port::{Port, Request};
use position::{Contents, Position};
use sound::Sound;

/// 命令が届いてから、答えるまでの時間。ここから [`SEEK_CYCLES`] までは、ps1-tests の
/// cdrom/timing で実機が出した範囲に入るようにした。
const COMMAND_CYCLES: u64 = 40_000;
const INIT_COMMAND_CYCLES: u64 = 75_000;
/// すぐ近くへ動く時間。
const SEEK_CYCLES: u64 = 450_000;
/// 1セクター分遠くへ動くごとに増える時間。端から端までで、0.6秒ほどになる。
const SEEK_CYCLES_PER_SECTOR: u64 = 60;
/// 回り始めて、目次を読み終えるまでの時間。
const SPIN_UP_CYCLES: u64 = CLOCKS_PER_SECOND;
/// 割り込みが確かめられてから、次の割り込みを出すまでの、最も短い時間。
const REST_CYCLES: u64 = 4_000;

/// 割り込みの種類。
const DATA_READY: u8 = 1;
const COMPLETE: u8 = 2;
const ACKNOWLEDGE: u8 = 3;
const DATA_END: u8 = 4;
const ERROR: u8 = 5;

/// 答えの先頭に付く、ドライブの状態。
const STATUS_ERROR: u8 = 1 << 0;
const STATUS_SPINNING: u8 = 1 << 1;
const STATUS_SEEK_ERROR: u8 = 1 << 2;
const STATUS_DENIED: u8 = 1 << 3;
const STATUS_OPENED: u8 = 1 << 4;
const STATUS_READING: u8 = 1 << 5;
const STATUS_SEEKING: u8 = 1 << 6;
const STATUS_PLAYING: u8 = 1 << 7;

/// 失敗の理由。
const SEEK_FAILED: u8 = 0x04;
const DOOR_OPENED: u8 = 0x08;

/// 読み方の設定。
const MODE_READS_AUDIO: u8 = 1 << 0;
const MODE_PAUSES_AT_END: u8 = 1 << 1;
const MODE_REPORTS: u8 = 1 << 2;
const MODE_FILTERS: u8 = 1 << 3;
/// セクターの大きさの設定を、前のままにする。
const MODE_KEEPS_SIZE: u8 = 1 << 4;
const MODE_WHOLE_SECTOR: u8 = 1 << 5;
/// 圧縮された音のセクターを、CPU ではなく音の部品へ送る。
const MODE_SENDS_SOUND: u8 = 1 << 6;
const MODE_IS_FAST: u8 = 1 << 7;
/// 最初にする命令のあとの設定。
const MODE_AFTER_INIT: u8 = MODE_WHOLE_SECTOR;

/// セクターの中の、番地と種類、その続きの情報の場所。
const HEADER: usize = 12;
const HEADER_SIZE: usize = 8;
const KIND: usize = 15;
const FILE: usize = 16;
const CHANNEL: usize = 17;
const FLAGS: usize = 18;
/// 続きの情報のうち、時間に合わせて流す音の印。
const IS_STREAMED_SOUND: u8 = 0x44;
/// ディスクの種類が書かれているセクター。
const LICENSE_LBA: u32 = 4;
/// 中身が終わったあとの、読める長さ。
const LEAD_OUT_SECTORS: u32 = 4 * 60 * SECTORS_PER_SECOND;
/// 早送りと早戻しで、一度に飛ばすセクター数。
const SKIP: i64 = 10;

type SectorData = Box<[u8; SECTOR_SIZE]>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// 命令が終わったことを知らせる。データのトラックだけに動けるか。
    Finish {
        needs_data: bool,
    },
    Read,
    Play,
}

/// ディスクの動き。時刻は、次に何かが起きるとき。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Motion {
    Still,
    SpinningUp {
        end: u64,
    },
    Seeking {
        target: Position,
        end: u64,
        then: Then,
    },
    Reading {
        next: Position,
        time: u64,
    },
    /// `track` は、鳴らし始めたトラック。`step` は、一度に進むセクター数。
    Playing {
        next: Position,
        time: u64,
        track: u8,
        step: i64,
    },
}

impl Motion {
    fn time(self) -> Option<u64> {
        match self {
            Self::Still => None,
            Self::SpinningUp { end } | Self::Seeking { end, .. } => Some(end),
            Self::Reading { time, .. } | Self::Playing { time, .. } => Some(time),
        }
    }
}

/// 命令の、2つ目の答え。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Later {
    Finished,
    /// 続けて送られた命令があっても、先に出す。
    Paused,
    Initialized,
    Stopped,
    Identified,
    Failed {
        status: u8,
        reason: u8,
    },
}

/// 命令とは別に知らせること。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum News {
    Sector,
    /// 鳴らしている場所。
    Report([u8; 7]),
    End,
}

pub struct Drive {
    discs: Vec<Box<dyn Disc>>,
    /// 入っているディスク。ふたが開いていれば `None`。
    inserted: Option<usize>,
    contents: Contents,
    /// 売られた地域を表す4文字。
    region: [u8; 4],

    port: Port,
    was_signaled: bool,
    /// 届いた命令と、答える時刻。
    command: Option<(u8, u64)>,
    later: Option<(Later, u64)>,
    news: Option<News>,
    /// この時刻まで、次の割り込みを出さない。
    rest_end: u64,

    mode: u8,
    reads_whole_sector: bool,
    /// 受け取る音の、ファイルとチャンネルの番号。
    filter: [u8; 2],
    is_spinning: bool,
    was_opened: bool,
    motion: Motion,
    /// 指定されて、まだ使っていない行き先。
    target: Option<Position>,
    /// 最後に読んだ場所。
    position: Position,
    /// 最後に読んだデータのセクターの、先頭の情報。
    header: Option<[u8; HEADER_SIZE]>,
    /// 最後に読んだセクターと、まだ CPU に知らせていないセクターと、知らせたセクター。
    loaded: SectorData,
    arrived: SectorData,
    reported: SectorData,
    sound: Sound,
}

impl Drive {
    /// 1枚目のディスクが入って、もう回っている状態で始める。
    pub fn new(discs: Vec<Box<dyn Disc>>) -> Self {
        let empty = || Box::new([0; SECTOR_SIZE]);
        let mut drive = Self {
            discs,
            inserted: None,
            contents: Contents::default(),
            region: *b"SCEI",
            port: Port::default(),
            was_signaled: false,
            command: None,
            later: None,
            news: None,
            rest_end: 0,
            mode: MODE_AFTER_INIT,
            reads_whole_sector: true,
            filter: [0; 2],
            is_spinning: false,
            was_opened: false,
            motion: Motion::Still,
            target: None,
            position: Position::default(),
            header: None,
            loaded: empty(),
            arrived: empty(),
            reported: empty(),
            sound: Sound::default(),
        };
        drive.set_disc((!drive.discs.is_empty()).then_some(0));
        drive.is_spinning = drive.inserted.is_some();
        drive
    }

    /// 電源を入れ直す。入っているディスクは、そのままにする。
    pub fn restarted(self) -> Self {
        let inserted = self.inserted;
        let mut drive = Self::new(self.discs);
        drive.set_disc(inserted);
        drive.is_spinning = inserted.is_some();
        drive
    }

    /// ディスクを入れ替える。`None` は、ふたを開けた状態。無い番号のときは `false` を返す。
    pub fn insert(&mut self, index: Option<usize>, now: u64) -> bool {
        if index.is_some_and(|index| index >= self.discs.len()) {
            return false;
        }
        if let Some(inserted) = self.inserted {
            self.discs[inserted].rest();
            self.command = None;
            self.news = None;
            self.is_spinning = false;
            self.was_opened = true;
            self.motion = Motion::Still;
            self.sound.clear();
            let failed = Later::Failed {
                status: STATUS_OPENED | STATUS_ERROR,
                reason: DOOR_OPENED,
            };
            self.later = Some((failed, now + REST_CYCLES));
        }
        self.set_disc(index);
        if index.is_some() {
            let end = now + SPIN_UP_CYCLES;
            self.motion = Motion::SpinningUp { end };
        }
        true
    }

    fn set_disc(&mut self, index: Option<usize>) {
        self.inserted = index;
        self.header = None;
        self.target = None;
        self.position = Position::default();
        self.contents = Contents::default();
        let Some(disc) = index.and_then(|index| self.discs.get_mut(index)) else {
            return;
        };
        self.contents = Contents::new(disc.tracks());
        let mut sector = [0; SECTOR_SIZE];
        let is_read = disc.read_sector(LICENSE_LBA, &mut sector).is_ok();
        let has = |name: &[u8]| is_read && sector.windows(name.len()).any(|part| part == name);
        self.region = if has(b"Entertainment Amer") {
            *b"SCEA"
        } else if has(b"Entertainment Euro") {
            *b"SCEE"
        } else {
            *b"SCEI"
        };
    }

    /// 次に何かが起きる時刻。
    pub fn next_time(&self) -> Option<u64> {
        self.motion
            .time()
            .into_iter()
            .chain(self.answer_time())
            .min()
    }

    /// 届いた命令。Pause の2つ目の答えを消してしまうものは、それを出すまで待たせる。
    fn ready_command(&self) -> Option<(u8, u64)> {
        let is_pausing = matches!(self.later, Some((Later::Paused, _)));
        self.command
            .filter(|(command, _)| !(is_pausing && command::replaces_answer(*command)))
    }

    /// 次に割り込みを出す時刻。前の割り込みが確かめられるまでは出さない。
    fn answer_time(&self) -> Option<u64> {
        if self.port.has_interrupt() {
            return None;
        }
        let command = self.ready_command().map(|(_, time)| time);
        let later = self.later.map(|(_, time)| time);
        let news = self.news.map(|_| 0);
        let time = command.into_iter().chain(later).chain(news).min()?;
        Some(time.max(self.rest_end))
    }

    /// CPU への合図が、無しから有りに変わっていれば、一度だけ `true` を返す。
    pub fn take_request(&mut self) -> bool {
        let is_signaled = self.port.is_signaled();
        let was_signaled = std::mem::replace(&mut self.was_signaled, is_signaled);
        is_signaled && !was_signaled
    }

    /// `now` までに起きることを、順に反映する。
    pub fn advance(&mut self, now: u64) {
        while let Some(time) = self.next_time().filter(|time| *time <= now) {
            if self.motion.time() == Some(time) {
                self.finish_motion(time);
            } else {
                self.answer(time);
            }
        }
    }

    pub fn read(&mut self, register: u32) -> u8 {
        let value = self.port.read(register, self.command.is_some());
        if register == 0 && self.sound.is_streaming() {
            value | port::IS_STREAMING
        } else {
            value
        }
    }

    /// 音の部品へ送る、次の左右のサンプル。
    pub fn next_sound(&mut self) -> [i16; 2] {
        self.sound.next()
    }

    pub fn write(&mut self, register: u32, value: u8, now: u64) {
        match self.port.write(register, value) {
            Some(Request::Command(command)) => {
                let delay = match command {
                    command::INIT | command::READ_CONTENTS => INIT_COMMAND_CYCLES,
                    _ => COMMAND_CYCLES,
                };
                self.command = Some((command, now + delay));
            }
            Some(Request::Acknowledged) => self.rest_end = now + REST_CYCLES,
            Some(Request::Data) => {
                let start = match self.reported[KIND] {
                    _ if self.reads_whole_sector => HEADER,
                    1 => HEADER + 4,
                    _ => HEADER + 12,
                };
                let end = if self.reads_whole_sector {
                    SECTOR_SIZE
                } else {
                    start + DATA_SIZE
                };
                self.port.set_data(&self.reported[start..end]);
            }
            Some(Request::Volume(index)) => self.sound.set_volume(index, value),
            Some(Request::ApplyVolumes) => self.sound.apply(value),
            None => {}
        }
    }

    /// 読めるようにしたセクターの中身が、残っているか。
    pub fn has_data(&self) -> bool {
        self.port.has_data()
    }

    pub fn read_word(&mut self) -> u32 {
        u32::from_le_bytes(std::array::from_fn(|_| self.port.read_data()))
    }

    fn status(&self) -> u8 {
        let motion = match self.motion {
            Motion::Still | Motion::SpinningUp { .. } => 0,
            Motion::Seeking { .. } => STATUS_SEEKING,
            Motion::Reading { .. } => STATUS_READING,
            Motion::Playing { .. } => STATUS_PLAYING,
        };
        let bit = |value: bool, bit: u8| if value { bit } else { 0 };
        motion | bit(self.is_spinning, STATUS_SPINNING) | bit(self.was_opened, STATUS_OPENED)
    }

    fn is_fast(&self) -> bool {
        self.mode & MODE_IS_FAST != 0
    }

    /// 1セクターが届く間隔。
    fn sector_cycles(&self) -> u64 {
        let cycles = CLOCKS_PER_SECOND / u64::from(SECTORS_PER_SECOND);
        if self.is_fast() { cycles / 2 } else { cycles }
    }

    /// 割り込みを1つ出す。
    fn answer(&mut self, time: u64) {
        if let Some((command, _)) = self.ready_command().filter(|(_, due)| *due <= time) {
            self.command = None;
            self.execute(command, time);
        } else if let Some((later, _)) = self.later.take_if(|(_, due)| *due <= time) {
            self.finish_command(later);
        } else if let Some(news) = self.news.take() {
            match news {
                News::Sector => {
                    std::mem::swap(&mut self.arrived, &mut self.reported);
                    self.port.send(DATA_READY, &[self.status()]);
                }
                News::Report([a, b, c, d, e, f, g]) => {
                    let answer = [self.status(), a, b, c, d, e, f, g];
                    self.port.send(DATA_READY, &answer);
                }
                News::End => self.port.send(DATA_END, &[self.status()]),
            }
        }
    }

    fn finish_command(&mut self, later: Later) {
        match later {
            Later::Finished | Later::Paused | Later::Initialized => {
                self.port.send(COMPLETE, &[self.status()])
            }
            Later::Stopped => {
                self.is_spinning = false;
                self.port.send(COMPLETE, &[self.status()]);
            }
            Later::Identified => {
                let is_audio = self
                    .contents
                    .first()
                    .is_some_and(|track| track.kind == TrackKind::Audio);
                if is_audio {
                    let status = self.status() | STATUS_DENIED;
                    self.port.send(ERROR, &[status, 0x90, 0, 0, 0, 0, 0, 0]);
                } else {
                    let [a, b, c, d] = self.region;
                    let answer = [self.status(), 0, 0x20, 0, a, b, c, d];
                    self.port.send(COMPLETE, &answer);
                }
            }
            Later::Failed { status, reason } => {
                self.port.send(ERROR, &[self.status() | status, reason]);
            }
        }
    }

    /// 行き先まで動き始める。止まっていれば、回し始める。
    fn seek(&mut self, target: Position, then: Then, now: u64) {
        let distance = u64::from(target.0.abs_diff(self.position.0));
        let mut end = now + SEEK_CYCLES + distance * SEEK_CYCLES_PER_SECTOR;
        if !self.is_spinning {
            end += SPIN_UP_CYCLES;
            self.is_spinning = true;
        }
        if let (Some(lba), Some(index)) = (target.lba(), self.inserted) {
            self.discs[index].prepare(lba);
        }
        self.target = None;
        self.later = None;
        self.news = None;
        self.sound.clear();
        self.motion = Motion::Seeking { target, end, then };
    }

    /// 読むのや鳴らすのをやめる。まだ知らせていないセクターも捨てる。
    fn halt(&mut self) {
        self.motion = Motion::Still;
        self.later = None;
        self.news = None;
    }

    /// 行き先が無いか、種類が違った。
    fn fail_to_seek(&mut self, time: u64) {
        self.halt();
        self.is_spinning = false;
        self.header = None;
        let failed = Later::Failed {
            status: STATUS_SEEK_ERROR,
            reason: SEEK_FAILED,
        };
        self.later = Some((failed, time));
    }

    fn finish_motion(&mut self, time: u64) {
        match self.motion {
            Motion::Still => {}
            Motion::SpinningUp { .. } => {
                self.is_spinning = true;
                self.motion = Motion::Still;
            }
            Motion::Seeking { target, then, .. } => self.finish_seek(target, then, time),
            Motion::Reading { next, .. } => {
                self.motion = Motion::Reading {
                    next: Position(next.0 + 1),
                    time: time + self.sector_cycles(),
                };
                self.receive(next, time);
            }
            Motion::Playing {
                next, track, step, ..
            } => {
                let start = i64::from(LEAD_IN);
                let after = (i64::from(next.0) + step).max(start);
                // 早戻しは、始まりに着くと、ふつうに鳴らすのに変わる。
                let step = if step < 0 && after == start { 1 } else { step };
                self.motion = Motion::Playing {
                    next: Position(after as u32),
                    time: time + self.sector_cycles(),
                    track,
                    step,
                };
                self.play(next, track);
            }
        }
    }

    fn finish_seek(&mut self, target: Position, then: Then, time: u64) {
        let is_audio = self.contents.place(target).kind == TrackKind::Audio;
        let needs_data = match then {
            Then::Finish { needs_data } => needs_data,
            Then::Read => self.mode & MODE_READS_AUDIO == 0,
            Then::Play => false,
        };
        let is_outside = target.0 > self.contents.end().0 + LEAD_OUT_SECTORS;
        if is_outside || needs_data && is_audio {
            self.fail_to_seek(time);
            return;
        }
        self.position = target;
        self.header = None;
        let next = time + self.sector_cycles();
        self.motion = match then {
            Then::Finish { needs_data } => {
                if needs_data {
                    self.load(target);
                }
                self.later = Some((Later::Finished, time));
                Motion::Still
            }
            Then::Read => Motion::Reading {
                next: target,
                time: next,
            },
            Then::Play => Motion::Playing {
                next: target,
                time: next,
                track: self.contents.place(target).track,
                step: 1,
            },
        };
    }

    /// `position` のセクターを読む。読めなければ `false`。
    fn load(&mut self, position: Position) -> bool {
        let is_inside = position < self.contents.end();
        let disc = self.inserted.map(|index| &mut self.discs[index]);
        let is_loaded = match (position.lba(), disc) {
            (Some(lba), Some(disc)) if is_inside => disc.read_sector(lba, &mut self.loaded).is_ok(),
            // 中身の前と後ろには、番地だけがある。
            _ => {
                self.loaded.fill(0);
                self.loaded[HEADER..KIND].copy_from_slice(&position.time());
                self.loaded[KIND] = 2;
                true
            }
        };
        self.position = position;
        let is_data = self.contents.place(position).kind == TrackKind::Data;
        let header = self.loaded[HEADER..].first_chunk().copied();
        self.header = header.filter(|_| is_loaded && is_data);
        is_loaded
    }

    /// 読んでいるセクターが届いた。
    fn receive(&mut self, position: Position, time: u64) {
        if position >= self.contents.end() {
            self.halt();
            self.news = Some(News::End);
            return;
        }
        let is_audio = self.contents.place(position).kind == TrackKind::Audio;
        let is_unreadable = is_audio && self.mode & MODE_READS_AUDIO == 0;
        if is_unreadable || !self.load(position) {
            self.fail_to_seek(time);
            return;
        }
        let is_sound = !is_audio
            && self.loaded[KIND] == 2
            && self.loaded[FLAGS] & IS_STREAMED_SOUND == IS_STREAMED_SOUND;
        let is_wanted = self.loaded[FILE..=CHANNEL] == self.filter;
        let is_filtered = self.mode & MODE_FILTERS != 0;
        if is_sound && self.mode & MODE_SENDS_SOUND != 0 && (is_wanted || !is_filtered) {
            self.sound.stream(&self.loaded);
            return;
        }
        if is_sound && is_filtered {
            return;
        }
        std::mem::swap(&mut self.loaded, &mut self.arrived);
        self.news = Some(News::Sector);
    }

    /// 鳴らしている場所が進んだ。
    fn play(&mut self, position: Position, first_track: u8) {
        if position >= self.contents.end() {
            self.halt();
            self.is_spinning = false;
            self.news = Some(News::End);
            return;
        }
        let place = self.contents.place(position);
        if self.mode & MODE_PAUSES_AT_END != 0 && place.track != first_track {
            self.halt();
            self.news = Some(News::End);
            return;
        }
        // データのトラックでは、音は出ない。
        let is_audible = place.kind == TrackKind::Audio && position.lba().is_some();
        let peaks = if is_audible && self.load(position) {
            self.sound.play(&self.loaded, self.is_fast())
        } else {
            [0; 2]
        };
        self.position = position;
        self.header = None;
        let [.., sector] = position.time();
        if self.mode & MODE_REPORTS == 0 || sector & 0xF != 0 {
            return;
        }
        // ディスクの先頭からの時間と、トラックの始まりからの時間を、交互に知らせる。
        let is_relative = sector & 0x10 != 0;
        let shown = if is_relative {
            place.relative
        } else {
            position
        };
        let [minutes, seconds, sectors] = shown.time();
        let seconds = seconds | u8::from(is_relative) << 7;
        // 左右どちらかの、一番大きかった音。1セクターごとに入れかわる。
        let side = position.0 % 2;
        let [low, high] = (peaks[side as usize] | (side as u16) << 15).to_le_bytes();
        let report = [
            place.track,
            place.index,
            minutes,
            seconds,
            sectors,
            low,
            high,
        ];
        self.news = Some(News::Report(report));
    }
}

#[cfg(test)]
mod tests;
