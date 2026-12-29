//! カセットの本体。形から表面の高さを決め、左上から光を当てて絵にする。長さはミリで書く。

use cartbox_core_api::CartridgeShape;
use eframe::egui::{
    Color32, ColorImage, Context, Id, Painter, Pos2, Rect, Shadow, TextureHandle, TextureOptions,
    Vec2, pos2, vec2,
};

use crate::disc;
use crate::looks::Shell;

/// 光のくる向き。
const LIGHT: [f32; 3] = [-0.42, -0.62, 0.66];
/// 平らな面の明るさのうち、光の向きによらない分。
const AMBIENT: f32 = 0.42;
/// 縁の丸みの幅と、前へふくらむ高さ。
const EDGE: f32 = 1.3;
const EDGE_HEIGHT: f32 = 0.8;
/// ラベルと、それを貼るくぼみの縁とのすき間。
const LABEL_GAP: f32 = 0.6;

/// ラベルを貼る場所。
pub fn label(shape: CartridgeShape, size: Vec2) -> Rect {
    let (min, max) = match shape {
        CartridgeShape::Plain => (vec2(4.5, 7.0), vec2(4.5, 4.5)),
        CartridgeShape::Notched => (vec2(7.5, 19.0), vec2(7.5, 8.0)),
        CartridgeShape::Shouldered => (vec2(6.6, 7.7), vec2(6.6, 4.6)),
        // 表の全部に印刷する。
        CartridgeShape::Disc => (Vec2::ZERO, Vec2::ZERO),
    };
    Rect::from_min_max(min.to_pos2(), (size - max).to_pos2())
}

/// ラベルの左右にある、灰色の帯の幅。
pub fn label_band(shape: CartridgeShape) -> f32 {
    match shape {
        CartridgeShape::Notched => 3.4,
        CartridgeShape::Plain | CartridgeShape::Shouldered | CartridgeShape::Disc => 0.0,
    }
}

/// 浮き出た文字のまん中と、文字の高さ。
pub fn emblem(shape: CartridgeShape, size: Vec2) -> Option<(Pos2, f32)> {
    let center = size.x / 2.0;
    match shape {
        CartridgeShape::Plain | CartridgeShape::Disc => None,
        CartridgeShape::Notched => Some((pos2(center, 10.3), 5.0)),
        CartridgeShape::Shouldered => Some((pos2(center, 5.0), 2.7)),
    }
}

/// 影と光の、角の丸み。
pub fn corner(shape: CartridgeShape, area: Rect) -> f32 {
    match shape {
        CartridgeShape::Disc => area.width() / 2.0,
        _ => 6.0,
    }
}

/// 壁に落ちる広い影と、すぐ後ろの濃い影。`tint` の濃さに合わせて、薄くする。
pub fn draw_shadow(painter: &Painter, shape: CartridgeShape, area: Rect, tint: Color32) {
    let area = area.shrink(2.0);
    let corner = corner(shape, area);
    for (offset, blur) in [([7, 8], 24), ([2, 3], 6)] {
        let shadow = Shadow {
            offset,
            blur,
            spread: 0,
            color: Color32::from_black_alpha(100).gamma_multiply_u8(tint.a()),
        };
        painter.add(shadow.as_shape(area, corner));
    }
}

/// 本体の絵。1ミリを `density` ドットで描く。一度描いたものは、使い回す。
pub fn texture(
    context: &Context,
    shape: CartridgeShape,
    size: Vec2,
    shell: &'static Shell,
    density: f32,
) -> TextureHandle {
    // 場所を動かしたときの計算の誤差で、同じ大きさの絵を作り直さないようにする。
    let density = (density * 1024.0).round() / 1024.0;
    let key = (shape as u8, shell.name, size.x.to_bits(), density.to_bits());
    let id = Id::new(("shell", key));
    if let Some(texture) = context.data(|data| data.get_temp::<TextureHandle>(id)) {
        return texture;
    }
    let image = match shape {
        CartridgeShape::Disc => disc::render(size, shell, density),
        _ => render(shape, size, shell, density),
    };
    let texture = context.load_texture(shell.name, image, TextureOptions::LINEAR);
    context.data_mut(|data| data.insert_temp(id, texture.clone()));
    texture
}

