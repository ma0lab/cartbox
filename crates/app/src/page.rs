//! 外のツールの画面。ツールから届いたものを、どの機種・どのツールでも同じ見た目で描く。
//!
//! 絵は、四角や線などの図形で届く。ウィンドウの大きさには、こちらで合わせる。

use std::time::Instant;

use cartbox_core_api::{Button, Buttons, CartridgeShape, SystemInfo};
use cartbox_text::text;
use eframe::egui::{
    Align, Align2, Color32, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
    Vec2, pos2, vec2,
};
use serde::Deserialize;

use crate::colors::{FAINT, HIGHLIGHT, INK, TEXT};
use crate::controls::is_decided;
use crate::looks::{COLORS, Look};
use crate::widgets::{draw_elided, draw_text, draw_white_button, elided, is_pointed, text_width};
use crate::{disc, shell, systems};

/// 押すものが出てから、押せるようになるまでの秒数。読まずに押したり、替わる前のものと間違えたりしないようにする。
const READING_TIME: f64 = 0.5;
/// ディスクを1秒に回す角度（ラジアン）。
const SPIN: f32 = 3.6;

const MARGIN: f32 = 28.0;
/// 見出しを出す、上の帯の高さと、文字の大きさ。
const HEADER: f32 = 56.0;
const HEADING: f32 = 27.0;
/// 絵の幅の段階。ウィンドウの大きさが変わるたびに、絵を作り直さないようにする。
const DRAWING_STEP: f32 = 20.0;
/// 絵の下の、文字とボタンの高さ。
const WORDS: f32 = 160.0;
/// 押すものが無く、説明も1行のときの高さ。
const FEW_WORDS: f32 = 100.0;
/// 絵の下の題の、文字の大きさ。済んだときは、大きくする。
const TITLE: f32 = 22.0;
const DONE_TITLE: f32 = 30.0;
const BUTTON_SIZE: Vec2 = vec2(150.0, 42.0);
const CANCEL_SIZE: Vec2 = vec2(100.0, 34.0);
const BAR_SIZE: Vec2 = vec2(400.0, 6.0);

/// 選ぶ所の、1つの大きさの上限と、間と、題の高さ。
const CHOICE: Vec2 = vec2(236.0, 250.0);
const CHOICE_GAP: f32 = 18.0;
const CHOICE_TITLE: f32 = 70.0;
/// 名前を出す、下の帯の高さ。
const CHOICE_NAME: f32 = 74.0;
/// その中の、カセットの絵の大きさの上限。
const CHOICE_PICTURE: Vec2 = vec2(150.0, 120.0);

const GOOD: Color32 = Color32::from_rgb(0x5E, 0xD1, 0x8A);

/// 画面に出すもの。
#[derive(Debug, Deserialize)]
pub struct Page {
    heading: Heading,
    body: Body,
    pub can_go_back: bool,
}

/// 上の帯に出すもの。
#[derive(Debug, Deserialize)]
struct Heading {
    text: String,
    /// 見出しの横の札。
    chip: Option<Chip>,
    /// 右の端の、小さい文字。
    note: String,
}

