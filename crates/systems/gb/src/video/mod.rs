//! 画面。1行456ドット、154行で1フレーム。1サイクルで4ドット進む。

mod palette;
mod render;

use palette::Palettes;

use crate::Model;
use crate::bus::{INTERRUPT_STAT, INTERRUPT_VBLANK};

pub const WIDTH: usize = 160;
pub const HEIGHT: usize = 144;

const FRAME_BYTES: usize = WIDTH * HEIGHT * 4;
const DOTS_PER_LINE: u16 = 456;
const LINES: u8 = 154;
pub const CYCLES_PER_FRAME: u64 = LINES as u64 * DOTS_PER_LINE as u64 / 4;
/// モード2（OAM の検索）が終わる位置。
const OAM_SEARCH_END: u16 = 80;
/// モード3（描画）の最短の長さ。スクロールとスプライトで延びる。
const MIN_DRAWING_DOTS: u16 = 172;

/// LCDC の各ビット。
mod lcdc {
    pub const BACKGROUND: u8 = 1 << 0;
    pub const OBJECTS: u8 = 1 << 1;
    pub const TALL_OBJECTS: u8 = 1 << 2;
    pub const BACKGROUND_MAP: u8 = 1 << 3;
    pub const TILE_DATA: u8 = 1 << 4;
    pub const WINDOW: u8 = 1 << 5;
    pub const WINDOW_MAP: u8 = 1 << 6;
    pub const POWER: u8 = 1 << 7;
}

/// 初代 GB では、STAT に書いた瞬間だけ、モード0・1と LY=LYC の条件がすべて選ばれたようになる。
const STAT_SOURCES_ON_WRITE: u8 = 0x58;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    HBlank = 0,
    VBlank = 1,
    OamSearch = 2,
    Drawing = 3,
}

/// 画面用メモリの1つ分の大きさ。GBカラーには2つある。
const VRAM_BANK_SIZE: usize = 0x2000;

pub struct Video {
    model: Model,
    vram: Box<[u8; VRAM_BANK_SIZE * 2]>,
    /// CPU から見えている画面用メモリの番号。
    vram_bank: u8,
    background_palettes: Palettes,
    object_palettes: Palettes,
    oam: [u8; 0xA0],
    lcdc: u8,
    /// STAT のうち、割り込みの条件を選ぶビット3〜6。
    stat_sources: u8,
    scy: u8,
    scx: u8,
    lyc: u8,
    bgp: u8,
    obp: [u8; 2],
    wy: u8,
    wx: u8,

    line: u8,
    dot: u16,
    /// 画面をつけた直後の行。モード2が無い。
    first_line: bool,
    /// STAT と割り込みのモード。[`Video::mode`] より1サイクル遅れて変わる。
    visible_mode: Mode,
    /// この行のモード3が終わる位置。
    drawing_end: u16,
    /// LY と LYC が同じか。画面が消えている間は変わらない。
    lyc_matched: bool,
    /// 選んだ条件のどれかが成り立っているか。成り立った瞬間だけ割り込む。
    stat_signal: bool,
    /// このフレームで LY が WY に達したか。
    window_reached: bool,
    /// ウィンドウの次に描く行。描いた行だけ進む。
    window_line: u8,
    /// この行で、OAM DMA のために見つからなかったスプライト。ビットの位置が番号。
    hidden_objects: u64,
    /// 画面をつけた直後の1フレームは表示されない。
    skip_frame: bool,

    drawing: Box<[u8]>,
    shown: Box<[u8]>,
}

