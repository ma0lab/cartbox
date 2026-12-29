//! ゲームのまわりの見た目。壁と、絵の色で光る背景を描く。

use eframe::egui::epaint::Vertex;
use eframe::egui::{Color32, ColorImage, Mesh, Painter, Pos2, Rect, TextureHandle, Vec2, vec2};

use crate::colors::WALL;

/// 絵の色で光る背景の、一番明るい所の明るさと、光の届かない所の色。
const BACKDROP: f32 = 235.0;
const DARK: Color32 = Color32::from_rgb(0x08, 0x09, 0x0D);

pub fn draw_wall(painter: &Painter, area: Rect) {
    gradient(painter, area, WALL[0], WALL[1]);
}

/// 絵を、色のかたまりが分かるくらいまでぼかす。
pub fn blurred(image: &ColorImage) -> ColorImage {
    const SIZE: [usize; 2] = [40, 24];
    let [width, height] = image.size;
    let mut cells: Vec<[f32; 3]> = (0..SIZE[0] * SIZE[1])
        .map(|index| {
            let (x, y) = (
                index % SIZE[0] * width / SIZE[0],
                index / SIZE[0] * height / SIZE[1],
            );
            let [r, g, b, _] = image.pixels[y * width + x].to_array();
            [r, g, b].map(f32::from)
        })
        .collect();
    for _ in 0..4 {
        for (step, length, reach) in [(1, SIZE[0], 3), (SIZE[0], SIZE[1], 2)] {
            let before = cells.clone();
            for (index, cell) in cells.iter_mut().enumerate() {
                let place = index / step % length;
                let start = index - place * step;
                let near = place.saturating_sub(reach)..=(place + reach).min(length - 1);
                let count = near.clone().count() as f32;
                *cell = near.fold([0.0; 3], |sum, near| {
                    let other = before[start + near * step];
                    std::array::from_fn(|channel| sum[channel] + other[channel] / count)
                });
            }
        }
    }
    let pixels = cells.iter().map(|cell| {
        let [r, g, b] = cell.map(|channel| channel as u8);
        Color32::from_rgb(r, g, b)
    });
    ColorImage::new(SIZE, pixels.collect())
}

/// 小さい画面を、整数倍に広げたもの。そのまま引き伸ばすより、ドットの形がはっきりする。
pub fn enlarged(image: &ColorImage) -> ColorImage {
    const HEIGHT: usize = 480;
    let [width, height] = image.size;
    let times = (HEIGHT / height).max(1);
    let size = [width * times, height * times];
    let mut pixels = Vec::with_capacity(size[0] * size[1]);
    for row in image.pixels.chunks_exact(width) {
        let start = pixels.len();
        for pixel in row {
            pixels.extend(std::iter::repeat_n(*pixel, times));
        }
        for _ in 1..times {
            pixels.extend_from_within(start..start + size[0]);
        }
    }
    ColorImage::new(size, pixels)
}

/// 角が丸く、上から下へ色が変わる四角。
pub fn rounded_gradient(painter: &Painter, area: Rect, radius: f32, top: Color32, bottom: Color32) {
    const STEPS: u32 = 14;
    let inner = area.shrink(radius);
    let corners = [
        (inner.right_top(), -90.0),
        (inner.right_bottom(), 0.0),
        (inner.left_bottom(), 90.0),
        (inner.left_top(), 180.0),
    ];
    let color = |at: Pos2| top.lerp_to_gamma(bottom, (at.y - area.top()) / area.height());
    let mut mesh = Mesh::default();
    mesh.colored_vertex(area.center(), color(area.center()));
    for (corner, from) in corners {
        for step in 0..=STEPS {
            let angle: f32 = from + 90.0 * step as f32 / STEPS as f32;
            let at = corner + Vec2::angled(angle.to_radians()) * radius;
            mesh.colored_vertex(at, color(at));
        }
    }
    let count = 4 * (STEPS + 1);
    for index in 0..count {
        mesh.add_triangle(0, 1 + index, 1 + (index + 1) % count);
    }
    painter.add(mesh);
}

