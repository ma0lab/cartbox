//! カセットの棚。フォルダの中のゲームを、最後に遊んだ順の一覧にする。

use std::cmp::Reverse;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use cartbox_core_api::{Button, Buttons, CartridgeShape, Frame, SystemInfo};
use cartbox_library::{GamePlace, Places, find_games, name_order};
use cartbox_text::{get, text};
use eframe::egui::emath::{GuiRounding, TSTransform, ease_in_ease_out};
use eframe::egui::epaint::RectShape;
use eframe::egui::{
    self, Align, Align2, Color32, ColorImage, CornerRadius, FontId, Painter, Pos2, Rect, Sense,
    Shadow, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2,
};

use crate::browse::{self, Browse, Grid, Item, MARGIN, View};
use crate::colors::{FAINT, FLOOR, INK, PANEL, TEXT};
use crate::console::{self, Console};
use crate::controls::{is_decided, is_newly_pressed, is_shortcut};
use crate::customize::{Change, Customize, Discs};
use crate::details::{self, About, Details};
use crate::disc_mark::DiscMark;
use crate::disc_picker::{self, DiscPicker};
use crate::icons::Icon;
use crate::journal::Journal;
use crate::looks::{COLORS, Look, Looks, Shell};
use crate::marquee::{Marquee, Phase};
use crate::movie;
use crate::page::{self, Viewer};
use crate::playtime::{self, Playtimes};
use crate::records::Records;
use crate::scenery::{draw_backdrop, draw_wall, enlarged, gradient};
use crate::sets::{self, GameFiles, SetRecords};
use crate::slides::Slides;
use crate::slot::{Slot, Step};
use crate::tool::{Added, Event, Listed, Listing, Tool};
use crate::trim::Trim;
use crate::widgets::{
    SMOOTH, WHOLE, draw_elided, draw_text, draw_white_button, elided, emblem, text_width,
};
use crate::{board, covers, disc, labels, picker, scenery, shell, systems};

/// カセットの1ミリを、何ポイントで描くか。
pub const SCALE: f32 = 2.5;
/// 選んでいるゲームを大きく出す所の高さと、その中の画面の上下の余白。
const FEATURED_HEIGHT: f32 = 176.0;
const FEATURED_MARGIN: f32 = 24.0;
/// 上に大きく出すものを、棚を動かしても残すために要る、棚の高さ。これより低ければ、棚と一緒に動かす。
const FIXED_ROOM: f32 = 200.0;
/// 大きく出す画面の、縦に対する横の長さ。これを超える絵は、端を切る。
const FEATURED_RATIOS: std::ops::RangeInclusive<f32> = 1.0..=1.6;
const PLAY_SIZE: Vec2 = vec2(132.0, 38.0);
/// 1つも出ないときの文字を置く所の高さ。
const REASON_HEIGHT: f32 = 160.0;
/// 棚に立てる絵の大きさの上限と、選んだときに浮き上がる高さ。
const CARD_ICON_SIZE: Vec2 = vec2(106.0, 82.0);
const CARD_LIFT: f32 = 8.0;
/// マウスを乗せたカセットの名前を出す札の、高さと、文字の左右の余白。
const NAME_HEIGHT: f32 = 24.0;
const NAME_PADDING: f32 = 11.0;

/// 差さっているカセットの、口から出ている高さ。
pub const SHOWN: f32 = 48.0;
/// 本体の右側に出す、ボタンの数の上限。
pub const CONSOLE_BUTTONS: usize = 2 + movie::IS_AVAILABLE as usize;
/// 抜き差しするカセットの下の端と、口とのすき間。
const ABOVE: f32 = 12.0;
/// 置き場を読めなかったときに、読み直すまでの時間。
const RETRY: Duration = Duration::from_secs(2);
/// ゲームから戻って、明るくなりきるまでの時間。
const APPEAR: Duration = Duration::from_millis(430);

const LABEL_BAND: Color32 = Color32::from_rgb(0xC4, 0xC5, 0xCA);

/// 次に出すときの、一覧の動かし方。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Reveal {
    #[default]
    Stay,
    /// 選んだカセットが見えるところまで、横にだけ動かす。
    Sideways,
    /// 一番上へ戻し、横は、選んだカセットに合わせる。
    Top,
    /// 選んだカセットが見えるところまで、縦にも横にも動かす。
    Selected,
}

/// 棚で選ばれたこと。
#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    Open(PathBuf),
    ChooseFolder,
    /// ゲームを入れてもらうために、置き場を OS の画面で開く。
    OpenFolder,
    /// 棚のフォルダにゲームが増えたので、並べ直して、それを選ぶ。
    Added(Added),
    /// 見た目を変えているカセットの、ラベルに貼る画像を選ぶ。
    ChoosePicture,
    /// 遊んだものを動画にする画面を開く。
    Videos,
    /// 設定の画面を開く。
    Settings,
    /// 失敗を知らせる。
    Report(String),
}

pub struct Cartridge {
    files: GameFiles,
    /// 自分で名前を付けていないときの名前。タイトルか、ファイルの名前。
    default_name: String,
    look: Look,
    system: &'static SystemInfo,
    played_at: Option<SystemTime>,
    /// 遊んだ秒数。
    playtime: u64,
    is_favorite: bool,
    /// ラベルに、自分で選んだ画像を貼っている。
    has_cover: bool,
    /// 最後に遊んだときの画面の画像。
    screen: Option<PathBuf>,
    /// ラベルの絵と、そのうち出す範囲。
    label: Picture<(TextureHandle, Rect)>,
    /// 選んでいるときに大きく出す、最後に遊んだときの画面と、それをぼかしたもの。
    last_screen: Picture<[TextureHandle; 2]>,
}

/// カセットの画像。画面に出るときに読み込む。
enum Picture<T> {
    Waiting,
    Ready(T),
    None,
}

#[derive(Default)]
pub struct Shelf {
    folder: Option<PathBuf>,
    /// 置き場を読めなかった時刻。読めていれば `None`。
    failed_at: Option<Instant>,
    /// 最後に遊んだものから順に並べたもの。まだ遊んでいないものは、機種ごとに後ろへ並べる。
    cartridges: Vec<Cartridge>,
    looks: Looks,
    playtimes: Playtimes,
    /// お気に入りに入れているか。
    favorites: Records<bool>,
    /// ディスクの組。
    sets: SetRecords,
    /// 並べ方。
    browse: Browse,
    /// 前に出したカセットの番号。変わったら、選んでいるものが見えるようにする。
    shown: Vec<usize>,
    /// 詳しいことを出しているカセット。
    details: Option<Details>,
    /// 最後に遊んだときの画面の置き場。
    labels: Option<PathBuf>,
    /// 自分で選んだラベルの画像の置き場。
    covers: Option<PathBuf>,
    /// セーブの置き場。
    places: Option<Places>,
    /// 置き場が、このアプリのデータの中か。
    is_inside: bool,
    /// 選んでいるカセットの番号。
    selected: usize,
    reveal: Reveal,
    /// 横に続く棚の位置。
    slides: Slides,
    /// 選んでいるカセットの名前の流れ方。
    marquee: Marquee,
    /// 外のツール。
    tool: Tool,
    /// 棚の代わりに、ツールの画面を出している。
    is_tool_open: bool,
    viewer: Viewer,
    /// 足したばかりのゲーム。
    added: Option<Added>,
    slot: Slot,
    /// 組の、差すディスクを選ぶ画面。
    picking: Option<DiscPicker>,
    /// 選ぶ画面から差すときの、ディスクが出る場所。
    launch: Option<Rect>,
    /// 組のディスクに添える印。
    disc_mark: DiscMark,
    /// ゲームから戻って、明るくなり始めた時刻。
    appeared_at: Option<Instant>,
    customizing: Option<Customize>,
}

impl Shelf {
    /// カセットの見た目・遊んだ時間・ラベルなどを、`data` のフォルダから読む。
    pub fn new(data: &Path) -> Self {
        Self {
            looks: Looks::load(data.join("cartridges.json")),
            playtimes: Playtimes::load(data.join("playtimes.json")),
            favorites: Records::load(data.join("favorites.json")),
            sets: SetRecords::load(data.join("discs.json")),
            labels: Some(data.join("labels")),
            covers: Some(data.join("covers")),
            ..Self::default()
        }
    }

    /// 覚えておく並べ方。
    pub fn view(&self) -> &View {
        &self.browse.view
    }

    /// `is_inside` は、ゲームの置き場が、このアプリのデータの中か。
    pub fn set_places(&mut self, places: Option<Places>, is_inside: bool) {
        self.places = places;
        self.is_inside = is_inside;
    }

    /// 置き場にゲームが1つも無いか。
    pub fn is_empty(&self) -> bool {
        self.folder.is_some() && self.failed_at.is_none() && self.cartridges.is_empty()
    }

    pub fn set_view(&mut self, view: View) {
        self.browse.view = view;
    }

    pub fn set_disc_mark(&mut self, mark: DiscMark) {
        self.disc_mark = mark;
    }

    /// 棚に出すカセットの番号を、出す順に返す。
    fn arranged(&self) -> Vec<usize> {
        self.browse.arrange(&items(&self.cartridges))
    }

    /// `folder` のゲームを並べ直す。選んでいたカセットは、残っていれば選んだままにする。
    /// ツールの画面は、続けて足せるように、開いたままにする。
    pub fn load(&mut self, folder: &Path) -> Result<(), String> {
        self.folder = Some(folder.to_owned());
        self.failed_at = Some(Instant::now());
        self.slot = Slot::default();
        self.customizing = None;
        self.close_popups();
        let selected = self.cartridges.get(self.selected);
        let selected = selected.map(|cartridge| cartridge.path().to_owned());
        self.cartridges.clear();
        self.selected = 0;
        let games = find_games(folder, |path| systems::info(path).is_some())
            .map_err(|error| text!("shelf.unreadable", error = error))?;
        self.failed_at = None;
        for system in systems::all() {
            let games = games
                .iter()
                .filter(|path| systems::info(path).is_some_and(|other| other.id == system.id));
            let games: Vec<_> = self
                .grouped(system, games.cloned().collect())
                .into_iter()
                .map(|files| self.cartridge(files, system))
                .collect();
            self.cartridges.extend(games);
        }
        self.sort();
        self.slot = Slot::new(self.has_recent().then_some(0));
        let selected = selected.and_then(|path| self.position(&path));
        self.selected = selected.unwrap_or(0);
        self.reveal = Reveal::Top;
        self.share_games();
        Ok(())
    }

    /// 足したばかりのゲームを選ぶ。棚に無ければ `false`。
    pub fn select(&mut self, added: &Added) -> bool {
        let Some(index) = self.position(&added.game) else {
            return false;
        };
        self.selected = index;
        self.reveal = Reveal::Selected;
        self.added = Some(added.clone());
        if !self.arranged().contains(&index) {
            self.browse.show_all();
        }
        true
    }

    /// `folder` にある、外のツールをつなぐ。
    pub fn connect_tool(&mut self, folder: &Path, journal: Journal) {
        self.tool.connect(folder, journal);
    }

    /// ツールを切り離す。
    pub fn disconnect_tool(&mut self) {
        self.tool = Tool::default();
    }

    #[cfg(test)]
    pub fn connect_fake_tool(&mut self) -> crate::tool::tests::FakeTool {
        crate::tool::tests::FakeTool::connect(&mut self.tool)
    }

    /// ツールの画面を出せるか。
    fn can_open_tool(&self) -> bool {
        self.folder.is_some() && self.failed_at.is_none() && self.tool.name().is_some()
    }

    fn set_tool_open(&mut self, is_open: bool) {
        self.is_tool_open = is_open;
        self.tool.set_shown(is_open);
    }

    /// 棚にあるものを、ツールに知らせる。
    fn share_games(&mut self) {
        let folder = self.folder.as_deref().and_then(Path::to_str);
        let folder = folder.map(str::to_owned);
        let games = self.cartridges.iter().flat_map(|cartridge| {
            let system = cartridge.system.id;
            let names = cartridge.files.iter().map(sets::stem);
            names.map(move |name| Listed { system, name })
        });
        let games = games.collect();
        self.tool.share(Listing { folder, games });
    }

    /// ツールの画面の、入口のボタンを、右から `index` 番目に出す。
    fn show_tool_button(&mut self, ui: &Ui, console: &Console, index: usize) {
        let Some(name) = self.tool.name().filter(|_| self.can_open_tool()) else {
            return;
        };
        let is_clicked = console.show_button(ui, index, Icon::Add, name, self.slot.is_on());
        if self.tool.has_news() {
            page::draw_badge(ui.painter(), console.button(index));
        }
        if is_clicked && !self.slot.is_busy() {
            self.set_tool_open(true);
        }
    }

    /// ツールの画面を出し、したことをツールに知らせる。閉じても、ツールは動き続ける。
    fn show_tool(&mut self, context: &egui::Context, pressed: Buttons) {
        let mut is_back =
            is_newly_pressed(context, egui::Key::Escape) || pressed.is_pressed(Button::South);
        show_console(context, |ui, console| {
            console.draw(ui, None);
            console.show_power(ui, false, false);
            let name = if self.tool.can_go_back() {
                text!("tool.back")
            } else {
                text!("menu.shelf")
            };
            is_back |= console.show_button(ui, 0, Icon::Back, name, false);
        });
        let change = egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(context, |ui| {
                draw_wall(ui.painter(), ui.max_rect());
                let page = self.tool.page()?;
                let draw = |painter: &egui::Painter, area, system, name: &str| {
                    Cartridge::sample(system, name).draw(painter, area);
                };
                let id = self.viewer.show(ui, page, pressed, draw)?;
                Some(id.to_owned())
            });
        if let Some(id) = change.inner {
            self.tool.press(&id);
        }
        if is_back && !self.tool.go_back() {
            self.set_tool_open(false);
        }
    }

    /// 置き場を読めないままか。
    pub fn is_disconnected(&self) -> bool {
        self.failed_at.is_some()
    }

    /// 置き場を読めないまま、読み直す時期が来たか。
    pub fn needs_retry(&self) -> bool {
        self.failed_at.is_some_and(|at| at.elapsed() >= RETRY)
    }

    /// 遊んだ `game` のカセットだけを、新しいラベルと日付で作り直す。
    pub fn refresh(&mut self, game: &Path) {
        // 差し込む途中で、ほかのゲームをドラッグして開くと、残っている。
        self.slot.cancel();
        self.customizing = None;
        self.close_popups();
        self.set_tool_open(false);
        // いま遊んだものは先頭に来るので、それを選ぶ。棚に無いゲームなら、何も変わらない。
        if let Some(index) = self.position(game) {
            let Cartridge { files, system, .. } = &self.cartridges[index];
            self.cartridges[index] = self.cartridge(files.clone(), system);
            self.sort();
            self.selected = self.position(game).unwrap_or(0);
            self.slot = Slot::new(Some(self.selected));
            self.reveal = Reveal::Top;
        }
    }

    /// まだ遊んでいないものは、機種とファイルの名前の順にする。
    fn sort(&mut self) {
        self.cartridges.sort_by_cached_key(|cartridge| {
            let system = systems::all().position(|system| system.id == cartridge.system.id);
            let order = name_order(cartridge.path());
            (Reverse(cartridge.played_at), system, order)
        });
    }

    /// 棚に出している `game` の名前。棚に無ければ、ファイルの名前。
    pub fn name(&self, game: &Path) -> String {
        let cartridge = self.position(game).map(|index| &self.cartridges[index]);
        cartridge.map_or_else(|| sets::stem(game), |cartridge| cartridge.name().to_owned())
    }

    /// 棚に出している名前と、ゲームのファイル。
    pub fn all_files(&self) -> impl Iterator<Item = (&str, &GameFiles)> {
        let cartridges = self.cartridges.iter();
        cartridges.map(|cartridge| (cartridge.name(), &cartridge.files))
    }

    /// `game` のカセットの番号。組の、どのディスクでもよい。
    fn position(&self, game: &Path) -> Option<usize> {
        let mut cartridges = self.cartridges.iter();
        cartridges.position(|cartridge| cartridge.files.position(game).is_some())
    }

    /// ゲームのファイルを、ディスクの組にまとめる。
    fn grouped(&self, system: &SystemInfo, games: Vec<PathBuf>) -> Vec<GameFiles> {
        if system.cartridge_shape != CartridgeShape::Disc {
            return games.into_iter().map(GameFiles::single).collect();
        }
        let title = |disc: &Path| {
            let title = systems::title(disc, &sets::stem(disc));
            title.map(|title| title.to_string())
        };
        sets::group(&games, |disc| self.sets.get(system.id, disc), title)
    }

    /// `game` を始めるときに読むファイル。組の2枚目からのディスクなら、それを入れて始める。
    pub fn files(&self, game: &Path) -> GameFiles {
        let Some(index) = self.position(game) else {
            return GameFiles::single(game.to_owned());
        };
        let mut files = self.cartridges[index].files.clone();
        if let Some(disc) = files.position(game).filter(|disc| *disc > 0) {
            files.insert(disc);
        }
        files
    }

    /// 遊んでいるゲームに入れたディスクを、次に始めるときのために覚える。
    pub fn remember_disc(&mut self, files: &GameFiles) -> io::Result<()> {
        let Some(system) = systems::info(files.first()) else {
            return Ok(());
        };
        if let Some(index) = self.position(files.first()) {
            self.cartridges[index].files = files.clone();
        }
        self.sets.update(system.id, files.first(), |record| {
            record.inserted = files.inserted_later().cloned();
        })
    }

    /// `index` のカセットの、2枚目からのディスクを `others` にする。
    /// 足したディスクは、組にして1つにまとめ、外したディスクは、棚に並べる。
    fn set_discs(&mut self, index: usize, others: Vec<PathBuf>) -> Result<(), String> {
        let Cartridge { files, system, .. } = &self.cartridges[index];
        let (first, system) = (files.first().to_owned(), *system);
        let first = first.as_path();
        self.sets
            .update(system.id, first, |saved| {
                saved.inserted = saved.inserted.take().filter(|disc| others.contains(disc));
                saved.others = Some(others);
            })
            .map_err(|error| text!("shelf.discs_not_saved", error = error))?;
        // 残りのディスクのまとまり方も変わるので、読み直したときと同じようにまとめ直す。
        let (before, rest): (Vec<_>, _) = std::mem::take(&mut self.cartridges)
            .into_iter()
            .partition(|cartridge| cartridge.system.id == system.id);
        self.cartridges = rest;
        let discs = before.iter().flat_map(|cartridge| cartridge.files.iter());
        let mut discs: Vec<_> = discs.map(Path::to_owned).collect();
        discs.sort_by_cached_key(|disc| name_order(disc));
        let mut before: HashMap<_, _> = before
            .into_iter()
            .map(|cartridge| (cartridge.path().to_owned(), cartridge))
            .collect();
        for files in self.grouped(system, discs) {
            // 読み込んだ絵を捨てないよう、変わらないカセットは使い回す。
            let same = before.remove(files.first());
            let same = same.filter(|cartridge| cartridge.files == files);
            let cartridge = same.unwrap_or_else(|| self.cartridge(files, system));
            self.cartridges.push(cartridge);
        }
        self.sort();
        self.selected = self.position(first).unwrap_or(0);
        self.reveal = Reveal::Selected;
        if let Some(customize) = &mut self.customizing {
            customize.cartridge = self.selected;
            let cartridge = &self.cartridges[self.selected];
            // 名前を付けていなければ、組に合わせて変わった名前を出す。
            if cartridge.look.name.is_none() {
                customize.rename(&cartridge.default_name);
            }
        }
        self.slot = Slot::new(self.has_recent().then_some(0));
        Ok(())
    }

