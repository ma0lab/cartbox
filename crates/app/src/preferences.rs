//! 設定の画面。左に項目、右にその中身を出す。

use cartbox_core_api::{Button, Buttons};
use cartbox_text::{Language, text};
use eframe::egui::emath::TSTransform;
use eframe::egui::{
    self, Align, Align2, Color32, Context, FontId, Key, Painter, Pos2, Rect, Sense, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::casing;
use crate::colors::{AMBER, FAINT, HIGHLIGHT, INK, TEXT};
use crate::controls::{is_decided, is_newly_pressed};
use crate::disc_mark::DiscMark;
use crate::hints::{Cap, Footer};
use crate::icons::Icon;
use crate::journal::Journal;
use crate::log_view::LogView;
use crate::looks::COLORS;
use crate::mapping::Mapping;
use crate::movie;
use crate::scenery::draw_wall;
use crate::screens::{Scene, Screens};
use crate::volume::{self, Volume};
use crate::widgets::{draw_elided, draw_text, draw_warning, draw_white_button, text_width};

/// 左の、項目を並べる所の幅。狭いウィンドウでは、狭いほうにする。
const SIDE_WIDTH: [f32; 2] = [184.0, 206.0];
const SIDE_MARGIN: f32 = 14.0;
/// 項目の間隔と、そのうちの、項目の間のすき間。低いウィンドウでは、間隔を詰めて全部を入れる。
const SECTION_STEP: f32 = 46.0;
const SECTION_SPACE: f32 = 4.0;
/// 「このゲーム」と、ほかの項目の間。
const SECTION_GAP: f32 = 20.0;
/// 上の、題に使う高さ。
const HEADING_HEIGHT: f32 = 70.0;
/// 下の、操作の案内の高さ。
const FOOTER_HEIGHT: f32 = 46.0;

const ROW_HEIGHT: f32 = 58.0;
const ROW_STEP: f32 = 66.0;
const ROW_PADDING: f32 = 16.0;
const CORNER: f32 = 12.0;
/// 右の中身の、左右の余白。
const MARGIN: [f32; 2] = [14.0, 30.0];

/// 見え方を確かめる絵の高さ。これより低くなるときは、出さない。
const PREVIEW_HEIGHT: [f32; 2] = [110.0, 232.0];
const PREVIEW_MARGIN: f32 = 10.0;

const CHIP_HEIGHT: f32 = 32.0;
const CHIP_PADDING: f32 = 13.0;
const MIN_CHIP_PADDING: f32 = 4.0;
const TROUGH: Color32 = Color32::from_rgb(0x0E, 0x10, 0x17);
const COLOR_STEP: f32 = 30.0;
const LEVEL_STEP: f32 = 14.0;
const TOGGLE: Vec2 = vec2(44.0, 25.0);

/// 左に並ぶ項目。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// 遊んでいる途中だけ選べる。
    Game,
    General,
    Screen,
    Sound,
    Controller,
    Places,
    Log,
}

const SECTIONS: [Section; 7] = [
    Section::Game,
    Section::General,
    Section::Screen,
    Section::Sound,
    Section::Controller,
    Section::Places,
    Section::Log,
];

impl Section {
    fn name(self) -> &'static str {
        match self {
            Self::Game => text!("settings.game"),
            Self::General => text!("settings.general"),
            Self::Screen => text!("settings.screen"),
            Self::Sound => text!("settings.sound"),
            Self::Controller => text!("settings.controller"),
            Self::Places => text!("settings.places"),
            Self::Log => text!("settings.log"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Game => Icon::Cartridge,
            Self::General => Icon::Globe,
            Self::Screen => Icon::Screen,
            Self::Sound => Icon::Sound,
            Self::Controller => Icon::Gamepad,
            Self::Places => Icon::Folder,
            Self::Log => Icon::Log,
        }
    }
}

/// 画面で見せるものと、変えられるもの。変えたら、その場で書きかえる。
pub struct Options<'a> {
    /// 遊んでいる途中か。
    pub is_playing: bool,
    /// 組のディスクの枚数と、入っているディスクの番号。組でなければ `None`。
    pub discs: Option<(usize, usize)>,
    pub language: &'a mut Language,
    /// 棚の、何枚組かのディスクに添える印。
    pub disc_mark: &'a mut DiscMark,
    /// 本体の色。[`COLORS`] の番号。
    pub casing: &'a mut usize,
    /// 画面だけを出す。
    pub is_bare: &'a mut bool,
    pub is_fullscreen: bool,
    pub volume: &'a mut Volume,
    /// 画面のコントローラーを出す。
    pub is_controller_shown: &'a mut bool,
    /// ゲームの置き場。選んでいなければ `None`。
    pub games: Option<String>,
    /// バックアップの場所。
    pub backups: String,
    /// 作った動画を保存する場所。
    pub videos: String,
    /// セーブとバックアップが、同じディスクにあるか。
    pub is_same_disk: bool,
    /// 場所を選ぶ画面を出せるか。
    pub can_choose_folder: bool,
    pub journal: &'a Journal,
    /// 遊んでいる間に、画面の下で使っている高さ。
    pub below: f32,
}

/// 画面でしたことのうち、呼んだ側がすること。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Close,
    /// いまの画面をラベルにする。
    Trim,
    /// この番号のディスクに入れ替える。
    InsertDisc(usize),
    /// フル画面とウィンドウを切り替える。
    ToggleFullscreen,
    /// ゲームパッドの割り当てを変える。
    Assign,
    ChooseGames,
    ChooseBackups,
    ChooseVideos,
    /// ゲームの置き場を、OS の画面で開く。
    OpenGames,
    /// バックアップの場所を、OS の画面で開く。
    OpenBackups,
    /// 作った動画の置き場を、OS の画面で開く。
    OpenVideos,
    /// ログのファイルのあるフォルダを開く。
    OpenLogs,
}

