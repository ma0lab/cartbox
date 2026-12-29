//! 設定の画面の中の、ログの一覧。

use cartbox_core_api::{Button, Buttons};
use cartbox_text::{get, text};
use eframe::egui::{Align, Align2, Color32, FontId, Painter, Rect, Sense, Ui, pos2, vec2};

use crate::colors::{FAINT, TEXT};
use crate::journal::{Entry, Journal, Kind};
use crate::widgets::{draw_elided, draw_text, text_width};

/// タブの名前のキーと、出すもの。
const TABS: [(&str, &[Kind]); 5] = [
    (
        "log.all",
        &[
            Kind::Game,
            Kind::Action,
            Kind::Save,
            Kind::Notice,
            Kind::Error,
        ],
    ),
    ("log.problems", &[Kind::Notice, Kind::Error]),
    ("log.games", &[Kind::Game]),
    ("log.actions", &[Kind::Action]),
    ("log.saves", &[Kind::Save]),
];
const TAB_HEIGHT: f32 = 32.0;
const TAB_PADDING: f32 = 12.0;
/// タブと一覧の間。
const GAP: f32 = 10.0;

const LINE_HEIGHT: f32 = 32.0;
const DETAIL_HEIGHT: f32 = 21.0;
const DETAIL_MARGIN: f32 = 8.0;
/// 詳しいことの箱の下のすき間。
const DETAIL_GAP: f32 = 6.0;
/// 種類と文字の、左の端からの長さ。
const KIND_LEFT: f32 = 78.0;
const TEXT_LEFT: f32 = 134.0;
const PADDING: f32 = 10.0;
/// 上下を1回押して動く長さ。
const STEP: f32 = 3.0 * LINE_HEIGHT;

const NOTICE: Color32 = Color32::from_rgb(0xFF, 0xCF, 0x70);
const ERROR: Color32 = Color32::from_rgb(0xFF, 0x8D, 0x84);
const DETAIL_BACK: Color32 = Color32::from_rgb(0x0C, 0x0E, 0x14);

#[derive(Default)]
pub struct LogView {
    tab: usize,
    /// 一番新しいものから、上へ動かした長さ。
    scroll: f32,
}

impl LogView {
    pub fn press(&mut self, pressed: Buttons) {
        if pressed.is_pressed(Button::Left) {
            self.open(self.tab.saturating_sub(1));
        }
        if pressed.is_pressed(Button::Right) {
            self.open((self.tab + 1).min(TABS.len() - 1));
        }
        if pressed.is_pressed(Button::Up) {
            self.scroll += STEP;
        }
        if pressed.is_pressed(Button::Down) {
            self.scroll -= STEP;
        }
    }

    fn open(&mut self, tab: usize) {
        if self.tab != tab {
            *self = Self { tab, scroll: 0.0 };
        }
    }

    pub fn show(&mut self, ui: &Ui, area: Rect, journal: &Journal) {
        let (tabs, list) = area.split_top_bottom_at_y(area.top() + TAB_HEIGHT);
        self.show_tabs(ui, tabs);
        let list = list.with_min_y(list.top() + GAP);
        journal.read(|entries| {
            let kinds = TABS[self.tab].1;
            let entries = entries.iter().filter(|entry| kinds.contains(&entry.kind));
            self.show_entries(ui, list, entries);
        });
    }

    fn show_entries<'a>(
        &mut self,
        ui: &Ui,
        list: Rect,
        entries: impl Iterator<Item = &'a Entry> + Clone,
    ) {
        let painter = ui.painter().with_clip_rect(list);
        let total: f32 = entries.clone().map(height).sum();
        if total == 0.0 {
            let center = pos2(list.center().x, list.top() + 60.0);
            draw_text(&painter, center, text!("log.empty"), 14.0, FAINT);
            return;
        }
        let hovered = ui.interact(list, ui.id().with("log"), Sense::hover());
        if hovered.hovered() {
            self.scroll += ui.input(|input| input.smooth_scroll_delta.y);
        }
        self.scroll = self.scroll.clamp(0.0, (total - list.height()).max(0.0));
        // 入りきるときは上から、入りきらないときは、一番新しいものが下に来るように並べる。
        let mut top = if total <= list.height() {
            list.top()
        } else {
            list.bottom() - total + self.scroll
        };
        for entry in entries {
            let place = list.with_min_y(top).with_max_y(top + height(entry));
            top = place.bottom();
            if place.intersects(list) {
                draw_entry(&painter, place, entry);
            }
        }
    }

    fn show_tabs(&mut self, ui: &Ui, area: Rect) {
        let painter = ui.painter();
        let names = TABS.map(|(key, _)| get(key));
        let widths = names.map(|name| text_width(painter, name, 13.0));
        let rest = area.width() - widths.iter().sum::<f32>();
        let padding = (rest / (2 * TABS.len()) as f32).clamp(3.0, TAB_PADDING);
        let mut left = area.left();
        for (index, (name, width)) in names.into_iter().zip(widths).enumerate() {
            let size = vec2(width + 2.0 * padding, area.height());
            let place = Rect::from_min_size(pos2(left, area.top()), size);
            left = place.right();
            let response = ui.interact(place, ui.id().with(("log tab", index)), Sense::CLICK);
            if response.clicked() {
                self.open(index);
            }
            let is_on = index == self.tab;
            if is_on {
                painter.rect_filled(place, 9.0, TEXT.gamma_multiply(0.16));
            }
            let ink = if is_on || response.hovered() {
                TEXT
            } else {
                FAINT
            };
            draw_text(painter, place.center(), name, 13.0, ink);
        }
    }
}

