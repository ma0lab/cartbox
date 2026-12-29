//! 棚の並べ方。機種のタブ・並べ替え・検索と、一覧の1つ1つの場所を決める。

use std::path::Path;

use cartbox_core_api::{Button, Buttons, SystemInfo};
use cartbox_text::{get, text};
use eframe::egui::{
    self, Align2, Color32, FontId, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};
use serde::{Deserialize, Serialize};

use crate::colors::{FAINT, TEXT, WALL};
use crate::icons::Icon;
use crate::popup::{self, Popup};
use crate::sets;
use crate::settings::or_default;
use crate::widgets::text_width;

/// 左右の余白。
pub const MARGIN: f32 = 28.0;
pub const ROW_HEIGHT: f32 = 96.0;
const ROW_GAP: f32 = 8.0;
/// 棚の1段の高さと、横に並べる間隔。段の間は空けない。
pub const CARD_HEIGHT: f32 = 146.0;
const CARD_GAP: f32 = 10.0;
/// 棚の1つ分の幅の下限。入るだけ横に並べる。
const CARD_WIDTH: f32 = 150.0;
/// 一覧の下の余白。
const BOTTOM: f32 = 8.0;
/// 棚の左右の端の、続きがあることを見せる矢印の幅。
pub const SIDE: f32 = 46.0;

/// 一覧の上の、タブなどの帯。
const BAR_MARGIN: f32 = 11.0;
const CHIP_HEIGHT: f32 = 34.0;
const CHIP_PADDING: f32 = 13.0;
const CHIP_GAP: f32 = 4.0;
const CHIP_TEXT: f32 = 14.0;
/// 絵だけのボタンの幅。
const ICON_WIDTH: f32 = 42.0;
/// 並べ替えの、三角の分の幅。
const ARROW_WIDTH: f32 = 16.0;
const SEARCH_WIDTH: f32 = 190.0;
const ORDER_WIDTH: f32 = 220.0;
/// 検索の文字数の上限。
const MAX_QUERY: usize = 40;

/// 棚に出すゲームの種類。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    #[default]
    All,
    Favorites,
    /// 機種のID。
    System(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// 最後に遊んだ順。
    Recent,
    #[default]
    Name,
    Playtime,
}

/// 並べ替えの種類と、名前・添える説明のキー。説明の無いものは、空にする。
const ORDERS: [(Order, popup::Item); 3] = [
    (Order::Name, ("browse.name", "browse.name_note")),
    (Order::Recent, ("browse.recent", "")),
    (Order::Playtime, ("browse.playtime", "")),
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arrangement {
    #[default]
    Cards,
    Rows,
}

/// 次に起動したときのために、覚えておくもの。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    #[serde(deserialize_with = "or_default")]
    pub tab: Tab,
    #[serde(deserialize_with = "or_default")]
    pub order: Order,
    #[serde(deserialize_with = "or_default")]
    pub arrangement: Arrangement,
}

/// 並べるゲーム。最後に遊んだ順に渡す。
pub struct Item<'a> {
    pub name: &'a str,
    /// 検索では、ファイルの名前でも見つかるようにする。
    pub path: &'a Path,
    pub system: &'static SystemInfo,
    pub is_favorite: bool,
    pub playtime: u64,
}

#[derive(Default)]
pub struct Browse {
    pub view: View,
    /// 検索の文字。検索していなければ `None`。
    query: Option<String>,
    /// 検索の欄を出したばかりで、まだ文字を打てない。
    needs_focus: bool,
    /// 並べ替えを選ぶメニュー。
    orders: Option<Popup>,
}

impl Browse {
    /// 棚に出すゲームの番号を、出す順に返す。
    pub fn arrange(&self, items: &[Item]) -> Vec<usize> {
        let tab = self.tab(items);
        let words = folded(self.query.as_deref().unwrap_or_default());
        let words: Vec<_> = words.split_whitespace().collect();
        let is_shown = |item: &Item| {
            let is_in_tab = match &tab {
                Tab::All => true,
                Tab::Favorites => item.is_favorite,
                Tab::System(id) => item.system.id == id,
            };
            is_in_tab
                && (words.is_empty() || {
                    let names = [folded(item.name), folded(&sets::stem(item.path))];
                    let is_found = |word: &&str| names.iter().any(|name| name.contains(*word));
                    words.iter().all(is_found)
                })
        };
        let mut shown: Vec<_> = (0..items.len())
            .filter(|index| is_shown(&items[*index]))
            .collect();
        match self.view.order {
            Order::Recent => {}
            Order::Name => shown.sort_by_cached_key(|index| folded(items[*index].name)),
            Order::Playtime => {
                shown.sort_by_key(|index| std::cmp::Reverse(items[*index].playtime));
            }
        }
        // 棚では、機種ごとにまとめ、並べ替えは、その中だけに効かせる。
        if self.view.arrangement == Arrangement::Cards {
            shown.sort_by_key(|index| {
                let id = items[*index].system.id;
                crate::systems::all().position(|system| system.id == id)
            });
        }
        shown
    }

