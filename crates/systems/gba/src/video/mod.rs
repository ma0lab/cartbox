//! 画面。
//!
//! 絵は1行ずつ描く。行の途中で、メモリやレジスタが書き換わるときは、そこまでを先に描く。

mod background;
mod compose;
mod objects;
mod registers;

use crate::interrupt;
use crate::memory::{load, store};
use background::{Line, TRANSPARENT};
use objects::{Dot, Objects};
use registers::Registers;

pub const WIDTH: usize = 240;
pub const HEIGHT: usize = 160;

/// 1行のクロック数。
const CYCLES_PER_LINE: u64 = 1232;
/// 行の始まりから、H-Blank になるまで。
const HBLANK_START: u64 = 1006;
/// 行の始まりから、最初のドットが出るまで。
const FIRST_DOT: u64 = 46;
const CYCLES_PER_DOT: u64 = 4;
/// 行の始まりから、拡大・回転の基準の位置を読むまで。
const REFERENCE_DELAY: u64 = 2;
const VISIBLE_LINES: u16 = HEIGHT as u16;
const LINES: u16 = 228;
pub const CYCLES_PER_FRAME: u64 = CYCLES_PER_LINE * LINES as u64;

/// 起動プログラムが終わった時点の、行と、行の始まりからのクロック数。
const LINE_AFTER_BOOT: u16 = 126;
const CYCLE_AFTER_BOOT: u64 = 827;

const STATUS_VBLANK: u16 = 1 << 0;
const STATUS_HBLANK: u16 = 1 << 1;
const STATUS_VCOUNT: u16 = 1 << 2;
const STATUS_VBLANK_INTERRUPT: u16 = 1 << 3;
const STATUS_HBLANK_INTERRUPT: u16 = 1 << 4;
const STATUS_VCOUNT_INTERRUPT: u16 = 1 << 5;

/// 画面が進んで起きたこと。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// 出す割り込み。
    pub interrupts: u16,
    pub enters_vblank: bool,
    pub enters_hblank: bool,
    pub line: u16,
}

/// 拡大・回転する背景（BG2・BG3）の、いまの行の基準の位置。
#[derive(Clone, Copy, Default)]
struct Reference {
    position: [i32; 2],
    /// モザイクで使う、マスの一番上の行の位置。
    mosaic: [i32; 2],
    /// レジスタに書かれた。次の行の始まりで、読み直す。
    is_written: bool,
}

/// 四角い窓の、中にいるかどうか。始まりの線で入り、終わりの線で出る。
#[derive(Clone, Copy, Default)]
struct Window {
    is_inside_x: bool,
    is_inside_y: bool,
}

pub struct Video {
    palette: Box<[u8; 0x400]>,
    vram: Box<[u8; 0x1_8000]>,
    oam: Box<[u8; 0x400]>,
    registers: Registers,
    line: u16,
    is_hblank: bool,
    /// いまの行が始まった時刻。電源を入れる前なら、桁があふれた値になる。
    line_start: u64,
    /// 直前の3行の始まりでの DISPCNT。新しいものから順に並ぶ。
    controls: [u16; 3],
    references: [Reference; 2],
    windows: [Window; 2],
    objects: Objects,
    /// 横のモザイクで、使い回しているスプライトのドット。
    object_mosaic: Dot,
    /// 背景ごとの、いまの行の色。
    lines: Box<[Line; 4]>,
    /// いまの行の、描き終えたドット数。
    drawn: usize,
    /// RGBA各8ビット。
    pixels: Vec<u8>,
}

impl Video {
    /// 起動プログラムが終わった直後の状態。次に進むまでのクロック数も返す。
    pub fn after_boot(clock: u64) -> (Self, u64) {
        let video = Self {
            palette: Box::new([0; 0x400]),
            vram: Box::new([0; 0x1_8000]),
            oam: Box::new([0; 0x400]),
            registers: Registers::after_boot(),
            line: LINE_AFTER_BOOT,
            is_hblank: false,
            line_start: clock.wrapping_sub(CYCLE_AFTER_BOOT),
            controls: [0; 3],
            references: [Reference::default(); 2],
            windows: [Window::default(); 2],
            objects: Objects::new(),
            object_mosaic: Dot::EMPTY,
            lines: Box::new([[TRANSPARENT; WIDTH]; 4]),
            drawn: WIDTH,
            pixels: vec![0xFF; WIDTH * HEIGHT * 4],
        };
        (video, HBLANK_START - CYCLE_AFTER_BOOT)
    }

