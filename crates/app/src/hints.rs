//! 画面に出す、キーとゲームパッドのボタンの案内。

use cartbox_core_api::Button;
use cartbox_text::text;
use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, vec2,
};

use crate::colors::{FAINT, FLOOR, INK, TEXT};
use crate::mapping::Mapping;
use crate::widgets::text_width;

const SIZE: f32 = 12.0;
const CAP_HEIGHT: f32 = 19.0;
/// キーの形の、文字の左右の余白。
const CAP_PADDING: f32 = 6.0;
const GAP: f32 = 5.0;
/// 案内と案内の間。
const SPACE: f32 = 22.0;
/// [`Footer`] の左右の余白。
pub const MARGIN: f32 = 26.0;

const CAP: Color32 = Color32::from_rgb(0xE6, 0xE8, 0xEE);
const CAP_EDGE: Color32 = Color32::from_rgb(0x8A, 0x90, 0xA0);
/// ゲームパッドのボタン。
const PAD: Color32 = Color32::from_rgb(0x12, 0x14, 0x1A);
const PAD_EDGE: Color32 = Color32::from_rgb(0x62, 0x69, 0x7C);

/// 押すもの。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cap {
    /// キーボードのキー。
    Key(&'static str),
    /// ゲームパッドのボタン。割り当てる前の、実際に押すもの。
    Pad(Button),
}

impl Cap {
    /// `button` の働きをするもの。ゲームパッドの割り当てが無ければ、キーボードの `key` にする。
    pub fn of(button: Button, key: &'static str, gamepad: Option<&Mapping>) -> Self {
        match gamepad {
            Some(mapping) => Self::Pad(mapping.source(button)),
            None => Self::Key(key),
        }
    }

    fn text(self) -> &'static str {
        match self {
            Self::Key(name) => name,
            Self::Pad(button) => match button {
                Button::South => "A",
                Button::East => "B",
                Button::West => "X",
                Button::North => "Y",
                Button::L1 => "LB",
                Button::R1 => "RB",
                Button::L2 => "LT",
                Button::R2 => "RT",
                Button::L3 => "LS",
                Button::R3 => "RS",
                Button::Start => text!("pad.menu"),
                Button::Select => text!("pad.view"),
                _ => text!("pad.dpad"),
            },
        }
    }

    pub fn size(self, painter: &egui::Painter) -> Vec2 {
        let width = text_width(painter, self.text(), SIZE) + 2.0 * CAP_PADDING;
        vec2(width.max(CAP_HEIGHT), CAP_HEIGHT)
    }

    /// `center` をまん中にして出す。
    pub fn draw(self, painter: &egui::Painter, center: Pos2) {
        let rect = Rect::from_center_size(center, self.size(painter));
        let (radius, fill, edge, ink) = match self {
            Self::Key(_) => (5.0, CAP, CAP_EDGE, INK),
            // 色は、実物のボタンの文字に合わせる。
            Self::Pad(button) => {
                let ink = match button {
                    Button::South => Color32::from_rgb(0x7F, 0xD0, 0x5A),
                    Button::East => Color32::from_rgb(0xF2, 0x6B, 0x62),
                    Button::West => Color32::from_rgb(0x5C, 0xA8, 0xF2),
                    Button::North => Color32::from_rgb(0xF4, 0xC6, 0x45),
                    _ => TEXT,
                };
                (CAP_HEIGHT / 2.0, PAD, PAD_EDGE, ink)
            }
        };
        let edge = Stroke::new(1.0, edge);
        painter.rect(rect, radius, fill, edge, StrokeKind::Inside);
        let font = FontId::proportional(SIZE);
        painter.text(center, Align2::CENTER_CENTER, self.text(), font, ink);
    }
}

/// 押すものと、それでできること。
pub struct Hint<'a> {
    pub caps: &'a [Cap],
    pub text: &'static str,
}

impl Hint<'_> {
    pub fn width(&self, painter: &egui::Painter) -> f32 {
        let caps = self.caps.iter();
        let caps: f32 = caps.map(|cap| cap.size(painter).x + GAP).sum();
        caps + text_width(painter, self.text, SIZE)
    }

    /// `left` を左の端、上下のまん中にして出す。
    pub fn draw(&self, painter: &egui::Painter, left: Pos2, color: Color32) {
        let mut left = left;
        for cap in self.caps {
            let width = cap.size(painter).x;
            cap.draw(painter, left + vec2(width / 2.0, 0.0));
            left.x += width + GAP;
        }
        let font = FontId::proportional(SIZE);
        painter.text(left, Align2::LEFT_CENTER, self.text, font, color);
    }
}

/// 画面の下の端に、左から並べる案内と、右の端に出す「もどる」。
pub struct Footer<'a> {
    ui: &'a Ui,
    area: Rect,
    /// 次の案内の、左の端。
    left: Pos2,
}

impl<'a> Footer<'a> {
    pub fn new(ui: &'a Ui, area: Rect) -> Self {
        ui.painter().rect_filled(area, 0.0, FLOOR);
        Self {
            ui,
            area,
            left: area.left_center() + vec2(MARGIN, 0.0),
        }
    }

    pub fn add(&mut self, caps: &[Cap], text: &'static str) {
        let hint = Hint { caps, text };
        hint.draw(self.ui.painter(), self.left, FAINT);
        self.left.x += hint.width(self.ui.painter()) + SPACE;
    }

    /// 押せる案内を足し、クリックされたかを返す。
    pub fn add_button(&mut self, caps: &[Cap], text: &'static str) -> bool {
        let hint = Hint { caps, text };
        let left = self.left;
        let right = left.x + hint.width(self.ui.painter());
        self.left.x = right + SPACE;
        self.show_button(self.area.with_min_x(left.x).with_max_x(right), left, &hint)
    }

    /// 右の端に、前に戻る案内を出し、クリックされたかを返す。
    pub fn show_back(&self, text: &'static str, gamepad: Option<&Mapping>) -> bool {
        let caps = [Cap::of(Button::South, "Z", gamepad)];
        let hint = Hint { caps: &caps, text };
        let place = back_place(self.area, hint.width(self.ui.painter()));
        self.show_button(place, place.left_center() + vec2(MARGIN, 0.0), &hint)
    }

    fn show_button(&self, place: Rect, left: Pos2, hint: &Hint<'_>) -> bool {
        let id = self.ui.id().with(("hint", hint.text));
        let response = self.ui.interact(place, id, Sense::CLICK);
        let ink = if response.hovered() { TEXT } else { FAINT };
        hint.draw(self.ui.painter(), left, ink);
        response.clicked()
    }
}

/// 「もどる」を押せる範囲。`width` は、その文字の幅。
pub fn back_place(area: Rect, width: f32) -> Rect {
    area.with_min_x(area.right() - width - 2.0 * MARGIN)
}
