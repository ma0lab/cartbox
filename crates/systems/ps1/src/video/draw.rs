//! 三角形・線・四角形を描く。

use super::fine::Fine;
use super::paint::{Paint, Palette, Texture, pack};
use super::vram::Vram;
use crate::cpu::gte::exact::Place;

/// 補間の値の、小数点より下のビット数。
const FRACTION: u32 = 12;
const HALF: i32 = 1 << (FRACTION - 1);

/// 頂点どうしが、これ以上離れている図形は、描かれない。
const MAX_WIDTH: i32 = 1024;
const MAX_HEIGHT: i32 = 512;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Vertex {
    pub x: i32,
    pub y: i32,
    pub color: [i32; 3],
    /// 絵の中の位置。
    pub uv: (u8, u8),
    /// 端数まで分かっているときの位置。細かい絵にだけ使う。
    pub exact: Option<Place>,
}

impl Vertex {
    /// 図形の中で、少しずつ変わる値。
    fn attributes(&self) -> [i32; 5] {
        let [red, green, blue] = self.color;
        [red, green, blue, self.uv.0.into(), self.uv.1.into()]
    }

    /// 絵の中の位置の、横（0）か縦（1）。
    pub fn position(&self, axis: usize) -> f32 {
        f32::from(if axis == 0 { self.uv.0 } else { self.uv.1 })
    }

    /// 端数まで求めた位置が、ゲームの値から遠くないか。
    pub fn is_near(&self, place: Place) -> bool {
        (place.x - self.x as f32).abs() <= 2.0 && (place.y - self.y as f32).abs() <= 2.0
    }

    /// 三角形の面積の2倍。向きによって、符号が変わる。
    fn size([a, b, c]: &[Self; 3]) -> i64 {
        cross((b.x - a.x, b.y - a.y), (c.x - b.x, c.y - b.y))
    }

    /// 頂点が離れすぎていて、描かれない三角形か。
    pub fn are_too_far([a, b, c]: &[Self; 3]) -> bool {
        [(a, b), (b, c), (c, a)].iter().any(|(from, to)| {
            (from.x - to.x).abs() >= MAX_WIDTH || (from.y - to.y).abs() >= MAX_HEIGHT
        })
    }

    /// 元の絵に描かれる三角形か。
    pub fn is_triangle(vertices: &[Self; 3]) -> bool {
        Self::size(vertices) != 0 && !Self::are_too_far(vertices)
    }
}

/// 描ける範囲。端を含む。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// 描く先と、描ける範囲。
pub struct Canvas<'a> {
    pub vram: &'a mut Vram,
    pub palette: &'a mut Palette,
    pub area: Area,
    /// 1行おきに映しているときの、描かない側の行。`Some(1)` なら奇数の行。
    pub hidden: Option<i32>,
    pub fine: Option<&'a mut Fine>,
    /// 細かい絵にも、元のドットのまま描く。
    pub keeps_dots: bool,
}

