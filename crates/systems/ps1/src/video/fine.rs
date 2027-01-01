//! 3D を細かく描いた絵。
//!
//! 画像のメモリと同じ絵を、縦横とも数倍の細かさと、8ビットずつの色で、別に持つ。
//! 三角形は細かく描き、ほかの図形は、元のドットのまま広げる。ゲームからは見えない。

#[cfg(test)]
mod tests;
mod triangle;

use std::ops::Range;

use super::paint::{Paint, Palette, Texture, channels, split};
use super::vram::{HEIGHT, MASK, Vram, WIDTH};

/// 書き込みを防ぐ印。
const MARK: u32 = 1 << 24;
/// 透明かどうかを決める部分。元の色で0になる暗い色も、透明とみなす。
const VISIBLE: u32 = MARK | 0x00F8_F8F8;

/// 映像の幅と高さの上限。元のドットが多いときは、これに収まるようにまとめる。
const LARGEST: (usize, usize) = (1536, 1152);

pub struct Fine {
    /// 元の1ドットを、縦と横に分ける数。
    scale: usize,
    /// 下から、赤・緑・青・印。
    dots: Box<[u32]>,
    /// いまの色の表を、8ビットずつにしたもの。
    colors: [u32; 256],

    pixels: Vec<u8>,
    size: (usize, usize),
}

/// 映す範囲。元のドットで数える。
pub struct View {
    /// 映像の幅と高さ。
    pub size: (usize, usize),
    /// 映像の中で、絵のあるところ。
    pub columns: Range<i32>,
    pub rows: Range<i32>,
    /// 絵のあるところの左上に映す、メモリの場所。
    pub origin: (u32, u32),
}

/// 塗る色と、下の色との混ぜ方。
#[derive(Clone, Copy)]
struct Front {
    color: u32,
    blending: Option<u32>,
}

fn widen(color: u16) -> u32 {
    let mark = if color & MASK != 0 { MARK } else { 0 };
    mark | join(channels(color).map(|channel| channel << 3 | channel >> 2))
}

/// 赤・緑・青をまとめる。範囲の外の値は、端の値にする。
#[inline(always)]
fn join(color: [i32; 3]) -> u32 {
    let [red, green, blue] = color.map(|value| value.clamp(0, 0xFF) as u32);
    red | green << 8 | blue << 16
}

/// 絵の色に、図形の色を掛ける。
#[inline(always)]
fn tint(texel: u32, color: [i32; 3]) -> u32 {
    let base = split(texel);
    texel & MARK
        | join(std::array::from_fn(|index| {
            (base[index] * color[index]) >> 7
        }))
}

#[inline(always)]
fn blend(mode: u32, back: u32, front: u32) -> u32 {
    let (a, b) = (split(back), split(front));
    let mixed = std::array::from_fn(|index| match mode {
        0 => (a[index] + b[index]) / 2,
        1 => a[index] + b[index],
        2 => a[index] - b[index],
        _ => a[index] + b[index] / 4,
    });
    front & MARK | join(mixed)
}