    /// いま出しているタブ。選んだ機種のゲームが1つも無ければ、すべて出す。
    fn tab(&self, items: &[Item]) -> Tab {
        match &self.view.tab {
            Tab::System(id) if items.iter().all(|item| item.system.id != id) => Tab::All,
            tab => tab.clone(),
        }
    }

    /// 1つも出ないときに、代わりに出す文字。
    pub fn reason(&self) -> &'static str {
        let query = self.query.as_deref().unwrap_or_default();
        if !query.trim().is_empty() {
            text!("browse.nothing_found")
        } else {
            text!("browse.no_favorites")
        }
    }

    /// すべてのゲームが出るようにする。
    pub fn show_all(&mut self) {
        self.query = None;
        self.view.tab = Tab::All;
    }

    /// となりのタブに変える。端の次は、反対の端になる。
    pub fn move_tab(&mut self, pressed: Buttons, items: &[Item]) {
        let tabs = tabs(items);
        let now = self.tab(items);
        let now = tabs.iter().position(|(tab, _)| *tab == now).unwrap_or(0);
        let step = if pressed.is_pressed(Button::L1) {
            tabs.len() - 1
        } else if pressed.is_pressed(Button::R1) {
            1
        } else {
            return;
        };
        self.view.tab = tabs[(now + step) % tabs.len()].0.clone();
    }

    pub fn open_search(&mut self) {
        self.query.get_or_insert_default();
        self.needs_focus = true;
    }

    /// 検索をやめる。検索していなければ `false`。
    pub fn close_search(&mut self) -> bool {
        self.needs_focus = false;
        self.query.take().is_some()
    }

    /// 検索の文字を打っているか。打ったキーを、ボタンとして使わないために確かめる。
    pub fn is_typing(&self, context: &egui::Context) -> bool {
        self.needs_focus || context.memory(|memory| memory.has_focus(search_id()))
    }

    pub fn is_choosing_order(&self) -> bool {
        self.orders.is_some()
    }

    pub fn close_orders(&mut self) {
        self.orders = None;
    }

    /// 並べ替えを選ぶメニューを、出していれば出す。
    pub fn show_orders(&mut self, context: &egui::Context, pressed: Buttons) {
        let Some(orders) = &mut self.orders else {
            return;
        };
        let items = ORDERS.map(|(_, (name, note))| (get(name), get(note)));
        let change = orders.show(context, pressed, ORDER_WIDTH, 0.0, &items, |_, _| {});
        if let Some(change) = change {
            self.orders = None;
            if let popup::Change::Choose(index) = change {
                self.view.order = ORDERS[index].0;
            }
        }
    }

    /// タブなどの帯を `area` に出す。`is_usable` でなければ、押しても変わらない。
    pub fn show_bar(&mut self, ui: &mut Ui, area: Rect, items: &[Item], is_usable: bool) {
        // 後ろを通る一覧が、透けたり、押されたりしないようにする。
        ui.interact(area, ui.id().with("bar"), Sense::CLICK);
        let painter = ui.painter().clone();
        let tabs = tabs(items);
        let places = Places::new(&painter, area.width(), &tabs, self);
        let shift = area.min.to_vec2();
        let now = self.tab(items);
        for (place, (tab, name)) in places.tabs.iter().zip(tabs) {
            let place = place.translate(shift);
            let response = chip(ui, place, &name, tab == now);
            let color = if tab == now { TEXT } else { FAINT };
            draw_name(&painter, place.left_center(), &name, color);
            if response.clicked() && is_usable {
                self.view.tab = tab;
            }
        }

        self.show_search(ui, places.search.translate(shift), is_usable);

        let place = places.order.translate(shift);
        let response = chip(ui, place, text!("browse.order"), self.orders.is_some());
        draw_name(&painter, place.left_center(), self.order_name(), FAINT);
        let arrow = place.right_center() - vec2(CHIP_PADDING + 3.0, 0.0);
        Icon::Down.draw(&painter, arrow, 5.0, FAINT);
        if response.clicked() && is_usable {
            let corner = pos2(place.right() - ORDER_WIDTH, place.bottom() + 4.0);
            let now = ORDERS
                .iter()
                .position(|(order, _)| *order == self.view.order);
            self.orders = Some(Popup::new(corner, now.unwrap_or(0)));
        }

        for (place, (arrangement, icon, name)) in places.arrangements.into_iter().zip([
            (Arrangement::Cards, Icon::Cards, text!("browse.as_shelf")),
            (Arrangement::Rows, Icon::Rows, text!("browse.as_list")),
        ]) {
            let place = place.translate(shift);
            let is_now = self.view.arrangement == arrangement;
            let response = chip(ui, place, name, is_now);
            let color = if is_now { TEXT } else { FAINT };
            icon.draw(&painter, place.center(), 9.0, color);
            if response.on_hover_text(name).clicked() && is_usable {
                self.view.arrangement = arrangement;
            }
        }
    }

    /// 検索のボタンか、文字を打つ欄。
    fn show_search(&mut self, ui: &mut Ui, place: Rect, is_usable: bool) {
        let painter = ui.painter().clone();
        let Some(query) = &mut self.query else {
            let response = chip(ui, place, text!("browse.search"), false);
            Icon::Search.draw(&painter, place.center(), 8.0, FAINT);
            if response.on_hover_text(text!("browse.search")).clicked() && is_usable {
                self.open_search();
            }
            return;
        };
        painter.rect_filled(place, 9.0, Color32::from_black_alpha(140));
        let edge = Stroke::new(1.0, TEXT.gamma_multiply(0.4));
        painter.rect_stroke(place, 9.0, edge, StrokeKind::Inside);
        let icon = place.left_center() + vec2(18.0, 0.0);
        Icon::Search.draw(&painter, icon, 7.0, FAINT);
        let close = place.with_min_x(place.right() - 30.0);
        let field = place
            .with_min_x(place.left() + 33.0)
            .with_max_x(close.left());
        let edit = egui::TextEdit::singleline(query)
            .id(search_id())
            .char_limit(MAX_QUERY)
            .font(FontId::proportional(CHIP_TEXT))
            .text_color(TEXT)
            .frame(false);
        let response = ui.put(field.shrink2(vec2(0.0, 6.0)), edit);
        if std::mem::take(&mut self.needs_focus) {
            response.request_focus();
        }
        let response = ui.interact(close, ui.id().with("end search"), Sense::CLICK);
        let color = if response.hovered() { TEXT } else { FAINT };
        Icon::Close.draw(&painter, close.center() - vec2(2.0, 0.0), 6.0, color);
        if response.clicked() {
            self.close_search();
        }
    }

    fn order_name(&self) -> &'static str {
        let order = ORDERS.iter().find(|(order, _)| *order == self.view.order);
        order.map_or("", |(_, (name, _))| get(name))
    }

    /// `width` の幅で出すときの、帯の高さ。
    pub fn bar_height(&self, painter: &Painter, width: f32, items: &[Item]) -> f32 {
        Places::new(painter, width, &tabs(items), self).height
    }

    #[cfg(test)]
    pub fn search(&mut self, text: &str) {
        self.query = Some(text.to_owned());
    }
}