impl Canvas<'_> {
    fn shows(&self, y: i32) -> bool {
        (self.area.top..=self.area.bottom).contains(&y) && self.hidden != Some(y & 1)
    }

    /// `paint` で、`y` 行目の `left` から `right` の手前までを塗る。塗ったドットの数を返す。
    ///
    /// `values` は、`left` での補間の値で、1ドットごとに `steps` ずつ変わる。
    #[inline(always)]
    fn span(
        &mut self,
        paint: Paint,
        y: i32,
        (left, right): (i32, i32),
        (mut values, steps): ([i32; 5], [i32; 5]),
    ) -> u32 {
        // 切り取った結果、塗るところが無いこともある。
        if right <= left {
            return 0;
        }
        let count = (right - left) as u32;
        if self.keeps_dots
            && let Some(fine) = &mut self.fine
        {
            fine.span(self.vram, &paint, y, left..right, |index| {
                let at = |channel: usize| {
                    let value = values[channel].wrapping_add(steps[channel].wrapping_mul(index));
                    value >> FRACTION & 0xFF
                };
                ([at(0), at(1), at(2)], (at(3) as u8, at(4) as u8))
            });
        }
        if steps[..3] == [0; 3] && paint.is_solid() {
            let [red, green, blue, ..] = values.map(|value| value >> FRACTION & 0xFF);
            let row = self.vram.row_mut(y as u32, left as u32..right as u32);
            row.fill(pack([red, green, blue]));
            return count;
        }
        for x in left..right {
            let [red, green, blue, u, v] = values.map(|value| value >> FRACTION & 0xFF);
            let (position, uv) = ((x as u32, y as u32), (u as u8, v as u8));
            paint.plot(self.vram, self.palette, position, [red, green, blue], uv);
            for (value, step) in values.iter_mut().zip(steps) {
                *value = value.wrapping_add(step);
            }
        }
        count
    }

    fn load_palette(&mut self, texture: Option<Texture>) {
        if let Some(texture) = texture
            && let Some(colors) = self.palette.load(texture, self.vram)
            && let Some(fine) = &mut self.fine
        {
            fine.set_colors(colors);
        }
    }

    /// 三角形を描く。右端と下端の辺の上は、塗らない。塗ったドットの数を返す。
    pub fn triangle(&mut self, paint: Paint, vertices: [Vertex; 3]) -> u32 {
        let [a, b, c] = vertices;
        let (first, second) = ((b.x - a.x, b.y - a.y), (c.x - b.x, c.y - b.y));
        if !Vertex::is_triangle(&vertices) {
            return 0;
        }
        let size = Vertex::size(&vertices);
        self.load_palette(paint.texture);

        let values = vertices.map(|vertex| vertex.attributes());
        // 値が、右へ1ドット、下へ1ドット進むごとに、変わる量。
        let slopes: [(i32, i32); 5] = std::array::from_fn(|index| {
            let [a, b, c] = values.map(|values| values[index]);
            let slope = |from, to| ((cross(from, to) << FRACTION) / size) as i32;
            (
                slope((b - a, first.1), (c - b, second.1)),
                slope((first.0, b - a), (second.0, c - b)),
            )
        });
        let (across, down) = (slopes.map(|slope| slope.0), slopes.map(|slope| slope.1));
        // 補間は、いちばん左の頂点から始める。割り切れない分のずれ方が、これで決まる。
        let mut start = 0;
        for (index, vertex) in vertices.iter().enumerate().skip(1) {
            let is_left = if index == 1 {
                vertex.x <= a.x
            } else {
                vertex.x < vertices[start].x || start == 1 && vertex.x == b.x
            };
            if is_left {
                start = index;
            }
        }
        let origin = vertices[start];

        let mut sorted = vertices;
        sorted.sort_by_key(|vertex| vertex.y);
        let [top, middle, bottom] = sorted;
        let mut count = 0;
        for y in top.y.max(self.area.top)..bottom.y.min(self.area.bottom + 1) {
            if !self.shows(y) {
                continue;
            }
            let long = edge(top, bottom, y);
            let short = if y < middle.y {
                edge(top, middle, y)
            } else {
                edge(middle, bottom, y)
            };
            let left = long.min(short).max(self.area.left);
            let right = long.max(short).min(self.area.right + 1);
            let first = std::array::from_fn(|index| {
                ((values[start][index] << FRACTION) + HALF)
                    .wrapping_add(across[index].wrapping_mul(left - origin.x))
                    .wrapping_add(down[index].wrapping_mul(y - origin.y))
            });
            count += self.span(paint, y, (left, right), (first, across));
        }
        count
    }

    /// 四角形を描く。`directions` は、絵の位置が進む向き（1か-1）。塗ったドットの数を返す。
    pub fn rectangle(
        &mut self,
        paint: Paint,
        corner: Vertex,
        (width, height): (i32, i32),
        directions: (i32, i32),
    ) -> u32 {
        self.load_palette(paint.texture);
        let left = corner.x.max(self.area.left);
        let right = (corner.x + width).min(self.area.right + 1);
        let mut count = 0;
        for y in corner.y.max(self.area.top)..(corner.y + height).min(self.area.bottom + 1) {
            if !self.shows(y) {
                continue;
            }
            let mut values = corner.attributes();
            values[3] += directions.0 * (left - corner.x);
            values[4] += directions.1 * (y - corner.y);
            let values = values.map(|value| value << FRACTION);
            let steps = [0, 0, 0, directions.0 << FRACTION, 0];
            count += self.span(paint, y, (left, right), (values, steps));
        }
        count
    }

    /// 線を引く。両端を含む。進んだドットの数を返す。
    pub fn line(&mut self, paint: Paint, from: Vertex, to: Vertex) -> u32 {
        // いつも左から右へ引く。
        let (from, to) = if from.x > to.x {
            (to, from)
        } else {
            (from, to)
        };
        let (width, height) = (to.x - from.x, to.y - from.y);
        if width >= MAX_WIDTH || height.abs() >= MAX_HEIGHT {
            return 0;
        }
        let length = width.max(height.abs());
        let divisor = length.max(1);
        let steps: [i32; 3] = std::array::from_fn(|index| {
            ((to.color[index] - from.color[index]) << FRACTION) / divisor
        });
        for index in 0..=length {
            let x = from.x + round_half_down(index * width, divisor);
            let y = if height < 0 {
                from.y + round_half_down(index * height, divisor)
            } else {
                from.y - round_half_down(-index * height, divisor)
            };
            if !self.shows(y) || !(self.area.left..=self.area.right).contains(&x) {
                continue;
            }
            let color = std::array::from_fn(|channel| {
                ((from.color[channel] << FRACTION) + HALF + steps[channel] * index) >> FRACTION
            });
            if self.keeps_dots
                && let Some(fine) = &mut self.fine
            {
                fine.span(self.vram, &paint, y, x..x + 1, |_| (color, (0, 0)));
            }
            let position = (x as u32, y as u32);
            paint.plot(self.vram, self.palette, position, color, (0, 0));
        }
        length as u32 + 1
    }
}

