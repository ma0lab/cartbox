//! 棚のディスクに添える、何枚組かの印。

use cartbox_text::text;
use eframe::egui::{Painter, Rect, Stroke, StrokeKind, pos2, vec2};
use serde::{Deserialize, Serialize};

use crate::colors::{PANEL, TEXT};
use crate::icons::Icon;
use crate::widgets::{draw_text, text_width};

const HEIGHT: f32 = 23.0;
const PADDING: f32 = 8.0;
/// 絵の幅と、絵と枚数の間。
const PICTURE: f32 = 13.0;
const SPACE: f32 = 5.0;
const TEXT_SIZE: f32 = 12.5;
/// ディスクの右上の角から、外へはみ出す長さ。
const OUTSIDE: [f32; 2] = [13.0, 9.0];

/// 印に出すもの。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscMark {
    #[default]
    Both,
    Picture,
    Count,
}

impl DiscMark {
    pub const ALL: [Self; 3] = [Self::Both, Self::Picture, Self::Count];

    pub fn name(self) -> &'static str {
        match self {
            Self::Both => text!("settings.mark_both"),
            Self::Picture => text!("settings.mark_picture"),
            Self::Count => text!("settings.mark_count"),
        }
    }

    /// `disc` にあるディスクの右上に、`count` 枚組の印を描く。
    pub fn draw(self, painter: &Painter, disc: Rect, count: usize) {
        let text = match self {
            Self::Both => count.to_string(),
            Self::Picture => String::new(),
            Self::Count => format!("×{count}"),
        };
        let picture = if self == Self::Count { 0.0 } else { PICTURE };
        let written = match text.is_empty() {
            true => 0.0,
            false => text_width(painter, &text, TEXT_SIZE),
        };
        let space = if self == Self::Both { SPACE } else { 0.0 };
        let size = vec2(2.0 * PADDING + picture + space + written, HEIGHT);
        let corner = disc.right_top() + vec2(OUTSIDE[0] - size.x, -OUTSIDE[1]);
        let area = Rect::from_min_size(corner, size);
        painter.rect_filled(area, HEIGHT / 2.0, PANEL);
        let edge = Stroke::new(1.0, TEXT.gamma_multiply(0.35));
        painter.rect_stroke(area, HEIGHT / 2.0, edge, StrokeKind::Inside);
        let middle = area.center().y;
        if picture > 0.0 {
            let center = pos2(area.left() + PADDING + picture / 2.0, middle);
            Icon::Stack.draw(painter, center, picture / 2.0, TEXT);
        }
        if written > 0.0 {
            let center = pos2(area.right() - PADDING - written / 2.0, middle);
            draw_text(painter, center, &text, TEXT_SIZE, TEXT);
        }
    }
}