/// 一覧に出す、詳しいこと。ほかの種類のものは、ファイルにだけ残す。
fn details(entry: &Entry) -> &[String] {
    match entry.kind {
        Kind::Notice | Kind::Error => &entry.details,
        _ => &[],
    }
}

fn height(entry: &Entry) -> f32 {
    let details = match details(entry).len() {
        0 => 0.0,
        count => count as f32 * DETAIL_HEIGHT + 2.0 * DETAIL_MARGIN + DETAIL_GAP,
    };
    LINE_HEIGHT + details
}

fn draw_entry(painter: &Painter, place: Rect, entry: &Entry) {
    let (line, below) = place.split_top_bottom_at_y(place.top() + LINE_HEIGHT);
    let (kind, text) = match entry.kind {
        Kind::Notice => (NOTICE, NOTICE),
        Kind::Error => (ERROR, ERROR),
        _ => (FAINT, TEXT),
    };
    if entry.kind == Kind::Notice {
        painter.rect_filled(line, 8.0, NOTICE.gamma_multiply(0.12));
    }
    let left = line.left_center() + vec2(PADDING, 0.0);
    for (x, words, color) in [
        (0.0, entry.at.format("%H:%M:%S").to_string(), FAINT),
        (KIND_LEFT - PADDING, entry.kind.name().to_owned(), kind),
    ] {
        let font = FontId::proportional(12.5);
        painter.text(left + vec2(x, 0.0), Align2::LEFT_CENTER, words, font, color);
    }
    let words = match entry.count {
        1 => entry.text.clone(),
        count => text!("log.repeated", text = entry.text, count = count),
    };
    let at = line.left_center() + vec2(TEXT_LEFT, 0.0);
    let width = line.right() - PADDING - at.x;
    draw_elided(painter, at, &words, 13.5, text, width, Align::LEFT);

    let details = details(entry);
    if details.is_empty() {
        return;
    }
    let back = Rect::from_min_max(
        pos2(below.left() + TEXT_LEFT, below.top()),
        pos2(below.right() - PADDING, below.bottom() - DETAIL_GAP),
    );
    painter.rect_filled(back, 8.0, DETAIL_BACK);
    let inside = back.shrink2(vec2(12.0, DETAIL_MARGIN));
    for (index, detail) in details.iter().enumerate() {
        let y = inside.top() + (index as f32 + 0.5) * DETAIL_HEIGHT;
        let at = pos2(inside.left(), y);
        draw_elided(
            painter,
            at,
            detail,
            12.0,
            FAINT,
            inside.width(),
            Align::LEFT,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, Pos2, RawInput};

    fn show(view: &mut LogView, journal: &Journal) {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(500.0, 400.0));
        let raw = RawInput {
            screen_rect: Some(area),
            ..Default::default()
        };
        let _ = egui::Context::default().run(raw, |context| {
            egui::CentralPanel::default().show(context, |ui| view.show(ui, area, journal));
        });
    }

    fn press(view: &mut LogView, button: Button) {
        view.press(Buttons::from_iter([button]));
    }

    #[test]
    fn scrolling_stops_at_both_ends() {
        let journal = Journal::default();
        let mut view = LogView::default();
        press(&mut view, Button::Up);
        show(&mut view, &journal);
        journal.write(Kind::Action, "0");
        show(&mut view, &journal);
        // 入りきる間は、動かない。
        assert_eq!(view.scroll, 0.0);
        for index in 1..100 {
            journal.write(Kind::Action, index.to_string());
        }
        press(&mut view, Button::Down);
        show(&mut view, &journal);
        assert_eq!(view.scroll, 0.0);
        for _ in 0..100 {
            press(&mut view, Button::Up);
        }
        show(&mut view, &journal);
        assert_eq!(
            view.scroll,
            100.0 * LINE_HEIGHT - (400.0 - TAB_HEIGHT - GAP)
        );
        // 種類を変えると、一番新しいものに戻る。
        press(&mut view, Button::Right);
        assert_eq!((view.tab, view.scroll), (1, 0.0));
    }

    #[test]
    fn every_kind_is_in_the_first_tab() {
        for (_, kinds) in &TABS[1..] {
            assert!(kinds.iter().all(|kind| TABS[0].1.contains(kind)));
        }
    }
}