#[derive(Debug, Deserialize)]
struct Chip {
    text: String,
    color: Color,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Body {
    /// 機種などから、1つを選ぶ。
    Choices { title: String, choices: Vec<Choice> },
    /// 絵と、その下の題・説明・押すもの。
    Detail {
        drawing: Drawing,
        tone: Tone,
        title: String,
        detail: String,
        action: Action,
    },
}

#[derive(Debug, Deserialize)]
struct Choice {
    id: String,
    /// 絵にするカセットの、機種のID。
    #[serde(deserialize_with = "system")]
    system: &'static SystemInfo,
    text: String,
}

/// 題の見せ方。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Tone {
    Plain,
    /// 困ったことが無い。横に印を付ける。
    Good,
    /// 済んだ。
    Done,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Action {
    None,
    Button {
        id: String,
        text: String,
    },
    /// 終わった割合（0から1まで）と、その下の、やめるボタン。
    Progress {
        ratio: f32,
        id: String,
        text: String,
    },
}

/// 図形を並べた絵。
#[derive(Debug, Deserialize)]
struct Drawing {
    /// 描く範囲。入りきらなければ、縮めて描く。
    size: [f32; 2],
    shapes: Vec<Figure>,
}

/// 赤・緑・青・不透明さ。
#[derive(Debug, Clone, Copy, Deserialize)]
struct Color([u8; 4]);

impl From<Color> for Color32 {
    fn from(Color([r, g, b, a]): Color) -> Self {
        Self::from_rgba_unmultiplied(r, g, b, a)
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
struct Line {
    width: f32,
    color: Color,
}

/// 絵の中の1つ。場所は、絵の左上から数える。
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Figure {
    Rect {
        /// 左・上・幅・高さ。
        area: [f32; 4],
        round: f32,
        fill: Option<Color>,
        edge: Option<Line>,
    },
    Circle {
        center: [f32; 2],
        radius: f32,
        fill: Option<Color>,
        edge: Option<Line>,
    },
    Path {
        points: Vec<[f32; 2]>,
        line: Line,
        is_dashed: bool,
    },
    /// まん中を `center` に合わせた、1行の文字。
    Text {
        center: [f32; 2],
        text: String,
        size: f32,
        color: Color,
    },
    /// カセットかディスク。`spins` なら、ディスクを回す。
    Cartridge {
        area: [f32; 4],
        #[serde(deserialize_with = "system")]
        system: &'static SystemInfo,
        name: String,
        spins: bool,
    },
}

fn system<'de, D: serde::Deserializer<'de>>(from: D) -> Result<&'static SystemInfo, D::Error> {
    let id = String::deserialize(from)?;
    let system = systems::all().find(|system| system.id == id);
    system.ok_or_else(|| serde::de::Error::custom(text!("page.unknown_system")))
}

impl Page {
    fn spins(&self) -> bool {
        let Body::Detail { drawing, .. } = &self.body else {
            return false;
        };
        let mut shapes = drawing.shapes.iter();
        shapes.any(|shape| matches!(shape, Figure::Cartridge { spins: true, .. }))
    }
}

/// 画面を出している間の、選んでいるものと、絵の動き。
#[derive(Default)]
pub struct Viewer {
    /// 選ぶ所で選んでいる番号。
    selected: usize,
    /// ディスクが回り始めた時刻。
    spun_at: Option<Instant>,
    /// 絵の下の、押すものの番号と、その説明と、それが出た時刻（秒）。
    offered: Option<(String, String, f64)>,
}

impl Viewer {
    /// `ui` の全体に出し、押されたボタンの番号を返す。`draw_cartridge` は、渡した場所に、その名前の
    /// カセットを描く。
    pub fn show<'a>(
        &mut self,
        ui: &Ui,
        page: &'a Page,
        pressed: Buttons,
        draw_cartridge: impl Fn(&Painter, Rect, &'static SystemInfo, &str),
    ) -> Option<&'a str> {
        let painter = ui.painter();
        let area = ui.max_rect();
        self.spun_at = page
            .spins()
            .then(|| self.spun_at.unwrap_or_else(Instant::now));
        let turned = self.spun_at.map(|at| SPIN * at.elapsed().as_secs_f32());
        let draw_game = |area, system: &'static SystemInfo, name: &str, spins| {
            if system.cartridge_shape == CartridgeShape::Disc {
                draw_disc(painter, area, system, turned.filter(|_| spins));
            } else {
                draw_cartridge(painter, area, system, name);
            }
        };
        draw_header(painter, area, &page.heading);
        match &page.body {
            Body::Choices { title, choices } => self.show_choices(
                ui,
                title,
                choices,
                pressed,
                |area, system: &'static SystemInfo| draw_game(area, system, "", false),
            ),
            Body::Detail {
                drawing,
                tone,
                title,
                detail,
                action,
            } => {
                let is_short = matches!(action, Action::None) && !detail.contains('\n');
                let words = if is_short { FEW_WORDS } else { WORDS };
                let place = place_drawing(area, drawing.size.into(), words);
                for figure in &drawing.shapes {
                    draw_figure(painter, place, drawing.size, figure, draw_game);
                }
                let below = area.with_min_y(place.bottom());
                let is_new = self.is_new(ui, detail, action);
                let clicked = show_words(ui, below, *tone, title, detail, action);
                let decided = match action {
                    Action::Button { id, .. } => is_decided(pressed).then_some(id.as_str()),
                    // 続けて押して、始めたものをやめないようにする。
                    Action::None | Action::Progress { .. } => None,
                };
                clicked.or(decided).filter(|_| !is_new)
            }
        }
    }

