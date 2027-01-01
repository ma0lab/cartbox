//! 細かい三角形。頂点の端数と奥行きが分かっていれば、それも使う。

use std::ops::Range;

use super::{Fine, front, lay};
use crate::video::draw::{Area, Vertex};
use crate::video::paint::{Paint, Texture};
use crate::video::vram::{HEIGHT, Vram, WIDTH};

/// 色の補間の、小数点より下のビット数。
const FRACTION: u32 = 16;

/// 絵の1ドットの終わりを、次のドットと区別する幅。
const TEXEL_END: f32 = 1.0 / 64.0;

type Point = (f32, f32);

/// 三角形の中で、少しずつ変わる値。
#[derive(Clone, Copy)]
struct Slope {
    /// 左上の角（0, 0）での値。
    origin: f32,
    across: f32,
    down: f32,
}

impl Slope {
    /// `size` は、三角形の面積の2倍。向きによって、符号が変わる。
    fn new(points: [Point; 3], values: [f32; 3], size: f32) -> Self {
        let [a, b, c] = points;
        let (first, second) = (values[1] - values[0], values[2] - values[0]);
        let across = (first * (c.1 - a.1) - second * (b.1 - a.1)) / size;
        let down = (second * (b.0 - a.0) - first * (c.0 - a.0)) / size;
        Self {
            origin: values[0] - across * a.0 - down * a.1,
            across,
            down,
        }
    }

    fn at(self, (x, y): Point) -> f32 {
        self.origin + self.across * x + self.down * y
    }
}

/// 絵の中の位置の、行の左端での値と、1ドットごとに変わる量。
#[derive(Clone, Copy)]
struct Walk {
    values: [f32; 3],
    steps: [f32; 3],
    /// 位置の範囲。横と縦の、小さい方と大きい方。
    limits: [(f32, f32); 2],
}

/// 辺が `y` を通る位置。
fn cross(from: Point, to: Point, y: f32) -> f32 {
    from.0 + (to.0 - from.0) * ((y - from.1) / (to.1 - from.1))
}

/// 上から順に並べた、3つの頂点。
struct Shape([Point; 3]);

impl Shape {
    fn new(mut points: [Point; 3]) -> Self {
        points.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.total_cmp(&b.0)));
        Self(points)
    }

    /// 塗る行。
    fn rows(&self) -> Range<i32> {
        let [top, _, bottom] = self.0;
        top.1.ceil() as i32..bottom.1.ceil() as i32
    }

    /// `y` 行目の、塗る範囲。右端の辺の上は、塗らない。
    fn columns(&self, y: i32) -> Range<i32> {
        let ([top, middle, bottom], y) = (self.0, y as f32);
        let long = cross(top, bottom, y);
        let short = if y < middle.1 {
            cross(top, middle, y)
        } else {
            cross(middle, bottom, y)
        };
        long.min(short).ceil() as i32..long.max(short).ceil() as i32
    }
}

/// 塗った面の縁。
///
/// 面を細かく分けるゲームでは、分けた点が元の辺から少しずれて、すき間ができる。
/// 元の粗さでは見えないすき間が、線になって出てくるので、縁の色を広げてふさぐ。
struct Border {
    /// 広げてよい範囲。
    columns: Range<usize>,
    rows: Range<usize>,
    /// 1つ上の行の、塗った範囲と、透明なドットが無かったか。
    above: Range<usize>,
    is_above_filled: bool,
}

/// `range` のうち、`other` の左と右にはみ出したところ。
fn outside(range: &Range<usize>, other: &Range<usize>) -> [Range<usize>; 2] {
    if other.is_empty() {
        return [range.clone(), 0..0];
    }
    let left = range.start..range.end.min(other.start);
    let right = range.start.max(other.end)..range.end;
    [left, right].map(|part| if part.is_empty() { 0..0 } else { part })
}