impl Video {
    pub fn after_boot(model: Model) -> Self {
        Self {
            model,
            vram: Box::new([0; VRAM_BANK_SIZE * 2]),
            vram_bank: 0,
            background_palettes: Palettes::new(),
            object_palettes: Palettes::new(),
            oam: [0; 0xA0],
            lcdc: 0x91,
            stat_sources: 0,
            scy: 0,
            scx: 0,
            lyc: 0,
            bgp: 0xFC,
            obp: [0xFF; 2],
            wy: 0,
            wx: 0,
            // LY は0、モードは1と読める。153行目の中での正確な位置は未確認。
            line: LINES - 1,
            dot: 400,
            first_line: false,
            visible_mode: Mode::VBlank,
            drawing_end: OAM_SEARCH_END + MIN_DRAWING_DOTS,
            lyc_matched: true,
            stat_signal: false,
            window_reached: false,
            window_line: 0,
            hidden_objects: 0,
            skip_frame: false,
            drawing: vec![0xFF; FRAME_BYTES].into(),
            shown: vec![0xFF; FRAME_BYTES].into(),
        }
    }

    /// 最後に描き終えたフレーム（RGBA）。
    pub fn frame(&self) -> &[u8] {
        &self.shown
    }

    /// 1サイクル進め、起きた割り込みのビットを返す。
    pub fn tick(&mut self) -> u8 {
        if !self.is_on() {
            return 0;
        }
        let mut interrupts = 0;
        let previous_mode = self.mode();
        self.dot += 4;
        if self.dot == DOTS_PER_LINE {
            self.dot = 0;
            self.first_line = false;
            self.hidden_objects = 0;
            self.line = (self.line + 1) % LINES;
            match usize::from(self.line) {
                0 => self.restart_window(),
                HEIGHT => self.present(),
                _ => {}
            }
        }
        match (previous_mode, self.mode()) {
            (_, Mode::OamSearch) if self.line == self.wy => self.window_reached = true,
            (Mode::OamSearch | Mode::HBlank, Mode::Drawing) => {
                self.drawing_end = OAM_SEARCH_END + MIN_DRAWING_DOTS + self.extra_drawing_dots();
            }
            (Mode::Drawing, Mode::HBlank) => self.render_line(),
            _ => {}
        }

        if previous_mode == Mode::VBlank && self.visible_mode != Mode::VBlank {
            interrupts |= INTERRUPT_VBLANK;
        }
        self.visible_mode = previous_mode;
        self.lyc_matched = self.compared_line() == Some(self.lyc);
        interrupts | self.update_stat_signal()
    }

    /// 行を描き終えたあとの、CPU が画面用メモリに触れる時間か。画面が消えているときも含む。
    pub fn is_hblank(&self) -> bool {
        self.visible_mode == Mode::HBlank
    }

    /// OAM DMA が動いているサイクルに呼ぶ。モード2で調べている2つのスプライトは、見つからない。
    pub fn hide_objects_by_dma(&mut self) {
        if self.mode() == Mode::OamSearch {
            self.hidden_objects |= 0b11 << (self.dot / 2);
        }
    }

    pub fn read_vram(&self, address: u16) -> u8 {
        if self.is_reading_blocked(Mode::Drawing) {
            return 0xFF;
        }
        self.read_vram_by_dma(address)
    }

    /// DMA からの読み出し。描画中でも読める。
    pub fn read_vram_by_dma(&self, address: u16) -> u8 {
        self.vram[self.vram_index(address)]
    }

    pub fn write_vram(&mut self, address: u16, value: u8) {
        if !self.is_drawing() {
            self.vram[self.vram_index(address)] = value;
        }
    }

    fn vram_index(&self, address: u16) -> usize {
        usize::from(self.vram_bank) * VRAM_BANK_SIZE + usize::from(address & 0x1FFF)
    }

    pub fn read_oam(&self, address: u16) -> u8 {
        if self.is_reading_blocked(Mode::OamSearch) || self.is_reading_blocked(Mode::Drawing) {
            return 0xFF;
        }
        self.oam[usize::from(address & 0xFF)]
    }

    pub fn write_oam(&mut self, address: u16, value: u8) {
        // モード2から3へ移る瞬間だけは書ける。
        let blocked = match self.visible_mode {
            Mode::OamSearch => self.mode() == Mode::OamSearch,
            Mode::Drawing => true,
            Mode::HBlank | Mode::VBlank => false,
        };
        if !blocked {
            self.oam[usize::from(address & 0xFF)] = value;
        }
    }

