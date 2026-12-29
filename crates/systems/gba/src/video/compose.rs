//! 背景とスプライトを重ねて、画面の色にする。

use super::background::{Source, TRANSPARENT};
use super::objects::Dot;
use super::registers::control;
use super::{CYCLES_PER_DOT, FIRST_DOT, VISIBLE_LINES, Video, WIDTH, Window};

/// 重ねるもの。0〜3は背景。番号は、BLDCNT のビットの位置と同じ。
const OBJECT: usize = 4;
const BACKDROP: usize = 5;

/// 窓の設定（WININ・WINOUT）の、色の効果のビット。
const WINDOW_EFFECT: u16 = 1 << 5;

const WHITE: u16 = 0x7FFF;

/// 背景の文字を読み始めるクロック。ずらしたドット数だけ、早くなる。
const TEXT_FETCH: u64 = 31;
/// 拡大・回転する背景と、1ドットずつ色を持つ背景を読み始めるクロック。
const AFFINE_FETCH: u64 = 36;

/// 重ねる1ドット。
#[derive(Clone, Copy)]
struct Layer {
    id: usize,
    color: u16,
}

/// 色の混ぜ方。
struct Effects {
    control: u16,
    /// 半透明の、上と下の割合（16分の）。
    alpha: (u16, u16),
    /// 明暗の割合。
    brightness: u16,
}

impl Video {
    /// 画面に出る背景。ビットごとに BG0〜3。
    ///
    /// 出す設定は、2行あとの行から効く。消す設定は、すぐに効く。
    fn visible_backgrounds(&self) -> u16 {
        let modes = match self.registers.mode() {
            0 => 0b1111,
            1 => 0b0111,
            2 => 0b1100,
            3..=5 => 0b0100,
            _ => 0,
        };
        (self.registers.control() & self.controls[2]) >> 8 & modes
    }

    /// 何も描かず、白くするか。やめる設定は、2行あとの行から効く。
    fn is_blank(&self) -> bool {
        (self.registers.control() | self.controls[2]) & control::BLANK != 0
    }

    /// いまの行を、左から `end` ドットまで描く。
    pub(super) fn draw_to(&mut self, end: usize) {
        let start = self.drawn;
        if start >= end || self.line >= VISIBLE_LINES {
            return;
        }
        self.drawn = end;
        let visible = self.visible_backgrounds();
        let is_blank = self.is_blank();
        let source = Source {
            registers: &self.registers,
            palette: &self.palette,
            vram: &self.vram,
            line: self.line,
        };
        // 手前から順に並べた、背景の番号と順。
        let mut order = [(0_u8, 0_usize); 4];
        let mut count = 0;
        for priority in 0..4 {
            for index in 0..4 {
                if visible >> index & 1 != 0
                    && self.registers.get(0x08 + 2 * index as u32) & 3 == priority
                {
                    order[count] = (priority as u8, index);
                    count += 1;
                }
            }
        }
        let order = &order[..count];
        if !is_blank {
            for (_, index) in order {
                let out = &mut self.lines[*index][start..end];
                if *index < 2 || self.registers.mode() == 0 {
                    source.draw_text(*index, start, out);
                } else {
                    let reference = &self.references[*index - 2];
                    let origin = if self.registers.background(*index).mosaic.1 > 1 {
                        reference.mosaic
                    } else {
                        reference.position
                    };
                    source.draw_affine(*index, origin, start, out);
                }
            }
        }

        let value = self.registers.get(0x52);
        let effects = Effects {
            control: self.registers.get(0x50),
            alpha: ((value & 31).min(16), (value >> 8 & 31).min(16)),
            brightness: (self.registers.get(0x54) & 31).min(16),
        };
        let backdrop = Layer {
            id: BACKDROP,
            color: self.palette_color(0),
        };
        let mosaic = self.registers.object_mosaic().0;
        let row = usize::from(self.line) * WIDTH;
        for x in start..end {
            self.move_windows(x);
            let object = self.object_dot(x, mosaic);
            let mask = self.window_mask(object.is_window);
            let color = if is_blank {
                WHITE
            } else {
                let mut layers = [backdrop; 2];
                let mut found = 0;
                let mut add = |layer| {
                    if found < 2 {
                        layers[found] = layer;
                        found += 1;
                    }
                };
                let mut object_layer = (object.color != 0 && mask & 1 << OBJECT != 0).then(|| {
                    (
                        object.priority,
                        Layer {
                            id: OBJECT,
                            color: self.palette_color(0x100 + usize::from(object.color)),
                        },
                    )
                });
                for (priority, index) in order {
                    if let Some((_, layer)) = object_layer.take_if(|(own, _)| *own <= *priority) {
                        add(layer);
                    }
                    let color = self.lines[*index][x];
                    if color != TRANSPARENT && mask >> index & 1 != 0 {
                        add(Layer { id: *index, color });
                    }
                }
                if let Some((_, layer)) = object_layer {
                    add(layer);
                }
                effects.apply(
                    layers[0],
                    (found > 0).then_some(layers[1]),
                    object.is_translucent,
                    mask & WINDOW_EFFECT != 0,
                )
            };
            self.pixels[4 * (row + x)..][..4].copy_from_slice(&rgba(color));
        }
        if end == WIDTH {
            // 画面の右の外にも、窓の線を置ける。
            for x in WIDTH..256 {
                self.move_windows(x);
            }
        }
    }

