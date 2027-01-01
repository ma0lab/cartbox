//! メモリの割り当て。CPU から見える全部の部品をつなぐ。

use cartbox_core_api::Pad;

use crate::SAMPLE_CYCLES;
use crate::audio::{self, Audio};
use crate::bios::BIOS_SIZE;
use crate::card::Card;
use crate::cpu::gte::exact::Exact;
use crate::cpu::{Bus, BusError, Size};
use crate::dma::{self, ADDRESS_MASK, Chunk, Dma, LIST_END, Mode};
use crate::interrupt::{self, Interrupts};
use crate::media::Drive;
use crate::movie::{self, Movie};
use crate::scheduler::{Event, Scheduler};
use crate::serial::Serial;
use crate::timer::Timers;
use crate::video::Video;
use crate::wait::{Device, Waits};

/// メインメモリの大きさ。
const RAM_SIZE: usize = 2 << 20;
const SCRATCHPAD_SIZE: usize = 1 << 10;

const EXPANSION1: u32 = 0x1F00_0000;
const SCRATCHPAD: u32 = 0x1F80_0000;
const IO: u32 = 0x1F80_1000;
const EXPANSION2: u32 = 0x1F80_2000;
const EXPANSION3: u32 = 0x1FA0_0000;
const BIOS: u32 = 0x1FC0_0000;

/// メインメモリを読み書きするのにかかるクロック数。命令を続けて読む2語目からは、1ずつ。
///
/// 読む時間は、ps1-tests の cpu/access-time で、実機が出したもの。
const RAM_READ_CYCLES: u32 = 5;
const RAM_WRITE_CYCLES: u32 = 4;
/// CPU の近くの部品のレジスタを読み書きするのにかかるクロック数。
const IO_CYCLES: u32 = 3;
/// CPU を待たせずに、ためておける書き込みの数。
const WRITE_QUEUE: u64 = 4;
/// DMA が、続きの場所を読むのにかかるクロック数。
const LIST_CYCLES: u64 = 6;
/// DMA が、音の部品と32ビットをやり取りするのにかかるクロック数。
const SOUND_DMA_CYCLES: u32 = 4;

/// 画像の部品に、描く命令を書くレジスタ。
const DRAWING: u32 = 0x810;

/// ディスクのドライブのレジスタ。
const DRIVE: u32 = 0x800;
const DRIVE_END: u32 = 0x804;

/// 番地の指す先。値は、その先頭からのずれ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Ram(usize),
    Scratchpad(usize),
    Io(u32),
    Bios(usize),
    /// 何もつながっていない拡張端子。
    Empty(Device),
}

pub struct Ps1Bus {
    /// どのメモリも、32ビットずつ持つ。
    ram: Box<[u32]>,
    scratchpad: Box<[u32]>,
    bios: Box<[u32]>,
    clock: u64,
    /// ためてある書き込みが、全部終わる時刻。
    write_end: u64,
    scheduler: Scheduler,
    interrupts: Interrupts,
    waits: Waits,
    timers: Timers,
    serial: Serial,
    drive: Drive,
    audio: Audio,
    movie: Movie,
    dma: Dma,
    /// DMA が、次のまとまりを移せる時刻。
    dma_ready_at: u64,
    video: Video,
    /// 映し終えた画面の数。
    frames: u64,
    /// メインメモリとスクラッチパッドの値の、端数まで求めた位置。細かい絵を作らないときは空。
    exact: Box<[Exact]>,
    /// CPU が画像の部品に書く値の、端数まで求めた位置。
    exact_drawing: Exact,
}

impl Ps1Bus {
    /// 不具合を調べるときのための、割り込みの状態。
    pub fn status(&self) -> String {
        let read = |address| self.interrupts.read(address);
        format!("I_STAT{:03X} I_MASK{:03X}", read(0), read(4))
    }

    /// `bios` は、[`BIOS_SIZE`] バイト。
    pub fn new(bios: &[u8], drive: Drive) -> Self {
        assert_eq!(bios.len(), BIOS_SIZE);
        let bios = bios.as_chunks::<4>().0.iter();
        let mut bus = Self {
            ram: vec![0; RAM_SIZE / 4].into(),
            scratchpad: vec![0; SCRATCHPAD_SIZE / 4].into(),
            bios: bios.map(|word| u32::from_le_bytes(*word)).collect(),
            clock: 0,
            write_end: 0,
            scheduler: Scheduler::default(),
            interrupts: Interrupts::default(),
            waits: Waits::default(),
            timers: Timers::default(),
            serial: Serial::default(),
            drive,
            audio: Audio::default(),
            movie: Movie::default(),
            dma: Dma::default(),
            dma_ready_at: 0,
            video: Video::default(),
            frames: 0,
            exact: Box::default(),
            exact_drawing: Exact::default(),
        };
        bus.scheduler.set(Event::Video, Some(bus.video.next_time()));
        bus.scheduler.set(Event::Sound, Some(SAMPLE_CYCLES));
        bus
    }

