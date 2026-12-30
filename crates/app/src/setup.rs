//! 初めて開いたときの画面。言語と、ゲームの置き場を選ぶ。

use std::path::{Path, PathBuf};

use cartbox_core_api::{Button, Buttons};
use cartbox_text::{Language, language, text};
use eframe::egui::{
    self, Align2, Color32, Context, FontId, Key, Painter, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, Ui, pos2, vec2,
};

use crate::colors::{FAINT, FLOOR, HIGHLIGHT, INK, PANEL, TEXT};
use crate::controls::{is_decided, is_newly_pressed};
use crate::hints::{Cap, Hint};
use crate::icons::Icon;
use crate::mapping::Mapping;
use crate::scenery::draw_wall;
use crate::widgets::{draw_text, draw_warning, draw_white_button, emblem, is_pointed};

/// 位置と大きさを決めたときの、下の案内を除いた高さ。これより低いウィンドウでは、詰める。
const HEIGHT: f32 = 500.0;
/// 一番長い文を、縮めずに出せる幅。
const TEXT_WIDTH: f32 = 570.0;
/// 詰めても、文字はこれより小さくしない。
const LEAST_TEXT: f32 = 0.78;
const FOOTER_HEIGHT: f32 = 46.0;
const FOOTER_MARGIN: f32 = 26.0;
/// カードの幅の上限と、ウィンドウの端との間。
const CARD_WIDTH: f32 = 540.0;
const MARGIN: f32 = 20.0;
const CARD_HEIGHT: f32 = 86.0;
const CARD_STEP: f32 = 100.0;
/// 確認の板の大きさ。
const PANEL_SIZE: egui::Vec2 = vec2(520.0, 306.0);

enum Page {
    Language,
    Games,
    /// 選んだゲームの置き場が、セーブと同じディスクにあるときの確認。
    Backups(PathBuf),
}

/// 画面でしたことのうち、呼んだ側がすること。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// 決める前に、選んでいる言語で見せる。
    ShowLanguage(Language),
    ChooseLanguage(Language),
    /// ゲームを、アプリのデータの置き場に入れる。
    GamesInside,
    /// ゲームの置き場を選ぶ、OS の画面を出す。
    PickGames,
    /// バックアップの場所を選ぶ、OS の画面を出す。
    PickBackups,
    /// バックアップを、ゲームと同じ場所に残す。
    KeepBackups,
}

pub struct Setup {
    page: Page,
    selected: usize,
}

impl Setup {
    pub fn new() -> Self {
        let mut setup = Self {
            page: Page::Language,
            selected: 0,
        };
        setup.open(Page::Language);
        setup
    }

    fn open(&mut self, page: Page) {
        self.selected = match page {
            Page::Language => {
                let chosen = Language::ALL.iter().position(|one| *one == language());
                chosen.unwrap_or(0)
            }
            Page::Games | Page::Backups(_) => 0,
        };
        self.page = page;
    }

    /// `games` をゲームの置き場にする前に、バックアップを別の場所に残すかを確かめる。
    pub fn ask_backups(&mut self, games: PathBuf) {
        self.open(Page::Backups(games));
    }

    /// 確かめている間の、選んだゲームの置き場。
    pub fn games(&self) -> Option<&Path> {
        match &self.page {
            Page::Backups(games) => Some(games),
            Page::Language | Page::Games => None,
        }
    }

    /// 画面を出し、したことを返す。`pressed` は、新しく押されたボタン。
    pub fn show(
        &mut self,
        context: &Context,
        pressed: Buttons,
        gamepad: Option<&Mapping>,
    ) -> Option<Change> {
        let before = self.selected;
        if pressed.is_pressed(Button::Up) {
            self.selected = 0;
        } else if pressed.is_pressed(Button::Down) {
            self.selected = 1;
        }
        let panel = egui::CentralPanel::default().frame(egui::Frame::new());
        let (clicked, is_back) = panel.show(context, |ui| self.draw(ui, gamepad)).inner;
        if let Some(index) = clicked {
            self.selected = index;
        }
        if is_back || pressed.is_pressed(Button::South) || is_newly_pressed(context, Key::Escape) {
            match self.page {
                Page::Language => {}
                Page::Games => self.open(Page::Language),
                Page::Backups(_) => self.open(Page::Games),
            }
            return None;
        }
        if clicked.is_some() || is_decided(pressed) {
            return Some(self.decide());
        }
        let is_moved = self.selected != before && matches!(self.page, Page::Language);
        is_moved.then(|| Change::ShowLanguage(Language::ALL[self.selected]))
    }