    fn palette_color(&self, index: usize) -> u16 {
        u16::from_le_bytes([self.palette[2 * index], self.palette[2 * index + 1]]) & 0x7FFF
    }

    fn move_windows(&mut self, x: usize) {
        for (index, window) in self.windows.iter_mut().enumerate() {
            let value = usize::from(self.registers.get(0x40 + 2 * index as u32));
            if x == value >> 8 {
                window.is_inside_x = true;
            }
            if x == value & 0xFF {
                window.is_inside_x = false;
            }
        }
    }

    /// `x` に出すスプライトのドット。横のモザイクは、ここで掛ける。
    fn object_dot(&mut self, x: usize, mosaic: usize) -> Dot {
        // 背景と同じく、出す設定は、2行あとの行から効く。
        if self.registers.control() & self.controls[2] & control::OBJECTS == 0 {
            return Dot::EMPTY;
        }
        let dot = self.objects.dot(x);
        if !dot.is_mosaic
            || !self.object_mosaic.is_mosaic
            || dot.priority < self.object_mosaic.priority
            || x.is_multiple_of(mosaic)
        {
            self.object_mosaic = dot;
        }
        // スプライトの形の窓には、モザイクが掛からない。
        Dot {
            is_window: dot.is_window,
            ..self.object_mosaic
        }
    }

    /// 出してよいもの。ビットは WININ・WINOUT と同じ。
    fn window_mask(&self, is_object_window: bool) -> u16 {
        let enabled = self.registers.control();
        if enabled & control::ANY_WINDOW == 0 {
            return 0x3F;
        }
        let is_inside = |index: usize| {
            let Window {
                is_inside_x,
                is_inside_y,
            } = self.windows[index];
            enabled & control::WINDOW0 << index != 0 && is_inside_x && is_inside_y
        };
        if is_inside(0) {
            self.registers.get(0x48)
        } else if is_inside(1) {
            self.registers.get(0x48) >> 8
        } else if is_object_window && enabled & control::OBJECT_WINDOW != 0 {
            self.registers.get(0x4A) >> 8
        } else {
            self.registers.get(0x4A)
        }
    }

