//! ディスクの絵。長さは、半径を1とした割合で書く。

use eframe::egui::{
    Color32, ColorImage, Mesh, Painter, Pos2, Rect, Shape, Stroke, TextureHandle, Vec2, vec2,
};

use crate::looks::Shell;

/// 穴の端・透明な部分の端・絵を印刷できる部分の始まり。
const HOLE: f32 = 0.14;
const CLEAR: f32 = 0.20;
const HUB: f32 = 0.33;
const PRINT: f32 = 0.36;
/// 印刷した絵の、外側の端。
const PRINT_END: f32 = 0.97;
const PLASTIC: Color32 = Color32::from_rgb(0xC8, 0xCC, 0xD6);
/// 光の筋の向き（ラジアン）。
const SHINE: f32 = 0.9;

/// 銀色の面に光の筋と虹が出ているディスク。1ミリを `density` ドットで描く。
pub fn render(size: Vec2, shell: &Shell, density: f32) -> ColorImage {
    let [width, height] = [size.x, size.y].map(|length| (length * density).ceil() as usize);
    let radius = size.min_elem() * density / 2.0;
    let center = size * density / 2.0;
    let pixels = (0..width * height)
        .map(|index| {
            let at = vec2((index % width) as f32 + 0.5, (index / width) as f32 + 0.5) - center;
            pixel(at, radius, shell.body)
        })
        .collect();
    ColorImage::new([width, height], pixels)
}

/// まん中から `at` ドット離れた点の色。
fn pixel(at: Vec2, radius: f32, body: Color32) -> Color32 {
    let distance = at.length();
    let reach = distance / radius;
    // 1ドットの幅でなめらかに切りかわる、円の内側の割合。
    let inside = |edge: f32| (edge * radius - distance + 0.5).clamp(0.0, 1.0);
    let line = |edge: f32| (1.0 - (edge * radius - distance).abs()).max(0.0);

    let metal = 1.0 - inside(CLEAR);
    let mut color = surface(at.angle(), reach, body).gamma_multiply(metal);
    color = over(color, PLASTIC, 0.35 * inside(HUB));
    color = over(color, Color32::BLACK, 0.24 * line(PRINT));
    color = over(color, Color32::WHITE, 0.45 * line(1.0 - 1.0 / radius));
    color = color.gamma_multiply(1.0 - inside(HOLE));
    color = over(color, Color32::WHITE, 0.4 * line(HOLE));
    color.gamma_multiply(inside(1.0))
}

/// `color` の上に、`top` を `alpha` の濃さで重ねる。
fn over(color: Color32, top: Color32, alpha: f32) -> Color32 {
    color.blend(top.gamma_multiply(alpha))
}

/// 面の色。まん中をはさんで向かい合う、2本の光の筋が出る。
fn surface(angle: f32, reach: f32, body: Color32) -> Color32 {
    let angle = angle - SHINE;
    let peak = |shift: f32, width: f32| (-((angle - shift).sin() / width).powi(2)).exp();
    let shade = 0.94 + 0.12 * (2.0 * (angle + SHINE)).cos();
    let shine = 0.36 * peak(0.0, 0.16);
    // 虹は、外側ほど筋から離れる。
    let rainbow = |shift: f32| 0.17 * peak(shift + 0.1 * reach, 0.13);
    let [r, g, b, _] = body.to_array().map(|channel| f32::from(channel) / 255.0);
    let color = [(r, 0.42), (g, 0.24), (b, -0.32)].map(|(channel, shift)| {
        let value = channel * shade + shine + rainbow(shift);
        (255.0 * value).clamp(0.0, 255.0) as u8
    });
    Color32::from_rgb(color[0], color[1], color[2])
}

/// [`render`] の絵を、`angle` だけ回して描く。
pub fn draw(painter: &Painter, area: Rect, picture: &TextureHandle, angle: f32) {
    let mut mesh = Mesh::with_texture(picture.id());
    mesh.add_rect_with_uv(area, crate::widgets::WHOLE, Color32::WHITE);
    mesh.rotate(eframe::egui::emath::Rot2::from_angle(angle), area.center());
    painter.add(mesh);
}

/// ディスクの表に、`picture` の `part` の範囲を印刷する。
pub fn draw_print(
    painter: &Painter,
    area: Rect,
    picture: &TextureHandle,
    part: Rect,
    tint: Color32,
) {
    const STEPS: u32 = 96;
    let radius = area.width() / 2.0;
    let mut mesh = Mesh::with_texture(picture.id());
    for step in 0..=STEPS {
        let direction = Vec2::angled(step as f32 / STEPS as f32 * std::f32::consts::TAU);
        for reach in [PRINT, PRINT_END] {
            let offset = direction * reach;
            let uv: Pos2 = part.lerp_inside(vec2(0.5, 0.5) + offset / 2.0);
            mesh.vertices.push(eframe::egui::epaint::Vertex {
                pos: area.center() + offset * radius,
                uv,
                color: tint,
            });
        }
        if step < STEPS {
            let first = 2 * step;
            mesh.add_triangle(first, first + 1, first + 2);
            mesh.add_triangle(first + 1, first + 3, first + 2);
        }
    }
    painter.add(Shape::mesh(mesh));
    let edge = Stroke::new(
        1.0,
        Color32::from_white_alpha(70).gamma_multiply_u8(tint.a()),
    );
    for reach in [PRINT, PRINT_END] {
        painter.circle_stroke(area.center(), reach * radius, edge);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::looks::COLORS;

    #[test]
    fn a_disc_is_round_and_has_a_hole() {
        let image = render(Vec2::splat(50.0), &COLORS[0], 4.0);
        assert_eq!(image.size, [200, 200]);
        let alpha = |x: usize, y: usize| image.pixels[y * 200 + x].a();
        assert_eq!(alpha(1, 1), 0);
        assert_eq!(alpha(100, 100), 0);
        assert_eq!(alpha(100, 20), 255);
        assert_eq!(alpha(20, 100), 255);
        // 穴のまわりは、向こうが透ける。
        assert!((1..255).contains(&alpha(100 + 17, 100)));
    }
}
