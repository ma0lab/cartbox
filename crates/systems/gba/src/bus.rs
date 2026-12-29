//! メモリの割り当てと、時間の進み方。

use cartbox_core_api::Buttons;

use crate::audio::Audio;
use crate::bios::BIOS_SIZE;
use crate::cpu::{Bus, Timing};
use crate::dma::{Dma, Trigger, Unit};
use crate::interrupt::{self, Interrupts};
use crate::keypad::Keypad;
use crate::media::Cartridge;
use crate::memory::{extract, lane, load, store};
use crate::prefetch::Prefetch;
use crate::scheduler::{Event, Scheduler};
use crate::timer::Timers;
use crate::video::{CYCLES_PER_FRAME, HEIGHT, Video};
use crate::wait::Waits;

/// 起動プログラムが終わった時点の時計。タイマーの分周の位置だけに効く。
const CLOCK_AFTER_BOOT: u64 = 10;
/// 起動プログラムが最後に読んだ命令。
const BIOS_LATCH_AFTER_BOOT: u32 = 0xE129_F000;

/// DMA が、レジスタに書かれてから動き始めるまでのクロック数。
const DMA_DELAY: u64 = 2;
/// 録音した音の続きを頼まれてから、DMA が動き始めるまでのクロック数。
const FIFO_DMA_DELAY: u64 = 3;
/// H-Blank・V-Blank・画面の取り込みの行の始まりから、DMA が動き始めるまでのクロック数。
const HBLANK_DMA_DELAY: u64 = 3;
const VBLANK_DMA_DELAY: u64 = 2;
const CAPTURE_DMA_DELAY: u64 = 5;
/// V-Blank の始まりから、割り込みの要求が出るまでのクロック数。
const VBLANK_INTERRUPT_DELAY: u64 = 1;
/// 画面のほかの区切りから、割り込みの要求が出るまでのクロック数。
const VIDEO_INTERRUPT_DELAY: u64 = 2;
/// HALT を終わらせる要求が出てから、CPU が動き始めるまでのクロック数。
const WAKE_DELAY: u32 = 2;
/// DMA を続けて動かす時間の上限。DMA が互いを起動し続けても、戻れるようにする。
///
/// 正常な DMA で一番長いのは、待ち時間が最大のカセットの中で、32ビットを 0x1_0000 個写すもの。
/// 1個に36クロックかかり、約8.4フレームになる。
const DMA_LIMIT: u64 = 16 * CYCLES_PER_FRAME;

pub struct GbaBus {
    clock: u64,
    scheduler: Scheduler,
    interrupts: Interrupts,
    timers: Timers,
    dma: Dma,
    waits: Waits,
    prefetch: Prefetch,
    video: Video,
    audio: Audio,
    cartridge: Cartridge,
    bios: Box<[u8; BIOS_SIZE]>,
    /// 0200_0000 からの256KB。
    work: Box<[u8; 0x4_0000]>,
    /// 0300_0000 からの32KB。CPU と同じチップの中にあり、速い。
    internal: Box<[u8; 0x8000]>,
    /// 0300_0000 からのメモリの線に残っている値。32ビットのうち、使った部分だけが変わる。
    internal_latch: u32,
    /// データの線に残っている値。何も無い番地を読むと、これが読める。
    latch: u32,
    /// BIOS から最後に読んだ命令。BIOS の外から BIOS を読むと、これが読める。
    bios_latch: u32,
    /// 最後に読んだ命令が、BIOS の中にあった。
    is_in_bios: bool,
    /// 起動プログラムが終わったことの印（POSTFLG）。
    post_flag: u8,
    is_halted: bool,
    keypad: Keypad,
    /// これから出る、画面の割り込み。
    video_interrupts: u16,
    is_dma_active: bool,
    /// DMA の間も進む、CPU の内部サイクルの残り。
    ///
    /// これが無くなると CPU はメモリを待って止まり、割り込みの合図も進まない。
    cpu_cycles: u32,
    /// DMA に止められた CPU の読み書きを、いま行っている。
    is_resuming: bool,
    /// 直前に DMA が動いたので、CPU の次の読み書きは続きにならない。
    is_interrupted: bool,
    /// SWP の途中。DMA は間に入れない。
    is_locked: bool,
}

impl GbaBus {
    /// 不具合を調べるときのための、割り込みの状態。
    pub fn status(&self) -> String {
        let read = |address| self.interrupts.read(address).unwrap_or(0);
        format!(
            "IME{} IE{:04X} IF{:04X}",
            read(0x208),
            read(0x200),
            read(0x202)
        )
    }

    pub fn new(cartridge: Cartridge, bios: Box<[u8; BIOS_SIZE]>) -> Self {
        let (video, wait) = Video::after_boot(CLOCK_AFTER_BOOT);
        let mut scheduler = Scheduler::default();
        scheduler.set(Event::Video, Some(CLOCK_AFTER_BOOT + wait));
        Self {
            clock: CLOCK_AFTER_BOOT,
            scheduler,
            interrupts: Interrupts::default(),
            timers: Timers::default(),
            dma: Dma::default(),
            waits: Waits::new(),
            prefetch: Prefetch::default(),
            video,
            audio: Audio::after_boot(),
            cartridge,
            bios,
            work: Box::new([0; 0x4_0000]),
            internal: Box::new([0; 0x8000]),
            internal_latch: 0,
            latch: 0,
            bios_latch: BIOS_LATCH_AFTER_BOOT,
            is_in_bios: false,
            post_flag: 1,
            is_halted: false,
            keypad: Keypad::default(),
            video_interrupts: 0,
            is_dma_active: false,
            cpu_cycles: 0,
            is_resuming: false,
            is_interrupted: false,
            is_locked: false,
        }
    }

    /// 電源を入れてから進んだクロック数。
    pub fn clock(&self) -> u64 {
        self.clock
    }

    /// 割り込みの要求が来るまで、CPU が止まっているか。
    pub fn is_halted(&self) -> bool {
        self.is_halted
    }

    /// 押しているボタンを伝える。
    pub fn set_buttons(&mut self, buttons: Buttons) {
        if self.keypad.set_buttons(buttons) {
            self.interrupts.request(interrupt::KEYPAD);
        }
    }