    /// 最後に描いた画面。RGBA各8ビット。
    pub fn frame(&self) -> &[u8] {
        &self.pixels
    }

    /// 次に V-Blank が始まる時刻。
    pub fn next_vblank(&self) -> u64 {
        let lines = (VISIBLE_LINES + LINES - self.line - 1) % LINES + 1;
        self.line_start
            .wrapping_add(u64::from(lines) * CYCLES_PER_LINE)
    }

    /// 行の区切りを1つ進める。次の区切りまでのクロック数も返す。
    pub fn advance(&mut self) -> (Progress, u64) {
        let status = self.registers.get(0x04);
        let mut progress = Progress::default();
        self.is_hblank = !self.is_hblank;
        let wait = if self.is_hblank {
            self.draw_to(WIDTH);
            progress.enters_hblank = true;
            if status & STATUS_HBLANK_INTERRUPT != 0 {
                progress.interrupts |= interrupt::HBLANK;
            }
            CYCLES_PER_LINE - HBLANK_START
        } else {
            self.begin_line();
            if self.line == VISIBLE_LINES {
                progress.enters_vblank = true;
                if status & STATUS_VBLANK_INTERRUPT != 0 {
                    progress.interrupts |= interrupt::VBLANK;
                }
            }
            if self.line == status >> 8 && status & STATUS_VCOUNT_INTERRUPT != 0 {
                progress.interrupts |= interrupt::VCOUNT;
            }
            HBLANK_START
        };
        progress.line = self.line;
        (progress, wait)
    }

    fn begin_line(&mut self) {
        self.line = (self.line + 1) % LINES;
        self.line_start = self.line_start.wrapping_add(CYCLES_PER_LINE);
        self.controls = [self.registers.control(), self.controls[0], self.controls[1]];
        for (index, window) in self.windows.iter_mut().enumerate() {
            let value = self.registers.get(0x44 + 2 * index as u32);
            if self.line == value >> 8 {
                window.is_inside_y = true;
            }
            if self.line == value & 0xFF {
                window.is_inside_y = false;
            }
        }
        if self.line < VISIBLE_LINES {
            self.advance_references();
            self.drawn = 0;
            self.object_mosaic = Dot::EMPTY;
        }
        let next = (self.line + 1) % LINES;
        let start = self.line_start.wrapping_add(objects::START);
        let (objects, memory) = self.objects_and_memory();
        objects.begin(
            &memory,
            (next < VISIBLE_LINES).then_some(next.into()),
            start,
        );
    }

    /// 拡大・回転する背景の基準の位置を、次の行に進める。
    fn advance_references(&mut self) {
        for index in 0..2 {
            if self.line == 0 || self.references[index].is_written {
                self.reload_reference(index);
                continue;
            }
            for axis in 0..2 {
                let address = 0x22 + 4 * axis as u32 + 0x10 * index as u32;
                self.references[index].position[axis] +=
                    i32::from(self.registers.get(address) as i16);
            }
            self.hold_reference(index);
        }
    }

    /// 基準の位置を、レジスタから読み直す。
    fn reload_reference(&mut self, index: usize) {
        self.references[index].position = self.registers.reference(index);
        self.references[index].is_written = false;
        self.hold_reference(index);
    }

    /// モザイクのマスの一番上の行なら、その位置を覚える。
    fn hold_reference(&mut self, index: usize) {
        let height = self.registers.background(2 + index).mosaic.1;
        if usize::from(self.line).is_multiple_of(height) {
            self.references[index].mosaic = self.references[index].position;
        }
    }

    /// `clock` までに出るドットを描き、スプライトの用意も進める。書き換える前に呼ぶ。
    pub fn catch_up(&mut self, clock: u64) {
        if self.drawn < WIDTH {
            let cycles = clock.wrapping_sub(self.line_start);
            let dots = cycles.saturating_sub(FIRST_DOT).div_ceil(CYCLES_PER_DOT);
            self.draw_to((dots as usize).min(WIDTH));
        }
        let (objects, memory) = self.objects_and_memory();
        objects.advance(&memory, clock);
    }

    fn objects_and_memory(&mut self) -> (&mut Objects, objects::Memory<'_>) {
        let memory = objects::Memory {
            registers: &self.registers,
            vram: &self.vram,
            oam: &self.oam,
        };
        (&mut self.objects, memory)
    }

