//! 1ドットの色の決め方。

use super::vram::{MASK, Vram};

/// 24ビットの色を15ビットに減らすときに足す、4×4の模様。
const DITHER: [[i32; 4]; 4] = [
    [-4, 0, -3, 1],
    [2, -2, 3, -1],
    [-3, 1, -4, 0],
    [3, -1, 2, -2],
];

/// 絵の貼り方の設定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Texture {
    /// 絵のあるページ（GP0 の E1h）。
    pub page: u32,
    /// 色の表の位置。
    pub palette: u32,
    /// くり返す範囲（GP0 の E2h）。
    pub window: u32,
}

impl Texture {
    /// 1ドットのビット数の設定。0なら4ビット、1なら8ビット、ほかは16ビット。
    fn depth(self) -> u32 {
        self.page >> 7 & 3
    }

    /// 色の表を使わず、1ドットに16ビットの色がそのまま入っているか。
    pub fn is_direct(self) -> bool {
        self.depth() > 1
    }

    /// 絵の中の位置を、くり返す範囲に収めたもの。横は、ページの左端から数える。
    #[inline(always)]
    fn wrap(self, (u, v): (u8, u8)) -> (u32, u32) {
        let field = |shift: u32| (self.window >> shift & 31) << 3;
        let repeat =
            |position: u8, mask: u32, offset: u32| u32::from(position) & !mask | offset & mask;
        let y = (self.page >> 4 & 1) * 256 + repeat(v, field(5), field(15));
        (repeat(u, field(0), field(10)), y)
    }

    /// ページの左端。
    fn left(self) -> u32 {
        (self.page & 15) * 64
    }

    /// [`Texture::is_direct`] の絵の、メモリの場所。
    pub fn place(self, uv: (u8, u8)) -> (u32, u32) {
        let (u, y) = self.wrap(uv);
        (self.left() + u, y)
    }

    /// 色の表の中の番号。表を使わない絵なら `None`。
    #[inline(always)]
    pub fn index(self, vram: &Vram, uv: (u8, u8)) -> Option<usize> {
        // 1ドットのビット数と、16ビットに入るドットの数。
        let (bits, count) = match self.depth() {
            0 => (4, 4),
            1 => (8, 2),
            _ => return None,
        };
        let (u, y) = self.wrap(uv);
        let indexes = vram.get(self.left() + u / count, y);
        Some(usize::from(
            indexes >> (bits * (u % count)) & ((1 << bits) - 1),
        ))
    }

    #[inline(always)]
    fn texel(self, vram: &Vram, colors: &[u16; 256], uv: (u8, u8)) -> u16 {
        match self.index(vram, uv) {
            Some(index) => colors[index],
            None => {
                let (x, y) = self.place(uv);
                vram.get(x, y)
            }
        }
    }
}

/// 読んである色の表。使う表が変わるか、色の数が足りなくなるまで、読み直さない。
pub struct Palette {
    colors: [u16; 256],
    /// 表の位置と、読んだ色の数。
    loaded: Option<(u32, u32)>,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            colors: [0; 256],
            loaded: None,
        }
    }
}

impl Palette {
    pub fn clear(&mut self) {
        self.loaded = None;
    }

    pub fn colors(&self) -> &[u16] {
        &self.colors
    }

    /// 読み直したときは、その色を返す。
    pub fn load(&mut self, texture: Texture, vram: &Vram) -> Option<&[u16]> {
        let count = match texture.depth() {
            0 => 16,
            1 => 256,
            _ => return None,
        };
        let has_colors = self
            .loaded
            .is_some_and(|(palette, loaded)| palette == texture.palette && loaded >= count);
        if has_colors {
            return None;
        }
        self.loaded = Some((texture.palette, count));
        let (x, y) = ((texture.palette & 0x3F) * 16, texture.palette >> 6 & 0x1FF);
        for (color, x) in self.colors[..count as usize].iter_mut().zip(x..) {
            *color = vram.get(x, y);
        }
        Some(&self.colors[..count as usize])
    }
}

/// 1つの図形の中で変わらない、塗り方の設定。
#[derive(Debug, Clone, Copy, Default)]
pub struct Paint {
    pub texture: Option<Texture>,
    /// 絵の色を、図形の色と混ぜない。
    pub is_raw: bool,
    /// 半透明の混ぜ方。
    pub blending: Option<u32>,
    pub dithers: bool,
    /// 書いたところに、書き込みを防ぐ印をつける。
    pub sets_mask: bool,
    /// 印のあるところには書かない。
    pub checks_mask: bool,
}

/// 図形の色を掛けない、もとのままの明るさ。
const NEUTRAL: i32 = 0x80;

impl Paint {
    /// 図形の色を、そのまま書くだけか。
    pub fn is_solid(&self) -> bool {
        self.texture.is_none()
            && self.blending.is_none()
            && !self.dithers
            && !self.sets_mask
            && !self.checks_mask
    }