    /// DMA からの書き込み。描画中でも書ける。
    pub fn write_oam_by_dma(&mut self, index: u8, value: u8) {
        self.oam[usize::from(index)] = value;
    }

    pub fn read(&self, address: u16) -> u8 {
        match address {
            0xFF40 => self.lcdc,
            0xFF41 => {
                let matched = u8::from(self.lyc_matched) << 2;
                0x80 | self.stat_sources | matched | self.visible_mode as u8
            }
            0xFF42 => self.scy,
            0xFF43 => self.scx,
            0xFF44 => self.ly(),
            0xFF45 => self.lyc,
            0xFF47 => self.bgp,
            0xFF48 => self.obp[0],
            0xFF49 => self.obp[1],
            0xFF4A => self.wy,
            0xFF4B => self.wx,
            0xFF4F => self.vram_bank | 0xFE,
            0xFF68 => self.background_palettes.index(),
            0xFF69 => self.background_palettes.read(self.is_drawing()),
            0xFF6A => self.object_palettes.index(),
            0xFF6B => self.object_palettes.read(self.is_drawing()),
            // スプライトの重なり順。カラーのソフトでは、OAM の順になっている。
            0xFF6C => 0xFE,
            _ => 0xFF,
        }
    }

    /// 書き込み、起きた割り込みのビットを返す。
    pub fn write(&mut self, address: u16, value: u8) -> u8 {
        let mut interrupts = 0;
        match address {
            0xFF40 => {
                let was_on = self.is_on();
                self.lcdc = value;
                if was_on != self.is_on() {
                    self.switch_power();
                }
            }
            0xFF41 => {
                if self.is_on() && self.model == Model::Original {
                    self.stat_sources = STAT_SOURCES_ON_WRITE;
                    interrupts = self.update_stat_signal();
                }
                self.stat_sources = value & 0x78;
            }
            0xFF42 => self.scy = value,
            0xFF43 => self.scx = value,
            0xFF45 => self.lyc = value,
            0xFF47 => self.bgp = value,
            0xFF48 => self.obp[0] = value,
            0xFF49 => self.obp[1] = value,
            0xFF4A => self.wy = value,
            0xFF4B => self.wx = value,
            0xFF4F => self.vram_bank = value & 1,
            0xFF68 => self.background_palettes.set_index(value),
            0xFF69 => {
                let is_locked = self.is_drawing();
                self.background_palettes.write(value, is_locked);
            }
            0xFF6A => self.object_palettes.set_index(value),
            0xFF6B => {
                let is_locked = self.is_drawing();
                self.object_palettes.write(value, is_locked);
            }
            _ => {}
        }
        interrupts
    }

    fn is_drawing(&self) -> bool {
        self.visible_mode == Mode::Drawing
    }

    fn is_on(&self) -> bool {
        self.lcdc & lcdc::POWER != 0
    }

    /// 最後の行では、LY はすぐに0と読めるようになる。
    fn ly(&self) -> u8 {
        if self.line == LINES - 1 && self.dot >= 4 {
            0
        } else {
            self.line
        }
    }

    /// LYC と比べる値。行が変わった直後は、何とも一致しない。
    fn compared_line(&self) -> Option<u8> {
        match (self.line, self.dot) {
            (0, _) => Some(0),
            (153, 4) => Some(153),
            (153, 12..) => Some(0),
            (153, _) | (_, 0) => None,
            (line, _) => Some(line),
        }
    }

    /// 行の中の位置で決まるモード。
    fn mode(&self) -> Mode {
        if !self.is_on() {
            Mode::HBlank
        } else if usize::from(self.line) >= HEIGHT {
            Mode::VBlank
        } else if self.dot < OAM_SEARCH_END {
            if self.first_line {
                Mode::HBlank
            } else {
                Mode::OamSearch
            }
        } else if self.dot < self.drawing_end {
            Mode::Drawing
        } else {
            Mode::HBlank
        }
    }