    fn cartridge(&self, files: GameFiles, system: &'static SystemInfo) -> Cartridge {
        let game = files.first();
        let labels = self.labels.as_deref();
        let screen = labels.map(|root| labels::path(root, system.id, game));
        let played_at = screen.as_deref().and_then(labels::played_at);
        let cover = self.cover(system.id, game).filter(|cover| cover.exists());
        let file_name = files.name();
        let title = systems::title(game, &file_name);
        Cartridge {
            default_name: title.map_or(file_name, str::to_owned),
            look: self.looks.get(system.id, game),
            system,
            played_at,
            playtime: self.playtimes.get(system.id, game),
            is_favorite: self.favorites.get(system.id, game),
            has_cover: cover.is_some(),
            screen: screen.filter(|_| played_at.is_some()),
            label: Picture::Waiting,
            last_screen: Picture::Waiting,
            files,
        }
    }

    /// ラベルの絵を、まだ読んでいなければ読む。
    fn load_label(&mut self, index: usize, context: &egui::Context) {
        let cartridge = &self.cartridges[index];
        if !matches!(cartridge.label, Picture::Waiting) {
            return;
        }
        self.cartridges[index].label = self.read_label(cartridge, context);
    }

    fn read_label(
        &self,
        cartridge: &Cartridge,
        context: &egui::Context,
    ) -> Picture<(TextureHandle, Rect)> {
        let image = if cartridge.has_cover {
            self.load_cover(cartridge)
        } else {
            cartridge.screen.as_deref().and_then(labels::load)
        };
        let label = image.map(|image| (context.load_texture("label", image, SMOOTH), WHOLE));
        label.map_or(Picture::None, Picture::Ready)
    }

    /// 遊んでいる `game` の、本体に差さっているカセット。棚に無いゲームでも作る。
    pub fn playing(&self, game: &GameFiles, context: &egui::Context) -> Option<Cartridge> {
        let system = systems::info(game.first())?;
        let mut cartridge = self.cartridge(game.clone(), system);
        cartridge.label = self.read_label(&cartridge, context);
        Some(cartridge)
    }

    /// ゲームをやめて棚に戻ったので、暗い所から、だんだん明るく出す。
    pub fn appear(&mut self) {
        self.appeared_at = Some(Instant::now());
    }

    /// 最後に遊んだときの画面を、まだ読んでいなければ読む。
    /// 何も映っていなかったときは、自分で選んだラベルの画像を使う。
    fn load_last_screen(&mut self, index: usize, context: &egui::Context) {
        let cartridge = &self.cartridges[index];
        if !matches!(cartridge.last_screen, Picture::Waiting) {
            return;
        }
        let screen = cartridge.screen.as_deref().and_then(labels::load);
        let image = screen
            .map(|image| (enlarged(&image), TextureOptions::LINEAR))
            .or_else(|| Some((self.load_cover(cartridge)?, SMOOTH)));
        // 選ぶたびに読むので、大きな絵をためない。
        for other in &mut self.cartridges {
            other.last_screen = Picture::Waiting;
        }
        let pictures = image.map(|(image, options)| {
            let blurred = scenery::blurred(&image);
            [
                context.load_texture("last screen", image, options),
                context.load_texture("blurred", blurred, TextureOptions::LINEAR),
            ]
        });
        self.cartridges[index].last_screen = pictures.map_or(Picture::None, Picture::Ready);
    }

    /// 自分で選んだラベルの画像。選んでいなければ `None`。
    fn load_cover(&self, cartridge: &Cartridge) -> Option<ColorImage> {
        let cover = self.cover(cartridge.system.id, cartridge.path());
        labels::load(&cover.filter(|_| cartridge.has_cover)?)
    }

    /// 自分で選んだラベルの画像の場所。
    fn cover(&self, system: &str, game: &Path) -> Option<PathBuf> {
        let root = self.covers.as_deref()?;
        Some(labels::path(root, system, game))
    }

    /// 遊んだ時間に足して、覚えておく。
    pub fn add_playtime(&mut self, game: &Path, seconds: u64) -> io::Result<()> {
        match systems::info(game) {
            Some(system) if seconds > 0 => self
                .playtimes
                .update(system.id, game, |total| *total += seconds),
            _ => Ok(()),
        }
    }

    /// 電源が入っていて、まもなくゲームが始まるか。
    pub fn is_on(&self) -> bool {
        self.slot.is_on()
    }

    /// 見た目を変える画面を出しているか。
    pub fn is_customizing(&self) -> bool {
        self.customizing.is_some()
    }

    fn save_look(&mut self, index: usize) -> Result<(), String> {
        let cartridge = &self.cartridges[index];
        self.looks
            .update(cartridge.system.id, cartridge.path(), |look| {
                look.clone_from(&cartridge.look);
            })
            .map_err(|error| text!("shelf.look_not_saved", error = error))
    }

    /// 見た目を変える画面と、ツールの画面を閉じる。書いている途中の名前も覚える。
    pub fn close_screens(&mut self) -> Result<(), String> {
        self.set_tool_open(false);
        match self.customizing.take() {
            Some(customize) => self.save_look(customize.cartridge),
            None => Ok(()),
        }
    }

    /// 見た目を変えているカセットのラベルに、`picture` の画像を貼る。
    pub fn set_picture(&mut self, picture: &Path) -> Result<(), String> {
        self.change_cover(|cover| covers::store(picture, cover))
    }

    /// `game` のラベルにする範囲を、いまの画面から選び始める。
    pub fn trim(&self, game: &Path, frame: Frame<'_>) -> Result<Trim, String> {
        let system = systems::info(game).ok_or(text!("game.unknown_file"))?;
        let label = shell::label(system.cartridge_shape, system.cartridge_size.into());
        let cartridge = self.cartridge(self.files(game), system);
        Trim::new(frame, label.aspect_ratio(), cartridge)
    }

    /// 選んだ範囲を、`game` のラベルに貼る。
    pub fn set_screen(&self, game: &Path, trim: &Trim) -> Result<(), String> {
        let system = systems::info(game).ok_or(text!("game.unknown_file"))?;
        let cover = self.cover(system.id, game);
        let cover = cover.ok_or(text!("shelf.no_label_folder"))?;
        covers::store_screen(trim.frame(), trim.range(), &cover)
    }

    fn change_cover(
        &mut self,
        change: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        let Some(index) = self
            .customizing
            .as_ref()
            .map(|customize| customize.cartridge)
        else {
            return Ok(());
        };
        let cartridge = &self.cartridges[index];
        let cover = self.cover(cartridge.system.id, cartridge.path());
        let cover = cover.ok_or(text!("shelf.no_label_folder"))?;
        change(&cover)?;
        let cartridge = &mut self.cartridges[index];
        cartridge.has_cover = cover.exists();
        cartridge.label = Picture::Waiting;
        cartridge.last_screen = Picture::Waiting;
        Ok(())
    }

    /// 最後に遊んだカセットがあるか。あれば、先頭にあり、始めから差しておく。
    fn has_recent(&self) -> bool {
        let first = self.cartridges.first();
        first.is_some_and(|cartridge| cartridge.played_at.is_some())
    }

    /// お気に入りに入れるか、外す。
    fn toggle_favorite(&mut self, index: usize) -> Result<(), String> {
        let cartridge = &mut self.cartridges[index];
        let is_favorite = !cartridge.is_favorite;
        self.favorites
            .update(cartridge.system.id, cartridge.path(), |saved| {
                *saved = is_favorite;
            })
            .map_err(|error| text!("shelf.favorite_not_saved", error = error))?;
        self.cartridges[index].is_favorite = is_favorite;
        Ok(())
    }

    /// `index` のカセットを選んで、詳しいことを `corner` に出す。
    fn open_details(&mut self, index: usize, corner: Pos2) {
        if self.slot.is_busy() {
            return;
        }
        self.selected = index;
        self.reveal = self.reveal.max(Reveal::Sideways);
        let cartridge = &self.cartridges[index];
        let game = GamePlace {
            system: cartridge.system.id,
            root: self.folder.as_deref(),
            file: cartridge.path(),
        };
        let places = self.places.as_ref();
        let saved_at = places.and_then(|places| game.saved_at(places, cartridge.system.saves));
        self.details = Some(Details::new(index, corner, saved_at));
    }

    fn show_details(&mut self, context: &egui::Context, pressed: Buttons) -> Option<Request> {
        let details = self.details.as_mut()?;
        let index = details.cartridge;
        let cartridge = &self.cartridges[index];
        let about = About {
            name: cartridge.name(),
            system: &cartridge.kind(),
            played_at: cartridge.played_at,
            playtime: cartridge.playtime,
            is_playable: cartridge.system.is_playable,
            is_favorite: cartridge.is_favorite,
        };
        let change = details.show(context, pressed, &about)?;
        self.details = None;
        match change {
            details::Change::Play => self.start(index),
            details::Change::Favorite => {
                let failure = self.toggle_favorite(index).err();
                self.leave_hidden(index);
                return failure.map(Request::Report);
            }
            details::Change::Customize => self.customize(),
            details::Change::Close => {}
        }
        None
    }

    /// お気に入りから外した `index` のカセットが、一覧から消えるなら、その次を選ぶ。無ければ、前を選ぶ。
    fn leave_hidden(&mut self, index: usize) {
        let before = &self.shown;
        let position = before.iter().position(|shown| *shown == index);
        if let Some(position) = position
            && !self.arranged().contains(&index)
        {
            let next = before.get(position + 1);
            let next = next.or_else(|| before.get(position.checked_sub(1)?));
            self.selected = next.copied().unwrap_or(self.selected);
        }
    }

    /// 一覧に重ねて、メニューを出しているか。
    fn has_popup(&self) -> bool {
        let is_picking = self.picking.as_ref().is_some_and(DiscPicker::is_open);
        self.details.is_some() || self.browse.is_choosing_order() || is_picking
    }

    fn close_popups(&mut self) {
        self.details = None;
        self.picking = None;
        self.browse.close_orders();
    }

    /// 選んでいるカセットの見た目を変える画面を出す。一覧に出ていなければ、何もしない。
    fn customize(&mut self) {
        if !self.slot.is_busy()
            && self.arranged().contains(&self.selected)
            && let Some(cartridge) = self.cartridges.get(self.selected)
        {
            let color = cartridge.system.cartridge_color;
            self.customizing = Some(Customize::new(self.selected, cartridge.name(), color));
        }
    }

    /// 見た目を変える画面を出し、覚える。
    fn show_customize(&mut self, context: &egui::Context, pressed: Buttons) -> Option<Request> {
        let index = self.customizing.as_ref()?.cartridge;
        self.load_label(index, context);
        let customize = self.customizing.as_mut()?;
        let cartridge = &self.cartridges[index];
        let mut look = cartridge.look.clone();
        let spares = spare_discs(&self.cartridges, index);
        let names = spares.iter().map(|spare| self.cartridges[*spare].name());
        let discs = (cartridge.system.cartridge_shape == CartridgeShape::Disc).then(|| Discs {
            count: cartridge.files.count(),
            spares: names.collect(),
        });
        let change = customize.show(
            context,
            pressed,
            &cartridge.default_name,
            discs,
            &mut look,
            |painter, area, look| {
                let place = Rect::from_center_size(area.center(), cartridge.size());
                cartridge.draw_with(painter, place, look);
            },
        );
        if change == Some(Change::Close) {
            self.customizing = None;
        }
        self.cartridges[index].look = look;
        let change = change?;
        let saved = self.save_look(index);
        let mut others = self.cartridges[index].files.others().to_vec();
        let changed = match change {
            Change::RemovePicture | Change::Reset => self.change_cover(covers::remove),
            Change::AddDisc(spare) => {
                others.push(self.cartridges[spares[spare]].path().to_owned());
                self.set_discs(index, others)
            }
            Change::RemoveDisc(disc) => {
                others.remove(disc - 1);
                self.set_discs(index, others)
            }
            Change::Look | Change::PickPicture | Change::Close => Ok(()),
        };
        match saved.and(changed) {
            Err(error) => Some(Request::Report(error)),
            Ok(()) => (change == Change::PickPicture).then_some(Request::ChoosePicture),
        }
    }

    /// 棚を出す。`pressed` は、新しく押されたボタン。
    pub fn show(&mut self, context: &egui::Context, pressed: Buttons) -> Option<Request> {
        if self.customizing.is_some() {
            return self.show_customize(context, pressed);
        }
        let mut request = None;
        if !self.slot.is_busy() {
            request = self.tool.update().map(|event| match event {
                Event::Added(added) => Request::Added(added),
                Event::Report(text) => Request::Report(text),
            });
        }
        if self.is_tool_open && !self.can_open_tool() {
            self.set_tool_open(false);
        }
        if self.is_tool_open {
            self.show_tool(context, pressed);
            return request;
        }
        let (popup_pressed, pressed) = self.share_buttons(context, pressed);
        if !self.slot.is_busy() && !self.cartridges.is_empty() {
            let items = items(&self.cartridges);
            self.browse.move_tab(pressed, &items);
        }
        let shown = self.arranged();
        if !shown.contains(&self.selected) {
            self.selected = shown.first().copied().unwrap_or(self.selected);
        }
        if self.shown != shown {
            self.shown = shown;
            // 読み直して並びが変わったときは、一番上のままにする。
            if self.reveal != Reveal::Top {
                self.reveal = Reveal::Selected;
            }
        }
        if pressed.is_pressed(Button::North) {
            self.customize();
        }
        if self.picking.is_some() {
            // 後ろの一覧を動かさない。
            context.input_mut(|input| input.smooth_scroll_delta = Vec2::ZERO);
        }
        let mut hole = Pos2::ZERO;
        let mut grid = None;
        show_console(context, |ui, console| {
            hole = console.hole();
            let inserted = self.slot.inserted();
            let inserted = inserted.and_then(|index| self.cartridges.get(index));
            let light = inserted.filter(|_| self.slot.is_on());
            console.draw(ui, light.map(Cartridge::light));
            if console.show_power(ui, self.slot.is_ready(), self.slot.is_on()) {
                self.slot.press_power();
            }
            if console.show_button(
                ui,
                0,
                Icon::Settings,
                text!("common.settings"),
                self.slot.is_on(),
            ) {
                // 足し終わったことと失敗は、1回しか届かない。
                request = request.take().or(Some(Request::Settings));
            }
            let mut place = 1;
            if movie::IS_AVAILABLE {
                let name = text!("video.title");
                if console.show_button(ui, place, Icon::Film, name, self.slot.is_on()) {
                    request = request.take().or(Some(Request::Videos));
                }
                place += 1;
            }
            self.show_tool_button(ui, console, place);
        });
        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(context, |ui| {
                draw_wall(ui.painter(), ui.max_rect());
                if self.cartridges.is_empty() {
                    if self.show_guide(ui) {
                        request = request.take().or(Some(if self.can_put_games() {
                            Request::OpenFolder
                        } else {
                            Request::ChooseFolder
                        }));
                    }
                } else {
                    grid = Some(self.show_cartridges(ui, pressed));
                    self.show_discs(ui, popup_pressed);
                }
            });
        self.browse.show_orders(context, popup_pressed);
        let failure = self.show_details(context, popup_pressed);
        self.show_slot(context, hole, grid.as_ref())
            .or(request)
            .or(failure)
    }

    /// 検索のキーを受けてから、押されたボタンを、重ねているメニューと棚のどちらで使うかに分ける。
    fn share_buttons(&mut self, context: &egui::Context, pressed: Buttons) -> (Buttons, Buttons) {
        let none = Buttons::default();
        // Cmd+S のような組み合わせは、棚とメニューの操作にしない。
        let is_shortcut = context.input(|input| is_shortcut(&input.modifiers));
        let pressed = if is_shortcut { none } else { pressed };
        if self.has_popup() {
            return (pressed, none);
        }
        if is_newly_pressed(context, egui::Key::Escape) {
            self.browse.close_search();
        }
        let is_search = |input: &mut egui::InputState| {
            input.consume_key(egui::Modifiers::COMMAND, egui::Key::F)
        };
        if !self.cartridges.is_empty() && context.input_mut(is_search) {
            self.browse.open_search();
        }
        // 文字を打つキーは、棚の操作にしない。
        if self.browse.is_typing(context) {
            return (none, none);
        }
        (none, pressed)
    }

    /// ゲームを入れてもらうだけでよいか。置き場はデータの中にあり、探しにくいので、開くボタンを出す。
    fn can_put_games(&self) -> bool {
        self.is_inside && self.is_empty()
    }