    fn decide(&mut self) -> Change {
        let is_first = self.selected == 0;
        match &self.page {
            Page::Language => {
                let chosen = Language::ALL[self.selected];
                self.open(Page::Games);
                Change::ChooseLanguage(chosen)
            }
            Page::Games if is_first => Change::GamesInside,
            Page::Games => Change::PickGames,
            Page::Backups(_) if is_first => Change::PickBackups,
            Page::Backups(_) => Change::KeepBackups,
        }
    }

    /// 押された項目の番号と、「もどる」が押されたかを返す。
    fn draw(&mut self, ui: &Ui, gamepad: Option<&Mapping>) -> (Option<usize>, bool) {
        let layout = Layout::new(ui.max_rect());
        let painter = ui.painter();
        draw_wall(painter, layout.area);
        let is_asking = matches!(self.page, Page::Backups(_));
        let clicked = match self.page {
            Page::Language => self.show_languages(ui, &layout),
            Page::Games | Page::Backups(_) => self.show_places(ui, &layout, !is_asking),
        };
        let is_back = show_hints(ui, &layout, gamepad, !matches!(self.page, Page::Language));
        if !is_asking {
            return (clicked, is_back);
        }
        painter.rect_filled(layout.area, 0.0, Color32::from_black_alpha(165));
        (self.show_question(ui, &layout), is_back)
    }

    fn show_languages(&mut self, ui: &Ui, layout: &Layout) -> Option<usize> {
        let note = text!("setup.language_note");
        layout.draw_heading(ui.painter(), 0, text!("setup.language"), note);
        let mut clicked = None;
        for (index, one) in Language::ALL.into_iter().enumerate() {
            let place = layout.card(270.0, index);
            let mark = match one {
                Language::English => Mark::Letter("A"),
                Language::Japanese => Mark::Letter("あ"),
            };
            let is_selected = index == self.selected;
            let response = show_card(ui, layout, place, is_selected, mark, one.name(), "");
            // 乗せただけでは、言語を変えない。
            if response.clicked() {
                clicked = Some(index);
            }
        }
        clicked
    }

    /// `is_usable` は、上に確認の板を重ねていないか。
    fn show_places(&mut self, ui: &Ui, layout: &Layout, is_usable: bool) -> Option<usize> {
        let note = text!("setup.games_note");
        layout.draw_heading(ui.painter(), 1, text!("setup.games"), note);
        let mut clicked = None;
        let cards = [
            (
                Icon::Computer,
                text!("setup.inside"),
                text!("setup.inside_note"),
            ),
            (Icon::Folder, text!("setup.pick"), text!("setup.pick_note")),
        ];
        // 確かめている間は、板のほうのボタンを選んでいる。
        let selected = if is_usable { self.selected } else { usize::MAX };
        for (index, (icon, name, note)) in cards.into_iter().enumerate() {
            let place = layout.card(285.0, index);
            let mark = Mark::Icon(icon);
            let response = show_card(ui, layout, place, index == selected, mark, name, note);
            if is_usable && is_pointed(&response) {
                self.selected = index;
            }
            if is_usable && response.clicked() {
                clicked = Some(index);
            }
        }
        clicked
    }