/// 右に並ぶ、1つずつの設定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Trim,
    Disc,
    Language,
    DiscMark,
    Size,
    Casing,
    Fullscreen,
    Volume,
    Mute,
    Assign,
    Controller,
    Games,
    Backups,
    Videos,
}

/// 設定の形と、いまの値。
enum Kind {
    /// 並んだ名前から1つ選ぶ。
    Choices(Vec<String>, usize),
    Colors(usize),
    Level(u8),
    Toggle(bool),
    /// 押すと、ほかの画面が開くか、何かが起きる。
    Action(&'static str),
    /// 場所。開くのと、変えられるなら変えるのとの、2つのボタンを出す。
    Place {
        name: String,
        can_change: bool,
    },
    /// まだ選んでいない場所。見せるだけ。
    NoPlace,
}

/// [`Kind::Place`] の、変えるボタンと開くボタンの番号。
const CHANGE: usize = 0;
const OPEN: usize = 1;

impl Row {
    fn name(self) -> &'static str {
        match self {
            Self::Trim => text!("settings.trim"),
            Self::Disc => text!("settings.disc"),
            Self::Language => text!("settings.language"),
            Self::DiscMark => text!("settings.disc_mark"),
            Self::Size => text!("settings.size"),
            Self::Casing => text!("settings.casing"),
            Self::Fullscreen => text!("settings.fullscreen"),
            Self::Volume => text!("settings.volume"),
            Self::Mute => text!("settings.mute"),
            Self::Assign => text!("settings.assign"),
            Self::Controller => text!("settings.on_screen"),
            Self::Games => text!("settings.games"),
            Self::Backups => text!("settings.backups"),
            Self::Videos => text!("video.title"),
        }
    }

    /// 同じことができるキー。
    fn key(self, options: &Options<'_>) -> Option<&'static str> {
        match self {
            Self::Trim => Some("T"),
            Self::Fullscreen => Some("F"),
            Self::Mute => Some("M"),
            Self::Assign => Some("C"),
            Self::Controller if options.is_playing => Some("H"),
            _ => None,
        }
    }

    fn kind(self, options: &Options<'_>) -> Kind {
        let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        match self {
            Self::Trim => Kind::Action(text!("common.choose")),
            Self::Disc => {
                let (count, inserted) = options.discs.unwrap_or_default();
                let names = (1..=count).map(|disc| text!("disc.number", number = disc));
                Kind::Choices(names.collect(), inserted)
            }
            Self::Language => {
                let chosen = Language::ALL.iter().position(|one| one == options.language);
                Kind::Choices(
                    names(&Language::ALL.map(Language::name)),
                    chosen.unwrap_or(0),
                )
            }
            Self::DiscMark => {
                let chosen = DiscMark::ALL
                    .iter()
                    .position(|one| one == options.disc_mark);
                Kind::Choices(
                    names(&DiscMark::ALL.map(DiscMark::name)),
                    chosen.unwrap_or(0),
                )
            }
            Self::Size => Kind::Choices(
                names(&[text!("settings.with_casing"), text!("settings.screen_only")]),
                usize::from(*options.is_bare),
            ),
            Self::Casing => Kind::Colors(*options.casing),
            Self::Fullscreen => Kind::Toggle(options.is_fullscreen),
            Self::Volume => Kind::Level(options.volume.shown_level()),
            Self::Mute => Kind::Toggle(options.volume.is_muted()),
            Self::Assign => Kind::Action(text!("common.change")),
            Self::Controller => Kind::Toggle(*options.is_controller_shown),
            Self::Games | Self::Backups | Self::Videos => {
                let name = match (&options.games, self) {
                    (None, _) => return Kind::NoPlace,
                    (Some(games), Self::Games) => games.clone(),
                    (_, Self::Videos) => options.videos.clone(),
                    _ => options.backups.clone(),
                };
                // 遊んでいる途中に変えると、棚の並びまで変わってしまう。
                let can_change = options.can_choose_folder && !options.is_playing;
                Kind::Place { name, can_change }
            }
        }
    }

    /// 場所を、OS の画面で開けるか。
    fn can_open(self, options: &Options<'_>) -> bool {
        matches!(self.kind(options), Kind::Place { .. })
    }

    /// `index` 番目の値にする。オンとオフの切り替えでは、0がオフ、1がオン。
    fn set(self, index: usize, options: &mut Options<'_>) -> Option<Change> {
        match self {
            Self::Trim => return Some(Change::Trim),
            Self::Disc => return Some(Change::InsertDisc(index)),
            Self::Language => *options.language = Language::ALL[index],
            Self::DiscMark => *options.disc_mark = DiscMark::ALL[index],
            Self::Size => *options.is_bare = index == 1,
            Self::Casing => *options.casing = index,
            Self::Fullscreen => return Some(Change::ToggleFullscreen),
            Self::Volume => options.volume.set(index as u8),
            Self::Mute => options.volume.toggle_mute(),
            Self::Assign => return Some(Change::Assign),
            Self::Controller => *options.is_controller_shown = index == 1,
            Self::Games if index == OPEN => return Some(Change::OpenGames),
            Self::Games => return Some(Change::ChooseGames),
            Self::Backups if index == OPEN => return Some(Change::OpenBackups),
            Self::Backups => return Some(Change::ChooseBackups),
            Self::Videos if index == OPEN => return Some(Change::OpenVideos),
            Self::Videos => return Some(Change::ChooseVideos),
        }
        None
    }

    /// 左右の操作で、となりの値にする。
    fn step(self, is_next: bool, options: &mut Options<'_>) -> Option<Change> {
        let (index, count) = match self.kind(options) {
            // ミュートの間に下げて、音が出ることがないようにする。
            Kind::Level(level) => {
                match is_next {
                    true => options.volume.raise(),
                    false if level > 0 => options.volume.lower(),
                    false => {}
                }
                return None;
            }
            Kind::Choices(names, index) => (index, names.len()),
            Kind::Colors(index) => (index, COLORS.len()),
            Kind::Toggle(is_on) => (usize::from(is_on), 2),
            Kind::Action(_) | Kind::Place { .. } | Kind::NoPlace => return None,
        };
        let next = if is_next {
            (index + 1).min(count.saturating_sub(1))
        } else {
            index.saturating_sub(1)
        };
        (next != index).then(|| self.set(next, options)).flatten()
    }

    /// 決めるボタンを押したとき。選ぶものは、次の値にする。
    fn choose(self, options: &mut Options<'_>) -> Option<Change> {
        let next = match self.kind(options) {
            Kind::Choices(names, index) => (index + 1) % names.len().max(1),
            Kind::Colors(index) => (index + 1) % COLORS.len(),
            Kind::Toggle(is_on) => usize::from(!is_on),
            Kind::Action(_) => 0,
            Kind::Place { can_change, .. } => {
                if can_change {
                    CHANGE
                } else {
                    OPEN
                }
            }
            Kind::Level(_) | Kind::NoPlace => return None,
        };
        self.set(next, options)
    }
}

/// `section` に並ぶ設定。
fn rows(section: Section, options: &Options<'_>) -> Vec<Row> {
    let rows: &[Row] = match section {
        Section::Game => &[Row::Trim, Row::Disc],
        Section::General => &[Row::Language, Row::DiscMark],
        Section::Screen => &[Row::Size, Row::Casing, Row::Fullscreen],
        Section::Sound => &[Row::Volume, Row::Mute],
        Section::Controller => &[Row::Assign, Row::Controller],
        Section::Places => &[Row::Games, Row::Backups, Row::Videos],
        // 一覧だけを出す。
        Section::Log => &[],
    };
    let is_usable = |row: &Row| match row {
        Row::Disc => options.discs.is_some(),
        Row::Videos => movie::IS_AVAILABLE,
        _ => true,
    };
    rows.iter().copied().filter(is_usable).collect()
}

pub struct Preferences {
    section: Section,
    selected: usize,
    log: LogView,
}

impl Preferences {
    pub fn new(section: Section) -> Self {
        Self {
            section,
            selected: 0,
            log: LogView::default(),
        }
    }

