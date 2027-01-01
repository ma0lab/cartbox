//! 何枚組かのゲームの、差すディスクを選ぶ画面。一覧を暗くして、まん中にディスクを並べる。

use std::time::{Duration, Instant};

use cartbox_core_api::{Button, Buttons};
use cartbox_text::text;
use eframe::egui::{
    Align, Color32, Key, Painter, Pos2, Rect, Response, Sense, Ui, Vec2, pos2, vec2,
};

use crate::colors::{FAINT, INK, TEXT};
use crate::controls::{is_decided, is_newly_pressed};
use crate::widgets::{draw_elided, draw_text, is_pointed, text_width};

/// 出るときと消えるときの時間。
const FADE: Duration = Duration::from_millis(160);
/// 後ろの一覧の暗さ。
const DARKNESS: u8 = 222;
/// 1段に並べる数。これより多ければ、2段に分ける。
const MOST_IN_ROW: usize = 4;
const GAP: Vec2 = vec2(28.0, 14.0);
const MARGIN: f32 = 24.0;
const TITLE_HEIGHT: f32 = 52.0;
const HINT_HEIGHT: f32 = 40.0;
/// ディスクと、その下の番号の間。番号の高さと左右の余白。
const LABEL_GAP: f32 = 10.0;
const LABEL_HEIGHT: f32 = 24.0;
const LABEL_PADDING: f32 = 11.0;
/// 選んでいるディスクを、持ち上げる高さ。
const LIFT: f32 = 6.0;
/// ディスクの大きさの刻み。ウィンドウの大きさを変える間に、絵を何枚も作らないようにする。
const SIZE_STEP: f32 = 6.0;

pub struct DiscPicker {
    /// 選んでいるカセットの番号。
    pub cartridge: usize,
    /// 開いたときに、本体に差さっているディスク。
    pub inserted: Option<usize>,
    selected: usize,
    opened_at: Instant,
    /// 差すことに決めたディスク。前のものが口から抜けるまで、ここに置いておく。
    chosen: Option<usize>,
    closed_at: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    /// この番号のディスクを、この場所から差す。
    Insert(usize, Rect),
    Close,
}

impl DiscPicker {
    /// `selected` は、始めに選んでおくディスク。`inserted` は、いま本体に差さっているディスク。
    pub fn new(cartridge: usize, selected: usize, inserted: Option<usize>) -> Self {
        Self {
            cartridge,
            inserted,
            selected,
            opened_at: Instant::now(),
            chosen: None,
            closed_at: None,
        }
    }

    /// 選んでいる途中か。
    pub fn is_open(&self) -> bool {
        self.chosen.is_none() && self.closed_at.is_none()
    }

    pub fn is_chosen(&self) -> bool {
        self.chosen.is_some()
    }

    /// 差すディスクを決めた。
    pub fn choose(&mut self, disc: usize) {
        self.chosen = Some(disc);
    }

    /// 消し始める。
    pub fn close(&mut self) {
        self.closed_at.get_or_insert_with(Instant::now);
    }

    /// 消え終わったか。
    pub fn is_gone(&self) -> bool {
        self.closed_at.is_some_and(|at| at.elapsed() >= FADE)
    }

    /// 出ている濃さ。
    fn opacity(&self) -> f32 {
        let passed = |at: Instant| at.elapsed().div_duration_f32(FADE).min(1.0);
        let left = self.closed_at.map_or(1.0, |at| 1.0 - passed(at));
        passed(self.opened_at) * left
    }