/// 後ろを通る一覧を隠す、帯の背景。
pub fn draw_bar_back(painter: &Painter, area: Rect) {
    painter.rect_filled(area, 0.0, WALL[0]);
}

/// 帯の中の場所。左上の角からの長さで表す。
struct Places {
    tabs: Vec<Rect>,
    search: Rect,
    order: Rect,
    arrangements: [Rect; 2],
    height: f32,
}

impl Places {
    /// タブを左、残りを右に置く。1段に入らなければ、段を分ける。
    fn new(painter: &Painter, width: f32, tabs: &[(Tab, String)], browse: &Browse) -> Self {
        let name_width = |name: &str| text_width(painter, name, CHIP_TEXT) + 2.0 * CHIP_PADDING;
        let (left, right) = (MARGIN, width - MARGIN);
        let mut corner = pos2(left, BAR_MARGIN);
        let next_line = |corner: Pos2| pos2(left, corner.y + CHIP_HEIGHT + CHIP_GAP);
        let mut places = Vec::new();
        for (_, name) in tabs {
            let size = vec2(name_width(name), CHIP_HEIGHT);
            if corner.x > left && corner.x + size.x > right {
                corner = next_line(corner);
            }
            places.push(Rect::from_min_size(corner, size));
            corner.x += size.x + CHIP_GAP;
        }

        let search = if browse.query.is_some() {
            SEARCH_WIDTH
        } else {
            ICON_WIDTH
        };
        let order = name_width(browse.order_name()) + ARROW_WIDTH;
        let widths = [search, order, ICON_WIDTH, ICON_WIDTH];
        let total = widths.iter().sum::<f32>() + 3.0 * CHIP_GAP;
        if corner.x > left && corner.x + total > right {
            corner = next_line(corner);
        }
        corner.x = (right - total).max(left);
        let [search, order, cards, rows] = widths.map(|width| {
            let place = Rect::from_min_size(corner, vec2(width, CHIP_HEIGHT));
            corner.x += width + CHIP_GAP;
            place
        });
        Self {
            tabs: places,
            search,
            order,
            arrangements: [cards, rows],
            height: corner.y + CHIP_HEIGHT + BAR_MARGIN,
        }
    }
}

