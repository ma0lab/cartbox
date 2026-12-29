//! 遊んでいる途中のメニューで、ディスクを入れ替える。差さっているディスクの上に、組のディスクの札を出す。

use std::time::{Duration, Instant};

use cartbox_text::text;
use eframe::egui::emath::ease_in_ease_out;
use eframe::egui::{Color32, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use crate::colors::{HIGHLIGHT, INK, TEXT};
use crate::menu::{NAME_MARGIN, draw_tag, tag_center};
use crate::shelf::{Cartridge, SHOWN};
use crate::slot::{RETURN, RISE};
use crate::widgets::{draw_text, is_pointed};

/// 次のディスクが札から出始める時刻と、口の上まで来る時間・中へ下りる時間。
const LEAVE: Duration = Duration::from_millis(400);
const COME: Duration = Duration::from_millis(450);
const SINK: Duration = Duration::from_millis(450);
/// 入ってから、ゲームに戻り始めるまでの時間。
const REST: Duration = Duration::from_millis(250);

/// 札の中の、1枚分の大きさ。狭いウィンドウでは、幅を縮める。
const CHIP: Vec2 = vec2(108.0, 32.0);
/// これより狭いときは、番号だけを出す。
const WIDE_CHIP: f32 = 96.0;
/// 札の端と、1枚分との間。
const MARGIN: f32 = 5.0;
/// 差さっているディスクの上の端から、札のまん中までの高さ。
const TAG_ABOVE: f32 = 34.0;
/// 札の中の、ディスクの絵の大きさと、左の端からの長さ。
const ICON_SIZE: f32 = 22.0;
const ICON_LEFT: f32 = 20.0;

/// 入っているディスクを囲む線。
const RING: Color32 = Color32::from_rgb(0xC2, 0xC5, 0xCF);

/// ディスクの札と、入れ替えの動き。
#[derive(Default)]
pub struct DiscTag {
    /// 札の中で選んでいるディスクの番号。
    pointed: usize,
    /// 入れ替え始めた時刻。`pointed` に替える。
    started_at: Option<Instant>,
}

/// マウスでしたこと。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touch {
    /// 差さっているディスクを選んだ。
    Disc,
    /// 札の中のディスクを決めた。
    Chosen,
}

impl DiscTag {
    /// 入れ替えるディスクがあるか。
    pub fn is_needed(cartridge: &Cartridge) -> bool {
        cartridge.files().count() > 1
    }

    /// 本体の口 `hole` の上に出す、札の上の端。
    pub fn top(hole: Pos2) -> f32 {
        hole.y - SHOWN - TAG_ABOVE - CHIP.y / 2.0 - MARGIN
    }

    pub fn is_moving(&self) -> bool {
        self.started_at.is_some()
    }

    pub fn point(&mut self, index: usize) {
        self.pointed = index;
    }

    /// 選んでいるディスクを、隣に変える。端の次は、反対の端にする。
    pub fn step(&mut self, cartridge: &Cartridge, is_next: bool) {
        let count = cartridge.files().count();
        let step = if is_next { 1 } else { count - 1 };
        self.pointed = (self.pointed + step) % count;
    }

    /// 選んでいるディスクに入れ替え始める。もう入っているものなら、何もしない。
    pub fn start(&mut self, cartridge: &Cartridge) {
        if self.pointed != cartridge.files().inserted() {
            self.started_at = Some(Instant::now());
        }
    }

    /// 入れ替え終わったら、入れたディスクの番号を1回だけ返す。
    pub fn finish(&mut self) -> Option<usize> {
        let elapsed = self.started_at?.elapsed();
        if elapsed < LEAVE + COME + SINK + REST {
            return None;
        }
        self.started_at = None;
        Some(self.pointed)
    }