fn cross(a: (i32, i32), b: (i32, i32)) -> i64 {
    i64::from(a.0) * i64::from(b.1) - i64::from(b.0) * i64::from(a.1)
}

/// 辺が `y` 行目を通る位置。端数は切り上げる。
fn edge(from: Vertex, to: Vertex, y: i32) -> i32 {
    let (width, height) = (to.x - from.x, to.y - from.y);
    from.x - (-width * (y - from.y)).div_euclid(height)
}

/// 割って四捨五入する。ちょうど半分は、小さい方にする。
fn round_half_down(value: i32, divisor: i32) -> i32 {
    -(divisor - 2 * value).div_euclid(2 * divisor)
}

#[cfg(test)]
mod tests {
    use super::super::vram::{HEIGHT, WIDTH};
    use super::*;

    fn at(x: i32, y: i32) -> Vertex {
        Vertex {
            x,
            y,
            color: [0xFF; 3],
            ..Vertex::default()
        }
    }

    /// 左上の8×8に描いて、塗られたところを `#` にする。
    fn draw(hidden: Option<i32>, draw: impl FnOnce(&mut Canvas) -> u32) -> (u32, [String; 8]) {
        let mut vram = Vram::default();
        let count = draw(&mut Canvas {
            vram: &mut vram,
            palette: &mut Palette::default(),
            area: Area {
                left: 1,
                top: 1,
                right: 6,
                bottom: 6,
            },
            hidden,
            fine: None,
            keeps_dots: true,
        });
        let row = |y| {
            (0..8)
                .map(|x| if vram.get(x, y) != 0 { '#' } else { '.' })
                .collect()
        };
        (count, std::array::from_fn(|y| row(y as u32)))
    }

