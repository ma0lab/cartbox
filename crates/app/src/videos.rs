//! 遊んだものを、決まった長さごとに動画にする画面。全部のゲームの動画を、作ったかどうかと一緒に並べる。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use cartbox_core_api::{Button, Buttons};
use cartbox_text::text;
use eframe::egui::{
    self, Align, Align2, Color32, Context, FontId, Key, Painter, Rect, Sense, TextureHandle, Ui,
    Vec2, pos2, vec2,
};

use crate::colors::{AMBER, FAINT, PANEL, TEXT};
use crate::controls::{is_decided, is_newly_pressed};
use crate::film::{Film, Filming, Order, Scene, Trouble, file_name};
use crate::hints::{Cap, Footer};
use crate::labels;
use crate::mapping::Mapping;
use crate::page::draw_check;
use crate::playtime::{day_in_words, length_in_words, total_in_words};
use crate::scenery::draw_wall;
use crate::series::{Episode, Series};
use crate::sets::GameFiles;
use crate::settings::VIDEO_MINUTES;
use crate::widgets::{SMOOTH, WHOLE, draw_elided, draw_text, is_pointed, text_width};

const WIDTH: f32 = 620.0;
const MARGIN: f32 = 26.0;
const HEADER_HEIGHT: f32 = 78.0;
const FOOTER_HEIGHT: f32 = 46.0;
/// ゲームの名前の行と、動画の行の高さ。
const NAME_HEIGHT: f32 = 40.0;
const ROW_HEIGHT: f32 = 62.0;
/// ゲームとゲームの間。
const GAME_GAP: f32 = 14.0;
const PADDING: f32 = 12.0;
/// 終わったときの画面を出す所。
const PICTURE: Vec2 = vec2(64.0, 48.0);
/// 番号の幅と、右の印の幅。
const NUMBER_WIDTH: f32 = 68.0;
const MARK_WIDTH: f32 = 116.0;
/// 1本の長さを選ぶ所。
const LENGTH_SIZE: Vec2 = vec2(116.0, 32.0);
/// 進み具合を出す板。
const CARD: Vec2 = vec2(440.0, 150.0);
const BAR_HEIGHT: f32 = 6.0;

/// 動画が、遊んだとおりにならなかったことの印の、背景と文字の色。
const TROUBLE: [Color32; 2] = [Color32::from_rgb(0x4D, 0x39, 0x12), AMBER];
/// 動画にしたことの印の、背景と文字の色。
const MADE: [Color32; 2] = [
    Color32::from_rgb(0x1B, 0x3D, 0x63),
    Color32::from_rgb(0xB5, 0xD4, 0xF4),
];

/// 画面でしたこと。
#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    /// 1本の長さ（分）を変えた。
    Length(u16),
    /// できた動画のあるフォルダを、OS の画面で開く。
    OpenFolder(PathBuf),
    /// 動画を作れなかったことなどを知らせる。
    Report(String),
    Close,
}

/// 動画にできるゲーム。
pub struct Game {
    /// 棚に出ている名前。
    pub name: String,
    pub files: GameFiles,
    pub series: Series,
}

enum State {
    Choosing,
    /// 作っている動画と、その行。
    Filming(Filming, Row),
    Done(Film, Row),
}

/// 1本の動画の行。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    game: usize,
    /// ゲームの中の、0から数えた番号。
    index: usize,
    episode: Episode,
}

pub struct Videos {
    /// 最後に遊んだものが先。
    games: Vec<Game>,
    /// 1本の長さ（分）。
    minutes: u16,
    rows: Vec<Row>,
    /// 選んでいる行。まだ短いものは選べないので、無ければ `None`。
    selected: Option<usize>,
    /// 動画の置き場。
    folder: PathBuf,
    /// ゲームの置き場を読めないので、並べられない。
    is_disconnected: bool,
    /// 行ごとの、終わったときの画面。画面に出たものだけを読む。
    pictures: HashMap<usize, Option<TextureHandle>>,
    /// 選んでいるものが見えるところまで動かす。
    needs_scroll: bool,
    state: State,
}