    /// 全体に重ねて出し、したことを返す。
    /// `draw` は、ディスクを1枚描く。最後の値は、選んでいるか。
    pub fn show(
        &mut self,
        ui: &Ui,
        pressed: Buttons,
        name: &str,
        (count, size): (usize, f32),
        draw: impl Fn(&Painter, Rect, bool),
    ) -> Option<Change> {
        let area = ui.max_rect();
        let layout = Layout::new(area, count, size);
        let mut change = None;
        // 下の一覧が押されたり動いたりしないよう、全体で受ける。選ばずに閉じたら、消えきる前から、一覧を使えるようにする。
        let back = (self.is_open() || self.is_chosen()).then(|| {
            ui.interact(
                area,
                ui.id().with("disc picker"),
                Sense::CLICK | Sense::DRAG,
            )
        });
        if self.is_open() {
            change = self.press(pressed, &layout);
            let is_outside = back.is_some_and(|back| is_clicked(&back));
            if is_outside || is_newly_pressed(ui.ctx(), Key::Escape) {
                change = Some(Change::Close);
            }
            for index in 0..count {
                let id = ui.id().with(("picked disc", index));
                let response = ui.interact(layout.cell(index), id, Sense::CLICK);
                let is_clicked = is_clicked(&response);
                if is_pointed(&response) || is_clicked {
                    self.selected = index;
                }
                if is_clicked {
                    change = Some(Change::Insert(index, layout.lifted(index)));
                }
            }
        }

        let opacity = self.opacity();
        if opacity < 1.0 {
            ui.ctx().request_repaint();
        }
        let mut painter = ui.painter().clone();
        painter.multiply_opacity(opacity);
        painter.rect_filled(area, 0.0, Color32::from_black_alpha(DARKNESS));
        let width = area.width() - 2.0 * MARGIN;
        let at = pos2(area.center().x, layout.title);
        draw_elided(&painter, at, name, 19.0, TEXT, width, Align::Center);
        let hint = pos2(area.center().x, layout.hint);
        draw_text(&painter, hint, text!("disc.choose"), 12.5, FAINT);
        for index in 0..count {
            let is_selected = index == self.selected;
            // 口へ動いているディスクは、ここには無い。
            if self.chosen != Some(index) || self.closed_at.is_none() {
                let place = if is_selected {
                    layout.lifted(index)
                } else {
                    layout.disc(index)
                };
                draw(&painter, place, is_selected);
                if self.inserted == Some(index) {
                    let shade = Color32::from_black_alpha(165);
                    painter.circle_filled(place.center(), place.width() / 2.0, shade);
                }
            }
            let text = text!("disc.name", number = index + 1);
            let center = layout.label(index);
            if is_selected {
                let width = text_width(&painter, &text, 13.0) + 2.0 * LABEL_PADDING;
                let label = Rect::from_center_size(center, vec2(width, LABEL_HEIGHT));
                painter.rect_filled(label, LABEL_HEIGHT / 2.0, TEXT);
            }
            let ink = if is_selected { INK } else { TEXT };
            draw_text(&painter, center, &text, 13.0, ink);
        }
        change
    }

    fn press(&mut self, pressed: Buttons, layout: &Layout) -> Option<Change> {
        let last = layout.count - 1;
        for (button, step) in [
            (Button::Left, -1),
            (Button::Right, 1),
            (Button::Up, -(layout.columns as isize)),
            (Button::Down, layout.columns as isize),
        ] {
            let next = self.selected.saturating_add_signed(step).min(last);
            // 上下は、行き先の段があるときだけ動かす。
            let is_other_row = next / layout.columns != self.selected / layout.columns;
            if pressed.is_pressed(button) && (step.abs() == 1 || is_other_row) {
                self.selected = next;
            }
        }
        if pressed.is_pressed(Button::South) {
            Some(Change::Close)
        } else {
            let place = layout.lifted(self.selected);
            is_decided(pressed).then_some(Change::Insert(self.selected, place))
        }
    }
}

/// クリックされたか。この画面を出したクリックに続けて押した、2回目からは数えない。
fn is_clicked(response: &Response) -> bool {
    let is_repeated = response.double_clicked() || response.triple_clicked();
    response.clicked() && !is_repeated
}

/// 並べたものの場所。
struct Layout {
    count: usize,
    columns: usize,
    size: f32,
    /// 一番上の段の、まん中の上の端。
    top: Pos2,
    /// 名前と案内の、上下のまん中。
    title: f32,
    hint: f32,
}

impl Layout {
    /// `size` は、ディスクの大きさの上限。入りきらなければ、小さくする。
    fn new(area: Rect, count: usize, size: f32) -> Self {
        let rows = if count > MOST_IN_ROW { 2 } else { 1 };
        let columns = count.div_ceil(rows);
        let below = LABEL_GAP + LABEL_HEIGHT;
        let (rows, across) = (rows as f32, columns as f32);
        let width = area.width() - 2.0 * MARGIN - GAP.x * (across - 1.0);
        let height = area.height() - TITLE_HEIGHT - HINT_HEIGHT - GAP.y * (rows - 1.0);
        let fitted = (width / across).min(height / rows - below);
        let size = if fitted < size {
            (fitted / SIZE_STEP).floor().max(1.0) * SIZE_STEP
        } else {
            size
        };
        let discs = (size + below) * rows + GAP.y * (rows - 1.0);
        let top = area.center().y - (TITLE_HEIGHT + discs + HINT_HEIGHT) / 2.0;
        Self {
            count,
            columns,
            size,
            top: pos2(area.center().x, top + TITLE_HEIGHT),
            title: top + TITLE_HEIGHT / 2.0 - 6.0,
            hint: top + TITLE_HEIGHT + discs + HINT_HEIGHT / 2.0 + 4.0,
        }
    }