    /// 書き込み専用のレジスタでは `None`。
    pub fn read(&self, address: u32, clock: u64) -> Option<u16> {
        match address {
            0x04 => Some(self.registers.get(0x04) & 0xFF38 | self.status(clock)),
            0x06 => Some(self.line),
            0x00..=0x0E | 0x48 | 0x4A | 0x50 | 0x52 => Some(self.registers.get(address)),
            _ => None,
        }
    }

    /// `mask` のビットだけを書く。先に [`Video::catch_up`] を呼んでおく。
    ///
    /// すぐに出す割り込みを返す。
    pub fn write(&mut self, address: u32, value: u16, mask: u16, clock: u64) -> u16 {
        if address == 0x06 {
            return 0;
        }
        let old_line = self.registers.get(0x04) >> 8;
        self.registers.set(address, value, mask);
        match address {
            // いまの行を指すように変わっても、割り込みが出る。
            0x04 if old_line != self.line
                && self.registers.get(0x04) >> 8 == self.line
                && self.registers.get(0x04) & STATUS_VCOUNT_INTERRUPT != 0 =>
            {
                return interrupt::VCOUNT;
            }
            0x28..=0x2E | 0x38..=0x3E => {
                let index = (address >> 4) as usize - 2;
                self.references[index].is_written = true;
                if self.line < VISIBLE_LINES
                    && clock.wrapping_sub(self.line_start) < REFERENCE_DELAY
                {
                    self.reload_reference(index);
                }
            }
            _ => {}
        }
        0
    }

    fn status(&self, clock: u64) -> u16 {
        let cycle = clock.wrapping_sub(self.line_start);
        let mut status = 0;
        // 最後の行では、もう V-Blank ではない。
        if (VISIBLE_LINES..LINES - 1).contains(&self.line) {
            status |= STATUS_VBLANK;
        }
        // 次の2つは、区切りの1クロック後に変わる。
        if self.is_hblank && cycle > HBLANK_START {
            status |= STATUS_HBLANK;
        }
        let line = if cycle == 0 {
            (self.line + LINES - 1) % LINES
        } else {
            self.line
        };
        if line == self.registers.get(0x04) >> 8 {
            status |= STATUS_VCOUNT;
        }
        status
    }

    /// パレット・画面用メモリ・OAM（0500_0000〜07FF_FFFF）を、`size` バイト読む。
    pub fn read_memory(&self, address: u32, size: u32) -> u32 {
        let offset = address as usize & 0x3FF;
        match address >> 24 {
            0x05 => load(&self.palette[..], offset, size),
            0x06 => self
                .vram_offset(address)
                .map_or(0, |offset| load(&self.vram[..], offset, size)),
            _ => load(&self.oam[..], offset, size),
        }
    }

    /// パレット・画面用メモリ・OAM に、`size` バイト書く。先に [`Video::catch_up`] を呼んでおく。
    pub fn write_memory(&mut self, address: u32, size: u32, value: u32) {
        let offset = address as usize & 0x3FF;
        match (address >> 24, size) {
            // 8ビットの書き込みは、16ビットに広がる。
            (0x05, 1) => store(&mut self.palette[..], offset, 2, (value & 0xFF) * 0x101),
            (0x05, _) => store(&mut self.palette[..], offset, size, value),
            (0x06, 1) => self.write_vram8(address, value as u8),
            (0x06, _) => {
                if let Some(offset) = self.vram_offset(address) {
                    store(&mut self.vram[..], offset, size, value);
                }
            }
            // OAM への8ビットの書き込みは、無視される。
            (_, 1) => {}
            _ => store(&mut self.oam[..], offset, size, value),
        }
    }

    /// 画面用メモリへの8ビットの書き込み。16ビットに広がるか、無視される。
    fn write_vram8(&mut self, address: u32, value: u8) {
        let Some(offset) = self.vram_offset(address) else {
            return;
        };
        if offset < self.registers.object_area() {
            self.vram[offset & !1..][..2].fill(value);
        }
    }

    /// 画面用メモリの中の位置。128KB ごとに繰り返し、最後の32KB は、その前の32KB と同じ。
    ///
    /// 絵を1ドットずつ持つ画面モードでは、最後の32KB の前半に何も無い。
    fn vram_offset(&self, address: u32) -> Option<usize> {
        let offset = (address & 0x1_FFFF) as usize;
        match offset {
            0..0x1_8000 => Some(offset),
            0x1_8000..0x1_C000 if self.registers.is_bitmap() => None,
            _ => Some(offset - 0x8000),
        }
    }