    /// バックアップを別の場所に残すかを確かめる板。
    fn show_question(&mut self, ui: &Ui, layout: &Layout) -> Option<usize> {
        let painter = ui.painter();
        let area = layout.area;
        let size = PANEL_SIZE.min(area.size() - vec2(2.0 * MARGIN, 2.0 * MARGIN));
        let place = Rect::from_center_size(area.center() - vec2(0.0, 10.0), size);
        painter.rect_filled(place, 18.0, PANEL);
        let edge = Stroke::new(1.0, TEXT.gamma_multiply(0.14));
        painter.rect_stroke(place, 18.0, edge, StrokeKind::Inside);
        let at = |y| pos2(place.center().x, place.top() + y);
        draw_warning(painter, at(48.0), 17.0);
        draw_text(painter, at(99.0), text!("setup.backups"), 19.0, TEXT);
        for (line, y) in text!("setup.backups_note").lines().zip([139.0, 162.0]) {
            draw_text(painter, at(y), line, 14.0, FAINT);
        }
        let mut clicked = None;
        let names = [text!("setup.other_place"), text!("setup.keep")];
        for (index, name) in names.into_iter().enumerate() {
            let center = at(211.0 + 51.0 * index as f32);
            let button = Rect::from_center_size(center, vec2(270.0, 42.0));
            let response = ui.interact(button, ui.id().with(name), Sense::CLICK);
            if is_pointed(&response) {
                self.selected = index;
            }
            let ink = if index == self.selected {
                draw_white_button(painter, button, false);
                INK
            } else {
                let edge = Stroke::new(1.3, TEXT.gamma_multiply(0.4));
                painter.rect_stroke(button, 21.0, edge, StrokeKind::Inside);
                TEXT
            };
            draw_text(painter, center, name, 14.5, ink);
            if response.clicked() {
                clicked = Some(index);
            }
        }
        clicked
    }
}

/// 画面の分け方。低いウィンドウでは、縦に詰める。
struct Layout {
    area: Rect,
    footer: Rect,
    scale: f32,
    text_scale: f32,
}

impl Layout {
    fn new(area: Rect) -> Self {
        let (upper, footer) = area.split_top_bottom_at_y(area.bottom() - FOOTER_HEIGHT);
        let scale = (upper.height() / HEIGHT).min(1.0);
        Self {
            area,
            footer,
            scale,
            text_scale: scale
                .max(LEAST_TEXT)
                .min((area.width() - 2.0 * MARGIN) / TEXT_WIDTH),
        }
    }

    fn at(&self, y: f32) -> Pos2 {
        pos2(self.area.center().x, self.area.top() + y * self.scale)
    }

    /// 上から `top` の所に並べる、`index` 番目のカード。
    fn card(&self, top: f32, index: usize) -> Rect {
        let width = CARD_WIDTH.min(self.area.width() - 2.0 * MARGIN);
        let top = self.at(top + CARD_STEP * index as f32);
        let size = vec2(width, CARD_HEIGHT * self.scale);
        Rect::from_min_size(top - vec2(width / 2.0, 0.0), size)
    }

    /// 上の名前と、何番目の画面かの印と、題と、その説明。
    fn draw_heading(&self, painter: &Painter, page: usize, title: &str, note: &str) {
        let name = emblem(painter, 15.0 * self.text_scale);
        let corner = self.at(62.0) - vec2(name.size().x / 2.0, 0.0);
        painter.galley(corner, name, FAINT);
        for index in 0..2 {
            let center = self.at(106.0) + vec2((index as f32 - 0.5) * 20.0, 0.0);
            match index.cmp(&page) {
                std::cmp::Ordering::Equal => painter.circle_filled(center, 4.5, TEXT),
                std::cmp::Ordering::Less => painter.circle_filled(center, 3.5, FAINT),
                std::cmp::Ordering::Greater => {
                    painter.circle_stroke(center, 3.5, Stroke::new(1.2, FAINT))
                }
            };
        }
        let size = 27.0 * self.text_scale;
        draw_text(painter, self.at(168.0), title, size, TEXT);
        for (index, line) in note.lines().enumerate() {
            let center = self.at(208.0 + 23.0 * index as f32);
            draw_text(painter, center, line, 14.5 * self.text_scale, FAINT);
        }
    }
}