impl Videos {
    pub fn new(mut games: Vec<Game>, minutes: u16, folder: PathBuf, is_disconnected: bool) -> Self {
        games.sort_by_key(|game| std::cmp::Reverse(game.series.last_play().started_at));
        let mut videos = Self {
            games,
            minutes,
            rows: Vec::new(),
            selected: None,
            folder,
            is_disconnected,
            pictures: HashMap::new(),
            needs_scroll: false,
            state: State::Choosing,
        };
        videos.arrange();
        // まだ動画にしていない、最初のものから選び始める。
        let next = |row: &Row| row.episode.is_full && !row.episode.is_made;
        videos.selected = videos.rows.iter().position(next).or(videos.selected);
        videos.needs_scroll = true;
        videos
    }

    fn length(&self) -> Duration {
        Duration::from_secs(60 * u64::from(self.minutes))
    }

    /// 行を並べ直す。選んでいた動画は、残っていれば選んだままにする。
    fn arrange(&mut self) {
        let chosen = self.selected.map(|row| &self.rows[row]);
        let chosen = chosen.map(|row| (row.game, row.index));
        let length = self.length();
        self.rows.clear();
        self.pictures.clear();
        for (game, one) in self.games.iter().enumerate() {
            let episodes = one.series.episodes(length).into_iter().enumerate();
            self.rows.extend(episodes.map(|(index, episode)| Row {
                game,
                index,
                episode,
            }));
        }
        let is_chosen = |row: &Row| row.episode.is_full && chosen == Some((row.game, row.index));
        let first = |row: &Row| row.episode.is_full;
        let rows = &self.rows;
        self.selected = rows.iter().position(is_chosen);
        self.selected = self.selected.or_else(|| rows.iter().position(first));
    }

    /// 画面を出し、したことを返す。`pressed` は、新しく押されたボタン。
    pub fn show(
        &mut self,
        context: &Context,
        pressed: Buttons,
        gamepad: Option<&Mapping>,
    ) -> Option<Change> {
        let mut change = self.receive();
        let is_choosing = matches!(self.state, State::Choosing);
        let mut step = 0;
        if is_choosing {
            self.move_selection(pressed);
            step -= isize::from(pressed.is_pressed(Button::Left));
            step += isize::from(pressed.is_pressed(Button::Right));
        }
        let panel = egui::CentralPanel::default().frame(egui::Frame::new());
        let clicked = panel.show(context, |ui| self.draw(ui, gamepad)).inner;
        if let Some(Click::Length(clicked)) = clicked {
            step = clicked;
        }
        if step != 0 && self.step_length(step) {
            change = Some(Change::Length(self.minutes));
            context.request_repaint();
        }
        let goes_back = clicked == Some(Click::Back)
            || pressed.is_pressed(Button::South)
            || is_newly_pressed(context, Key::Escape);
        if goes_back {
            // 作っている途中なら、やめる。
            match std::mem::replace(&mut self.state, State::Choosing) {
                State::Choosing => change = Some(Change::Close),
                State::Filming(..) | State::Done(..) => context.request_repaint(),
            }
        } else if clicked == Some(Click::Decide) || is_decided(pressed) {
            match &self.state {
                State::Choosing => change = change.or(self.start(context)),
                State::Filming(..) => {}
                State::Done(film, _) => {
                    let folder = film.path.parent().map(Path::to_owned);
                    change = folder.map(Change::OpenFolder);
                }
            }
        }
        change
    }

    /// これから作る動画の置き場を変える。
    pub fn set_folder(&mut self, folder: PathBuf) {
        self.folder = folder;
    }

    /// 1本の長さを、選べるものの中で `step` だけ動かす。端なら `false`。
    fn step_length(&mut self, step: isize) -> bool {
        let now = VIDEO_MINUTES.iter().position(|one| *one == self.minutes);
        let next = now.unwrap_or(0).checked_add_signed(step);
        let Some(minutes) = next.and_then(|next| VIDEO_MINUTES.get(next)) else {
            return false;
        };
        self.minutes = *minutes;
        self.arrange();
        self.needs_scroll = true;
        true
    }

    /// 作り終えた動画があれば受け取り、動画にしたことを覚える。
    /// ほかの画面を出している間と、閉じる前にも呼ぶ。
    pub fn receive(&mut self) -> Option<Change> {
        let State::Filming(filming, row) = &self.state else {
            return None;
        };
        let outcome = filming.outcome()?;
        let row = row.clone();
        match outcome {
            Ok(film) => {
                let episodes = self.episodes_to(&row);
                let series = &mut self.games[row.game].series;
                let kept = series.mark_made(&episodes, film.trouble.is_some());
                self.state = State::Done(film, row);
                self.arrange();
                kept.err()
                    .map(|error| Change::Report(text!("video.not_kept", error = error)))
            }
            Err(error) => {
                self.state = State::Choosing;
                Some(Change::Report(error))
            }
        }
    }