    #[test]
    fn triangle_leaves_out_the_right_and_bottom_edges() {
        let vertices = [at(1, 1), at(5, 1), at(1, 5)];
        let expected = [
            "........", ".####...", ".###....", ".##.....", ".#......", "........", "........",
            "........",
        ];
        // 頂点の順番では、変わらない。
        for order in [[0, 1, 2], [2, 1, 0], [1, 0, 2]] {
            let (count, rows) = draw(None, |canvas| {
                canvas.triangle(Paint::default(), order.map(|index| vertices[index]))
            });
            assert_eq!((count, rows), (10, expected.map(String::from)));
        }
    }

    #[test]
    fn shapes_are_clipped_to_the_area() {
        let (count, rows) = draw(Some(0), |canvas| {
            canvas.rectangle(Paint::default(), at(-3, -3), (20, 20), (1, 1))
        });
        assert_eq!(count, 18);
        for (y, row) in rows.iter().enumerate() {
            let is_shown = matches!(y, 1 | 3 | 5);
            assert_eq!(row, if is_shown { ".######." } else { "........" });
        }
        let (count, _) = draw(None, |canvas| {
            canvas.triangle(Paint::default(), [at(-20, -20), at(30, -20), at(-20, 30)])
        });
        assert!(count > 0 && count <= 36);
    }

    #[test]
    fn solid_rows_match_pixel_by_pixel_drawing() {
        let values = [0x12, 0x80, 0xFF, 0, 0].map(|value| value << FRACTION);
        let spans = [
            (3, (5, 20), 15),
            (600, (1000, 1024), 24),
            (1023, (0, 1024), 1024),
            (10, (7, 7), 0),
            (10, (9, 5), 0),
            (10, (1500, 1024), 0),
        ];
        // 色が、見えないほど少しだけ変わるなら、1ドットずつ塗る。
        let [solid, single] = [0, 1].map(|step| {
            let mut vram = Vram::default();
            let mut canvas = Canvas {
                vram: &mut vram,
                palette: &mut Palette::default(),
                area: Area {
                    left: 0,
                    top: 0,
                    right: 1023,
                    bottom: 1023,
                },
                hidden: None,
                fine: None,
                keeps_dots: true,
            };
            for (y, columns, expected) in spans {
                let steps = [step, 0, 0, 0, 0];
                let count = canvas.span(Paint::default(), y, columns, (values, steps));
                assert_eq!(count, expected, "{y} {columns:?}");
            }
            vram
        });
        let mut painted = 0;
        for (x, y) in (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y))) {
            assert_eq!(solid.get(x, y), single.get(x, y), "{x} {y}");
            painted += u32::from(solid.get(x, y) != 0);
        }
        assert_eq!(painted, 15 + 24 + 1024);
    }

    #[test]
    fn too_large_shapes_are_not_drawn() {
        for (width, height, is_drawn) in [(1023, 511, true), (1024, 5, false), (5, 512, false)] {
            let (count, _) = draw(None, |canvas| {
                canvas.triangle(Paint::default(), [at(0, 0), at(width, 0), at(0, height)])
            });
            assert_eq!(count > 0, is_drawn);
            let (count, _) = draw(None, |canvas| {
                canvas.line(Paint::default(), at(0, 0), at(width, height))
            });
            assert_eq!(count > 0, is_drawn);
        }
    }

    #[test]
    fn lines_include_both_ends() {
        for (from, to) in [((1, 1), (6, 3)), ((6, 3), (1, 1))] {
            let (count, rows) = draw(None, |canvas| {
                canvas.line(Paint::default(), at(from.0, from.1), at(to.0, to.1))
            });
            assert_eq!(count, 6);
            assert_eq!(rows[1..4], [".##.....", "...##...", ".....##."]);
        }
        let (count, rows) = draw(None, |canvas| {
            canvas.line(Paint::default(), at(2, 2), at(2, 2))
        });
        assert_eq!((count, rows[2].as_str()), (1, "..#....."));
    }

    #[test]
    fn rounding_puts_halves_down() {
        let values = [-3, -2, -1, 0, 1, 2, 3].map(|value| round_half_down(value, 2));
        assert_eq!(values, [-2, -1, -1, 0, 0, 1, 1]);
    }
}
