//! 横に続く棚の、機種ごとの位置。

use std::collections::HashMap;

use eframe::egui::{Sense, Ui};

use crate::board;
use crate::browse::{Grid, SIDE};

/// 1秒で、行き先までの残りをどれだけ縮めるか。大きいほど速い。
const SPEED: f32 = 12.0;
/// 矢印を1回押したときに動く長さの、見えている幅に対する割合。
const STEP: f32 = 0.8;

#[derive(Default)]
pub struct Slides(HashMap<&'static str, Slide>);

#[derive(Clone, Copy, Default)]
struct Slide {
    shift: f32,
    target: f32,
}

impl Slides {
    /// `grid` の段を、動いた先の位置に置く。`systems` は、段ごとの機種のID。
    pub fn place(&self, grid: &mut Grid, systems: &[&'static str]) {
        for (line, system) in systems.iter().enumerate() {
            if let Some(slide) = self.0.get(system) {
                grid.set_shift(line, slide.target);
            }
        }
    }

    /// 指でなぞった分と、前からの動きの続きだけ、`grid` の段を動かす。`systems` は、段ごとの機種のID。
    /// `shown` があれば、その番号のものが見えるところまで動かす。
    pub fn advance(
        &mut self,
        ui: &Ui,
        grid: &mut Grid,
        systems: &[&'static str],
        shown: Option<usize>,
    ) {
        let (dragged, elapsed) = ui.input(|input| (input.smooth_scroll_delta, input.stable_dt));
        // 縦に動かしているときの、わずかな横の揺れでは動かさない。
        let is_sideways = dragged.x.abs() > dragged.y.abs();
        for (line, system) in systems.iter().enumerate() {
            let slide = self.0.entry(system).or_default();
            if is_sideways && ui.rect_contains_pointer(grid.board(line)) {
                slide.shift -= dragged.x;
                slide.target = slide.shift;
                // 一覧が、縦にも動かないようにする。
                ui.input_mut(|input| input.smooth_scroll_delta.y = 0.0);
            }
            if let Some(index) = shown.filter(|index| grid.line(*index) == line) {
                grid.set_shift(line, slide.target);
                slide.target = grid.shift_to_show(index);
            }
            let end = grid.max_shift(line);
            slide.target = slide.target.clamp(0.0, end);
            let left = slide.target - slide.shift.clamp(0.0, end);
            slide.shift = if left.abs() < 0.5 {
                slide.target
            } else {
                ui.ctx().request_repaint();
                slide.target - left * (-SPEED * elapsed.min(0.1)).exp()
            };
            grid.set_shift(line, slide.shift);
        }
    }

    /// 続きがある側の端に、矢印を出す。押すと、その棚を動かす。
    pub fn show_sides(&mut self, ui: &Ui, grid: &Grid, systems: &[&'static str]) {
        for (line, system) in systems.iter().enumerate() {
            let area = grid.board(line);
            let Some(slide) = self.0.get_mut(system) else {
                continue;
            };
            if !ui.is_rect_visible(area) {
                continue;
            }
            let step = STEP * (area.width() - 2.0 * SIDE);
            let end = grid.max_shift(line);
            for (is_right, has_more) in [
                (false, slide.target > 0.5),
                (true, slide.target < end - 0.5),
            ] {
                if !has_more {
                    continue;
                }
                let side = if is_right {
                    area.with_min_x(area.right() - SIDE)
                } else {
                    area.with_max_x(area.left() + SIDE)
                };
                let id = ui.id().with(("side", *system, is_right));
                // 棚のほかのボタンと同じく、キーボードでは選べないようにする。
                let response = ui.interact(side, id, Sense::CLICK);
                board::draw_side(ui.painter(), side, is_right, response.hovered());
                if response.clicked() {
                    let step = if is_right { step } else { -step };
                    slide.target = (slide.target + step).clamp(0.0, end);
                    ui.ctx().request_repaint();
                }
            }
        }
    }
}