    /// `row` と同じゲームの、最初から `row` までの動画。
    fn episodes_to(&self, row: &Row) -> Vec<Episode> {
        let rows = self.rows.iter().filter(|one| one.game == row.game);
        let episodes = rows.take(row.index + 1).map(|one| one.episode.clone());
        episodes.collect()
    }

    /// `ゲーム 第3回` の形の名前。
    fn title(&self, row: &Row) -> String {
        let name = &self.games[row.game].name;
        text!("video.episode", name = name, number = row.index + 1)
    }

    /// 選んでいるものを、動画にし始める。
    fn start(&mut self, context: &Context) -> Option<Change> {
        let row = self.rows[self.selected?].clone();
        let episodes = self.episodes_to(&row);
        if !self.games[row.game].series.check_cuts(&episodes) {
            self.arrange();
            self.needs_scroll = true;
            return Some(Change::Report(text!("video.rearranged").to_owned()));
        }
        let game = &self.games[row.game];
        let Some(pieces) = game.series.pieces(&row.episode) else {
            return Some(Change::Report(text!("video.no_play").to_owned()));
        };
        let scenes = pieces.into_iter().map(|piece| Scene {
            recording: piece.play.path.clone(),
            from: piece.from,
            to: piece.to,
        });
        let order = Order {
            scenes: scenes.collect(),
            files: game.files.clone(),
            folder: self.folder.clone(),
            name: file_name(&self.title(&row)),
        };
        self.state = State::Filming(Filming::start(order, context), row);
        context.request_repaint();
        None
    }

    /// まだ短いものは飛ばす。
    fn move_selection(&mut self, pressed: Buttons) {
        let Some(selected) = self.selected else {
            return;
        };
        let can_select = |row: &usize| self.rows[*row].episode.is_full;
        let next = if pressed.is_pressed(Button::Up) {
            (0..selected).rev().find(can_select)
        } else if pressed.is_pressed(Button::Down) {
            (selected + 1..self.rows.len()).find(can_select)
        } else {
            None
        };
        if next.is_some() {
            (self.selected, self.needs_scroll) = (next, true);
        }
    }

    fn draw(&mut self, ui: &mut Ui, gamepad: Option<&Mapping>) -> Option<Click> {
        let window = ui.max_rect();
        draw_wall(ui.painter(), window);
        let (window, footer) = window.split_top_bottom_at_y(window.bottom() - FOOTER_HEIGHT);
        let width = WIDTH.min(window.width() - 2.0 * MARGIN);
        let column = Rect::from_center_size(window.center(), vec2(width, window.height()));
        let (header, list) = column.split_top_bottom_at_y(column.top() + HEADER_HEIGHT);
        let stepped = self.show_header(ui, header);
        let mut is_picked = false;
        if matches!(self.state, State::Choosing) {
            is_picked = self.show_rows(ui, list);
        } else {
            let area = Rect::from_center_size(list.center(), CARD.min(list.size()));
            self.draw_card(ui.painter(), area);
        }
        self.show_hints(ui, footer, gamepad)
            .or(stepped.map(Click::Length))
            .or(is_picked.then_some(Click::Decide))
    }

