//! 画面のどこを映しているか。
//!
//! 横の位置は、映像のクロック数で数える。CPU のクロックとは、整数の比にならない。

use crate::CLOCKS_PER_SECOND;
use crate::timer::Moment;

/// テレビの方式。
#[derive(Debug, PartialEq, Eq)]
pub struct Standard {
    /// CPU と映像の、クロックの速さの比。
    clocks: (u64, u64),
    /// 1行の長さ。
    line_length: u32,
    /// 1画面の行数と、2回に分けて映すときの、2回分の行数。
    lines: u32,
    interlaced_lines: u32,
    /// 画面に出る行の、最初の行と数。
    pub first_line: u32,
    pub shown_lines: u32,
    /// 画面の左端の位置。横のドット数の設定ごとに違う。
    left_edges: [u32; 5],
}

/// 日本とアメリカ。
pub static NTSC: Standard = Standard {
    clocks: (451_584, 715_909),
    line_length: 3413,
    lines: 263,
    interlaced_lines: 525,
    first_line: 16,
    shown_lines: 240,
    left_edges: [590, 600, 615, 620, 539],
};

/// ヨーロッパ。
pub static PAL: Standard = Standard {
    clocks: (451_584, 709_379),
    line_length: 3406,
    lines: 314,
    interlaced_lines: 625,
    first_line: 19,
    shown_lines: 288,
    left_edges: [610, 624, 635, 640, 560],
};

/// 横のドット数と、1ドットの長さ。
const RESOLUTIONS: [(u32, u32); 5] = [(256, 10), (320, 8), (512, 5), (640, 4), (368, 7)];

/// 空き時間が始まったか（`true`）、終わったか。変わっていなければ `None`。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Change {
    pub hblank: Option<bool>,
    pub vblank: Option<bool>,
    /// 1画面が終わった。
    pub is_frame_end: bool,
}

pub struct Beam {
    /// 表示の設定（GP1 の 08h）。
    pub mode: u32,
    /// 映す範囲。始まりと終わり。
    pub columns: (u32, u32),
    pub rows: (u32, u32),
    line: u32,
    /// 最後に通り過ぎた、行の中の区切り。
    x: u32,
    /// いまの行が始まった時刻。`remainder` は、その端数。
    line_start: u64,
    remainder: u64,
    is_hblank: bool,
    is_vblank: bool,
    /// 2回に分けて映すときの、奇数の行を映す番か。
    is_odd_field: bool,
    /// V-Blank が、この画面の間に始まったか。
    has_vblank: bool,
    /// いまの行の始まりまでの、ドットの数。
    dots: u64,
    /// H-Blank の回数。
    lines: u64,
}

impl Default for Beam {
    fn default() -> Self {
        let mut beam = Self {
            mode: 0,
            columns: (0, 0),
            rows: (0, 0),
            line: 0,
            x: 0,
            line_start: 0,
            remainder: 0,
            is_hblank: true,
            is_vblank: true,
            is_odd_field: false,
            has_vblank: false,
            dots: 0,
            lines: 0,
        };
        beam.reset();
        beam
    }
}

impl Beam {
    /// 表示の設定を、最初の値に戻す。映している位置は変わらない。
    pub fn reset(&mut self) {
        self.mode = 0;
        self.columns = (0x200, 0x200 + 256 * 10);
        self.rows = (0x10, 0x10 + 240);
    }