    pub fn video(&self) -> &Video {
        &self.video
    }

    /// 3D を、縦横に `scale` 倍の細かさでも描く。1なら、描かない。
    pub fn set_scale(&mut self, scale: usize) {
        self.video.set_scale(scale);
        let count = if scale > 1 {
            (RAM_SIZE + SCRATCHPAD_SIZE) / 4
        } else {
            0
        };
        if self.exact.len() != count {
            self.exact = vec![Exact::default(); count].into();
        }
    }

    pub fn audio(&self) -> &Audio {
        &self.audio
    }

    pub fn audio_mut(&mut self) -> &mut Audio {
        &mut self.audio
    }

    /// メインメモリ。32ビットずつ並ぶ。
    pub fn ram(&self) -> &[u32] {
        &self.ram
    }

    pub fn ram_mut(&mut self) -> &mut [u32] {
        &mut self.ram
    }

    /// コントローラーの状態を、端子の順に渡す。
    pub fn set_pads(&mut self, pads: &[Pad]) {
        self.serial.set_pads(pads);
    }

    pub fn card(&self) -> Option<&Card> {
        self.serial.card()
    }

    /// 1つ目の端子に入れるメモリーカード。
    pub fn card_mut(&mut self) -> &mut Option<Card> {
        self.serial.card_mut()
    }

    /// ディスクを取り出す。このあとのバスは使わない。
    pub fn take_drive(&mut self) -> Drive {
        std::mem::replace(&mut self.drive, Drive::new(Vec::new()))
    }

    /// ディスクを入れ替える。`None` は、ふたを開けた状態。無い番号のときは `false` を返す。
    pub fn insert_disc(&mut self, index: Option<usize>) -> bool {
        let is_inserted = self.drive.insert(index, self.clock);
        self.update_drive();
        is_inserted
    }

    /// 映し終えた画面の数。
    pub fn frames(&self) -> u64 {
        self.frames
    }

    fn place(&self, address: u32) -> Result<Place, BusError> {
        let physical = address & 0x1FFF_FFFF;
        // メモリの同じところが、3つの番地から見える。残りの番地には、何も無い。
        if !matches!(address >> 29, 0 | 4 | 5) {
            return Err(BusError);
        }
        let empty = |device: Device, start: u32| {
            let is_inside = physical - start < self.waits.window(device);
            is_inside.then_some(Place::Empty(device)).ok_or(BusError)
        };
        match physical {
            ..EXPANSION1 if physical < self.waits.ram_end() => {
                Ok(Place::Ram(physical as usize % RAM_SIZE))
            }
            ..EXPANSION1 => Err(BusError),
            EXPANSION1..SCRATCHPAD => empty(Device::Expansion1, EXPANSION1),
            SCRATCHPAD..IO => {
                let offset = (physical - SCRATCHPAD) as usize;
                // CPU のすぐそばにあるので、キャッシュを通さない番地からは見えない。
                let is_visible = offset < SCRATCHPAD_SIZE && address >> 29 != 5;
                let place = Place::Scratchpad(offset);
                is_visible.then_some(place).ok_or(BusError)
            }
            IO..EXPANSION2 => Ok(Place::Io(physical - IO)),
            EXPANSION2..EXPANSION3 => empty(Device::Expansion2, EXPANSION2),
            EXPANSION3..BIOS => empty(Device::Expansion3, EXPANSION3),
            _ => {
                let offset = physical - BIOS;
                let is_inside = offset < self.waits.window(Device::Bios);
                let place = Place::Bios(offset as usize % BIOS_SIZE);
                is_inside.then_some(place).ok_or(BusError)
            }
        }
    }

    /// 予定の時刻になったことを、順に起こす。
    #[cold]
    fn run_events(&mut self) {
        loop {
            let time = self.scheduler.next();
            match self.scheduler.take_due(self.clock) {
                Some(Event::Video) => self.advance_video(time),
                Some(Event::Timer) => {
                    self.timers.settle_all(&self.video.moment(time));
                    self.update_timers(time);
                }
                Some(Event::Serial) => {
                    self.serial.advance(time);
                    self.update_serial();
                }
                Some(Event::Disc) => {
                    self.drive.advance(time);
                    self.update_drive();
                }
                Some(Event::Sound) => self.advance_audio(time),
                Some(Event::Movie) => self.update_movie(),
                Some(Event::Dma) => self.run_dma(),
                None => return,
            }
        }
    }

    fn advance_video(&mut self, time: u64) {
        let change = self.video.advance();
        let now = self.video.moment(time);
        if let Some(is_blank) = change.hblank {
            self.timers.set_blank(0, is_blank, &now);
            self.timers.settle_all(&now);
        }
        if let Some(is_blank) = change.vblank {
            self.timers.set_blank(1, is_blank, &now);
            if is_blank {
                self.interrupts.request(interrupt::VBLANK);
            }
        }
        self.frames += u64::from(change.is_frame_end);
        self.schedule_video(time);
    }