    /// 題と、1本の長さを出す。長さの左右が押されたら、動かす向きを返す。
    fn show_header(&self, ui: &Ui, area: Rect) -> Option<isize> {
        let painter = ui.painter();
        let y = area.top() + 36.0;
        let font = |size| FontId::proportional(size);
        let left = pos2(area.left() + PADDING, y);
        painter.text(
            left,
            Align2::LEFT_CENTER,
            text!("video.title"),
            font(20.0),
            TEXT,
        );
        if !matches!(self.state, State::Choosing) {
            return None;
        }
        let right = pos2(area.right() - PADDING, y);
        let chip = Align2::RIGHT_CENTER.anchor_size(right, LENGTH_SIZE);
        painter.rect_filled(chip, 9.0, PANEL);
        let minutes = text!("playtime.minutes", minutes = self.minutes);
        draw_text(painter, chip.center(), &minutes, 14.0, TEXT);
        let label = pos2(chip.left() - PADDING, y);
        let name = text!("video.length");
        painter.text(label, Align2::RIGHT_CENTER, name, font(13.0), FAINT);
        let (less, more) = chip.split_left_right_at_fraction(0.5);
        let ends = [VIDEO_MINUTES.first(), VIDEO_MINUTES.last()];
        let mut stepped = None;
        for (half, mark, step, end) in [(less, "‹", -1, ends[0]), (more, "›", 1, ends[1])] {
            let response = ui.interact(half, ui.id().with(("length", step)), Sense::CLICK);
            let x = if step < 0 {
                chip.left() + 16.0
            } else {
                chip.right() - 16.0
            };
            let ink = match (end == Some(&self.minutes), response.hovered()) {
                (true, _) => FAINT.gamma_multiply(0.4),
                (false, true) => TEXT,
                (false, false) => FAINT,
            };
            draw_text(painter, pos2(x, y), mark, 16.0, ink);
            if response.clicked() {
                stepped = Some(step);
            }
        }
        stepped
    }

    /// ゲームの名前の右に出す、次にすること。
    fn note(&self, game: usize) -> String {
        let mut full = self
            .rows
            .iter()
            .filter(|row| row.game == game && row.episode.is_full)
            .peekable();
        if full.peek().is_none() {
            return text!("video.waiting", minutes = self.minutes);
        }
        match full.find(|row| !row.episode.is_made) {
            Some(row) => text!("video.next", number = row.index + 1),
            None => text!("video.all_made").to_owned(),
        }
    }

