//! 遊んでいる間に、ゲームの画面を囲む本体。色の付いた面と、画面の手前の黒いガラスを描く。

use eframe::egui::{
    Color32, Context, Id, Mesh, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2, pos2, vec2,
};

use crate::scenery::{gradient, rounded_gradient};
use crate::widgets::{draw_lamp, emblem};

/// ガラスと、ウィンドウの端との間。
const OUTSIDE: f32 = 6.0;
/// ガラスのまわりの段の幅。
const RIM: f32 = 5.0;
const CORNER: f32 = 22.0;
/// ガラスの端から画面までの、左右の余白。
const SIDE: f32 = 24.0;
/// 上下の余白。下には、ランプと文字が入る。高さに余りがあれば、広いほうを使う。
const NARROW: [f32; 2] = [16.0, 34.0];
const WIDE: [f32; 2] = [24.0, 46.0];
/// 広い余白を使うのに要る余り。
const SPARE: f32 = 60.0;
/// 余りが大きいときに、下に音の穴が入るよう、上に寄せる長さ。
const RAISED: f32 = 11.0;

/// 音の穴の、数・間隔・傾きと、穴を置くのに要る広さ（下と右）。
const HOLES: usize = 6;
const HOLE_STEP: f32 = 17.0;
const HOLE: Vec2 = vec2(9.0, -17.0);
const HOLE_SPACE: Vec2 = vec2(150.0, 70.0);
/// 上の部品との合わせ目の高さと、合わせ目を出すのに要る広さ。
const SEAM: f32 = 46.0;
const SEAM_SPACE: f32 = 64.0;

const GLASS: [Color32; 2] = [
    Color32::from_rgb(0x1C, 0x1D, 0x23),
    Color32::from_rgb(0x0C, 0x0D, 0x11),
];
const LAMP: Color32 = Color32::from_rgb(0xFF, 0x4C, 0x40);
const ENGRAVED: Color32 = Color32::from_gray(0x82);
/// 選んだ色に混ぜる黒と、上の端・まん中・下の端で、それを混ぜる割合。
const NIGHT: Color32 = Color32::from_rgb(0x08, 0x08, 0x0C);
const DEPTHS: [f32; 3] = [0.44, 0.60, 0.80];

/// 色を変えるのにかける秒数。
const FADE: f32 = 0.15;

/// `area` の中で、画面に使える広さ。
pub fn room(area: Rect) -> Vec2 {
    let [above, below] = NARROW;
    area.shrink(OUTSIDE).size() - vec2(2.0 * SIDE, above + below)
}

/// 大きさが `screen` の画面を囲むガラスの場所と、その中の、画面のまん中。
pub fn place(area: Rect, screen: Vec2) -> (Rect, Pos2) {
    let spare = |margins: [f32; 2]| area.height() - screen.y - margins[0] - margins[1];
    let is_roomy = spare(WIDE) >= SPARE;
    let [above, below] = if is_roomy { WIDE } else { NARROW };
    let raised = if is_roomy { RAISED } else { 0.0 };
    let size = screen + vec2(2.0 * SIDE, above + below);
    let glass = Rect::from_center_size(area.center() - vec2(0.0, raised), size);
    let center = glass.center_top() + vec2(0.0, above + screen.y / 2.0);
    (glass, center)
}

/// ガラスが、まわりの段も含めて `area` に収まるか。
pub fn fits(glass: Rect, area: Rect) -> bool {
    area.contains_rect(glass.expand(RIM))
}

/// 選んだ色を、だんだん変わるようにしたもの。
pub fn faded(context: &Context, color: Color32) -> Color32 {
    let [r, g, b, _] = color.to_array();
    let channels = [("red", r), ("green", g), ("blue", b)].map(|(name, value)| {
        let id = Id::new("casing").with(name);
        context.animate_value_with_time(id, f32::from(value), FADE) as u8
    });
    Color32::from_rgb(channels[0], channels[1], channels[2])
}

/// 遊んでいて目に入りすぎないよう、暗く落ち着かせた色。上の端・まん中・下の端。
fn tones(color: Color32) -> [Color32; 3] {
    let gray = Color32::from_gray((color.intensity() * 255.0) as u8);
    let calm = color.lerp_to_gamma(gray, 0.12);
    DEPTHS.map(|depth| calm.lerp_to_gamma(NIGHT, depth))
}