    /// 並べるものが無いときの案内。ボタンが押されたら `true`。
    fn show_guide(&self, ui: &mut Ui) -> bool {
        let text = match (self.folder.is_some(), picker::IS_AVAILABLE) {
            _ if self.failed_at.is_some() => {
                text!("shelf.disconnected")
            }
            (false, true) => text!("shelf.choose"),
            (false, false) => {
                text!("shelf.drag")
            }
            _ if self.can_put_games() => text!("shelf.empty_inside"),
            (true, _) => text!("shelf.empty"),
        };
        let mut is_clicked = false;
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() / 2.0 - 60.0).max(0.0));
            ui.label(egui::RichText::new(text).size(18.0).color(TEXT));
            if picker::IS_AVAILABLE {
                ui.add_space(18.0);
                let name = if self.can_put_games() {
                    text!("settings.open_folder")
                } else {
                    text!("shelf.choose_button")
                };
                let button = button_of(name, 16.0).min_size(vec2(230.0, 44.0));
                is_clicked = ui.add(button).clicked();
            }
        });
        is_clicked
    }

    /// 出しているカセットの場所と、横に続く棚なら、段ごとの機種のID。
    fn grid(&self, corner: Pos2, width: f32) -> (Grid, Vec<&'static str>) {
        let system = |index: &usize| self.cartridges[*index].system.id;
        let shelves: Vec<_> = self.shown.chunk_by(|a, b| system(a) == system(b)).collect();
        // 1つの機種だけなら、下の段まで使って、全部並べる。
        if shelves.len() < 2 {
            return (Grid::cards(corner, width, self.shown.len()), Vec::new());
        }
        let counts: Vec<_> = shelves.iter().map(|shelf| shelf.len()).collect();
        let systems = shelves.iter().map(|shelf| system(&shelf[0])).collect();
        (Grid::shelves(corner, width, &counts), systems)
    }

    /// 選んでいるゲームと一覧を出し、一覧の場所を返す。
    fn show_cartridges(&mut self, ui: &mut Ui, pressed: Buttons) -> Grid {
        const SCROLL: &str = "cartridges";
        if self.reveal == Reveal::Top {
            // 位置だけを戻すと、動いている途中だったときに、その続きが残る。
            let id = ui.make_persistent_id(egui::Id::new(SCROLL));
            egui::scroll_area::State::default().store(ui.ctx(), id);
        }
        let bar_height = {
            let games = items(&self.cartridges);
            let width = ui.available_width();
            self.browse.bar_height(ui.painter(), width, &games)
        };
        let is_fixed = ui.available_height() >= FEATURED_HEIGHT + bar_height + FIXED_ROOM;
        if is_fixed {
            ui.spacing_mut().item_spacing.y = 0.0;
            let size = vec2(ui.available_width(), FEATURED_HEIGHT);
            let (featured, _) = ui.allocate_exact_size(size, Sense::hover());
            self.show_featured(ui, featured);
        }
        let scroll = egui::ScrollArea::vertical()
            .id_salt(SCROLL)
            .auto_shrink(false)
            .show(ui, |ui| {
                let shown = self.shown.clone();
                let width = ui.available_width();
                let featured_height = if is_fixed { 0.0 } else { FEATURED_HEIGHT };
                let list_height = if shown.is_empty() {
                    REASON_HEIGHT
                } else {
                    self.grid(Pos2::ZERO, width).0.height()
                };
                let size = vec2(width, featured_height + bar_height + list_height);
                let (area, _) = ui.allocate_exact_size(size, Sense::hover());
                let (featured, rest) = area.split_top_bottom_at_y(area.top() + featured_height);
                let (bar, list) = rest.split_top_bottom_at_y(rest.top() + bar_height);
                let (mut grid, shelves) = self.grid(list.min, width);
                self.slides.place(&mut grid, &shelves);

                // 見た目を変える画面を出すときに、一緒に押したボタンは使わない。
                let is_usable = self.customizing.is_none();
                let selected = shown.iter().position(|index| *index == self.selected);
                if let Some(selected) = selected.filter(|_| is_usable) {
                    self.use_buttons(pressed, &mut grid, &shown, selected);
                }
                if !is_fixed {
                    self.show_featured(ui, featured);
                }
                let selected = shown.iter().position(|index| *index == self.selected);
                let reveal = std::mem::take(&mut self.reveal);
                let selected = selected.filter(|_| reveal != Reveal::Stay);
                self.slides.advance(ui, &mut grid, &shelves, selected);
                let game = self.cartridges[self.selected].path();
                self.marquee.follow(game, ui.input(|input| input.time));
                if shown.is_empty() {
                    let reason = self.browse.reason();
                    draw_text(ui.painter(), list.center(), reason, 15.0, FAINT);
                }
                if !shown.is_empty() {
                    // ゲームが少なくても、見えている所の下まで、棚を続ける。
                    let seen = ui.clip_rect();
                    for board in grid.boards(seen) {
                        board::draw(ui.painter(), board);
                    }
                }
                let mut named = None;
                for (position, index) in shown.into_iter().enumerate() {
                    let place = grid.place(position);
                    let is_selected = index == self.selected;
                    if is_selected && reveal == Reveal::Selected {
                        // 一番上の段を選んだときは、上に大きく出したものも見えるようにする。
                        // ほかの段は、上に残る帯に隠れないようにする。
                        let top = if place.top() <= list.top() {
                            area.top()
                        } else {
                            place.top() - bar_height
                        };
                        let target = place.with_min_y(top).expand2(vec2(0.0, 8.0));
                        let target = target.intersect(area);
                        // 低いウィンドウで全部は入らないときは、選んだものを見せる。
                        let lowest = target.bottom() - ui.clip_rect().height();
                        let target = target.with_min_y(target.top().max(lowest));
                        ui.scroll_to_rect(target, None);
                    }
                    if !ui.is_rect_visible(place) {
                        continue;
                    }
                    // 本体のボタンと同じ理由で、キーボードでは選べないようにする。
                    let response = ui.interact(place, ui.id().with(index), Sense::CLICK);
                    if is_usable && response.clicked() {
                        self.click(index);
                    }
                    if is_usable && response.secondary_clicked() {
                        let pointer = response.interact_pointer_pos();
                        self.open_details(index, pointer.unwrap_or(place.center()));
                    }
                    self.load_label(index, ui.ctx());
                    self.draw_item(ui.painter(), index, place);
                    // 選んだものの名前は、上に大きく出している。それが隠れることがあれば、ここにも出す。
                    let is_named = if is_selected {
                        !is_fixed
                    } else {
                        response.hovered()
                    };
                    if is_named && (named.is_none() || response.hovered()) {
                        named = Some((index, place));
                    }
                }
                if let Some((index, place)) = named {
                    // 隣のカセットや下の段に隠れないように、最後に出す。
                    draw_name_tag(ui.painter(), self.cartridges[index].name(), place, list);
                }
                self.slides.show_sides(ui, &grid, &shelves);

                // 下まで動かしても、帯は上に残す。一覧より後に出して、押したときに優先させる。
                let top = bar.top().max(ui.clip_rect().top());
                let is_stuck = top > bar.top();
                let bar = bar.translate(vec2(0.0, top - bar.top()));
                if is_stuck {
                    browse::draw_bar_back(ui.painter(), bar);
                }
                let is_usable = is_usable && !self.slot.is_busy();
                let games = items(&self.cartridges);
                self.browse.show_bar(ui, bar, &games, is_usable);
                grid
            });
        scroll.inner
    }

    /// 一覧の `now` 番目を選んでいるときに押されたボタンを使う。`shown` は、並べたカセットの番号。
    fn use_buttons(&mut self, pressed: Buttons, grid: &mut Grid, shown: &[usize], now: usize) {
        if !self.slot.is_busy() {
            let next = grid.next(now, pressed);
            if next != now {
                self.selected = shown[next];
                self.reveal = Reveal::Selected;
            }
        }
        if pressed.is_pressed(Button::West) {
            // 横に隠れていれば、見えるところまで動かすので、動いた先に出す。
            grid.set_shift(grid.line(now), grid.shift_to_show(now));
            let place = grid.place(now);
            self.open_details(shown[now], place.center());
        } else if is_decided(pressed) {
            self.choose(self.selected);
        }
    }

    /// `index` のカセットを差す。もう差さっていれば、電源を入れる。
    /// 組なら、差すディスクを選ぶ画面を出す。
    fn choose(&mut self, index: usize) {
        let cartridge = self.cartridges.get(index);
        let Some(cartridge) = cartridge.filter(|cartridge| cartridge.system.is_playable) else {
            return;
        };
        if cartridge.files.count() > 1 && !self.slot.is_busy() {
            let disc = cartridge.files.inserted();
            let inserted = (self.slot.inserted() == Some(index)).then_some(disc);
            self.picking = Some(DiscPicker::new(index, disc, inserted));
        } else {
            self.slot.choose(index);
        }
    }

    /// `index` を始める。差さっていなければ、前に遊んだときのディスクに戻してから差す。
    fn start(&mut self, index: usize) {
        // 動いている途中なら、いま差しているディスクのまま始める。
        if !self.slot.is_busy() && self.slot.inserted() != Some(index) {
            let Cartridge { files, system, .. } = &mut self.cartridges[index];
            let saved = self.sets.get(system.id, files.first()).inserted;
            let disc = saved.and_then(|disc| files.position(&disc));
            files.insert(disc.unwrap_or(0));
        }
        self.slot.start(index);
    }

    /// 差すディスクを選ぶ画面を、一覧に重ねて出す。
    fn show_discs(&mut self, ui: &Ui, pressed: Buttons) {
        let Some(picker) = &mut self.picking else {
            return;
        };
        let index = picker.cartridge;
        // 選んだものが口へ動き始めたか、選ぶ前に電源を入れたら、消す。
        if self.slot.is_busy() && !(picker.is_chosen() && self.slot.is_leaving()) {
            picker.close();
        }
        if picker.is_gone() {
            self.picking = None;
            return;
        }
        self.load_label(index, ui.ctx());
        let (Some(picker), cartridge) = (&mut self.picking, &self.cartridges[index]) else {
            return;
        };
        let change = picker.show(
            ui,
            pressed,
            cartridge.name(),
            (cartridge.files.count(), cartridge.size().x),
            |painter, place, is_selected| {
                if is_selected {
                    draw_glow(painter, place, cartridge.system.cartridge_shape);
                }
                cartridge.draw(painter, place);
            },
        );
        match change {
            Some(disc_picker::Change::Insert(disc, _)) if picker.inserted == Some(disc) => {
                self.slot.choose(index);
            }
            Some(disc_picker::Change::Insert(disc, place)) => {
                picker.choose(disc);
                self.launch = Some(place);
                self.cartridges[index].files.insert(disc);
                self.slot.replace(index);
            }
            Some(disc_picker::Change::Close) => picker.close(),
            None => {}
        }
    }

    /// 棚のカセットをクリックしたときのこと。
    fn click(&mut self, index: usize) {
        if !self.slot.is_busy() {
            let was_selected = std::mem::replace(&mut self.selected, index) == index;
            // 棚の端で切れているものを押したら、全体を見せる。
            if !was_selected {
                self.reveal = Reveal::Selected;
            }
            // もう差さっているものを選んだだけで、始めてしまわないようにする。組は、選ぶ画面が出るだけ。
            let is_set = self.cartridges[index].files.count() > 1;
            if self.slot.inserted() == Some(index) && !was_selected && !is_set {
                return;
            }
        }
        self.choose(index);
    }

    /// 棚の1つのゲーム。`place` は、棚の1つ分の場所。
    fn draw_item(&self, painter: &egui::Painter, index: usize, place: Rect) {
        let cartridge = &self.cartridges[index];
        let is_selected = index == self.selected;
        // 差しているカセットは、棚には無い。
        let is_away = self.slot.away() == Some(index);
        let shape = cartridge.system.cartridge_shape;
        let icon = icon_place(place, cartridge.size(), is_selected && !is_away);
        if is_away {
            draw_gap(painter, icon, shape, is_selected);
        } else {
            let floor = pos2(icon.center().x, place.bottom() - board::FLOOR);
            board::draw_shadow(painter, floor, icon.width());
            if is_selected {
                draw_glow(painter, icon, shape);
            }
            cartridge.draw(painter, icon);
        }
        let count = cartridge.files.count();
        if count > 1 {
            self.disc_mark.draw(painter, icon, count);
        }
    }

    /// 足したばかりのカセットに添える文字。
    fn note(&self, cartridge: &Cartridge) -> Option<&str> {
        let added = self.added.as_ref()?;
        let is_new = cartridge.played_at.is_none();
        let is_new = is_new && cartridge.files.position(&added.game).is_some();
        is_new.then_some(added.note.as_str())
    }

    /// 選んでいるゲームの名前を、上下のまん中を `at` に合わせて出す。入りきらなければ、流して見せる。
    fn draw_name(
        &self,
        painter: &egui::Painter,
        at: Pos2,
        name: &str,
        width: f32,
        (size, color): (f32, Color32),
    ) {
        let font = FontId::proportional(size);
        let short = elided(
            painter,
            name.to_owned(),
            font.clone(),
            color,
            width,
            1,
            Align::LEFT,
        );
        let place = Rect::from_min_size(pos2(at.x, at.y - short.size().y / 2.0), short.size());
        if short.elided {
            let full = painter.layout_no_wrap(name.to_owned(), font, color);
            let hidden = full.size().x - place.width();
            let phase = self
                .marquee
                .phase(hidden, painter.ctx().input(|input| input.time));
            if phase != Phase::Done {
                painter.ctx().request_repaint();
            }
            if let Phase::Moving(shift) = phase {
                let clip = painter.clip_rect().intersect(place);
                let painter = painter.with_clip_rect(clip);
                painter.galley(place.min - vec2(shift, 0.0), full, color);
                return;
            }
        }
        painter.galley(place.min, short, color);
    }

    /// 選んでいるゲームを、最後に遊んだ画面と一緒に、大きく出す。ボタンか画面を押すと、始める。
    fn show_featured(&mut self, ui: &Ui, area: Rect) {
        self.load_last_screen(self.selected, ui.ctx());
        // 前のゲームの名前が流れていた続きから、流し始めないようにする。
        let game = self.cartridges[self.selected].path();
        self.marquee.follow(game, ui.input(|input| input.time));
        let cartridge = &self.cartridges[self.selected];
        let is_playable = cartridge.system.is_playable;
        let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        let picture = self.draw_featured_picture(&painter, area);

        let left = picture.right() + 30.0;
        let right = area.right() - MARGIN;
        let middle = area.center().y;
        let look = (26.0, TEXT);
        let at = pos2(left, middle - 47.0);
        self.draw_name(&painter, at, cartridge.name(), right - left, look);
        let mut kind = cartridge.kind();
        if let Some(note) = self.note(cartridge) {
            kind = format!("{kind}  {note}");
        }
        let at = pos2(left, middle - 17.0);
        draw_elided(&painter, at, &kind, 13.0, FAINT, right - left, Align::LEFT);

        let mut left = left;
        let mut is_clicked = false;
        if is_playable {
            let button = Rect::from_min_size(pos2(left, middle + 12.0), PLAY_SIZE);
            // 本体のボタンと同じ理由で、キーボードでは選べないようにする。
            let response = ui.interact(button, ui.id().with("play"), Sense::CLICK);
            draw_white_button(&painter, button, response.hovered());
            let text = if cartridge.played_at.is_some() {
                text!("shelf.continue")
            } else {
                text!("shelf.start")
            };
            let width = text_width(&painter, text, 14.0);
            let start = button.center() - vec2((width + 21.0) / 2.0, 0.0);
            Icon::Play.draw(&painter, start + vec2(7.0, 0.0), 7.0, INK);
            let font = FontId::proportional(14.0);
            let at = start + vec2(21.0, 0.0);
            painter.text(at, Align2::LEFT_CENTER, text, font, INK);
            let picture = ui.interact(picture, ui.id().with("last screen"), Sense::CLICK);
            is_clicked = response.clicked() || picture.clicked();
            left = button.right() + 28.0;
        }
        self.draw_records(&painter, pos2(left, middle), right);
        // 見た目を変える画面を出している間は、使わない。
        if is_clicked && self.customizing.is_none() {
            if !self.slot.is_busy() {
                self.reveal = self.reveal.max(Reveal::Sideways);
            }
            self.start(self.selected);
        }
    }

    /// 選んでいるゲームの、最後に遊んだ画面を出し、その場所を返す。無ければ、カセットを出す。
    fn draw_featured_picture(&self, painter: &Painter, area: Rect) -> Rect {
        let cartridge = &self.cartridges[self.selected];
        let pictures = match &cartridge.last_screen {
            Picture::Ready(pictures) => Some(pictures),
            Picture::Waiting | Picture::None => None,
        };
        let backdrop = pictures.map(|[_, blurred]| {
            let part = cropped(blurred.size_vec2(), area.size());
            (blurred, part)
        });
        draw_backdrop(painter, area, backdrop);

        let size = pictures.map_or(cartridge.size(), |[picture, _]| picture.size_vec2());
        let ratio = size.x / size.y;
        let ratio = ratio.clamp(*FEATURED_RATIOS.start(), *FEATURED_RATIOS.end());
        let height = area.height() - 2.0 * FEATURED_MARGIN;
        let corner = area.min + vec2(MARGIN, FEATURED_MARGIN);
        let place = Rect::from_min_size(corner, vec2(height * ratio, height));
        let Some([picture, _]) = pictures else {
            let scaling = (place.size() / cartridge.size()).min_elem();
            let icon = Rect::from_center_size(place.center(), cartridge.size() * scaling);
            cartridge.draw(painter, icon);
            return place;
        };
        let radius = CornerRadius::same(12);
        let shadow = Shadow {
            offset: [0, 8],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(170),
        };
        painter.add(shadow.as_shape(place, radius));
        let part = cropped(picture.size_vec2(), place.size());
        let shape = RectShape::filled(place, radius, Color32::WHITE);
        painter.add(shape.with_texture(picture.id(), part));
        place
    }

    /// 選んでいるゲームの、遊んだ時間と日を、`at` から右へ並べる。`right` までに入らないものは出さない。
    fn draw_records(&self, painter: &Painter, at: Pos2, right: f32) {
        let cartridge = &self.cartridges[self.selected];
        let time = playtime::total_in_words(cartridge.playtime);
        let time = time.unwrap_or(text!("details.no_playtime").to_owned());
        let day = cartridge.played_at.map(playtime::moment_in_words);
        let day = day.unwrap_or(text!("details.not_yet").to_owned());
        let mut left = at.x;
        for (name, value) in [
            (text!("details.playtime"), time),
            (text!("details.played_at"), day),
        ] {
            let width = text_width(painter, name, 11.5).max(text_width(painter, &value, 15.0));
            // 狭いウィンドウでは、途中で切れるより、出さない方がよい。
            if left + width > right {
                break;
            }
            let write = |y: f32, text: &str, size, color| {
                let at = pos2(left, at.y + y);
                painter.text(
                    at,
                    Align2::LEFT_CENTER,
                    text,
                    FontId::proportional(size),
                    color,
                );
            };
            write(20.0, name, 11.5, FAINT);
            write(41.0, &value, 15.0, TEXT);
            left += width + 30.0;
        }
    }

    /// 口へ動くカセットが出て、口から戻るカセットが帰る場所。
    fn home(&self, index: usize, grid: Option<&Grid>, screen: Rect) -> Rect {
        let cartridge = &self.cartridges[index];
        let position = self.shown.iter().position(|shown| *shown == index);
        let place = grid.zip(position).map(|(grid, position)| {
            let is_selected = index == self.selected;
            icon_place(grid.place(position), cartridge.size(), is_selected)
        });
        // 一覧に出ていなければ、画面の上の外にする。
        let outside = || {
            let size = cartridge.size();
            Rect::from_center_size(screen.center_top() - vec2(0.0, size.y), size)
        };
        place.unwrap_or_else(outside)
    }

    /// `hole` に差さっているカセットか、一覧との間を動いているカセットを出す。
    /// 電源を入れて暗くなりきったら、開くゲームを返す。
    fn show_slot(
        &mut self,
        context: &egui::Context,
        hole: Pos2,
        grid: Option<&Grid>,
    ) -> Option<Request> {
        let was_on = self.slot.is_on();
        let started = self.slot.advance();
        self.draw_darkness(context);
        if let Some((index, step)) = self.slot.step()
            && index < self.cartridges.len()
        {
            self.load_label(index, context);
            let cartridge = &self.cartridges[index];
            // 口から上がった割合と、棚の場所へ近づいた割合。
            let (raised, away) = match step {
                Step::Resting => (0.0, None),
                Step::Rising(progress) => (ease_in_ease_out(progress), None),
                Step::Returning(progress) => (1.0, Some(progress)),
                Step::Coming(progress) => (1.0, Some(1.0 - progress)),
                Step::Sinking(progress) => (ease_in_ease_out(1.0 - progress), None),
            };
            let place = cartridge.raised(hole, raised);
            // 一覧と本体の上に重ねる。口より下は、中に入っていて見えない。
            let clip = context.content_rect().with_max_y(hole.y);
            let layer = egui::LayerId::background();
            let painter = egui::Painter::new(context.clone(), layer, clip);
            if let Some(progress) = away {
                let launch = self.launch.filter(|_| matches!(step, Step::Coming(_)));
                let home = || self.home(index, grid, context.content_rect());
                let icon = launch.unwrap_or_else(home);
                cartridge.draw_flying(&painter, place, icon, ease_in_ease_out(progress));
            } else {
                cartridge.draw(&painter, place);
            }
        }
        if was_on {
            let darkness = if started.is_some() {
                1.0
            } else {
                self.slot.darkness()
            };
            let layer = egui::LayerId::new(egui::Order::Foreground, "power".into());
            let black = Color32::BLACK.gamma_multiply(darkness);
            let painter = context.layer_painter(layer);
            painter.rect_filled(context.content_rect(), 0.0, black);
        }
        if self.slot.is_busy() {
            context.request_repaint();
        } else {
            self.launch = None;
        }
        let cartridge = self.cartridges.get(started?)?;
        Some(Request::Open(cartridge.path().to_owned()))
    }

    /// ゲームから戻った直後に、一覧を暗くする。本体とカセットは、メニューから続けて出ているので、そのまま見せる。
    /// 棚に無いゲームをやめたときは、差さっているカセットが、棚のものに替わる。
    fn draw_darkness(&mut self, context: &egui::Context) {
        let Some(appeared_at) = self.appeared_at else {
            return;
        };
        let progress = appeared_at.elapsed().div_duration_f32(APPEAR);
        if progress >= 1.0 {
            self.appeared_at = None;
            return;
        }
        let area = context.content_rect();
        let list = area.with_max_y(area.bottom() - console::HEIGHT);
        let black = Color32::BLACK.gamma_multiply(1.0 - progress);
        let painter = context.layer_painter(egui::LayerId::background());
        painter.rect_filled(list, 0.0, black);
        context.request_repaint();
    }
}

