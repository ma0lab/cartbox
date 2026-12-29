//! 画面に重ねて出す、小さなメニュー。

use cartbox_core_api::{Button, Buttons};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Sense, Shadow, Stroke,
    StrokeKind, Vec2, vec2,
};

use crate::colors::{FAINT, PANEL, TEXT};
use crate::controls::{is_decided, is_newly_pressed};
use crate::widgets::is_pointed;

const MARGIN: f32 = 8.0;
const ITEM_HEIGHT: f32 = 38.0;
/// 項目の文字の、左右の余白。
const ITEM_PADDING: f32 = 11.0;
/// 画面の端との間に、必ず残すすき間。
const EDGE: f32 = 8.0;

/// 1つの項目の文字と、その右に小さく添える文字。
pub type Item<'a> = (&'a str, &'a str);

pub struct Popup {
    /// 左上の角。画面からはみ出すときは、内側に寄せて出す。
    corner: Pos2,
    selected: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Choose(usize),
    Close,
}

impl Popup {
    pub fn new(corner: Pos2, selected: usize) -> Self {
        Self { corner, selected }
    }

    /// 項目の上に、`draw` で `head` の高さの説明を描いて出す。`pressed` は、新しく押されたボタン。
    pub fn show(
        &mut self,
        context: &egui::Context,
        pressed: Buttons,
        width: f32,
        head: f32,
        items: &[Item],
        draw: impl FnOnce(&Painter, Rect),
    ) -> Option<Change> {
        let screen = context.content_rect();
        let size = vec2(
            width,
            head + items.len() as f32 * ITEM_HEIGHT + 2.0 * MARGIN,
        );
        let area = placed(self.corner, size, screen.shrink(EDGE));
        self.move_selection(pressed, items.len());
        let mut change = None;
        if is_decided(pressed) {
            change = Some(Change::Choose(self.selected));
        }
        let closes = [Button::South, Button::West];
        if closes.iter().any(|button| pressed.is_pressed(*button))
            || is_newly_pressed(context, egui::Key::Escape)
        {
            change = Some(Change::Close);
        }
        let layer = egui::Area::new("popup".into())
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .constrain(false)
            .fade_in(false);
        layer.show(context, |ui| {
            // 後ろの棚を押したことにしないよう、画面全体で受けて、閉じるだけにする。
            let behind = ui.allocate_rect(screen, Sense::CLICK);
            let inside = ui.interact(area, ui.id().with("inside"), Sense::CLICK);
            if behind.clicked() || behind.secondary_clicked() {
                change = Some(Change::Close);
            }
            let painter = ui.painter();
            draw_back(painter, area);
            let (top, rest) = area
                .shrink(MARGIN)
                .split_top_bottom_at_y(area.top() + MARGIN + head);
            draw(painter, top);
            for (index, (text, note)) in items.iter().enumerate() {
                let top = rest.top() + index as f32 * ITEM_HEIGHT;
                let place = rest.with_min_y(top).with_max_y(top + ITEM_HEIGHT);
                let response = ui.interact(place, inside.id.with(index), Sense::CLICK);
                if is_pointed(&response) {
                    self.selected = index;
                }
                if response.clicked() {
                    change = Some(Change::Choose(index));
                }
                if index == self.selected {
                    painter.rect_filled(place, 8.0, TEXT.gamma_multiply(0.12));
                }
                let place = place.shrink2(vec2(ITEM_PADDING, 0.0));
                for (at, align, text, size, color) in [
                    (place.left_center(), Align2::LEFT_CENTER, text, 14.0, TEXT),
                    (
                        place.right_center(),
                        Align2::RIGHT_CENTER,
                        note,
                        12.0,
                        FAINT,
                    ),
                ] {
                    painter.text(at, align, text, FontId::proportional(size), color);
                }
            }
        });
        change
    }

    fn move_selection(&mut self, pressed: Buttons, count: usize) {
        if pressed.is_pressed(Button::Up) {
            self.selected = self.selected.saturating_sub(1);
        } else if pressed.is_pressed(Button::Down) {
            self.selected = (self.selected + 1).min(count - 1);
        }
    }
}

/// `corner` から `size` の大きさで、`screen` に収まるように置いた場所。
pub fn placed(corner: Pos2, size: Vec2, screen: Rect) -> Rect {
    let corner = corner.min(screen.max - size).max(screen.min);
    Rect::from_min_size(corner, size)
}

fn draw_back(painter: &Painter, area: Rect) {
    let radius = CornerRadius::same(14);
    let shadow = Shadow {
        offset: [0, 12],
        blur: 32,
        spread: 0,
        color: Color32::from_black_alpha(150),
    };
    painter.add(shadow.as_shape(area, radius));
    let edge = Stroke::new(1.0, TEXT.gamma_multiply(0.18));
    painter.rect(area, radius, PANEL, edge, StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{RawInput, pos2};

    const ITEMS: [Item; 3] = [("a", ""), ("b", ""), ("c", "")];

    fn show(popup: &mut Popup, pressed: &[Button]) -> Option<Change> {
        let context = egui::Context::default();
        let mut change = None;
        let pressed = Buttons::from_iter(pressed.iter().copied());
        let _ = context.run(RawInput::default(), |context| {
            change = popup.show(context, pressed, 200.0, 0.0, &ITEMS, |_, _| {});
        });
        change
    }

    #[test]
    fn items_are_chosen_with_the_buttons() {
        let mut popup = Popup::new(Pos2::ZERO, 1);
        assert_eq!(show(&mut popup, &[Button::East]), Some(Change::Choose(1)));
        popup.move_selection(Buttons::from_iter([Button::Down]), 3);
        popup.move_selection(Buttons::from_iter([Button::Down]), 3);
        assert_eq!(show(&mut popup, &[Button::Start]), Some(Change::Choose(2)));
        for button in [Button::South, Button::West] {
            assert_eq!(show(&mut popup, &[button]), Some(Change::Close));
        }
        assert_eq!(show(&mut popup, &[]), None);
    }

    #[test]
    fn a_popup_stays_in_the_window() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(540.0, 420.0));
        let size = vec2(300.0, 260.0);
        for corner in [pos2(-5.0, 3.0), pos2(100.0, 100.0), pos2(530.0, 410.0)] {
            assert!(screen.contains_rect(placed(corner, size, screen)));
        }
        let inside = pos2(100.0, 100.0);
        assert_eq!(placed(inside, size, screen).min, inside);
    }
}