    fn advance_audio(&mut self, time: u64) {
        self.audio.advance(self.drive.next_sound());
        if self.audio.take_request() {
            self.interrupts.request(interrupt::SOUND);
        }
        self.scheduler.set(Event::Sound, Some(time + SAMPLE_CYCLES));
    }

    /// 画面の次の予定を入れる。タイマーの予定も、画面に合わせて入れ直す。
    fn schedule_video(&mut self, time: u64) {
        self.scheduler
            .set(Event::Video, Some(self.video.next_time()));
        self.update_timers(time);
    }

    /// タイマーの割り込みを受け取り、次の予定を入れる。
    fn update_timers(&mut self, time: u64) {
        self.interrupts.request(self.timers.take_requests());
        let next = self.timers.next_time(&self.video.moment(time));
        self.scheduler.set(Event::Timer, next);
    }

    /// 通信の割り込みを受け取り、次の予定を入れる。
    fn update_serial(&mut self) {
        if self.serial.take_request() {
            self.interrupts.request(interrupt::CONTROLLER);
        }
        self.scheduler.set(Event::Serial, self.serial.next_time());
    }

    /// ドライブの割り込みを受け取り、次の予定を入れる。
    fn update_drive(&mut self) {
        if self.drive.take_request() {
            self.interrupts.request(interrupt::DISC);
        }
        self.scheduler.set(Event::Disc, self.drive.next_time());
    }

    /// 動画の部品を今まで進めて、次の予定を入れる。受け渡しの用意ができていれば、DMA も始める。
    fn update_movie(&mut self) {
        // DMA の間に、ほどき終える時刻を過ぎていることがある。
        self.movie.advance(self.clock);
        self.scheduler
            .set(Event::Movie, self.movie.next_time(self.clock));
        self.schedule_dma();
    }

    /// DMA の次の予定を入れる。
    fn schedule_dma(&mut self) {
        let start = self.clock.max(self.dma_ready_at);
        let has_next = |time| {
            let is_ready = |channel| self.is_ready_for_dma(channel, time);
            self.dma.next(is_ready).is_some()
        };
        // 装置が、前の分を片づけるのを待っていることがある。
        let times = [0, self.video.ready_at(), self.audio.ready_at()];
        let times = times.map(|time| start.max(time)).into_iter();
        let time = times.filter(|time| has_next(*time)).min();
        self.scheduler.set(Event::Dma, time);
    }

    fn is_ready_for_dma(&self, channel: usize, time: u64) -> bool {
        match channel {
            dma::MOVIE_INPUT => self.movie.accepts_dma(),
            dma::MOVIE_OUTPUT => self.movie.offers_dma(self.dma.words(channel), time),
            dma::GPU => self.video.requests_dma(time),
            dma::DISC => self.drive.has_data(),
            dma::SOUND => self.audio.requests_dma(time),
            _ => false,
        }
    }

    /// DMA で、ひとまとまりを移す。その間、CPU は止まる。
    fn run_dma(&mut self) {
        let now = self.clock;
        let Some(chunk) = self.dma.next(|channel| self.is_ready_for_dma(channel, now)) else {
            self.schedule_dma();
            return;
        };
        let has_signal = match self.transfer(&chunk) {
            Ok(next) => self.dma.finish(&chunk, next),
            Err(BusError) => self.dma.fail(chunk.channel),
        };
        if has_signal {
            self.interrupts.request(interrupt::DMA);
        }
        self.dma_ready_at = self.clock + self.dma.pause(chunk.channel);
        self.update_movie();
    }