#[cfg(test)]
impl Shelf {
    /// 並べたゲームと、最後に遊んだ時刻。
    pub fn games(&self) -> Vec<(&Path, Option<SystemTime>)> {
        let cartridges = self.cartridges.iter();
        cartridges
            .map(|cartridge| (cartridge.path(), cartridge.played_at))
            .collect()
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    /// 差そうとしているカセットか、電源を入れたカセット。
    pub fn inserting(&self) -> Option<usize> {
        self.slot.moving()
    }

    /// 抜き差しと電源の時間が、`duration` だけ過ぎたことにする。
    pub fn skip(&mut self, duration: Duration) {
        self.slot.skip(duration);
    }

    /// 置き場を読めなかったあと、読み直す時期が来たことにする。
    pub fn expire_failure(&mut self) {
        let failed_at = self.failed_at.as_mut().unwrap();
        *failed_at -= RETRY;
    }
}

impl Cartridge {
    /// 棚に無い、`name` という名前のカセット。
    fn sample(system: &'static SystemInfo, name: &str) -> Self {
        Self {
            files: GameFiles::default(),
            default_name: name.to_owned(),
            look: Look::default(),
            system,
            played_at: None,
            playtime: 0,
            is_favorite: false,
            has_cover: false,
            screen: None,
            label: Picture::None,
            last_screen: Picture::None,
        }
    }

    /// ゲームを見分けるファイル。組のディスクでは、1枚目。
    fn path(&self) -> &Path {
        self.files.first()
    }

    pub fn files(&self) -> &GameFiles {
        &self.files
    }

    /// `index` 枚目のディスクを入れたことにする。
    pub fn insert_disc(&mut self, index: usize) {
        self.files.insert(index);
    }

    /// 棚に出す名前。
    fn name(&self) -> &str {
        self.look.name.as_deref().unwrap_or(&self.default_name)
    }

    fn size(&self) -> Vec2 {
        Vec2::from(self.system.cartridge_size) * SCALE
    }

    fn shell(&self) -> &'static Shell {
        &COLORS[self.look.color(self.system.cartridge_color)]
    }

    /// 機種の名前と、ディスクの数。
    fn kind(&self) -> String {
        let mut kind = get(self.system.name).to_owned();
        if !self.system.is_playable {
            kind.push_str(text!("shelf.not_ready"));
        }
        if self.files.count() > 1 {
            kind.push_str(&text!("shelf.disc_count", count = self.files.count()));
        }
        kind
    }

    /// 自分で選んだ絵として、`picture` のうち `range` の範囲を貼る。
    pub fn set_picture(&mut self, picture: &TextureHandle, range: Rect) {
        self.has_cover = true;
        self.label = Picture::Ready((picture.clone(), range));
    }

    /// 本体の口 `hole` に差さっているときの場所。下の方は、中に入っていて見えない。
    pub fn inserted(&self, hole: Pos2) -> Rect {
        let size = self.size();
        Rect::from_min_size(hole - vec2(size.x / 2.0, SHOWN), size)
    }

    /// 口 `hole` に差さっている所から、抜けきった所まで、`amount` の割合だけ上がったときの場所。
    pub fn raised(&self, hole: Pos2, amount: f32) -> Rect {
        let height = SHOWN - self.size().y - ABOVE;
        self.inserted(hole).translate(vec2(0.0, height * amount))
    }

    /// 本体の口 `hole` に差さっているところを描く。
    pub fn draw_inserted(&self, painter: &egui::Painter, hole: Pos2) {
        let shown = painter.clip_rect().with_max_y(hole.y);
        self.draw(&painter.with_clip_rect(shown), self.inserted(hole));
    }

    /// 本体のランプの色。
    pub fn light(&self) -> Color32 {
        self.shell().body
    }

    /// `area` のまん中に描く。
    pub fn draw_centered(&self, painter: &egui::Painter, area: Rect) {
        self.draw(painter, Rect::from_center_size(area.center(), self.size()));
    }

    pub fn draw(&self, painter: &egui::Painter, rect: Rect) {
        self.draw_with(painter, rect, &self.look);
    }

    /// `from` と `to` の間の、`progress` の割合だけ進んだ所に描く。
    pub fn draw_flying(&self, painter: &egui::Painter, from: Rect, to: Rect, progress: f32) {
        let (context, layer) = (painter.ctx(), painter.layer_id());
        let start = context.graphics_mut(|graphics| graphics.entry(layer).next_idx());
        // 切る範囲も一緒に縮むので、切らない。
        self.draw(
            &egui::Painter::new(context.clone(), layer, Rect::EVERYTHING),
            from,
        );
        // 大きさを変えて描くと、大きさごとに文字の絵がたまる。描いたものを、まとめて縮める。
        let target = from.lerp_towards(&to, progress);
        let scaling = target.width() / from.width();
        let shift = target.min.to_vec2() - scaling * from.min.to_vec2();
        context.graphics_mut(|graphics| {
            let shapes = graphics.entry(layer);
            let end = shapes.next_idx();
            shapes.transform_range(start, end, TSTransform::new(shift, scaling));
        });
    }

    /// `look` の見た目で描く。
    fn draw_with(&self, painter: &egui::Painter, rect: Rect, look: &Look) {
        let shell = &COLORS[look.color(self.system.cartridge_color)];
        let name = look.name.as_ref().unwrap_or(&self.default_name);
        let shape = self.system.cartridge_shape;
        let size = Vec2::from(self.system.cartridge_size);
        let scale = scale(rect.width(), size.x);
        // 遊べない機種は、奥にあるように薄くする。
        let tint = if self.system.is_playable {
            Color32::WHITE
        } else {
            Color32::from_white_alpha(110)
        };

        shell::draw_shadow(painter, shape, rect, tint);
        let density = scale * painter.pixels_per_point();
        let body = shell::texture(painter.ctx(), shape, size, shell, density);
        // 絵のドットを画面のドットに合わせて、にじませない。
        let corner = rect.min.round_to_pixels(painter.pixels_per_point());
        let size_drawn = body.size_vec2() / painter.pixels_per_point();
        let place = Rect::from_min_size(corner, size_drawn);
        painter.image(body.id(), place, WHOLE, tint);

        let millimeters = |area: Rect| (area * scale).translate(corner.to_vec2());
        if let Some((center, height)) = shell::emblem(shape, size) {
            draw_emblem(
                painter,
                corner + center.to_vec2() * scale,
                height * scale,
                shell,
            );
        }
        let label = millimeters(shell::label(shape, size));
        if shape == CartridgeShape::Disc {
            // 遊んだ画面は貼らない。自分で選んだ絵だけを、表に印刷する。
            if self.has_cover
                && let Picture::Ready((picture, range)) = &self.label
            {
                let part = cropped_in(*range, picture.size_vec2(), label.size());
                disc::draw_print(painter, label, picture, part, tint);
            }
            return;
        }
        self.draw_label(painter, label, name, shell, tint, scale);
    }

    fn draw_label(
        &self,
        painter: &egui::Painter,
        label: Rect,
        name: &str,
        shell: &Shell,
        tint: Color32,
        scale: f32,
    ) {
        let radius = CornerRadius::same(3);
        let fade = |color: Color32| color.gamma_multiply_u8(tint.a());
        let (text, ink) = (fade(Color32::WHITE), fade(shell.ink));
        // 自分の画像は、題名も帯も入っているものとして、いっぱいに貼る。
        let band = if self.has_cover {
            0.0
        } else {
            shell::label_band(self.system.cartridge_shape) * scale
        };
        let zoom = scale / SCALE;
        let (area, radius_inside) = if band > 0.0 {
            painter.rect_filled(label, radius, fade(LABEL_BAND));
            (label.shrink2(vec2(band, 0.0)), CornerRadius::ZERO)
        } else {
            (label, radius)
        };
        let width = area.width() - 8.0;
        if let Picture::Ready((picture, range)) = &self.label {
            let uv = cropped_in(*range, picture.size_vec2(), area.size());
            let shape = RectShape::filled(area, radius_inside, tint);
            painter.add(shape.with_texture(picture.id(), uv));
            if !self.has_cover {
                let galley = fitted(painter, name, text, width, zoom);
                let center = pos2(area.center().x, area.bottom() - galley.size().y / 2.0 - 3.0);
                paint_title(painter, center, galley, ink);
            }
        } else {
            painter.rect_filled(area, radius_inside, fade(shell.paper));
            let font = FontId::proportional(13.0 * zoom);
            let rows = ((area.height() - 6.0) / (19.0 * zoom)).floor().max(1.0) as usize;
            let galley = elided(
                painter,
                name.to_owned(),
                font,
                text,
                width,
                rows,
                Align::Center,
            );
            paint_title(painter, area.center(), galley, ink);
        }
        // 紙の表面のつやと、縁。
        let gloss = fade(Color32::from_white_alpha(38));
        let inner = label.shrink(1.0);
        gradient(
            painter,
            inner.with_max_y(inner.top() + 0.45 * inner.height()),
            gloss,
            Color32::TRANSPARENT,
        );
        let edge = Stroke::new(1.0, fade(Color32::from_white_alpha(70)));
        painter.rect_stroke(label, radius, edge, StrokeKind::Inside);
    }
}

/// `millimeters` の長さを `width` の幅で描くときの、1ミリの長さ。
fn scale(width: f32, millimeters: f32) -> f32 {
    // 並べた場所ごとの計算の誤差で、大きさがわずかに違う文字の絵を作らないようにする。
    (width / millimeters * 1024.0).round() / 1024.0
}

/// 画面の下に本体の場所を取り、`draw` で中を描く。
fn show_console(context: &egui::Context, draw: impl FnOnce(&Ui, &Console)) {
    egui::TopBottomPanel::bottom("console")
        .exact_height(console::HEIGHT)
        .frame(egui::Frame::new().fill(FLOOR))
        .show_separator_line(false)
        .show(context, |ui| {
            draw(ui, &Console::new(ui.max_rect(), CONSOLE_BUTTONS));
        });
}

/// `index` のカセットの組に足せる、1枚だけのディスク。
fn spare_discs(cartridges: &[Cartridge], index: usize) -> Vec<usize> {
    let system = cartridges[index].system.id;
    let others = cartridges.iter().enumerate().filter(|(other, cartridge)| {
        *other != index && cartridge.system.id == system && cartridge.files.count() == 1
    });
    others.map(|(other, _)| other).collect()
}

/// 並べ方を決めるときに見るもの。
fn items(cartridges: &[Cartridge]) -> Vec<Item<'_>> {
    let items = cartridges.iter().map(|cartridge| Item {
        name: cartridge.name(),
        path: cartridge.path(),
        system: cartridge.system,
        is_favorite: cartridge.is_favorite,
        playtime: cartridge.playtime,
    });
    items.collect()
}

/// カセットを差していて、空いている所。
fn draw_gap(painter: &Painter, place: Rect, shape: CartridgeShape, is_selected: bool) {
    let corner = shell::corner(shape, place);
    painter.rect_filled(place, corner, Color32::from_black_alpha(70));
    let (width, light) = if is_selected { (2.0, 0.6) } else { (1.3, 0.16) };
    let edge = Stroke::new(width, TEXT.gamma_multiply(light));
    painter.rect_stroke(place, corner, edge, StrokeKind::Inside);
}

/// `place` にあるカセットの名前を、棚板に重ねて出す。`list` の左右からはみ出さないようにする。
fn draw_name_tag(painter: &Painter, name: &str, place: Rect, list: Rect) {
    let most = list.width() - 2.0 * (NAME_PADDING + MARGIN / 2.0);
    let width = text_width(painter, name, 12.5).min(most);
    let size = vec2(width + 2.0 * NAME_PADDING, NAME_HEIGHT);
    let half = size.x / 2.0 + MARGIN / 2.0;
    let center = pos2(
        place
            .center()
            .x
            .clamp(list.left() + half, list.right() - half),
        place.bottom() - board::FACE,
    );
    let tag = Rect::from_center_size(center, size);
    painter.rect_filled(tag, NAME_HEIGHT / 2.0, PANEL);
    let edge = Stroke::new(1.0, TEXT.gamma_multiply(0.2));
    painter.rect_stroke(tag, NAME_HEIGHT / 2.0, edge, StrokeKind::Inside);
    let left = pos2(tag.left() + NAME_PADDING, center.y);
    draw_elided(painter, left, name, 12.5, TEXT, width + 1.0, Align::LEFT);
}

/// 選んだカセットのまわりの光。
fn draw_glow(painter: &egui::Painter, place: Rect, shape: CartridgeShape) {
    let glow = Shadow {
        offset: [0, 0],
        blur: 18,
        spread: 1,
        color: Color32::from_white_alpha(95),
    };
    painter.add(glow.as_shape(place, shell::corner(shape, place)));
}

/// 棚の1つ分の `place` の中で、`size` の形の絵を出す場所。
fn icon_place(place: Rect, size: Vec2, is_selected: bool) -> Rect {
    let scaling = (CARD_ICON_SIZE / size).min_elem();
    let lift = if is_selected { CARD_LIFT } else { 0.0 };
    let height = board::FLOOR + lift + size.y * scaling / 2.0;
    let center = place.center_bottom() - vec2(0.0, height);
    Rect::from_center_size(center, size * scaling)
}

/// 本体に浮き出た文字。
fn draw_emblem(painter: &egui::Painter, center: Pos2, height: f32, shell: &Shell) {
    let galley = emblem(painter, height);
    let corner = center - galley.size() / 2.0;
    let light = shell.body.lerp_to_gamma(Color32::WHITE, 0.4);
    let dark = shell.body.lerp_to_gamma(Color32::BLACK, 0.45);
    for (shift, color) in [(-0.5, light), (0.6, dark), (0.0, shell.body)] {
        painter.galley(corner + Vec2::splat(shift), galley.clone(), color);
    }
}

/// 題名。どんな絵の上でも読めるように、縁を付ける。
fn paint_title(painter: &egui::Painter, center: Pos2, galley: Arc<egui::Galley>, ink: Color32) {
    let corner = pos2(center.x, center.y - galley.size().y / 2.0);
    for index in 0..12 {
        let shift = Vec2::angled(index as f32 * std::f32::consts::TAU / 12.0) * 1.8;
        painter.galley_with_override_text_color(corner + shift, galley.clone(), ink);
    }
    painter.galley(corner, galley, ink);
}

/// `picture` のうち、`area` と同じ縦横の比になる、まん中の部分。
fn cropped(picture: Vec2, area: Vec2) -> Rect {
    let size = covers::widest(picture, area.x / area.y) / picture;
    Rect::from_center_size(pos2(0.5, 0.5), size)
}

/// `picture` の `range` の中から、[`cropped`] と同じように切り出した範囲。
fn cropped_in(range: Rect, picture: Vec2, area: Vec2) -> Rect {
    let part = cropped(picture * range.size(), area);
    Rect::from_min_max(
        range.lerp_inside(part.min.to_vec2()),
        range.lerp_inside(part.max.to_vec2()),
    )
}

fn button_of(text: &str, size: f32) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).size(size).color(TEXT))
        .fill(TEXT.gamma_multiply(0.08))
        .stroke(Stroke::new(1.0, TEXT.gamma_multiply(0.25)))
        .corner_radius(11)
}