fn render(shape: CartridgeShape, size: Vec2, shell: &Shell, density: f32) -> ColorImage {
    let [width, height] = [size.x, size.y].map(|length| (length * density).ceil() as usize);
    // 傾きを出すために、まわりに1ドットずつ広く調べる。
    let stride = width + 2;
    let surfaces: Vec<Surface> = (0..stride * (height + 2))
        .map(|index| {
            let (x, y) = (index % stride, index / stride);
            let point = pos2(x as f32 - 0.5, y as f32 - 0.5) / density;
            Surface::at(shape, size, point)
        })
        .collect();

    let light = normalized(LIGHT);
    let half = normalized([light[0], light[1], light[2] + 1.0]);
    let gloss = |normal: [f32; 3]| dot(normal, half).max(0.0).powi(28);
    let pixels = (0..width * height)
        .map(|index| {
            let (x, y) = (index % width, index / width);
            let at = (y + 1) * stride + x + 1;
            let slope = |before: usize, after: usize| {
                (surfaces[before].height - surfaces[after].height) * density / 2.0
            };
            let normal = normalized([slope(at - 1, at + 1), slope(at - stride, at + stride), 1.0]);
            let diffuse = dot(normal, light).max(0.0) / light[2];
            let shade = AMBIENT + (1.0 - AMBIENT) * diffuse;
            // 上ほど、部屋の明かりに近い。
            let room = 1.05 - 0.12 * y as f32 / height as f32;
            let grain = 1.0 + 0.035 * (noise(x, y) - 0.5);
            let mut shine = 0.2 * (gloss(normal) - gloss([0.0, 0.0, 1.0]));
            if shell.has_glitter {
                // 細かい粒が、それぞれの向きに光る。
                let flake = noise(x + 7919, y);
                shine += 0.12 * (flake - 0.5) + 0.3 * (flake - 0.95).max(0.0) / 0.05;
            }
            let alpha = (0.5 - surfaces[at].outline * density).clamp(0.0, 1.0);
            let [r, g, b, _] = shell.body.to_array().map(|channel| {
                (f32::from(channel) * shade * room * grain + 255.0 * shine).clamp(0.0, 255.0) as u8
            });
            Color32::from_rgb(r, g, b).gamma_multiply(alpha)
        })
        .collect();
    ColorImage::new([width, height], pixels)
}

/// 表面の1点。
struct Surface {
    /// 輪郭までの距離。内側は負。
    outline: f32,
    height: f32,
}

impl Surface {
    fn at(shape: CartridgeShape, size: Vec2, point: Pos2) -> Self {
        let recess = rounded(point, label(shape, size).expand(LABEL_GAP), 1.6);
        let (outline, carved) = match shape {
            CartridgeShape::Plain | CartridgeShape::Disc => {
                (rounded(point, area([0.0, 0.0], size), 2.0), 0.0)
            }
            CartridgeShape::Notched => notched(point, size),
            CartridgeShape::Shouldered => shouldered(point, size),
        };
        let depth = (1.0 - (-outline / EDGE).clamp(0.0, 1.0)).powi(2);
        Self {
            outline,
            height: EDGE_HEIGHT * (1.0 - depth).sqrt() - carved - 0.3 * step(0.0, -0.45, recess),
        }
    }
}

/// 縦長の形の、輪郭までの距離と、彫る深さ。
fn notched(point: Pos2, size: Vec2) -> (f32, f32) {
    let center = size.x / 2.0;
    let upper = rounded(point, area([0.0, 0.0], vec2(size.x, 27.0)), 1.0);
    let lower = rounded(
        point,
        area([0.7, 20.0], vec2(size.x - 1.4, size.y - 20.0)),
        1.2,
    );
    let notch = rounded(point, area([size.x - 5.2, -9.0], vec2(20.0, 12.4)), 0.6);
    let outline = upper.min(lower).max(-notch);

    // 小判形のくぼみと、その両側の、指をかける溝。
    let plate = rounded(point, area([6.3, 3.9], vec2(size.x - 12.6, 12.8)), 6.4);
    let from_center = (point.x - center).abs();
    let groove = if from_center > 16.0 {
        let nearest = ((point.y - 6.3) / 2.1).round().clamp(0.0, 4.0) * 2.1 + 6.3;
        step(0.62, 0.3, (point.y - nearest).abs()) * step(0.3, 0.7, plate)
    } else {
        0.0
    };
    // 差し込む向きの印。三角の線を彫る。
    let arrow = pointer(point, pos2(center, 59.1), vec2(4.6, 3.9));
    let carved = 0.4 * step(0.0, -0.9, plate) + 0.5 * groove + 0.22 * step(0.42, 0.12, arrow.abs());
    (outline + 0.35 * groove, carved)
}

