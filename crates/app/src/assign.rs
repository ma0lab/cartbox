//! ゲームパッドの割り当てを変える画面。

use cartbox_core_api::{Button, Buttons};
use cartbox_text::text;
use eframe::egui::{
    self, Align2, Context, FontId, Key, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

use crate::colors::{FAINT, HIGHLIGHT, INK, PANEL, TEXT};
use crate::controls::is_newly_pressed;
use crate::hints::Cap;
use crate::mapping::{self, Mapping};
use crate::scenery::draw_wall;
use crate::systems;
use crate::widgets::draw_text;

const WIDTH: f32 = 520.0;
const MARGIN: f32 = 28.0;
/// 上の、題と説明に使う高さ。
const HEADING_HEIGHT: f32 = 76.0;
/// 下の、2つのボタンに使う高さ。
const FOOTER_HEIGHT: f32 = 60.0;
const MAX_ROW_HEIGHT: f32 = 46.0;
const ROW_GAP: f32 = 6.0;
/// 狭いウィンドウでも、行をこれより低くしない。代わりに、行の間を詰める。
const MIN_ROW: f32 = 24.0;

/// 画面を出している間の、ゲームパッドとキーボードの状態。
#[derive(Debug, Default, Clone, Copy)]
pub struct Input {
    /// 割り当てたあとの働き。キーボードも含む。
    pub buttons: Buttons,
    /// ゲームパッドで押している、割り当てる前のボタン。つないでいなければ `None`。
    pub gamepad: Option<Buttons>,
}

/// 画面でしたこと。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// 割り当てを変えた。
    Mapping,
    Close,
}

/// 選べるもの。上から順に並ぶ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    /// 働きと、本体に書かれている名前。
    Target(Button, &'static str),
    Reset,
    Close,
}

#[derive(Default)]
pub struct Assign {
    selected: usize,
    /// 選んだ働きに使うボタンが、押されるのを待っている。
    is_waiting: bool,
    /// 前に読んだ状態。押したままのものを、続けて数えないために使う。
    /// `None` のときは、次に読んだものを、前から押していたとみなす。
    held: Option<Input>,
}

impl Assign {
    /// 画面を出し、したことを返す。`input` は、後ろにある間は `None`。
    pub fn show(
        &mut self,
        context: &Context,
        mapping: &mut Mapping,
        input: Option<Input>,
    ) -> Option<Change> {
        let items = items();
        let is_connected = input.is_none_or(|input| input.gamepad.is_some());
        let chosen = self.read(context, mapping, input, &items);
        let clicked = self.draw(context, mapping, is_connected, &items);
        chosen.or_else(|| {
            self.selected = clicked?;
            self.choose(items[self.selected], mapping)
        })
    }

    /// キーボードとゲームパッドの操作を受ける。
    fn read(
        &mut self,
        context: &Context,
        mapping: &mut Mapping,
        input: Option<Input>,
        items: &[Item],
    ) -> Option<Change> {
        if is_newly_pressed(context, Key::Escape) {
            return (!std::mem::take(&mut self.is_waiting)).then_some(Change::Close);
        }
        let before = std::mem::replace(&mut self.held, input)?;
        let now = input?;
        if self.is_waiting {
            let held = before.gamepad.unwrap_or_default();
            let down = now.gamepad.unwrap_or_default();
            let source = mapping::assignable(down.without(held))?;
            let Item::Target(target, _) = items[self.selected] else {
                return None;
            };
            mapping.assign(target, source);
            self.is_waiting = false;
            // 押したままのボタンの働きが変わる。新しく押したことにしない。
            self.held = None;
            return Some(Change::Mapping);
        }
        let pressed = now.buttons.without(before.buttons);
        let is_pressed = |buttons: &[Button]| buttons.iter().any(|b| pressed.is_pressed(*b));
        if is_pressed(&[Button::Up, Button::Left]) {
            self.selected = self.selected.saturating_sub(1);
        } else if is_pressed(&[Button::Down, Button::Right]) {
            self.selected = (self.selected + 1).min(items.len() - 1);
        } else if is_pressed(&[Button::East, Button::Start]) {
            return self.choose(items[self.selected], mapping);
        } else if is_pressed(&[Button::South]) {
            return Some(Change::Close);
        }
        None
    }

    fn choose(&mut self, item: Item, mapping: &mut Mapping) -> Option<Change> {
        self.is_waiting = false;
        match item {
            Item::Target(..) => {
                self.is_waiting = true;
                None
            }
            Item::Reset => {
                *mapping = Mapping::default();
                self.held = None;
                Some(Change::Mapping)
            }
            Item::Close => Some(Change::Close),
        }
    }

