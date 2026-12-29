//! カセットの見た目を変える画面。

use cartbox_core_api::{Button, Buttons};
use cartbox_text::text;
use eframe::egui::{
    self, Align, Align2, Context, CornerRadius, FontId, Id, Key, Painter, Pos2, Rect, Sense,
    Shadow, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::colors::{FAINT, HIGHLIGHT, INK, PANEL, TEXT};
use crate::controls::is_newly_pressed;
use crate::looks::{COLORS, Look};
use crate::popup::placed;
use crate::scenery::draw_wall;
use crate::sets::MAX_DISCS;
use crate::widgets::{draw_elided, draw_text, is_pointed};

const WIDTH: f32 = 560.0;
const HEIGHT: f32 = 330.0;
const MARGIN: f32 = 28.0;
/// 左に、カセットの見本を置く幅。
const PREVIEW_WIDTH: f32 = 170.0;
const SWATCH: f32 = 26.0;
/// 名前の長さの上限。ファイルの名前から書き始めることがあるので、ファイル名の長さの上限と同じにする。
const MAX_NAME: usize = 255;

/// 「ディスク」の段の高さと、その中のボタンの間隔・幅の上限。
const DISCS_HEIGHT: f32 = 70.0;
const DISC_GAP: f32 = 8.0;
const DISC_WIDTH: f32 = 112.0;
/// これより狭いボタンでは、絵を出さず、文字を短くする。
const WIDE_DISC: f32 = 90.0;
/// 足すディスクの一覧の、幅・行の高さ・一度に見える行の数・余白。
const LIST_WIDTH: f32 = 212.0;
const LIST_ROW: f32 = 40.0;
const LIST_ROWS: usize = 5;
const LIST_MARGIN: f32 = 6.0;

/// 選べるもの。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Name,
    Color,
    /// ラベルに、自分の画像を貼る。
    Pick,
    /// ラベルを、最後に遊んだ画面にする。
    Screen,
    /// 組の、2枚目からのディスク。決めると、組から外す。値は、1枚目を0とした番号。
    Disc(usize),
    /// 組に、ディスクを足す。
    Add,
    Reset,
    Close,
}

/// 上から順に並べる段。`discs` は、組のディスクの数。カセットなら `None`。
fn rows(discs: Option<usize>) -> Vec<Vec<Item>> {
    let mut rows = vec![
        vec![Item::Name],
        vec![Item::Color],
        vec![Item::Pick, Item::Screen],
        vec![Item::Reset, Item::Close],
    ];
    if let Some(count) = discs {
        rows.insert(3, disc_items(count));
    }
    rows
}

/// 「ディスク」の段で選べるもの。1枚目は外せないので、選べない。
fn disc_items(count: usize) -> Vec<Item> {
    let mut items: Vec<_> = (1..count).map(Item::Disc).collect();
    if count < MAX_DISCS {
        items.push(Item::Add);
    }
    items
}

/// ディスクのゲームのときに、組を変えるためのもの。
pub struct Discs<'a> {
    /// いまの組のディスクの数。
    pub count: usize,
    /// 組に足せるディスクの、棚に出ている名前。
    pub spares: Vec<&'a str>,
}

/// 画面でしたこと。名前と色は、どれのときにも変わっていることがある。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// 名前か色を変えた。覚えておく時期。
    Look,
    /// ラベルに貼る画像を選ぶ。
    PickPicture,
    /// 貼った画像をはがす。
    RemovePicture,
    /// [`Discs::spares`] のうち、この番号のディスクを組に足す。
    AddDisc(usize),
    /// 1枚目を0として、この番号のディスクを組から外す。
    RemoveDisc(usize),
    /// 名前・色・ラベルの絵を、元に戻した。
    Reset,
    Close,
}

pub struct Customize {
    /// 棚の中の、見た目を変えるカセットの番号。
    pub cartridge: usize,
    /// 色を決めていないときの、色の名前。
    standard_color: &'static str,
    /// 書いている途中の名前。
    name: String,
    selected: Item,
    /// 足すディスクの一覧を出していれば、その中で選んでいるもの。
    adding: Option<usize>,
    /// 足すディスクの一覧を、選んでいるものが見えるところまで動かす。
    needs_scroll: bool,
    /// 前に出したとき、名前を書いている途中だった。
    is_typing: bool,
}