    /// `x`・`y` に1ドットを塗る。`color` は図形の色で、`uv` は絵の中の位置。
    #[inline(always)]
    pub fn plot(
        &self,
        vram: &mut Vram,
        palette: &Palette,
        (x, y): (u32, u32),
        color: [i32; 3],
        uv: (u8, u8),
    ) {
        let offset = if self.dithers {
            DITHER[(y & 3) as usize][(x & 3) as usize]
        } else {
            0
        };
        let old = vram.get(x, y);
        if self.checks_mask && old & MASK != 0 {
            return;
        }
        let mut blending = self.blending;
        let mut new = match self.texture {
            None => pack(color.map(|value| value + offset)),
            Some(texture) => {
                let texel = texture.texel(vram, &palette.colors, uv);
                // 0は、透明を表す。
                if texel == 0 {
                    return;
                }
                if texel & MASK == 0 {
                    blending = None;
                }
                if self.is_raw || color == [NEUTRAL; 3] && !self.dithers {
                    texel
                } else {
                    let channels = channels(texel);
                    let mixed = |index: usize| ((channels[index] * color[index]) >> 4) + offset;
                    texel & MASK | pack([mixed(0), mixed(1), mixed(2)])
                }
            }
        };
        if let Some(mode) = blending {
            new = new & MASK | blend(mode, old, new);
        }
        *vram.get_mut(x, y) = new | if self.sets_mask { MASK } else { 0 };
    }
}

/// 24ビットの色の、赤・緑・青の、8ビットの値。
pub fn split(color: u32) -> [i32; 3] {
    [0, 8, 16].map(|shift| (color >> shift & 0xFF) as i32)
}

/// 赤・緑・青の、5ビットの値。
pub fn channels(color: u16) -> [i32; 3] {
    [0, 5, 10].map(|shift| i32::from(color >> shift & 31))
}

/// 8ビットの赤・緑・青を、15ビットにまとめる。範囲の外の値は、端の値にする。
pub fn pack(color: [i32; 3]) -> u16 {
    let [red, green, blue] = color.map(|value| (value.clamp(0, 0xFF) >> 3) as u16);
    red | green << 5 | blue << 10
}

/// 前からある色と混ぜる。
fn blend(mode: u32, back: u16, front: u16) -> u16 {
    let (back, front) = (channels(back), channels(front));
    let mixed: [i32; 3] = std::array::from_fn(|index| {
        let (back, front) = (back[index], front[index]);
        let value = match mode {
            0 => (back + front) / 2,
            1 => back + front,
            2 => back - front,
            _ => back + front / 4,
        };
        value * 8
    });
    pack(mixed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plot(paint: Paint, back: u16, color: [i32; 3]) -> u16 {
        let mut vram = Vram::default();
        *vram.get_mut(1, 0) = back;
        paint.plot(&mut vram, &Palette::default(), (1, 0), color, (0, 0));
        vram.get(1, 0)
    }

    #[test]
    fn colors_are_blended_in_four_ways() {
        let (back, front) = (0x4210, [0xFF, 0x80, 0x00]);
        for (mode, expected) in [
            (0, 8 << 10 | 16 << 5 | 23),
            (1, 16 << 10 | 31 << 5 | 31),
            (2, 16 << 10),
            (3, 16 << 10 | 20 << 5 | 23),
        ] {
            let paint = Paint {
                blending: Some(mode),
                ..Paint::default()
            };
            assert_eq!(plot(paint, back, front), expected, "{mode}");
        }
    }

    #[test]
    fn mask_protects_and_marks_pixels() {
        let checks = Paint {
            checks_mask: true,
            ..Paint::default()
        };
        assert_eq!(plot(checks, 0x8001, [0xFF; 3]), 0x8001);
        assert_eq!(plot(checks, 0x0001, [0xFF; 3]), 0x7FFF);
        let sets = Paint {
            sets_mask: true,
            ..Paint::default()
        };
        assert_eq!(plot(sets, 0x8001, [0; 3]), 0x8000);
    }

    #[test]
    fn dithering_adds_the_pattern() {
        let paint = Paint {
            dithers: true,
            ..Paint::default()
        };
        // 1列目の模様は0、4行目は-1。
        assert_eq!(plot(paint, 0, [8; 3]), 0x0421);
        let mut vram = Vram::default();
        paint.plot(&mut vram, &Palette::default(), (1, 3), [8; 3], (0, 0));
        assert_eq!(vram.get(1, 3), 0);
    }

    #[test]
    fn textures_are_multiplied_and_repeated() {
        let mut vram = Vram::default();
        *vram.get_mut(64 + 8, 0) = 0x8000 | 16;
        let texture = Texture {
            page: 1 | 2 << 7,
            palette: 0,
            // 横は、8から15までをくり返す。
            window: 31 | 1 << 10,
        };
        let paint = Paint {
            texture: Some(texture),
            ..Paint::default()
        };
        let palette = Palette::default();
        paint.plot(&mut vram, &palette, (0, 0), [0x40, 0x80, 0x80], (0xF0, 0));
        assert_eq!(vram.get(0, 0), 0x8000 | 8);
        // 0のドットは、塗らない。
        paint.plot(&mut vram, &palette, (0, 0), [0x40, 0x80, 0x80], (0xF1, 0));
        assert_eq!(vram.get(0, 0), 0x8000 | 8);
    }
}
