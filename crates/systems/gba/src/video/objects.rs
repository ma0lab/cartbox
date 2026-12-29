//! スプライト。次の行の分を、1行前に用意する。
//!
//! OAM の先頭から順に調べ、時間が足りなくなると、残りは出ない。

use super::registers::{Registers, control};
use super::{CYCLES_PER_LINE, WIDTH};
use crate::memory::load;

const COUNT: usize = 128;
/// 行の始まりから、用意を始めるまでのクロック数。
pub const START: u64 = 40;
/// 1行の用意に使えるクロック数。次の行の初めまで続く。
///
/// GBATEK には1210とあるが、実機で確かめたテストROMの答えは、1行分（308×4−6）と合う。
const LIMIT: u32 = 1226;
/// H-Blank の間、OAM を空けるとき。
const LIMIT_HBLANK_FREE: u32 = 954;
/// OAM を読んでから、文字を読むまでのクロック数。
const FETCH_DELAY: u32 = 6;
/// 画面用メモリの中の、スプライトの文字の位置。
const TILES: usize = 0x1_0000;

/// スプライト1つの、縦横のドット数。`[形][大きさ]`。
const SIZES: [[(u32, u32); 4]; 4] = [
    [(8, 8), (16, 16), (32, 32), (64, 64)],
    [(16, 8), (32, 8), (32, 16), (64, 32)],
    [(8, 16), (8, 32), (16, 32), (32, 64)],
    [(8, 8); 4],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dot {
    /// パレットの番号。0は透明。
    pub color: u8,
    pub priority: u8,
    pub is_translucent: bool,
    pub is_mosaic: bool,
    /// スプライトの形の窓の中。
    pub is_window: bool,
}

impl Dot {
    /// 前のスプライトの上に、`object` の1ドットを重ねる。
    fn overlay(&mut self, object: &Object, color: u8) {
        if object.mode() == MODE_WINDOW {
            self.is_window |= color != 0;
            return;
        }
        let priority = object.priority();
        // 番号の小さいスプライトが上。背景との順が手前のものは、その上に出る。
        if self.color != 0 && priority >= self.priority {
            return;
        }
        // 透明なドットでも、背景との順とモザイクは変わる。
        self.priority = priority;
        self.is_mosaic = object.is_mosaic();
        if color != 0 {
            self.color = color;
            self.is_translucent = object.mode() == MODE_TRANSLUCENT;
        }
    }

    pub const EMPTY: Self = Self {
        color: 0,
        priority: 4,
        is_translucent: false,
        is_mosaic: false,
        is_window: false,
    };
}

/// クロックごとの、メモリを使っているかどうか。
#[derive(Clone, Default)]
struct Usage([u64; 20]);

impl Usage {
    fn add(&mut self, cycle: u32) {
        if let Some(word) = self.0.get_mut((cycle >> 6) as usize) {
            *word |= 1 << (cycle & 63);
        }
    }

    fn contains(&self, cycle: u64) -> bool {
        self.0
            .get((cycle >> 6) as usize)
            .is_some_and(|word| word >> (cycle & 63) & 1 != 0)
    }
}

/// スプライトの用意のうち、メモリを使う時間。
#[derive(Clone, Default)]
struct Usages {
    oam: Usage,
    vram: Usage,
}

/// 用意に使うメモリとレジスタ。
pub struct Memory<'a> {
    pub registers: &'a Registers,
    pub vram: &'a [u8; 0x1_8000],
    pub oam: &'a [u8; 0x400],
}

pub struct Objects {
    /// いま画面に出している行。
    shown: Box<[Dot; WIDTH]>,
    /// 用意している行。
    next: Box<[Dot; WIDTH]>,
    /// 用意している行の番号。V-Blank の間は無い。
    line: Option<u32>,
    /// 用意を始めた時刻。
    start: u64,
    /// 次に調べるスプライトと、その時刻。
    index: usize,
    cycle: u32,
    usages: Usages,
    /// 1行前の用意の分。次の行の初めまで続く。
    previous: Usages,
}