impl Fine {
    /// `polygon` の中の三角形を、順に描く。`hidden` は、描かない側の行。
    /// 色の表は、同じ面を元の絵に描いたときのものを使う。描かれなければ、ここでも描かない。
    ///
    /// 描く範囲がメモリの下の端を越える設定は、元の絵では上に回るが、使われないので、ここでは切る。
    pub fn polygon(
        &mut self,
        vram: &Vram,
        paint: &Paint,
        area: Area,
        hidden: Option<i32>,
        polygon: &[Vertex],
    ) {
        // 奥行きは、面の全部で分かるときだけ使う。半分だけだと、つなぎ目で絵がずれる。
        let is_exact = polygon.iter().all(|vertex| vertex.exact.is_some());
        let has_depth = paint.texture.is_some() && is_exact;
        // 一部の頂点だけで分かるときは、形がゆがまないように、大きくずれるものを使わない。
        let triangles = polygon.windows(3).map(|part| {
            [part[0], part[1], part[2]].map(|vertex| Vertex {
                exact: vertex
                    .exact
                    .filter(|place| is_exact || vertex.is_near(*place)),
                ..vertex
            })
        });
        if !triangles.clone().any(|part| Vertex::is_triangle(&part)) {
            return;
        }
        for vertices in triangles {
            if !Vertex::are_too_far(&vertices) {
                self.triangle(vram, paint, area, hidden, vertices, has_depth);
            }
        }
    }

    fn triangle(
        &mut self,
        vram: &Vram,
        paint: &Paint,
        area: Area,
        hidden: Option<i32>,
        vertices: [Vertex; 3],
        has_depth: bool,
    ) {
        let scale = self.scale as f32;
        let points = vertices.map(|vertex| {
            let place = vertex.exact.map(|place| (place.x, place.y));
            let (x, y) = place.unwrap_or((vertex.x as f32, vertex.y as f32));
            (x * scale, y * scale)
        });
        let [a, b, c] = points;
        let size = (b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1);
        if size == 0.0 {
            return;
        }
        let slope = |values: [f32; 3]| Slope::new(points, values, size);
        let colors: [Slope; 3] =
            std::array::from_fn(|index| slope(vertices.map(|vertex| vertex.color[index] as f32)));
        // 奥行きの逆数を掛けておくと、画面の上で、まっすぐに変わる値になる。
        let weights = vertices.map(|vertex| match vertex.exact {
            Some(place) if has_depth => 1.0 / place.depth,
            _ => 1.0,
        });
        let positions = [0, 1].map(|axis| vertices.map(|vertex| vertex.position(axis)));
        let weigh =
            |values: [f32; 3]| slope(std::array::from_fn(|index| values[index] * weights[index]));
        let places = [weigh(positions[0]), weigh(positions[1]), slope(weights)];
        // 図形から少しはみ出したところで、隣の絵の色を拾わないようにする。大きい方の端は、もう隣にあたる。
        let limits = positions.map(|values| {
            let low = values.into_iter().fold(f32::MAX, f32::min);
            let high = values.into_iter().fold(low, f32::max);
            (low, (high - TEXEL_END).max(low))
        });

        let shape = Shape::new(points);
        let clip = |start: i32, end: i32, length: u32| {
            let end = (end + 1).min(length as i32);
            (start.max(0) * self.scale as i32, end * self.scale as i32)
        };
        let (first_row, last_row) = clip(area.top, area.bottom, HEIGHT);
        let (first_column, last_column) = clip(area.left, area.right, WIDTH);
        if first_row >= last_row || first_column >= last_column {
            return;
        }
        // 透ける面は、重なったところが濃くなるので、広げない。
        let is_solid = paint.blending.is_none() && !paint.checks_mask;
        let is_exact = vertices.iter().all(|vertex| vertex.exact.is_some());
        let mut border = (is_solid && is_exact && hidden.is_none()).then_some(Border {
            columns: first_column as usize..last_column as usize,
            rows: first_row as usize..last_row as usize,
            above: 0..0,
            is_above_filled: false,
        });
        let rows = shape.rows();
        for y in rows.start.max(first_row)..rows.end.min(last_row) {
            if hidden == Some((y / self.scale as i32) & 1) {
                continue;
            }
            let columns = shape.columns(y);
            let left = columns.start.clamp(first_column, last_column);
            let right = columns.end.min(last_column).max(left);
            // 1ドットの真ん中の値を使う。
            let center = (left as f32 + 0.5, y as f32 + 0.5);
            let fixed = |value: f32| (value * (1 << FRACTION) as f32) as i32;
            let shade = (
                colors.map(|slope| fixed(slope.at(center))),
                colors.map(|slope| fixed(slope.across)),
            );
            let walk = Walk {
                values: places.map(|slope| slope.at(center)),
                steps: places.map(|slope| slope.across),
                limits,
            };
            let start = self.index(0, y as usize);
            let columns = start + left as usize..start + right as usize;
            let is_filled = match (paint.texture, has_depth) {
                (None, _) => {
                    self.flat_row(paint, columns, shade);
                    true
                }
                (Some(texture), true) => {
                    self.textured_row::<true>(vram, paint, texture, columns, shade, walk)
                }
                (Some(texture), false) => {
                    self.textured_row::<false>(vram, paint, texture, columns, shade, walk)
                }
            };
            if let Some(border) = &mut border {
                self.spread(border, y as usize, left as usize..right as usize, is_filled);
            }
        }
        if let Some(border) = &mut border {
            let end = rows.end.clamp(first_row, last_row);
            self.spread(border, end as usize, 0..0, false);
        }
    }