    /// 画面を描き、クリックされたものの番号を返す。
    fn draw(
        &self,
        context: &Context,
        mapping: &Mapping,
        is_connected: bool,
        items: &[Item],
    ) -> Option<usize> {
        let panel = egui::CentralPanel::default().frame(egui::Frame::new());
        let response = panel.show(context, |ui| {
            let area = ui.max_rect();
            draw_wall(ui.painter(), area);
            let places = places(area, items.len());
            let title = pos2(area.center().x, places[0].top() - HEADING_HEIGHT + 26.0);
            draw_text(ui.painter(), title, text!("assign.title"), 20.0, TEXT);
            let note = if !is_connected {
                text!("assign.no_gamepad")
            } else if self.is_waiting {
                text!("assign.waiting")
            } else {
                text!("assign.note")
            };
            draw_text(ui.painter(), title + vec2(0.0, 27.0), note, 13.0, FAINT);

            let mut clicked = None;
            for (index, (item, place)) in items.iter().zip(places).enumerate() {
                let is_selected = index == self.selected;
                let is_waiting = is_selected && self.is_waiting;
                // キーボードで選べるようにすると、Enter が、決めるのとクリックの両方になる。
                let response = ui.interact(place, ui.id().with(index), Sense::CLICK);
                if response.clicked() {
                    clicked = Some(index);
                }
                draw_item(ui, place, *item, mapping, is_waiting);
                if is_selected || response.hovered() {
                    let width = if is_selected { 3.0 } else { 1.0 };
                    let stroke = Stroke::new(width, HIGHLIGHT);
                    ui.painter()
                        .rect_stroke(place, 8.0, stroke, StrokeKind::Outside);
                }
            }
            clicked
        });
        response.inner
    }
}

/// どれかの機種で使うボタンと、下に並べる2つのボタン。
fn items() -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    for (button, name) in systems::all().flat_map(|system| system.buttons) {
        let is_new = |item: &Item| !matches!(item, Item::Target(other, _) if other == button);
        if items.iter().all(is_new) {
            items.push(Item::Target(*button, name));
        }
    }
    items.extend([Item::Reset, Item::Close]);
    items
}

/// 並べる位置。最後の2つだけは、横に並べる。
fn places(area: Rect, count: usize) -> Vec<Rect> {
    let rows = count - 2;
    let width = (area.width() - 2.0 * MARGIN).min(WIDTH);
    let left = area.center().x - width / 2.0;
    let space = area.height() - HEADING_HEIGHT - FOOTER_HEIGHT;
    let height = (space / rows as f32).min(MAX_ROW_HEIGHT);
    let row_size = vec2(width, (height - ROW_GAP).max(MIN_ROW));
    let used = HEADING_HEIGHT + height * rows as f32 + FOOTER_HEIGHT;
    let top = area.top() + (area.height() - used) / 2.0 + HEADING_HEIGHT;
    let mut places: Vec<Rect> = (0..rows)
        .map(|row| {
            let corner = pos2(left, top + height * row as f32);
            Rect::from_min_size(corner, row_size)
        })
        .collect();
    let half = (width - 2.0 * ROW_GAP) / 2.0;
    let top = top + height * rows as f32 + ROW_GAP;
    places.extend([left, left + width - half].map(|left| {
        let size = vec2(half, FOOTER_HEIGHT - 4.0 * ROW_GAP);
        Rect::from_min_size(pos2(left, top), size)
    }));
    places
}