impl Objects {
    pub fn new() -> Self {
        Self {
            shown: Box::new([Dot::EMPTY; WIDTH]),
            next: Box::new([Dot::EMPTY; WIDTH]),
            line: None,
            start: 0,
            index: COUNT,
            cycle: 0,
            usages: Usages::default(),
            previous: Usages::default(),
        }
    }

    pub fn dot(&self, x: usize) -> Dot {
        self.shown[x]
    }

    /// 用意した行を画面に出し、`line` 行目の用意を始める。
    pub fn begin(&mut self, memory: &Memory<'_>, line: Option<u32>, start: u64) {
        self.advance(memory, u64::MAX);
        std::mem::swap(&mut self.shown, &mut self.next);
        self.next.fill(Dot::EMPTY);
        self.previous = std::mem::take(&mut self.usages);
        self.line = line;
        self.start = start;
        self.index = 0;
        self.cycle = 0;
    }

    /// `clock` までに調べ始めるスプライトを、用意する。
    pub fn advance(&mut self, memory: &Memory<'_>, clock: u64) {
        let Some(line) = self.line else {
            return;
        };
        while self.index < COUNT && self.start.saturating_add(self.cycle.into()) <= clock {
            let limit = if memory.registers.control() & control::HBLANK_FREE != 0 {
                LIMIT_HBLANK_FREE
            } else {
                LIMIT
            };
            if self.cycle >= limit {
                self.index = COUNT;
                return;
            }
            self.prepare(memory, line, limit);
            self.index += 1;
        }
    }

    /// 次の1つを調べ、行に掛かっていれば描く。
    fn prepare(&mut self, memory: &Memory<'_>, line: u32, limit: u32) {
        let is_enabled = memory.registers.control() & control::OBJECTS != 0;
        let start = self.cycle;
        let attributes = [0, 2, 4].map(|offset| load(memory.oam, 8 * self.index + offset, 2));
        let is_affine = attributes[0] & 0x100 != 0;
        let is_double = attributes[0] & 0x200 != 0;
        let (width, height) = SIZES[(attributes[0] >> 14) as usize][(attributes[1] >> 14) as usize];
        let scale = if is_affine && is_double { 2 } else { 1 };
        let (area_width, area_height) = (width * scale, height * scale);
        let y = attributes[0] & 0xFF;
        // 下の端（256）をまたぐものは、上にだけ出る。
        let row = if y + area_height > 256 {
            line + 256 - y
        } else {
            line.wrapping_sub(y)
        };
        let is_shown = (is_affine || !is_double) && row < area_height;
        if is_enabled {
            self.usages.oam.add(start);
        }
        if !is_shown {
            self.cycle += 2;
            return;
        }

        // 読み始めるまでと、1回に読むドット数。
        let (setup, dots) = if is_affine { (10, 1) } else { (0, 2) };
        self.cycle += setup + area_width * 2 / dots;
        if !is_enabled {
            return;
        }
        for cycle in (2..=setup).step_by(2).chain([2]) {
            self.usages.oam.add(start + cycle);
        }
        let first = start + setup + FETCH_DELAY;
        let fetches =
            (area_width / dots).min((limit + FETCH_DELAY).saturating_sub(first).div_ceil(2));
        for fetch in 0..fetches {
            self.usages.vram.add(first + 2 * fetch);
        }
        let object = Object {
            attributes,
            width,
            height,
            row: mosaic_row(memory.registers, attributes[0], line, row),
            center: (area_width / 2, area_height / 2),
            matrix: is_affine.then(|| matrix(memory.oam, attributes[1])),
        };
        for column in 0..fetches * dots {
            let x = (attributes[1] + column) as usize & 0x1FF;
            if x < WIDTH {
                self.next[x].overlay(&object, object.color(memory, column));
            }
        }
    }

    /// `clock` の1クロックに、OAM を使っているか。
    pub fn uses_oam(&mut self, memory: &Memory<'_>, clock: u64) -> bool {
        self.uses(memory, clock, |usages| &usages.oam)
    }

    /// `clock` の1クロックに、スプライトの文字を読んでいるか。
    pub fn uses_vram(&mut self, memory: &Memory<'_>, clock: u64) -> bool {
        self.uses(memory, clock, |usages| &usages.vram)
    }