    /// 押すものが、出たばかりか。
    fn is_new(&mut self, ui: &Ui, detail: &str, action: &Action) -> bool {
        // 進み具合の説明は、替わり続ける。
        let (id, detail) = match action {
            Action::None => {
                self.offered = None;
                return false;
            }
            Action::Button { id, .. } => (id, detail),
            Action::Progress { id, .. } => (id, ""),
        };
        let now = ui.input(|input| input.time);
        let same = self.offered.take();
        let same = same.filter(|(old, text, _)| old == id && text == detail);
        let since = same.map_or(now, |(.., since)| since);
        self.offered = Some((id.clone(), detail.to_owned(), since));
        now - since < READING_TIME
    }

    fn show_choices<'a>(
        &mut self,
        ui: &Ui,
        title: &str,
        choices: &'a [Choice],
        pressed: Buttons,
        draw_game: impl Fn(Rect, &'static SystemInfo),
    ) -> Option<&'a str> {
        let last = choices.len().checked_sub(1)?;
        self.selected = self.selected.min(last);
        if pressed.is_pressed(Button::Left) {
            self.selected = self.selected.saturating_sub(1);
        }
        if pressed.is_pressed(Button::Right) {
            self.selected = (self.selected + 1).min(last);
        }
        let painter = ui.painter();
        let area = ui.max_rect();
        let places = place_choices(area, choices.len());
        let center = pos2(area.center().x, places[0].top() - CHOICE_TITLE / 2.0 - 6.0);
        let width = area.width() - 2.0 * MARGIN;
        draw_elided(painter, center, title, 23.0, TEXT, width, Align::Center);
        let mut clicked = None;
        for (index, (choice, place)) in choices.iter().zip(places).enumerate() {
            // 本体のボタンと同じ理由で、キーボードでは選べないようにする。
            let response = ui.interact(place, ui.id().with(("choice", index)), Sense::CLICK);
            if is_pointed(&response) || response.clicked() {
                self.selected = index;
            }
            let (fill, edge) = if index == self.selected {
                (Color32::from_rgb(0x3A, 0x3D, 0x45), HIGHLIGHT)
            } else {
                (
                    Color32::from_rgb(0x20, 0x23, 0x2C),
                    Color32::from_rgb(0x30, 0x35, 0x42),
                )
            };
            let stroke = Stroke::new(2.0, edge);
            painter.rect(place, 16.0, fill, stroke, StrokeKind::Inside);
            let room = place
                .with_max_y(place.bottom() - CHOICE_NAME)
                .shrink2(vec2(14.0, 0.0));
            let room = room.with_min_y(place.top() + 14.0);
            let size = Vec2::from(choice.system.cartridge_size);
            let limit = CHOICE_PICTURE.min(room.size());
            let scale = (limit.x / size.x).min(limit.y / size.y);
            draw_game(
                Rect::from_center_size(room.center(), size * scale),
                choice.system,
            );
            let name = pos2(place.center().x, place.bottom() - CHOICE_NAME / 2.0 - 2.0);
            let width = place.width() - 16.0;
            let size = 16.0_f32.min(16.0 * width / text_width(painter, &choice.text, 16.0));
            draw_text(painter, name, &choice.text, size, TEXT);
            if response.clicked() {
                clicked = Some(choice);
            }
        }
        let decided = is_decided(pressed).then(|| &choices[self.selected]);
        clicked.or(decided).map(|choice| choice.id.as_str())
    }
}