    /// まとまりを移して、次に続ける番地を返す。
    fn transfer(&mut self, chunk: &Chunk) -> Result<u32, BusError> {
        let now = self.clock;
        let (mut address, mut words) = (chunk.address, chunk.words);
        let mut next = None;
        if chunk.mode == Mode::List {
            // 先頭の1語に、送る語数と、次の場所が入っている。
            let header = *self.dma_word(address)?;
            words = header >> 24;
            next = Some(header & ADDRESS_MASK);
            address += 4;
            self.clock += LIST_CYCLES;
        }
        if chunk.channel == dma::SOUND {
            self.audio.start_transfer(words, now);
        }
        let step = if chunk.is_backward { -4_i32 } else { 4 } as u32;
        self.clock += u64::from(match (chunk.channel, chunk.is_to_device) {
            // VRAM から読み出すのは遅い。gpu/bandwidth の記録に合わせた。
            (dma::GPU, false) => words * 13 / 8,
            (dma::DISC, _) => words * self.waits.cycles(Device::Disc, 4, false),
            (dma::SOUND, _) => words * SOUND_DMA_CYCLES,
            _ => words + words / 16,
        });
        for left in (0..words).rev() {
            match (chunk.channel, chunk.is_to_device) {
                (dma::MOVIE_INPUT, true) => {
                    let word = *self.dma_word(address)?;
                    self.movie.write(word, now);
                }
                (dma::MOVIE_OUTPUT, false) => {
                    let word = self.movie.read(now);
                    let target = address.wrapping_add_signed(4 * word.shift);
                    *self.dma_word(target & ADDRESS_MASK)? = word.value;
                }
                (dma::GPU, true) => {
                    let word = *self.dma_word(address)?;
                    let index = address as usize % RAM_SIZE / 4;
                    let exact = self.exact.get(index).copied().unwrap_or_default();
                    self.write_video(word, exact, now);
                }
                (dma::GPU, false) => *self.dma_word(address)? = self.video.read(),
                (dma::DISC, false) => *self.dma_word(address)? = self.drive.read_word(),
                (dma::SOUND, true) => {
                    let word = *self.dma_word(address)?;
                    self.audio.write_word(word);
                }
                (dma::SOUND, false) => *self.dma_word(address)? = self.audio.read_word(),
                // どの項目も、1つ前の項目を指す。最後は、終わりの印。
                (dma::TABLE, _) => {
                    let previous = address.wrapping_sub(4) & ADDRESS_MASK;
                    *self.dma_word(address)? = if left == 0 { LIST_END } else { previous };
                }
                _ => {}
            }
            address = address.wrapping_add(step) & ADDRESS_MASK;
        }
        Ok(next.unwrap_or(address))
    }

    fn dma_word(&mut self, address: u32) -> Result<&mut u32, BusError> {
        if address >= self.waits.ram_end() {
            return Err(BusError);
        }
        Ok(&mut self.ram[address as usize % RAM_SIZE / 4])
    }

    fn write_video(&mut self, value: u32, exact: Exact, now: u64) {
        let had_interrupt = self.video.has_interrupt();
        self.video.write(value, exact.for_value(value).place(), now);
        if self.video.has_interrupt() && !had_interrupt {
            self.interrupts.request(interrupt::GPU);
        }
    }

    /// 部品のレジスタを、32ビットずつ読む。まだ作っていない部品は、0にする。
    fn read_io(&mut self, address: u32) -> u32 {
        match address {
            0x000..0x024 => self.waits.read(address),
            0x040..0x050 => self.serial.read(address),
            0x060 => self.waits.ram(),
            0x070..0x078 => self.interrupts.read(address),
            0x080..0x100 => self.dma.read(address - 0x80),
            0x100..0x130 => {
                let value = self.timers.read(address, &self.video.moment(self.clock));
                self.update_timers(self.clock);
                value
            }
            0x810 => self.video.read(),
            0x814 => self.video.status(self.clock),
            movie::DATA => {
                let word = self.movie.read(self.clock);
                self.update_movie();
                word.value
            }
            movie::CONTROL => self.movie.status(),
            audio::START..audio::END => {
                let half = |address| u32::from(self.audio.read(address, self.clock));
                half(address) | half(address + 2) << 16
            }
            _ => 0,
        }
    }

    fn write_io(&mut self, address: u32, value: u32) {
        match address {
            0x000..0x024 => self.waits.write(address, value),
            0x060 => self.waits.set_ram(value),
            0x070..0x078 => self.interrupts.write(address, value),
            0x080..0x100 => {
                if self.dma.write(address - 0x80, value) {
                    self.interrupts.request(interrupt::DMA);
                }
                self.schedule_dma();
            }
            0x100..0x130 => {
                self.timers
                    .write(address, value, &self.video.moment(self.clock));
                self.update_timers(self.clock);
            }
            DRAWING => {
                self.write_video(value, self.exact_drawing, self.clock);
                self.schedule_dma();
            }
            0x814 => {
                self.video.control(value, self.clock);
                self.schedule_video(self.clock);
                self.schedule_dma();
            }
            movie::DATA => {
                self.movie.write(value, self.clock);
                self.update_movie();
            }
            movie::CONTROL => {
                self.movie.control(value);
                self.update_movie();
            }
            _ => {}
        }
    }

    /// 読み書きにかかるクロック数。CPU のすぐそばのメモリは待たないので、`None`。
    fn cycles(&self, place: Place, bytes: u32, is_write: bool) -> Option<u32> {
        let device = match place {
            Place::Ram(_) if is_write => return Some(RAM_WRITE_CYCLES),
            Place::Ram(_) => return Some(RAM_READ_CYCLES),
            Place::Scratchpad(_) => return None,
            Place::Io(DRIVE..0x810) => Device::Disc,
            Place::Io(audio::START..) => Device::Sound,
            Place::Io(_) => return Some(IO_CYCLES),
            Place::Bios(_) => Device::Bios,
            Place::Empty(device) => device,
        };
        Some(self.waits.cycles(device, bytes, is_write))
    }