    fn uses(&mut self, memory: &Memory<'_>, clock: u64, usage: fn(&Usages) -> &Usage) -> bool {
        self.advance(memory, clock);
        if clock >= self.start {
            usage(&self.usages).contains(clock - self.start)
        } else {
            let cycle = clock + CYCLES_PER_LINE - self.start;
            usage(&self.previous).contains(cycle)
        }
    }
}

/// スプライトの種類（OAM の最初の値の、ビット10〜11）。
const MODE_TRANSLUCENT: u32 = 1;
const MODE_WINDOW: u32 = 2;

/// 描いている途中のスプライト。
struct Object {
    attributes: [u32; 3],
    width: u32,
    height: u32,
    /// 出す範囲の中の行。
    row: u32,
    /// 出す範囲の中心。
    center: (u32, u32),
    matrix: Option<[i32; 4]>,
}

impl Object {
    fn mode(&self) -> u32 {
        self.attributes[0] >> 10 & 3
    }

    fn is_mosaic(&self) -> bool {
        self.attributes[0] & 0x1000 != 0
    }

    fn priority(&self) -> u8 {
        (self.attributes[2] >> 10 & 3) as u8
    }

    /// 出す範囲の左から `column` ドット目の色。0は透明。
    fn color(&self, memory: &Memory<'_>, column: u32) -> u8 {
        let (x, y) = if let Some([a, b, c, d]) = self.matrix {
            let across = column as i32 - self.center.0 as i32;
            let down = self.row as i32 - self.center.1 as i32;
            let x = ((a * across + b * down) >> 8) + self.width as i32 / 2;
            let y = ((c * across + d * down) >> 8) + self.height as i32 / 2;
            if !(0..self.width as i32).contains(&x) || !(0..self.height as i32).contains(&y) {
                return 0;
            }
            (x as u32, y as u32)
        } else {
            let flip = |bit: u32, value, size| {
                if self.attributes[1] & bit != 0 {
                    size - 1 - value
                } else {
                    value
                }
            };
            (
                flip(1 << 12, column, self.width),
                flip(1 << 13, self.row, self.height),
            )
        };
        let is_256_colors = self.attributes[0] & 0x2000 != 0;
        let units = 1 + u32::from(is_256_colors);
        let (column, row) = (x / 8 * units, y / 8);
        let first = self.attributes[2] & 0x3FF;
        let tile = if memory.registers.control() & control::LINEAR_OBJECTS != 0 {
            first + row * (self.width / 8) * units + column
        } else {
            // 32×32の表の中で、横は端から反対側に戻る。
            let first = first & !(units - 1);
            (first & 0x3E0) + row * 32 + ((first + column) & 0x1F)
        } & 0x3FF;
        // 1ドットずつ色を持つ背景が、前の半分を使っている。
        if memory.registers.is_bitmap() && tile < 512 {
            return 0;
        }
        let tile = TILES + 32 * tile as usize;
        let (x, y) = (x as usize & 7, y as usize & 7);
        if is_256_colors {
            // 最後の1つ分は、メモリの終わりからはみ出す。
            memory.vram[TILES + ((tile - TILES + 8 * y + x) & 0x7FFF)]
        } else {
            let color = memory.vram[tile + 4 * y + x / 2] >> (4 * (x & 1)) & 15;
            if color == 0 {
                0
            } else {
                (self.attributes[2] >> 12 << 4) as u8 | color
            }
        }
    }
}

/// 拡大・回転の係数。32組が、スプライトの間のすき間に入っている。
fn matrix(oam: &[u8; 0x400], attribute: u32) -> [i32; 4] {
    let group = (attribute >> 9 & 31) as usize;
    [0, 1, 2, 3].map(|index| load(oam, 32 * group + 8 * index + 6, 2) as i16 as i32)
}

/// 縦のモザイクで、代わりに出す行。スプライトの上には、はみ出さない。
fn mosaic_row(registers: &Registers, attribute: u32, line: u32, row: u32) -> u32 {
    if attribute & 0x1000 == 0 {
        return row;
    }
    row.saturating_sub(line % registers.object_mosaic().1 as u32)
}