    /// このモードのためにメモリを読めないか。STAT より1サイクル早く始まり、STAT と同時に終わる。
    /// 画面をつけた直後の行だけは、始まりも STAT と同時になる。
    fn is_reading_blocked(&self, mode: Mode) -> bool {
        self.visible_mode == mode || (!self.first_line && self.mode() == mode)
    }

    /// 条件が成り立った瞬間なら、割り込みのビットを返す。
    fn update_stat_signal(&mut self) -> u8 {
        let signal = self.stat_condition();
        let rises = signal && !self.stat_signal;
        self.stat_signal = signal;
        if rises { INTERRUPT_STAT } else { 0 }
    }

    fn stat_condition(&self) -> bool {
        let source = |bit: u8| self.stat_sources & 1 << bit != 0;
        // VBlank に入る瞬間は、モード2の条件でも割り込む。GBカラーでは、1サイクル早い。
        let vblank_entry = match self.model {
            Model::Original => 4,
            Model::Color => 0,
        };
        let enters_vblank = usize::from(self.line) == HEIGHT && self.dot == vblank_entry;
        let by_mode = match self.visible_mode {
            // 画面をつけた直後の、モード2の代わりの区間では割り込まない。
            Mode::HBlank => source(3) && !(self.first_line && self.dot <= OAM_SEARCH_END),
            Mode::VBlank => source(4),
            // 入った瞬間だけ成り立つ。
            Mode::OamSearch => source(5) && self.dot == 4,
            Mode::Drawing => false,
        };
        by_mode || (source(5) && enters_vblank) || (source(6) && self.lyc_matched)
    }

    /// 画面をつけたとき・消したとき。どちらも0行目の先頭からになる。
    fn switch_power(&mut self) {
        self.line = 0;
        // つけた直後の行は、4ドット短い。
        self.dot = 4;
        self.first_line = true;
        self.visible_mode = Mode::HBlank;
        self.hidden_objects = 0;
        self.restart_window();
        self.shown.fill(0xFF);
        self.skip_frame = self.is_on();
    }

    fn restart_window(&mut self) {
        self.window_reached = false;
        self.window_line = 0;
    }