fn draw_item(ui: &Ui, place: Rect, item: Item, mapping: &Mapping, is_waiting: bool) {
    let painter = ui.painter();
    let (fill, text) = if is_waiting {
        (HIGHLIGHT, INK)
    } else {
        (PANEL, TEXT)
    };
    painter.rect_filled(place, 8.0, fill);
    let name = match item {
        Item::Target(target, name) => {
            let font = FontId::proportional(16.0);
            let left = place.left_center() + vec2(18.0, 0.0);
            painter.text(left, Align2::LEFT_CENTER, name, font, text);
            let center = pos2(place.left() + place.width() * 0.62, place.center().y);
            if is_waiting {
                draw_text(painter, center, text!("assign.press"), 14.0, text);
            } else {
                let name = mapping::source_name(mapping.source(target));
                Cap::Key(name).draw(painter, center);
            }
            return;
        }
        Item::Reset => text!("assign.reset"),
        Item::Close => text!("common.close"),
    };
    draw_text(painter, place.center(), name, 14.0, text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(820.0, 740.0));

    struct Screen {
        assign: Assign,
        mapping: Mapping,
        context: Context,
    }

    impl Screen {
        fn new() -> Self {
            let mut screen = Self {
                assign: Assign::default(),
                mapping: Mapping::default(),
                context: Context::default(),
            };
            screen.press(&[]);
            screen
        }

        fn update(&mut self, input: Option<Input>, events: Vec<Event>) -> Option<Change> {
            let raw = RawInput {
                screen_rect: Some(SCREEN),
                events,
                ..Default::default()
            };
            let mut change = None;
            let _ = self.context.clone().run(raw, |context| {
                change = self.assign.show(context, &mut self.mapping, input);
            });
            change
        }

        /// ゲームパッドで `buttons` を押している状態にする。
        fn press(&mut self, buttons: &[Button]) -> Option<Change> {
            let gamepad = Buttons::from_iter(buttons.iter().copied());
            let input = Input {
                buttons: self.mapping.apply(gamepad),
                gamepad: Some(gamepad),
            };
            self.update(Some(input), vec![])
        }

        fn key(&mut self, key: Key) -> Option<Change> {
            let event = |pressed| Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            let input = self.assign.held;
            self.update(input, vec![event(true), event(false)])
        }

        fn click(&mut self, item: Item) -> Option<Change> {
            let items = items();
            let index = items.iter().position(|other| *other == item).unwrap();
            let position = places(SCREEN, items.len())[index].center();
            let button = |pressed| Event::PointerButton {
                pos: position,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let input = self.assign.held;
            self.update(input, vec![Event::PointerMoved(position)]);
            self.update(input, vec![button(true), button(false)])
        }
    }

    #[test]
    fn a_button_is_assigned_with_the_gamepad() {
        let mut screen = Screen::new();
        // 「A」を選び、Xbox の X を押す。
        assert_eq!(screen.press(&[Button::East]), None);
        assert!(screen.assign.is_waiting);
        assert_eq!(screen.press(&[Button::East]), None, "押したまま");
        assert_eq!(screen.press(&[]), None);
        assert_eq!(screen.press(&[Button::Up]), None, "十字キーは選べない");
        let change = screen.press(&[Button::Up, Button::West]);
        assert_eq!(change, Some(Change::Mapping));
        assert_eq!(screen.mapping.source(Button::East), Button::West);
        // 新しい「A」を押したままでも、もう一度選んだことにしない。
        for _ in 0..3 {
            assert_eq!(screen.press(&[Button::West]), None);
            assert!(!screen.assign.is_waiting);
        }
        screen.press(&[]);
        screen.press(&[Button::West]);
        assert!(screen.assign.is_waiting);
    }

    #[test]
    fn the_same_button_can_be_chosen_again() {
        let mut screen = Screen::new();
        screen.press(&[Button::East]);
        screen.press(&[]);
        assert_eq!(screen.press(&[Button::East]), Some(Change::Mapping));
        assert_eq!(screen.mapping, Mapping::default());
        assert!(!screen.assign.is_waiting);
    }

    #[test]
    fn every_item_can_be_reached_with_direction_buttons() {
        let mut screen = Screen::new();
        let last = items().len() - 1;
        for index in 1..=last + 1 {
            screen.press(&[Button::Down]);
            screen.press(&[]);
            assert_eq!(screen.assign.selected, index.min(last));
        }
        assert_eq!(screen.press(&[Button::East]), Some(Change::Close));
        screen.press(&[]);
        screen.press(&[Button::Up]);
        assert_eq!(screen.assign.selected, last - 1);
    }

    #[test]
    fn rows_can_be_clicked() {
        let mut screen = Screen::new();
        assert_eq!(screen.click(Item::Target(Button::L1, "L")), None);
        assert!(screen.assign.is_waiting);
        assert_eq!(screen.press(&[Button::L2]), Some(Change::Mapping));
        assert_eq!(screen.mapping.source(Button::L1), Button::L2);
        screen.press(&[]);
        assert_eq!(screen.click(Item::Reset), Some(Change::Mapping));
        assert_eq!(screen.mapping, Mapping::default());
        screen.press(&[]);
        assert_eq!(screen.click(Item::Close), Some(Change::Close));
    }

    #[test]
    fn escape_stops_waiting_before_closing() {
        let mut screen = Screen::new();
        screen.press(&[Button::East]);
        screen.press(&[]);
        assert_eq!(screen.key(Key::Escape), None);
        assert!(!screen.assign.is_waiting);
        assert_eq!(screen.key(Key::Escape), Some(Change::Close));
    }

    #[test]
    fn buttons_held_from_before_do_nothing() {
        let mut screen = Screen::new();
        screen.assign = Assign::default();
        for _ in 0..3 {
            assert_eq!(screen.press(&[Button::East, Button::South]), None);
            assert!(!screen.assign.is_waiting);
        }
        // 後ろにある間に押したものも、同じ。
        screen.press(&[]);
        screen.update(None, vec![]);
        assert_eq!(screen.press(&[Button::South]), None);
    }

    #[test]
    fn everything_fits_in_the_smallest_window() {
        let area = Rect::from_min_size(Pos2::ZERO, crate::MIN_SIZE.into());
        let places = places(area, items().len());
        assert!(places[0].top() >= HEADING_HEIGHT);
        for (index, place) in places.iter().enumerate() {
            // 位置の計算の丸めの分は、見逃す。
            assert!(area.contains_rect(*place) && place.height() > MIN_ROW - 0.01);
            for other in &places[..index] {
                assert!(!place.intersects(*other));
            }
        }
    }

    #[test]
    fn every_button_of_every_system_can_be_assigned() {
        for item in items() {
            if let Item::Target(button, _) = item {
                let down = Buttons::from_iter([button]);
                assert_eq!(mapping::assignable(down), Some(button));
            }
        }
    }
}