impl Customize {
    /// `name` は、いま棚に出ている名前。
    pub fn new(cartridge: usize, name: &str, standard_color: &'static str) -> Self {
        Self {
            cartridge,
            standard_color,
            name: name.to_owned(),
            selected: Item::Name,
            adding: None,
            needs_scroll: false,
            is_typing: false,
        }
    }

    /// 書いている途中の名前を替える。
    pub fn rename(&mut self, name: &str) {
        name.clone_into(&mut self.name);
    }

    /// 画面を出し、したことを返す。`preview` は、渡した範囲のまん中に、カセットの見本を描く。
    pub fn show(
        &mut self,
        context: &Context,
        pressed: Buttons,
        default_name: &str,
        discs: Option<Discs<'_>>,
        look: &mut Look,
        preview: impl FnOnce(&Painter, Rect, &Look),
    ) -> Option<Change> {
        let count = discs.as_ref().map(|discs| discs.count);
        if let Some(count) = count
            && !rows(Some(count)).concat().contains(&self.selected)
        {
            // いっぱいまで足すと、「足す」が無くなる。
            self.selected = Item::Disc(count - 1);
        }
        if let Some(discs) = discs.filter(|_| self.adding.is_some()) {
            // 一覧の後ろは、見えるだけで、操作は受け付けない。
            self.draw(context, default_name, count, look, preview);
            let place = Places::new(context.content_rect(), count).of(Item::Add);
            let added = self.show_spares(context, pressed, &discs.spares, place);
            return added.map(Change::AddDisc);
        }
        let before = look.clone();
        // 名前を書いている間は、キーを操作に使わない。書き終えた Enter と Esc も含む。
        let was_typing = std::mem::take(&mut self.is_typing);
        let mut chosen = None;
        let mut is_closing = false;
        if !was_typing {
            is_closing =
                is_newly_pressed(context, Key::Escape) || pressed.is_pressed(Button::South);
            chosen = self.read(pressed, count, look);
        }
        let clicked = self.draw(context, default_name, count, look, preview);
        chosen = clicked.or(chosen);
        match chosen {
            Some(Item::Name) => context.memory_mut(|memory| memory.request_focus(name_id())),
            Some(Item::Reset) => {
                *look = Look::default();
                self.rename(default_name);
                return Some(Change::Reset);
            }
            Some(Item::Pick) => return Some(Change::PickPicture),
            Some(Item::Screen) => return Some(Change::RemovePicture),
            Some(Item::Disc(index)) => {
                // 外したあとに、無いものを選んだままにしない。
                self.selected = Item::Add;
                return Some(Change::RemoveDisc(index));
            }
            Some(Item::Add) => {
                self.adding = Some(0);
                self.needs_scroll = true;
                context.request_repaint();
            }
            Some(Item::Close) => is_closing = true,
            Some(Item::Color) | None => {}
        }
        if is_closing {
            context.memory_mut(|memory| memory.surrender_focus(name_id()));
            return Some(Change::Close);
        }
        // 名前は、1文字ごとではなく、書き終えたときに覚える。
        self.is_typing = context.memory(|memory| memory.has_focus(name_id()));
        (!self.is_typing && (was_typing || *look != before)).then_some(Change::Look)
    }

    /// ボタンの操作を受け、決めたものを返す。
    fn read(&mut self, pressed: Buttons, discs: Option<usize>, look: &mut Look) -> Option<Item> {
        let is_pressed = |button| pressed.is_pressed(button);
        if is_pressed(Button::Up) {
            self.step(discs, -1, 0);
        } else if is_pressed(Button::Down) {
            self.step(discs, 1, 0);
        } else if is_pressed(Button::Left) || is_pressed(Button::Right) {
            let is_left = is_pressed(Button::Left);
            if self.selected == Item::Color {
                let step = if is_left { COLORS.len() - 1 } else { 1 };
                choose_color(
                    look,
                    (look.color(self.standard_color) + step) % COLORS.len(),
                );
            } else {
                self.step(discs, 0, if is_left { -1 } else { 1 });
            }
        } else if is_pressed(Button::East) || is_pressed(Button::Start) {
            return Some(self.selected);
        }
        None
    }