    /// 行の始まりから `cycle` クロック目に、背景の絵を読んでいるか。
    pub(super) fn uses_backgrounds(&self, cycle: u64) -> bool {
        if self.line >= VISIBLE_LINES || self.is_blank() {
            return false;
        }
        let visible = self.visible_backgrounds();
        let mode = self.registers.mode();
        if mode < 2 {
            // 4クロックごとに、BG0〜3 が1回ずつ読む。
            for index in 0..if mode == 0 { 4 } else { 2 } {
                let scroll = u64::from(self.registers.get(0x10 + 4 * index) & 7);
                let start = TEXT_FETCH + u64::from(index) - 4 * scroll;
                let end = FIRST_DOT + CYCLES_PER_DOT * WIDTH as u64;
                if visible >> index & 1 == 0 || !(start..end).contains(&cycle) {
                    continue;
                }
                // 8ドットごとに、番号を1回と、絵を2回か4回読む。
                let is_used = match (cycle - start) % 32 {
                    0 | 4 | 20 => true,
                    12 | 28 => self.registers.background(index as usize).is_256_colors,
                    _ => false,
                };
                if is_used {
                    return true;
                }
            }
        }
        if mode == 0 {
            return false;
        }
        let end = AFFINE_FETCH + CYCLES_PER_DOT * WIDTH as u64;
        if !(AFFINE_FETCH..end).contains(&cycle) {
            return false;
        }
        // 1ドットごとに、番号と絵を1回ずつ読む。絵だけのモードでは1回。
        match (cycle - AFFINE_FETCH) % 4 {
            0 | 1 => visible & 0b1000 != 0,
            2 => visible & 0b0100 != 0 && mode < 3,
            _ => visible & 0b0100 != 0,
        }
    }

    /// 行の始まりから `cycle` クロック目に、パレットを読んでいるか。
    pub(super) fn uses_palette(&self, cycle: u64) -> bool {
        let end = FIRST_DOT + CYCLES_PER_DOT * WIDTH as u64;
        self.line < VISIBLE_LINES
            && !self.is_blank()
            && (FIRST_DOT..end).contains(&cycle)
            && (cycle - FIRST_DOT).is_multiple_of(CYCLES_PER_DOT)
            // 色をそのまま持つ画面モードでは、パレットを読まないものとする。
            && !matches!(self.registers.mode(), 3 | 5)
    }
}

impl Effects {
    /// 一番上の `top` に、効果を掛ける。`below` は、そのすぐ下。
    fn apply(
        &self,
        top: Layer,
        below: Option<Layer>,
        is_translucent: bool,
        is_enabled: bool,
    ) -> u16 {
        let below = below.filter(|layer| self.control >> (8 + layer.id) & 1 != 0);
        // 半透明のスプライトは、設定によらず混ざる。
        if top.id == OBJECT
            && is_translucent
            && let Some(below) = below
        {
            return self.blend(top.color, below.color);
        }
        if !is_enabled || self.control >> top.id & 1 == 0 {
            return top.color;
        }
        match (self.control >> 6 & 3, below) {
            (1, Some(below)) => self.blend(top.color, below.color),
            (2, _) => map(top.color, 0, |level, _| {
                level + (((31 - level) * self.brightness) >> 4)
            }),
            (3, _) => map(top.color, 0, |level, _| {
                level - ((level * self.brightness) >> 4)
            }),
            _ => top.color,
        }
    }

    fn blend(&self, top: u16, below: u16) -> u16 {
        map(top, below, |top, below| {
            ((top * self.alpha.0 + below * self.alpha.1) >> 4).min(31)
        })
    }
}

/// 赤・緑・青のそれぞれを計算する。
fn map(top: u16, below: u16, function: impl Fn(u16, u16) -> u16) -> u16 {
    [0, 5, 10]
        .map(|shift| function(top >> shift & 31, below >> shift & 31) << shift)
        .iter()
        .sum()
}

fn rgba(color: u16) -> [u8; 4] {
    let level = |shift: u32| {
        let level = (color >> shift & 31) as u8;
        level << 3 | level >> 2
    };
    [level(0), level(5), level(10), 0xFF]
}