/// 帯の中のボタンの背景。
fn chip(ui: &Ui, place: Rect, name: &str, is_on: bool) -> Response {
    // 本体のボタンと同じ理由で、キーボードでは選べないようにする。
    let response = ui.interact(place, ui.id().with(("chip", name)), Sense::CLICK);
    let fill = match (is_on, response.hovered()) {
        (true, _) => 38,
        (false, true) => 16,
        (false, false) => 0,
    };
    let painter = ui.painter();
    painter.rect_filled(place, 9.0, Color32::from_white_alpha(fill));
    response
}

fn draw_name(painter: &Painter, left: Pos2, name: &str, color: Color32) {
    let left = left + vec2(CHIP_PADDING, 0.0);
    let font = FontId::proportional(CHIP_TEXT);
    painter.text(left, Align2::LEFT_CENTER, name, font, color);
}

fn search_id() -> egui::Id {
    egui::Id::new("shelf search")
}

/// タブと、その名前。機種は、ゲームのあるものだけを出す。
fn tabs(items: &[Item]) -> Vec<(Tab, String)> {
    let mut tabs = vec![
        (Tab::All, text!("browse.all").to_owned()),
        (Tab::Favorites, text!("browse.favorites").to_owned()),
    ];
    let systems = crate::systems::all().map(|system| system.id);
    let systems = systems.filter(|id| items.iter().any(|item| item.system.id == *id));
    tabs.extend(systems.map(|id| (Tab::System(id.to_owned()), id.to_uppercase())));
    tabs
}

/// 名前を比べるための形。大文字と小文字、ひらがなとカタカナ、全角と半角の英数字を、区別しない。
/// 文字の番号の順に並べると、英数字・かな・漢字の順になる。
fn folded(name: &str) -> String {
    let mut folded = String::new();
    for letter in name.trim().chars() {
        let letter = match letter {
            '\u{3000}' => ' ',
            'ァ'..='ヶ' => shifted(letter, -0x60),
            '！'..='～' => shifted(letter, -0xFEE0),
            _ => letter,
        };
        // Mac のファイルの名前では、濁点と半濁点が、かなと分かれていることがある。
        let last = folded.chars().next_back();
        if let Some(voiced) = last.and_then(|last| voiced(last, letter)) {
            folded.pop();
            folded.push(voiced);
        } else {
            folded.extend(letter.to_lowercase());
        }
    }
    folded
}

/// ひらがなの `letter` に、濁点か半濁点の `mark` を付けた文字。付けられなければ `None`。
fn voiced(letter: char, mark: char) -> Option<char> {
    let distance = match mark {
        '\u{3099}' if letter == 'う' => return Some('ゔ'),
        '\u{3099}' if "かきくけこさしすせそたちつてとはひふへほ".contains(letter) => {
            1
        }
        '\u{309A}' if "はひふへほ".contains(letter) => 2,
        _ => return None,
    };
    Some(shifted(letter, distance))
}

fn shifted(letter: char, distance: i32) -> char {
    let moved = letter as i32 + distance;
    char::from_u32(moved as u32).unwrap_or(letter)
}

/// 一覧の1段。
#[derive(Debug, Clone, Copy)]
struct Line {
    /// この段の始めの番号と、並べる数。
    first: usize,
    count: usize,
    /// 左へ動かした長さ。
    shift: f32,
}

/// 一覧の1つ1つの場所。
#[derive(Debug, Clone)]
pub struct Grid {
    /// ウィンドウの左の端で、一覧の一番上。
    corner: Pos2,
    width: f32,
    /// 1つ分の大きさと、間隔。
    size: Vec2,
    gap: Vec2,
    lines: Vec<Line>,
    /// 段の端から左右に動くと、となりの段に移る。
    is_wrapped: bool,
}

impl Grid {
    /// 縦一列に並べる。
    pub fn rows(corner: Pos2, width: f32, count: usize) -> Self {
        let size = vec2(width - 2.0 * MARGIN, ROW_HEIGHT);
        Self::wrapped(corner, width, size, vec2(0.0, ROW_GAP), 1, count)
    }