    /// 選んでいるものを、段と、段の中の順で動かす。端では止まる。
    fn step(&mut self, discs: Option<usize>, down: isize, right: isize) {
        let rows = rows(discs);
        let places = rows.iter().enumerate();
        let place = places
            .filter_map(|(row, items)| {
                let column = items.iter().position(|item| *item == self.selected)?;
                Some((row, column))
            })
            .next();
        let Some((row, column)) = place else {
            return;
        };
        let items = &rows[row.saturating_add_signed(down).min(rows.len() - 1)];
        self.selected = items[column.saturating_add_signed(right).min(items.len() - 1)];
    }

    /// 画面を描き、クリックされたものを返す。
    fn draw(
        &mut self,
        context: &Context,
        default_name: &str,
        discs: Option<usize>,
        look: &mut Look,
        preview: impl FnOnce(&Painter, Rect, &Look),
    ) -> Option<Item> {
        let panel = egui::CentralPanel::default().frame(egui::Frame::new());
        let response = panel.show(context, |ui| {
            let places = Places::new(ui.max_rect(), discs);
            let painter = ui.painter().clone();
            draw_wall(&painter, ui.max_rect());
            draw_text(&painter, places.title, text!("customize.title"), 20.0, TEXT);
            let caption = |place: Rect, text: &str| {
                let left = place.left_top() - vec2(0.0, 8.0);
                let font = FontId::proportional(13.0);
                painter.text(left, Align2::LEFT_BOTTOM, text, font, FAINT);
            };

            let mut clicked = None;
            caption(places.name, text!("customize.name"));
            painter.rect_filled(places.name, 8.0, PANEL);
            let edit = egui::TextEdit::singleline(&mut self.name)
                .id(name_id())
                .char_limit(MAX_NAME)
                .font(FontId::proportional(15.0))
                .text_color(TEXT)
                .frame(false);
            let response = ui.put(places.name.shrink2(vec2(12.0, 6.0)), edit);
            if response.has_focus() {
                self.selected = Item::Name;
            }
            let name = self.name.trim();
            let is_changed = !name.is_empty() && name != default_name.trim();
            look.name = is_changed.then(|| name.to_owned());

            caption(places.color, text!("customize.color"));
            let color = look.color(self.standard_color);
            for (index, shell) in COLORS.iter().enumerate() {
                let center = places.swatch(index);
                let area = Rect::from_center_size(center, vec2(SWATCH + 6.0, SWATCH + 6.0));
                let response = ui.interact(area, ui.id().with(("color", index)), Sense::CLICK);
                painter.circle_filled(center, SWATCH / 2.0, shell.body);
                if index == color {
                    painter.circle_stroke(center, SWATCH / 2.0 + 3.0, Stroke::new(2.5, TEXT));
                }
                if response.clicked() {
                    choose_color(look, index);
                    self.selected = Item::Color;
                    clicked = Some(Item::Color);
                }
            }

            caption(places.pick, text!("customize.label"));
            for (place, item, text) in [
                (places.pick, Item::Pick, text!("customize.pick")),
                (places.screen, Item::Screen, text!("customize.screen")),
                (places.reset, Item::Reset, text!("customize.reset")),
                (places.close, Item::Close, text!("common.close")),
            ] {
                let response = ui.interact(place, ui.id().with(text), Sense::CLICK);
                painter.rect_filled(place, 8.0, PANEL);
                draw_text(&painter, place.center(), text, 14.0, TEXT);
                if response.clicked() {
                    self.selected = item;
                    clicked = Some(item);
                }
            }

            if let Some(count) = discs {
                caption(places.disc(0), text!("customize.discs"));
                if let Some(item) = show_discs(ui, &places, count) {
                    self.selected = item;
                    clicked = Some(item);
                }
            }

            let selected = places.of(self.selected);
            let stroke = Stroke::new(3.0, HIGHLIGHT);
            painter.rect_stroke(selected.expand(2.0), 9.0, stroke, StrokeKind::Outside);
            preview(&painter, places.preview, look);
            clicked
        });
        response.inner
    }