    /// 一覧を出す。クリックで選ばれたら `true`。
    fn show_rows(&mut self, ui: &mut Ui, area: Rect) -> bool {
        if self.rows.is_empty() {
            let center = area.center() - vec2(0.0, 0.5 * HEADER_HEIGHT);
            let text = if self.is_disconnected {
                text!("video.disconnected")
            } else {
                text!("film.empty")
            };
            draw_text(ui.painter(), center, text, 14.0, FAINT);
            return false;
        }
        let mut is_picked = false;
        let mut seen = HashSet::new();
        let inside = egui::UiBuilder::new().max_rect(area);
        ui.scope_builder(inside, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            egui::ScrollArea::vertical().show(ui, |ui| {
                let width = ui.available_width();
                for index in 0..self.rows.len() {
                    let (game, is_full) = (self.rows[index].game, self.rows[index].episode.is_full);
                    if index == 0 || self.rows[index - 1].game != game {
                        if index > 0 {
                            ui.add_space(GAME_GAP);
                        }
                        let (place, _) =
                            ui.allocate_exact_size(vec2(width, NAME_HEIGHT), Sense::hover());
                        if ui.is_rect_visible(place) {
                            self.draw_name(ui.painter(), place, game);
                        }
                    }
                    let (place, response) =
                        ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::CLICK);
                    if is_full && is_pointed(&response) {
                        self.selected = Some(index);
                    }
                    if is_full && response.clicked() {
                        (self.selected, is_picked) = (Some(index), true);
                    }
                    if self.selected == Some(index) && std::mem::take(&mut self.needs_scroll) {
                        // 最初の行では、ゲームの名前も見えるようにする。
                        let above = place.with_min_y(place.top() - NAME_HEIGHT);
                        ui.scroll_to_rect(above, None);
                    }
                    if ui.is_rect_visible(place) {
                        seen.insert(index);
                        self.draw_row(ui.painter(), place, index);
                    }
                }
            });
        });
        // 遊んだ回数が増えても、画像をため込まない。
        self.pictures.retain(|index, _| seen.contains(index));
        is_picked
    }

    fn draw_name(&self, painter: &Painter, place: Rect, game: usize) {
        let place = place.shrink2(vec2(PADDING, 0.0));
        let note = self.note(game);
        let right = place.right_center();
        painter.text(
            right,
            Align2::RIGHT_CENTER,
            &note,
            FontId::proportional(12.0),
            FAINT,
        );
        let width = place.width() - text_width(painter, &note, 12.0) - 16.0;
        let name = &self.games[game].name;
        draw_elided(
            painter,
            place.left_center(),
            name,
            15.0,
            TEXT,
            width,
            Align::LEFT,
        );
    }

    fn draw_row(&mut self, painter: &Painter, place: Rect, index: usize) {
        if self.selected == Some(index) {
            painter.rect_filled(place, 10.0, TEXT.gamma_multiply(0.12));
        }
        let place = place.shrink2(vec2(PADDING, 0.0));
        let Row {
            game,
            index: number,
            episode,
        } = &self.rows[index];
        let pieces = self.games[*game].series.pieces(episode).unwrap_or_default();
        let (first, last) = (pieces.first(), pieces.last());
        let frame = Rect::from_min_size(place.left_center() - vec2(0.0, 0.5 * PICTURE.y), PICTURE);
        painter.rect_filled(frame, 4.0, PANEL);
        let picture = self.pictures.entry(index).or_insert_with(|| {
            let image = labels::load(&last?.play.picture())?;
            Some(painter.ctx().load_texture("play", image, SMOOTH))
        });
        if let Some(picture) = picture {
            let size = picture.size_vec2();
            let size = size * (PICTURE / size).min_elem();
            let shade = if episode.is_full { 255 } else { 90 };
            let area = Rect::from_center_size(frame.center(), size);
            painter.image(picture.id(), area, WHOLE, Color32::from_white_alpha(shade));
        }

        let y = place.center().y;
        let font = |size| FontId::proportional(size);
        let ink = if episode.is_full { TEXT } else { FAINT };
        let left = pos2(frame.right() + 16.0, y);
        let number = text!("video.number", number = number + 1);
        painter.text(left, Align2::LEFT_CENTER, number, font(15.0), ink);

        let length = total_in_words(episode.length().as_secs()).unwrap_or_default();
        let right = pos2(place.right() - MARK_WIDTH, y);
        painter.text(right, Align2::RIGHT_CENTER, &length, font(13.0), FAINT);
        let day = |play: &crate::plays::Play| day_in_words(play.started_at());
        let when = match (first, last) {
            _ if !episode.is_full => text!("video.filling").to_owned(),
            (Some(first), Some(last)) if day(first.play) != day(last.play) => {
                text!("video.range", from = day(first.play), to = day(last.play))
            }
            (Some(first), _) => day(first.play),
            _ => String::new(),
        };
        let at = pos2(left.x + NUMBER_WIDTH, y);
        let width = right.x - text_width(painter, &length, 13.0) - 12.0 - at.x;
        draw_elided(painter, at, &when, 13.0, FAINT, width, Align::LEFT);

        if !episode.is_full {
            let done = episode.length().as_secs_f32() / self.length().as_secs_f32();
            let bar = vec2(MARK_WIDTH - 12.0, BAR_HEIGHT);
            draw_bar(
                painter,
                Align2::RIGHT_CENTER.anchor_size(place.right_center(), bar),
                done,
            );
            return;
        }
        let (mark, [back, ink]) = if episode.is_made {
            match episode.has_trouble {
                true => (text!("video.trouble"), TROUBLE),
                false => (text!("video.made"), MADE),
            }
        } else {
            (text!("video.not_yet"), [PANEL, FAINT])
        };
        let size = vec2(text_width(painter, mark, 12.0) + 22.0, 24.0);
        let chip = Align2::RIGHT_CENTER.anchor_size(place.right_center(), size);
        painter.rect_filled(chip, size.y / 2.0, back);
        draw_text(painter, chip.center(), mark, 12.0, ink);
    }

    /// 作っている途中か、できた動画のことを、板に出す。
    fn draw_card(&self, painter: &Painter, area: Rect) {
        let (State::Filming(_, row) | State::Done(_, row)) = &self.state else {
            return;
        };
        let above = area.center_top() - vec2(0.0, 24.0);
        let name = self.title(row);
        draw_elided(
            painter,
            above,
            &name,
            14.0,
            TEXT,
            area.width(),
            Align::Center,
        );
        painter.rect_filled(area, 14.0, PANEL);
        let area = area.shrink(MARGIN);
        let line = |y: f32| pos2(area.center().x, area.top() + y);
        match &self.state {
            State::Choosing => {}
            State::Filming(filming, _) => {
                draw_text(painter, line(12.0), text!("film.making"), 18.0, TEXT);
                let bar = Rect::from_center_size(line(52.0), vec2(area.width(), BAR_HEIGHT));
                draw_bar(painter, bar, filming.progress());
                if let Some(remaining) = filming.remaining() {
                    let time = length_in_words(remaining.as_secs().max(1));
                    let text = text!("film.remaining", time = time);
                    draw_text(painter, line(82.0), &text, 13.0, FAINT);
                }
            }
            State::Done(film, _) => {
                draw_check(painter, line(8.0), 12.0);
                draw_text(painter, line(42.0), text!("film.done"), 18.0, TEXT);
                draw_text(painter, line(70.0), text!("film.saved"), 13.0, FAINT);
                let note = match film.trouble {
                    None => return,
                    Some(Trouble::Differs(seconds)) => {
                        text!("film.differs", time = length_in_words(seconds))
                    }
                    Some(Trouble::CutOff) => text!("film.cut_off").to_owned(),
                };
                let width = area.width();
                draw_elided(
                    painter,
                    line(92.0),
                    &note,
                    12.0,
                    AMBER,
                    width,
                    Align::Center,
                );
            }
        }
    }

    /// 操作の案内を出し、クリックされたものを返す。
    fn show_hints(&self, ui: &Ui, area: Rect, gamepad: Option<&Mapping>) -> Option<Click> {
        let cap = |button, key| Cap::of(button, key, gamepad);
        let mut footer = Footer::new(ui, area);
        let mut is_picked = false;
        match &self.state {
            State::Choosing => {
                let selected = self.selected.map(|row| &self.rows[row].episode);
                if let Some(episode) = selected {
                    let text = if episode.is_made {
                        text!("video.again")
                    } else {
                        text!("video.make")
                    };
                    is_picked = footer.add_button(&[cap(Button::East, "X")], text);
                }
                match gamepad {
                    // 十字キーの絵は1つで、上下と左右の両方を表す。
                    Some(_) => footer.add(&[Cap::Pad(Button::Up)], text!("hint.choose_change")),
                    None => {
                        if selected.is_some() {
                            footer.add(&["↑", "↓"].map(Cap::Key), text!("hint.choose"));
                        }
                        footer.add(&["←", "→"].map(Cap::Key), text!("video.length"));
                    }
                }
            }
            State::Filming(..) => {}
            State::Done(..) => {
                let caps = [cap(Button::East, "X")];
                is_picked = footer.add_button(&caps, text!("settings.open_folder"));
            }
        }
        let back = match self.state {
            State::Filming(..) => text!("common.cancel"),
            State::Choosing | State::Done(..) => text!("common.back"),
        };
        if footer.show_back(back, gamepad) {
            return Some(Click::Back);
        }
        is_picked.then_some(Click::Decide)
    }
}