/// 横長の形の、輪郭までの距離と、彫る深さ。
fn shouldered(point: Pos2, size: Vec2) -> (f32, f32) {
    let center = size.x / 2.0;
    let across = ((point.x - center) / 22.0).clamp(-1.0, 1.0);
    // 上の縁は、まん中がゆるく盛り上がる。
    let arch = 0.6 * (1.0 - (across * std::f32::consts::PI).cos());
    let upper = rounded(
        point - vec2(0.0, arch),
        area([0.0, 0.0], vec2(size.x, 7.3 - arch)),
        2.0,
    );
    let lower = rounded(
        point,
        area([1.5, 4.0], vec2(size.x - 3.0, size.y - 4.0)),
        1.4,
    );

    // 上の縁に沿った、三日月形のくぼみ。
    let reach = 1.0 - ((point.x - center) / 21.0).powi(2);
    let crescent = if reach > 0.0 {
        let below = point.y - (6.0 - 3.9 * reach);
        let slope = 2.6 * reach + 0.1;
        0.85 * reach.sqrt() * step(-0.1, 0.35, below) * (1.0 - below / slope).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let arrow = pointer(point, pos2(center, 31.4), vec2(5.0, 1.9));
    (upper.min(lower), crescent + 0.35 * step(0.0, -0.8, arrow))
}

fn area(corner: [f32; 2], size: Vec2) -> Rect {
    Rect::from_min_size(corner.into(), size)
}

/// 角の丸い四角までの距離。内側は負。
fn rounded(point: Pos2, area: Rect, radius: f32) -> f32 {
    let radius = radius.min(area.width() / 2.0).min(area.height() / 2.0);
    let away = (point - area.center()).abs() - area.size() / 2.0 + Vec2::splat(radius);
    away.max(Vec2::ZERO).length() + away.x.max(away.y).min(0.0) - radius
}

/// 下向きの三角までの距離。`top` は上の辺のまん中、`size` は幅の半分と高さ。
fn pointer(point: Pos2, top: Pos2, size: Vec2) -> f32 {
    let from = point - top;
    let side = (from.x.abs() * size.y + from.y * size.x - size.x * size.y) / size.length();
    side.max(-from.y)
}

/// `from` で0、`to` で1になる、なめらかな段。
fn step(from: f32, to: f32, value: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn normalized(vector: [f32; 3]) -> [f32; 3] {
    let length = dot(vector, vector).sqrt();
    vector.map(|value| value / length)
}

/// 場所ごとに決まった、0から1の、ばらばらな値。
fn noise(x: usize, y: usize) -> f32 {
    let mut value = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    value = (value ^ (value >> 15)).wrapping_mul(0x2C1B_3C6D);
    value ^= value >> 13;
    (value & 0xFFFF) as f32 / 65_535.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::looks::COLORS;

    fn alpha(shape: CartridgeShape, size: Vec2, x: f32, y: f32) -> u8 {
        let image = render(shape, size, &COLORS[0], 4.0);
        let [column, row] = [x, y].map(|length| (length * 4.0) as usize);
        image.pixels[row * image.size[0] + column].a()
    }

    #[test]
    fn a_notched_cartridge_lacks_the_right_corner() {
        let size = vec2(57.0, 65.0);
        let alpha = |x, y| alpha(CartridgeShape::Notched, size, x, y);
        assert_eq!(alpha(55.0, 1.5), 0);
        assert_eq!(alpha(2.0, 1.5), 255);
        assert_eq!(alpha(55.0, 5.0), 255);
        assert_eq!(alpha(0.2, 40.0), 0);
    }

    #[test]
    fn a_shouldered_cartridge_is_narrower_below() {
        let size = vec2(57.0, 34.5);
        let alpha = |x, y| alpha(CartridgeShape::Shouldered, size, x, y);
        assert_eq!(alpha(0.7, 4.0), 255);
        assert_eq!(alpha(0.7, 20.0), 0);
        assert_eq!(alpha(28.5, 0.5), 255);
        assert_eq!(alpha(5.0, 0.5), 0);
    }

    #[test]
    fn labels_fit_on_the_shell() {
        for (shape, size) in [
            (CartridgeShape::Plain, vec2(40.0, 40.0)),
            (CartridgeShape::Notched, vec2(57.0, 65.0)),
            (CartridgeShape::Shouldered, vec2(57.0, 34.5)),
        ] {
            let label = label(shape, size);
            assert!(label.is_positive());
            assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(label));
        }
    }
}