    /// 口 `hole` に差さっているディスクと、`is_picked` なら、その上の札を出す。
    pub fn show(
        &mut self,
        ui: &Ui,
        cartridge: &Cartridge,
        hole: Pos2,
        is_picked: bool,
        is_usable: bool,
    ) -> Option<Touch> {
        let painter = ui.painter();
        let window = painter.clip_rect();
        // 口より下は、中に入っていて見えない。
        let shown = painter.with_clip_rect(window.with_max_y(hole.y));
        let resting = cartridge.inserted(hole);
        let (count, inserted) = (cartridge.files().count(), cartridge.files().inserted());
        let elapsed = self.started_at.map(|at| at.elapsed());

        let slotted = resting.with_max_y(hole.y);
        let response = ui.interact(slotted, ui.id().with("inserted disc"), Sense::CLICK);
        let is_touched = is_pointed(&response) || response.clicked();
        let mut touch = (is_usable && is_touched).then_some(Touch::Disc);

        let chips = Chips::new(hole, count, window);
        if is_picked {
            let tag = draw_tag(painter, chips.center, chips.size());
            // 札の縁に乗せたマウスが、後ろの画面に届かないようにする。
            ui.interact(tag, ui.id().with("disc tag"), Sense::CLICK);
            // 入れ替え始めたら、次のディスクが入ったように見せる。
            let current = if elapsed.is_some() {
                self.pointed
            } else {
                inserted
            };
            for index in 0..count {
                let chip = chips.chip(index);
                let response = ui.interact(chip, ui.id().with(("disc", index)), Sense::CLICK);
                if is_usable && (is_pointed(&response) || response.clicked()) {
                    self.pointed = index;
                }
                if is_usable && response.clicked() {
                    touch = Some(Touch::Chosen);
                }
                let area = chip.shrink2(vec2(1.0, 0.0));
                let ink = draw_chip(painter, area, index == current);
                if index == self.pointed && index != current {
                    let radius = area.height() / 2.0;
                    let stroke = Stroke::new(2.5, INK);
                    painter.rect_stroke(area, radius, stroke, StrokeKind::Inside);
                }
                let is_away = elapsed.is_some_and(|elapsed| {
                    index == inserted && elapsed < RISE + RETURN
                        || index == self.pointed && elapsed >= LEAVE
                });
                let icon = chips.icon(index);
                if is_away {
                    let stroke = Stroke::new(1.5, RING);
                    painter.circle_stroke(icon.center(), 10.0, stroke);
                } else {
                    cartridge.draw(painter, icon);
                }
                let (text, shift) = if chip.width() < WIDE_CHIP {
                    (format!("{}", index + 1), 13.0)
                } else {
                    (text!("disc.name", number = index + 1), 16.0)
                };
                draw_text(painter, chip.center() + vec2(shift, 0.0), &text, 13.0, ink);
            }
        }

        let Some(elapsed) = elapsed else {
            if is_picked {
                let radius = resting.width() / 2.0 + 5.0;
                shown.circle_stroke(resting.center(), radius, Stroke::new(3.0, HIGHLIGHT));
            }
            cartridge.draw(&shown, resting);
            return touch;
        };
        // `from` から `length` の間の、進み具合。
        let part = |from: Duration, length: Duration| {
            let passed = elapsed.saturating_sub(from).div_duration_f32(length);
            ease_in_ease_out(passed.min(1.0))
        };
        let raised = cartridge.raised(hole, 1.0);
        if elapsed < RISE {
            let place = cartridge.raised(hole, part(Duration::ZERO, RISE));
            cartridge.draw(&shown, place);
        } else if elapsed < RISE + RETURN {
            let to = chips.icon(inserted);
            cartridge.draw_flying(painter, raised, to, part(RISE, RETURN));
        }
        if elapsed >= LEAVE + COME {
            let place = cartridge.raised(hole, 1.0 - part(LEAVE + COME, SINK));
            cartridge.draw(&shown, place);
        } else if elapsed >= LEAVE {
            let from = chips.icon(self.pointed);
            cartridge.draw_flying(painter, raised, from, 1.0 - part(LEAVE, COME));
        }
        None
    }
}

/// 札の中の、選べるものの背景。選んでいれば塗る。その上に書く文字の色を返す。
fn draw_chip(painter: &Painter, area: Rect, is_on: bool) -> Color32 {
    if !is_on {
        return INK;
    }
    painter.rect_filled(area, area.height() / 2.0, INK);
    TEXT
}

#[cfg(test)]
impl DiscTag {
    /// `duration` だけ、時間が過ぎたことにする。
    pub fn skip(&mut self, duration: Duration) {
        if let Some(at) = &mut self.started_at {
            *at -= duration;
        }
    }
}

/// 札の中の、ディスクの場所。
struct Chips {
    center: Pos2,
    count: usize,
    width: f32,
}

impl Chips {
    fn new(hole: Pos2, count: usize, window: Rect) -> Self {
        let room = window.width() - 2.0 * (NAME_MARGIN + MARGIN);
        let width = CHIP.x.min(room / count as f32);
        let mut chips = Self {
            center: pos2(hole.x, hole.y - SHOWN - TAG_ABOVE),
            count,
            width,
        };
        // 口がまん中に無い狭いウィンドウでは、札と同じように、中へずらす。
        chips.center = tag_center(window, chips.center, chips.size().x);
        chips
    }

    /// 札の大きさ。
    fn size(&self) -> Vec2 {
        vec2(self.width * self.count as f32, CHIP.y) + Vec2::splat(2.0 * MARGIN)
    }

    fn chip(&self, index: usize) -> Rect {
        let left = self.width * (index as f32 - self.count as f32 / 2.0);
        let corner = self.center + vec2(left, -CHIP.y / 2.0);
        Rect::from_min_size(corner, vec2(self.width, CHIP.y))
    }

    fn icon(&self, index: usize) -> Rect {
        let center = self.chip(index).left_center() + vec2(ICON_LEFT, 0.0);
        Rect::from_center_size(center, Vec2::splat(ICON_SIZE))
    }
}