/// マウスで押したもの。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Click {
    Decide,
    Back,
    /// 1本の長さを動かす向き。
    Length(isize),
}

/// `done`（0〜1）まで進んだ棒。
fn draw_bar(painter: &Painter, area: Rect, done: f32) {
    let radius = area.height() / 2.0;
    painter.rect_filled(area, radius, TEXT.gamma_multiply(0.15));
    let done = area.with_max_x(area.left() + area.width() * done.clamp(0.0, 1.0));
    painter.rect_filled(done, radius, TEXT);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::tests::recorded;
    use cartbox_test_support::{TestFolder, wait_for};
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput};
    use std::fs;
    use std::path::Path;

    const WINDOW: Vec2 = vec2(540.0, 420.0);

    struct Screen {
        videos: Videos,
        context: Context,
    }

    /// `minutes` 分だけ、`day` 日に遊んだゲーム。
    fn game(folder: &Path, name: &str, day: u32, minutes: u64) -> Game {
        let plays = folder.join(name);
        fs::create_dir_all(&plays).unwrap();
        let text = recorded(Duration::from_secs(60 * minutes));
        fs::write(plays.join(format!("2026-12-{day:02} 10.00.00.input")), text).unwrap();
        Game {
            name: name.to_owned(),
            files: GameFiles::single(folder.join(format!("{name}.gb"))),
            series: Series::load(&[plays]).unwrap(),
        }
    }

    impl Screen {
        fn new(folder: &TestFolder, games: Vec<Game>) -> Self {
            let mut screen = Self {
                videos: Videos::new(games, 30, folder.path().join("movies"), false),
                context: Context::default(),
            };
            screen.press(&[]);
            screen
        }

        fn update(&mut self, pressed: &[Button], events: Vec<Event>) -> Option<Change> {
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
                events,
                ..Default::default()
            };
            let pressed = Buttons::from_iter(pressed.iter().copied());
            let mut change = None;
            let _ = self.context.clone().run(raw, |context| {
                change = self.videos.show(context, pressed, None);
            });
            change
        }

        fn press(&mut self, pressed: &[Button]) -> Option<Change> {
            self.update(pressed, Vec::new())
        }

        fn click(&mut self, at: Pos2) -> Option<Change> {
            let button = |pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.update(&[], vec![Event::PointerMoved(at)]);
            self.update(&[], vec![button(true)]);
            self.update(&[], vec![button(false)])
        }

        /// 選んでいる動画の、ゲームの名前と番号。
        fn selected(&self) -> Option<(&str, usize)> {
            let row = &self.videos.rows[self.videos.selected?];
            Some((&self.videos.games[row.game].name, row.index + 1))
        }

        /// 作り終えるか、失敗するまで待つ。
        fn wait(&mut self) -> Option<Change> {
            wait_for(|| {
                let change = self.press(&[]);
                let is_done = !matches!(self.videos.state, State::Filming(..));
                (change.is_some() || is_done).then_some(change)
            })
        }
    }

    #[test]
    fn only_full_videos_can_be_chosen() {
        let folder = TestFolder::new();
        let games = vec![
            game(folder.path(), "a", 1, 70),
            game(folder.path(), "b", 3, 5),
            game(folder.path(), "c", 2, 30),
        ];
        let mut screen = Screen::new(&folder, games);
        let names: Vec<_> = screen
            .videos
            .games
            .iter()
            .map(|game| game.name.as_str())
            .collect();
        assert_eq!(names, ["b", "c", "a"]);
        assert_eq!(screen.videos.rows.len(), 5);
        // 短いものは飛ばす。
        assert_eq!(screen.selected(), Some(("c", 1)));
        screen.press(&[Button::Up]);
        assert_eq!(screen.selected(), Some(("c", 1)));
        for expected in [("a", 1), ("a", 2), ("a", 2)] {
            screen.press(&[Button::Down]);
            assert_eq!(screen.selected(), Some(expected));
        }
        let notes = [0, 1, 2].map(|game| screen.videos.note(game));
        assert_eq!(notes, ["Not 30 min yet", "Next: #1", "Next: #1"]);
        assert_eq!(screen.press(&[Button::South]), Some(Change::Close));
    }

    #[test]
    fn the_length_is_changed_with_the_buttons_and_the_mouse() {
        let folder = TestFolder::new();
        let mut screen = Screen::new(&folder, vec![game(folder.path(), "a", 1, 60)]);
        assert_eq!(screen.press(&[Button::Left]), Some(Change::Length(20)));
        assert_eq!(screen.videos.rows.len(), 3);
        let right = pos2(WINDOW.x - MARGIN - PADDING - 16.0, 36.0);
        assert_eq!(screen.click(right), Some(Change::Length(30)));
        assert_eq!(screen.click(right), Some(Change::Length(45)));
        assert_eq!(screen.click(right), Some(Change::Length(60)));
        assert_eq!(screen.press(&[Button::Right]), None);
        assert_eq!(
            (screen.videos.rows.len(), screen.selected()),
            (1, Some(("a", 1)))
        );
    }

    #[test]
    fn a_failure_is_told_and_returns_to_the_list() {
        let folder = TestFolder::new();
        let mut screen = Screen::new(&folder, vec![game(folder.path(), "a", 1, 60)]);
        // ゲームのファイルが無い。
        assert_eq!(screen.press(&[Button::East]), None);
        assert!(matches!(screen.wait(), Some(Change::Report(_))));
        assert!(matches!(screen.videos.state, State::Choosing));
        assert!(screen.videos.rows.iter().all(|row| !row.episode.is_made));
        // 行を押しても、始まる。
        screen.click(pos2(270.0, HEADER_HEIGHT + NAME_HEIGHT + 1.5 * ROW_HEIGHT));
        assert_eq!(screen.selected(), Some(("a", 2)));
        assert!(matches!(screen.wait(), Some(Change::Report(_))));
    }

    /// 作り終えてから失敗しないよう、始める前に、並べ直して知らせる。
    #[test]
    fn videos_cut_in_another_window_are_rearranged_before_starting() {
        let folder = TestFolder::new();
        let mut screen = Screen::new(&folder, vec![game(folder.path(), "a", 1, 60)]);
        let mut other = Series::load(&[folder.path().join("a")]).unwrap();
        let first = &other.episodes(Duration::from_secs(1200))[..1];
        other.mark_made(first, false).unwrap();

        let told = Some(Change::Report(text!("video.rearranged").to_owned()));
        assert_eq!(screen.press(&[Button::East]), told);
        assert!(matches!(screen.videos.state, State::Choosing));
        let rows = &screen.videos.rows;
        assert_eq!(
            rows[0].episode,
            other.episodes(Duration::from_secs(1200))[0]
        );
        assert_eq!(rows[1].episode.length(), Duration::from_secs(1800));
        // 並べ直したあとは、始められる。
        assert_eq!(screen.press(&[Button::East]), None);
        assert!(matches!(screen.videos.state, State::Filming(..)));
    }

    #[test]
    fn nothing_starts_without_full_videos() {
        let folder = TestFolder::new();
        for games in [vec![], vec![game(folder.path(), "a", 1, 5)]] {
            let mut screen = Screen::new(&folder, games);
            for button in [Button::Down, Button::East] {
                assert_eq!(screen.press(&[button]), None);
            }
            assert!(matches!(screen.videos.state, State::Choosing));
        }
    }

    #[test]
    fn made_videos_are_marked() {
        let folder = TestFolder::new();
        let mut screen = Screen::new(&folder, vec![game(folder.path(), "a", 1, 60)]);
        let first = [screen.videos.rows[0].episode.clone()];
        let series = &mut screen.videos.games[0].series;
        series.mark_made(&first, false).unwrap();
        screen.videos.arrange();
        assert_eq!(screen.videos.note(0), "Next: #2");
        // 開き直すと、次のものから選ぶ。
        let again = Series::load(&[folder.path().join("a")]).unwrap();
        let game = Game {
            series: again,
            ..screen.videos.games.remove(0)
        };
        let mut screen = Screen::new(&folder, vec![game]);
        assert_eq!(screen.selected(), Some(("a", 2)));

        let row = screen.videos.rows[1].clone();
        let film = Film {
            path: folder.path().join("movies/a.mp4"),
            trouble: Some(Trouble::Differs(70)),
        };
        screen.videos.state = State::Done(film, row);
        let opened = Some(Change::OpenFolder(folder.path().join("movies")));
        assert_eq!(screen.press(&[Button::East]), opened);
        assert_eq!(screen.click(pos2(40.0, 400.0)), opened);
        // もどると、まず一覧に戻る。
        assert_eq!(screen.click(pos2(500.0, 400.0)), None);
        assert_eq!(screen.click(pos2(500.0, 400.0)), Some(Change::Close));
    }

    /// 作り終えると、印が付く。ほかの画面を出している間に終わっても、受け取れる。
    #[test]
    #[cfg(target_os = "macos")]
    fn a_finished_video_is_marked() {
        use crate::film::tests::mac::{order, record};

        let folder = TestFolder::new();
        let mut screen = Screen::new(&folder, vec![game(folder.path(), "a", 1, 60)]);
        let (files, recording) = record(folder.path(), 2);
        let movies = folder.path().join("movies");
        for (row, is_shown) in [(0, true), (1, false)] {
            let order = order(&files, &movies, &[(&recording, 0, 1000)]);
            let filming = Filming::start(order, &screen.context);
            screen.videos.state = State::Filming(filming, screen.videos.rows[row].clone());
            if is_shown {
                assert_eq!(screen.wait(), None);
            } else {
                wait_for(|| {
                    assert_eq!(screen.videos.receive(), None);
                    matches!(screen.videos.state, State::Done(..)).then_some(())
                });
            }
            assert!(screen.videos.rows[row].episode.is_made);
            assert_eq!(screen.press(&[Button::South]), None);
        }
        let series = Series::load(&[folder.path().join("a")]).unwrap();
        let episodes = series.episodes(Duration::from_secs(1800));
        assert!(episodes.iter().all(|episode| episode.is_made));

        // 記録が無くなっていれば、短い動画を作らずに知らせる。
        fs::remove_file(folder.path().join("a/2026-12-01 10.00.00.input")).unwrap();
        fs::copy(
            &recording,
            folder.path().join("a/2026-12-02 10.00.00.input"),
        )
        .unwrap();
        screen.videos.games[0].series = Series::load(&[folder.path().join("a")]).unwrap();
        assert!(matches!(
            screen.press(&[Button::East]),
            Some(Change::Report(_))
        ));
    }
}