    /// 足すディスクの一覧を、`button` の横に出す。決めたものの番号を返す。
    fn show_spares(
        &mut self,
        context: &Context,
        pressed: Buttons,
        spares: &[&str],
        button: Rect,
    ) -> Option<usize> {
        let mut selected = self.adding?.min(spares.len().saturating_sub(1));
        for (button, next) in [
            (Button::Up, selected.saturating_sub(1)),
            (Button::Down, (selected + 1).min(spares.len().max(1) - 1)),
        ] {
            if pressed.is_pressed(button) {
                (selected, self.needs_scroll) = (next, true);
            }
        }
        let is_decided = pressed.is_pressed(Button::East) || pressed.is_pressed(Button::Start);
        let mut chosen = is_decided.then_some(selected);
        let mut is_closing =
            is_newly_pressed(context, Key::Escape) || pressed.is_pressed(Button::South);

        let window = context.content_rect();
        let count = spares.len().clamp(1, LIST_ROWS) as f32;
        let size = vec2(LIST_WIDTH, LIST_ROW * count + 2.0 * LIST_MARGIN);
        let list = beside(button, size, window);
        let area = egui::Area::new(Id::new("spare_discs"))
            .order(egui::Order::Foreground)
            .fixed_pos(window.min);
        area.show(context, |ui| {
            // 一覧の外を押すと、閉じる。後ろのボタンは押させない。
            let back = ui.allocate_rect(window, Sense::CLICK);
            is_closing |= back.clicked();
            let radius = CornerRadius::same(12);
            let shadow = Shadow {
                offset: [0, 8],
                blur: 28,
                spread: 0,
                color: egui::Color32::from_black_alpha(190),
            };
            ui.painter().add(shadow.as_shape(list, radius));
            ui.painter().rect_filled(list, radius, TEXT);
            if spares.is_empty() {
                let text = text!("customize.no_spares");
                draw_text(ui.painter(), list.center(), text, 13.0, INK);
                return;
            }
            let inside = egui::UiBuilder::new().max_rect(list.shrink(LIST_MARGIN));
            ui.scope_builder(inside, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for (index, name) in spares.iter().enumerate() {
                        let size = vec2(ui.available_width(), LIST_ROW);
                        let (row, response) = ui.allocate_exact_size(size, Sense::CLICK);
                        if is_pointed(&response) {
                            selected = index;
                        }
                        if response.clicked() {
                            chosen = Some(index);
                        }
                        if index == selected && std::mem::take(&mut self.needs_scroll) {
                            ui.scroll_to_rect(row, None);
                        }
                        if ui.is_rect_visible(row) {
                            draw_spare(ui.painter(), row, name, index == selected);
                        }
                    }
                });
            });
        });
        let chosen = chosen.filter(|index| *index < spares.len());
        let is_open = chosen.is_none() && !is_closing;
        self.adding = is_open.then_some(selected);
        chosen
    }
}

/// `button` の右に、下の端を少し下げて置く。ウィンドウからはみ出すなら、中へずらす。
fn beside(button: Rect, size: Vec2, window: Rect) -> Rect {
    let corner = button.right_bottom() + vec2(12.0, 8.0 - size.y);
    placed(corner, size, window.shrink(10.0))
}

fn draw_spare(painter: &Painter, row: Rect, name: &str, is_selected: bool) {
    if is_selected {
        painter.rect_filled(row, 8.0, INK.gamma_multiply(0.12));
    }
    draw_small_disc(painter, row.left_center() + vec2(22.0, 0.0), 11.0, TEXT);
    let left = row.left_center() + vec2(44.0, 0.0);
    let width = row.right() - 8.0 - left.x;
    draw_elided(painter, left, name, 14.0, INK, width, Align::LEFT);
}

/// 印として出す、小さなディスク。`back` は、穴から見える色。
fn draw_small_disc(painter: &Painter, center: Pos2, radius: f32, back: egui::Color32) {
    let silver = egui::Color32::from_rgb(0xA9, 0xAF, 0xB8);
    painter.circle_filled(center, radius, silver);
    painter.circle_filled(center, radius * 0.27, back);
}