    pub fn section(&self) -> Section {
        self.section
    }

    /// 画面を出し、したことを返す。`pressed` は、新しく押されたボタン。
    pub fn show(
        &mut self,
        context: &Context,
        pressed: Buttons,
        gamepad: Option<&Mapping>,
        screens: &mut Screens,
        mut options: Options<'_>,
    ) -> Option<Change> {
        let is_closed = is_newly_pressed(context, Key::Escape) || pressed.is_pressed(Button::South);
        let change = self.press(pressed, &mut options);
        let panel = egui::CentralPanel::default().frame(egui::Frame::new());
        let clicked = panel.show(context, |ui| self.draw(ui, gamepad, screens, &mut options));
        if is_closed {
            return Some(Change::Close);
        }
        change.or(clicked.inner)
    }

    fn sections(options: &Options<'_>) -> impl Iterator<Item = Section> + Clone {
        let is_playing = options.is_playing;
        let sections = SECTIONS.into_iter();
        sections.filter(move |section| *section != Section::Game || is_playing)
    }

    pub fn open(&mut self, section: Section) {
        if self.section != section {
            self.section = section;
            self.selected = 0;
            self.log = LogView::default();
        }
    }

    fn press(&mut self, pressed: Buttons, options: &mut Options<'_>) -> Option<Change> {
        let sections: Vec<_> = Self::sections(options).collect();
        let place = sections.iter().position(|one| *one == self.section);
        let place = place.unwrap_or(0);
        let last = sections.len() - 1;
        if pressed.is_pressed(Button::L1) {
            self.open(sections[place.checked_sub(1).unwrap_or(last)]);
        } else if pressed.is_pressed(Button::R1) {
            self.open(sections[if place == last { 0 } else { place + 1 }]);
        }
        let is_chosen = is_decided(pressed);
        if self.section == Section::Log {
            self.log.press(pressed);
            return is_chosen.then_some(Change::OpenLogs);
        }
        let rows = rows(self.section, options);
        if pressed.is_pressed(Button::Up) {
            self.selected = self.selected.saturating_sub(1);
        }
        if pressed.is_pressed(Button::Down) {
            self.selected += 1;
        }
        self.selected = self.selected.min(rows.len() - 1);
        let row = rows[self.selected];
        if pressed.is_pressed(Button::Left) {
            row.step(false, options)
        } else if pressed.is_pressed(Button::Right) {
            row.step(true, options)
        } else if pressed.is_pressed(Button::West) && row.can_open(options) {
            row.set(OPEN, options)
        } else if is_chosen {
            row.choose(options)
        } else {
            None
        }
    }

