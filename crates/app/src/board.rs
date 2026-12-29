//! 棚の一覧の、棚板。1段ごとに、奥の壁と、カセットを立てる板を描く。

use std::f32::consts::TAU;

use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, Stroke, vec2};

use crate::scenery::{blend, gradient};

/// 板の、手前の面と上の面の高さ。名前は、手前の面に書く。
pub const FACE: f32 = 36.0;
const TOP: f32 = 13.0;
/// 段の下の端から、カセットの下の端までの高さ。
pub const FLOOR: f32 = FACE + 7.0;
/// 上の段の板の影の長さ。
const SHADE: f32 = 14.0;

const WALL: [Color32; 2] = [
    Color32::from_rgb(0x0C, 0x0E, 0x14),
    Color32::from_rgb(0x1B, 0x1F, 0x2A),
];
const TOP_COLORS: [Color32; 2] = [
    Color32::from_rgb(0x2A, 0x2F, 0x3C),
    Color32::from_rgb(0x4A, 0x51, 0x64),
];
const FACE_COLORS: [Color32; 2] = [
    Color32::from_rgb(0x35, 0x3B, 0x4A),
    Color32::from_rgb(0x20, 0x24, 0x2F),
];
const EDGE: Color32 = Color32::from_rgb(0x7D, 0x85, 0x9B);

/// `row` に、1段を描く。
pub fn draw(painter: &Painter, row: Rect) {
    let (rest, face) = row.split_top_bottom_at_y(row.bottom() - FACE);
    let (wall, top) = rest.split_top_bottom_at_y(rest.bottom() - TOP);
    for (area, [from, to]) in [(wall, WALL), (top, TOP_COLORS), (face, FACE_COLORS)] {
        gradient(painter, area, from, to);
    }
    let shade = wall.with_max_y(wall.top() + SHADE);
    gradient(
        painter,
        shade,
        Color32::from_black_alpha(150),
        Color32::TRANSPARENT,
    );
    painter.rect_filled(face.with_max_y(face.top() + 1.0), 0.0, EDGE);
}

/// `floor` をまん中にして、幅 `width` のものが板に落とす影を描く。外側ほど薄い、つぶれた円にする。
pub fn draw_shadow(painter: &Painter, floor: Pos2, width: f32) {
    const EDGES: u32 = 32;
    const HEIGHT: f32 = 6.0;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(floor, Color32::from_black_alpha(210));
    for edge in 0..EDGES {
        let angle = TAU * edge as f32 / EDGES as f32;
        let place = floor + vec2(angle.cos() * width / 2.0, angle.sin() * HEIGHT);
        mesh.colored_vertex(place, Color32::TRANSPARENT);
        mesh.add_triangle(0, 1 + edge, 1 + (edge + 1) % EDGES);
    }
    painter.add(mesh);
}

/// 棚の端 `side` を暗くして、続きがある向きの矢印を出す。
pub fn draw_side(painter: &Painter, side: Rect, is_right: bool, is_hovered: bool) {
    let dark = Color32::from_rgba_unmultiplied(0x0A, 0x0C, 0x12, 225);
    let (left, right) = if is_right {
        (Color32::TRANSPARENT, dark)
    } else {
        (dark, Color32::TRANSPARENT)
    };
    blend(painter, side, [left, right, left, right]);

    let forward = if is_right { 1.0 } else { -1.0 };
    let middle = (side.top() + side.bottom() - FACE - TOP) / 2.0;
    let center = Pos2::new(side.center().x + 4.0 * forward, middle);
    let fill = if is_hovered { 0x5C } else { 0x3A };
    painter.circle_filled(center, 14.0, Color32::from_gray(fill).gamma_multiply(0.95));
    let stroke = Stroke::new(
        2.0,
        Color32::from_gray(if is_hovered { 0xFF } else { 0xD8 }),
    );
    let tip = center + vec2(2.5 * forward, 0.0);
    for y in [-5.0, 5.0] {
        painter.line_segment([tip, tip + vec2(-5.0 * forward, y)], stroke);
    }
}