/// 組のディスクと、「足す」のボタン。クリックされたものを返す。
fn show_discs(ui: &Ui, places: &Places, count: usize) -> Option<Item> {
    let painter = ui.painter();
    let is_wide = places.disc(0).width() >= WIDE_DISC;
    for index in 0..count {
        let place = places.disc(index);
        painter.rect_filled(place, 8.0, PANEL);
        let text = if is_wide {
            draw_small_disc(painter, place.left_center() + vec2(20.0, 0.0), 9.0, PANEL);
            text!("disc.number", number = index + 1)
        } else {
            (index + 1).to_string()
        };
        // 1枚目は外せないので、印を出さず、文字をまん中に寄せる。
        let shift = match (is_wide, index) {
            (true, 0) => 14.0,
            (true, _) => 6.0,
            (false, 0) => 0.0,
            (false, _) => -7.0,
        };
        let center = place.center() + vec2(shift, 0.0);
        draw_text(painter, center, &text, 14.0, TEXT);
        if index > 0 {
            let inset = if is_wide { 15.0 } else { 11.0 };
            let center = place.right_center() - vec2(inset, 0.0);
            let stroke = Stroke::new(1.5, FAINT);
            for y in [-4.0, 4.0] {
                let half = vec2(4.0, y);
                painter.line_segment([center - half, center + half], stroke);
            }
        }
    }
    let mut clicked = None;
    for item in disc_items(count) {
        let place = places.of(item);
        if item == Item::Add {
            let text = if is_wide {
                text!("customize.add_disc")
            } else {
                "＋"
            };
            painter.rect_filled(place, 8.0, PANEL);
            draw_text(painter, place.center(), text, 14.0, TEXT);
        }
        let id = ui.id().with(("disc", place.left() as i32));
        if ui.interact(place, id, Sense::CLICK).clicked() {
            clicked = Some(item);
        }
    }
    clicked
}

fn name_id() -> Id {
    Id::new("cartridge_name")
}

fn choose_color(look: &mut Look, index: usize) {
    look.color = Some(COLORS[index].name.to_owned());
}

/// ものの位置。
struct Places {
    title: Pos2,
    preview: Rect,
    name: Rect,
    color: Rect,
    pick: Rect,
    screen: Rect,
    /// 組のディスクの数と、それを並べる段。
    count: usize,
    discs: Rect,
    reset: Rect,
    close: Rect,
}

impl Places {
    /// `discs` は、組のディスクの数。カセットなら `None`。
    fn new(area: Rect, discs: Option<usize>) -> Self {
        let added = if discs.is_some() { DISCS_HEIGHT } else { 0.0 };
        let height = HEIGHT + added;
        let size = vec2((area.width() - 2.0 * MARGIN).min(WIDTH), height);
        let area = Rect::from_center_size(area.center(), size);
        let body = area.with_min_y(area.top() + 52.0);
        let (preview, form) = body.split_left_right_at_x(body.left() + PREVIEW_WIDTH);
        let form = form.with_min_x(form.left() + 24.0);
        let row = |y: f32, height: f32| {
            let corner = pos2(form.left(), form.top() + y);
            Rect::from_min_size(corner, vec2(form.width(), height))
        };
        let halves = |y: f32| {
            let row = row(y, 32.0);
            let half = (row.width() - 12.0) / 2.0;
            (
                row.with_max_x(row.left() + half),
                row.with_min_x(row.right() - half),
            )
        };
        let (pick, screen) = halves(192.0);
        let (reset, close) = halves(238.0 + added);
        Self {
            title: pos2(area.center().x, area.top() + 18.0),
            preview,
            name: row(22.0, 34.0),
            color: row(92.0, 64.0),
            pick,
            screen,
            count: discs.unwrap_or(0),
            discs: row(260.0, 32.0),
            reset,
            close,
        }
    }

    /// `index` 枚目のディスクの場所。最後のディスクの次は、「足す」の場所。
    fn disc(&self, index: usize) -> Rect {
        let count = (self.count + 1).min(MAX_DISCS) as f32;
        let width = (self.discs.width() - DISC_GAP * (count - 1.0)) / count;
        let width = width.min(DISC_WIDTH);
        let left = (width + DISC_GAP) * index as f32;
        let corner = self.discs.min + vec2(left, 0.0);
        Rect::from_min_size(corner, vec2(width, self.discs.height()))
    }