    /// 次に V-Blank が始まる時刻。
    pub fn next_vblank(&self) -> u64 {
        self.video.next_vblank()
    }

    /// 電源を入れ直すために、カセットを取り出す。
    pub fn take_cartridge(&mut self) -> Cartridge {
        std::mem::take(&mut self.cartridge)
    }

    pub fn cartridge(&self) -> &Cartridge {
        &self.cartridge
    }

    pub fn cartridge_mut(&mut self) -> &mut Cartridge {
        &mut self.cartridge
    }

    pub fn video(&self) -> &Video {
        &self.video
    }

    pub fn audio(&self) -> &Audio {
        &self.audio
    }

    /// 前のフレームの音を捨てる。
    pub fn clear_audio(&mut self) {
        self.audio.clear_samples();
    }

    /// 音を、いまの時刻まで進める。ほかのものと違い、必要なときにだけ進む。
    pub fn finish_audio(&mut self) {
        self.audio.catch_up(self.clock);
    }

    /// CPU が止まっている間、次に何かが起きるまで進める。
    pub fn advance_halted(&mut self) {
        // 止まる前の読み書きの扱いが残ると、割り込みの合図が早く進む。
        self.is_resuming = false;
        if self.dma.is_running() {
            // この間に出た要求は、DMA が終わるまでに、CPU を動かす用意も終わっている。
            self.run_dma(0);
        } else if self.interrupts.has_request() {
            self.advance(WAKE_DELAY);
        } else {
            // 出たばかりの要求は、次のクロックで効く。
            let cycles = if self.interrupts.has_pending() {
                1
            } else {
                (self.scheduler.next() - self.clock).max(1) as u32
            };
            self.advance(cycles);
            return;
        }
        self.is_halted = !self.interrupts.has_request();
    }

    #[inline]
    fn advance(&mut self, cycles: u32) {
        let end = self.clock + u64::from(cycles);
        // 途中で何も起きず、割り込みの合図の進み方も変わらないなら、一度に進められる。
        if end < self.scheduler.next()
            && !self.is_resuming
            && (!self.is_dma_active || self.cpu_cycles == 0)
        {
            self.clock = end;
            self.prefetch.advance(cycles);
            self.interrupts
                .advance(cycles, self.is_dma_active || self.is_halted);
            return;
        }
        self.advance_to(end);
    }