/// カードの左の丸の中に出すもの。
enum Mark {
    Letter(&'static str),
    Icon(Icon),
}

fn show_card(
    ui: &Ui,
    layout: &Layout,
    place: Rect,
    is_selected: bool,
    mark: Mark,
    name: &str,
    note: &str,
) -> Response {
    let painter = ui.painter();
    let response = ui.interact(place, ui.id().with(name), Sense::CLICK);
    let light = if is_selected { 0.11 } else { 0.05 };
    painter.rect_filled(place, 14.0, TEXT.gamma_multiply(light));
    if is_selected {
        let ring = Stroke::new(2.0, HIGHLIGHT);
        painter.rect_stroke(place, 14.0, ring, StrokeKind::Inside);
    }
    let center = place.left_center() + vec2(46.0, 0.0);
    let radius = 23.0 * layout.text_scale;
    painter.circle_filled(center, radius, Color32::from_black_alpha(70));
    let ink = if is_selected { TEXT } else { FAINT };
    match mark {
        Mark::Letter(letter) => draw_text(painter, center, letter, radius * 0.87, ink),
        Mark::Icon(icon) => icon.draw(painter, center, radius * 0.48, ink),
    }
    let left = place.left_center() + vec2(88.0, 0.0);
    let write = |y: f32, text: &str, size: f32, ink| {
        let at = left + vec2(0.0, y * layout.scale);
        let font = FontId::proportional(size * layout.text_scale);
        painter.text(at, Align2::LEFT_CENTER, text, font, ink);
    };
    if note.is_empty() {
        write(0.0, name, 18.0, TEXT);
    } else {
        write(-13.0, name, 17.0, TEXT);
        write(14.0, note, 13.0, FAINT);
    }
    response
}

/// 操作の案内を出す。「もどる」が押されたら `true`。
fn show_hints(ui: &Ui, layout: &Layout, gamepad: Option<&Mapping>, can_go_back: bool) -> bool {
    let painter = ui.painter();
    let area = layout.footer;
    painter.rect_filled(area, 0.0, FLOOR);
    let arrows = match gamepad {
        Some(_) => vec![Cap::Pad(Button::Up)],
        None => ["↑", "↓"].map(Cap::Key).to_vec(),
    };
    let mut left = area.left_center() + vec2(FOOTER_MARGIN, 0.0);
    for (caps, text) in [
        (arrows, text!("hint.choose")),
        (
            vec![Cap::of(Button::East, "X", gamepad)],
            text!("hint.decide"),
        ),
    ] {
        let hint = Hint { caps: &caps, text };
        hint.draw(painter, left, FAINT);
        left.x += hint.width(painter) + 22.0;
    }
    if !can_go_back {
        return false;
    }
    let caps = [Cap::of(Button::South, "Z", gamepad)];
    let hint = Hint {
        caps: &caps,
        text: text!("common.back"),
    };
    let place = area.with_min_x(area.right() - hint.width(painter) - 2.0 * FOOTER_MARGIN);
    let response = ui.interact(place, ui.id().with("back"), Sense::CLICK);
    let ink = if response.hovered() { TEXT } else { FAINT };
    hint.draw(painter, place.left_center() + vec2(FOOTER_MARGIN, 0.0), ink);
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::text_width;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput, Vec2};

    struct Screen {
        setup: Setup,
        context: Context,
        window: Vec2,
    }

    impl Screen {
        fn new(window: Vec2) -> Self {
            let mut screen = Self {
                setup: Setup::new(),
                context: Context::default(),
                window,
            };
            screen.press(&[]);
            screen
        }