fn draw_header(painter: &Painter, area: Rect, heading: &Heading) {
    let middle = area.top() + HEADER / 2.0 + 8.0;
    let (left, mut right) = (area.left() + MARGIN, area.right() - MARGIN);
    if !heading.note.is_empty() {
        const LIMIT: f32 = 100.0;
        let at = pos2(right, middle);
        draw_elided(painter, at, &heading.note, 15.0, FAINT, LIMIT, Align::RIGHT);
        right -= text_width(painter, &heading.note, 15.0).min(LIMIT) + 14.0;
    }
    let chip = heading.chip.as_ref().map(|chip| {
        let width = text_width(painter, &chip.text, 18.0) + 24.0;
        (chip, vec2(width, 30.0))
    });
    let room = chip.map_or(0.0, |(_, size)| size.x + 14.0);
    let width = (right - left - room).max(0.0);
    let at = pos2(left, middle);
    draw_elided(
        painter,
        at,
        &heading.text,
        HEADING,
        HIGHLIGHT,
        width,
        Align::LEFT,
    );
    if let Some((chip, size)) = chip {
        let left = left + text_width(painter, &heading.text, HEADING).min(width) + 14.0;
        let place = Rect::from_min_size(pos2(left, middle - size.y / 2.0), size);
        painter.rect_filled(place, size.y / 2.0, chip.color);
        draw_text(painter, place.center(), &chip.text, 18.0, Color32::WHITE);
    }
}

/// 選ぶ所の、`count` 個の場所。
fn place_choices(area: Rect, count: usize) -> Vec<Rect> {
    let count = count.max(1) as f32;
    let room = area.width() - 2.0 * MARGIN;
    let width = ((room - (count - 1.0) * CHOICE_GAP) / count).min(CHOICE.x);
    let height = (area.height() - HEADER - CHOICE_TITLE - MARGIN).min(CHOICE.y);
    let left = area.center().x - (count * (width + CHOICE_GAP) - CHOICE_GAP) / 2.0;
    let rest = area.height() - HEADER - CHOICE_TITLE - height;
    let top = area.top() + HEADER + CHOICE_TITLE + (rest - MARGIN) * 0.4;
    let place = |index| pos2(left + index as f32 * (width + CHOICE_GAP), top);
    (0..count as usize)
        .map(|index| Rect::from_min_size(place(index), vec2(width, height)))
        .collect()
}

/// `size` の絵を収める場所。`words` は、その下の、文字とボタンの高さ。
fn place_drawing(area: Rect, size: Vec2, words: f32) -> Rect {
    let size = size.max(Vec2::splat(1.0));
    let room =
        vec2(area.width() - 2.0 * MARGIN, area.height() - HEADER - words).max(Vec2::splat(1.0));
    let width = size.x * (room.x / size.x).min(room.y / size.y).min(1.0);
    let width = (width / DRAWING_STEP).floor().max(1.0) * DRAWING_STEP;
    let size = size * width / size.x;
    let top = area.top() + HEADER + (room.y - size.y) / 2.0;
    Rect::from_min_size(pos2(area.center().x - width / 2.0, top), size)
}