    #[inline(never)]
    fn advance_to(&mut self, end: u64) {
        while self.clock < end {
            let span = (end.min(self.scheduler.next()) - self.clock) as u32;
            self.clock += u64::from(span);
            self.prefetch.advance(span);
            if self.is_dma_active {
                let running = span.min(self.cpu_cycles);
                self.cpu_cycles -= running;
                self.interrupts.advance(running, false);
                self.interrupts.advance(span - running, true);
            } else if self.is_resuming {
                // 止まっていた読み書きは、最後の1クロックで、やっと進む。
                let running = u32::from(self.clock == end);
                self.interrupts.advance(span - running, true);
                self.interrupts.advance(running, false);
            } else {
                // HALT 中は、要求が CPU への合図にならない。
                self.interrupts.advance(span, self.is_halted);
            }
            while let Some(event) = self.scheduler.take_due(self.clock) {
                self.handle(event);
            }
        }
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Video => self.advance_video(),
            Event::VBlankInterrupt => self.interrupts.request_vblank(),
            Event::VideoInterrupt => {
                self.interrupts
                    .request(std::mem::take(&mut self.video_interrupts));
            }
            Event::TimerWrite => {
                let interrupts = self.timers.apply_writes(self.clock);
                self.interrupts
                    .request(u16::from(interrupts) * interrupt::TIMER0);
                self.schedule_overflow();
            }
            Event::TimerOverflow => {
                let overflow = self.timers.overflow(self.clock);
                self.interrupts
                    .request(u16::from(overflow.interrupts) * interrupt::TIMER0);
                self.schedule_overflow();
                let requests = self.audio.advance_fifos(overflow.timers, self.clock);
                if requests != 0 {
                    self.dma
                        .trigger_fifos(requests, self.clock + FIFO_DMA_DELAY);
                    self.schedule_dma();
                }
            }
            Event::DmaStart => {
                self.dma.start(self.clock);
                self.schedule_dma();
            }
        }
    }

    fn schedule_overflow(&mut self) {
        self.scheduler
            .set(Event::TimerOverflow, self.timers.next_overflow());
    }

    fn schedule_dma(&mut self) {
        self.scheduler.set(Event::DmaStart, self.dma.next_start());
    }

    /// 画面の割り込みを、少し後に出す。
    fn request_video(&mut self, mut interrupts: u16) {
        if interrupts & interrupt::VBLANK != 0 {
            interrupts &= !interrupt::VBLANK;
            self.scheduler.set(
                Event::VBlankInterrupt,
                Some(self.clock + VBLANK_INTERRUPT_DELAY),
            );
        }
        if interrupts == 0 {
            return;
        }
        self.video_interrupts |= interrupts;
        self.scheduler.set(
            Event::VideoInterrupt,
            Some(self.clock + VIDEO_INTERRUPT_DELAY),
        );
    }

    fn advance_video(&mut self) {
        let (progress, wait) = self.video.advance();
        self.scheduler.set(Event::Video, Some(self.clock + wait));
        self.request_video(progress.interrupts);
        if progress.enters_hblank {
            if progress.line < HEIGHT as u16 {
                self.dma
                    .trigger(Trigger::HBlank, self.clock + HBLANK_DMA_DELAY);
            }
        } else {
            if progress.enters_vblank {
                self.dma
                    .trigger(Trigger::VBlank, self.clock + VBLANK_DMA_DELAY);
            }
            self.dma
                .advance_capture(progress.line, self.clock + CAPTURE_DMA_DELAY);
        }
        self.schedule_dma();
    }

    /// 動ける DMA を、すべて終わるまで動かす。`cpu_cycles` は、その間に CPU が進める内部サイクル。
    fn run_dma(&mut self, cpu_cycles: u32) {
        self.is_dma_active = true;
        self.cpu_cycles = cpu_cycles;
        self.advance(1);
        let mut previous = None;
        let limit = self.clock + DMA_LIMIT;
        while self.clock < limit
            && let Some(unit) = self.dma.next()
        {
            // ほかの DMA に割り込まれたあとは、続きの読み書きにならない。
            let is_sequential = !unit.is_first && previous == Some(unit.channel);
            self.transfer(unit, is_sequential);
            previous = Some(unit.channel);
        }
        // CPU にバスを返す。止まっていれば、返す相手がいない。
        if !self.is_halted {
            self.advance(1);
        }
        self.is_dma_active = false;
        self.is_interrupted = true;
    }

    fn transfer(&mut self, unit: Unit, is_sequential: bool) {
        let size = if unit.is_word { 4 } else { 2 };
        // BIOS などは DMA から読めず、前に読んだ値が残る。
        if unit.source < 0x0200_0000 {
            self.advance(1);
        } else {
            let value = self.read(unit.source, size, is_sequential);
            let value = if unit.is_word {
                value
            } else {
                value * 0x1_0001
            };
            self.dma.set_latch(unit.channel, value);
        }
        let value = self.dma.latch(unit.channel);
        self.latch = value;
        let value = extract(value, unit.destination, size);
        self.write(unit.destination, size, value, is_sequential);
        if self.dma.finish(unit) {
            self.interrupts.request(interrupt::DMA0 << unit.channel);
        }
    }

    /// DMA が HALT を書いたら、CPU は命令の途中でも、その場で止まる。
    ///
    /// 目覚めないときに戻れなくなるので、1フレームで打ち切る。続きは、命令のあとで待つ。
    fn wait_in_halt(&mut self) {
        if !self.is_halted {
            return;
        }
        let limit = self.clock + CYCLES_PER_FRAME;
        while self.is_halted && self.clock < limit {
            self.advance_halted();
        }
        // DMA から、バスを受け取る。
        self.advance(1);
    }

    /// CPU の読み書きの前に、待っている DMA を動かす。続きの読み書きになるかを返す。
    fn begin(&mut self, timing: Timing) -> bool {
        let limit = self.clock + DMA_LIMIT;
        while self.dma.is_running() && !self.is_locked && self.clock < limit {
            self.run_dma(0);
            self.wait_in_halt();
        }
        self.is_resuming = std::mem::take(&mut self.is_interrupted);
        timing == Timing::Sequential && !self.is_resuming
    }

    /// 先読みを止める。ちょうど読み終わるところなら、1クロック待つ。
    fn stop_prefetch(&mut self) {
        if self.prefetch.stop() {
            self.advance(1);
        }
    }

    /// カセットの ROM を読み書きする時間を進める。先読みは止まる。
    fn advance_rom(&mut self, address: u32, size: u32, is_sequential: bool) {
        self.stop_prefetch();
        self.advance(self.rom_cycles(address, size, is_sequential));
    }

    /// セーブ用のメモリを読み書きする時間を進める。先読みは止まる。
    fn advance_save(&mut self) {
        self.stop_prefetch();
        self.advance(self.waits.save());
    }

    fn rom_cycles(&self, address: u32, size: u32, is_sequential: bool) -> u32 {
        let first = self.waits.rom(address, is_sequential);
        if size == 4 {
            first + self.waits.rom(address, true)
        } else {
            first
        }
    }

    /// 画面のメモリを、16ビットずつ `count` 回読み書きする時間を進める。
    ///
    /// 画面が同じメモリを読んでいるクロックは、空くまで待つ。
    fn advance_video_memory(&mut self, address: u32, count: u32) {
        let mut end = self.clock;
        for index in 0..count {
            while self.video.is_busy(address + 2 * index, end) {
                end += 1;
            }
            end += 1;
        }
        self.advance((end - self.clock) as u32);
    }

    /// 時間を進めて、`size` バイト読む。番地は、大きさにそろえて読む。
    fn read(&mut self, address: u32, size: u32, is_sequential: bool) -> u32 {
        let offset = address as usize;
        match address >> 24 {
            0x02 => {
                self.advance(3 * narrow_cycles(size));
                load(&self.work[..], offset & 0x3_FFFF, size)
            }
            0x03 => {
                self.advance(1);
                let value = load(&self.internal[..], offset & 0x7FFF, size);
                self.set_internal_latch(address, size, value);
                value
            }
            0x04 => {
                self.advance(1);
                if (0x60..0xA0).contains(&(address & 0xFF_FFFF)) {
                    self.audio.catch_up(self.clock);
                }
                self.read_register(address, size)
            }
            0x05 | 0x06 => {
                self.advance_video_memory(address, narrow_cycles(size));
                self.video.read_memory(address, size)
            }
            0x07 => {
                self.advance_video_memory(address, 1);
                // ここの終わりから続けて読むと、カセットの先頭に入る。
                self.cartridge.disconnect();
                self.video.read_memory(address, size)
            }
            0x08..=0x0D => {
                let is_sequential = is_sequential && self.cartridge.can_continue();
                self.advance_rom(address, size, is_sequential);
                let address = address & !(size - 1);
                let low = u32::from(self.cartridge.read(address & !1, is_sequential));
                match size {
                    4 => low | u32::from(self.cartridge.read(address + 2, true)) << 16,
                    2 => low,
                    _ => low >> (8 * (address & 1)) & 0xFF,
                }
            }
            0x0E | 0x0F => {
                self.advance_save();
                // 8ビットの幅しかなく、同じ値が並ぶ。
                let value = u32::from(self.cartridge.read_save(address));
                extract(value * 0x101_0101, address, size)
            }
            _ => {
                self.advance(1);
                self.open_bus(address, size)
            }
        }
    }

    /// 時間を進めて、`size` バイト書く。
    fn write(&mut self, address: u32, size: u32, value: u32, is_sequential: bool) {
        let offset = address as usize;
        match address >> 24 {
            0x02 => {
                self.advance(3 * narrow_cycles(size));
                store(&mut self.work[..], offset & 0x3_FFFF, size, value);
            }
            0x03 => {
                self.advance(1);
                store(&mut self.internal[..], offset & 0x7FFF, size, value);
                self.set_internal_latch(address, size, value);
            }
            0x04 => {
                self.advance(1);
                self.write_register(address, size, value);
            }
            0x05 | 0x06 => {
                self.advance_video_memory(address, narrow_cycles(size));
                self.video.catch_up(self.clock);
                self.video.write_memory(address, size, value);
            }
            0x07 => {
                self.advance_video_memory(address, 1);
                self.video.catch_up(self.clock);
                self.video.write_memory(address, size, value);
            }
            0x08..=0x0D => {
                let is_sequential = is_sequential && self.cartridge.can_continue();
                self.advance_rom(address, size, is_sequential);
                let address = address & !(size - 1);
                // 1バイトの書き込みでは、線の上と下に、同じ値が出る。
                let low = if size == 1 { value * 0x101 } else { value };
                self.cartridge.write(address, low as u16, is_sequential);
                if size == 4 {
                    let high = (value >> 16) as u16;
                    self.cartridge.write(address + 2, high, true);
                }
            }
            0x0E | 0x0F => {
                self.advance_save();
                // 番地の位置にあたる1バイトだけが書かれる。
                let value = value >> (8 * (address & (size - 1)));
                self.cartridge.write_save(address, value as u8);
            }
            _ => self.advance(1),
        }
    }

    /// 命令を読む。
    fn fetch(&mut self, address: u32, size: u32, timing: Timing) -> u32 {
        let is_sequential = self.begin(timing);
        let region = address >> 24;
        self.is_in_bios = address < BIOS_SIZE as u32;
        let value = match region {
            0x00 if self.is_in_bios => {
                self.advance(1);
                self.bios_latch = load(&self.bios[..], address as usize & !3, 4);
                extract(self.bios_latch, address, size)
            }
            0x08..=0x0D => self.fetch_rom(address, size, is_sequential),
            _ => self.read(address, size, is_sequential),
        };
        self.set_latch(address, size, value);
        value
    }

    fn fetch_rom(&mut self, address: u32, size: u32, is_sequential: bool) -> u32 {
        if !self.waits.is_prefetch_enabled() {
            return self.read(address, size, is_sequential);
        }
        if let Some(wait) = self.prefetch.wait(address, size / 2, is_sequential) {
            if wait == 0 {
                // 先に取り出すので、空いた分をすぐに読み始められる。
                self.prefetch.take(size / 2);
                if self.is_resuming {
                    self.advance_silently();
                } else {
                    self.advance(1);
                }
            } else {
                self.advance(wait);
                self.prefetch.take(size / 2);
            }
        } else {
            let is_sequential =
                is_sequential && !self.prefetch.is_active() && self.cartridge.can_continue();
            self.advance_rom(address, size, is_sequential);
            self.prefetch
                .start(address + size, self.waits.rom(address, true));
        }
        let low = u32::from(self.cartridge.peek(address));
        if size == 4 {
            low | u32::from(self.cartridge.peek(address + 2)) << 16
        } else {
            low
        }
    }

    /// 読んだ後に、データの線に残る値を覚える。何が残るかは、メモリの作りで変わる。
    fn set_latch(&mut self, address: u32, size: u32, value: u32) {
        self.latch = match (address >> 24, size) {
            // 32ビットの幅があり、まわりも一緒に読まれる。
            (0x00, _) => self.bios_latch,
            (0x07, _) => self.video.read_memory(address, 4),
            (0x03, _) => self.internal_latch,
            (_, 4) => value,
            (_, 2) => value * 0x1_0001,
            _ => value * 0x101_0101,
        };
    }

    /// 0300_0000 からのメモリの線のうち、使った部分だけを変える。
    fn set_internal_latch(&mut self, address: u32, size: u32, value: u32) {
        let (shift, mask) = lane(address, size);
        self.internal_latch = self.internal_latch & !mask | value << shift & mask;
    }

    /// 割り込みの合図を進めずに、1クロック進める。
    ///
    /// DMA に止められた CPU が、先に読んであった命令で動き直すときは、合図が1クロック遅れる。
    /// 実機で確かめたテストROMの答えから決めた。
    fn advance_silently(&mut self) {
        self.is_dma_active = true;
        self.cpu_cycles = 0;
        self.advance(1);
        self.is_dma_active = false;
    }

    /// 何も無い番地を読んだ値。
    fn open_bus(&self, address: u32, size: u32) -> u32 {
        extract(self.latch, address, size)
    }

    fn read_register(&self, address: u32, size: u32) -> u32 {
        let offset = address & 0xFF_FFFC;
        match (self.read_half(offset), self.read_half(offset + 2)) {
            (None, None) => self.open_bus(address, size),
            // 片方だけ読めるときは、もう片方は0になる。
            (low, high) => {
                let word = u32::from(low.unwrap_or(0)) | u32::from(high.unwrap_or(0)) << 16;
                extract(word, address, size)
            }
        }
    }

    /// 読めないレジスタでは `None`。
    fn read_half(&self, offset: u32) -> Option<u16> {
        match offset {
            0x000..=0x056 => self.video.read(offset, self.clock),
            0x060..=0x0A6 => self.audio.read(offset),
            0x0B0..=0x0DE => self.dma.read(offset),
            0x100..=0x10E => Some(self.timers.read(offset, self.clock)),
            0x130 => Some(self.keypad.read()),
            0x132 => Some(self.keypad.read_control()),
            0x204 => Some(self.waits.read()),
            0x206 | 0x302 => Some(0),
            0x200..=0x20A => self.interrupts.read(offset),
            0x300 => Some(self.post_flag.into()),
            _ => None,
        }
    }

    fn write_register(&mut self, address: u32, size: u32, value: u32) {
        let offset = address & 0xFF_FFFE;
        if let 0x0A0..=0x0A6 = offset {
            // どの大きさで書いても、4つ分の音が1回だけ足される。
            let (shift, mask) = lane(address, size);
            let index = (offset >> 2 & 1) as usize;
            self.audio.write_fifo(index, value << shift, mask);
            return;
        }
        match size {
            4 => {
                let offset = offset & !2;
                self.write_half(offset, value as u16, 0xFFFF);
                self.write_half(offset + 2, (value >> 16) as u16, 0xFFFF);
            }
            2 => self.write_half(offset, value as u16, 0xFFFF),
            _ => {
                let value = (value & 0xFF) as u16 * 0x101;
                self.write_half(offset, value, 0xFF << (8 * (address & 1)));
            }
        }
    }

    /// `mask` のビットだけを書く。
    fn write_half(&mut self, offset: u32, value: u16, mask: u16) {
        match offset {
            0x000..=0x056 => {
                self.video.catch_up(self.clock);
                let interrupts = self.video.write(offset, value, mask, self.clock);
                self.request_video(interrupts);
            }
            0x060..=0x09E => {
                self.audio.catch_up(self.clock);
                self.audio.write(offset, value, mask);
            }
            0x0B0..=0x0DE => {
                self.dma.write(offset, value, mask, self.clock + DMA_DELAY);
                self.schedule_dma();
            }
            0x100..=0x10E => {
                self.timers.write(offset, value, mask);
                self.scheduler.set(Event::TimerWrite, Some(self.clock + 1));
            }
            0x132 => {
                if self.keypad.write_control(value, mask) {
                    self.interrupts.request(interrupt::KEYPAD);
                }
            }
            0x204 => self.waits.write(value, mask),
            0x200..=0x20A => self.interrupts.write(offset, value, mask),
            // BIOS の中からだけ書ける。
            0x300 if self.is_in_bios => {
                // 一度立てると、下りない。
                self.post_flag |= (value & mask & 1) as u8;
                // STOP（ビット15）も、HALT と同じに扱う。
                if mask & 0xFF00 != 0 {
                    self.is_halted = true;
                }
            }
            _ => {}
        }
    }

    fn read_by_cpu(&mut self, address: u32, size: u32, timing: Timing) -> u32 {
        let is_sequential = self.begin(timing);
        if address < BIOS_SIZE as u32 {
            self.advance(1);
            // BIOS の外からは読めない。
            let word = if self.is_in_bios {
                load(&self.bios[..], address as usize & !3, 4)
            } else {
                self.bios_latch
            };
            return extract(word, address, size);
        }
        let value = self.read(address, size, is_sequential);
        let is_mapped = match address >> 24 {
            0x04 => address & 0xFF_FFFF < 0x400,
            region => (0x02..0x10).contains(&region),
        };
        if is_mapped {
            self.set_latch(address, size, value);
        }
        value
    }

    fn write_by_cpu(&mut self, address: u32, size: u32, value: u32, timing: Timing) {
        let is_sequential = self.begin(timing);
        self.write(address, size, value, is_sequential);
    }
}