    fn of(&self, item: Item) -> Rect {
        match item {
            Item::Name => self.name,
            Item::Color => self.color,
            Item::Pick => self.pick,
            Item::Screen => self.screen,
            Item::Disc(index) => self.disc(index),
            Item::Add => self.disc(self.count),
            Item::Reset => self.reset,
            Item::Close => self.close,
        }
    }

    /// 色は、2段に分けて並べる。
    fn swatch(&self, index: usize) -> Pos2 {
        let columns = COLORS.len().div_ceil(2);
        let step = self.color.width() / columns as f32;
        let (row, column) = (index / columns, index % columns);
        self.color.left_top() + vec2(step * (column as f32 + 0.5), 16.0 + 32.0 * row as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, RawInput};

    struct Screen {
        default_name: String,
        customize: Customize,
        /// 組のディスクの数と、足せるディスクの名前。
        discs: Option<(usize, Vec<String>)>,
        look: Look,
        context: Context,
    }

    impl Screen {
        fn new() -> Self {
            Self::of("a")
        }

        fn of(default_name: &str) -> Self {
            let mut screen = Self {
                default_name: default_name.to_owned(),
                customize: Customize::new(0, default_name, "gray"),
                discs: None,
                look: Look::default(),
                context: Context::default(),
            };
            screen.update(&[], vec![]);
            screen
        }

        fn update(&mut self, pressed: &[Button], events: Vec<Event>) -> Option<Change> {
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(820.0, 740.0))),
                events,
                ..Default::default()
            };
            let pressed = Buttons::from_iter(pressed.iter().copied());
            let mut change = None;
            let _ = self.context.clone().run(raw, |context| {
                let look = &mut self.look;
                let discs = self.discs.as_ref().map(|(count, spares)| Discs {
                    count: *count,
                    spares: spares.iter().map(String::as_str).collect(),
                });
                let default_name = &self.default_name;
                change =
                    self.customize
                        .show(context, pressed, default_name, discs, look, |_, _, _| {});
            });
            change
        }

        fn is_typing(&self) -> bool {
            self.context.memory(|memory| memory.has_focus(name_id()))
        }
    }

    /// キーを押して離す。
    fn tap(key: Key) -> Vec<Event> {
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        vec![event(true), event(false)]
    }

    #[test]
    fn names_are_kept_when_finished() {
        let mut screen = Screen::new();
        assert_eq!(screen.update(&[Button::East], vec![]), None);
        assert!(screen.is_typing());
        // 書いている間は、キーに割り当てたボタンでは動かない。
        let written = vec![Event::Text("金x".to_owned())];
        assert_eq!(screen.update(&[Button::East, Button::Down], written), None);
        assert_eq!(screen.customize.selected, Item::Name);
        let change = screen.update(&[Button::Start], tap(Key::Enter));
        assert_eq!(change, Some(Change::Look));
        assert!(!screen.is_typing());
        assert_eq!(screen.look.name.as_deref(), Some("a金x"));
        assert_eq!(screen.update(&[], vec![]), None);
    }

    #[test]
    fn any_file_name_can_be_the_start_of_a_name() {
        let long = "長".repeat(60);
        for default_name in [" a ", &long] {
            let mut screen = Screen::of(default_name);
            assert_eq!(screen.look, Look::default(), "{default_name:?}");
            screen.update(&[Button::East], vec![]);
            screen.update(&[], vec![Event::Text("金".to_owned())]);
            let expected = format!("{default_name}金");
            assert_eq!(screen.look.name.as_deref(), Some(expected.trim()));
        }
    }

    #[test]
    fn escape_leaves_the_name_before_closing() {
        let mut screen = Screen::new();
        screen.update(&[Button::East], vec![]);
        screen.update(&[], vec![]);
        let change = screen.update(&[], tap(Key::Escape));
        assert_eq!(change, Some(Change::Look));
        let change = screen.update(&[], tap(Key::Escape));
        assert_eq!(change, Some(Change::Close));
    }

    #[test]
    fn every_color_can_be_chosen_with_buttons() {
        let mut screen = Screen::new();
        screen.update(&[Button::Down], vec![]);
        let first = screen.look.color("gray");
        for step in 1..=COLORS.len() {
            assert_eq!(screen.update(&[Button::Right], vec![]), Some(Change::Look));
            assert_eq!(screen.look.color("gray"), (first + step) % COLORS.len());
        }
        screen.update(&[Button::Left], vec![]);
        let expected = (first + COLORS.len() - 1) % COLORS.len();
        assert_eq!(screen.look.color("gray"), expected);
    }

    #[test]
    fn every_button_can_be_reached() {
        let mut screen = Screen::new();
        screen.look.color = Some("red".to_owned());
        let mut press = |button| screen.update(&[button], vec![]);
        for _ in 0..2 {
            assert_eq!(press(Button::Down), None);
        }
        assert_eq!(press(Button::East), Some(Change::PickPicture));
        assert_eq!(press(Button::Right), None);
        assert_eq!(press(Button::East), Some(Change::RemovePicture));
        assert_eq!(press(Button::Down), None);
        assert_eq!(press(Button::Down), None);
        assert_eq!(press(Button::East), Some(Change::Close));
        assert_eq!(press(Button::Left), None);
        assert_eq!(press(Button::East), Some(Change::Reset));
        assert_eq!(screen.look, Look::default());
    }

    #[test]
    fn everything_fits_in_the_smallest_window() {
        let area = Rect::from_min_size(Pos2::ZERO, crate::MIN_SIZE.into());
        for discs in [None, Some(1), Some(MAX_DISCS - 1), Some(MAX_DISCS)] {
            let places = Places::new(area, discs);
            assert!(area.contains_rect(places.preview));
            let items: Vec<_> = rows(discs).into_iter().flatten().collect();
            for (index, item) in items.iter().enumerate() {
                let place = places.of(*item);
                assert!(area.contains_rect(place), "{discs:?} {item:?}");
                for other in &items[..index] {
                    let other = places.of(*other);
                    assert!(!other.intersects(place), "{discs:?} {item:?}");
                }
            }
        }
        let places = Places::new(area, None);
        let radius = SWATCH / 2.0 + 3.0;
        for index in 0..COLORS.len() {
            let circle =
                Rect::from_center_size(places.swatch(index), vec2(1.0, 1.0) * 2.0 * radius);
            assert!(places.color.expand(4.0).contains_rect(circle), "{index}");
        }
    }

    fn with_discs(count: usize, spares: &[&str]) -> Screen {
        let mut screen = Screen::new();
        let spares = spares.iter().map(|name| name.to_string()).collect();
        screen.discs = Some((count, spares));
        screen.customize.selected = Item::Add;
        screen.update(&[], vec![]);
        screen
    }

    fn click(screen: &mut Screen, at: Pos2) -> Option<Change> {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let events = [Event::PointerMoved(at), button(true), button(false)];
        let changes = events.map(|event| screen.update(&[], vec![event]));
        changes.into_iter().flatten().next()
    }

    #[test]
    fn a_disc_is_added_from_the_list() {
        let mut screen = with_discs(1, &["x", "y", "z"]);
        for button in [Button::East, Button::Down, Button::Down, Button::Down] {
            assert_eq!(screen.update(&[button], vec![]), None);
        }
        assert_eq!(screen.customize.adding, Some(2));
        screen.update(&[Button::Up], vec![]);
        let change = screen.update(&[Button::East], vec![]);
        assert_eq!(change, Some(Change::AddDisc(1)));
        assert_eq!(screen.customize.adding, None);

        // 一覧の行も、外側も、マウスで押せる。
        let window = Rect::from_min_size(Pos2::ZERO, vec2(820.0, 740.0));
        let add = Places::new(window, Some(1)).of(Item::Add);
        assert_eq!(click(&mut screen, add.center()), None);
        assert_eq!(screen.customize.adding, Some(0));
        screen.update(&[], vec![]);
        let size = vec2(LIST_WIDTH, 3.0 * LIST_ROW + 2.0 * LIST_MARGIN);
        let list = beside(add, size, window);
        let last = pos2(list.center().x, list.bottom() - LIST_MARGIN - 5.0);
        assert_eq!(click(&mut screen, last), Some(Change::AddDisc(2)));
        click(&mut screen, add.center());
        screen.update(&[], vec![]);
        // 後ろの「閉じる」を押しても、一覧が閉じるだけ。
        let close = Places::new(window, Some(1)).of(Item::Close);
        assert_eq!(
            click(&mut screen, close.left_center() + vec2(4.0, 0.0)),
            None
        );
        assert_eq!(screen.customize.adding, None);
    }

    #[test]
    fn the_list_is_closed_without_leaving() {
        for spares in [&["x"][..], &[]] {
            let mut screen = with_discs(1, spares);
            screen.update(&[Button::East], vec![]);
            assert_eq!(screen.customize.adding, Some(0));
            assert_eq!(screen.update(&[Button::South], vec![]), None);
            assert_eq!(screen.customize.adding, None);
        }
        // 足すものが無いときは、決めても何も起きない。
        let mut screen = with_discs(1, &[]);
        for button in [Button::East, Button::Down, Button::East] {
            assert_eq!(screen.update(&[button], vec![]), None);
        }
    }

    #[test]
    fn discs_are_removed_with_their_buttons() {
        let mut screen = with_discs(3, &[]);
        screen.update(&[Button::Left], vec![]);
        assert_eq!(screen.customize.selected, Item::Disc(2));
        let change = screen.update(&[Button::East], vec![]);
        assert_eq!(change, Some(Change::RemoveDisc(2)));
        assert_eq!(screen.customize.selected, Item::Add);
        // 1枚目は、押しても外れない。
        let window = Rect::from_min_size(Pos2::ZERO, vec2(820.0, 740.0));
        let places = Places::new(window, Some(3));
        assert_eq!(click(&mut screen, places.disc(0).center()), None);
        let change = click(&mut screen, places.disc(1).center());
        assert_eq!(change, Some(Change::RemoveDisc(1)));
    }

    #[test]
    fn the_last_disc_is_selected_when_no_more_can_be_added() {
        let mut screen = with_discs(MAX_DISCS - 1, &["x"]);
        screen.update(&[Button::East], vec![]);
        let change = screen.update(&[Button::East], vec![]);
        assert_eq!(change, Some(Change::AddDisc(0)));
        screen.discs = Some((MAX_DISCS, vec!["y".to_owned()]));
        screen.update(&[], vec![]);
        assert_eq!(screen.customize.selected, Item::Disc(MAX_DISCS - 1));
        screen.update(&[Button::Left], vec![]);
        let change = screen.update(&[Button::East], vec![]);
        assert_eq!(change, Some(Change::RemoveDisc(MAX_DISCS - 2)));
    }

    #[test]
    fn the_list_is_opened_at_the_selected_disc() {
        let names: Vec<_> = (0..20).map(|index| index.to_string()).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let mut screen = with_discs(1, &names);
        let wait = |screen: &mut Screen| {
            for _ in 0..90 {
                screen.update(&[], vec![]);
            }
        };
        screen.update(&[Button::East], vec![]);
        for _ in 1..names.len() {
            screen.update(&[Button::Down], vec![]);
        }
        wait(&mut screen);
        screen.update(&[Button::South], vec![]);
        screen.update(&[Button::East], vec![]);
        assert_eq!(screen.customize.adding, Some(0));
        wait(&mut screen);
        let window = Rect::from_min_size(Pos2::ZERO, vec2(820.0, 740.0));
        let add = Places::new(window, Some(1)).of(Item::Add);
        let size = vec2(LIST_WIDTH, LIST_ROW * LIST_ROWS as f32 + 2.0 * LIST_MARGIN);
        let first = beside(add, size, window).center_top() + vec2(0.0, LIST_MARGIN + 5.0);
        assert_eq!(click(&mut screen, first), Some(Change::AddDisc(0)));
    }

    #[test]
    fn the_list_stays_in_the_window() {
        for window in [crate::SIZE, crate::MIN_SIZE] {
            let window = Rect::from_min_size(Pos2::ZERO, window.into());
            for count in 1..MAX_DISCS {
                let add = Places::new(window, Some(count)).of(Item::Add);
                let size = vec2(LIST_WIDTH, LIST_ROW * LIST_ROWS as f32 + 2.0 * LIST_MARGIN);
                assert!(window.contains_rect(beside(add, size, window)));
            }
        }
    }
}