    /// ためてある書き込みを待って、`cycles` クロックかけて読む。
    fn wait_to_read(&mut self, cycles: u32) {
        self.wait_until(self.write_end);
        // 最初の1クロックは、命令そのものの分に入っている。
        self.idle(cycles - 1);
    }

    /// 書き込みをためる。いっぱいなら、空くのを待つ。
    fn queue_write(&mut self, cycles: u32) {
        let cycles = u64::from(cycles);
        self.wait_until((self.write_end + cycles).saturating_sub(WRITE_QUEUE * cycles));
        self.write_end = self.write_end.max(self.clock) + cycles;
    }
}

/// メインメモリかスクラッチパッドの場所の、[`Ps1Bus::exact`] の番号。
fn exact_index(place: Place) -> Option<usize> {
    match place {
        Place::Ram(offset) => Some(offset / 4),
        Place::Scratchpad(offset) => Some((RAM_SIZE + offset) / 4),
        _ => None,
    }
}

impl Bus for Ps1Bus {
    fn tracks_exact(&self) -> bool {
        !self.exact.is_empty()
    }

    fn exact(&self, address: u32) -> Exact {
        let index = self.place(address).ok().and_then(exact_index);
        let exact = index.and_then(|index| self.exact.get(index));
        exact.copied().unwrap_or_default()
    }

    fn set_exact(&mut self, address: u32, exact: Exact) {
        let Ok(place) = self.place(address) else {
            return;
        };
        if let Some(index) = exact_index(place) {
            self.exact[index] = exact;
        } else if place == Place::Io(DRAWING) {
            self.exact_drawing = exact;
        }
    }

    fn fetch(&mut self, address: u32, words: &mut [u32]) -> Result<(), BusError> {
        let place = self.place(address)?;
        let count = words.len() as u32;
        let (is_bios, offset, cycles) = match place {
            Place::Ram(offset) => (false, offset, RAM_READ_CYCLES + count - 1),
            Place::Bios(offset) => {
                let cycles = self.waits.cycles(Device::Bios, 4 * count, false);
                (true, offset, cycles)
            }
            // DMA と音の部品のレジスタに置いた命令は、実行できる。
            Place::Io(offset @ (0x80..0x100 | audio::START..audio::END)) => {
                let cycles = self.cycles(place, 4 * count, false);
                self.wait_to_read(cycles.unwrap_or(IO_CYCLES));
                for (word, offset) in words.iter_mut().zip((offset..).step_by(4)) {
                    *word = self.read_io(offset);
                }
                return Ok(());
            }
            Place::Scratchpad(_) | Place::Io(_) | Place::Empty(_) => return Err(BusError),
        };
        self.wait_to_read(cycles);
        let memory = if is_bios { &self.bios } else { &self.ram };
        let start = offset / 4;
        words.copy_from_slice(&memory[start..start + words.len()]);
        Ok(())
    }

    fn read(&mut self, address: u32, size: Size) -> Result<u32, BusError> {
        let place = self.place(address)?;
        if let Some(cycles) = self.cycles(place, size.bytes(), false) {
            self.wait_to_read(cycles);
        }
        let word = match place {
            Place::Ram(offset) => self.ram[offset / 4],
            Place::Scratchpad(offset) => self.scratchpad[offset / 4],
            Place::Bios(offset) => self.bios[offset / 4],
            // 32ビットで読むと、受け取ったものが4つ分消える。
            Place::Io(offset @ 0x040) if size == Size::Word => {
                let words: [u32; 4] = std::array::from_fn(|_| self.read_io(offset));
                words[0]
            }
            // 何バイト読んでも、同じ番地のレジスタを、1バイトずつくり返し読む。
            Place::Io(offset @ DRIVE..DRIVE_END) => {
                let bytes = (0..size.bytes()).map(|_| self.drive.read(offset & 3));
                let word = bytes.enumerate().fold(0, |word, (index, byte)| {
                    word | u32::from(byte) << (8 * index)
                });
                if offset & 3 == 2 {
                    self.schedule_dma();
                }
                return Ok(word);
            }
            Place::Io(offset) => self.read_io(offset & !3),
            Place::Empty(_) => u32::MAX,
        };
        Ok(word >> (8 * (address & 3)))
    }