impl Bus for GbaBus {
    fn fetch16(&mut self, address: u32, timing: Timing) -> u16 {
        self.fetch(address, 2, timing) as u16
    }

    fn fetch32(&mut self, address: u32, timing: Timing) -> u32 {
        self.fetch(address, 4, timing)
    }

    fn read8(&mut self, address: u32, timing: Timing) -> u8 {
        self.read_by_cpu(address, 1, timing) as u8
    }

    fn read16(&mut self, address: u32, timing: Timing) -> u16 {
        self.read_by_cpu(address, 2, timing) as u16
    }

    fn read32(&mut self, address: u32, timing: Timing) -> u32 {
        self.read_by_cpu(address, 4, timing)
    }

    fn write8(&mut self, address: u32, value: u8, timing: Timing) {
        self.write_by_cpu(address, 1, value.into(), timing);
    }

    fn write16(&mut self, address: u32, value: u16, timing: Timing) {
        self.write_by_cpu(address, 2, value.into(), timing);
    }

    fn write32(&mut self, address: u32, value: u32, timing: Timing) {
        self.write_by_cpu(address, 4, value, timing);
    }

    fn idle(&mut self, cycles: u32) {
        self.is_resuming = false;
        let mut left = cycles;
        while left != 0 {
            let start = self.clock;
            if self.dma.is_running() {
                self.run_dma(left);
            } else {
                // 次の予定までは、DMA は動き始めない。
                let span = (self.scheduler.next() - start).clamp(1, left.into());
                self.advance(span as u32);
            }
            left = left.saturating_sub((self.clock - start) as u32);
            self.wait_in_halt();
        }
    }