        fn update(&mut self, pressed: &[Button], events: Vec<Event>) -> Option<Change> {
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.window)),
                events,
                ..Default::default()
            };
            let pressed = pressed.iter().copied().collect();
            let mut change = None;
            let _ = self.context.clone().run(raw, |context| {
                change = self.setup.show(context, pressed, None);
            });
            change
        }

        fn press(&mut self, pressed: &[Button]) -> Option<Change> {
            self.update(pressed, vec![])
        }

        fn click(&mut self, at: Pos2) -> Option<Change> {
            let button = |pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let events = [Event::PointerMoved(at), button(true), button(false)];
            let changes = events.map(|event| self.update(&[], vec![event]));
            changes.into_iter().flatten().next()
        }

        fn layout(&self) -> Layout {
            Layout::new(Rect::from_min_size(Pos2::ZERO, self.window))
        }
    }

    #[test]
    fn the_steps_can_be_taken_with_the_buttons() {
        let mut screen = Screen::new(crate::SIZE.into());
        // 言語は、選んだだけで、その言葉で見せる。
        let japanese = Change::ShowLanguage(Language::Japanese);
        assert_eq!(screen.press(&[Button::Down]), Some(japanese));
        assert_eq!(screen.press(&[Button::Down]), None);
        // 最初の画面からは、もどれない。
        assert_eq!(screen.press(&[Button::South]), None);
        assert!(matches!(screen.setup.page, Page::Language));
        let japanese = Change::ChooseLanguage(Language::Japanese);
        assert_eq!(screen.press(&[Button::East]), Some(japanese));

        assert_eq!(screen.press(&[Button::East]), Some(Change::GamesInside));
        assert_eq!(screen.press(&[Button::Down]), None);
        assert_eq!(screen.press(&[Button::East]), Some(Change::PickGames));

        screen.setup.ask_backups("/ゲーム".into());
        assert_eq!(screen.setup.games(), Some(Path::new("/ゲーム")));
        assert_eq!(screen.press(&[Button::East]), Some(Change::PickBackups));
        screen.press(&[Button::Down]);
        assert_eq!(screen.press(&[Button::East]), Some(Change::KeepBackups));
        // 選び直せるように、1つずつもどる。
        screen.press(&[Button::South]);
        assert!(matches!(screen.setup.page, Page::Games));
        assert_eq!(screen.setup.games(), None);
        screen.press(&[Button::South]);
        assert!(matches!(screen.setup.page, Page::Language));
    }

    #[test]
    fn the_steps_can_be_taken_with_the_mouse() {
        for window in [crate::SIZE, crate::MIN_SIZE] {
            let mut screen = Screen::new(window.into());
            let layout = screen.layout();
            let english = Change::ChooseLanguage(Language::English);
            let change = screen.click(layout.card(270.0, 0).center());
            assert_eq!(change, Some(english));
            for (index, expected) in [Change::GamesInside, Change::PickGames]
                .into_iter()
                .enumerate()
            {
                let change = screen.click(layout.card(285.0, index).center());
                assert_eq!(change, Some(expected));
            }
            // 確かめている間は、後ろのカードは押せない。
            screen.setup.ask_backups("/ゲーム".into());
            assert_eq!(
                screen.click(layout.card(285.0, 0).left_top() + vec2(3.0, 9.0)),
                None
            );
            let center = layout.area.center() + vec2(0.0, 211.0 - 10.0 - PANEL_SIZE.y / 2.0);
            assert_eq!(screen.click(center), Some(Change::PickBackups));
            let keep = center + vec2(0.0, 51.0);
            assert_eq!(screen.click(keep), Some(Change::KeepBackups));
            let back = layout.footer.right_center() - vec2(FOOTER_MARGIN + 5.0, 0.0);
            assert_eq!(screen.click(back), None);
            assert!(matches!(screen.setup.page, Page::Games));
        }
    }

    /// どの大きさのウィンドウでも、下の案内にかからない。
    #[test]
    fn everything_fits_in_small_windows() {
        for window in [crate::MIN_SIZE, crate::SIZE, [1440.0, 900.0]] {
            let layout = Layout::new(Rect::from_min_size(Pos2::ZERO, window.into()));
            let last = layout.card(285.0, 1);
            assert!(last.bottom() < layout.footer.top(), "{window:?}");
            assert!(layout.area.contains_rect(last), "{window:?}");
            assert!(PANEL_SIZE.y + 2.0 * MARGIN < window[1], "{window:?}");
        }
        // 細長いウィンドウでも、長い文が左右にはみ出さない。
        let context = Context::default();
        crate::font::install(&context);
        for window in [crate::MIN_SIZE, [crate::MIN_SIZE[0], 900.0], crate::SIZE] {
            let layout = Layout::new(Rect::from_min_size(Pos2::ZERO, window.into()));
            let _ = context.run(RawInput::default(), |context| {
                let painter = context.layer_painter(egui::LayerId::background());
                let title = std::iter::once((text!("setup.games"), 27.0));
                let notes = text!("setup.games_note").lines().map(|line| (line, 14.5));
                for (text, size) in title.chain(notes) {
                    let width = text_width(&painter, text, size * layout.text_scale);
                    assert!(width < window[0] - 20.0, "{window:?} {text} {width}");
                }
            });
        }
    }
}