    fn draw(
        &mut self,
        ui: &Ui,
        gamepad: Option<&Mapping>,
        screens: &mut Screens,
        options: &mut Options<'_>,
    ) -> Option<Change> {
        let area = ui.max_rect();
        let painter = ui.painter();
        draw_wall(painter, area);
        let layout = Layout::new(area);
        painter.rect_filled(layout.side, 0.0, Color32::from_black_alpha(46));
        let edge = Stroke::new(1.0, TEXT.gamma_multiply(0.08));
        painter.vline(layout.side.right(), layout.side.y_range(), edge);
        let rows = rows(self.section, options);
        let selected = rows.get(self.selected).map(|row| row.kind(options));
        let is_closed = show_hints(ui, layout.footer, gamepad, selected);

        self.draw_sections(ui, layout.side, options);
        draw_heading(painter, layout.main.left_top(), self.section.name(), 19.0);

        let closed = is_closed.then_some(Change::Close);
        if self.section == Section::Log {
            return closed.or(self.show_log(ui, layout.main, options.journal));
        }
        let mut top = layout.main.top() + HEADING_HEIGHT;
        if self.section == Section::Screen {
            let rest = layout.main.bottom() - top - ROW_STEP * rows.len() as f32;
            let height = (rest - PREVIEW_MARGIN).min(PREVIEW_HEIGHT[1]);
            if height >= PREVIEW_HEIGHT[0] {
                let size = vec2(layout.main.width(), height);
                let place = Rect::from_min_size(pos2(layout.main.left(), top), size);
                show_preview(ui, place, screens, options);
                top += height + PREVIEW_MARGIN;
            }
        }
        let mut change = closed;
        let below = top + ROW_STEP * rows.len() as f32;
        for (index, row) in rows.into_iter().enumerate() {
            let corner = pos2(layout.main.left(), top + ROW_STEP * index as f32);
            let place = Rect::from_min_size(corner, vec2(layout.main.width(), ROW_HEIGHT));
            let is_selected = index == self.selected;
            let (chosen, is_touched) = show_row(ui, place, row, is_selected, options);
            if is_touched {
                self.selected = index;
            }
            if let Some(chosen) = chosen {
                change = change.or(row.set(chosen, options));
            }
        }
        if self.section == Section::Places && options.is_same_disk {
            draw_same_disk(painter, layout.main.with_min_y(below + 6.0));
        }
        change
    }

    fn show_log(&mut self, ui: &Ui, area: Rect, journal: &Journal) -> Option<Change> {
        let (heading, list) = area.split_top_bottom_at_y(area.top() + HEADING_HEIGHT);
        self.log
            .show(ui, list.with_max_y(list.bottom() - 10.0), journal);
        let painter = ui.painter();
        journal.folder()?;
        let name = text!("settings.open_folder");
        let width = text_width(painter, name, 13.0) + 2.0 * CHIP_PADDING;
        let center = pos2(
            heading.right() - width / 2.0,
            heading.top() + HEADING_HEIGHT * 0.56,
        );
        let place = Rect::from_center_size(center, vec2(width, CHIP_HEIGHT));
        let response = ui.interact(place, ui.id().with(name), Sense::CLICK);
        draw_white_button(painter, place, response.hovered());
        draw_text(painter, center, name, 13.0, INK);
        response.clicked().then_some(Change::OpenLogs)
    }