/// 絵の場所 `place` に合わせて、図形を1つ描く。`size` は、絵の元の大きさ。
fn draw_figure(
    painter: &Painter,
    place: Rect,
    size: [f32; 2],
    figure: &Figure,
    draw_game: impl Fn(Rect, &'static SystemInfo, &str, bool),
) {
    let scale = place.width() / size[0].max(1.0);
    let at = |point: [f32; 2]| place.min + scale * Vec2::from(point);
    let block = |[left, top, width, height]: [f32; 4]| {
        Rect::from_min_size(at([left, top]), scale * vec2(width, height))
    };
    let fill = |color: Option<Color>| color.map_or(Color32::TRANSPARENT, Color32::from);
    let stroke = |line: Line| Stroke::new(scale * line.width, line.color);
    let edge = |line: Option<Line>| line.map_or(Stroke::NONE, stroke);
    match figure {
        Figure::Rect {
            area,
            round,
            fill: color,
            edge: line,
        } => {
            painter.rect(
                block(*area),
                scale * round,
                fill(*color),
                edge(*line),
                StrokeKind::Inside,
            );
        }
        Figure::Circle {
            center,
            radius,
            fill: color,
            edge: line,
        } => {
            painter.circle(at(*center), scale * radius, fill(*color), edge(*line));
        }
        Figure::Path {
            points,
            line,
            is_dashed,
        } => {
            let points: Vec<_> = points.iter().copied().map(at).collect();
            if *is_dashed {
                painter.extend(Shape::dashed_line(&points, stroke(*line), 8.0, 8.0));
            } else {
                painter.add(Shape::line(points, stroke(*line)));
            }
        }
        Figure::Text {
            center,
            text,
            size,
            color,
        } => draw_text(painter, at(*center), text, scale * size, (*color).into()),
        Figure::Cartridge {
            area,
            system,
            name,
            spins,
        } => draw_game(block(*area), system, name, *spins),
    }
}

fn draw_disc(painter: &Painter, area: Rect, system: &SystemInfo, angle: Option<f32>) {
    let (shape, size) = (system.cartridge_shape, Vec2::from(system.cartridge_size));
    shell::draw_shadow(painter, shape, area, Color32::WHITE);
    let color = Look::default().color(system.cartridge_color);
    let density = area.width() / size.x * painter.pixels_per_point();
    let picture = shell::texture(painter.ctx(), shape, size, &COLORS[color], density);
    disc::draw(painter, area, &picture, angle.unwrap_or_default());
}

fn show_words<'a>(
    ui: &Ui,
    area: Rect,
    tone: Tone,
    title: &str,
    detail: &str,
    action: &'a Action,
) -> Option<&'a str> {
    let painter = ui.painter();
    let middle = area.center().x;
    let width = area.width() - 2.0 * MARGIN;
    let mut top = area.top() + 18.0;
    let (size, color) = match tone {
        Tone::Plain | Tone::Good => (TITLE, TEXT),
        Tone::Done => (DONE_TITLE, GOOD),
    };
    // 題は最後まで読めないと困るので、長ければ縮める。
    let full = text_width(painter, title, size).max(1.0);
    let size = size * (width / full).clamp(0.6, 1.0);
    // ボタンが無ければ、説明の場所を広く取れる。
    let rows = match action {
        Action::None => 3,
        Action::Button { .. } | Action::Progress { .. } => 2,
    };
    for (text, size, color, rows) in [(title, size, color, 1), (detail, 15.0, FAINT, rows)] {
        let font = FontId::proportional(size);
        let text = text.to_owned();
        let text = elided(painter, text, font, color, width, rows, Align::Center);
        let height = text.size().y;
        painter.galley(pos2(middle, top), text, color);
        top += height + 6.0;
    }
    if tone == Tone::Good {
        let center = pos2(middle - full.min(width) / 2.0 - 22.0, area.top() + 33.0);
        draw_check(painter, center, 11.5);
    }
    top += 8.0;
    match action {
        Action::None => None,
        Action::Button { id, text } => {
            let area = Align2::CENTER_TOP.anchor_size(pos2(middle, top), BUTTON_SIZE);
            let (is_clicked, is_hovered) = interact(ui, area, id);
            draw_white_button(painter, area, is_hovered);
            draw_text(painter, area.center(), text, 16.0, INK);
            is_clicked.then_some(id)
        }
        Action::Progress { ratio, id, text } => {
            let size = BAR_SIZE.min(vec2(width, BAR_SIZE.y));
            let bar = Align2::CENTER_TOP.anchor_size(pos2(middle, top), size);
            painter.rect_filled(bar, 3.0, Color32::from_white_alpha(40));
            let done = bar.with_max_x(bar.left() + ratio.clamp(0.0, 1.0) * bar.width());
            painter.rect_filled(done, 3.0, Color32::WHITE);
            let below = pos2(middle, bar.bottom() + 8.0);
            let area = Align2::CENTER_TOP.anchor_size(below, CANCEL_SIZE);
            let (is_clicked, is_hovered) = interact(ui, area, id);
            let color = if is_hovered { Color32::WHITE } else { FAINT };
            draw_text(painter, area.center(), text, 15.0, color);
            is_clicked.then_some(id)
        }
    }
}

/// 半径 `radius` の、チェックの印。
pub fn draw_check(painter: &Painter, center: Pos2, radius: f32) {
    painter.circle_filled(center, radius, GOOD);
    let points = [vec2(-0.43, 0.03), vec2(-0.13, 0.35), vec2(0.45, -0.33)];
    let points = points.map(|point| center + point * radius).to_vec();
    painter.add(Shape::line(points, Stroke::new(0.23 * radius, INK)));
}

