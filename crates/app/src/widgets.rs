//! いくつかの画面で共通の、描くための部品。

use std::sync::Arc;

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{
    Align, Align2, Color32, FontId, Galley, Painter, Pos2, Rect, Response, Shape, Stroke,
    TextureFilter, TextureOptions, Vec2, pos2, vec2,
};

use crate::colors::{AMBER, INK, TEXT};
use crate::scenery::glow;

/// 絵の全体。
pub const WHOLE: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
/// 大きい画像を縮めて出しても、ざらつかないようにする。
pub const SMOOTH: TextureOptions =
    TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));

/// 白い丸ボタンの背景。
pub fn draw_white_button(painter: &Painter, area: Rect, is_hovered: bool) {
    let fill = if is_hovered {
        TEXT.gamma_multiply(0.85)
    } else {
        Color32::WHITE
    };
    painter.rect_filled(area, area.height() / 2.0, fill);
}

/// マウスを動かして乗せたか。動かしていないマウスが、キーで選んだものを変えないようにする。
pub fn is_pointed(response: &Response) -> bool {
    let moved = response.ctx.input(|input| input.pointer.delta());
    response.hovered() && moved != Vec2::ZERO
}

/// `center` をまん中にして、文字を出す。
pub fn draw_text(painter: &Painter, center: Pos2, text: &str, size: f32, color: Color32) {
    let font = FontId::proportional(size);
    painter.text(center, Align2::CENTER_CENTER, text, font, color);
}

/// `text` を1行で出すときの幅。
pub fn text_width(painter: &Painter, text: &str, size: f32) -> f32 {
    let font = FontId::proportional(size);
    let galley = painter.layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER);
    galley.size().x
}

/// 入りきらない分を「…」にした文字。`align` は、左右のどこに揃えるか。
pub fn elided(
    painter: &Painter,
    text: String,
    font: FontId,
    color: Color32,
    width: f32,
    rows: usize,
    align: Align,
) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(text, TextFormat::simple(font, color));
    job.wrap = TextWrapping {
        max_rows: rows,
        // 2行以上に分けるときは、単語の切れ目を優先する。
        break_anywhere: rows == 1,
        ..TextWrapping::truncate_at_width(width)
    };
    job.break_on_newline = rows > 1;
    job.halign = align;
    painter.layout_job(job)
}

/// [`elided`] の1行の文字を、上下のまん中を `at` に合わせて出す。`at` の左右の位置は、`align` で揃える所。
pub fn draw_elided(
    painter: &Painter,
    at: Pos2,
    text: &str,
    size: f32,
    color: Color32,
    width: f32,
    align: Align,
) {
    let font = FontId::proportional(size);
    let galley = elided(painter, text.to_owned(), font, color, width, 1, align);
    let corner = pos2(at.x, at.y - galley.size().y / 2.0);
    painter.galley(corner, galley, color);
}

/// 気をつけてほしいことの印。黄色い三角に「!」。
pub fn draw_warning(painter: &Painter, center: Pos2, radius: f32) {
    let at = |x: f32, y: f32| center + vec2(x, y) * radius;
    let corners = vec![at(0.0, -1.0), at(1.08, 0.85), at(-1.08, 0.85)];
    // 縁も塗って、角を丸くする。
    let edge = Stroke::new(radius * 0.25, AMBER);
    painter.add(Shape::convex_polygon(corners, AMBER, edge));
    let mark = Stroke::new(radius * 0.2, INK);
    painter.line_segment([at(0.0, -0.35), at(0.0, 0.25)], mark);
    painter.circle_filled(at(0.0, 0.55), radius * 0.12, INK);
}

/// ゲーム機の本体のランプ。`light` は、点いているときの色で、消えていれば `None`。
pub fn draw_lamp(painter: &Painter, center: Pos2, light: Option<Color32>) {
    const OFF: Color32 = Color32::from_rgb(0x5A, 0x5F, 0x6D);
    painter.circle_filled(center, 5.5, Color32::from_black_alpha(150));
    let bulb = light.map_or(OFF, |light| {
        let light = light.lerp_to_gamma(Color32::WHITE, 0.25);
        glow(
            painter,
            center,
            Vec2::splat(15.0),
            light.gamma_multiply(0.55),
        );
        light.lerp_to_gamma(Color32::WHITE, 0.3)
    });
    painter.circle_filled(center, 3.6, bulb);
}

/// カセットとゲーム機の本体に書く、このアプリの名前。色は、描くときに決める。
pub fn emblem(painter: &Painter, height: f32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    let format = TextFormat {
        font_id: FontId::proportional(height),
        extra_letter_spacing: 0.22 * height,
        color: Color32::PLACEHOLDER,
        ..Default::default()
    };
    job.append("CARTBOX", 0.0, format);
    painter.layout_job(job)
}