    /// CPU は、書き終わるのを待たずに先へ進む。中身は、すぐに変わる。
    fn write(&mut self, address: u32, size: Size, value: u32) -> Result<(), BusError> {
        let place = self.place(address)?;
        if let Some(cycles) = self.cycles(place, size.bytes(), true) {
            self.queue_write(cycles);
        }
        let shift = 8 * (address & 3);
        let value = value << shift;
        let word = match place {
            Place::Ram(offset) => &mut self.ram[offset / 4],
            Place::Scratchpad(offset) => &mut self.scratchpad[offset / 4],
            // 16ビットずつ、別のレジスタが並ぶ。奇数の番地への1バイトは、上の半分に入る。
            Place::Io(offset @ 0x040..0x050) => {
                let count = if size == Size::Word { 2 } else { 1 };
                for half in 0..count {
                    let value = value >> (8 * (offset & 2) + 16 * half);
                    self.serial
                        .write((offset & !1) + 2 * half, value as u16, self.clock);
                }
                self.update_serial();
                return Ok(());
            }
            // 16ビットずつしか書けない。奇数の番地への1バイトは、無視される。
            Place::Io(offset @ audio::START..audio::END) => {
                let value = value >> shift;
                let transfer = self.audio.transfer();
                if offset % 2 == 0 {
                    self.audio.write(offset, value as u16);
                }
                if size == Size::Word {
                    self.audio.write(offset + 2, (value >> 16) as u16);
                }
                if self.audio.transfer() != transfer {
                    self.schedule_dma();
                }
                return Ok(());
            }
            Place::Io(offset @ DRIVE..DRIVE_END) => {
                for byte in &(value >> shift).to_le_bytes()[..size.bytes() as usize] {
                    self.drive.write(offset & 3, *byte, self.clock);
                }
                self.update_drive();
                self.schedule_dma();
                return Ok(());
            }
            Place::Io(offset) => {
                self.write_io(offset & !3, value);
                return Ok(());
            }
            Place::Bios(_) | Place::Empty(_) => return Ok(()),
        };
        let mask = size.mask() << shift;
        *word = *word & !mask | value & mask;
        Ok(())
    }

    #[inline]
    fn idle(&mut self, cycles: u32) {
        self.clock += u64::from(cycles);
        if self.clock >= self.scheduler.next() {
            self.run_events();
        }
    }

    fn clock(&self) -> u64 {
        self.clock
    }