    /// 棚に、入りきらなければ下の段へ続けて並べる。
    pub fn cards(corner: Pos2, width: f32, count: usize) -> Self {
        let inside = width - 2.0 * MARGIN;
        let columns = card_columns(inside);
        let size = (inside + CARD_GAP) / columns as f32 - CARD_GAP;
        let size = vec2(size, CARD_HEIGHT);
        Self::wrapped(corner, width, size, vec2(CARD_GAP, 0.0), columns, count)
    }

    fn wrapped(
        corner: Pos2,
        width: f32,
        size: Vec2,
        gap: Vec2,
        columns: usize,
        count: usize,
    ) -> Self {
        let lines = (0..count).step_by(columns).map(|first| Line {
            first,
            count: columns.min(count - first),
            shift: 0.0,
        });
        Self {
            corner,
            width,
            size,
            gap,
            lines: lines.collect(),
            is_wrapped: true,
        }
    }

    /// `counts` の数ずつ、1段ずつの棚に並べる。入りきらない分は、右の外に続く。
    pub fn shelves(corner: Pos2, width: f32, counts: &[usize]) -> Self {
        let mut grid = Self::cards(corner, width, 0);
        grid.is_wrapped = false;
        let columns = card_columns(width - 2.0 * MARGIN);
        if counts.iter().any(|count| *count > columns) {
            // 右に続くことが分かるように、最後の1つを半分だけ見せる。
            grid.size.x = (width - MARGIN) / (columns as f32 + 0.5) - CARD_GAP;
        }
        let mut first = 0;
        for count in counts.iter().copied() {
            grid.lines.push(Line {
                first,
                count,
                shift: 0.0,
            });
            first += count;
        }
        grid
    }

    /// `index` 番目がある段。
    pub fn line(&self, index: usize) -> usize {
        self.lines
            .partition_point(|line| line.first + line.count <= index)
    }

    /// 段 `line` を、左へ `shift` だけ動かす。端より先へは動かさない。
    pub fn set_shift(&mut self, line: usize, shift: f32) {
        self.lines[line].shift = shift.clamp(0.0, self.max_shift(line));
    }

    pub fn max_shift(&self, line: usize) -> f32 {
        let count = self.lines[line].count as f32;
        let content = count * (self.size.x + self.gap.x) - self.gap.x + 2.0 * MARGIN;
        // 計算の誤差で、動かせることにならないようにする。
        let hidden = content - self.width;
        if hidden > 0.5 { hidden } else { 0.0 }
    }

    /// `index` 番目の全体が見えるまでの、段を動かす長さ。もう見えていれば、いまのまま。
    pub fn shift_to_show(&self, index: usize) -> f32 {
        let line = self.line(index);
        let shift = self.lines[line].shift;
        let place = self.place(index);
        let (left, right) = (self.corner.x, self.corner.x + self.width);
        // 端の矢印に隠れないようにする。
        let before = (left + SIDE - place.left()).max(0.0);
        let after = (place.right() - (right - SIDE)).max(0.0);
        (shift - before + after).clamp(0.0, self.max_shift(line))
    }

    /// `index` 番目の場所。
    pub fn place(&self, index: usize) -> Rect {
        let number = self.line(index);
        let line = self.lines[number];
        let cell = vec2((index - line.first) as f32, number as f32);
        let corner = self.corner + vec2(MARGIN - line.shift, 0.0);
        Rect::from_min_size(corner + cell * (self.size + self.gap), self.size)
    }

    /// 下の余白を含めた高さ。
    pub fn height(&self) -> f32 {
        let lines = self.lines.len() as f32;
        lines * (self.size.y + self.gap.y) - self.gap.y + BOTTOM
    }

    /// 段 `line` の、ウィンドウの端から端まで。何も無い段でもよい。
    pub fn board(&self, line: usize) -> Rect {
        let top = line as f32 * (self.size.y + self.gap.y);
        Rect::from_min_size(self.corner + vec2(0.0, top), vec2(self.width, self.size.y))
    }

    /// `area` に見える段を、上から順に。何も無い段も含める。
    pub fn boards(&self, area: Rect) -> impl Iterator<Item = Rect> {
        let boards = (0..).map(|line| self.board(line));
        boards
            .skip_while(move |board| board.bottom() <= area.top())
            .take_while(move |board| board.top() < area.bottom())
    }