    /// `y` 行目の `columns` を塗ったあとで、縁の色を、1ドット外側へ広げる。
    /// 透明なドットのある行は、下の絵が混ざっているので、広げない。
    fn spread(&mut self, border: &mut Border, y: usize, columns: Range<usize>, is_filled: bool) {
        let above = std::mem::replace(&mut border.above, columns.clone());
        let is_above_filled = std::mem::replace(&mut border.is_above_filled, is_filled);
        let here = self.index(0, y);
        if is_filled && !columns.is_empty() {
            if border.columns.start < columns.start {
                self.dots[here + columns.start - 1] = self.dots[here + columns.start];
            }
            if columns.end < border.columns.end {
                self.dots[here + columns.end] = self.dots[here + columns.end - 1];
            }
        }
        if y > border.rows.start {
            let up = self.index(0, y - 1);
            for part in outside(&columns, &above).into_iter().filter(|_| is_filled) {
                self.dots
                    .copy_within(here + part.start..here + part.end, up + part.start);
            }
            if is_above_filled && y < border.rows.end {
                for part in outside(&above, &columns) {
                    self.dots
                        .copy_within(up + part.start..up + part.end, here + part.start);
                }
            }
        }
    }

    fn flat_row(
        &mut self,
        paint: &Paint,
        columns: Range<usize>,
        (mut color, steps): ([i32; 3], [i32; 3]),
    ) {
        for dot in &mut self.dots[columns] {
            if let Some(front) = front(paint, color.map(|value| value >> FRACTION), None) {
                lay(paint, dot, front);
            }
            advance(&mut color, steps);
        }
    }

    /// 透明なドットが無ければ、`true` を返す。
    fn textured_row<const HAS_DEPTH: bool>(
        &mut self,
        vram: &Vram,
        paint: &Paint,
        texture: Texture,
        columns: Range<usize>,
        (mut color, steps): ([i32; 3], [i32; 3]),
        mut walk: Walk,
    ) -> bool {
        let mut is_filled = true;
        for at in columns {
            let [u, v, weight] = walk.values;
            let (u, v) = if HAS_DEPTH {
                (u / weight, v / weight)
            } else {
                (u, v)
            };
            let [(left, right), (top, bottom)] = walk.limits;
            let (u, v) = (u.clamp(left, right), v.clamp(top, bottom));
            let texel = match texture.index(vram, (u as u8, v as u8)) {
                Some(index) => self.colors[index],
                None => self.dots[self.fine_texel(texture, (u, v))],
            };
            let shade = color.map(|value| value >> FRACTION);
            if let Some(front) = front(paint, shade, Some(texel)) {
                lay(paint, &mut self.dots[at], front);
            } else {
                is_filled = false;
            }
            advance(&mut color, steps);
            for (value, step) in walk.values.iter_mut().zip(walk.steps) {
                *value += step;
            }
        }
        is_filled
    }

    /// 1ドットが16ビットの絵の、端数も使った場所。
    fn fine_texel(&self, texture: Texture, (u, v): Point) -> usize {
        let (x, y) = texture.place((u as u8, v as u8));
        let part = |value: f32| (value.fract() * self.scale as f32) as usize;
        let whole = |value: u32, length: u32| (value % length) as usize * self.scale;
        self.index(whole(x, WIDTH) + part(u), whole(y, HEIGHT) + part(v))
    }
}

fn advance(color: &mut [i32; 3], steps: [i32; 3]) {
    for (value, step) in color.iter_mut().zip(steps) {
        *value = value.wrapping_add(step);
    }
}