impl Fine {
    /// いまの `vram` と `palette` から始める。
    pub fn new(vram: &Vram, palette: &Palette, scale: usize) -> Self {
        let mut fine = Self {
            scale,
            dots: vec![0; (WIDTH * HEIGHT) as usize * scale * scale].into(),
            colors: [0; 256],
            pixels: Vec::new(),
            size: (0, 0),
        };
        fine.set_colors(palette.colors());
        for (x, y) in (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y))) {
            fine.store((x, y), vram.get(x, y));
        }
        fine
    }

    pub fn scale(&self) -> usize {
        self.scale
    }

    /// 読み直した色の表を受け取る。元の絵と、いつも同じ表を使う。
    pub fn set_colors(&mut self, colors: &[u16]) {
        for (wide, color) in self.colors.iter_mut().zip(colors) {
            *wide = widen(*color);
        }
    }

    /// 細かいドットの番号。
    fn index(&self, x: usize, y: usize) -> usize {
        y * WIDTH as usize * self.scale + x
    }

    /// 元の1ドットにあたる、細かいドットの行ごとの範囲。端を越えた位置は、反対の端に回る。
    fn cell(&self, (x, y): (u32, u32)) -> impl Iterator<Item = Range<usize>> + use<> {
        let (x, y) = ((x % WIDTH) as usize, (y % HEIGHT) as usize);
        let (scale, start) = (self.scale, self.index(x * self.scale, y * self.scale));
        let stride = WIDTH as usize * scale;
        (0..scale).map(move |row| start + row * stride..start + row * stride + scale)
    }

    /// 元の1ドットを、そのまま広げて書く。
    pub fn store(&mut self, place: (u32, u32), color: u16) {
        let color = widen(color);
        for row in self.cell(place) {
            self.dots[row].fill(color);
        }
    }

    /// 元の1ドットにあたるところを、細かいまま読んで、`dots` に足す。
    pub fn read(&self, place: (u32, u32), dots: &mut Vec<u32>) {
        for row in self.cell(place) {
            dots.extend_from_slice(&self.dots[row]);
        }
    }

    /// [`Fine::read`] で読んだ1ドット分を書く。
    pub fn write(&mut self, place: (u32, u32), dots: &[u32], sets_mask: bool) {
        let mark = if sets_mask { MARK } else { 0 };
        for (row, dots) in self.cell(place).zip(dots.chunks_exact(self.scale)) {
            for (to, from) in self.dots[row].iter_mut().zip(dots) {
                *to = from | mark;
            }
        }
    }

    /// 図形の、`y` 行目の `columns` を、元のドットのまま塗る。
    /// `color_at` は、左から数えたドットの、図形の色と、絵の中の位置。
    pub fn span(
        &mut self,
        vram: &Vram,
        paint: &Paint,
        y: i32,
        columns: Range<i32>,
        color_at: impl Fn(i32) -> ([i32; 3], (u8, u8)),
    ) {
        for (index, x) in (0..).zip(columns) {
            let (color, uv) = color_at(index);
            let place = (x as u32, y as u32);
            if let Some(texture) = paint.texture.filter(|texture| texture.is_direct()) {
                self.lay_direct(paint, texture, place, color, uv);
                continue;
            }
            let texel = paint.texture.map(|texture| match texture.index(vram, uv) {
                Some(index) => self.colors[index],
                None => 0,
            });
            if let Some(front) = front(paint, color, texel) {
                for row in self.cell(place) {
                    for dot in &mut self.dots[row] {
                        lay(paint, dot, front);
                    }
                }
            }
        }
    }

    /// 1ドットが16ビットの絵を貼る。描いた絵を貼り直すことがあるので、細かいところまで写す。
    fn lay_direct(
        &mut self,
        paint: &Paint,
        texture: Texture,
        place: (u32, u32),
        color: [i32; 3],
        uv: (u8, u8),
    ) {
        for (from, to) in self.cell(texture.place(uv)).zip(self.cell(place)) {
            for (from, to) in from.zip(to) {
                if let Some(front) = front(paint, color, Some(self.dots[from])) {
                    lay(paint, &mut self.dots[to], front);
                }
            }
        }
    }

    /// 最後に [`Self::show`] で作った映像。幅・高さと、RGBA各8ビットの並び。無ければ `None`。
    pub fn frame(&self) -> Option<(usize, usize, &[u8])> {
        let has_frame = !self.pixels.is_empty();
        has_frame.then_some((self.size.0, self.size.1, &self.pixels))
    }

    pub fn clear_frame(&mut self) {
        self.pixels.clear();
    }

    /// `view` の範囲を、映像にする。
    pub fn show(&mut self, view: &View) {
        let (width, height) = (view.size.0 * self.scale, view.size.1 * self.scale);
        // 横と縦に、いくつずつのドットを1つにまとめるか。
        let group = (width.div_ceil(LARGEST.0), height.div_ceil(LARGEST.1));
        self.size = (width / group.0, height / group.1);
        let mut pixels = std::mem::take(&mut self.pixels);
        pixels.clear();
        let mut row = vec![0; width];
        let mut sums = vec![[0; 3]; self.size.0];
        for y in 0..height {
            self.read_row(view, y, &mut row);
            if group == (1, 1) {
                pixels.extend(row.iter().flat_map(|dot| (dot | 0xFF00_0000).to_le_bytes()));
                continue;
            }
            for (sum, dots) in sums.iter_mut().zip(row.chunks_exact(group.0)) {
                for dot in dots {
                    let color = split(*dot);
                    *sum = std::array::from_fn(|index| sum[index] + color[index]);
                }
            }
            if y % group.1 == group.1 - 1 {
                let count = (group.0 * group.1) as i32;
                for sum in &mut sums {
                    let color = join(std::mem::take(sum).map(|value| value / count));
                    pixels.extend((color | 0xFF00_0000).to_le_bytes());
                }
            }
        }
        self.pixels = pixels;
    }

    /// 映像の `y` 行目を読む。絵の無いところは黒。
    fn read_row(&self, view: &View, y: usize, row: &mut [u32]) {
        row.fill(0);
        let line = (y / self.scale) as i32;
        if !view.rows.contains(&line) {
            return;
        }
        let below = view.origin.1 + (line - view.rows.start) as u32;
        let below = (below % HEIGHT) as usize * self.scale + y % self.scale;
        for (x, dots) in (0..).zip(row.chunks_exact_mut(self.scale)) {
            if view.columns.contains(&x) {
                let right = view.origin.0 + (x - view.columns.start) as u32;
                let start = self.index((right % WIDTH) as usize * self.scale, below);
                dots.copy_from_slice(&self.dots[start..start + self.scale]);
            }
        }
    }
}

/// 塗る色。透明なら `None`。`texel` は、貼る絵の色。
#[inline(always)]
fn front(paint: &Paint, color: [i32; 3], texel: Option<u32>) -> Option<Front> {
    let Some(texel) = texel else {
        return Some(Front {
            color: join(color),
            blending: paint.blending,
        });
    };
    let is_translucent = texel & MARK != 0;
    (texel & VISIBLE != 0).then(|| Front {
        color: if paint.is_raw {
            texel
        } else {
            tint(texel, color)
        },
        blending: paint.blending.filter(|_| is_translucent),
    })
}

#[inline(always)]
fn lay(paint: &Paint, dot: &mut u32, front: Front) {
    if paint.checks_mask && *dot & MARK != 0 {
        return;
    }
    let color = match front.blending {
        Some(mode) => blend(mode, *dot, front.color),
        None => front.color,
    };
    *dot = color | if paint.sets_mask { MARK } else { 0 };
}