/// 本体の面を、`area` いっぱいに描く。`glass` は、遊んでいるときのガラスの場所。
pub fn draw_body(painter: &Painter, area: Rect, glass: Rect, color: Color32) {
    let [top, middle, bottom] = tones(color);
    let (upper, lower) = area.split_top_bottom_at_y(area.center().y);
    gradient(painter, upper, top, middle);
    gradient(painter, lower, middle, bottom);
    // 左右の端の丸み。
    const ROUND: f32 = 34.0;
    let shade = Color32::from_black_alpha(120);
    let mut mesh = Mesh::default();
    for (edge, inward) in [(area.left(), ROUND), (area.right(), -ROUND)] {
        let first = mesh.vertices.len() as u32;
        for (x, color) in [(edge, shade), (edge + inward, Color32::TRANSPARENT)] {
            mesh.colored_vertex(pos2(x, area.top()), color);
            mesh.colored_vertex(pos2(x, area.bottom()), color);
        }
        mesh.add_triangle(first, first + 1, first + 2);
        mesh.add_triangle(first + 1, first + 2, first + 3);
    }
    painter.add(mesh);

    let shine = Color32::from_white_alpha(26);
    if glass.top() - area.top() > SEAM_SPACE {
        let seam = area.with_min_y(area.top() + SEAM);
        for (y, height, color) in [
            (0.0, 1.5, Color32::from_black_alpha(110)),
            (1.5, 1.0, shine),
        ] {
            let line = seam.with_min_y(seam.top() + y);
            painter.rect_filled(line.with_max_y(line.top() + height), 0.0, color);
        }
    }
    let space = area.right_bottom() - glass.right_bottom();
    let holes = if space.x > HOLE_SPACE.x {
        Some(area.right_bottom() - vec2(HOLE_SPACE.x, 62.0))
    } else if space.y > HOLE_SPACE.y {
        let middle = (glass.bottom() + RIM + area.bottom()) / 2.0;
        Some(pos2(glass.right() - 118.0, middle))
    } else {
        None
    };
    if let Some(first) = holes {
        let dark = bottom.lerp_to_gamma(Color32::BLACK, 0.6);
        for index in 0..HOLES {
            let center = first + vec2(HOLE_STEP * index as f32, 0.0);
            for (shift, color) in [(1.0, shine), (0.0, dark)] {
                let center = center + Vec2::splat(shift);
                let ends = [center - HOLE, center + HOLE];
                painter.line_segment(ends, Stroke::new(6.0, color));
            }
        }
    }
}

/// 画面の下に敷く、黒いガラスを描く。文字は、`engraving` の濃さで出す。
pub fn draw_glass(
    painter: &Painter,
    glass: Rect,
    screen: Rect,
    color: Color32,
    engraving: f32,
    is_on: bool,
) {
    let [_, middle, _] = tones(color);
    let rim = glass.expand(RIM);
    let shine = Color32::from_white_alpha(34);
    painter.rect_filled(rim.translate(vec2(0.0, 1.5)), CORNER + RIM, shine);
    let edge = middle.lerp_to_gamma(Color32::BLACK, 0.5);
    painter.rect_filled(rim, CORNER + RIM, edge);
    rounded_gradient(painter, glass, CORNER, GLASS[0], GLASS[1]);
    let outline = Stroke::new(1.0, GLASS[0].lerp_to_gamma(GLASS[1], 0.5));
    painter.rect_stroke(glass, CORNER, outline, StrokeKind::Inside);
    painter.rect_filled(screen.expand(3.0), 6.0, Color32::BLACK);

    let caption = caption(glass, screen);
    let lamp = pos2(screen.left() + 8.0, caption.y);
    draw_lamp(painter, lamp, is_on.then_some(LAMP));
    // 大きさを少しずつ変えると、大きさごとに字の絵がたまるので、2通りにする。
    let is_roomy = glass.bottom() - screen.bottom() > (NARROW[1] + WIDE[1]) / 2.0;
    let text = emblem(painter, if is_roomy { 14.0 } else { 12.0 });
    let corner = caption - text.size() / 2.0;
    let ink = ENGRAVED.gamma_multiply(engraving);
    painter.galley_with_override_text_color(corner, text, ink);
}

/// 画面の下の、文字を出す所のまん中。
pub fn caption(glass: Rect, screen: Rect) -> Pos2 {
    pos2(
        glass.center().x,
        (screen.bottom() + glass.bottom()) / 2.0 + 1.0,
    )
}

/// 画面の上に重ねる、ガラスのごく薄い映り込み。
pub fn draw_reflection(painter: &Painter, glass: Rect) {
    let mut mesh = Mesh::default();
    for (x, y, alpha) in [
        (0.0, 0.0, 13),
        (0.34, 0.0, 5),
        (0.24, 1.0, 5),
        (0.0, 1.0, 13),
    ] {
        let at = glass.lerp_inside(vec2(x, y));
        mesh.colored_vertex(at, Color32::from_white_alpha(alpha));
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glass_surrounds_the_screen_in_any_window() {
        for window in [crate::MIN_SIZE, crate::SIZE, [1440.0, 900.0]] {
            let area = Rect::from_min_size(Pos2::ZERO, window.into());
            // 横長・ほぼ正方形の画面を、入る一番大きい大きさにする。
            for shape in [vec2(240.0, 160.0), vec2(160.0, 144.0), vec2(320.0, 240.0)] {
                let room = room(area);
                let size = shape * (room / shape).min_elem();
                let (glass, center) = place(area, size);
                assert!(fits(glass, area), "{window:?} {shape:?}");
                let screen = Rect::from_center_size(center, size);
                assert!(glass.contains_rect(screen));
                assert!(screen.bottom() + 24.0 < glass.bottom());
                assert!(caption(glass, screen).y < glass.bottom() - 8.0);
            }
        }
    }

    #[test]
    fn every_color_is_darker_than_chosen() {
        for shell in &crate::looks::COLORS {
            for tone in tones(shell.body) {
                assert!(tone.intensity() < shell.body.intensity(), "{}", shell.name);
            }
        }
    }
}