    /// CPU や DMA の1クロックの読み書きが、画面の読み込みとぶつかるか。
    pub fn is_busy(&mut self, address: u32, clock: u64) -> bool {
        let cycle = clock.wrapping_sub(self.line_start);
        match address >> 24 {
            0x05 => self.uses_palette(cycle),
            0x06 => {
                let Some(offset) = self.vram_offset(address) else {
                    return false;
                };
                if offset < self.registers.object_area() {
                    self.uses_backgrounds(cycle)
                } else {
                    let (objects, memory) = self.objects_and_memory();
                    objects.uses_vram(&memory, clock)
                }
            }
            _ => {
                let (objects, memory) = self.objects_and_memory();
                objects.uses_oam(&memory, clock)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `line` 行目が始まったところまで進める。
    fn advance_to(video: &mut Video, line: u16) -> Progress {
        loop {
            let (progress, _) = video.advance();
            if progress.line == line && !progress.enters_hblank {
                return progress;
            }
        }
    }

    /// 行の始まりから `cycle` クロック目の DISPSTAT。
    fn status(video: &Video, cycle: u64) -> u16 {
        video.read(0x04, video.line_start + cycle).unwrap()
    }

    #[test]
    fn a_frame_has_228_lines() {
        let (mut video, _) = Video::after_boot(CYCLE_AFTER_BOOT);
        advance_to(&mut video, 0);
        let mut cycles = 0;
        for _ in 0..2 * LINES {
            cycles += video.advance().1;
        }
        assert_eq!((cycles, video.read(0x06, 0)), (CYCLES_PER_FRAME, Some(0)));
    }

    #[test]
    fn status_shows_the_blanks() {
        let (mut video, _) = Video::after_boot(CYCLE_AFTER_BOOT);
        for (line, is_vblank) in [(159, false), (160, true), (226, true), (227, false)] {
            advance_to(&mut video, line);
            assert_eq!(status(&video, 0) & STATUS_VBLANK != 0, is_vblank, "{line}");
            assert_eq!(status(&video, 0) & STATUS_HBLANK, 0);
            video.advance();
            assert_eq!(status(&video, HBLANK_START) & STATUS_HBLANK, 0);
            assert_ne!(status(&video, HBLANK_START + 1) & STATUS_HBLANK, 0);
        }
    }

    #[test]
    fn interrupts_follow_the_status_register() {
        let (mut video, _) = Video::after_boot(CYCLE_AFTER_BOOT);
        assert_eq!(advance_to(&mut video, 160).interrupts, 0);
        video.write(0x04, 100 << 8 | 0x38, 0xFFFF, 0);
        assert_eq!(advance_to(&mut video, 99).interrupts, 0);
        assert_eq!(video.advance().0.interrupts, interrupt::HBLANK);
        assert_eq!(video.advance().0.interrupts, interrupt::VCOUNT);
        assert_eq!(status(&video, 0) & STATUS_VCOUNT, 0);
        assert_ne!(status(&video, 1) & STATUS_VCOUNT, 0);
        assert_eq!(advance_to(&mut video, 160).interrupts, interrupt::VBLANK);
    }

    #[test]
    fn writing_the_current_line_requests_an_interrupt() {
        let (mut video, _) = Video::after_boot(CYCLE_AFTER_BOOT);
        advance_to(&mut video, 100);
        let start = video.line_start;
        // 行の最初のクロックでも同じ。
        for clock in [start, start + 1] {
            // すでに指している行を書き直しても、割り込みは出ない。
            for (line, interrupts) in [(99, 0), (100, interrupt::VCOUNT), (100, 0)] {
                let status = line << 8 | STATUS_VCOUNT_INTERRUPT;
                assert_eq!(video.write(0x04, status, 0xFFFF, clock), interrupts);
            }
        }
    }

    #[test]
    fn byte_writes_depend_on_the_screen_mode() {
        let (mut video, _) = Video::after_boot(CYCLE_AFTER_BOOT);
        for (mode, limit) in [(0, 0x1_0000), (3, 0x1_4000)] {
            video.write(0x00, mode, 0xFFFF, 0);
            video.vram.fill(0);
            video.write_vram8(limit - 1, 0x12);
            video.write_vram8(limit, 0x34);
            let limit = limit as usize;
            assert_eq!(video.vram[limit - 2..limit + 2], [0x12, 0x12, 0, 0]);
        }
    }
}