    fn draw_sections(&mut self, ui: &Ui, side: Rect, options: &Options<'_>) {
        let painter = ui.painter();
        let corner = side.left_top() + vec2(SIDE_MARGIN + 12.0, 0.0);
        draw_heading(painter, corner, text!("common.settings"), 22.0);
        for (section, place) in section_places(side, Self::sections(options)) {
            let is_on = section == self.section;
            let response = ui.interact(place, ui.id().with(section.name()), Sense::CLICK);
            if response.clicked() {
                self.open(section);
            }
            if is_on || response.hovered() {
                let light = if is_on { 0.16 } else { 0.06 };
                painter.rect_filled(place, 10.0, TEXT.gamma_multiply(light));
            }
            let ink = if is_on { TEXT } else { FAINT };
            let middle = place.left_center();
            section
                .icon()
                .draw(painter, middle + vec2(22.0, 0.0), 8.0, ink);
            let left = middle + vec2(43.0, 0.0);
            let width = place.right() - left.x - 4.0;
            draw_elided(painter, left, section.name(), 14.5, ink, width, Align::LEFT);
            if section == Section::Game {
                let y = place.bottom() + SECTION_GAP / 2.0;
                let line = Stroke::new(1.0, TEXT.gamma_multiply(0.1));
                painter.hline(place.shrink2(vec2(12.0, 0.0)).x_range(), y, line);
            }
        }
    }
}

/// 画面の分け方。
struct Layout {
    side: Rect,
    main: Rect,
    footer: Rect,
}

impl Layout {
    fn new(area: Rect) -> Self {
        let (upper, footer) = area.split_top_bottom_at_y(area.bottom() - FOOTER_HEIGHT);
        let width = (area.width() * 0.25).clamp(SIDE_WIDTH[0], SIDE_WIDTH[1]);
        let (side, main) = upper.split_left_right_at_x(area.left() + width);
        let margin = (main.width() * 0.05).clamp(MARGIN[0], MARGIN[1]);
        Self {
            side,
            main: main.shrink2(vec2(margin, 0.0)),
            footer,
        }
    }
}

/// 左の項目を並べる位置。
fn section_places(
    side: Rect,
    sections: impl Iterator<Item = Section>,
) -> impl Iterator<Item = (Section, Rect)> {
    let mut top = side.top() + HEADING_HEIGHT;
    let room = side.bottom() - top - SECTION_GAP;
    let step = SECTION_STEP.min(room / SECTIONS.len() as f32);
    sections.map(move |section| {
        let corner = pos2(side.left() + SIDE_MARGIN, top);
        let size = vec2(side.width() - 2.0 * SIDE_MARGIN, step - SECTION_SPACE);
        top += step;
        if section == Section::Game {
            top += SECTION_GAP;
        }
        (section, Rect::from_min_size(corner, size))
    })
}

fn draw_heading(painter: &Painter, corner: Pos2, text: &str, size: f32) {
    let left = corner + vec2(0.0, HEADING_HEIGHT * 0.56);
    let font = FontId::proportional(size);
    painter.text(left, Align2::LEFT_CENTER, text, font, TEXT);
}

/// 操作の案内を出す。「もどる」が押されたら `true`。
fn show_hints(ui: &Ui, area: Rect, gamepad: Option<&Mapping>, selected: Option<Kind>) -> bool {
    let cap = |button, key| Cap::of(button, key, gamepad);
    let is_empty = matches!(selected, Some(Kind::NoPlace));
    let (is_action, can_open) = match selected {
        Some(Kind::Action(_)) => (true, false),
        Some(Kind::Place { can_change, .. }) => (can_change, true),
        _ => (false, false),
    };
    let mut hints = vec![(
        vec![cap(Button::L1, "A"), cap(Button::R1, "S")],
        text!("hint.sections"),
    )];
    match gamepad {
        // 十字キーの絵は1つで、上下と左右の両方を表す。
        Some(_) => hints.push((vec![Cap::Pad(Button::Up)], text!("hint.choose_change"))),
        None => {
            hints.push((["↑", "↓"].map(Cap::Key).to_vec(), text!("hint.choose")));
            if !is_action && !can_open && !is_empty {
                hints.push((["←", "→"].map(Cap::Key).to_vec(), text!("common.change")));
            }
        }
    }
    if is_action {
        let text = if can_open {
            text!("common.change")
        } else {
            text!("hint.decide")
        };
        hints.push((vec![cap(Button::East, "X")], text));
    }
    if can_open {
        hints.push((vec![cap(Button::West, "D")], text!("settings.open")));
    }
    let mut footer = Footer::new(ui, area);
    for (caps, text) in hints {
        footer.add(&caps, text);
    }
    footer.show_back(text!("common.back"), gamepad)
}

/// いまの設定での見え方を、ウィンドウごと小さくして出す。
fn show_preview(ui: &Ui, place: Rect, screens: &mut Screens, options: &Options<'_>) {
    ui.painter().rect_filled(place, CORNER, TROUGH);
    let window = ui.ctx().content_rect();
    let inside = place.shrink(PREVIEW_MARGIN);
    let scale = (inside.size() / window.size()).min_elem();
    let corner = inside.center() - window.size() * scale / 2.0;
    // 本物と同じ大きさで描いてから、重ねる層ごと縮める。
    let layer = egui::Area::new(ui.id().with("preview"))
        .fixed_pos(window.min)
        .constrain(false)
        .interactable(false)
        .order(egui::Order::Middle);
    layer.show(ui.ctx(), |ui| {
        let shift = TSTransform::from_translation(corner.to_vec2());
        let to_corner = TSTransform::from_translation(-window.min.to_vec2());
        let transform = shift * TSTransform::from_scaling(scale) * to_corner;
        ui.ctx().set_transform_layer(ui.layer_id(), transform);
        let color = casing::faded(ui.ctx(), COLORS[*options.casing].body);
        let scene = Scene {
            area: window,
            playing: window.with_max_y(window.bottom() - options.below),
            paused: (window, 0.0),
            casing: (!*options.is_bare).then_some(color),
            engraving: 1.0,
            is_on: options.is_playing,
            scale,
        };
        screens.draw(&ui.painter().with_clip_rect(window), &scene);
    });
}

/// 1つの設定を出す。押された値の番号と、マウスで触ったかを返す。
fn show_row(
    ui: &Ui,
    place: Rect,
    row: Row,
    is_selected: bool,
    options: &Options<'_>,
) -> (Option<usize>, bool) {
    let painter = ui.painter();
    let id = ui.id().with(row.name());
    // キーボードで選べるようにすると、Enter が、決めるのとクリックの両方になる。
    let response = ui.interact(place, id, Sense::CLICK);
    let light = if is_selected { 0.1 } else { 0.045 };
    painter.rect_filled(place, CORNER, TEXT.gamma_multiply(light));
    if is_selected {
        let ring = Stroke::new(2.0, HIGHLIGHT);
        painter.rect_stroke(place, CORNER, ring, StrokeKind::Inside);
    }

    let left = place.left_center() + vec2(ROW_PADDING, 0.0);
    let font = FontId::proportional(14.5);
    let name = painter.text(left, Align2::LEFT_CENTER, row.name(), font, TEXT);
    let mut end = name.right();
    if let Some(key) = row.key(options) {
        let font = FontId::proportional(11.5);
        let at = pos2(end + 9.0, left.y);
        let key = painter.text(at, Align2::LEFT_CENTER, key, font, FAINT);
        end = key.right();
    }
    let room = Rect::from_min_max(
        pos2(end + 10.0, place.top()),
        pos2(place.right() - ROW_PADDING, place.bottom()),
    );
    let chosen = match row.kind(options) {
        Kind::Choices(names, chosen) => show_choices(ui, id, room, &names, chosen),
        Kind::Colors(chosen) => show_colors(ui, id, room, chosen),
        Kind::Level(level) => show_level(ui, id, room, level),
        Kind::Toggle(is_on) => {
            draw_toggle(painter, room, is_on);
            response.clicked().then_some(usize::from(!is_on))
        }
        Kind::Action(name) => {
            draw_action(painter, room, name, response.hovered());
            response.clicked().then_some(0)
        }
        Kind::Place { name, can_change } => show_place(ui, id, room, &name, can_change),
        Kind::NoPlace => {
            draw_place(painter, room, text!("settings.no_folder"));
            None
        }
    };
    (chosen, response.clicked() || chosen.is_some())
}

/// 値を右に寄せて置く範囲。
fn right_side(room: Rect, size: Vec2) -> Rect {
    Rect::from_center_size(pos2(room.right() - size.x / 2.0, room.center().y), size)
}

fn show_choices(
    ui: &Ui,
    id: egui::Id,
    room: Rect,
    names: &[String],
    chosen: usize,
) -> Option<usize> {
    const MARGIN: f32 = 3.0;
    let painter = ui.painter();
    let measure = |names: &[String]| -> Vec<f32> {
        let widths = names.iter().map(|name| text_width(painter, name, 13.0));
        widths.collect()
    };
    let sides = 2.0 * names.len() as f32;
    let mut widths = measure(names);
    // 入りきらないときは、番号だけにする。
    let numbers: Vec<_> = (1..=names.len()).map(|number| number.to_string()).collect();
    let least = widths.iter().sum::<f32>() + sides * MIN_CHIP_PADDING + 2.0 * MARGIN;
    let names = if least > room.width() {
        widths = measure(&numbers);
        &numbers
    } else {
        names
    };
    let text: f32 = widths.iter().sum();
    let padding =
        ((room.width() - text - 2.0 * MARGIN) / sides).clamp(MIN_CHIP_PADDING, CHIP_PADDING);
    let size = vec2(
        text + sides * padding + 2.0 * MARGIN,
        CHIP_HEIGHT + 2.0 * MARGIN,
    );
    let trough = right_side(room, size);
    painter.rect_filled(trough, 10.0, TROUGH);
    let mut left = trough.left() + MARGIN;
    let mut clicked = None;
    for (index, (name, width)) in names.iter().zip(widths).enumerate() {
        let corner = pos2(left, trough.top() + MARGIN);
        let chip = Rect::from_min_size(corner, vec2(width + 2.0 * padding, CHIP_HEIGHT));
        left = chip.right();
        let response = ui.interact(chip, id.with(index), Sense::CLICK);
        if response.clicked() && index != chosen {
            clicked = Some(index);
        }
        let ink = if index == chosen {
            painter.rect_filled(chip, 8.0, HIGHLIGHT);
            INK
        } else if response.hovered() {
            TEXT
        } else {
            FAINT
        };
        draw_text(painter, chip.center(), name, 13.0, ink);
    }
    clicked
}

/// 本体の色。丸を押すと、その色にする。
fn show_colors(ui: &Ui, id: egui::Id, room: Rect, chosen: usize) -> Option<usize> {
    let painter = ui.painter();
    let step = (room.width() / COLORS.len() as f32).min(COLOR_STEP);
    let line = right_side(room, vec2(step * COLORS.len() as f32, CHIP_HEIGHT));
    let radius = step * 0.35;
    let mut clicked = None;
    for (index, shell) in COLORS.iter().enumerate() {
        let center = line.left_center() + vec2(step * (index as f32 + 0.5), 0.0);
        let area = Rect::from_center_size(center, vec2(step, line.height()));
        if ui.interact(area, id.with(index), Sense::CLICK).clicked() {
            clicked = Some(index);
        }
        if index == chosen {
            painter.circle_stroke(center, radius + 2.8, Stroke::new(2.0, HIGHLIGHT));
        }
        let color = shell.body.lerp_to_gamma(Color32::BLACK, 0.12);
        painter.circle_filled(center, radius, color);
        let edge = Stroke::new(1.0, Color32::from_white_alpha(40));
        painter.circle_stroke(center, radius, edge);
    }
    clicked
}

/// 音量の目盛り。マウスで押すか、なぞると、そこまでの音量にする。
fn show_level(ui: &Ui, id: egui::Id, room: Rect, level: u8) -> Option<usize> {
    let painter = ui.painter();
    let width = LEVEL_STEP * f32::from(volume::STEPS);
    let line = right_side(room, vec2(width, CHIP_HEIGHT));
    for index in 0..volume::STEPS {
        let left = LEVEL_STEP * (f32::from(index) + 0.5);
        let center = line.left_center() + vec2(left, 0.0);
        let bar = Rect::from_center_size(center, vec2(7.0, 20.0));
        let ink = if index < level {
            TEXT
        } else {
            TEXT.gamma_multiply(0.18)
        };
        painter.rect_filled(bar, 2.0, ink);
    }
    // 左の端より外まで押せるようにして、0 にできるようにする。
    let area = line.with_min_x(line.left() - LEVEL_STEP);
    // キーボードで選べるようにすると、画面のキーが効かなくなる。
    let response = ui.interact(area, id.with("level"), Sense::CLICK | Sense::DRAG);
    if !response.is_pointer_button_down_on() {
        return None;
    }
    let pointer = response.interact_pointer_pos()?;
    let chosen = ((pointer.x - line.left()) / LEVEL_STEP).ceil();
    let chosen = chosen.clamp(0.0, f32::from(volume::STEPS)) as usize;
    (chosen != usize::from(level)).then_some(chosen)
}

fn draw_toggle(painter: &Painter, room: Rect, is_on: bool) {
    let place = right_side(room, TOGGLE);
    let (back, knob) = if is_on {
        (HIGHLIGHT, INK)
    } else {
        (TEXT.gamma_multiply(0.18), TEXT.gamma_multiply(0.75))
    };
    let radius = place.height() / 2.0;
    painter.rect_filled(place, radius, back);
    let side = if is_on {
        place.right() - radius
    } else {
        place.left() + radius
    };
    painter.circle_filled(pos2(side, place.center().y), radius - 3.0, knob);
}

fn draw_action(painter: &Painter, room: Rect, name: &str, is_hovered: bool) {
    let width = text_width(painter, name, 13.0) + 2.0 * CHIP_PADDING;
    let place = right_side(room, vec2(width, CHIP_HEIGHT));
    draw_white_button(painter, place, is_hovered);
    draw_text(painter, place.center(), name, 13.0, INK);
}

/// 場所の名前と、それを開くボタンと、変えるボタン。押されたボタンの番号を返す。
fn show_place(
    ui: &Ui,
    id: egui::Id,
    mut room: Rect,
    name: &str,
    can_change: bool,
) -> Option<usize> {
    let painter = ui.painter();
    let mut clicked = None;
    let change = can_change.then_some((CHANGE, text!("common.change")));
    for (index, text) in change.into_iter().chain([(OPEN, text!("settings.open"))]) {
        let width = text_width(painter, text, 13.0) + 2.0 * CHIP_PADDING;
        let button = right_side(room, vec2(width, CHIP_HEIGHT));
        let response = ui.interact(button, id.with(index), Sense::CLICK);
        let ink = if index == CHANGE {
            draw_white_button(painter, button, response.hovered());
            INK
        } else {
            let light = if response.hovered() { 0.8 } else { 0.4 };
            let edge = Stroke::new(1.3, TEXT.gamma_multiply(light));
            painter.rect_stroke(button, CHIP_HEIGHT / 2.0, edge, StrokeKind::Inside);
            TEXT
        };
        draw_text(painter, button.center(), text, 13.0, ink);
        if response.clicked() {
            clicked = Some(index);
        }
        room.max.x = button.left() - 8.0;
    }
    room.max.x -= 4.0;
    draw_place(painter, room, name);
    clicked
}

fn draw_place(painter: &Painter, room: Rect, name: &str) {
    let width = room.width().max(0.0);
    let right = room.right_center();
    draw_elided(painter, right, name, 13.0, FAINT, width, Align::RIGHT);
}

/// セーブとバックアップが同じディスクにあることの注意を、`area` の上に出す。
fn draw_same_disk(painter: &Painter, area: Rect) {
    const LEFT: f32 = 50.0;
    const PADDING: f32 = 13.0;
    let width = area.width() - LEFT - ROW_PADDING;
    let lines = [
        (text!("settings.same_disk"), 13.5, TEXT),
        (text!("settings.same_disk_note"), 13.0, FAINT),
    ];
    let lines = lines.map(|(text, size, ink)| {
        let font = FontId::proportional(size);
        (painter.layout(text.to_owned(), font, ink, width), ink)
    });
    let height: f32 = lines.iter().map(|(line, _)| line.size().y).sum();
    let size = vec2(area.width(), height + 2.0 * PADDING + 4.0);
    let place = Rect::from_min_size(area.min, size);
    painter.rect_filled(place, CORNER, AMBER.gamma_multiply(0.13));
    draw_warning(painter, place.left_center() + vec2(26.0, 0.0), 9.0);
    let mut corner = place.min + vec2(LEFT, PADDING);
    for (line, ink) in lines {
        let height = line.size().y;
        painter.galley(corner, line, ink);
        corner.y += height + 4.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hints::back_place;
    use crate::screens::screens;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput};

    struct Screen {
        preferences: Preferences,
        context: Context,
        screens: Screens,
        window: Vec2,
        is_playing: bool,
        discs: Option<(usize, usize)>,
        language: Language,
        disc_mark: DiscMark,
        casing: usize,
        is_bare: bool,
        volume: Volume,
        is_controller_shown: bool,
        journal: Journal,
    }

    impl Screen {
        fn new() -> Self {
            let context = Context::default();
            let mut screen = Self {
                preferences: Preferences::new(Section::Screen),
                screens: screens(&context, vec2(240.0, 160.0)),
                context,
                window: crate::SIZE.into(),
                is_playing: true,
                discs: None,
                language: Language::English,
                disc_mark: DiscMark::default(),
                casing: 0,
                is_bare: false,
                volume: Volume::default(),
                is_controller_shown: false,
                journal: Journal::default(),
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
                let options = Options {
                    is_playing: self.is_playing,
                    discs: self.discs,
                    language: &mut self.language,
                    disc_mark: &mut self.disc_mark,
                    casing: &mut self.casing,
                    is_bare: &mut self.is_bare,
                    is_fullscreen: false,
                    volume: &mut self.volume,
                    is_controller_shown: &mut self.is_controller_shown,
                    games: Some("/ゲーム".to_owned()),
                    backups: "/外付け".to_owned(),
                    videos: "/動画".to_owned(),
                    is_same_disk: true,
                    can_choose_folder: true,
                    journal: &self.journal,
                    below: 0.0,
                };
                let screens = &mut self.screens;
                change = self
                    .preferences
                    .show(context, pressed, None, screens, options);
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

        /// 絵の無い項目の、`index` 番目の設定の右の端。
        fn right_of(&self, index: usize) -> Pos2 {
            let main = self.layout().main;
            let y = HEADING_HEIGHT + ROW_STEP * index as f32 + ROW_HEIGHT / 2.0;
            main.right_top() + vec2(-ROW_PADDING - 2.0, y)
        }

        fn open(&mut self, section: Section) {
            self.preferences.open(section);
        }
    }

    #[test]
    fn the_shoulder_buttons_go_around_the_sections() {
        for (is_playing, expected) in [
            (
                true,
                vec![
                    Section::Sound,
                    Section::Controller,
                    Section::Places,
                    Section::Log,
                    Section::Game,
                    Section::General,
                    Section::Screen,
                ],
            ),
            (
                false,
                vec![
                    Section::Sound,
                    Section::Controller,
                    Section::Places,
                    Section::Log,
                    Section::General,
                    Section::Screen,
                ],
            ),
        ] {
            let mut screen = Screen::new();
            screen.is_playing = is_playing;
            for section in &expected {
                screen.press(&[Button::R1]);
                assert_eq!(screen.preferences.section, *section);
            }
            for section in expected.iter().rev().skip(1) {
                screen.press(&[Button::L1]);
                assert_eq!(screen.preferences.section, *section);
            }
        }
    }

    #[test]
    fn sections_can_be_clicked() {
        let mut screen = Screen::new();
        let side = screen.layout().side;
        for (section, place) in section_places(side, SECTIONS.into_iter()) {
            assert_eq!(screen.click(place.center()), None);
            assert_eq!(screen.preferences.section, section);
        }
    }

    #[test]
    fn left_and_right_change_the_selected_row() {
        let mut screen = Screen::new();
        screen.press(&[Button::Right]);
        assert!(screen.is_bare);
        // 端から先へは動かない。
        screen.press(&[Button::Right]);
        assert!(screen.is_bare);
        screen.press(&[Button::Left]);
        assert!(!screen.is_bare);
        // 決めるボタンでは、最後の次は、最初に戻る。
        screen.press(&[Button::East]);
        assert!(screen.is_bare);
        screen.press(&[Button::East]);
        assert!(!screen.is_bare);
        screen.press(&[Button::Down]);
        screen.press(&[Button::Right]);
        assert_eq!(screen.casing, 1);
        screen.press(&[Button::Down]);
        let change = screen.press(&[Button::Right]);
        assert_eq!(change, Some(Change::ToggleFullscreen));
        // ウィンドウのまま、もう一度左を押しても、何もしない。
        assert_eq!(screen.press(&[Button::Left]), None);
    }

    #[test]
    fn the_language_can_be_changed() {
        let mut screen = Screen::new();
        screen.open(Section::General);
        screen.press(&[Button::Right]);
        assert_eq!(screen.language, Language::Japanese);
        screen.press(&[Button::Left]);
        assert_eq!(screen.language, Language::English);
    }

    #[test]
    fn lowering_the_volume_keeps_it_muted() {
        let mut screen = Screen::new();
        screen.open(Section::Sound);
        let level = screen.volume.shown_level();
        screen.press(&[Button::Right]);
        assert_eq!(screen.volume.shown_level(), level + 1);
        screen.press(&[Button::Left]);
        screen.press(&[Button::Down]);
        screen.press(&[Button::East]);
        assert!(screen.volume.is_muted());
        screen.press(&[Button::Up]);
        screen.press(&[Button::Left]);
        assert!(screen.volume.is_muted());
        screen.press(&[Button::Right]);
        assert_eq!(screen.volume.shown_level(), level + 1);
    }

    #[test]
    fn the_volume_can_be_set_with_the_mouse() {
        let mut screen = Screen::new();
        screen.open(Section::Sound);
        let right = screen.right_of(0) + vec2(2.0, 0.0);
        let left = right - vec2(LEVEL_STEP * f32::from(volume::STEPS), 0.0);
        for level in [3, 9, 1] {
            screen.click(left + vec2(LEVEL_STEP * (f32::from(level) - 0.5), 0.0));
            assert_eq!(screen.volume.shown_level(), level);
        }
        screen.click(left - vec2(5.0, 0.0));
        assert_eq!(screen.volume.shown_level(), 0);
        assert!(!screen.context.wants_keyboard_input());
    }

    #[test]
    fn rows_can_be_clicked() {
        let mut screen = Screen::new();
        screen.open(Section::Controller);
        assert_eq!(screen.click(screen.right_of(0)), Some(Change::Assign));
        assert_eq!(screen.click(screen.right_of(1)), None);
        assert!(screen.is_controller_shown);
        assert_eq!(screen.preferences.selected, 1);
    }

    #[test]
    fn the_places_are_changed_only_on_the_shelf() {
        for (is_playing, expected) in [
            (
                true,
                [Change::OpenGames, Change::OpenBackups, Change::OpenVideos],
            ),
            (
                false,
                [
                    Change::ChooseGames,
                    Change::ChooseBackups,
                    Change::ChooseVideos,
                ],
            ),
        ] {
            let count = if movie::IS_AVAILABLE { 3 } else { 2 };
            let mut screen = Screen::new();
            screen.is_playing = is_playing;
            screen.open(Section::Places);
            for (index, expected) in expected.into_iter().take(count).enumerate() {
                assert_eq!(screen.click(screen.right_of(index)), Some(expected));
                assert_eq!(screen.press(&[Button::East]), Some(expected));
            }
        }
    }

    #[test]
    fn the_places_can_be_opened() {
        let mut screen = Screen::new();
        screen.is_playing = false;
        screen.open(Section::Places);
        assert_eq!(screen.press(&[Button::West]), Some(Change::OpenGames));
        screen.press(&[Button::Down]);
        assert_eq!(screen.press(&[Button::West]), Some(Change::OpenBackups));
        // ほかの項目では、何も起きない。
        screen.open(Section::Sound);
        assert_eq!(screen.press(&[Button::West]), None);
    }

    #[test]
    fn the_mark_of_sets_can_be_changed() {
        let mut screen = Screen::new();
        screen.open(Section::General);
        screen.press(&[Button::Down]);
        for expected in [DiscMark::Picture, DiscMark::Count, DiscMark::Count] {
            screen.press(&[Button::Right]);
            assert_eq!(screen.disc_mark, expected);
        }
        screen.press(&[Button::East]);
        assert_eq!(screen.disc_mark, DiscMark::Both);
        assert_eq!(screen.language, Language::English);
    }

    #[test]
    fn a_disc_of_the_game_can_be_inserted() {
        let mut screen = Screen::new();
        screen.open(Section::Game);
        assert_eq!(screen.press(&[Button::East]), Some(Change::Trim));
        screen.press(&[Button::Down]);
        assert_eq!(screen.preferences.selected, 0);
        screen.discs = Some((3, 1));
        screen.press(&[Button::Down]);
        let change = screen.press(&[Button::Right]);
        assert_eq!(change, Some(Change::InsertDisc(2)));
        let change = screen.press(&[Button::Left]);
        assert_eq!(change, Some(Change::InsertDisc(0)));
    }

    #[test]
    fn it_is_closed_with_a_button_or_escape() {
        let mut screen = Screen::new();
        let footer = screen.layout().footer;
        let change = screen.click(back_place(footer, 20.0).center());
        assert_eq!(change, Some(Change::Close));
        assert_eq!(screen.press(&[Button::South]), Some(Change::Close));
        let escape = Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(screen.update(&[], vec![escape]), Some(Change::Close));
    }

    /// どの大きさのウィンドウでも、設定が、下の案内や右の端にかからない。
    #[test]
    fn everything_fits_in_small_windows() {
        for window in [crate::MIN_SIZE, crate::SIZE, [1440.0, 900.0]] {
            let area = Rect::from_min_size(Pos2::ZERO, window.into());
            let layout = Layout::new(area);
            let rows = HEADING_HEIGHT + 3.0 * ROW_STEP;
            assert!(
                layout.main.top() + rows <= layout.footer.top(),
                "{window:?}"
            );
            let sections = section_places(layout.side, SECTIONS.into_iter());
            for (_, place) in sections {
                assert!(layout.side.contains_rect(place), "{window:?}");
            }
        }
    }
}