    fn disc(&self, index: usize) -> Rect {
        let (row, column) = (index / self.columns, index % self.columns);
        // 下の段が少なければ、その段だけでまん中に寄せる。
        let in_row = (self.count - row * self.columns).min(self.columns) as f32;
        let width = self.size * in_row + GAP.x * (in_row - 1.0);
        let step = vec2(
            (self.size + GAP.x) * column as f32 - width / 2.0,
            (self.size + LABEL_GAP + LABEL_HEIGHT + GAP.y) * row as f32,
        );
        Rect::from_min_size(self.top + step, Vec2::splat(self.size))
    }

    fn lifted(&self, index: usize) -> Rect {
        self.disc(index).translate(vec2(0.0, -LIFT))
    }

    fn label(&self, index: usize) -> Pos2 {
        self.disc(index).center_bottom() + vec2(0.0, LABEL_GAP + LABEL_HEIGHT / 2.0)
    }

    /// 押せる所。ディスクと番号を合わせたもの。
    fn cell(&self, index: usize) -> Rect {
        let disc = self.disc(index);
        disc.with_min_y(disc.top() - LIFT)
            .with_max_y(disc.bottom() + LABEL_GAP + LABEL_HEIGHT)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::sets::MAX_DISCS;

    /// `area` に `count` 枚を出したときの、`index` 枚目の場所。
    pub fn place(area: Rect, count: usize, size: f32, index: usize) -> Rect {
        Layout::new(area, count, size).disc(index)
    }

    #[test]
    fn discs_fit_in_any_window() {
        for [width, height] in [crate::MIN_SIZE, crate::SIZE, [1600.0, 1000.0]] {
            let list = vec2(width, height - crate::console::HEIGHT);
            let area = Rect::from_min_size(Pos2::ZERO, list);
            for count in 2..=MAX_DISCS {
                let layout = Layout::new(area, count, 142.5);
                assert!(layout.size >= 60.0, "{area:?} {count}");
                assert!(layout.title > area.top() && layout.hint < area.bottom());
                for index in 0..count {
                    let cell = layout.cell(index);
                    assert!(area.contains_rect(cell), "{area:?} {count} {index}");
                    assert!(cell.top() > layout.title && cell.bottom() < layout.hint);
                    for other in 0..index {
                        assert!(!layout.cell(other).intersects(cell));
                    }
                }
            }
        }
    }

    #[test]
    fn four_discs_are_in_one_row() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(820.0, 654.0));
        for (count, expected) in [(2, 1), (4, 1), (5, 2), (6, 2)] {
            let layout = Layout::new(area, count, 142.5);
            let mut tops: Vec<_> = (0..count).map(|index| layout.disc(index).top()).collect();
            tops.dedup();
            assert_eq!(tops.len(), expected, "{count}");
            // どの段も、まん中に寄せる。
            let last = layout.disc(count - 1);
            let first = layout.disc((count - 1) / layout.columns * layout.columns);
            assert!((first.union(last).center().x - area.center().x).abs() < 0.01);
        }
    }

    #[test]
    fn the_buttons_move_between_discs() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(820.0, 654.0));
        for (count, moves) in [
            (
                4,
                &[(Button::Right, 1), (Button::Down, 1), (Button::Left, 0)][..],
            ),
            (5, &[(Button::Right, 1), (Button::Down, 4), (Button::Up, 1)]),
            (
                5,
                &[(Button::Left, 0), (Button::Down, 3), (Button::Right, 4)],
            ),
            // 行き先の段が無ければ、横へは動かさない。
            (5, &[(Button::Right, 1), (Button::Up, 1)]),
            (5, &[(Button::Down, 3), (Button::Down, 3)]),
        ] {
            let layout = Layout::new(area, count, 142.5);
            let mut picker = DiscPicker::new(0, 0, None);
            for (button, expected) in moves {
                assert_eq!(picker.press([*button].into_iter().collect(), &layout), None);
                assert_eq!(picker.selected, *expected, "{count} {button:?}");
            }
        }
    }
}