    /// 十字キーで、`now` 番目から動いた先。端では止まる。
    pub fn next(&self, now: usize, pressed: Buttons) -> usize {
        let number = self.line(now);
        let Some(line) = self.lines.get(number) else {
            return now;
        };
        let range = if self.is_wrapped {
            0..self.lines.last().map_or(0, |line| line.first + line.count)
        } else {
            line.first..line.first + line.count
        };
        let is_wide = self.lines.iter().any(|line| line.count > 1);
        if pressed.is_pressed(Button::Up) {
            number
                .checked_sub(1)
                .map_or(now, |above| self.nearest(above, now))
        } else if pressed.is_pressed(Button::Down) {
            if number + 1 < self.lines.len() {
                self.nearest(number + 1, now)
            } else {
                now
            }
        } else if pressed.is_pressed(Button::Left) && is_wide {
            now.saturating_sub(1).max(range.start)
        } else if pressed.is_pressed(Button::Right) && is_wide {
            (now + 1).min(range.end - 1)
        } else {
            now
        }
    }

    /// 段 `line` の中で、いま見えている左右の位置が、`now` 番目に一番近いもの。
    fn nearest(&self, line: usize, now: usize) -> usize {
        let line = self.lines[line];
        let left = self.place(now).left() - self.corner.x - MARGIN + line.shift;
        let column = (left / (self.size.x + self.gap.x)).round().max(0.0) as usize;
        line.first + column.min(line.count - 1)
    }
}