    fn present(&mut self) {
        if !std::mem::take(&mut self.skip_frame) {
            self.shown.copy_from_slice(&self.drawing);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 画面をつけ直して、0行目の先頭から始める。
    pub(super) fn start(lcdc: u8) -> Video {
        let mut video = Video::after_boot(Model::Original);
        video.write(0xFF40, 0);
        video.write(0xFF47, 0xE4);
        video.write(0xFF40, lcdc | lcdc::POWER);
        video
    }

    /// 条件に合うまで進め、かかったサイクル数を返す。
    fn run_until(video: &mut Video, interrupt: u8) -> usize {
        (1..=20_000)
            .find(|_| video.tick() & interrupt != 0)
            .expect("割り込みが来ない")
    }

    /// 画面をつけた直後の特別な行を過ぎた、1行目の先頭まで進める。
    fn skip_first_line(video: &mut Video) {
        for _ in 0..113 {
            assert_eq!(video.read(0xFF44), 0);
            video.tick();
        }
        assert_eq!(video.read(0xFF44), 1);
    }

    /// 1サイクルごとの、STAT のモード。
    fn modes(video: &mut Video, cycles: usize) -> Vec<u8> {
        (0..cycles)
            .map(|_| {
                let mode = video.read(0xFF41) & 3;
                video.tick();
                mode
            })
            .collect()
    }

    #[test]
    fn vblank_comes_once_per_frame() {
        let mut video = start(0);
        skip_first_line(&mut video);
        assert_eq!(run_until(&mut video, INTERRUPT_VBLANK), 143 * 114 + 1);
        assert_eq!(video.read(0xFF41) & 3, 1);
        assert_eq!(run_until(&mut video, INTERRUPT_VBLANK), 154 * 114);
    }

    #[test]
    fn modes_follow_the_dots() {
        let mut video = start(0);
        // 画面をつけた直後の行には、モード2が無い。
        let first = modes(&mut video, 113);
        assert_eq!(first[..20], [0; 20]);
        assert_eq!(first[20..63], [3; 43]);
        assert_eq!(first[63..], [0; 50]);

        let second = modes(&mut video, 114);
        assert_eq!(second[..1], [0]);
        assert_eq!(second[1..21], [2; 20]);
        assert_eq!(second[21..64], [3; 43]);
        assert_eq!(second[64..], [0; 50]);
    }

    #[test]
    fn scrolling_and_objects_extend_the_drawing() {
        let drawing_cycles = |scx: u8, objects: &[u8]| {
            let mut video = start(lcdc::OBJECTS);
            skip_first_line(&mut video);
            video.scx = scx;
            for (index, x) in objects.iter().enumerate() {
                video.oam[index * 4..][..2].copy_from_slice(&[16, *x]);
            }
            let modes = modes(&mut video, 114);
            modes.iter().filter(|mode| **mode == 3).count() - 43
        };
        assert_eq!(
            [0, 1, 4, 5, 7, 8].map(|scx| drawing_cycles(scx, &[])),
            [0, 1, 1, 2, 2, 0]
        );
        assert_eq!(
            [0, 4, 167, 168].map(|x| drawing_cycles(0, &[x])),
            [2, 1, 1, 0]
        );
        assert_eq!(drawing_cycles(0, &[0; 10]), 16);
    }

    #[test]
    fn stat_interrupts_only_when_the_signal_rises() {
        let mut video = start(0);
        video.write(0xFF45, 2);
        video.write(0xFF41, 0x40 | 0x20); // LY=LYC とモード2
        skip_first_line(&mut video);
        assert_eq!(run_until(&mut video, INTERRUPT_STAT), 1);
        // 2行目は、LY=LYC とモード2が同時に成り立つので、1回だけ。
        assert_eq!(run_until(&mut video, INTERRUPT_STAT), 114);
        assert_eq!(run_until(&mut video, INTERRUPT_STAT), 114);
        assert_eq!(video.read(0xFF44), 3);
    }

    #[test]
    fn hblank_condition_waits_for_the_first_drawing() {
        let mut video = Video::after_boot(Model::Original);
        video.write(0xFF40, 0);
        video.write(0xFF41, 0x08);
        video.write(0xFF40, lcdc::POWER);
        assert_eq!(run_until(&mut video, INTERRUPT_STAT), 63);
    }

    #[test]
    fn writing_stat_selects_other_conditions_for_a_moment() {
        // 1行目のモード2に入った瞬間と、モード2・3・0の途中。
        for (cycles, mode, interrupts) in
            [(1, 2, 0), (10, 2, 0), (40, 3, 0), (80, 0, INTERRUPT_STAT)]
        {
            let mut video = start(0);
            skip_first_line(&mut video);
            for _ in 0..cycles {
                video.tick();
            }
            assert_eq!(video.read(0xFF41) & 3, mode);
            assert_eq!(video.write(0xFF41, 0), interrupts, "モード{mode}");
        }
    }

    #[test]
    fn mode_2_condition_holds_only_on_entering() {
        let mut video = start(0);
        skip_first_line(&mut video);
        for _ in 0..10 {
            video.tick();
        }
        assert_eq!(video.write(0xFF41, 0x20), 0);
        assert_eq!(run_until(&mut video, INTERRUPT_STAT), 114 - 10 + 1);
    }

    #[test]
    fn mode_2_condition_also_fires_on_entering_vblank() {
        let mut video = start(0);
        video.write(0xFF41, 0x20);
        let both = INTERRUPT_VBLANK | INTERRUPT_STAT;
        assert!((0..20_000).any(|_| video.tick() == both));
        assert_eq!(video.read(0xFF44), 144);
    }

    #[test]
    fn last_line_reads_as_zero() {
        let mut video = start(0);
        skip_first_line(&mut video);
        for _ in 0..152 * 114 {
            video.tick();
        }
        assert_eq!(video.read(0xFF44), 153);
        video.tick();
        assert_eq!((video.read(0xFF44), video.read(0xFF41) & 3), (0, 1));
    }

    #[test]
    fn memory_is_locked_while_drawing() {
        let mut video = start(0);
        video.write_vram(0x8000, 0x12);
        video.write_oam(0xFE00, 0x34);
        skip_first_line(&mut video);
        let mut unlocked = |cycles: usize| {
            for _ in 0..cycles {
                video.tick();
            }
            (
                video.read_vram(0x8000) == 0x12,
                video.read_oam(0xFE00) == 0x34,
            )
        };
        assert_eq!(unlocked(0), (true, false));
        assert_eq!(unlocked(19), (true, false));
        assert_eq!(unlocked(1), (false, false));
        assert_eq!(unlocked(43), (false, false));
        assert_eq!(unlocked(1), (true, true));
    }

    #[test]
    fn dma_hides_two_objects_per_cycle_of_mode_2() {
        let mut video = start(0);
        skip_first_line(&mut video);
        video.hide_objects_by_dma();
        assert_eq!(video.hidden_objects, 0b11);
        for _ in 0..113 {
            video.tick();
            video.hide_objects_by_dma();
        }
        assert_eq!(video.hidden_objects, (1 << 40) - 1);
        // 行が変わったときと、画面を消したときに、元に戻る。
        video.tick();
        assert_eq!(video.hidden_objects, 0);
        video.hide_objects_by_dma();
        video.write(0xFF40, 0);
        assert_eq!(video.hidden_objects, 0);
    }

    #[test]
    fn shows_only_finished_frames() {
        let is_filled = |video: &Video, shade: u8| {
            let mut pixels = video.frame().chunks_exact(4);
            pixels.all(|pixel| pixel == [shade, shade, shade, 0xFF])
        };
        let mut video = start(0);
        video.write(0xFF47, 0xFF);
        run_until(&mut video, INTERRUPT_VBLANK);
        assert!(is_filled(&video, 0xFF), "つけた直後のフレームは出ない");
        run_until(&mut video, INTERRUPT_VBLANK);
        assert!(is_filled(&video, 0x00));

        video.write(0xFF47, 0x00);
        for _ in 0..153 * 114 {
            video.tick();
        }
        assert!(is_filled(&video, 0x00), "描いている途中は出ない");
        run_until(&mut video, INTERRUPT_VBLANK);
        assert!(is_filled(&video, 0xFF));

        video.write(0xFF47, 0xFF);
        run_until(&mut video, INTERRUPT_VBLANK);
        assert!(is_filled(&video, 0x00));
        video.write(0xFF40, 0);
        assert!(is_filled(&video, 0xFF));
    }

    #[test]
    fn window_starts_only_on_the_line_equal_to_wy() {
        let mut video = start(0);
        video.write(0xFF4A, 0xFF);
        skip_first_line(&mut video);
        video.write(0xFF4A, 0);
        while video.read(0xFF44) < 4 {
            video.tick();
        }
        assert!(!video.window_reached);
        video.write(0xFF4A, 5);
        while video.read(0xFF44) < 5 {
            assert!(!video.window_reached);
            video.tick();
        }
        assert!(video.window_reached);
    }

    #[test]
    fn turning_off_clears_the_screen_and_the_line() {
        let mut video = start(0);
        for _ in 0..1000 {
            video.tick();
        }
        video.write(0xFF40, 0);
        assert_eq!((video.read(0xFF44), video.read(0xFF41) & 3), (0, 0));
        assert_eq!(video.tick(), 0);
        assert!(video.frame().iter().all(|value| *value == 0xFF));
    }
}