/// `area` のボタンが、クリックされたかと、マウスが乗っているか。
/// 押すと別のボタンに入れ替わるので、続けて押した2回目からは数えない。
fn interact(ui: &Ui, area: Rect, id: &str) -> (bool, bool) {
    // 本体のボタンと同じ理由で、キーボードでは選べないようにする。
    let response = ui.interact(area, ui.id().with(("tool button", id)), Sense::CLICK);
    let is_repeated = response.double_clicked() || response.triple_clicked();
    (response.clicked() && !is_repeated, response.hovered())
}

/// 入口のボタンの右上に付ける印。
pub fn draw_badge(painter: &Painter, button: Pos2) {
    let center = button + vec2(13.0, -13.0);
    painter.circle_filled(center, 6.0, Color32::from_rgb(0x2C, 0x30, 0x3B));
    painter.circle_filled(center, 4.2, GOOD);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console;
    use std::collections::BTreeSet;

    #[test]
    fn every_figure_can_be_read_and_drawn() {
        let line = r#"{"width":2,"color":[1,2,3,255]}"#;
        let figures = [
            format!(r#"{{"type":"rect","area":[0,0,9,9],"round":2,"fill":null,"edge":{line}}}"#),
            r#"{"type":"circle","center":[5,5],"radius":3,"fill":[1,2,3,4],"edge":null}"#
                .to_owned(),
            format!(r#"{{"type":"path","points":[[0,0],[90,0]],"line":{line},"is_dashed":true}}"#),
            format!(r#"{{"type":"path","points":[[0,0],[9,0]],"line":{line},"is_dashed":false}}"#),
            r#"{"type":"text","center":[5,5],"text":"文字","size":9,"color":[1,2,3,255]}"#
                .to_owned(),
            r#"{"type":"cartridge","area":[0,0,9,9],"system":"ps1","name":"","spins":true}"#
                .to_owned(),
        ];
        let context = eframe::egui::Context::default();
        for figure in figures {
            let figure: Figure = serde_json::from_str(&figure).unwrap();
            let output = context.run(Default::default(), |context| {
                let painter = context.layer_painter(eframe::egui::LayerId::background());
                let place = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0));
                draw_figure(
                    &painter,
                    place,
                    [100.0, 100.0],
                    &figure,
                    |area, system, _, _| draw_disc(&painter, area, system, Some(1.0)),
                );
            });
            assert!(!output.shapes.is_empty(), "{figure:?}");
        }
    }

    #[test]
    fn everything_fits_in_any_window() {
        for size in [crate::MIN_SIZE, crate::SIZE, [2000.0, 1200.0]] {
            let area = Rect::from_min_size(Pos2::ZERO, vec2(size[0], size[1] - console::HEIGHT));
            for count in 1..=4 {
                let places = place_choices(area, count);
                assert_eq!(places.len(), count);
                for place in &places {
                    assert!(place.top() >= HEADER + CHOICE_TITLE && place.width() > 90.0);
                    assert!(place.height() > CHOICE_NAME + 40.0);
                    assert!(place.left() >= MARGIN - 0.01 && place.bottom() <= area.bottom());
                    assert!(place.right() <= area.right() - MARGIN + 0.01);
                }
            }
            for size in [[560.0, 280.0], [380.0, 230.0], [220.0, 290.0], [0.0, 0.0]] {
                let size = Vec2::from(size);
                for words in [FEW_WORDS, WORDS] {
                    let place = place_drawing(area, size, words);
                    assert!(place.top() >= HEADER - 0.01);
                    assert!(place.left() >= MARGIN && place.right() <= area.right() - MARGIN);
                    assert!(place.bottom() + words <= area.bottom() + 0.01);
                    assert!(place.width() <= size.x.max(DRAWING_STEP));
                    // 高さを少しずつ変えても、絵の大きさは、ときどきしか変わらない。
                    let widths: BTreeSet<_> = (0..40)
                        .map(|more| {
                            let area = area.with_max_y(area.bottom() + more as f32);
                            place_drawing(area, size, words).width().round() as u32
                        })
                        .collect();
                    assert!(widths.len() <= 5, "{widths:?}");
                }
            }
        }
    }
}
