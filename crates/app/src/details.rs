//! 棚のゲームの、詳しいこと。遊んだ日などと、できることを、小さなメニューで出す。

use std::time::SystemTime;

use cartbox_core_api::Buttons;
use cartbox_text::text;
use eframe::egui::{self, Align, Align2, FontId, Painter, Pos2, Rect, Stroke, pos2, vec2};

use crate::colors::{FAINT, TEXT};
use crate::playtime;
use crate::popup::{self, Popup};
use crate::widgets::elided;

const WIDTH: f32 = 300.0;
/// 名前と機種の下の線までの高さと、遊んだ日などの1行の高さ。
const TITLE_HEIGHT: f32 = 60.0;
const LINE_HEIGHT: f32 = 30.0;
/// 線と、その下の行や項目との間。
const GAP: f32 = 9.0;
const PADDING: f32 = 11.0;

/// 出す中身。
pub struct About<'a> {
    pub name: &'a str,
    pub system: &'a str,
    pub played_at: Option<SystemTime>,
    /// 遊んだ秒数。
    pub playtime: u64,
    pub is_playable: bool,
    pub is_favorite: bool,
}

pub struct Details {
    /// 出しているカセットの番号。
    pub cartridge: usize,
    saved_at: Option<SystemTime>,
    popup: Popup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Play,
    /// お気に入りに入れるか、外す。
    Favorite,
    Customize,
    Close,
}

impl Details {
    /// `corner` を左上の角にして出す。`saved_at` は、最後に保存した時刻。
    pub fn new(cartridge: usize, corner: Pos2, saved_at: Option<SystemTime>) -> Self {
        Self {
            cartridge,
            saved_at,
            popup: Popup::new(corner, 0),
        }
    }

    pub fn show(
        &mut self,
        context: &egui::Context,
        pressed: Buttons,
        about: &About,
    ) -> Option<Change> {
        let when = |time: Option<SystemTime>| time.map(playtime::moment_in_words);
        let time = match about.playtime {
            0 => None,
            seconds => {
                Some(playtime::in_words(seconds).unwrap_or(text!("playtime.short").to_owned()))
            }
        };
        let lines = [
            (
                text!("details.played_at"),
                when(about.played_at),
                text!("details.not_yet"),
            ),
            (
                text!("details.playtime"),
                time,
                text!("details.no_playtime"),
            ),
            (
                text!("details.saved_at"),
                when(self.saved_at),
                text!("details.no_save"),
            ),
        ];
        let favorite = if about.is_favorite {
            text!("details.remove_favorite")
        } else {
            text!("details.add_favorite")
        };
        let mut choices = vec![
            (Change::Favorite, favorite),
            (Change::Customize, text!("details.customize")),
        ];
        if about.is_playable {
            choices.insert(0, (Change::Play, text!("details.play")));
        }
        let items: Vec<_> = choices.iter().map(|(_, name)| (*name, "")).collect();
        let head = TITLE_HEIGHT + lines.len() as f32 * LINE_HEIGHT + 3.0 * GAP;
        let draw = |painter: &Painter, area: Rect| {
            let area = area.shrink2(vec2(PADDING, 0.0));
            for (top, text, size, color) in [
                (8.0, about.name, 17.0, TEXT),
                (34.0, about.system, 12.0, FAINT),
            ] {
                let font = FontId::proportional(size);
                let text = text.to_owned();
                let galley = elided(painter, text, font, color, area.width(), 1, Align::LEFT);
                painter.galley(area.left_top() + vec2(0.0, top), galley, color);
            }
            let line = Stroke::new(1.0, TEXT.gamma_multiply(0.12));
            let top = area.top() + TITLE_HEIGHT;
            painter.hline(area.x_range(), top, line);
            painter.hline(area.x_range(), area.bottom() - GAP, line);
            for (index, (name, value, none)) in lines.iter().enumerate() {
                let y = top + GAP + (index as f32 + 0.5) * LINE_HEIGHT;
                let font = FontId::proportional(14.0);
                let left = pos2(area.left(), y);
                painter.text(left, Align2::LEFT_CENTER, name, font.clone(), FAINT);
                let (value, color) = match value {
                    Some(value) => (value.as_str(), TEXT),
                    None => (*none, FAINT),
                };
                let right = pos2(area.right(), y);
                painter.text(right, Align2::RIGHT_CENTER, value, font, color);
            }
        };
        let change = self
            .popup
            .show(context, pressed, WIDTH, head, &items, draw)?;
        Some(match change {
            popup::Change::Choose(index) => choices[index].0,
            popup::Change::Close => Change::Close,
        })
    }
}