    fn has_interrupt(&self) -> bool {
        self.interrupts.is_signaled()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VRAM_TO_CPU: u32 = 0xC000_0000;
    const CPU_TO_VRAM: u32 = 0xA000_0000;
    const GP0: u32 = 0x1F80_1810;
    const GP1: u32 = 0x1F80_1814;
    const INTERRUPT_STATUS: u32 = 0x1F80_1070;
    const DMA_CONTROL: u32 = 0x1F80_10F0;
    const DMA_INTERRUPT: u32 = 0x1F80_10F4;

    fn bus() -> Ps1Bus {
        let mut bios = vec![0; BIOS_SIZE];
        bios[..4].copy_from_slice(&0x1234_5678_u32.to_le_bytes());
        Ps1Bus::new(&bios, Drive::new(Vec::new()))
    }

    fn write(bus: &mut Ps1Bus, address: u32, value: u32) {
        bus.write(address, Size::Word, value).unwrap();
    }

    fn read(bus: &mut Ps1Bus, address: u32) -> u32 {
        bus.read(address, Size::Word).unwrap()
    }

    /// `channel` 番の DMA を始めて、終わるまで待つ。
    fn run_dma(bus: &mut Ps1Bus, channel: u32, address: u32, block: u32, control: u32) {
        let base = 0x1F80_1080 + 0x10 * channel;
        write(bus, DMA_CONTROL, 8 << (4 * channel));
        write(bus, base, address);
        write(bus, base + 4, block);
        write(bus, base + 8, control);
        (0..1000).for_each(|_| bus.idle(10));
        assert_eq!(read(bus, base + 8) & 1 << 24, 0);
    }

    #[test]
    fn memory_is_seen_from_several_addresses() {
        let mut bus = bus();
        write(&mut bus, 0x0000_0010, 0xAABB_CCDD);
        for address in [0x8000_0010, 0xA000_0010, 0x0020_0010, 0x8060_0010] {
            assert_eq!(read(&mut bus, address), 0xAABB_CCDD, "{address:#x}");
        }
        assert_eq!(read(&mut bus, 0xBFC0_0000), 0x1234_5678);
        write(&mut bus, 0x1F80_0000, 1);
        assert_eq!(read(&mut bus, 0x9F80_0000), 1);
        for address in [
            0x0080_0000,
            0x1F80_0400,
            0xBF80_0000,
            0x1F80_2080,
            0x1FC8_0000,
            0x2000_0000,
            0xC000_0000,
        ] {
            assert_eq!(bus.read(address, Size::Word), Err(BusError), "{address:#x}");
        }
    }

    #[test]
    fn small_writes_change_only_their_bytes() {
        let mut bus = bus();
        for (address, size, expected) in [
            (0x101, Size::Byte, 0x0000_4400),
            (0x102, Size::Half, 0x3344_4400),
            (0x101, Size::Triple, 0x2233_4400),
        ] {
            bus.write(address, size, 0x1122_3344).unwrap();
            assert_eq!(read(&mut bus, 0x100), expected);
        }
        assert_eq!(bus.read(0x102, Size::Byte).unwrap() & 0xFF, 0x33);
    }

    #[test]
    fn serial_registers_depend_on_the_access_size() {
        const SERIAL: u32 = 0x1F80_1040;
        let mut bus = bus();
        write(&mut bus, SERIAL + 8, 0x0003_000D);
        for (address, value, expected) in [
            (0xB, 0x10, 0x1000_000D),
            (0xA, 0x03, 0x0003_000D),
            (0x9, 0x01, 0x0003_0100),
        ] {
            bus.write(SERIAL + address, Size::Byte, value).unwrap();
            assert_eq!(read(&mut bus, SERIAL + 8), expected, "{address:x}");
        }
        for _ in 0..5 {
            write(&mut bus, SERIAL, 0);
            (0..100).for_each(|_| bus.idle(10));
        }
        let has_data = |bus: &mut Ps1Bus| read(bus, SERIAL + 4) & 2 != 0;
        read(&mut bus, SERIAL);
        assert!(has_data(&mut bus));
        bus.read(SERIAL, Size::Half).unwrap();
        assert!(!has_data(&mut bus));
    }

    #[test]
    fn writes_are_queued() {
        let mut bus = bus();
        for (count, expected) in [(4, 0), (5, 4), (6, 8)] {
            let start = bus.write_end.max(bus.clock);
            bus.clock = start;
            (0..count).for_each(|_| write(&mut bus, 0, 0));
            assert_eq!(bus.clock - start, expected, "{count}");
        }
        // 読むときは、全部が終わるのを待つ。
        let end = bus.write_end;
        read(&mut bus, 0);
        assert_eq!(bus.clock, end + 4);
    }

    #[test]
    fn pictures_go_to_vram_and_back() {
        let mut bus = bus();
        for (index, word) in bus.ram_mut()[..32].iter_mut().enumerate() {
            *word = 0x0101_0100 + index as u32;
        }
        write(&mut bus, GP1, 0x0400_0002);
        for word in [CPU_TO_VRAM, 0x0010_0008, 0x0004_0010] {
            write(&mut bus, GP0, word);
        }
        run_dma(&mut bus, 2, 0, 0x0002_0010, 0x0100_0201);
        assert_eq!(bus.video().pixel(8, 16), 0x0100);
        assert_eq!(bus.video().pixel(9, 16), 0x0101);
        assert_eq!(bus.video().pixel(8, 17), 0x0108);

        for word in [VRAM_TO_CPU, 0x0010_0008, 0x0004_0010] {
            write(&mut bus, GP0, word);
        }
        write(&mut bus, GP1, 0x0400_0003);
        assert_ne!(read(&mut bus, GP1) & 1 << 27, 0);
        run_dma(&mut bus, 2, 0x1000, 0x0002_0010, 0x0100_0200);
        assert_eq!(bus.ram()[0x400..0x420], bus.ram()[..0x20]);
        assert_eq!(read(&mut bus, GP1) & 1 << 27, 0);
    }

    #[test]
    fn lists_are_sent_in_order() {
        let mut bus = bus();
        write(&mut bus, GP1, 0x0400_0002);
        write(&mut bus, GP0, 0xE400_0000 | 1023 | 511 << 10);
        // 空の項目・赤の点・緑の点。
        for (address, words) in [
            (0x200, &[0x0000_0100][..]),
            (0x100, &[0x0200_0300, 0x6800_00FF, 0x0002_0001]),
            (0x300, &[0x02FF_FFFF, 0x6800_FF00, 0x0002_0002]),
        ] {
            for (word, address) in words.iter().zip((address..).step_by(4)) {
                write(&mut bus, address, *word);
            }
        }
        write(&mut bus, 0x1F80_1074, interrupt::DMA);
        write(&mut bus, DMA_INTERRUPT, 1 << 23 | 1 << 18);
        run_dma(&mut bus, 2, 0x200, 0, 0x0100_0401);
        assert_eq!(bus.video().pixel(1, 2), 0x1F);
        assert_eq!(bus.video().pixel(2, 2), 0x1F << 5);
        assert!(bus.has_interrupt());
        assert_eq!(
            read(&mut bus, INTERRUPT_STATUS) & interrupt::DMA,
            interrupt::DMA
        );
        assert_eq!(read(&mut bus, DMA_INTERRUPT) >> 24, 0x84);
        write(&mut bus, DMA_INTERRUPT, 1 << 26);
        assert_eq!(read(&mut bus, DMA_INTERRUPT) >> 24, 0);
    }

    #[test]
    fn lists_outside_the_memory_stop_with_an_error() {
        let mut bus = bus();
        write(&mut bus, GP1, 0x0400_0002);
        write(&mut bus, 0x200, 0x0080_0000);
        run_dma(&mut bus, 2, 0x200, 0, 0x0100_0401);
        assert_eq!(read(&mut bus, DMA_INTERRUPT), 1 << 31 | 1 << 15);
    }

    #[test]
    fn sound_registers_are_16_bits_wide() {
        const VOLUMES: u32 = 0x1F80_1C00;
        let mut bus = bus();
        for (address, size, value, expected) in [
            (0, Size::Word, 0x1111_2222, 0x1111_2222),
            (2, Size::Half, 0x3333, 0x3333_2222),
            // 1バイトでも、16ビット全部が変わる。奇数の番地では、何も起きない。
            (0, Size::Byte, 0x4455, 0x3333_4455),
            (1, Size::Byte, 0x6677, 0x3333_4455),
        ] {
            bus.write(VOLUMES + address, size, value).unwrap();
            assert_eq!(read(&mut bus, VOLUMES), expected, "{address} {size:?}");
        }
        assert_eq!(bus.read(VOLUMES + 2, Size::Half).unwrap() & 0xFFFF, 0x3333);
    }

    #[test]
    fn sound_memory_is_reached_by_dma() {
        const TRANSFER_ADDRESS: u32 = 0x1F80_1DA6;
        const CONTROL: u32 = 0x1F80_1DAA;
        let mut bus = bus();
        for (index, word) in bus.ram_mut()[..32].iter_mut().enumerate() {
            *word = 0x0101_0100 + index as u32;
        }
        write(&mut bus, 0x1F80_1074, interrupt::SOUND);
        // 2つ目のまとまりを見張る。
        bus.write(0x1F80_1DA4, Size::Half, 0x208).unwrap();
        for (mode, address, direction) in [(2, 0, 1), (3, 0x1000, 0)] {
            bus.write(TRANSFER_ADDRESS, Size::Half, 0x200).unwrap();
            bus.write(CONTROL, Size::Half, 0x8040 | mode << 4).unwrap();
            run_dma(&mut bus, 4, address, 0x0002_0010, 0x0100_0200 | direction);
        }
        assert_eq!(bus.ram()[0x400..0x420], bus.ram()[..0x20]);
        assert!(bus.has_interrupt());
        assert_eq!(
            read(&mut bus, INTERRUPT_STATUS) & interrupt::SOUND,
            interrupt::SOUND
        );
    }

    #[test]
    fn sound_dma_starts_before_the_next_sample() {
        const CONTROL: u32 = 0x1F80_1DAA;
        const STATUS: u32 = 0x1F80_1DAE;
        const DMA: u32 = 0x1F80_10C0;
        let mut bus = bus();
        // 次のサンプルが来ないようにする。
        bus.scheduler.set(Event::Sound, None);
        write(&mut bus, DMA_CONTROL, 8 << 16);
        let start = |bus: &mut Ps1Bus| {
            for mode in [0, 2] {
                bus.write(CONTROL, Size::Half, 0x8000 | mode << 4).unwrap();
            }
            write(bus, DMA, 0);
            write(bus, DMA + 4, 0x0001_0040);
            write(bus, DMA + 8, 0x0100_0201);
        };
        let is_running = |bus: &mut Ps1Bus| read(bus, DMA + 8) & 1 << 24 != 0;
        start(&mut bus);
        bus.idle(1);
        assert_ne!(bus.read(STATUS, Size::Half).unwrap() & 1 << 10, 0);
        assert!(!is_running(&mut bus));
        // 前の分が片づくのを待ってから、始まる。
        start(&mut bus);
        assert!(is_running(&mut bus));
        (0..500).for_each(|_| bus.idle(10));
        assert!(!is_running(&mut bus));
        // 先に DMA を頼んでおいても、転送のしかたを決めたときに始まる。
        (0..500).for_each(|_| bus.idle(10));
        bus.write(CONTROL, Size::Half, 0x8000).unwrap();
        write(&mut bus, DMA + 4, 0x0001_0040);
        write(&mut bus, DMA + 8, 0x0100_0201);
        bus.idle(1);
        assert!(is_running(&mut bus));
        bus.write(CONTROL, Size::Half, 0x8020).unwrap();
        bus.idle(1);
        assert!(!is_running(&mut bus));
    }

    #[test]
    fn frame_requests_an_interrupt() {
        let mut bus = bus();
        write(&mut bus, 0x1F80_1074, interrupt::VBLANK);
        while !bus.has_interrupt() {
            bus.idle(100);
        }
        assert_eq!(bus.frames(), 1);
        write(&mut bus, INTERRUPT_STATUS, 0);
        assert!(!bus.has_interrupt());
        let start = bus.clock();
        while !bus.has_interrupt() {
            bus.idle(100);
        }
        assert!((bus.clock() - start).abs_diff(566_204) < 300);
    }
}