    fn has_interrupt(&self) -> bool {
        self.interrupts.is_signaled()
    }

    fn set_locked(&mut self, is_locked: bool) {
        self.is_locked = is_locked;
    }
}

/// 16ビットの幅のメモリを、待ち時間なしで読み書きする時間。
fn narrow_cycles(size: u32) -> u32 {
    if size == 4 { 2 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_core_api::Button;

    const N: Timing = Timing::NonSequential;

    /// 何もしない命令が入った BIOS と、番地ごとに違う値の入った ROM。
    fn bus() -> GbaBus {
        let rom = (0..0x1000_u32).flat_map(u32::to_le_bytes).collect();
        GbaBus::new(Cartridge::new(rom), Box::new([0xAA; BIOS_SIZE]))
    }

    #[test]
    fn memories_repeat() {
        for (address, size) in [
            (0x0200_0000, 0x4_0000),
            (0x0300_0000, 0x8000),
            (0x0500_0000, 0x400),
            (0x0600_0000, 0x2_0000),
            (0x0700_0000, 0x400),
        ] {
            let mut bus = bus();
            bus.write32(address + size + 4, 0x1234_5678, N);
            assert_eq!(bus.read32(address + 4, N), 0x1234_5678);
            assert_eq!(bus.read16(address + 0x80_0000 + 6, N), 0x1234);
        }
        // 画面用メモリの最後の32KBは、その前の32KBと同じ。
        let mut bus = bus();
        bus.write16(0x0601_8000, 0xABCD, N);
        assert_eq!(bus.read16(0x0601_0000, N), 0xABCD);
    }

    #[test]
    fn accesses_take_the_documented_cycles() {
        for (address, cycles) in [
            (0x0000_0000, [1, 1, 1]),
            (0x0200_0000, [3, 3, 6]),
            (0x0300_0000, [1, 1, 1]),
            (0x0400_0000, [1, 1, 1]),
            (0x0500_0000, [1, 1, 2]),
            (0x0600_0000, [1, 1, 2]),
            (0x0700_0000, [1, 1, 1]),
            (0x0800_0000, [5, 5, 8]),
            (0x0E00_0000, [5, 5, 5]),
        ] {
            let mut bus = bus();
            // 画面を白くして、画面がメモリを使わないようにする。
            bus.write16(0x0400_0000, 0x80, N);
            let mut times = vec![bus.clock()];
            bus.read8(address, N);
            times.push(bus.clock());
            bus.read16(address, N);
            times.push(bus.clock());
            bus.read32(address, N);
            times.push(bus.clock());
            let actual: Vec<_> = times.windows(2).map(|pair| pair[1] - pair[0]).collect();
            assert_eq!(actual, cycles, "{address:08x}");
        }
    }

    #[test]
    fn prefetch_starts_at_the_end_of_the_cartridge() {
        let mut bus = bus();
        bus.write16(0x0400_0204, 0x4000, N);
        assert_eq!(bus.fetch16(0x0DFF_FFFE, N), 0xFFFF);
        assert_eq!(bus.fetch32(0x0DFF_FFFC, N), 0xFFFF_FFFE);
    }

    #[test]
    fn bios_is_hidden_from_the_outside() {
        let mut bus = bus();
        bus.fetch32(0x0000_0010, N);
        assert_eq!(bus.read32(0x0000_0000, N), 0xAAAA_AAAA);
        bus.bios[0x20..0x24].fill(0xBB);
        bus.fetch32(0x0000_0010, N);
        bus.fetch32(0x0800_0000, N);
        assert_eq!(bus.read32(0x0000_0020, N), 0xAAAA_AAAA, "最後に読んだ命令");
    }

    #[test]
    fn unused_addresses_read_the_last_opcode() {
        let mut bus = bus();
        bus.write32(0x0200_0000, 0x1111_2222, N);
        bus.fetch32(0x0200_0000, N);
        assert_eq!(bus.read32(0x0100_0000, N), 0x1111_2222);
        assert_eq!(bus.read16(0x1000_0002, N), 0x1111);
        // 書き込み専用のレジスタも同じ。
        assert_eq!(bus.read32(0x0400_00B0, N), 0x1111_2222);
        bus.fetch16(0x0200_0000, N);
        assert_eq!(bus.read32(0x0100_0000, N), 0x2222_2222);
    }

    #[test]
    fn half_readable_registers_read_zero_in_the_other_half() {
        let mut bus = bus();
        bus.write16(0x0400_0050, 0x0123, N);
        assert_eq!(bus.read32(0x0400_0050, N), 0x0123);
        bus.write16(0x0400_00BA, 0x0100, N);
        assert_eq!(bus.read32(0x0400_00B8, N), 0x0100_0000);
    }

    #[test]
    fn byte_writes_change_half_of_a_register() {
        let mut bus = bus();
        bus.write16(0x0400_0050, 0x1234, N);
        bus.write8(0x0400_0051, 0x0F, N);
        assert_eq!(bus.read16(0x0400_0050, N), 0x0F34);
    }

    #[test]
    fn byte_writes_to_video_memories() {
        let mut bus = bus();
        bus.write8(0x0500_0001, 0x12, N);
        bus.write8(0x0700_0001, 0x12, N);
        assert_eq!(bus.read16(0x0500_0000, N), 0x1212);
        assert_eq!(bus.read16(0x0700_0000, N), 0);
    }

    #[test]
    fn dma_waits_for_the_blank() {
        let mut bus = bus();
        bus.write32(0x0200_0000, 0x1234_5678, N);
        bus.write32(0x0400_00D4, 0x0200_0000, N);
        bus.write32(0x0400_00D8, 0x0300_0000, N);
        // V-Blank で始まり、終わると割り込む。
        bus.write32(0x0400_00DC, 0xD400_0001, N);
        while bus.read16(0x0400_0006, N) != 159 {
            assert_eq!(bus.read32(0x0300_0000, N), 0);
        }
        while bus.read16(0x0400_0006, N) != 161 {}
        assert_eq!(bus.read32(0x0300_0000, N), 0x1234_5678);
        assert_eq!(bus.read16(0x0400_0202, N), interrupt::DMA0 << 3);
    }

    #[test]
    fn hblank_dma_runs_on_160_lines_of_a_frame() {
        let mut bus = bus();
        bus.write32(0x0400_00B0, 0x0200_0000, N);
        bus.write32(0x0400_00B4, 0x0300_0000, N);
        // 1行に1つずつ、番地を進めながら写す。
        for index in 0..300 {
            bus.write16(0x0200_0000 + 2 * index, 1, N);
        }
        while bus.read16(0x0400_0006, N) != 0 {}
        bus.write32(0x0400_00B8, 0xA200_0001, N);
        for line in [160, 0] {
            while bus.read16(0x0400_0006, N) != line {}
            let copied = (0..300).filter(|index| bus.read16(0x0300_0000 + 2 * index, N) == 1);
            assert_eq!(copied.count(), 160, "{line} 行目");
        }
    }

    /// 音の電源を入れ、混ぜ方（SOUNDCNT_H）を決める。
    fn audio_bus(control: u16) -> GbaBus {
        let mut bus = bus();
        bus.write16(0x0400_0084, 0x80, N);
        bus.write16(0x0400_0082, control, N);
        bus
    }

    /// タイマー0を、100h クロックごとにあふれさせる。
    fn start_timer(bus: &mut GbaBus) {
        bus.write32(0x0400_0100, 0x0080_FF00, N);
    }

    /// 2番目の音を、決めた長さだけ鳴らす。
    fn start_tone(bus: &mut GbaBus) {
        bus.write16(0x0400_0080, 0xFF77, N);
        bus.write16(0x0400_0068, 0xF0BF, N);
        bus.write16(0x0400_006C, 0xC6D6, N);
    }

    /// これまでに音が出たか。
    fn has_sound(bus: &mut GbaBus) -> bool {
        bus.finish_audio();
        bus.audio().samples().iter().any(|sample| *sample != 0)
    }

    #[test]
    fn timer_overflows_request_more_samples() {
        // 使う DMA、混ぜ方、送り先。
        for (channel, control, fifo) in [(1, 0x0304, 0x0400_00A0), (2, 0x3008, 0x0400_00A4)] {
            let mut bus = audio_bus(control);
            for index in 0..0x100 {
                bus.write32(0x0200_0000 + 4 * index, 0x4040_4040, N);
            }
            let dma = 0x0400_00B0 + 12 * channel;
            bus.write32(dma, 0x0200_0000, N);
            bus.write32(dma + 4, fifo, N);
            bus.write16(dma + 10, 0xF600, N);
            start_timer(&mut bus);
            bus.idle(20_000);
            let requests = bus.read16(0x0400_0202, N);
            assert_eq!(requests, interrupt::DMA0 << channel);
            assert!(has_sound(&mut bus), "DMA{channel}");
        }
    }

    #[test]
    fn narrow_writes_change_only_the_written_samples() {
        for (size, value) in [(1, 0x40), (2, 0x5040_u32)] {
            for offset in (0..8).step_by(size) {
                let mut bus = audio_bus(0);
                for fifo in [0x0400_00A0, 0x0400_00A4] {
                    bus.write32(fifo, 0x0403_0201, N);
                }
                bus.write_by_cpu(0x0400_00A0 + offset as u32, size as u32, value, N);
                start_timer(&mut bus);
                // あふれとあふれの間で、高さを見る。
                bus.idle(0x80);
                let samples = [(); 8].map(|()| {
                    bus.idle(0x100);
                    bus.audio().stream_samples()
                });
                let stream = offset / 4;
                let mut expected = [1, 2, 3, 4, 1, 2, 3, 4];
                for (index, byte) in value.to_le_bytes().into_iter().take(size).enumerate() {
                    expected[4 + offset % 4 + index] = byte as i8;
                }
                let written = samples.map(|pair| pair[stream]);
                assert_eq!(written, expected, "{size} {offset}");
                // もう片方の通り道には、足されない。
                let other = samples.map(|pair| pair[1 - stream]);
                assert_eq!(other, [1, 2, 3, 4, 0, 0, 0, 0], "{size} {offset}");
            }
        }
    }

    #[test]
    fn audio_catches_up_before_reads() {
        let mut bus = audio_bus(0);
        start_tone(&mut bus);
        assert_eq!(bus.read16(0x0400_0084, N), 0x82);
        bus.idle(200_000);
        assert_eq!(bus.read16(0x0400_0084, N), 0x80);
    }

    #[test]
    fn audio_catches_up_before_writes() {
        let mut bus = audio_bus(0);
        start_tone(&mut bus);
        bus.idle(50_000);
        bus.write16(0x0400_0084, 0, N);
        assert!(has_sound(&mut bus), "切る前の音");
    }

    #[test]
    fn capture_dma_runs_on_160_lines() {
        let mut bus = bus();
        bus.write32(0x0400_00D4, 0x0200_0000, N);
        bus.write32(0x0400_00D8, 0x0300_0000, N);
        // 1行に1つずつ、番地を進めながら写す。
        for index in 0..200 {
            bus.write16(0x0200_0000 + 2 * index, 1, N);
        }
        while bus.read16(0x0400_0006, N) != 0 {}
        bus.write32(0x0400_00DC, 0xB200_0001, N);
        while bus.read16(0x0400_0006, N) != 170 {}
        let copied = (0..200).filter(|index| bus.read16(0x0300_0000 + 2 * index, N) == 1);
        assert_eq!(copied.count(), 160);
        assert_eq!(bus.read16(0x0400_00DE, N) & 0x8000, 0);
    }

    #[test]
    fn dmas_starting_each_other_return() {
        let mut bus = bus();
        // DMA0 と DMA1 が、互いの制御のレジスタに、始める設定を書き続ける。
        let control = 0x8000 | 2 << 7 | 2 << 5;
        bus.write16(0x0300_0000, control, N);
        for (channel, other, control) in [
            (0x0400_00BC, 0x0400_00BA, 0),
            (0x0400_00B0, 0x0400_00C6, control),
        ] {
            bus.write32(channel, 0x0300_0000, N);
            bus.write32(channel + 4, other, N);
            bus.write16(channel + 8, 4, N);
            bus.write16(channel + 10, control, N);
        }
        bus.idle(2);
        let start = bus.clock();
        bus.read16(0x0300_0000, N);
        assert_eq!((bus.clock() - start) / DMA_LIMIT, 1);
    }

    /// 0200_0000 に置いた `bits` を、DMA3 で EEPROM に送る。
    fn send_to_eeprom(bus: &mut GbaBus, bits: &str) {
        for (index, bit) in (0..).zip(bits.bytes()) {
            bus.write16(0x0200_0000 + 2 * index, (bit - b'0').into(), N);
        }
        copy_by_dma3(bus, 0x0200_0000, 0x0D00_0000, bits.len() as u32);
    }

    fn copy_by_dma3(bus: &mut GbaBus, source: u32, destination: u32, count: u32) {
        bus.write32(0x0400_00D4, source, N);
        bus.write32(0x0400_00D8, destination, N);
        bus.write32(0x0400_00DC, 0x8000_0000 | count, N);
        bus.idle(2);
        while bus.read16(0x0400_00DE, N) & 0x8000 != 0 {}
    }

    #[test]
    fn eeprom_is_used_through_dma() {
        let mut rom = vec![0; 0x1000];
        rom[0x100..0x10B].copy_from_slice(b"EEPROM_V124");
        let mut bus = GbaBus::new(Cartridge::new(rom), Box::new([0; BIOS_SIZE]));
        let size = |bus: &GbaBus| bus.cartridge().save_info().map(|info| info.size);
        assert_eq!(size(&bus), Some(0x200));
        let address = "00000000000001";
        let data = format!("{:064b}", 0x0123_4567_89AB_CDEF_u64);
        send_to_eeprom(&mut bus, &format!("10{address}{data}0"));
        assert_eq!(bus.read16(0x0D00_0000, N), 1, "書き込みが終わった印");
        assert_eq!(size(&bus), Some(0x2000));

        send_to_eeprom(&mut bus, &format!("11{address}0"));
        copy_by_dma3(&mut bus, 0x0D00_0000, 0x0300_0000, 68);
        let mut read = |index: u32| char::from(b'0' + bus.read16(0x0300_0000 + 2 * index, N) as u8);
        assert_eq!(
            (0..68).map(&mut read).collect::<String>(),
            format!("0000{data}")
        );
    }

    #[test]
    fn word_writes_to_the_cartridge_are_aligned() {
        for address in [0x0800_00C4, 0x0800_00C6] {
            let mut rom = vec![0; 0x1000];
            rom[0x100..0x10B].copy_from_slice(b"SIIRTC_V001");
            let mut bus = GbaBus::new(Cartridge::new(rom), Box::new([0; BIOS_SIZE]));
            // 時計の端子を読めるようにする。
            bus.write16(0x0800_00C8, 1, N);
            bus.write32(address, 0x000F_0005, N);
            assert_eq!(bus.read32(0x0800_00C4, N), 0x000F_0005, "{address:08x}");
        }
    }

    #[test]
    fn swap_is_not_split_by_dma() {
        let mut bus = bus();
        bus.write32(0x0400_00B0, 0x0200_0000, N);
        bus.write32(0x0400_00B4, 0x0300_0000, N);
        bus.write32(0x0400_00B8, 0x8400_0001, N);
        bus.set_locked(true);
        bus.read32(0x0200_0000, N);
        assert_eq!(bus.read16(0x0400_00BA, N) & 0x8000, 0x8000, "まだ動かない");
        bus.set_locked(false);
        bus.read32(0x0200_0000, N);
        assert_eq!(bus.read16(0x0400_00BA, N) & 0x8000, 0);
    }

    #[test]
    fn halt_ends_with_an_enabled_request() {
        let mut bus = bus();
        bus.write16(0x0400_0200, interrupt::VBLANK, N);
        bus.write16(0x0400_0004, 1 << 3, N);
        // BIOS の外からは止められない。
        bus.fetch32(0x0800_0000, N);
        bus.write8(0x0400_0301, 0, N);
        assert!(!bus.is_halted());
        bus.fetch32(0x0000_0000, N);
        bus.write8(0x0400_0301, 0, N);
        assert!(bus.is_halted());
        while bus.is_halted() {
            bus.advance_halted();
        }
        assert_eq!(bus.clock(), 41_075);
    }

    #[test]
    fn halt_ends_with_a_button() {
        let mut bus = bus();
        bus.write16(0x0400_0200, interrupt::KEYPAD, N);
        bus.write16(0x0400_0132, 0x4001, N);
        bus.fetch32(0x0000_0000, N);
        bus.write8(0x0400_0301, 0, N);
        bus.set_buttons(Buttons::from_iter([Button::South]));
        bus.advance_halted();
        assert!(bus.is_halted());
        bus.set_buttons(Buttons::from_iter([Button::South, Button::East]));
        while bus.is_halted() {
            bus.advance_halted();
        }
        assert_eq!(bus.read16(0x0400_0130, N), 0x3FC);
        assert_eq!(bus.read32(0x0400_0130, N), 0x4001_03FC);
    }

    #[test]
    fn halt_ends_with_a_timer_interrupt() {
        let mut bus = bus();
        bus.write16(0x0400_0200, interrupt::TIMER0, N);
        bus.fetch32(0x0000_0000, N);
        // 100h 数えると、あふれて割り込む。
        bus.write32(0x0400_0100, 0x00C0_FF00, N);
        let start = bus.clock();
        bus.write8(0x0400_0301, 0, N);
        while bus.is_halted() {
            bus.advance_halted();
        }
        assert_eq!(bus.clock(), start + 0x105);
    }

    #[test]
    fn dma_before_halt_does_not_hurry_the_interrupt() {
        // 目覚めてから、割り込みの合図が出るまで。
        let delay = |has_dma: bool| {
            let mut bus = bus();
            bus.write16(0x0400_0200, interrupt::TIMER0, N);
            bus.write16(0x0400_0208, 1, N);
            bus.write32(0x0400_0100, 0x00C0_FF00, N);
            bus.fetch32(0x0000_0000, N);
            if has_dma {
                bus.write32(0x0400_00B0, 0x0200_0000, N);
                bus.write32(0x0400_00B4, 0x0300_0000, N);
                bus.write32(0x0400_00B8, 0x8000_0001, N);
                bus.idle(2);
            }
            bus.write8(0x0400_0301, 0, N);
            assert_eq!(bus.is_resuming, has_dma);
            while bus.is_halted() {
                bus.advance_halted();
            }
            let start = bus.clock();
            while !bus.has_interrupt() {
                bus.fetch32(0x0000_0000, N);
            }
            bus.clock() - start
        };
        assert_eq!(delay(true), delay(false));
    }

    #[test]
    fn dma_can_halt_in_the_middle_of_an_instruction() {
        let mut bus = bus();
        bus.write16(0x0400_0200, interrupt::TIMER0, N);
        bus.write32(0x0400_0100, 0x00C0_FF00, N);
        let start = bus.clock();
        bus.fetch32(0x0000_0000, N);
        bus.write32(0x0400_00B0, 0x0300_0000, N);
        bus.write32(0x0400_00B4, 0x0400_0300, N);
        bus.write32(0x0400_00B8, 0x8000_0001, N);
        bus.idle(2);
        // この読み込みの前に DMA が動き、割り込みの要求が出るまで進まない。
        bus.read32(0x0300_0000, N);
        assert!(!bus.is_halted());
        assert_eq!(bus.clock(), start + 0x107);
    }

    #[test]
    fn dma_halt_without_interrupts_returns() {
        let mut bus = bus();
        bus.fetch32(0x0000_0000, N);
        bus.write32(0x0400_00B0, 0x0300_0000, N);
        bus.write32(0x0400_00B4, 0x0400_0300, N);
        bus.write32(0x0400_00B8, 0x8000_0001, N);
        bus.idle(2);
        bus.read32(0x0300_0000, N);
        assert!(bus.is_halted());
    }
}