/// 1行に入る大きさまで、少しずつ小さくした文字。小さくしても入らない分は「…」にする。
fn fitted(
    painter: &egui::Painter,
    text: &str,
    color: Color32,
    width: f32,
    zoom: f32,
) -> Arc<egui::Galley> {
    let sizes = [16.0, 14.0, 12.0, 11.0, 10.0, 9.0].map(|size| size * zoom);
    let fits = |size: &f32| {
        let font = FontId::proportional(*size);
        let galley = painter.layout_no_wrap(text.to_owned(), font, color);
        galley.size().x <= width
    };
    let size = sizes.into_iter().find(fits).unwrap_or(sizes[5]);
    let font = FontId::proportional(size);
    elided(
        painter,
        text.to_owned(),
        font,
        color,
        width,
        1,
        Align::Center,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::tests::{BUSY, BUTTON, CHOICES, FakeTool, PLAIN, PROGRESS};
    use cartbox_test_support::TestFolder;
    use eframe::egui::{Event, FullOutput, Key, Modifiers, PointerButton, RawInput};
    use std::fs;

    #[test]
    fn cartridges_are_listed_from_the_last_played_one() {
        let folder = TestFolder::new();
        let labels = folder.path().join("labels");
        for name in ["a.gb", "b.gb", "c.gba", "d.gba"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        let names = |shelf: &Shelf| -> Vec<String> {
            let cartridges = shelf.cartridges.iter();
            cartridges
                .map(|cartridge| cartridge.default_name.clone())
                .collect()
        };
        let mut shelf = Shelf::new(folder.path());
        shelf.load(folder.path()).unwrap();
        assert_eq!(names(&shelf), ["a", "b", "c", "d"]);
        assert!(!shelf.has_recent());
        let now = SystemTime::now();
        for (system, name, ago) in [("gb", "b.gb", 100), ("gba", "d.gba", 10)] {
            let screen = labels::path(&labels, system, &folder.path().join(name));
            fs::create_dir_all(screen.parent().unwrap()).unwrap();
            let file = fs::File::create(screen).unwrap();
            file.set_modified(now - Duration::from_secs(ago)).unwrap();
        }
        // 並びが変わっても、同じカセットを選んだままにする。
        shelf.selected = 2;
        shelf.load(folder.path()).unwrap();
        assert_eq!(names(&shelf), ["d", "b", "a", "c"]);
        assert!(shelf.has_recent());
        assert_eq!(shelf.selected, 3);
    }

    #[test]
    fn the_buttons_move_the_selection() {
        let folder = TestFolder::new();
        for name in ["a.gb", "b.gb", "c.gb"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        let context = egui::Context::default();
        let mut shelf = Shelf::default();
        frame(&mut shelf, &context, &[Button::Down], &[]);
        assert_eq!(shelf.selected, 0);
        shelf.load(folder.path()).unwrap();
        for (button, expected) in [
            (Button::Left, 0),
            (Button::Right, 1),
            (Button::Down, 1),
            (Button::Right, 2),
            (Button::Right, 2),
            (Button::Left, 1),
        ] {
            frame(&mut shelf, &context, &[button], &[]);
            assert_eq!(shelf.selected, expected, "{button:?}");
        }
    }

    /// `index` 番目のゲームの場所。まだ何も遊んでいない棚の、動かしていない一覧で使う。
    fn place(shelf: &mut Shelf, context: &egui::Context, index: usize) -> Rect {
        // 一度出すと、並ぶ順が決まる。
        frame(shelf, context, &[], &[]);
        let mut top = 0.0;
        let _ = context.run(RawInput::default(), |context| {
            let painter = context.layer_painter(egui::LayerId::background());
            let items = items(&shelf.cartridges);
            top = FEATURED_HEIGHT + shelf.browse.bar_height(&painter, 820.0, &items);
        });
        shelf.grid(pos2(0.0, top), 820.0).0.place(index)
    }

    /// `at` を右クリックして、選ばれたことを返す。
    fn right_click(shelf: &mut Shelf, context: &egui::Context, at: Pos2) -> Option<Request> {
        let events = click_events(at, PointerButton::Secondary).into_iter();
        events.fold(None, |chosen, event| {
            frame(shelf, context, &[], &[event]).or(chosen)
        })
    }

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// 遊んだことのある、`names` のゲームがある棚。
    fn played_shelf(folder: &TestFolder, names: &[&str]) -> Shelf {
        let data = folder.path().join("data");
        for name in names {
            let game = folder.path().join(name);
            fs::write(&game, "").unwrap();
            let system = systems::info(&game).unwrap().id;
            let screen = labels::path(&data.join("labels"), system, &game);
            fs::create_dir_all(screen.parent().unwrap()).unwrap();
            fs::write(screen, "").unwrap();
        }
        let mut shelf = Shelf::new(&data);
        shelf.load(folder.path()).unwrap();
        shelf
    }

    #[test]
    fn details_are_opened_with_the_right_button() {
        let folder = TestFolder::new();
        for name in ["a.gb", "b.gb"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        fs::write(folder.path().join("b.sav"), "").unwrap();
        let context = egui::Context::default();
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        let at = place(&mut shelf, &context, 1).center();
        assert_eq!(right_click(&mut shelf, &context, at), None);
        assert_eq!(shelf.details.as_ref().unwrap().cartridge, 1);
        assert_eq!((shelf.selected, shelf.inserting()), (1, None));
        // 後ろの棚を押しても、閉じるだけになる。
        let behind = place(&mut shelf, &context, 0).left_top() + vec2(4.0, 20.0);
        click(&mut shelf, &context, behind);
        assert!(shelf.details.is_none());
        assert_eq!((shelf.selected, shelf.inserting()), (1, None));
    }

    #[test]
    fn details_are_used_with_the_buttons() {
        let folder = TestFolder::new();
        for name in ["a.gb", "b.gb"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        let data = folder.path().join("data");
        let context = egui::Context::default();
        let mut shelf = Shelf::new(&data);
        shelf.load(folder.path()).unwrap();
        let press = |shelf: &mut Shelf, button| {
            assert_eq!(frame(shelf, &context, &[button], &[]), None);
        };
        press(&mut shelf, Button::Right);
        // 出している間は、棚の選ぶものを変えない。
        for button in [Button::West, Button::Down] {
            press(&mut shelf, button);
            assert!(shelf.details.is_some() && shelf.selected == 1);
        }
        press(&mut shelf, Button::East);
        assert!(shelf.details.is_none() && shelf.cartridges[1].is_favorite);
        // 起動し直しても、覚えている。
        let mut other = Shelf::new(&data);
        other.load(folder.path()).unwrap();
        let favorites: Vec<_> = other
            .cartridges
            .iter()
            .map(|other| other.is_favorite)
            .collect();
        assert_eq!(favorites, [false, true]);

        for button in [Button::West, Button::Down, Button::East] {
            press(&mut shelf, button);
        }
        assert!(!shelf.cartridges[1].is_favorite);
        for button in [Button::West, Button::Down, Button::Down, Button::East] {
            press(&mut shelf, button);
        }
        assert_eq!(shelf.customizing.as_ref().unwrap().cartridge, 1);
        shelf.close_screens().unwrap();
        press(&mut shelf, Button::West);
        press(&mut shelf, Button::South);
        assert!(shelf.details.is_none() && shelf.inserting().is_none());
        press(&mut shelf, Button::West);
        press(&mut shelf, Button::East);
        // 差すだけでなく、そのまま始まる。
        assert_eq!(shelf.inserting(), Some(1));
        shelf.skip(Duration::from_secs(5));
        press(&mut shelf, Button::Up);
        assert!(shelf.is_on());
    }

    #[test]
    fn shortcuts_do_not_use_the_details() {
        let folder = TestFolder::new();
        fs::write(folder.path().join("a.gb"), "").unwrap();
        let context = egui::Context::default();
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        frame(&mut shelf, &context, &[Button::West], &[]);
        let raw = RawInput {
            modifiers: Modifiers::COMMAND,
            ..window(crate::SIZE)
        };
        for button in [Button::East, Button::South] {
            draw(&mut shelf, &context, &[button], raw.clone());
            assert!(shelf.details.is_some() && shelf.inserting().is_none());
        }
        frame(&mut shelf, &context, &[Button::East], &[]);
        assert!(shelf.details.is_none() && shelf.inserting() == Some(0));
    }

    #[test]
    fn a_game_leaving_the_favorites_selects_the_next_one() {
        let folder = TestFolder::new();
        for name in ["a.gb", "b.gb", "c.gb", "d.gb"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        let context = egui::Context::default();
        let mut shelf = Shelf::new(&folder.path().join("data"));
        shelf.load(folder.path()).unwrap();
        for index in [0, 2, 3] {
            shelf.toggle_favorite(index).unwrap();
        }
        let press = |shelf: &mut Shelf, button| {
            assert_eq!(frame(shelf, &context, &[button], &[]), None);
        };
        press(&mut shelf, Button::R1);
        press(&mut shelf, Button::Right);
        for (shown, selected, next) in [(&[0, 2, 3][..], 2, 3), (&[0, 3], 3, 0), (&[0], 0, 0)] {
            assert_eq!((&shelf.shown[..], shelf.selected), (shown, selected));
            for button in [Button::West, Button::Down, Button::East] {
                press(&mut shelf, button);
            }
            frame(&mut shelf, &context, &[], &[]);
            assert_eq!(shelf.selected, next);
        }
        assert!(shelf.shown.is_empty());
        // 一覧に残るなら、選んだままにする。
        press(&mut shelf, Button::L1);
        press(&mut shelf, Button::Right);
        for button in [Button::West, Button::Down, Button::East] {
            press(&mut shelf, button);
        }
        assert!(shelf.cartridges[1].is_favorite && shelf.selected == 1);
    }

    #[test]
    fn the_order_menu_is_closed_when_the_shelf_changes() {
        let folder = TestFolder::new();
        let game = folder.path().join("a.gb");
        fs::write(&game, "").unwrap();
        let context = egui::Context::default();
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        // 帯の右の端にある。
        let order = pos2(760.0, FEATURED_HEIGHT + 28.0);
        click(&mut shelf, &context, order);
        assert!(shelf.has_popup());
        shelf.load(folder.path()).unwrap();
        assert!(!shelf.has_popup());
        click(&mut shelf, &context, order);
        assert!(shelf.has_popup());
        shelf.refresh(&game);
        assert!(!shelf.has_popup());
    }

    #[test]
    fn the_tab_is_kept_while_the_shelf_is_empty() {
        let folder = TestFolder::new();
        let context = egui::Context::default();
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        frame(&mut shelf, &context, &[Button::R1], &[]);
        assert_eq!(*shelf.view(), View::default());
    }

    #[test]
    fn the_selected_card_is_seen_in_the_smallest_window() {
        let folder = TestFolder::new();
        let mut shelf = played_shelf(&folder, &["a.gb", "b.gba", "c.cue"]);
        let context = egui::Context::default();
        crate::font::install(&context);
        settle(&mut shelf, &context, crate::MIN_SIZE);
        for button in [Button::Up, Button::Down] {
            draw(&mut shelf, &context, &[button], window(crate::MIN_SIZE));
        }
        let output = settle(&mut shelf, &context, crate::MIN_SIZE);
        // 上に大きく出したものは隠れるので、名前の札が出る。札から、その上に立っているカセットまで。
        let name = shelf.cartridges[shelf.selected].name();
        let mut shapes = output.shapes.iter().rev();
        let (seen, tag) = shapes
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == name => {
                    Some((clipped.clip_rect, text.visual_bounding_rect()))
                }
                _ => None,
            })
            .unwrap();
        let bottom = tag.center().y + board::FACE;
        let place = tag.with_max_y(bottom);
        let place = place.with_min_y(bottom - browse::CARD_HEIGHT);
        assert!(seen.contains_rect(place), "{seen} {place}");
    }

    /// 棚のカセットのラベルに書いた名前の、見えている場所。上に大きく出したものは除く。
    fn card_place(output: &FullOutput, name: &str) -> Option<Rect> {
        output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text)
                    if text.galley.text() == name
                        && clipped.clip_rect.height() > FEATURED_HEIGHT =>
                {
                    Some(text.visual_bounding_rect().intersect(clipped.clip_rect))
                }
                _ => None,
            })
    }

    /// `name` の文字の、見えている場所。同じ文字があれば、後から描いたほうを使う。
    fn text_place(output: &FullOutput, name: &str) -> Option<Rect> {
        let mut shapes = output.shapes.iter().rev();
        shapes.find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == name => {
                Some(text.visual_bounding_rect().intersect(clipped.clip_rect))
            }
            _ => None,
        })
    }

    /// 動きが止まるまで出して、最後に描いたものを返す。
    fn settle(shelf: &mut Shelf, context: &egui::Context, size: [f32; 2]) -> FullOutput {
        let mut output = FullOutput::default();
        for _ in 0..90 {
            (_, output) = draw(shelf, context, &[], window(size));
        }
        output
    }

    /// 空のゲームを、`names` の名前で置く。
    fn put_games(folder: &TestFolder, names: impl IntoIterator<Item = String>) {
        for name in names {
            fs::write(folder.path().join(name), "").unwrap();
        }
    }

    /// 選んでいるカセットの、いまの横の位置での場所。縦は、一覧の一番上から測る。
    fn selected_place(shelf: &Shelf, width: f32) -> Rect {
        let (mut grid, systems) = shelf.grid(Pos2::ZERO, width);
        shelf.slides.place(&mut grid, &systems);
        let mut shown = shelf.shown.iter();
        grid.place(shown.position(|index| *index == shelf.selected).unwrap())
    }

    #[test]
    fn buttons_are_used_where_the_shelves_are_seen() {
        let folder = TestFolder::new();
        put_games(&folder, (10..30).map(|index| format!("{index}.gb")));
        put_games(&folder, (30..50).map(|index| format!("{index}.gba")));
        let context = egui::Context::default();
        crate::font::install(&context);
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        let selected = |shelf: &Shelf, output: &FullOutput| {
            let name = shelf.cartridges[shelf.selected].name().to_owned();
            card_place(output, &name).unwrap().center()
        };
        for button in [[Button::Right; 15].as_slice(), &[Button::Left; 3]].concat() {
            frame(&mut shelf, &context, &[button], &[]);
        }
        let output = settle(&mut shelf, &context, crate::SIZE);
        let before = selected(&shelf, &output);
        assert_eq!(shelf.cartridges[shelf.selected].name(), "22");

        // 詳しいことは、選んだものの所に出る。
        let popup_left = |output: &FullOutput| {
            text_place(output, text!("details.played_at"))
                .unwrap()
                .left()
        };
        frame(&mut shelf, &context, &[Button::West], &[]);
        let output = settle(&mut shelf, &context, crate::SIZE);
        let distance = popup_left(&output) - before.x;
        assert!((0.0..40.0).contains(&distance), "{distance}");
        frame(&mut shelf, &context, &[Button::South], &[]);

        // 下の棚では、見えている位置が近いものに移る。
        frame(&mut shelf, &context, &[Button::Down], &[]);
        let output = settle(&mut shelf, &context, crate::SIZE);
        let after = selected(&shelf, &output);
        assert!(after.y > before.y + 100.0);
        assert!((after.x - before.x).abs() < 90.0, "{before} {after}");
        frame(&mut shelf, &context, &[Button::Up], &[]);
        assert_eq!(shelf.cartridges[shelf.selected].name(), "22");

        // 棚だけを動かして隠れていたら、見えるところまで戻して、そこに出す。
        click(&mut shelf, &context, pos2(810.0, before.y));
        let output = settle(&mut shelf, &context, crate::SIZE);
        assert!(card_place(&output, "22").is_none_or(|place| !place.is_positive()));
        frame(&mut shelf, &context, &[Button::West], &[]);
        let output = settle(&mut shelf, &context, crate::SIZE);
        let place = selected_place(&shelf, crate::SIZE[0]);
        assert!(place.left() > 0.0);
        let distance = popup_left(&output) - place.center().x;
        assert!((0.0..40.0).contains(&distance), "{distance}");
    }

    #[test]
    fn the_shelf_goes_back_to_the_top_after_playing() {
        let folder = TestFolder::new();
        put_games(&folder, (10..49).map(|index| format!("{index}.gba")));
        let mut shelf = played_shelf(&folder, &["49.gba"]);
        let context = egui::Context::default();
        crate::font::install(&context);
        let is_seen = |output: &FullOutput, name: &str| {
            card_place(output, name).is_some_and(|place| place.is_positive())
        };
        // 遊んで戻ったときは、動いている途中でも、一番上に戻す。
        for frames in [90, 1] {
            let output = settle(&mut shelf, &context, crate::SIZE);
            // 名前の順なので、先頭は「10」。遊んだものは、下のほうにある。
            assert!(is_seen(&output, "10"), "{frames}");
            assert_eq!(shelf.cartridges[shelf.selected].name(), "49");

            frame(&mut shelf, &context, &[Button::Up], &[]);
            for _ in 0..frames {
                frame(&mut shelf, &context, &[], &[]);
            }
            if frames > 1 {
                let output = settle(&mut shelf, &context, crate::SIZE);
                let name = shelf.cartridges[shelf.selected].name();
                assert!(name != "49" && is_seen(&output, name), "{name}");
                assert!(!is_seen(&output, "10"));
            }
            shelf.refresh(&folder.path().join("49.gba"));
        }
        let output = settle(&mut shelf, &context, crate::SIZE);
        assert!(is_seen(&output, "10"));
    }

    #[test]
    fn the_name_moves_again_when_another_game_gets_the_same_number() {
        let folder = TestFolder::new();
        put_games(&folder, ["b.gb".to_owned()]);
        let mut shelf = played_shelf(&folder, &["a.gb"]);
        let context = egui::Context::default();
        let phase = |shelf: &mut Shelf| {
            frame(shelf, &context, &[], &[]);
            shelf.marquee.phase(50.0, context.input(|input| input.time))
        };
        assert_eq!(phase(&mut shelf), Phase::Waiting);
        for _ in 0..10 {
            wait(&context);
        }
        assert_eq!(phase(&mut shelf), Phase::Done);
        let game = folder.path().join("b.gb");
        let screen = labels::path(&folder.path().join("data/labels"), "gb", &game);
        let screen = fs::File::create(screen).unwrap();
        let later = SystemTime::now() + Duration::from_secs(10);
        screen.set_modified(later).unwrap();
        shelf.refresh(&game);
        assert_eq!((shelf.selected, shelf.cartridges[0].name()), (0, "b"));
        assert_eq!(phase(&mut shelf), Phase::Waiting);
    }

    #[test]
    fn a_shelf_moved_sideways_does_not_move_the_list() {
        let folder = TestFolder::new();
        for system in ["gb", "gba", "sfc"] {
            put_games(
                &folder,
                (10..20).map(|index| format!("{system}{index}.{system}")),
            );
        }
        let context = egui::Context::default();
        crate::font::install(&context);
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        let output = settle(&mut shelf, &context, crate::MIN_SIZE);
        let name = |output: &FullOutput| card_place(output, "gb11").unwrap().center();
        let mut now = name(&output);
        let pointer = Event::PointerMoved(now);
        for (delta, moved) in [
            (vec2(-6.0, -3.0), vec2(-60.0, 0.0)),
            (vec2(1.0, -2.0), vec2(0.0, -20.0)),
        ] {
            for _ in 0..10 {
                let wheel = Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta,
                    modifiers: Modifiers::NONE,
                };
                let raw = RawInput {
                    events: vec![pointer.clone(), wheel],
                    ..window(crate::MIN_SIZE)
                };
                draw(&mut shelf, &context, &[], raw);
            }
            let next = name(&settle(&mut shelf, &context, crate::MIN_SIZE));
            assert!((next - now - moved).length() < 2.0, "{delta} {now} {next}");
            now = next;
        }
    }

    #[test]
    fn the_started_game_is_shown_without_leaving_the_top() {
        for size in [crate::SIZE, crate::MIN_SIZE] {
            let folder = TestFolder::new();
            put_games(&folder, ["a.gb".to_owned()]);
            put_games(&folder, (10..29).map(|index| format!("{index}.gba")));
            let mut shelf = played_shelf(&folder, &["29.gba"]);
            let context = egui::Context::default();
            crate::font::install(&context);
            settle(&mut shelf, &context, size);
            // 選んだものが、右に隠れているようにする。
            shelf.slides = Slides::default();
            let output = settle(&mut shelf, &context, size);
            let button = text_place(&output, text!("shelf.continue")).unwrap();
            for event in click_events(button.center(), PointerButton::Primary) {
                let raw = RawInput {
                    events: vec![event],
                    ..window(size)
                };
                draw(&mut shelf, &context, &[], raw);
            }
            assert!(shelf.slot.is_on() && shelf.selected == 0);
            let output = settle(&mut shelf, &context, size);
            assert_eq!(text_place(&output, text!("shelf.continue")), Some(button));
            let place = selected_place(&shelf, size[0]);
            assert!(place.left() > 0.0 && place.right() < size[0], "{place}");
        }
    }

    #[test]
    fn a_game_cut_at_the_edge_is_shown_with_its_details() {
        let folder = TestFolder::new();
        put_games(&folder, ["a.gb".to_owned()]);
        put_games(&folder, (10..30).map(|index| format!("{index}.gba")));
        let context = egui::Context::default();
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        let cut = place(&mut shelf, &context, 5);
        assert!(cut.right() > crate::SIZE[0]);
        right_click(&mut shelf, &context, cut.left_center() + vec2(20.0, 0.0));
        settle(&mut shelf, &context, crate::SIZE);
        assert_eq!(shelf.details.as_ref().unwrap().cartridge, 5);
        assert!(selected_place(&shelf, crate::SIZE[0]).right() < crate::SIZE[0]);
    }

    #[test]
    fn each_system_has_a_shelf_that_moves_sideways() {
        let folder = TestFolder::new();
        let names: Vec<_> = (10..30).map(|index| format!("{index}.gba")).collect();
        for name in names.iter().map(String::as_str).chain(["a.gb", "b.gb"]) {
            fs::write(folder.path().join(name), "").unwrap();
        }
        let context = egui::Context::default();
        crate::font::install(&context);
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        let settle = |shelf: &mut Shelf| settle(shelf, &context, crate::SIZE);
        let output = settle(&mut shelf);
        let first = card_place(&output, "a").unwrap();
        let second = card_place(&output, "10").unwrap();
        // ラベルの高さの違いの分だけ、少しずれる。
        let distance = second.center().y - first.center().y;
        assert!((distance - browse::CARD_HEIGHT).abs() < 20.0, "{distance}");
        assert!(card_place(&output, "29").is_none_or(|place| !place.is_positive()));

        // 下の棚へ移って、右の端まで動く。
        frame(&mut shelf, &context, &[Button::Down], &[]);
        for _ in 0..30 {
            frame(&mut shelf, &context, &[Button::Right], &[]);
        }
        let output = settle(&mut shelf);
        assert_eq!(shelf.cartridges[shelf.selected].name(), "29");
        let last = card_place(&output, "29").unwrap();
        assert!(last.is_positive() && last.right() < crate::SIZE[0]);
        // 上の棚は、動かない。
        assert_eq!(card_place(&output, "a").unwrap().left(), first.left());

        // 左の端の矢印を押すと、選んでいるものは変えずに戻る。
        let selected = shelf.selected;
        click(&mut shelf, &context, pos2(10.0, last.center().y));
        let output = settle(&mut shelf);
        assert!(card_place(&output, "29").is_none_or(|place| !place.is_positive()));
        assert_eq!((shelf.selected, shelf.inserting()), (selected, None));
    }

    #[test]
    fn cartridges_fly_from_where_they_are_drawn() {
        let folder = TestFolder::new();
        let mut shelf = played_shelf(&folder, &["a.gba", "b.gba"]);
        let context = egui::Context::default();
        frame(&mut shelf, &context, &[], &[]);
        let (grid, _) = shelf.grid(Pos2::ZERO, 820.0);
        let screen = Rect::from_min_size(Pos2::ZERO, crate::SIZE.into());
        for position in 0..2 {
            let index = shelf.shown[position];
            let size = shelf.cartridges[index].size();
            let is_selected = index == shelf.selected;
            let icon = icon_place(grid.place(position), size, is_selected);
            assert_eq!(shelf.home(index, Some(&grid), screen), icon);
            let floor = grid.place(position).bottom() - board::FLOOR;
            let lift = if is_selected { CARD_LIFT } else { 0.0 };
            assert!((floor - icon.bottom() - lift).abs() < 0.01);
        }
    }

    #[test]
    fn cards_in_a_row_have_the_same_scale() {
        for system in systems::all() {
            let size = Vec2::from(system.cartridge_size);
            for width in [crate::MIN_SIZE[0], 700.0, crate::SIZE[0], 1111.0, 1440.0] {
                let grid = Grid::cards(Pos2::ZERO, width, 20);
                let scale = |index| {
                    let icon = icon_place(grid.place(index), size * SCALE, false);
                    scale(icon.width(), size.x).to_bits()
                };
                let first = grid.place(0);
                let columns = (1..20).take_while(|index| grid.place(*index).top() == first.top());
                for index in columns {
                    assert_eq!(scale(index), scale(0), "{} {width} {index}", system.id);
                }
            }
        }
    }

    #[test]
    fn only_shown_games_are_chosen() {
        let folder = TestFolder::new();
        for name in ["a.gb", "b.gba", "c.gba"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        let context = egui::Context::default();
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        // 「すべて」「お気に入り」「GB」「GBA」の順に並ぶ。
        frame(&mut shelf, &context, &[Button::R1], &[]);
        for button in [Button::East, Button::North, Button::West] {
            assert_eq!(frame(&mut shelf, &context, &[button], &[]), None);
        }
        assert!(shelf.shown.is_empty() && shelf.inserting().is_none());
        assert!(!shelf.is_customizing() && shelf.details.is_none());
        for _ in 0..2 {
            frame(&mut shelf, &context, &[Button::R1], &[]);
        }
        assert_eq!((shelf.selected, &shelf.shown[..]), (1, &[1, 2][..]));
        frame(&mut shelf, &context, &[Button::Right], &[]);
        frame(&mut shelf, &context, &[Button::East], &[]);
        assert_eq!(shelf.inserting(), Some(2));
        // 一覧に無いカセットは、画面の外へ戻る。
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(820.0, 740.0));
        let (grid, _) = shelf.grid(Pos2::ZERO, 820.0);
        assert!(!shelf.home(0, Some(&grid), screen).intersects(screen));
        assert!(shelf.home(1, Some(&grid), screen).intersects(screen));
    }

    #[test]
    fn typed_letters_are_not_used_as_buttons() {
        let folder = TestFolder::new();
        for name in ["abc.gb", "xyz.gb"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        let context = egui::Context::default();
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        let find = [key(Key::F, Modifiers::COMMAND)];
        frame(&mut shelf, &context, &[], &find);
        frame(&mut shelf, &context, &[], &[]);
        // X は、決めるボタンでもある。
        let typed = [key(Key::X, Modifiers::NONE), Event::Text("x".to_owned())];
        frame(&mut shelf, &context, &[Button::East], &typed);
        frame(&mut shelf, &context, &[], &[]);
        assert_eq!((shelf.selected, &shelf.shown[..]), (1, &[1][..]));
        assert_eq!(shelf.inserting(), None);
        // Enter で打ち終わると、棚の操作に戻る。
        let enter = [key(Key::Enter, Modifiers::NONE)];
        frame(&mut shelf, &context, &[Button::Start], &enter);
        assert_eq!(shelf.inserting(), None);
        frame(&mut shelf, &context, &[Button::Start], &[]);
        assert_eq!(shelf.inserting(), Some(1));
        let escape = [key(Key::Escape, Modifiers::NONE)];
        frame(&mut shelf, &context, &[], &escape);
        assert_eq!(shelf.shown, [0, 1]);
    }

    #[test]
    fn an_added_game_is_always_shown() {
        let folder = TestFolder::new();
        let mut shelf = Shelf::default();
        fs::write(folder.path().join("a.gb"), "").unwrap();
        let game = put_game(&folder);
        shelf.load(folder.path()).unwrap();
        shelf.browse.view.tab = browse::Tab::System("gb".to_owned());
        shelf.browse.search("a");
        let added = Added {
            game,
            note: "足しました".to_owned(),
        };
        assert!(shelf.select(&added));
        assert!(shelf.arranged().contains(&shelf.selected));
    }

    #[test]
    fn many_games_are_seen_without_scrolling() {
        let folder = TestFolder::new();
        let names: Vec<_> = (10..21).map(|index| format!("{index}.gb")).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let mut shelf = played_shelf(&folder, &names);
        let context = egui::Context::default();
        crate::font::install(&context);
        let mut height = 0.0;
        for _ in 0..2 {
            frame(&mut shelf, &context, &[], &[]);
        }
        let _ = context.run(RawInput::default(), |context| {
            let painter = context.layer_painter(egui::LayerId::background());
            let bar = shelf
                .browse
                .bar_height(&painter, 820.0, &items(&shelf.cartridges));
            let grid = Grid::cards(Pos2::ZERO, 820.0, names.len());
            height = FEATURED_HEIGHT + bar + grid.height();
        });
        let room = crate::SIZE[1] - console::HEIGHT;
        assert!(height <= room, "{height} {room}");
    }

    #[test]
    fn the_bar_is_used_after_scrolling() {
        let folder = TestFolder::new();
        let names: Vec<_> = (10..60).map(|index| format!("{index}.gb")).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let mut shelf = played_shelf(&folder, &names);
        shelf.browse.view.order = browse::Order::Recent;
        let context = egui::Context::default();
        for _ in 0..12 {
            frame(&mut shelf, &context, &[Button::Down], &[]);
        }
        for _ in 0..60 {
            wait(&context);
            frame(&mut shelf, &context, &[], &[]);
        }
        let selected = shelf.selected;
        assert_eq!(selected, 48);
        // 右の端に、並べ替えのボタンがある。
        click(&mut shelf, &context, pos2(780.0, FEATURED_HEIGHT + 28.0));
        assert!(shelf.browse.is_choosing_order());
        assert_eq!((shelf.selected, shelf.inserting()), (selected, None));
    }

    /// ツールの代わりに、ゲームを置く。
    fn put_game(folder: &TestFolder) -> PathBuf {
        let game = folder.path().join("PS1/GAME-1.cue");
        fs::create_dir_all(game.parent().unwrap()).unwrap();
        fs::write(&game, "").unwrap();
        game
    }

    /// [`click`] の画面で、ツールがボタンのある画面を出している。
    fn shelf_with_tool(folder: &TestFolder, context: &egui::Context) -> (Shelf, FakeTool) {
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        let tool = FakeTool::connect(&mut shelf.tool);
        tool.say(BUTTON);
        assert_eq!(frame(&mut shelf, context, &[], &[]), None);
        assert!(shelf.can_open_tool());
        (shelf, tool)
    }

    /// 入口のボタンの場所。
    fn tool_button() -> Pos2 {
        console().button(CONSOLE_BUTTONS - 1)
    }

    const OPEN: &str = r#"{"type":"open","is_open":true}"#;
    const CLOSE: &str = r#"{"type":"open","is_open":false}"#;
    const START: &str = r#"{"type":"press","id":"始める"}"#;
    const CANCEL: &str = r#"{"type":"press","id":"やめる"}"#;

    #[test]
    fn games_are_added_from_the_page_of_the_tool() {
        let folder = TestFolder::new();
        for name in ["a.gb", "b.gb"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        let context = egui::Context::default();
        let (mut shelf, tool) = shelf_with_tool(&folder, &context);
        let press = |shelf: &mut Shelf, button| frame(shelf, &context, &[button], &[]);
        // 棚では、押したことにならない。
        press(&mut shelf, Button::Up);
        assert!(!shelf.is_tool_open && shelf.selected == 0);
        click(&mut shelf, &context, tool_button());
        assert!(shelf.is_tool_open);
        // 棚の操作は、受け付けない。
        for button in [Button::Down, Button::North] {
            press(&mut shelf, button);
        }
        assert!(shelf.selected == 0 && !shelf.is_customizing());
        // 出てすぐは、読まずに押したものとみなす。
        press(&mut shelf, Button::East);
        assert_eq!(tool.heard(), [OPEN]);
        wait(&context);
        assert_eq!(press(&mut shelf, Button::East), None);
        assert_eq!(tool.heard(), [OPEN, START]);
        // 説明が替わったら、また読んでもらう。
        tool.say(&BUTTON.replace("説明", "注意"));
        press(&mut shelf, Button::East);
        assert_eq!(tool.heard().len(), 2);
        assert!(shelf.inserting().is_none());

        let game = put_game(&folder);
        let added = tool.add(&game);
        let request = frame(&mut shelf, &context, &[], &[]);
        assert_eq!(request, Some(Request::Added(added.clone())));
        assert!(!shelf.select(&added));
        // 続けて足せるように、開いたままにする。棚に戻ると、足したゲームを選んでいる。
        shelf.load(folder.path()).unwrap();
        assert!(shelf.select(&added));
        assert!(shelf.is_tool_open && tool.heard().len() == 2);
        assert!(tool.lines().last().unwrap().contains(r#""name":"GAME-1""#));
        tool.say(PLAIN);
        press(&mut shelf, Button::East);
        assert_eq!(tool.heard().len(), 2);
        shelf.set_tool_open(false);
        assert_eq!(shelf.cartridges[shelf.selected].path(), game);
        assert_eq!(tool.heard().last().unwrap(), CLOSE);
    }

    #[test]
    fn one_of_the_choices_is_chosen() {
        let folder = TestFolder::new();
        let context = egui::Context::default();
        let (mut shelf, tool) = shelf_with_tool(&folder, &context);
        let press = |shelf: &mut Shelf, button| frame(shelf, &context, &[button], &[]);
        let heard = |id: &str| {
            let line = format!(r#"{{"type":"press","id":"{id}"}}"#);
            *tool.heard().last().unwrap() == line
        };
        tool.say(CHOICES);
        shelf.set_tool_open(true);
        press(&mut shelf, Button::Left);
        press(&mut shelf, Button::East);
        assert!(heard("1つ目"));
        for _ in 0..2 {
            press(&mut shelf, Button::Right);
        }
        press(&mut shelf, Button::Start);
        assert!(heard("2つ目"));
        // マウスを左に乗せると、止めたあとも、選んだままになる。
        for x in [10.0, 200.0] {
            let to = Event::PointerMoved(pos2(x, 330.0));
            frame(&mut shelf, &context, &[], &[to]);
        }
        frame(&mut shelf, &context, &[], &[]);
        press(&mut shelf, Button::East);
        assert!(heard("1つ目"));
        click(&mut shelf, &context, pos2(620.0, 330.0));
        assert!(heard("2つ目"));

        // 戻る所があれば、ツールに頼む。無ければ、棚に戻る。
        tool.say(PLAIN);
        press(&mut shelf, Button::South);
        assert!(tool.heard().last().unwrap() == r#"{"type":"back"}"# && shelf.is_tool_open);
        tool.say(CHOICES);
        press(&mut shelf, Button::South);
        assert!(!shelf.is_tool_open);
    }

    #[test]
    fn the_page_is_shown_only_when_there_is_a_folder_and_a_tool() {
        let folder = TestFolder::new();
        let context = egui::Context::default();
        let mut shelf = Shelf::default();
        let tool = FakeTool::connect(&mut shelf.tool);
        frame(&mut shelf, &context, &[], &[]);
        assert!(!shelf.can_open_tool());
        // ゲームが1つも無いフォルダでもよい。
        shelf.load(folder.path()).unwrap();
        assert!(shelf.can_open_tool());
        assert!(shelf.load(&folder.path().join("無い")).is_err());
        assert!(!shelf.can_open_tool());
        shelf.load(folder.path()).unwrap();
        // まだ何も届いていなくても、開ける。
        shelf.set_tool_open(true);
        frame(&mut shelf, &context, &[Button::East], &[]);
        assert!(shelf.is_tool_open);
        // ツールが終わると、棚に戻る。
        drop(tool);
        frame(&mut shelf, &context, &[], &[]);
        assert!(!shelf.can_open_tool() && !shelf.is_tool_open);
    }

    #[test]
    fn buttons_below_the_drawing_are_clicked() {
        let folder = TestFolder::new();
        let context = egui::Context::default();
        let (mut shelf, tool) = shelf_with_tool(&folder, &context);
        shelf.set_tool_open(true);
        for (page, expected) in [(BUTTON, START), (PROGRESS, CANCEL)] {
            tool.say(page);
            frame(&mut shelf, &context, &[], &[]);
            // 絵の下のまん中に、ボタンがある。
            let is_found = (400..650).step_by(10).any(|y| {
                wait(&context);
                click(&mut shelf, &context, pos2(410.0, y as f32));
                tool.heard().last().unwrap() == expected
            });
            assert!(is_found, "{expected}");
        }
        // やめるボタンは、クリックでだけ押せる。
        let count = tool.heard().len();
        wait(&context);
        frame(&mut shelf, &context, &[Button::East], &[]);
        assert_eq!(tool.heard().len(), count);
    }

    #[test]
    fn a_double_click_does_not_cancel_what_it_started() {
        let folder = TestFolder::new();
        let context = egui::Context::default();
        let (mut shelf, tool) = shelf_with_tool(&folder, &context);
        shelf.set_tool_open(true);
        let is_last = |line: &str| tool.heard().last().unwrap() == line;
        let mut is_replaced = false;
        for y in (400..650).step_by(4) {
            let at = pos2(410.0, y as f32);
            tool.say(BUTTON);
            tool.say(PLAIN);
            tool.say(BUTTON);
            frame(&mut shelf, &context, &[], &[]);
            let count = tool.heard().len();
            wait(&context);
            click(&mut shelf, &context, at);
            if tool.heard().len() == count {
                continue;
            }
            tool.say(PROGRESS);
            for _ in 0..3 {
                click(&mut shelf, &context, at);
                assert!(is_last(START), "{y}");
            }
            // 間をあければ、同じ場所でやめられる。
            wait(&context);
            click(&mut shelf, &context, at);
            is_replaced |= is_last(CANCEL);
        }
        assert!(is_replaced);
    }

    #[test]
    fn a_button_that_was_replaced_while_held_is_not_clicked() {
        let folder = TestFolder::new();
        let context = egui::Context::default();
        let (mut shelf, tool) = shelf_with_tool(&folder, &context);
        shelf.set_tool_open(true);
        for y in (400..650).step_by(4) {
            let [move_to, down, up] = click_events(pos2(410.0, y as f32), PointerButton::Primary);
            tool.say(PROGRESS);
            frame(&mut shelf, &context, &[], &[move_to]);
            wait(&context);
            frame(&mut shelf, &context, &[], &[down]);
            tool.say(BUTTON);
            frame(&mut shelf, &context, &[], &[]);
            wait(&context);
            frame(&mut shelf, &context, &[], &[up]);
            assert_eq!(tool.heard(), [OPEN], "{y}");
        }
    }

    #[test]
    fn a_tool_stopped_while_busy_is_reported() {
        for is_open in [false, true] {
            let folder = TestFolder::new();
            let context = egui::Context::default();
            let (mut shelf, tool) = shelf_with_tool(&folder, &context);
            tool.say(BUSY);
            frame(&mut shelf, &context, &[], &[]);
            shelf.set_tool_open(is_open);
            drop(tool);
            let request = frame(&mut shelf, &context, &[], &[]);
            assert!(
                matches!(request, Some(Request::Report(text)) if text.contains("stopped unexpectedly"))
            );
            assert_eq!(frame(&mut shelf, &context, &[], &[]), None);
            assert!(!shelf.is_tool_open);
        }
    }

    #[test]
    fn a_console_button_does_not_hide_an_added_game() {
        let folder = TestFolder::new();
        fs::write(folder.path().join("a.gb"), "").unwrap();
        let context = egui::Context::default();
        let (mut shelf, tool) = shelf_with_tool(&folder, &context);
        let [move_to, down, up] = click_events(console().button(0), PointerButton::Primary);
        assert_eq!(frame(&mut shelf, &context, &[], &[move_to]), None);
        assert_eq!(frame(&mut shelf, &context, &[], &[down]), None);
        let added = tool.add(&folder.path().join("PS1/GAME-1.cue"));
        let request = frame(&mut shelf, &context, &[], &[up]);
        assert_eq!(request, Some(Request::Added(added)));
    }

    #[test]
    fn enter_only_inserts_the_selected_cartridge() {
        let folder = TestFolder::new();
        for name in ["a.gb", "b.gb"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        // Tab で、下のボタンやカセットを順に選んでも、変わらない。
        for tabs in 1..=5 {
            let mut shelf = Shelf::default();
            shelf.load(folder.path()).unwrap();
            shelf.selected = 1;
            let context = egui::Context::default();
            let mut press = |key, pressed: &[Button]| {
                let events = [true, false].map(|is_down| Event::Key {
                    key,
                    physical_key: None,
                    pressed: is_down,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                });
                let request = frame(&mut shelf, &context, pressed, &events);
                assert_eq!(request, None, "Tab {tabs}回");
            };
            for _ in 0..=tabs {
                press(Key::Tab, &[]);
            }
            press(Key::Enter, &[Button::Start]);
            assert_eq!(shelf.inserting(), Some(1), "Tab {tabs}回");
        }
    }

    #[test]
    fn nothing_is_inserted_while_the_look_is_changed() {
        let folder = TestFolder::new();
        fs::write(folder.path().join("a.gb"), "").unwrap();
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        let context = egui::Context::default();
        let press = |shelf: &mut Shelf, pressed: &[Button]| {
            assert_eq!(frame(shelf, &context, pressed, &[]), None);
        };
        press(&mut shelf, &[]);
        press(&mut shelf, &[Button::North, Button::East]);
        assert!(shelf.is_customizing() && shelf.inserting().is_none());
        press(&mut shelf, &[Button::South]);
        assert!(!shelf.is_customizing());
        press(&mut shelf, &[]);
        assert_eq!(shelf.inserting(), None);
        // 1つだけ押せば、差し込む。
        press(&mut shelf, &[Button::East]);
        assert_eq!(shelf.inserting(), Some(0));
    }

    #[test]
    fn the_look_is_not_changed_by_shortcuts() {
        let folder = TestFolder::new();
        fs::write(folder.path().join("a.gb"), "").unwrap();
        for (modifiers, expected) in [
            (Modifiers::COMMAND, false),
            (Modifiers::CTRL, false),
            (Modifiers::ALT, false),
            (Modifiers::NONE, true),
        ] {
            let mut shelf = Shelf::default();
            shelf.load(folder.path()).unwrap();
            let raw = RawInput {
                modifiers,
                ..Default::default()
            };
            let _ = egui::Context::default().run(raw, |context| {
                shelf.show(context, Buttons::from_iter([Button::North]));
            });
            assert_eq!(shelf.is_customizing(), expected, "{modifiers:?}");
        }
    }

    #[test]
    fn pictures_are_put_on_the_cartridge_being_customized() {
        let folder = TestFolder::new();
        let game = folder.path().join("a.gb");
        fs::write(&game, "").unwrap();
        let picture = folder.path().join("絵.png");
        let pixels = [1, 2, 3, 255].repeat(4);
        fs::write(&picture, labels::encode(2, 2, &pixels).unwrap()).unwrap();
        let data = folder.path().join("data");

        let mut shelf = Shelf::new(&data);
        shelf.load(folder.path()).unwrap();
        // 見た目を変えていない間は、何もしない。
        shelf.set_picture(&picture).unwrap();
        assert!(!shelf.cartridges[0].has_cover);
        shelf.customize();
        assert!(shelf.set_picture(&game).is_err());
        assert!(!shelf.cartridges[0].has_cover);
        shelf.set_picture(&picture).unwrap();
        assert!(shelf.cartridges[0].has_cover);
        fs::remove_file(&picture).unwrap();

        // 起動し直しても、貼ったままになる。
        let mut shelf = Shelf::new(&data);
        shelf.load(folder.path()).unwrap();
        assert!(shelf.cartridges[0].has_cover);
        shelf.load_label(0, &egui::Context::default());
        assert!(matches!(shelf.cartridges[0].label, Picture::Ready(_)));
        shelf.customize();
        shelf.change_cover(covers::remove).unwrap();
        assert!(!shelf.cartridges[0].has_cover);
    }

    /// [`click`] の画面にある本体。
    fn console() -> Console {
        let bottom = pos2(820.0, 740.0);
        let area = Rect::from_min_max(pos2(0.0, bottom.y - console::HEIGHT), bottom);
        Console::new(area, CONSOLE_BUTTONS)
    }

    /// 画面を1回出して、選ばれたことを返す。
    fn frame(
        shelf: &mut Shelf,
        context: &egui::Context,
        pressed: &[Button],
        events: &[Event],
    ) -> Option<Request> {
        let raw = RawInput {
            events: events.to_vec(),
            ..window(crate::SIZE)
        };
        draw(shelf, context, pressed, raw).0
    }

    /// `size` の大きさのウィンドウ。
    fn window(size: [f32; 2]) -> RawInput {
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size.into())),
            ..Default::default()
        }
    }

    /// 画面を1回出して、選ばれたことと、描いたものを返す。
    fn draw(
        shelf: &mut Shelf,
        context: &egui::Context,
        pressed: &[Button],
        raw: RawInput,
    ) -> (Option<Request>, FullOutput) {
        // 描き直しで続けてもう一度呼ばれても、押したことは1回だけ伝える。
        let mut pressed = Buttons::from_iter(pressed.iter().copied());
        let mut chosen = None;
        let output = context.run(raw, |context| {
            chosen = shelf
                .show(context, std::mem::take(&mut pressed))
                .or(chosen.take());
        });
        (chosen, output)
    }

    /// 次のクリックが、続けて押したことにならないだけの時間を進める。
    fn wait(context: &egui::Context) {
        let raw = RawInput {
            time: Some(context.input(|input| input.time) + 1.0),
            ..Default::default()
        };
        let _ = context.run(raw, |_| {});
    }

    /// `at` を `button` でクリックするときの、1回ずつに分けて送る操作。
    fn click_events(at: Pos2, button: PointerButton) -> [Event; 3] {
        let press = |pressed| Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        [Event::PointerMoved(at), press(true), press(false)]
    }

    /// `at` をクリックして、選ばれたことを返す。
    fn click(shelf: &mut Shelf, context: &egui::Context, at: Pos2) -> Option<Request> {
        let events = click_events(at, PointerButton::Primary).into_iter();
        events.fold(None, |chosen, event| {
            frame(shelf, context, &[], &[event]).or(chosen)
        })
    }

    #[test]
    fn the_selected_game_is_started_with_its_button_or_picture() {
        let folder = TestFolder::new();
        let labels = folder.path().join("labels");
        for name in ["a.gb", "b.gb"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        let screen = labels::path(&labels, "gb", &folder.path().join("b.gb"));
        fs::create_dir_all(screen.parent().unwrap()).unwrap();
        // 絵のあるときと、何も映っていなかったとき。
        let picture = labels::encode(2, 2, &[1, 2, 3, 255].repeat(4)).unwrap();
        for data in [picture, Vec::new()] {
            fs::write(&screen, data).unwrap();
            let middle = FEATURED_HEIGHT / 2.0;
            for selected in [0, 1] {
                for (x, starts) in [(100.0, true), (250.0, true), (700.0, false)] {
                    let mut shelf = Shelf::new(folder.path());
                    shelf.load(folder.path()).unwrap();
                    shelf.slot = Slot::default();
                    shelf.selected = selected;
                    let context = egui::Context::default();
                    assert_eq!(click(&mut shelf, &context, pos2(x, middle + 20.0)), None);
                    let expected = starts.then_some(selected);
                    assert_eq!(shelf.inserting(), expected, "{x}");
                }
            }
        }
    }

    /// 遊んだことがあれば続き、無ければ始める。
    #[test]
    fn the_button_tells_what_it_does() {
        let folder = TestFolder::new();
        put_games(&folder, ["b.gb".to_owned()]);
        let mut shelf = played_shelf(&folder, &["a.gb"]);
        let context = egui::Context::default();
        let texts = [text!("shelf.continue"), text!("shelf.start")];
        for (index, expected) in [[true, false], [false, true]].into_iter().enumerate() {
            shelf.selected = index;
            let output = settle(&mut shelf, &context, crate::SIZE);
            let shown = texts.map(|text| text_place(&output, text).is_some());
            assert_eq!(shown, expected, "{index}");
        }
    }

    /// 棚を動かしても、選んでいるものは、上に残る。低いウィンドウでは、棚を見せるために一緒に動く。
    #[test]
    fn the_selected_game_stays_at_the_top_if_there_is_room() {
        for (size, stays) in [(crate::SIZE, true), (crate::MIN_SIZE, false)] {
            let folder = TestFolder::new();
            put_games(&folder, (10..60).map(|index| format!("{index}.gb")));
            let context = egui::Context::default();
            crate::font::install(&context);
            let mut shelf = Shelf::default();
            shelf.load(folder.path()).unwrap();
            settle(&mut shelf, &context, size);
            for _ in 0..12 {
                draw(&mut shelf, &context, &[Button::Down], window(size));
            }
            let output = settle(&mut shelf, &context, size);
            let button = text_place(&output, text!("shelf.start"));
            assert_eq!(button.is_some_and(|place| place.is_positive()), stays);
        }
    }

    /// 差しているカセットは、棚から無くなり、抜くと戻る。
    #[test]
    fn an_inserted_cartridge_leaves_the_shelf() {
        let folder = TestFolder::new();
        put_games(&folder, ["a.gb", "b.gb", "c.gb"].map(str::to_owned));
        let context = egui::Context::default();
        crate::font::install(&context);
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        // 上に大きく出すものと、見分ける。
        shelf.selected = 2;
        // ラベルの名前が、棚に出ているか。
        let labels = |shelf: &mut Shelf| {
            let output = settle(shelf, &context, crate::SIZE);
            ["a", "b"].map(|name| {
                output.shapes.iter().any(|clipped| {
                    // 上に大きく出したものと、差し込み口のものは除く。
                    let clip = clipped.clip_rect;
                    clip.height() > FEATURED_HEIGHT
                        && clip.top() > 0.0
                        && matches!(&clipped.shape, egui::Shape::Text(text) if text.galley.text() == name)
                })
            })
        };
        assert_eq!(labels(&mut shelf), [true, true]);
        shelf.slot = Slot::new(Some(0));
        assert_eq!(labels(&mut shelf), [false, true]);
        shelf.slot = Slot::new(Some(1));
        assert_eq!(labels(&mut shelf), [true, false]);
    }

    /// 棚と差し込み口の両方に見えることが、動いている途中にも、動き終わった瞬間にもない。
    #[test]
    fn an_inserted_cartridge_is_never_seen_twice() {
        let folder = TestFolder::new();
        put_games(&folder, ["a.gb", "b.gb"].map(str::to_owned));
        let context = egui::Context::default();
        crate::font::install(&context);
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        settle(&mut shelf, &context, crate::SIZE);
        shelf.selected = 1;
        shelf.slot.choose(0);
        for _ in 0..12 {
            let (_, output) = draw(&mut shelf, &context, &[], window(crate::SIZE));
            // 差し込み口のものは、画面の上の端から切り抜いて描く。
            let on_shelf = output.shapes.iter().filter(|clipped| {
                clipped.clip_rect.top() > 0.0
                    && matches!(&clipped.shape, egui::Shape::Text(text) if text.galley.text() == "a")
            });
            assert_eq!(on_shelf.count(), 0);
            shelf.slot.skip(Duration::from_millis(150));
        }
        assert_eq!(shelf.slot.inserted(), Some(0));
    }

    /// 組のゲームの棚での場所と、選ぶ画面での `disc` 枚目の場所。
    fn set_places(shelf: &mut Shelf, context: &egui::Context, disc: usize) -> [Pos2; 2] {
        let [width, height] = crate::SIZE;
        let list = Rect::from_min_size(Pos2::ZERO, vec2(width, height - console::HEIGHT));
        let cartridge = &shelf.cartridges[0];
        let (count, size) = (cartridge.files.count(), cartridge.size().x);
        let picked = disc_picker::tests::place(list, count, size, disc);
        [place(shelf, context, 0).center(), picked.center()]
    }

    /// 動きの続きを、終わりまで進める。始めるゲームがあれば返す。
    fn finish(shelf: &mut Shelf, context: &egui::Context) -> Option<Request> {
        let mut chosen = None;
        for _ in 0..30 {
            shelf.slot.skip(Duration::from_millis(150));
            chosen = frame(shelf, context, &[], &[]).or(chosen);
        }
        chosen
    }

    #[test]
    fn a_disc_of_a_set_is_chosen_before_it_is_inserted() {
        let folder = TestFolder::new();
        let names = ["G (Disc 1)", "G (Disc 2)", "G (Disc 3)", "G (Disc 4)"];
        let mut shelf = shelf_of_discs(&folder, &names);
        let context = egui::Context::default();
        settle(&mut shelf, &context, crate::SIZE);
        let [set, third] = set_places(&mut shelf, &context, 2);
        let is_open = |shelf: &Shelf| shelf.picking.as_ref().is_some_and(DiscPicker::is_open);

        assert_eq!(click(&mut shelf, &context, set), None);
        assert!(is_open(&shelf) && !shelf.slot.is_busy());
        wait(&context);
        click(&mut shelf, &context, third);
        assert!(!is_open(&shelf) && shelf.slot.is_busy());
        assert_eq!(shelf.launch.unwrap().center().x, third.x);
        assert_eq!(finish(&mut shelf, &context), None);
        assert_eq!(shelf.slot.inserted(), Some(0));
        assert_eq!(shelf.cartridges[0].files.inserted(), 2);

        // 差さっているものを選ぶと、そのディスクで始まる。
        wait(&context);
        shelf.picking = None;
        click(&mut shelf, &context, set);
        assert!(is_open(&shelf));
        wait(&context);
        click(&mut shelf, &context, third);
        let game = folder.path().join("G (Disc 1).cue");
        assert_eq!(
            finish(&mut shelf, &context),
            Some(Request::Open(game.clone()))
        );
        assert_eq!(shelf.files(&game).inserted(), 2);
    }

    #[test]
    fn an_inserted_disc_is_replaced_by_another_one() {
        let folder = TestFolder::new();
        let mut shelf = shelf_of_discs(&folder, &["G (Disc 1)", "G (Disc 2)"]);
        let context = egui::Context::default();
        settle(&mut shelf, &context, crate::SIZE);
        shelf.slot = Slot::new(Some(0));
        // 決めるボタンで開き、右を選んで決める。
        frame(&mut shelf, &context, &[Button::East], &[]);
        assert!(shelf.has_popup());
        frame(&mut shelf, &context, &[Button::Right], &[]);
        frame(&mut shelf, &context, &[Button::East], &[]);
        // 前のディスクが抜けるまでは、選ぶ画面に置いておく。
        assert!(shelf.slot.is_leaving() && shelf.picking.is_some());
        assert_eq!(finish(&mut shelf, &context), None);
        assert_eq!(shelf.slot.inserted(), Some(0));
        assert_eq!(shelf.cartridges[0].files.inserted(), 1);
        assert!(shelf.launch.is_none());
    }

    #[test]
    fn the_discs_are_closed_without_inserting() {
        let folder = TestFolder::new();
        let mut shelf = shelf_of_discs(&folder, &["G (Disc 1)", "G (Disc 2)"]);
        let context = egui::Context::default();
        settle(&mut shelf, &context, crate::SIZE);
        let [set, _] = set_places(&mut shelf, &context, 0);
        for way in 0..3 {
            wait(&context);
            click(&mut shelf, &context, set);
            assert!(shelf.has_popup(), "{way}");
            wait(&context);
            match way {
                0 => drop(click(&mut shelf, &context, pos2(10.0, 10.0))),
                1 => drop(frame(&mut shelf, &context, &[Button::South], &[])),
                _ => {
                    let escape = key(Key::Escape, Modifiers::NONE);
                    frame(&mut shelf, &context, &[], &[escape]);
                }
            }
            assert!(!shelf.has_popup() && !shelf.slot.is_busy(), "{way}");
        }
        assert_eq!(shelf.slot.inserted(), None);
    }

    /// 続けて押した2回目は、選ぶ画面に当たっても、選んだことにも閉じたことにもしない。
    #[test]
    fn a_double_click_on_a_set_only_opens_the_discs() {
        let folder = TestFolder::new();
        let mut shelf = shelf_of_discs(&folder, &["G (Disc 1)", "G (Disc 2)"]);
        let context = egui::Context::default();
        settle(&mut shelf, &context, crate::SIZE);
        let [set, second] = set_places(&mut shelf, &context, 1);
        // 2回目が、背景に当たるときと、ディスクに当たるとき。
        for again in [set, second] {
            wait(&context);
            shelf.picking = None;
            click(&mut shelf, &context, set);
            click(&mut shelf, &context, again);
            assert!(shelf.has_popup() && !shelf.slot.is_busy(), "{again}");
        }
    }

    #[test]
    fn dragging_over_the_discs_does_not_move_the_list() {
        let folder = TestFolder::new();
        put_games(&folder, (10..40).map(|index| format!("H{index}.cue")));
        let mut shelf = shelf_of_discs(&folder, &["G (Disc 1)", "G (Disc 2)"]);
        let context = egui::Context::default();
        crate::font::install(&context);
        settle(&mut shelf, &context, crate::SIZE);
        let [set, disc] = set_places(&mut shelf, &context, 0);
        // 棚の組に添えた、枚数の印の場所。
        let mark = |shelf: &mut Shelf| {
            let output = settle(shelf, &context, crate::SIZE);
            card_place(&output, "2").map(|place| place.center())
        };
        let drag = |shelf: &mut Shelf, from: Pos2| {
            let [moved, press, _] = click_events(from, PointerButton::Primary);
            frame(shelf, &context, &[], &[moved]);
            frame(shelf, &context, &[], &[press]);
            let mut at = from;
            for _ in 0..10 {
                at.y -= 8.0;
                frame(shelf, &context, &[], &[Event::PointerMoved(at)]);
            }
            let [_, _, release] = click_events(at, PointerButton::Primary);
            frame(shelf, &context, &[], &[release]);
        };
        let before = mark(&mut shelf);
        assert!(before.is_some());
        click(&mut shelf, &context, set);
        for from in [pos2(60.0, 560.0), disc] {
            drag(&mut shelf, from);
            assert!(shelf.has_popup(), "{from}");
            assert_eq!(mark(&mut shelf), before, "{from}");
        }
        // 選ぶ画面が無ければ、同じ動かし方で動く。
        shelf.picking = None;
        drag(&mut shelf, pos2(60.0, 560.0));
        assert_ne!(mark(&mut shelf), before);
    }

    #[test]
    fn a_disc_is_inserted_instead_of_another_game() {
        let folder = TestFolder::new();
        let mut shelf = shelf_of_discs(&folder, &["G (Disc 1)", "G (Disc 2)", "Y"]);
        let context = egui::Context::default();
        settle(&mut shelf, &context, crate::SIZE);
        shelf.slot = Slot::new(Some(1));
        let [set, second] = set_places(&mut shelf, &context, 1);
        click(&mut shelf, &context, set);
        wait(&context);
        click(&mut shelf, &context, second);
        // 前のゲームが抜けるまでは、選ぶ画面に置いておく。
        assert!(shelf.slot.is_leaving() && !shelf.has_popup());
        assert!(shelf.picking.as_ref().is_some_and(DiscPicker::is_chosen));
        assert_eq!(finish(&mut shelf, &context), None);
        assert_eq!(shelf.slot.inserted(), Some(0));
        assert_eq!(shelf.cartridges[0].files.inserted(), 1);
    }

    #[test]
    fn the_discs_are_closed_by_reloading_or_the_power() {
        let folder = TestFolder::new();
        let mut shelf = shelf_of_discs(&folder, &["G (Disc 1)", "G (Disc 2)", "Y"]);
        let context = egui::Context::default();
        settle(&mut shelf, &context, crate::SIZE);
        let [set, _] = set_places(&mut shelf, &context, 0);
        click(&mut shelf, &context, set);
        assert!(shelf.has_popup());
        shelf.load(folder.path()).unwrap();
        assert!(shelf.picking.is_none());

        // 電源を入れたら、選んでいたものではなく、差さっているもので始まる。
        shelf.slot = Slot::new(Some(1));
        wait(&context);
        click(&mut shelf, &context, set);
        assert!(shelf.has_popup());
        shelf.slot.press_power();
        frame(&mut shelf, &context, &[], &[]);
        assert!(!shelf.has_popup());
        let game = folder.path().join("Y.cue");
        assert_eq!(finish(&mut shelf, &context), Some(Request::Open(game)));
    }

    /// 「つづきから」は、選ぶ画面を出さず、前に遊んだときのディスクで始める。
    #[test]
    fn a_set_is_continued_without_choosing() {
        let folder = TestFolder::new();
        let mut shelf = shelf_of_discs(&folder, &["G (Disc 1)", "G (Disc 2)", "Y"]);
        let context = egui::Context::default();
        settle(&mut shelf, &context, crate::SIZE);
        let [one, two] = [1, 2].map(|disc| folder.path().join(format!("G (Disc {disc}).cue")));
        shelf.remember_disc(&shelf.files(&two)).unwrap();
        // 差しただけのディスクは、別のゲームを差したら使わない。差さっていれば、そのまま始める。
        for (inserted, disc, expected) in [(None, 1, 1), (Some(1), 0, 1), (Some(0), 0, 0)] {
            wait(&context);
            shelf.slot = Slot::new(inserted);
            shelf.cartridges[0].files.insert(disc);
            let button = pos2(250.0, FEATURED_HEIGHT / 2.0 + 20.0);
            click(&mut shelf, &context, button);
            assert!(shelf.picking.is_none());
            let request = finish(&mut shelf, &context);
            assert_eq!(request, Some(Request::Open(one.clone())), "{inserted:?}");
            assert_eq!(shelf.files(&one).inserted(), expected, "{inserted:?}");
        }
    }

    /// 重ねた画面を出している間は、上のボタンの所を押しても、始まらない。
    #[test]
    fn the_button_is_not_used_behind_other_screens() {
        let folder = TestFolder::new();
        put_games(&folder, ["a.gb", "b.gb"].map(str::to_owned));
        let context = egui::Context::default();
        crate::font::install(&context);
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        let output = settle(&mut shelf, &context, crate::SIZE);
        let button = text_place(&output, text!("shelf.start")).unwrap().center();
        frame(&mut shelf, &context, &[Button::West], &[]);
        assert!(shelf.details.is_some());
        click(&mut shelf, &context, button);
        assert_eq!((shelf.details.is_some(), shelf.inserting()), (false, None));
        frame(&mut shelf, &context, &[Button::North], &[]);
        assert!(shelf.is_customizing());
        click(&mut shelf, &context, button);
        assert_eq!(shelf.inserting(), None);
    }

    #[test]
    fn the_name_under_the_mouse_is_shown() {
        let folder = TestFolder::new();
        put_games(&folder, ["a.gb", "b.gb"].map(str::to_owned));
        let context = egui::Context::default();
        crate::font::install(&context);
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        let place = place(&mut shelf, &context, 1);
        // 札は、カセットの下の端にある。
        let is_tagged = |shelf: &mut Shelf| {
            let output = settle(shelf, &context, crate::SIZE);
            let name = text_place(&output, "b").unwrap();
            (name.center().y - place.bottom()).abs() < NAME_HEIGHT
        };
        assert!(!is_tagged(&mut shelf));
        frame(
            &mut shelf,
            &context,
            &[],
            &[Event::PointerMoved(place.center())],
        );
        assert!(is_tagged(&mut shelf));
        frame(&mut shelf, &context, &[], &[Event::PointerGone]);
        assert!(!is_tagged(&mut shelf));
    }

    #[test]
    fn the_chosen_picture_is_shown_when_the_last_screen_is_blank() {
        let folder = TestFolder::new();
        let game = folder.path().join("a.gb");
        fs::write(&game, "").unwrap();
        let data = folder.path().join("data");
        let screen = labels::path(&data.join("labels"), "gb", &game);
        fs::create_dir_all(screen.parent().unwrap()).unwrap();
        fs::write(&screen, "").unwrap();
        let picture = folder.path().join("絵.png");
        let pixels = [1, 2, 3, 255].repeat(6);
        fs::write(&picture, labels::encode(3, 2, &pixels).unwrap()).unwrap();

        let mut shelf = Shelf::new(&data);
        shelf.load(folder.path()).unwrap();
        let context = egui::Context::default();
        let shown = |shelf: &mut Shelf| {
            shelf.load_last_screen(0, &context);
            match &shelf.cartridges[0].last_screen {
                Picture::Ready([picture, _]) => Some(picture.size()),
                Picture::Waiting | Picture::None => None,
            }
        };
        assert_eq!(shown(&mut shelf), None);
        // 画像を変えたら、読み直す。
        shelf.customize();
        shelf.set_picture(&picture).unwrap();
        assert_eq!(shown(&mut shelf), Some([3, 2]));
        shelf.change_cover(covers::remove).unwrap();
        assert_eq!(shown(&mut shelf), None);
        // 画面が映っていれば、そちらを出す。
        shelf.set_picture(&picture).unwrap();
        fs::write(&screen, labels::encode(2, 1, &[9; 8]).unwrap()).unwrap();
        shelf.load(folder.path()).unwrap();
        assert_eq!(shown(&mut shelf), Some([960, 480]));
    }

    #[test]
    fn clicked_cartridges_are_inserted() {
        let folder = TestFolder::new();
        for name in ["a.gb", "b.gb", "c.gb"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        for index in 0..3 {
            let mut shelf = Shelf::default();
            shelf.load(folder.path()).unwrap();
            let context = egui::Context::default();
            let at = place(&mut shelf, &context, index).center();
            assert_eq!(click(&mut shelf, &context, at), None);
            assert_eq!(shelf.inserting(), Some(index));
            assert_eq!(shelf.selected, index);
        }
    }

    #[test]
    fn an_inserted_cartridge_is_only_selected_by_the_first_click() {
        let folder = TestFolder::new();
        for name in ["a.gb", "b.gb"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        shelf.slot = Slot::new(Some(1));
        let context = egui::Context::default();
        let at = place(&mut shelf, &context, 1).center();
        assert_eq!(click(&mut shelf, &context, at), None);
        assert_eq!((shelf.selected, shelf.inserting()), (1, None));
        assert_eq!(click(&mut shelf, &context, at), None);
        assert_eq!(shelf.inserting(), Some(1));
    }

    #[test]
    fn the_power_button_opens_the_inserted_game() {
        let folder = TestFolder::new();
        for name in ["a.gb", "b.gb"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        let context = egui::Context::default();
        let power = console().power();
        // 何も差さっていなければ、始まらない。
        assert_eq!(click(&mut shelf, &context, power), None);
        assert_eq!(shelf.inserting(), None);
        shelf.choose(1);
        shelf.slot.skip(Duration::from_secs(5));
        assert_eq!(click(&mut shelf, &context, power), None);
        // 選んでいるものではなく、差さっているものが始まる。
        assert_eq!((shelf.selected, shelf.inserting()), (0, Some(1)));
        shelf.slot.skip(Duration::from_secs(5));
        let game = folder.path().join("b.gb");
        let mut request = None;
        let _ = context.run(RawInput::default(), |context| {
            request = shelf.show(context, Buttons::default());
        });
        assert_eq!(request, Some(Request::Open(game)));
        assert_eq!(shelf.inserting(), None);
    }

    #[test]
    fn the_console_button_opens_the_settings() {
        let folder = TestFolder::new();
        fs::write(folder.path().join("a.gb"), "").unwrap();
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        let context = egui::Context::default();
        let at = console().button(0);
        assert_eq!(click(&mut shelf, &context, at), Some(Request::Settings));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn the_console_button_opens_the_videos() {
        let folder = TestFolder::new();
        fs::write(folder.path().join("a.gb"), "").unwrap();
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        let context = egui::Context::default();
        let at = console().button(1);
        assert_eq!(click(&mut shelf, &context, at), Some(Request::Videos));
    }

    #[test]
    fn console_buttons_do_nothing_after_the_power_is_on() {
        let folder = TestFolder::new();
        fs::write(folder.path().join("a.gb"), "").unwrap();
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        shelf.slot = Slot::new(Some(0));
        let context = egui::Context::default();
        assert_eq!(click(&mut shelf, &context, console().power()), None);
        assert!(shelf.is_on());
        for index in 0..3 {
            let at = console().button(index);
            assert_eq!(click(&mut shelf, &context, at), None, "{index}");
            assert!(shelf.is_on() && !shelf.is_customizing());
        }
    }

    #[test]
    fn moving_cartridges_do_not_fill_the_font_texture() {
        let folder = TestFolder::new();
        for name in ["冒険の書と竜の城.gb", "星空レーシング.gba"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        let mut shelf = Shelf::default();
        shelf.load(folder.path()).unwrap();
        let context = egui::Context::default();
        crate::font::install(&context);
        let mut sizes = Vec::new();
        for index in 0..12 {
            shelf.choose(index % 2);
            while shelf.slot.is_busy() {
                let raw = RawInput {
                    screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(820.0, 740.0))),
                    // 文字の絵の置き場が、いっぱいになって作り直されないようにする。
                    max_texture_side: Some(16 * 1024),
                    ..Default::default()
                };
                let _ = context.run(raw, |context| {
                    shelf.show(context, Buttons::default());
                });
                shelf.slot.skip(Duration::from_millis(17));
            }
            sizes.push(context.fonts(|fonts| fonts.font_image_size()));
        }
        assert!(sizes[2..].iter().all(|size| *size == sizes[2]), "{sizes:?}");
    }

    #[test]
    fn an_empty_folder_is_not_a_failure() {
        let folder = TestFolder::new();
        let mut shelf = Shelf::default();
        assert!(shelf.load(&folder.path().join("無い")).is_err());
        assert!(shelf.failed_at.is_some() && !shelf.needs_retry());
        shelf.expire_failure();
        assert!(shelf.needs_retry());
        shelf.load(folder.path()).unwrap();
        assert!(shelf.failed_at.is_none() && !shelf.needs_retry());
    }

    #[test]
    fn pictures_are_cropped_in_the_middle() {
        let wide = cropped(vec2(200.0, 100.0), vec2(50.0, 50.0));
        assert_eq!(wide, Rect::from_min_max(pos2(0.25, 0.0), pos2(0.75, 1.0)));
        let same = cropped(vec2(200.0, 100.0), vec2(20.0, 10.0));
        assert_eq!(same, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)));
    }

    /// `names` のディスクだけがある棚。
    fn shelf_of_discs(folder: &TestFolder, names: &[&str]) -> Shelf {
        for name in names {
            fs::write(folder.path().join(format!("{name}.cue")), "").unwrap();
        }
        let mut shelf = Shelf::new(&folder.path().join("data"));
        shelf.load(folder.path()).unwrap();
        shelf
    }

    /// 棚に出る名前と、ディスクの数。
    fn sets(shelf: &Shelf) -> Vec<(&str, usize)> {
        let cartridges = shelf.cartridges.iter();
        cartridges
            .map(|cartridge| (cartridge.name(), cartridge.files.count()))
            .collect()
    }

    #[test]
    fn discs_of_a_game_are_in_one_row() {
        let folder = TestFolder::new();
        let shelf = shelf_of_discs(&folder, &["A", "G (Disc 2)", "G (Disc 1)"]);
        assert_eq!(sets(&shelf), [("A", 1), ("G", 2)]);
        // どのディスクを開いても、1枚目のゲームとして始める。
        let [one, two] = [1, 2].map(|disc| folder.path().join(format!("G (Disc {disc}).cue")));
        for (game, inserted) in [(&one, 0), (&two, 1)] {
            let files = shelf.files(game);
            assert_eq!((files.first(), files.inserted()), (one.as_path(), inserted));
        }
        // カセットは、同じような名前でもまとめない。
        for disc in [1, 2] {
            fs::write(folder.path().join(format!("B (Disc {disc}).gba")), "").unwrap();
        }
        let mut shelf = shelf;
        shelf.load(folder.path()).unwrap();
        assert_eq!(shelf.cartridges.len(), 4);
    }

    #[test]
    fn discs_are_added_and_removed_while_changing_the_look() {
        let folder = TestFolder::new();
        let mut shelf = shelf_of_discs(&folder, &["SLPS-1", "SLPS-2", "SLPS-3"]);
        fs::write(folder.path().join("a.gb"), "").unwrap();
        shelf.load(folder.path()).unwrap();
        let context = egui::Context::default();
        shelf.selected = 2;
        frame(&mut shelf, &context, &[Button::North], &[]);
        assert_eq!(shelf.customizing.as_ref().unwrap().cartridge, 2);
        for _ in 0..3 {
            frame(&mut shelf, &context, &[Button::Down], &[]);
        }
        // 一覧を出して、2つ目に出ている「SLPS-3」を足す。
        for button in [Button::East, Button::Down, Button::East] {
            assert_eq!(frame(&mut shelf, &context, &[button], &[]), None);
        }
        let expected = [("a", 1), ("SLPS-1", 1), ("SLPS-2", 2)];
        assert_eq!(sets(&shelf), expected);
        // 棚の数が減っても、同じゲームの見た目を変え続ける。
        assert_eq!(shelf.customizing.as_ref().unwrap().cartridge, 2);
        shelf.load(folder.path()).unwrap();
        assert_eq!(sets(&shelf), expected);

        shelf.selected = 2;
        frame(&mut shelf, &context, &[Button::North], &[]);
        for _ in 0..3 {
            frame(&mut shelf, &context, &[Button::Down], &[]);
        }
        frame(&mut shelf, &context, &[Button::East], &[]);
        let expected = [("a", 1), ("SLPS-1", 1), ("SLPS-2", 1), ("SLPS-3", 1)];
        assert_eq!(sets(&shelf), expected);
        shelf.load(folder.path()).unwrap();
        assert_eq!(sets(&shelf), expected);
    }

    #[test]
    fn changed_sets_are_the_same_after_reloading() {
        let folder = TestFolder::new();
        let mut shelf = shelf_of_discs(
            &folder,
            &["B", "G (Disc 1)", "G (Disc 2)", "G [Disc 2]", "X"],
        );
        fs::write(folder.path().join("a.gb"), "").unwrap();
        shelf.load(folder.path()).unwrap();
        assert_eq!(shelf.cartridges.len(), 6);
        let context = egui::Context::default();
        for index in 0..shelf.cartridges.len() {
            shelf.load_label(index, &context);
        }
        let [other, x] = ["G [Disc 2].cue", "X.cue"].map(|name| folder.path().join(name));
        let set_discs = |shelf: &mut Shelf, others| {
            let index = shelf.position(&x).unwrap();
            shelf.set_discs(index, others).unwrap();
            assert_eq!(shelf.cartridges[shelf.selected].path(), x);
        };
        // 重なっていた2枚目が無くなると、残りが組になる。
        set_discs(&mut shelf, vec![other]);
        let expected = [("a", 1), ("B", 1), ("G", 2), ("X", 2)];
        assert_eq!(sets(&shelf), expected);
        shelf.load(folder.path()).unwrap();
        assert_eq!(sets(&shelf), expected);

        for index in 0..shelf.cartridges.len() {
            shelf.load_label(index, &context);
        }
        set_discs(&mut shelf, Vec::new());
        let expected = [
            ("a", 1),
            ("B", 1),
            ("G (Disc 1)", 1),
            ("G (Disc 2)", 1),
            ("G [Disc 2]", 1),
            ("X", 1),
        ];
        assert_eq!(sets(&shelf), expected);
        // 変わらないカセットの絵は、読み直さない。
        let is_waiting = |cartridge: &Cartridge| matches!(cartridge.label, Picture::Waiting);
        let waiting: Vec<_> = shelf.cartridges.iter().map(is_waiting).collect();
        assert_eq!(waiting, [false, false, true, true, true, true]);
        shelf.load(folder.path()).unwrap();
        assert_eq!(sets(&shelf), expected);
    }

    #[test]
    fn files_named_by_serial_show_the_title() {
        let folder = TestFolder::new();
        let title = "チョロQワンダフォー!";
        let mut shelf = shelf_of_discs(&folder, &["SLPS-02205", "SLPS-99999"]);
        assert_eq!(sets(&shelf), [(title, 1), ("SLPS-99999", 1)]);

        // 開いて閉じるだけでは、自分で付けた名前にならない。
        let context = egui::Context::default();
        frame(&mut shelf, &context, &[Button::North], &[]);
        frame(&mut shelf, &context, &[], &[]);
        shelf.close_screens().unwrap();
        assert!(shelf.cartridges[0].look.name.is_none());

        // 自分で付けた名前を優先する。
        shelf.cartridges[0].look.name = Some("Q".to_owned());
        assert_eq!(sets(&shelf)[0], ("Q", 1));
    }

    #[test]
    fn a_set_named_by_serial_shows_the_title_of_the_first_disc() {
        let folder = TestFolder::new();
        let mut shelf = shelf_of_discs(&folder, &["SLPS-01919", "SLPS-01920"]);
        // 自分で選ばなくても、題名で組になる。
        assert_eq!(shelf.cartridges.len(), 1);
        assert_eq!(shelf.cartridges[0].files.count(), 2);
        // 外したものは、別に並ぶ。
        shelf.set_discs(0, Vec::new()).unwrap();
        let apart = [("To Heart", 1), ("To Heart（ディスク2）", 1)];
        assert_eq!(sets(&shelf), apart);
        let second = folder.path().join("SLPS-01920.cue");
        shelf.set_discs(0, vec![second]).unwrap();
        assert_eq!(sets(&shelf), [("To Heart", 2)]);
    }

    #[test]
    fn the_inserted_disc_is_kept_when_the_set_is_changed() {
        let folder = TestFolder::new();
        let mut shelf = shelf_of_discs(&folder, &["G (Disc 1)", "G (Disc 2)", "Y"]);
        let [one, two, y] =
            ["G (Disc 1).cue", "G (Disc 2).cue", "Y.cue"].map(|name| folder.path().join(name));
        shelf.remember_disc(&shelf.files(&two)).unwrap();
        // 入れていたディスクを外したときだけ、1枚目に戻る。
        for (others, inserted) in [(vec![two, y.clone()], 1), (vec![y], 0)] {
            shelf.set_discs(0, others).unwrap();
            assert_eq!(shelf.files(&one).inserted(), inserted);
            shelf.load(folder.path()).unwrap();
            assert_eq!(shelf.files(&one).inserted(), inserted);
        }
    }

    #[test]
    fn changing_discs_does_not_name_the_game() {
        let context = egui::Context::default();
        for (names, buttons, expected) in [
            // 「G」の2枚目を外す。
            (
                ["G (Disc 1)", "G (Disc 2)"],
                &[Button::East][..],
                [("G (Disc 1)", 1), ("G (Disc 2)", 1)].as_slice(),
            ),
            // 「G (Disc 1)」に「Y」を足す。
            (
                ["G (Disc 1)", "Y"],
                &[Button::East, Button::East],
                &[("G", 2)],
            ),
        ] {
            let folder = TestFolder::new();
            let mut shelf = shelf_of_discs(&folder, &names);
            frame(&mut shelf, &context, &[Button::North], &[]);
            for _ in 0..3 {
                frame(&mut shelf, &context, &[Button::Down], &[]);
            }
            for button in buttons {
                frame(&mut shelf, &context, &[*button], &[]);
            }
            frame(&mut shelf, &context, &[], &[]);
            shelf.close_screens().unwrap();
            assert_eq!(sets(&shelf), expected);
            assert!(shelf.cartridges[0].look.name.is_none());
            shelf.load(folder.path()).unwrap();
            assert_eq!(sets(&shelf), expected);
            assert!(shelf.cartridges[0].look.name.is_none());
        }
    }

    #[test]
    fn a_game_outside_the_shelf_has_its_label() {
        let folder = TestFolder::new();
        let game = folder.path().join("a.gb");
        let screen = labels::path(&folder.path().join("labels"), "gb", &game);
        fs::create_dir_all(screen.parent().unwrap()).unwrap();
        let picture = labels::encode(2, 2, &[1, 2, 3, 255].repeat(4)).unwrap();
        fs::write(&screen, picture).unwrap();
        // 置き場を選んでいない棚。
        let shelf = Shelf::new(folder.path());
        let context = egui::Context::default();
        let cartridge = shelf.playing(&GameFiles::single(game), &context).unwrap();
        assert!(matches!(cartridge.label, Picture::Ready(_)));
    }

    #[test]
    fn a_set_keeps_the_recent_game_inserted() {
        let folder = TestFolder::new();
        let labels = folder.path().join("data/labels");
        let game = folder.path().join("B.cue");
        let screen = labels::path(&labels, "ps1", &game);
        fs::create_dir_all(screen.parent().unwrap()).unwrap();
        fs::write(screen, "").unwrap();
        let mut shelf = shelf_of_discs(&folder, &["A", "B", "C"]);
        assert_eq!(sets(&shelf), [("B", 1), ("A", 1), ("C", 1)]);
        // 最後に遊んだ「B」が「A」の2枚目になると、差しておくものは無くなる。
        shelf.set_discs(1, vec![game]).unwrap();
        assert_eq!(sets(&shelf), [("A", 2), ("C", 1)]);
        assert_eq!((shelf.selected, shelf.slot.inserted()), (0, None));
        // 外すと、遊んだ日も元に戻る。
        shelf.set_discs(0, Vec::new()).unwrap();
        assert_eq!(sets(&shelf), [("B", 1), ("A", 1), ("C", 1)]);
        assert_eq!((shelf.selected, shelf.slot.inserted()), (1, Some(0)));
    }

    #[test]
    fn the_tool_is_told_every_disc_of_a_set() {
        let folder = TestFolder::new();
        let context = egui::Context::default();
        let (mut shelf, tool) = shelf_with_tool(&folder, &context);
        let game = put_game(&folder);
        fs::write(folder.path().join("A.cue"), "").unwrap();
        shelf.load(folder.path()).unwrap();
        let first = shelf.position(&folder.path().join("A.cue")).unwrap();
        shelf.set_discs(first, vec![game]).unwrap();
        shelf.load(folder.path()).unwrap();
        assert_eq!(shelf.cartridges.len(), 1);
        let line = tool.lines().pop().unwrap();
        for name in ["A", "GAME-1"] {
            assert!(line.contains(&format!(r#"{{"system":"ps1","name":"{name}"}}"#)));
        }
    }
}