/// 上から下へ、色が変わる四角。
pub fn gradient(painter: &Painter, area: Rect, top: Color32, bottom: Color32) {
    blend(painter, area, [top, top, bottom, bottom]);
}

/// 4つの角の色を、なめらかに混ぜた四角。色は、左上・右上・左下・右下の順。
pub fn blend(painter: &Painter, area: Rect, colors: [Color32; 4]) {
    let corners = [
        area.left_top(),
        area.right_top(),
        area.left_bottom(),
        area.right_bottom(),
    ];
    let mut mesh = Mesh::default();
    for (corner, color) in corners.into_iter().zip(colors) {
        mesh.colored_vertex(corner, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(mesh);
}

/// 絵の色で、まん中から光る背景。`picture` は、ぼかした絵と、そのうち使う範囲。
pub fn draw_backdrop(painter: &Painter, area: Rect, picture: Option<(&TextureHandle, Rect)>) {
    const STEPS: u32 = 24;
    painter.rect_filled(area, 0.0, DARK);
    let Some((texture, part)) = picture else {
        return;
    };
    let mut mesh = Mesh::with_texture(texture.id());
    for row in 0..=STEPS {
        for column in 0..=STEPS {
            let at = vec2(column as f32, row as f32) / STEPS as f32;
            let out = (at - vec2(0.5, 0.42)) * vec2(1.22, 1.38);
            let strength = (1.0 - 1.05 * out.length()).clamp(0.1, 1.0).powf(1.25);
            mesh.vertices.push(Vertex {
                pos: area.min + at * area.size(),
                uv: part.min + at * part.size(),
                color: Color32::from_gray((BACKDROP * strength) as u8),
            });
            if row < STEPS && column < STEPS {
                let corner = row * (STEPS + 1) + column;
                let below = corner + STEPS + 1;
                mesh.add_triangle(corner, corner + 1, below);
                mesh.add_triangle(corner + 1, below, below + 1);
            }
        }
    }
    painter.add(mesh);
}

/// まん中から外へ弱くなる `color` の光を、下の色に足す。
pub fn glow(painter: &Painter, center: Pos2, radius: Vec2, color: Color32) {
    const RINGS: u32 = 10;
    const SIDES: u32 = 48;
    let mut mesh = Mesh::default();
    for ring in 0..=RINGS {
        let out = ring as f32 / RINGS as f32;
        let [r, g, b, _] = color.gamma_multiply((1.0 - out * out).powi(2)).to_array();
        for side in 0..SIDES {
            let angle = side as f32 / SIDES as f32 * std::f32::consts::TAU;
            let color = Color32::from_rgba_premultiplied(r, g, b, 0);
            mesh.colored_vertex(center + Vec2::angled(angle) * radius * out, color);
            if ring > 0 {
                let next = (side + 1) % SIDES;
                let (inner, outer) = ((ring - 1) * SIDES, ring * SIDES);
                mesh.add_triangle(inner + side, inner + next, outer + side);
                mesh.add_triangle(inner + next, outer + side, outer + next);
            }
        }
    }
    painter.add(mesh);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_screens_are_enlarged_without_changing_their_dots() {
        let pixels = vec![Color32::RED, Color32::BLUE];
        let image = enlarged(&ColorImage::new([2, 1], pixels));
        assert_eq!(image.size, [960, 480]);
        assert_eq!(image.pixels[479], Color32::RED);
        assert_eq!(image.pixels[480], Color32::BLUE);

        let pixels = (0..6).map(|index| Color32::from_gray(40 * index));
        let small = ColorImage::new([3, 2], pixels.collect());
        let image = enlarged(&small);
        assert_eq!(image.size, [720, 480]);
        for (index, pixel) in image.pixels.iter().enumerate() {
            let (x, y) = (index % 720 / 240, index / 720 / 240);
            assert_eq!(*pixel, small.pixels[y * 3 + x], "{index}");
        }

        let large = ColorImage::filled([640, 481], Color32::RED);
        assert_eq!(enlarged(&large).size, large.size);
    }
}