/// 棚の `width` の幅に、横に並べる数。
fn card_columns(width: f32) -> usize {
    (((width + CARD_GAP) / (CARD_WIDTH + CARD_GAP)) as usize).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> Vec<Item<'static>> {
        let item = |name, id, is_favorite, playtime| Item {
            name,
            path: Path::new(""),
            system: crate::systems::all()
                .find(|system| system.id == id)
                .unwrap(),
            is_favorite,
            playtime,
        };
        vec![
            item("ロックマンX5", "ps1", true, 10),
            item("Pocket", "gba", false, 30),
            item("チョコボレーシング", "ps1", false, 0),
            item("bomber ファンタジーレース", "ps1", false, 30),
            item("逆転", "gba", true, 5),
            item("はじめの一歩", "gb", false, 0),
        ]
    }

    fn shown(browse: &Browse) -> Vec<&'static str> {
        let items = items();
        let shown = browse.arrange(&items);
        shown.into_iter().map(|index| items[index].name).collect()
    }

    #[test]
    fn games_are_listed_by_tab() {
        let mut browse = Browse::default();
        assert_eq!(shown(&browse).len(), 6);
        browse.view.tab = Tab::Favorites;
        assert_eq!(shown(&browse), ["逆転", "ロックマンX5"]);
        browse.view.tab = Tab::System("gba".to_owned());
        assert_eq!(shown(&browse), ["Pocket", "逆転"]);
        // ゲームの無い機種のタブは出ないので、すべて出す。
        browse.view.tab = Tab::System("sfc".to_owned());
        assert_eq!(shown(&browse).len(), 6);
    }

    #[test]
    fn tabs_go_around() {
        let mut browse = Browse::default();
        let mut seen = Vec::new();
        for _ in 0..5 {
            browse.move_tab(Buttons::from_iter([Button::R1]), &items());
            seen.push(browse.view.tab.clone());
        }
        let system = |id: &str| Tab::System(id.to_owned());
        let expected = [
            Tab::Favorites,
            system("gb"),
            system("gba"),
            system("ps1"),
            Tab::All,
        ];
        assert_eq!(seen, expected);
        browse.move_tab(Buttons::from_iter([Button::L1]), &items());
        assert_eq!(browse.view.tab, system("ps1"));
    }

    #[test]
    fn games_are_sorted_by_name_or_time() {
        let mut browse = Browse::default();
        browse.view.arrangement = Arrangement::Rows;
        let expected = [
            "bomber ファンタジーレース",
            "Pocket",
            "チョコボレーシング",
            "はじめの一歩",
            "ロックマンX5",
            "逆転",
        ];
        assert_eq!(shown(&browse), expected);
        // 同じ時間のものは、最後に遊んだ順のままにする。
        browse.view.order = Order::Playtime;
        assert_eq!(
            shown(&browse)[..3],
            ["Pocket", "bomber ファンタジーレース", "ロックマンX5"]
        );
    }

    #[test]
    fn shelves_keep_the_systems_apart_in_every_order() {
        let mut browse = Browse::default();
        for (order, expected) in [
            (
                Order::Name,
                [
                    "はじめの一歩",
                    "Pocket",
                    "逆転",
                    "bomber ファンタジーレース",
                    "チョコボレーシング",
                    "ロックマンX5",
                ],
            ),
            (
                Order::Recent,
                [
                    "はじめの一歩",
                    "Pocket",
                    "逆転",
                    "ロックマンX5",
                    "チョコボレーシング",
                    "bomber ファンタジーレース",
                ],
            ),
            (
                Order::Playtime,
                [
                    "はじめの一歩",
                    "Pocket",
                    "逆転",
                    "bomber ファンタジーレース",
                    "ロックマンX5",
                    "チョコボレーシング",
                ],
            ),
        ] {
            browse.view.order = order;
            assert_eq!(shown(&browse), expected, "{order:?}");
        }
    }

    #[test]
    fn games_are_found_by_a_part_of_the_name() {
        let mut browse = Browse::default();
        for (query, expected) in [
            (
                "れー",
                &["bomber ファンタジーレース", "チョコボレーシング"][..],
            ),
            ("BOMBER", &["bomber ファンタジーレース"]),
            ("ｘ５", &["ロックマンX5"]),
            ("レース　bom", &["bomber ファンタジーレース"]),
            ("ハジメ", &["はじめの一歩"]),
            ("無い", &[]),
        ] {
            browse.search(query);
            assert_eq!(shown(&browse), expected, "{query}");
        }
        browse.search(" ");
        assert_eq!(shown(&browse).len(), 6);
        // タブの中から探す。
        browse.search("れー");
        browse.view.tab = Tab::Favorites;
        assert!(shown(&browse).is_empty());
        assert!(browse.close_search() && !browse.close_search());
    }

    #[test]
    fn games_are_found_by_the_name_of_the_file() {
        let mut items = items();
        items[0].path = Path::new("ゲーム/SLPS-02395.cue");
        let mut browse = Browse::default();
        for (query, expected) in [
            ("ロックマン", &[0][..]),
            ("slps", &[0]),
            ("x5 02395", &[0]),
            ("逆転 slps", &[]),
            // フォルダと拡張子は、見ない。
            ("ゲーム", &[]),
            ("cue", &[]),
        ] {
            browse.search(query);
            assert_eq!(browse.arrange(&items), expected, "{query}");
        }
    }

    #[test]
    fn separate_voiced_marks_are_joined() {
        let mut items = items();
        items.truncate(1);
        items[0].name = "ホ\u{309A}ケモンカ\u{3099}ール ウ\u{3099}ェルト\u{3099}";
        let mut browse = Browse::default();
        for query in ["ポケモン", "がーる", "ヴェルド"] {
            browse.search(query);
            assert_eq!(browse.arrange(&items), [0], "{query}");
        }
        browse.search("ホケモン");
        assert!(browse.arrange(&items).is_empty());
        // 付けられない文字では、そのまま残す。
        for name in ["あ\u{3099}", "か\u{309A}", "\u{3099}"] {
            assert_eq!(folded(name), name);
        }
    }

    #[test]
    fn an_empty_search_does_not_say_not_found() {
        let mut browse = Browse::default();
        let reason = browse.reason();
        for query in ["", " ", "\u{3000}"] {
            browse.search(query);
            assert_eq!(browse.reason(), reason, "{query:?}");
        }
        browse.search("無い");
        assert_ne!(browse.reason(), reason);
    }

    #[test]
    fn the_selection_moves_in_the_grid() {
        let grid = Grid::cards(Pos2::ZERO, 820.0, 11);
        assert_eq!(grid.lines[0].count, 4);
        for (now, button, expected) in [
            (0, Button::Right, 1),
            (3, Button::Right, 4),
            (0, Button::Left, 0),
            (0, Button::Up, 0),
            (1, Button::Down, 5),
            (6, Button::Down, 10),
            // 下の段の、同じ列には無い。
            (7, Button::Down, 10),
            (8, Button::Down, 8),
            (10, Button::Right, 10),
            (9, Button::Up, 5),
        ] {
            let next = grid.next(now, Buttons::from_iter([button]));
            assert_eq!(next, expected, "{now} {button:?}");
        }
        let rows = Grid::rows(Pos2::ZERO, 820.0, 3);
        assert_eq!(rows.next(1, Buttons::from_iter([Button::Right])), 1);
        assert_eq!(rows.next(1, Buttons::from_iter([Button::Down])), 2);
        let empty = Grid::cards(Pos2::ZERO, 820.0, 0);
        assert_eq!(empty.next(0, Buttons::from_iter([Button::Down])), 0);
    }

    #[test]
    fn the_selection_moves_between_the_shelves() {
        // 0〜1、2〜4、5〜16 の3段。
        let mut grid = Grid::shelves(Pos2::ZERO, 820.0, &[2, 3, 12]);
        let next = |grid: &Grid, now, button| grid.next(now, Buttons::from_iter([button]));
        // 左右では、となりの棚へ移らない。
        assert_eq!(next(&grid, 1, Button::Right), 1);
        assert_eq!(next(&grid, 2, Button::Left), 2);
        assert_eq!(next(&grid, 16, Button::Right), 16);
        assert_eq!(next(&grid, 4, Button::Down), 7);
        assert_eq!(next(&grid, 7, Button::Up), 4);
        assert_eq!(next(&grid, 4, Button::Up), 1);
        // 棚を動かしていれば、見えている位置が近いものへ移る。
        let pitch = grid.place(6).left() - grid.place(5).left();
        grid.set_shift(2, 5.0 * pitch);
        assert_eq!(next(&grid, 2, Button::Down), 10);
        assert_eq!(next(&grid, 10, Button::Up), 2);
    }

    #[test]
    fn a_shelf_moves_until_the_game_is_seen() {
        for width in [crate::MIN_SIZE[0], crate::SIZE[0], 2000.0] {
            let mut grid = Grid::shelves(Pos2::ZERO, width, &[1, 40]);
            assert_eq!(grid.max_shift(0), 0.0);
            // 最後に見えているものは、途中で切れる。
            let last = (1..).find(|index| grid.place(*index).right() > width);
            assert!(grid.place(last.unwrap()).left() < width);
            for index in (1..41).chain((1..41).rev()) {
                let shift = grid.shift_to_show(index);
                grid.set_shift(1, shift);
                let place = grid.place(index);
                assert!(place.left() >= 0.0 && place.right() <= width, "{index}");
                assert_eq!(grid.shift_to_show(index), shift);
            }
            assert_eq!(grid.lines[1].shift, 0.0);
            grid.set_shift(1, f32::INFINITY);
            assert!((grid.place(40).right() - (width - MARGIN)).abs() < 0.01);
        }
        // 全部入るなら、動かない。
        let grid = Grid::shelves(Pos2::ZERO, 820.0, &[4, 2]);
        assert_eq!([0, 1].map(|line| grid.max_shift(line)), [0.0; 2]);
    }

    #[test]
    fn places_do_not_overlap_in_any_window() {
        for width in [crate::MIN_SIZE[0], crate::SIZE[0], 2000.0] {
            for grid in [Grid::cards, Grid::rows] {
                let grid = grid(Pos2::ZERO, width, 7);
                let list = Rect::from_min_size(Pos2::ZERO, vec2(width, grid.height()));
                let places: Vec<_> = (0..7).map(|index| grid.place(index)).collect();
                for (index, place) in places.iter().enumerate() {
                    assert!(list.contains_rect(*place), "{width}");
                    let mut others = places[..index].iter();
                    // 棚の段は、すき間なく続く。
                    assert!(others.all(|other| !other.shrink(0.1).intersects(*place)));
                }
            }
        }
    }

    #[test]
    fn boards_continue_to_the_bottom_of_the_window() {
        let grid = Grid::cards(pos2(0.0, 200.0), 820.0, 1);
        // 上へ動かしていても、見えている段だけを、すき間なく描く。
        let seen = Rect::from_min_max(pos2(0.0, 500.0), pos2(820.0, 1000.0));
        let boards: Vec<_> = grid.boards(seen).collect();
        assert!(boards[0].top() <= seen.top() && boards[0].bottom() > seen.top());
        assert!(boards.last().unwrap().bottom() >= seen.bottom());
        assert!(
            boards
                .windows(2)
                .all(|pair| pair[0].bottom() == pair[1].top())
        );
        assert_eq!(boards.len(), 4);
        assert_eq!((boards[0].left(), boards[0].right()), (0.0, 820.0));
    }

    #[test]
    fn the_bar_fits_in_any_window() {
        let context = egui::Context::default();
        crate::font::install(&context);
        let _ = context.run(egui::RawInput::default(), |context| {
            let painter = context.layer_painter(egui::LayerId::background());
            let mut browse = Browse::default();
            for width in [crate::MIN_SIZE[0], crate::SIZE[0]] {
                for query in [None, Some(String::new())] {
                    for (order, _) in ORDERS {
                        browse.query.clone_from(&query);
                        browse.view.order = order;
                        let places = Places::new(&painter, width, &tabs(&items()), &browse);
                        let mut all = places.tabs.clone();
                        all.extend([places.search, places.order]);
                        all.extend(places.arrangements);
                        let bar = Rect::from_min_size(Pos2::ZERO, vec2(width, places.height));
                        for (index, place) in all.iter().enumerate() {
                            assert!(bar.contains_rect(*place), "{width} {query:?} {order:?}");
                            assert!(all[..index].iter().all(|other| !other.intersects(*place)));
                        }
                    }
                }
            }
        });
    }
}