    pub fn standard(&self) -> &'static Standard {
        if self.mode & 1 << 3 != 0 { &PAL } else { &NTSC }
    }

    fn resolution(&self) -> usize {
        if self.mode & 1 << 6 != 0 {
            4
        } else {
            (self.mode & 3) as usize
        }
    }

    pub fn width(&self) -> u32 {
        RESOLUTIONS[self.resolution()].0
    }

    /// 1ドットの長さ。
    fn dot_length(&self) -> u32 {
        RESOLUTIONS[self.resolution()].1
    }

    /// 映す範囲の、画面の左端からのドット数と、横のドット数。
    pub fn shown_columns(&self) -> (i32, u32) {
        let (start, end) = self.columns;
        let length = self.dot_length();
        let edge = self.standard().left_edges[self.resolution()];
        let offset = (start as i32 - edge as i32) / length as i32;
        // ソフトによって少しずつ違い、本物のテレビでは分からないほどのずれは、直す。
        let offset = if offset.abs() < 4 { 0 } else { offset };
        (offset, (end.saturating_sub(start) / length + 2) & !3)
    }

    fn is_interlaced(&self) -> bool {
        self.mode & 1 << 5 != 0
    }

    /// 1行おきに2回に分けて、2倍の行数を映す。
    pub fn has_double_lines(&self) -> bool {
        self.is_interlaced() && self.mode & 1 << 2 != 0
    }

    /// 映っている行に描かない設定で、奇数の行に描かないか。V-Blank の間は、次に映す側で決まる。
    pub fn hides_odd_field(&self) -> bool {
        self.is_odd_field ^ (self.is_interlaced() && self.is_vblank && self.has_vblank)
    }

    /// 奇数の行の番か、1行おきでないか。
    pub fn shows_odd_field(&self) -> bool {
        !self.is_interlaced() || self.is_odd_field
    }

    /// 奇数の行を映しているか。2回に分けるときは、奇数の行の番か。
    pub fn is_odd(&self) -> bool {
        !self.is_vblank
            && if self.has_double_lines() {
                self.is_odd_field
            } else {
                self.line & 1 != 0
            }
    }

    fn line_count(&self) -> u32 {
        let standard = self.standard();
        if self.is_interlaced() {
            (standard.interlaced_lines + u32::from(!self.is_odd_field)) / 2
        } else {
            standard.lines
        }
    }

    /// 1秒に映す画面の数。
    pub fn frame_rate(&self) -> f64 {
        let standard = self.standard();
        let (cpu, video) = standard.clocks;
        let clock = CLOCKS_PER_SECOND as f64 * video as f64 / cpu as f64;
        // 2回に分けて映すときは、1回分を1画面と数える。
        let lines = if self.is_interlaced() {
            f64::from(standard.interlaced_lines) / 2.0
        } else {
            f64::from(standard.lines)
        };
        clock / (f64::from(standard.line_length) * lines)
    }

    /// 表示の設定を変える。
    pub fn set_mode(&mut self, mode: u32, clock: u64) {
        let (x, dots) = (self.x_at(clock), self.dots_at(clock));
        self.mode = mode;
        self.dots = dots.saturating_sub(u64::from(x / self.dot_length()));
        // 方式が変わると端数の単位が変わるが、1クロックより小さいずれなので、気にしない。
        self.remainder = self.remainder.min(self.standard().clocks.1 - 1);
        if !self.is_interlaced() {
            self.is_odd_field = false;
        }
    }

    fn time_of(&self, x: u32) -> u64 {
        let (cpu, video) = self.standard().clocks;
        self.line_start + (self.remainder + u64::from(x) * cpu).div_ceil(video)
    }

    fn x_at(&self, clock: u64) -> u32 {
        let (cpu, video) = self.standard().clocks;
        let elapsed = clock.saturating_sub(self.line_start) * video;
        (elapsed.saturating_sub(self.remainder) / cpu) as u32
    }

    fn dots_at(&self, clock: u64) -> u64 {
        self.dots + u64::from(self.x_at(clock) / self.dot_length())
    }

    pub fn moment(&self, clock: u64) -> Moment {
        let (cpu, video) = self.standard().clocks;
        Moment {
            clock,
            dots: self.dots_at(clock),
            lines: self.lines,
            dot_length: (u64::from(self.dot_length()) * cpu, video),
        }
    }

    /// 行の中の、次の区切り。
    fn next_x(&self) -> u32 {
        [self.columns.0, self.columns.1]
            .into_iter()
            .filter(|x| *x > self.x)
            .fold(self.standard().line_length, u32::min)
    }

    /// 次の区切りの時刻。
    pub fn next_time(&self) -> u64 {
        self.time_of(self.next_x())
    }

    /// 次の区切りまで進む。
    pub fn advance(&mut self) -> Change {
        let mut change = Change::default();
        self.x = self.next_x();
        let standard = self.standard();
        if self.x >= standard.line_length {
            self.start_line(standard, &mut change);
        }
        let is_hblank = !(self.columns.0..self.columns.1).contains(&self.x);
        if is_hblank != self.is_hblank {
            self.is_hblank = is_hblank;
            self.lines += u64::from(is_hblank);
            change.hblank = Some(is_hblank);
        }
        change
    }

    fn start_line(&mut self, standard: &Standard, change: &mut Change) {
        let (cpu, video) = standard.clocks;
        let length = self.remainder + u64::from(standard.line_length) * cpu;
        self.line_start += length / video;
        self.remainder = length % video;
        // PAL の横320ドットの1行は425.75ドットだが、実機は426と数える。
        let dot_length = self.dot_length();
        self.dots += u64::from((standard.line_length + dot_length / 4) / dot_length);
        self.x = 0;

        self.line += 1;
        if self.line >= self.line_count() {
            self.line = 0;
            self.is_odd_field = self.is_interlaced() && !self.is_odd_field;
            // 映す範囲が画面より下まであると、V-Blank が始まらない。
            change.is_frame_end = !self.has_vblank;
            self.has_vblank = false;
        }
        let (start, end) = self.rows;
        if self.line == end && !self.is_vblank {
            self.is_vblank = true;
            self.has_vblank = true;
            change.vblank = Some(true);
            change.is_frame_end = true;
        } else if self.line == start && self.is_vblank && start != end {
            self.is_vblank = false;
            change.vblank = Some(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1画面分を進めて、H-Blank と V-Blank が始まった回数と、かかった時間を返す。
    fn run_frame(beam: &mut Beam) -> (u32, u32, u64) {
        let (mut hblanks, mut vblanks, start) = (0, 0, beam.line_start);
        loop {
            let time = beam.next_time();
            let change = beam.advance();
            assert!(time >= start);
            hblanks += u32::from(change.hblank == Some(true));
            vblanks += u32::from(change.vblank == Some(true));
            if change.is_frame_end {
                return (hblanks, vblanks, beam.line_start - start);
            }
        }
    }

    #[test]
    fn frames_have_the_right_length() {
        // NTSC は毎秒59.8回、PAL は49.8回。1行おきなら59.9回と50.0回。
        for (mode, cycles) in [
            (0, [566_204, 566_204]),
            (1 << 3, [680_823, 680_823]),
            (1 << 5, [564_051, 566_204]),
            (1 << 5 | 1 << 3, [676_486, 678_654]),
        ] {
            let mut beam = Beam::default();
            beam.set_mode(mode, 0);
            run_frame(&mut beam);
            let mut lengths = [0; 2].map(|_| {
                let (hblanks, vblanks, length) = run_frame(&mut beam);
                assert!((262..=314).contains(&hblanks), "{hblanks}");
                assert_eq!(vblanks, 1);
                length
            });
            lengths.sort_unstable();
            for (length, expected) in lengths.into_iter().zip(cycles) {
                assert!(length.abs_diff(expected) <= 2, "{mode:#x} {length}");
            }
        }
    }

    #[test]
    fn frames_end_without_vblank() {
        let mut beam = Beam {
            rows: (0x10, 0x3FF),
            ..Beam::default()
        };
        run_frame(&mut beam);
        let (hblanks, vblanks, _) = run_frame(&mut beam);
        assert_eq!((hblanks, vblanks), (263, 0));
    }

    #[test]
    fn dots_ignore_the_fraction_of_each_line() {
        for (mode, expected) in [(0, 263 * 341), (1 << 3, 314 * 340), (1 << 3 | 1, 314 * 426)] {
            let mut beam = Beam::default();
            beam.set_mode(mode, 0);
            run_frame(&mut beam);
            let start = beam.moment(beam.line_start).dots;
            run_frame(&mut beam);
            let dots = beam.moment(beam.line_start).dots - start;
            assert_eq!(dots, expected, "{mode:#x}");
        }
    }

    #[test]
    fn small_differences_of_the_position_are_corrected() {
        let mut beam = Beam {
            mode: 1,
            ..Beam::default()
        };
        for (columns, expected) in [
            ((600, 3160), (0, 320)),
            ((608, 3168), (0, 320)),
            ((760, 3000), (20, 280)),
            ((3000, 600), (300, 0)),
        ] {
            beam.columns = columns;
            assert_eq!(beam.shown_columns(), expected);
        }
    }
}
