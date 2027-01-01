//! cartbox のアプリ。

mod assign;
mod board;
mod browse;
mod casing;
mod colors;
mod console;
mod controller;
mod controls;
mod covers;
mod customize;
mod details;
mod disc;
mod disc_mark;
mod disc_picker;
mod film;
mod folders;
mod font;
mod gamepads;
mod hints;
mod icons;
mod journal;
mod keeper;
mod labels;
mod locale;
mod log_view;
mod looks;
mod mapping;
mod marquee;
mod menu;
mod movie;
mod observer;
mod pacing;
mod page;
mod picker;
mod plays;
mod playtime;
mod popup;
mod preferences;
mod priority;
mod recording;
mod records;
mod scenery;
mod screens;
mod series;
mod session;
mod sets;
mod settings;
mod setup;
mod shelf;
mod shell;
mod slides;
mod slot;
mod speaker;
mod swap;
mod systems;
mod tilt;
mod tool;
mod trim;
mod videos;
mod volume;
mod widgets;
mod writer;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use assign::{Assign, Change};
use cartbox_core_api::{Button, Buttons, Input};
use cartbox_library::{BackupPlace, GamePlace, Places};
use cartbox_text::{Language, get, language, set_language, text};
use controls::{Controls, is_newly_pressed};
use eframe::egui::{self, Vec2, vec2};
use hints::{Cap, Hint};
use journal::{Journal, Kind};
use keeper::{Keeper, News};
use menu::{Look, Menu};
use observer::Observer;
use preferences::{Preferences, Section};
use recording::Recorder;
use screens::{Scene, Screens, Shown};
use series::Series;
use session::Session;
use sets::GameFiles;
use settings::Settings;
use setup::Setup;
use shelf::{Request, Shelf};
use tool::Added;
use trim::Trim;
use videos::Videos;
use volume::Volume;

/// 失敗を表示しておく時間。
const ERROR_DURATION: Duration = Duration::from_secs(5);
/// 変えた音量を表示しておく時間。
const VOLUME_DURATION: Duration = Duration::from_secs(1);
/// アプリを終えるときに、バックアップを写し終わるのを待つ長さ。残りは、次に起動したときに写る。
const LAST_BACKUP: Duration = Duration::from_secs(2);
/// したことを知らせる文字を、表示しておく時間。
const NOTICE_DURATION: Duration = Duration::from_secs(3);
/// ゲームを始めたときに、明るくなりきるまでの時間。
const APPEAR: Duration = Duration::from_millis(400);
/// 始めたときに、メニューの開き方を出しておく時間と、消えるのにかける時間。
const GUIDE_DURATION: Duration = Duration::from_millis(2300);
const GUIDE_FADE: Duration = Duration::from_millis(400);
/// 本体が無いときの、メニューの開き方の、下の端からの長さ。
const GUIDE_BOTTOM: f32 = 28.0;
/// 最初の大きさ。ゲームの画面と、その下のコントローラーが入る。
const SIZE: [f32; 2] = [820.0, 740.0];
/// これより狭いと、設定の画面で、名前と選ぶものが重なる。
const MIN_SIZE: [f32; 2] = [540.0, 420.0];
/// フル画面をやめてから、ウィンドウの大きさを変えられるようになるまでの時間。
const WINDOWED: Duration = Duration::from_secs(1);
/// ウィンドウを大きくするとき、ディスプレイの上下に残す長さ。
const DISPLAY_MARGIN: f32 = 80.0;
/// 遊んでいる間に、遊んだ時間を覚える間隔。
const PLAYTIME_INTERVAL: Duration = Duration::from_secs(60);
/// 棚を出している間に、ゲームパッドの操作を読む間隔。
const SHELF_INTERVAL: Duration = Duration::from_millis(33);
/// どの機種にもある、十字キーと、その名前のキー。
const DIRECTIONS: [(Button, &str); 4] = [
    (Button::Up, "direction.up"),
    (Button::Down, "direction.down"),
    (Button::Left, "direction.left"),
    (Button::Right, "direction.right"),
];
/// 棚が後ろにある間に、操作を読み捨て、置き場を読み直す間隔。
const BACKGROUND_INTERVAL: Duration = Duration::from_secs(1);

/// アプリを動かす。閉じるまで戻らない。
pub fn run() -> eframe::Result {
    set_language(locale::language());
    let path = std::env::args_os().nth(1);
    if path.as_ref().is_some_and(|path| path == "--replay") {
        let arguments: Vec<_> = std::env::args().skip(2).collect();
        if let Err(error) = recording::replay(&arguments) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let path = path.map(|path| absolute(path.into()));
    let mut app = App::new(folders::app());
    if let Some(data) = folders::app() {
        app.start_journal(&data);
        app.start_keeper();
        app.journal.catch_panics();
        app.shelf
            .connect_tool(&data.join("tools"), app.journal.clone());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(SIZE)
            .with_min_inner_size(MIN_SIZE)
            .with_fullscreen(app.settings.is_fullscreen)
            // 指定しないと、アプリに付けたアイコンが、egui のものに替わる。
            .with_icon(egui::IconData::default()),
        ..Default::default()
    };
    eframe::run_native(
        "cartbox",
        options,
        Box::new(move |context| {
            font::install(&context.egui_ctx);
            context.egui_ctx.set_theme(egui::Theme::Dark);
            if let Some(path) = path {
                app.open(&path);
            }
            Ok(Box::new(app))
        }),
    )
}

/// ラベルの場所は、ゲームの場所から決まる。起動したフォルダによって変わらないようにする。
fn absolute(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

#[derive(Default)]
struct App {
    /// 最初に画面を出すときに作る。
    controls: Option<Controls>,
    /// 前に棚で読んだボタン。押したままのものを、続けて数えないために使う。
    /// `None` のときは、次に読んだものを、前から押していたとみなす。
    held: Option<Buttons>,
    shelf: Shelf,
    session: Option<Session>,
    /// コントローラーの割り当てを変える画面。出している間は、ゲームを止める。
    assign: Option<Assign>,
    /// ラベルにする範囲を選ぶ画面。出している間は、ゲームを止める。
    trim: Option<Trim>,
    /// 初めて開いたときの画面。ゲームの置き場を選ぶまで、棚の代わりに出す。
    setup: Option<Setup>,
    /// 設定の画面。出している間は、ゲームを止める。
    preferences: Option<Preferences>,
    /// 遊んだものを動画にする画面。棚の代わりに出す。
    videos: Option<Videos>,
    /// 遊んでいる途中のメニュー。出している間は、ゲームを止める。
    menu: Option<Menu>,
    /// ゲームを始めた時刻。始めたときの案内が消えたら `None`。
    opened_at: Option<Instant>,
    /// 前に画面を更新したときに、フル画面だったか。
    was_fullscreen: bool,
    /// フル画面をやめた時刻。
    windowed_at: Option<Instant>,
    /// ゲームの形に合わせているウィンドウ。
    fitted: Option<Fitted>,
    /// 遊んでいるゲームのファイル。`session` があるときだけ使う。
    game: GameFiles,
    /// 遊んでいるゲームの、操作の記録。残せなければ `None`。
    recording: Option<PathBuf>,
    screens: Screens,
    volume: Volume,
    /// 音量を変えた時刻。
    volume_changed_at: Option<Instant>,
    /// したことを知らせる文字と、それを表示した時刻。
    notice: Option<(&'static str, Instant)>,
    /// このアプリのデータの置き場。
    data: Option<PathBuf>,
    /// 全機種のセーブとバックアップの置き場。
    places: Option<Places>,
    keeper: Option<Keeper>,
    /// バックアップを、選んだ場所に写せないことを知らせる文。写せるようになったら `None`。
    backup_trouble: Option<String>,
    /// 前に画面を更新したときに、手前にあったか。
    was_focused: bool,
    /// ゲームの置き場を OS の画面で開いた。ほかのアプリから戻るたびに、棚を読み直す。
    is_adding_games: bool,
    /// 棚を出すときに、置き場を読み直す。
    needs_reload: bool,
    /// カセットのラベルの置き場。
    labels: Option<PathBuf>,
    /// 設定のファイル。
    settings_file: Option<PathBuf>,
    settings: Settings,
    /// 記録に残した設定。変わったことを調べるために使う。
    logged_settings: Settings,
    /// 起きたことの記録。
    journal: Journal,
    /// 前に読んだ、遊んでいる間に押しているボタン。
    played_buttons: Buttons,
    /// 記録に残した音量と、ミュートしているか。
    logged_volume: (u8, bool),
    /// 遊び始めた時刻。
    started_at: Option<Instant>,
    /// 読み込み・保存・音の失敗と、それを表示した時刻。
    error: Option<(String, Instant)>,
    /// 記録に残した失敗の時刻。
    logged_error: Option<Instant>,
    /// 保存に失敗したため、閉じるのを止めた時刻。その説明を出している間は、次は止めない。
    close_refused: Option<Instant>,
}

/// ゲームの形に合わせているウィンドウ。
struct Fitted {
    /// 合わせる前の大きさ。表示の拡大率を変えても戻せるよう、等倍のときの長さで覚える。
    original: Vec2,
    /// 合わせたゲームの画面の大きさと、その下のコントローラーの高さ。
    game: (Vec2, f32),
}

impl App {
    /// `data` は、このアプリのデータの置き場。
    fn new(data: Option<PathBuf>) -> Self {
        let place = |name| data.as_ref().map(|data| data.join(name));
        let settings_file = place("settings.json");
        let mut app = Self {
            labels: place("labels"),
            shelf: data.as_deref().map(Shelf::new).unwrap_or_default(),
            settings: settings_file
                .as_deref()
                .map(Settings::load)
                .unwrap_or_default(),
            settings_file,
            data: data.clone(),
            ..Self::default()
        };
        app.set_places();
        // 置き場を読めないときの文から、選んだ言語にする。
        if let Some(language) = app.settings.language {
            set_language(language);
        }
        // 選ぶ画面を出せない OS では、棚で、ゲームの置き場をドラッグしてもらう。
        if picker::IS_AVAILABLE && app.data.is_some() && app.settings.games.is_none() {
            app.setup = Some(Setup::new());
        }
        app.logged_settings = app.settings.clone();
        app.logged_volume = (app.volume.shown_level(), app.volume.is_muted());
        app.shelf.set_view(app.settings.shelf.clone());
        app.shelf.set_disc_mark(app.settings.disc_mark);
        app.load_shelf();
        app
    }

    /// セーブとバックアップの置き場を、設定に合わせる。
    fn set_places(&mut self) {
        // 別々に選んだ場所が、同じになったとき。
        if self.settings.backups == self.settings.games {
            self.settings.backups = None;
        }
        let chosen = self.settings.backups.as_ref();
        let chosen = chosen.or(self.settings.games.as_ref()).cloned();
        self.places = self.data.as_ref().map(|data| Places {
            saves: folders::saves(data),
            backups: match &self.places {
                Some(places) => places.backups.with_chosen(chosen),
                None => BackupPlace::new(data.join("backups"), chosen),
            },
            earlier_roots: self.settings.earlier_games.clone(),
        });
        let is_inside = self.are_games_inside();
        self.shelf.set_places(self.places.clone(), is_inside);
        if self.keeper.is_some() {
            self.start_keeper();
        }
        self.set_videos_folder();
    }

    /// これから作る動画の置き場を、設定に合わせる。
    fn set_videos_folder(&mut self) {
        let folder = self.videos_folder(self.settings.videos.as_deref());
        if folder == self.videos_folder(None) {
            self.settings.videos = None;
        }
        if let (Some(videos), Some(folder)) = (&mut self.videos, folder) {
            videos.set_folder(folder);
        }
    }

    /// `chosen` を選んだときの、作った動画の置き場。選ばなければ、バックアップと同じ場所。
    fn videos_folder(&self, chosen: Option<&Path>) -> Option<PathBuf> {
        let backups = self.places.as_ref();
        let backups = backups.and_then(|places| places.backups.chosen());
        let place = chosen.or(backups).or(self.data.as_deref())?;
        Some(folders::videos(place))
    }

    /// ゲームの置き場が、このアプリのデータの中か。
    fn are_games_inside(&self) -> bool {
        let inside = self.data.as_deref().map(folders::games);
        inside.is_some() && inside == self.settings.games
    }

    /// バックアップの場所を、見張り始める。
    fn start_keeper(&mut self) {
        let places = self.places.clone();
        self.keeper = places.map(|places| Keeper::start(places.backups, places.saves));
        self.backup_trouble = None;
    }

    /// バックアップの場所を見張っていて、起きたことを知らせる。ディスクは遅いことがあるので、ここでは触らない。
    fn tell_backups(&mut self) {
        while let Some(news) = self.keeper.as_ref().and_then(Keeper::news) {
            let (kind, text) = match news {
                News::Lost => {
                    let places = self.places.as_ref();
                    let folder = places.and_then(|places| places.backups.chosen());
                    let folder = folder.unwrap_or(Path::new("")).display();
                    (Kind::Notice, text!("backup.lost", folder = folder))
                }
                News::Failed(path, error) => {
                    let path = path.display();
                    let text = text!("backup.not_sent", path = path, error = error);
                    (Kind::Error, text)
                }
                News::Sent => {
                    self.backup_trouble = None;
                    self.notice = Some((text!("backup.sent"), Instant::now()));
                    self.journal.write(Kind::Save, text!("backup.sent"));
                    continue;
                }
                News::Solved => {
                    self.backup_trouble = None;
                    continue;
                }
            };
            self.backup_trouble = Some(text.clone());
            // 棚では、見つからないことは、遊び始めるときに知らせる。
            let is_told = self.session.is_some() || kind == Kind::Error;
            if is_told && !self.is_confirming_close() {
                // 出したものは、あとで記録にも残る。
                self.report(text);
            } else {
                self.journal.write(kind, text);
            }
        }
    }

    /// 起きたことを、`data` の中のファイルに残し始める。
    fn start_journal(&mut self, data: &Path) {
        self.journal = Journal::open(&data.join("logs"));
        if let Some(folder) = &self.settings.games {
            let text = text!("log.folder", folder = folder.display());
            self.journal.write(Kind::Game, text);
        }
    }

    /// 前に呼んだあとの失敗を、記録に残す。
    fn log_error(&mut self) {
        if let Some((error, at)) = &self.error
            && self.logged_error.replace(*at) != Some(*at)
        {
            self.journal.write(Kind::Error, error.as_str());
        }
    }

    /// 変えた音量を、記録に残す。目盛りをなぞっている間は、離すまで待つ。
    fn log_volume(&mut self, context: &egui::Context) {
        let level = (self.volume.shown_level(), self.volume.is_muted());
        if level != self.logged_volume && !context.input(|input| input.pointer.any_down()) {
            self.logged_volume = level;
            self.journal.write(Kind::Action, self.volume.label());
        }
    }

    /// 遊んでいるゲームの終わりを、記録に残す。
    fn log_end(&mut self) {
        if let Some(started_at) = self.started_at.take() {
            let seconds = started_at.elapsed().as_secs();
            let name = self.shelf.name(self.game.first());
            let text = text!(
                "log.game_ended",
                name = name,
                minutes = seconds / 60,
                seconds = seconds % 60
            );
            self.journal.write(Kind::Game, text);
        }
    }

    /// 遊んでいる間に、新しく押されたボタンを、記録に残す。
    fn log_input(&mut self, input: &Input) {
        let buttons = all_buttons(input);
        let pressed = buttons.without(self.played_buttons);
        self.played_buttons = buttons;
        let own = systems::info(self.game.first()).map_or(&[][..], |system| system.buttons);
        let directions = DIRECTIONS.map(|(button, key)| (button, get(key)));
        let names = directions.iter().chain(own);
        for (_, name) in names.filter(|(button, _)| pressed.is_pressed(*button)) {
            self.journal.write(Kind::Action, *name);
        }
    }

    fn load_shelf(&mut self) {
        if let Some(folder) = &self.settings.games
            && let Err(error) = self.shelf.load(folder)
        {
            self.error = Some((error, Instant::now()));
        }
    }

    /// 置き場を読めなかったときは、ディスクがつながるまで、ときどき読み直す。
    fn retry_shelf(&mut self) {
        if self.shelf.needs_retry()
            && let Some(folder) = &self.settings.games
            && self.shelf.load(folder).is_ok()
        {
            self.error = None;
        }
    }

    /// カセットの置き場を変えて、覚えておく。
    fn choose_folder(&mut self, folder: PathBuf) {
        // 言語を決める前に、フォルダをドラッグしたとき。見せていた言語にする。
        if self.setup.take().is_some() && self.settings.language.is_none() {
            self.settings.language = Some(language());
        }
        self.settings.set_games(folder);
        self.set_places();
        self.close_videos();
        self.error = None;
        if let Err(error) = self.shelf.close_screens() {
            self.report(error);
        }
        self.load_shelf();
        self.save_settings();
    }

    /// 画面のコントローラーを出す・隠すを切り替えて、覚えておく。
    fn toggle_controller(&mut self) {
        let is_shown = !self.settings.is_controller_shown;
        self.settings.is_controller_shown = is_shown;
        let text = text!("notice.controller_hidden");
        self.notice = (!is_shown).then(|| (text, Instant::now()));
        self.save_settings();
    }

    fn save_settings(&mut self) {
        for change in self.settings.changes(&self.logged_settings) {
            self.journal.write(Kind::Action, change);
        }
        self.logged_settings = self.settings.clone();
        if let Some(path) = &self.settings_file
            && let Err(error) = self.settings.save(path)
        {
            self.report(text!("settings.not_saved", error = error));
        }
    }

    fn toggle_fullscreen(&self, context: &egui::Context) {
        let command = egui::ViewportCommand::Fullscreen(!is_fullscreen(context));
        context.send_viewport_cmd(command);
    }

    /// フル画面にしたか、やめたことを覚えておく。緑のボタンなど、OS の操作で変えたときも同じ。
    fn follow_fullscreen(&mut self, context: &egui::Context) {
        let is_fullscreen = is_fullscreen(context);
        if self.was_fullscreen == is_fullscreen {
            return;
        }
        self.was_fullscreen = is_fullscreen;
        self.windowed_at = (!is_fullscreen).then(Instant::now);
        self.settings.is_fullscreen = is_fullscreen;
        self.save_settings();
    }

    /// 画面だけを出すときは、すき間ができないように、ウィンドウをゲームの形に合わせる。
    /// 本体を出すときと、棚に戻ったときは、元の大きさに戻す。
    fn fit_window(&mut self, context: &egui::Context) {
        if self.was_fullscreen {
            return;
        }
        // フル画面から戻る動きの途中では、大きさを変えられない。
        if let Some(windowed_at) = self.windowed_at {
            let rest = WINDOWED.saturating_sub(windowed_at.elapsed());
            if !rest.is_zero() {
                context.request_repaint_after(rest);
                return;
            }
            self.windowed_at = None;
        }
        let game = if self.session.is_some() && self.settings.is_bare {
            // まだ何も映っていなければ、映るまで待つ。
            let Some(shape) = self.screens.shape() else {
                return;
            };
            Some((shape, self.controller_height()))
        } else {
            None
        };
        if self.fitted.as_ref().map(|fitted| fitted.game) == game {
            return;
        }
        let zoom = context.zoom_factor();
        let current = context.content_rect().size();
        let original = self
            .fitted
            .as_ref()
            .map_or(current, |fitted| fitted.original / zoom);
        let size = game.map_or(original, |(shape, below)| {
            let below = vec2(0.0, below);
            let display = context.input(|input| input.viewport().monitor_size);
            let largest = display.unwrap_or(original) - vec2(0.0, DISPLAY_MARGIN);
            let density = context.pixels_per_point();
            let size =
                screens::window_size(shape, original - below, largest - below, density) + below;
            size.max(MIN_SIZE.into())
        });
        context.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        self.fitted = game.map(|game| Fitted {
            original: original * zoom,
            game,
        });
    }

    /// 失敗を知らせる。閉じるのを止めた説明は、消さない。
    fn report(&mut self, error: String) {
        if !self.is_confirming_close() {
            self.error = Some((error, Instant::now()));
        }
    }

    /// 失敗したときは、遊んでいるゲームをそのまま残す。
    fn open(&mut self, path: &Path) {
        let files = self.shelf.files(path);
        match self.try_open(&files) {
            Ok(session) => {
                self.log_end();
                self.session = Some(session);
                self.game = files;
                self.started_at = Some(Instant::now());
                self.played_buttons = Buttons::default();
                let system = systems::info(path).map_or("", |system| get(system.name));
                let details = vec![system.to_owned(), self.game.first().display().to_string()];
                let text = text!("log.game_started", name = self.shelf.name(path));
                self.journal.write_with(Kind::Game, text, details);
                if self.game.count() > 1 {
                    self.remember_disc();
                }
                self.screens = Screens::default();
                self.assign = None;
                self.trim = None;
                self.preferences = None;
                self.close_videos();
                self.menu = None;
                self.opened_at = Some(Instant::now());
                self.error = None;
                self.close_refused = None;
                if let Some(text) = self.backup_trouble.clone() {
                    self.report(text);
                }
                if let Err(error) = self.shelf.close_screens() {
                    self.report(error);
                }
            }
            Err(error) => {
                let text = text!("log.game_not_started", name = self.shelf.name(path));
                let details = vec![path.display().to_string()];
                self.journal.write_with(Kind::Error, text, details);
                self.report(error);
            }
        }
    }

    fn try_open(&mut self, files: &GameFiles) -> Result<Session, String> {
        // 同じゲームを開き直すこともあるので、読み込む前に、止めて保存する。
        // 読み込めなかったときは、次の画面の更新で、また進み始める。
        if let Some(session) = &mut self.session {
            session.stop();
            session.flush().map_err(|error| error.to_string())?;
            self.save_label();
        }
        let places = self.places.as_ref();
        let places = places.ok_or(text!("save.no_folder"))?;
        let (core, saves) = systems::open(files, self.settings.games.as_deref(), places)?;
        let recorded = self
            .plays_folders(files.first())
            .first()
            .map(|folder| plays::create(folder, |path| Recorder::new(path, files, core.as_ref())));
        let (recorded, recording_error) = match recorded.transpose() {
            Ok(recorded) => (recorded, None),
            Err(error) => {
                let text = text!("log.recording_not_made", error = error);
                self.journal.write(Kind::Notice, text);
                (None, Some(text!("video.not_recorded", error = error)))
            }
        };
        let (recording, recorder) = recorded.unzip();
        self.recording = recording;
        let observer = Observer::new(self.journal.clone(), recorder);
        let session = Session::new(core, saves, observer);
        session.game().recording_error = recording_error;
        Ok(session)
    }

    /// `game` のプレイの記録のフォルダ。新しい記録は、最初のものに置く。無ければ、残せない。
    fn plays_folders(&self, game: &Path) -> Vec<PathBuf> {
        let (Some(system), Some(data)) = (systems::info(game), &self.data) else {
            return Vec::new();
        };
        let place = GamePlace {
            system: system.id,
            root: self.settings.games.as_deref(),
            file: game,
        };
        place.folders_in(&folders::plays(data), &self.settings.earlier_games)
    }

    /// 組のどのディスクから始めたものも含む、プレイの記録のフォルダ。1枚目のディスクのものが先。
    fn plays_folders_of_set(&self, files: &GameFiles) -> Vec<PathBuf> {
        let folders = files.iter().flat_map(|disc| self.plays_folders(disc));
        let mut seen = HashSet::new();
        folders
            .filter(|folder| seen.insert(folder.clone()))
            .collect()
    }

    /// 遊んだものを動画にする画面を出す。
    fn open_videos(&mut self) {
        let Some(folder) = self.videos_folder(self.settings.videos.as_deref()) else {
            return;
        };
        let games = self.shelf.all_files().filter_map(|(name, files)| {
            Some(videos::Game {
                name: name.to_owned(),
                files: files.clone(),
                series: Series::load(&self.plays_folders_of_set(files))?,
            })
        });
        let minutes = self.settings.video_minutes();
        let is_disconnected = self.shelf.is_disconnected();
        let videos = Videos::new(games.collect(), minutes, folder, is_disconnected);
        self.videos = Some(videos);
        // 開くのに押したボタンを、画面で押したことにしない。
        self.held = None;
    }

    /// 作り終えた動画があれば受け取る。ほかの画面を出している間も呼ぶ。
    fn receive_video(&mut self) {
        let change = self.videos.as_mut().and_then(Videos::receive);
        if let Some(videos::Change::Report(error)) = change {
            self.report(error);
        }
    }

    /// 遊んだものを動画にする画面を閉じる。作っている途中なら、やめる。
    fn close_videos(&mut self) {
        self.receive_video();
        self.videos = None;
    }

    /// 遊んだものを動画にする画面を出し、選ばれたことをする。
    fn show_videos(&mut self, context: &egui::Context) {
        let is_focused = context.input(|input| input.focused);
        let pressed = self.read_pressed(context);
        let gamepad = self.controls.as_ref().and_then(Controls::gamepad);
        let gamepad = gamepad.map(|_| &self.settings.gamepad);
        let Some(videos) = &mut self.videos else {
            return;
        };
        match videos.show(context, pressed, gamepad) {
            Some(videos::Change::Length(minutes)) => {
                self.settings.video_minutes = Some(minutes);
                self.save_settings();
            }
            Some(videos::Change::OpenFolder(folder)) => self.open_folder(Some(folder)),
            Some(videos::Change::Report(error)) => self.report(error),
            Some(videos::Change::Close) => {
                self.close_videos();
                self.held = None;
            }
            None => {}
        }
        context.request_repaint_after(shelf_interval(is_focused));
    }

    /// 前に覚えたあとで遊んだ時間を、覚える。残せなくても、遊ぶのには困らない。
    fn save_playtime(&mut self) {
        let Some(session) = &self.session else {
            return;
        };
        let played = std::mem::take(&mut session.game().played);
        if let Err(error) = self.shelf.add_playtime(self.game.first(), played.as_secs()) {
            let text = text!("log.playtime_not_saved", error = error);
            self.journal.write(Kind::Error, text);
        }
    }

    /// 遊んだ時間を覚え、いまの画面をカセットのラベルにする。残せなくても、遊ぶのには困らない。
    fn save_label(&mut self) {
        self.save_playtime();
        let Some(session) = &self.session else {
            return;
        };
        let picture = labels::picture(session.game().core.frame());
        let kept = picture.and_then(|picture| {
            if let Some(recording) = &self.recording
                && let Err(error) = plays::save_picture(recording, picture.as_deref())
            {
                let text = text!("log.play_picture_not_saved", error = error);
                self.journal.write(Kind::Error, text);
            }
            match (&self.labels, systems::info(self.game.first())) {
                (Some(root), Some(system)) => {
                    let path = labels::path(root, system.id, self.game.first());
                    labels::save(&path, picture.as_deref())
                }
                _ => Ok(()),
            }
        });
        if let Err(error) = kept {
            let text = text!("log.label_not_saved", error = error);
            self.journal.write(Kind::Error, text);
        }
        self.shelf.refresh(self.game.first());
    }

    /// 閉じる前に保存する。失敗したら、閉じるのを止めて知らせる。
    fn save_before_close(&mut self, context: &egui::Context) {
        if context.input(|input| input.viewport().close_requested())
            && !self.can_leave(text!("leave.close"))
        {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
    }

    /// キーの操作を受けてから、割り当て・ラベル・設定・メニュー・ゲーム・棚のどれかの画面を出す。
    /// `exchange` は、ゲームとやり取りし、1人目が押しているボタンを返す。
    fn show_screen(
        &mut self,
        context: &egui::Context,
        exchange: impl FnOnce(&mut Self, &egui::Context) -> Buttons,
    ) {
        if self.setup.is_some() && self.session.is_none() {
            self.show_setup(context);
            return;
        }
        // 文字を書いている間は、操作のキーとして使わない。
        if self.assign.is_none() && self.trim.is_none() && !context.wants_keyboard_input() {
            self.handle_keys(context);
        }
        if self.assign.is_some() {
            self.show_assign(context);
            return;
        }
        if self.trim.is_some() {
            self.show_trim(context);
            return;
        }
        if self.preferences.is_some() {
            self.show_preferences(context);
            return;
        }
        if self.menu.is_some() {
            self.show_menu(context);
            return;
        }
        let pressed = exchange(self, context);
        if self.session.is_some() {
            self.show_game(context, pressed);
            if self.is_menu_pressed(context) {
                self.open_menu(context);
            }
        } else if self.videos.is_some() {
            self.show_videos(context);
        } else {
            self.show_shelf(context);
        }
    }

    /// ゲームと棚で使うキー。
    fn handle_keys(&mut self, context: &egui::Context) {
        // 電源を入れたあとに開くと、閉じた直後にゲームが始まってしまう。
        let is_starting = self.session.is_none() && self.shelf.is_on();
        // メニューが引っ込む途中と、電源を切ったあとは、どのキーも使わない。
        if self.menu.as_ref().is_some_and(|menu| !menu.is_open()) {
            return;
        }
        if !is_starting && is_newly_pressed(context, egui::Key::C) {
            self.open_assign();
        }
        let has_preferences = self.preferences.is_some();
        // 設定の画面では、その画面を閉じるキーになる。
        let is_menu_key = self.session.is_some() && !has_preferences;
        if is_menu_key && is_newly_pressed(context, egui::Key::Escape) {
            match &mut self.menu {
                Some(menu) => menu.close(),
                None => self.open_menu(context),
            }
        }
        let is_playing = self.session.is_some() && (self.menu.is_none() || has_preferences);
        if is_playing && is_newly_pressed(context, egui::Key::H) {
            self.toggle_controller();
        }
        if is_newly_pressed(context, egui::Key::T) {
            self.open_trim();
        }
        if !is_starting && is_newly_pressed(context, egui::Key::L) {
            self.toggle_log();
        }
    }

    /// コントローラーの割り当てを変える画面を出す。
    fn open_assign(&mut self) {
        self.pause();
        self.assign = Some(Assign::default());
    }

    /// ほかの画面を出す間、ゲームを止める。閉じると、次の画面の更新で、また進み始める。
    fn pause(&mut self) {
        if let Some(session) = &mut self.session {
            session.stop();
            // 止めている間は、自動の保存も止まる。
            if let Err(error) = session.flush() {
                self.report(error.to_string());
            }
        }
    }

    fn show_assign(&mut self, context: &egui::Context) {
        let Some(assign) = &mut self.assign else {
            return;
        };
        let controls = self.controls.get_or_insert_with(Controls::new);
        let mapping = &mut self.settings.gamepad;
        let input = controls.read(context, mapping, true);
        let input = assign::Input {
            buttons: all_buttons(&input),
            gamepad: controls.gamepad(),
        };
        // 後ろにある間の操作は、ほかのアプリに向けたもの。
        let is_focused = context.input(|input| input.focused);
        match assign.show(context, mapping, is_focused.then_some(input)) {
            Some(Change::Mapping) => self.save_settings(),
            Some(Change::Close) => {
                // 閉じるのに押したボタンを、ゲームや棚で押したことにしない。
                controls.ignore_held();
                self.held = None;
                self.assign = None;
            }
            None => {}
        }
        context.request_repaint_after(shelf_interval(is_focused));
    }

    /// ログを出す。出していれば、閉じる。
    fn toggle_log(&mut self) {
        match &mut self.preferences {
            Some(preferences) if preferences.section() == Section::Log => self.close_preferences(),
            Some(preferences) => preferences.open(Section::Log),
            None => self.open_preferences(Section::Log),
        }
    }

    /// 設定の画面を、`section` から出す。
    fn open_preferences(&mut self, section: Section) {
        self.pause();
        self.journal
            .write(Kind::Action, text!("log.settings_opened"));
        self.preferences = Some(Preferences::new(section));
        // 開くのに押したボタンを、画面で押したことにしない。
        self.held = None;
    }

    /// 閉じるのに押したボタンを、ゲーム・メニュー・棚で押したことにしない。
    fn close_preferences(&mut self) {
        self.preferences = None;
        self.held = None;
        if let Some(controls) = &mut self.controls {
            controls.ignore_held();
        }
    }

    fn show_preferences(&mut self, context: &egui::Context) {
        if self.session.is_none() && self.screens.shape().is_none() {
            // 棚でも、本体の色を確かめられるように、何も映っていない画面を出す。
            self.screens = Screens::blank(context);
        }
        let below = self.controller_height();
        let is_focused = context.input(|input| input.focused);
        let pressed = self.read_pressed(context);
        let (games, backups, videos) = self.place_names();
        let Some(preferences) = &mut self.preferences else {
            return;
        };
        let is_playing = self.session.is_some();
        let (mut casing, mut is_bare) = (self.settings.casing(), self.settings.is_bare);
        let mut is_controller_shown = self.settings.is_controller_shown;
        let mut chosen_language = language();
        let mut disc_mark = self.settings.disc_mark;
        let before = (
            chosen_language,
            casing,
            is_bare,
            is_controller_shown,
            disc_mark,
        );
        let count = self.game.count();
        let options = preferences::Options {
            is_playing,
            discs: (is_playing && count > 1).then(|| (count, self.game.inserted())),
            language: &mut chosen_language,
            disc_mark: &mut disc_mark,
            casing: &mut casing,
            is_bare: &mut is_bare,
            is_fullscreen: self.was_fullscreen,
            volume: &mut self.volume,
            is_controller_shown: &mut is_controller_shown,
            is_same_disk: games.is_some() && self.keeper.as_ref().is_some_and(Keeper::is_same_disk),
            games,
            backups,
            videos,
            can_choose_folder: picker::IS_AVAILABLE,
            journal: &self.journal,
            below,
        };
        let gamepad = self.controls.as_ref().and_then(Controls::gamepad);
        let gamepad = gamepad.map(|_| &self.settings.gamepad);
        let change = preferences.show(context, pressed, gamepad, &mut self.screens, options);
        if (
            chosen_language,
            casing,
            is_bare,
            is_controller_shown,
            disc_mark,
        ) != before
        {
            if chosen_language != language() {
                self.choose_language(chosen_language);
            }
            if casing != self.settings.casing() {
                self.settings.set_casing(casing);
            }
            self.settings.is_bare = is_bare;
            self.settings.is_controller_shown = is_controller_shown;
            self.settings.disc_mark = disc_mark;
            self.shelf.set_disc_mark(disc_mark);
            self.save_settings();
        }
        match change {
            Some(preferences::Change::Close) => self.close_preferences(),
            Some(preferences::Change::Trim) => self.open_trim(),
            Some(preferences::Change::InsertDisc(index)) => {
                self.insert_disc(index);
                self.update_menu_cartridge(context);
            }
            Some(preferences::Change::ToggleFullscreen) => self.toggle_fullscreen(context),
            Some(preferences::Change::Assign) => self.open_assign(),
            Some(preferences::Change::ChooseGames) => self.pick_folder(),
            Some(preferences::Change::ChooseBackups) => self.pick_backups(),
            Some(preferences::Change::ChooseVideos) => self.pick_videos(),
            Some(preferences::Change::OpenGames) => self.open_games(),
            Some(preferences::Change::OpenBackups) => {
                let folder = self.places.as_ref().map(|places| places.backups.folder());
                self.open_folder(folder);
            }
            Some(preferences::Change::OpenVideos) => self.open_videos_folder(),
            Some(preferences::Change::OpenLogs) => self.open_logs(),
            None => {}
        }
        context.request_repaint_after(shelf_interval(is_focused));
    }

    /// ゲームの置き場と、バックアップの場所と、動画の場所の、設定の画面での名前。
    fn place_names(&self) -> (Option<String>, String, String) {
        let show = |folder: &PathBuf| folder.display().to_string();
        let games = if self.are_games_inside() {
            Some(text!("setup.inside").to_owned())
        } else {
            self.settings.games.as_ref().map(show)
        };
        let backups = self.settings.backups.as_ref().map(show);
        let backups = backups.unwrap_or_else(|| text!("settings.with_games").to_owned());
        let videos = self.settings.videos.as_ref().map(show);
        let videos = videos.unwrap_or_else(|| text!("settings.with_backups").to_owned());
        (games, backups, videos)
    }

    /// 言語を変え、次に起動したときのために覚える。
    fn choose_language(&mut self, language: Language) {
        set_language(language);
        self.settings.language = Some(language);
    }

    /// メニューの本体に差さっているカセットを、新しいラベルとディスクのものに替える。
    fn update_menu_cartridge(&mut self, context: &egui::Context) {
        if let Some(menu) = &mut self.menu {
            menu.set_cartridge(self.shelf.playing(&self.game, context));
        }
    }

    /// ログのファイルのあるフォルダを、OS の画面で開く。
    fn open_logs(&mut self) {
        self.open_folder(self.journal.folder());
    }

    /// ゲームの置き場を、OS の画面で開く。
    fn open_games(&mut self) {
        self.is_adding_games = true;
        self.open_folder(self.settings.games.clone());
    }

    /// 作った動画の置き場を、OS の画面で開く。まだ無ければ、それを作る場所を開く。
    fn open_videos_folder(&mut self) {
        let folder = self.videos_folder(self.settings.videos.as_deref());
        let folder = folder.and_then(|folder| match folder.is_dir() {
            true => Some(folder),
            false => folder.parent().map(Path::to_owned),
        });
        self.open_folder(folder);
    }

    /// `folder` を、OS の画面で開く。
    fn open_folder(&mut self, folder: Option<PathBuf>) {
        let Some(folder) = folder else {
            return;
        };
        // データの中のフォルダは、まだ作っていないことがある。
        let data = self.data.as_deref();
        let opened = if data.is_some_and(|data| folder.starts_with(data)) {
            std::fs::create_dir_all(&folder).and_then(|()| picker::reveal(&folder))
        } else {
            picker::reveal(&folder)
        };
        if let Err(error) = opened {
            self.report(text!("settings.folder_not_opened", error = error));
        }
    }

    /// バックアップの場所を選ぶ画面を出し、選ばれたら変える。
    fn pick_backups(&mut self) {
        let folder = picker::pick_backups();
        self.held = None;
        if let Some(folder) = folder {
            self.choose_backups(folder);
        }
    }

    /// バックアップの場所を変えて、覚えておく。ゲームの置き場を選んだら、いつもゲームと同じ場所にする。
    fn choose_backups(&mut self, folder: PathBuf) {
        self.settings.backups = Some(folder);
        self.error = None;
        self.set_places();
        self.save_settings();
    }

    /// 動画を保存する場所を選ぶ画面を出し、選ばれたら変える。
    fn pick_videos(&mut self) {
        let folder = picker::pick_videos();
        self.held = None;
        if let Some(folder) = folder {
            self.choose_videos(folder);
        }
    }

    /// 動画を保存する場所を変えて、覚えておく。バックアップの場所を選んだら、いつもそれと同じ場所にする。
    fn choose_videos(&mut self, folder: PathBuf) {
        self.settings.videos = Some(folder);
        self.error = None;
        self.set_videos_folder();
        self.save_settings();
    }

    /// 初めて開いたときの画面を出し、選ばれたことをする。
    fn show_setup(&mut self, context: &egui::Context) {
        let is_focused = context.input(|input| input.focused);
        let pressed = self.read_pressed(context);
        let gamepad = self.controls.as_ref().and_then(Controls::gamepad);
        let gamepad = gamepad.map(|_| &self.settings.gamepad);
        let Some(setup) = &mut self.setup else {
            return;
        };
        match setup.show(context, pressed, gamepad) {
            Some(setup::Change::ShowLanguage(language)) => set_language(language),
            Some(setup::Change::ChooseLanguage(language)) => {
                self.choose_language(language);
                self.save_settings();
            }
            Some(setup::Change::GamesInside) => {
                let folder = self.data.as_deref().map(folders::games);
                if let Some(folder) = folder {
                    match std::fs::create_dir_all(&folder) {
                        Ok(()) => self.set_up_games(folder),
                        Err(error) => self.report(text!("shelf.unreadable", error = error)),
                    }
                }
            }
            Some(setup::Change::PickGames) => {
                let folder = picker::pick_folder();
                self.held = None;
                if let Some(folder) = folder {
                    self.set_up_games(folder);
                }
            }
            Some(setup::Change::PickBackups) => {
                let folder = picker::pick_backups();
                self.held = None;
                if let Some(folder) = folder {
                    self.set_up_backups(folder);
                }
            }
            Some(setup::Change::KeepBackups) => self.finish_setup(None),
            None => {}
        }
        context.request_repaint_after(shelf_interval(is_focused));
    }

    /// 選ばれたゲームの置き場にする。セーブと同じディスクなら、先に、バックアップの場所を確かめる。
    fn set_up_games(&mut self, folder: PathBuf) {
        let is_same_disk = self.is_on_disk_of_saves(&folder);
        match &mut self.setup {
            Some(setup) if is_same_disk => setup.ask_backups(folder),
            _ => self.choose_folder(folder),
        }
    }

    /// 選ばれたバックアップの場所にする。それもセーブと同じディスクなら、選び直してもらう。
    fn set_up_backups(&mut self, folder: PathBuf) {
        if self.is_on_disk_of_saves(&folder) {
            self.notice = Some((text!("setup.same_disk"), Instant::now()));
        } else {
            self.finish_setup(Some(folder));
        }
    }

    /// `folder` が、セーブと同じディスクにあるか。
    fn is_on_disk_of_saves(&self, folder: &Path) -> bool {
        self.places.as_ref().is_some_and(|places| {
            let backups = places.backups.with_chosen(Some(folder.to_owned()));
            backups.is_on_disk_of(&places.saves)
        })
    }

    /// 確かめていたゲームの置き場にし、`backups` を選んでいれば、バックアップをそこに残す。
    fn finish_setup(&mut self, backups: Option<PathBuf>) {
        let games = self.setup.as_ref().and_then(Setup::games);
        let Some(games) = games.map(Path::to_owned) else {
            return;
        };
        self.settings.backups = backups;
        self.choose_folder(games);
    }

    /// カセットの置き場を選ぶ画面を出し、選ばれたら変える。
    fn pick_folder(&mut self) {
        let folder = picker::pick_folder();
        // 選ぶ画面で押したボタンを、棚で押したことにしない。
        self.held = None;
        if let Some(folder) = folder {
            self.choose_folder(folder);
        }
    }

    /// ゲームパッドで、メニューを開くか閉じる操作をしたか。
    fn is_menu_pressed(&self, context: &egui::Context) -> bool {
        // 後ろにある間の操作は、ほかのアプリに向けたもの。
        let is_focused = context.input(|input| input.focused);
        let controls = self.controls.as_ref();
        is_focused && controls.is_some_and(Controls::is_menu_pressed)
    }

    /// ゲームを止めて、メニューを出す。
    fn open_menu(&mut self, context: &egui::Context) {
        self.pause();
        if let Some(session) = &self.session {
            // 前に画面を更新したあとで、進んでいることがある。
            self.screens.update(context, session.game().core.as_ref());
        }
        self.journal.write(Kind::Action, text!("log.menu_opened"));
        let cartridge = self.shelf.playing(&self.game, context);
        self.menu = Some(Menu::new(cartridge));
        self.opened_at = None;
        // 開くのに押したボタンを、メニューで押したことにしない。
        self.held = None;
        context.request_repaint();
    }

    fn show_menu(&mut self, context: &egui::Context) {
        let is_focused = context.input(|input| input.focused);
        let pressed = self.read_pressed(context);
        let is_menu_pressed = self.is_menu_pressed(context);
        let below = self.controller_height();
        let Some(menu) = &mut self.menu else {
            return;
        };
        if is_menu_pressed {
            menu.close();
        }
        let look = Look {
            casing: self.settings.casing(),
            is_bare: self.settings.is_bare,
        };
        let change = menu.show(context, pressed, &mut self.screens, look, below);
        match change {
            Some(menu::Change::Closed) => {
                self.menu = None;
                // 閉じるのに押したボタンを、ゲームで押したことにしない。
                if let Some(controls) = &mut self.controls {
                    controls.ignore_held();
                }
            }
            Some(menu::Change::PressPower) => {
                if self.can_leave(text!("leave.power"))
                    && let Some(menu) = &mut self.menu
                {
                    menu.turn_off();
                }
            }
            Some(menu::Change::TurnedOff) => self.leave_game(),
            Some(menu::Change::Settings) => self.open_preferences(Section::Screen),
            Some(menu::Change::InsertDisc(index)) => self.insert_disc(index),
            None => {}
        }
        context.request_repaint_after(shelf_interval(is_focused));
    }

    /// 遊んでいるゲームのディスクを入れ替える。ゲームは、次に進めたときに気づく。
    fn insert_disc(&mut self, index: usize) {
        let Some(session) = &self.session else {
            return;
        };
        if !session.game().insert_disc(index) {
            self.report(text!("disc.not_swapped").to_owned());
            return;
        }
        self.game.insert(index);
        let text = text!("log.disc_inserted", number = index + 1);
        self.journal.write(Kind::Action, text);
        self.remember_disc();
    }

    /// 遊んでいるゲームに入れたディスクを、次に始めるときのために覚える。
    fn remember_disc(&mut self) {
        if let Err(error) = self.shelf.remember_disc(&self.game) {
            // 次は前のディスクで始まるが、遊ぶのには困らない。
            let text = text!("log.disc_not_remembered", error = error);
            self.journal.write(Kind::Error, text);
        }
    }

    /// ゲームをやめて、棚に戻る。先に [`App::can_leave`] で、やめてよいかを確かめる。
    fn leave_game(&mut self) {
        if let Some(session) = &mut self.session {
            session.stop();
        }
        self.save_label();
        self.log_end();
        self.session = None;
        self.screens = Screens::default();
        self.menu = None;
        self.held = None;
        self.error = None;
        self.close_refused = None;
        self.shelf.appear();
    }

    /// 保存して、ゲームをやめてよいかを返す。失敗したら、`advice` を付けて知らせる。
    /// 知らせている間に、もう一度やめようとしたときは、止めない。
    fn can_leave(&mut self, advice: &str) -> bool {
        let Some(Err(error)) = self.session.as_ref().map(Session::flush) else {
            return true;
        };
        if self.is_confirming_close() {
            return true;
        }
        let now = Instant::now();
        self.error = Some((format!("{error}\n{advice}"), now));
        self.close_refused = Some(now);
        false
    }

    /// 棚とメニューで、新しく押されたボタンを読む。
    fn read_pressed(&mut self, context: &egui::Context) -> Buttons {
        let controls = self.controls.get_or_insert_with(Controls::new);
        let input = controls.read(context, &self.settings.gamepad, true);
        let is_focused = context.input(|input| input.focused);
        let down = all_buttons(&input);
        // 後ろにある間の操作は、ほかのアプリに向けたもの。
        let pressed = match self.held {
            Some(held) if is_focused => down.without(held),
            _ => Buttons::default(),
        };
        self.held = is_focused.then_some(down);
        pressed
    }

    /// 棚を出し、選ばれたことをする。
    fn show_shelf(&mut self, context: &egui::Context) {
        self.retry_shelf();
        let is_focused = context.input(|input| input.focused);
        // 電源を入れたあとに読み直すと、始まるはずのゲームが始まらない。
        // 見た目を変えている間に読み直すと、書きかけの名前が消える。
        if self.needs_reload && !self.shelf.is_on() && !self.shelf.is_customizing() {
            self.needs_reload = false;
            self.load_shelf();
        }
        let pressed = self.read_pressed(context);
        let request = self.shelf.show(context, pressed);
        if *self.shelf.view() != self.settings.shelf {
            self.settings.shelf = self.shelf.view().clone();
            self.save_settings();
        }
        match request {
            Some(Request::Open(path)) => self.open(&path),
            Some(Request::ChooseFolder) => self.pick_folder(),
            Some(Request::OpenFolder) => self.open_games(),
            Some(Request::ChoosePicture) => {
                let picture = picker::pick_picture();
                self.held = None;
                if let Some(picture) = picture {
                    self.set_picture(&picture);
                }
            }
            Some(Request::Added(added)) => {
                let text = text!(
                    "log.game_added",
                    name = sets::stem(&added.game),
                    note = added.note
                );
                let details = vec![added.game.display().to_string()];
                self.journal.write_with(Kind::Game, text, details);
                self.load_shelf();
                // 足している間に置き場を変えると、棚には出ない。
                if !self.shelf.select(&added) && self.error.is_none() {
                    let Added { game, note } = added;
                    let folder = game.parent().unwrap_or(&game);
                    self.report(text!(
                        "notice.added",
                        folder = folder.display(),
                        note = note
                    ));
                }
            }
            Some(Request::Videos) => self.open_videos(),
            Some(Request::Settings) => self.open_preferences(Section::Screen),
            Some(Request::Report(error)) => self.error = Some((error, Instant::now())),
            None => {}
        }
        context.request_repaint_after(shelf_interval(is_focused));
    }

    /// 遊んでいるゲームのいまの画面から、カセットのラベルにする範囲を選ぶ画面を出す。
    fn open_trim(&mut self) {
        self.pause();
        let Some(session) = &self.session else {
            return;
        };
        let game = session.game();
        let frame = game.core.frame();
        let trim = self.shelf.trim(self.game.first(), frame);
        drop(game);
        match trim {
            Ok(trim) => self.trim = Some(trim),
            Err(error) => self.report(error),
        }
    }

    fn show_trim(&mut self, context: &egui::Context) {
        let Some(trim) = &mut self.trim else {
            return;
        };
        let controls = self.controls.get_or_insert_with(Controls::new);
        let mapping = &self.settings.gamepad;
        let down = all_buttons(&controls.read(context, mapping, true));
        let gamepad = controls.gamepad().map(|_| mapping);
        // 後ろにある間の操作は、ほかのアプリに向けたもの。
        let is_focused = context.input(|input| input.focused);
        if let Some(change) = trim.show(context, is_focused.then_some(down), gamepad) {
            // 閉じるのに押したボタンを、ゲームやメニューで押したことにしない。
            controls.ignore_held();
            self.held = None;
            if change == trim::Change::Done {
                match self.shelf.set_screen(self.game.first(), trim) {
                    Ok(()) => {
                        self.notice = Some((text!("notice.label_set"), Instant::now()));
                        self.journal.write(Kind::Action, text!("notice.label_set"));
                        self.update_menu_cartridge(context);
                    }
                    Err(error) => self.report(error),
                }
            }
            self.trim = None;
        }
        context.request_repaint_after(shelf_interval(is_focused));
    }

    /// 見た目を変えているカセットのラベルに、画像を貼る。
    fn set_picture(&mut self, picture: &Path) {
        let result = self.shelf.set_picture(picture);
        self.error = result.err().map(|error| (error, Instant::now()));
    }

    fn is_confirming_close(&self) -> bool {
        self.close_refused
            .is_some_and(|refused_at| refused_at.elapsed() < ERROR_DURATION)
    }

    /// ゲームに操作と音量を渡し、進んだ分の画面と、起きた失敗を受け取る。
    /// 1人目が押しているボタンを返す。
    fn exchange(&mut self, context: &egui::Context) -> Buttons {
        let Some(session) = &mut self.session else {
            return Buttons::default();
        };
        session.start(context);
        let controls = self.controls.get_or_insert_with(Controls::new);
        let mut game = session.game();
        let has_advanced = std::mem::take(&mut game.has_advanced);
        if has_advanced {
            self.screens.update(context, game.core.as_ref());
        }
        game.input = controls.read(context, &self.settings.gamepad, has_advanced);
        let input = game.input;
        let pressed = input.pads[0].buttons_with_stick();
        game.gain = self.volume.gain();
        let needs_saving = game.played >= PLAYTIME_INTERVAL;
        drop(game);
        self.log_input(&input);
        if needs_saving {
            self.save_playtime();
        }
        self.collect_errors();
        pressed
    }

    fn collect_errors(&mut self) {
        let Some(session) = &self.session else {
            return;
        };
        let mut game = session.game();
        if game.is_saved {
            self.close_refused = None;
        }
        // 閉じるのを止めた説明を、消さない。
        if let Some(error) = game.save_error.take()
            && !self.is_confirming_close()
        {
            self.error = Some((error, Instant::now()));
        }
        // 音と、操作の記録の失敗は1回しか届かないので、ほかの説明が消えてから出す。
        if self.error.is_none() {
            let error = game.sound_error.take();
            let error = error.or_else(|| game.recording_error.take());
            self.error = error.map(|error| (error, Instant::now()));
        }
    }

    /// 画面の大きさを変えないよう、下の中央に重ねて出す。
    fn show_error(&mut self, context: &egui::Context) {
        let Some((error, shown_at)) = &self.error else {
            return;
        };
        // メニューの電源ボタンで答えることがあるので、本体には重ねない。
        let has_console = self.menu.is_some() && self.preferences.is_none();
        let console = if has_console { console::HEIGHT } else { 0.0 };
        let bottom = (egui::Align2::CENTER_BOTTOM, [0.0, -8.0 - console]);
        if !show_popup(context, "error", bottom, error, *shown_at, ERROR_DURATION) {
            self.error = None;
        }
    }

    /// 画面のコントローラーが使う高さ。出していなければ0。
    fn controller_height(&self) -> f32 {
        let system = systems::info(self.game.first()).filter(|_| self.settings.is_controller_shown);
        system.map_or(0.0, |system| controller::height(system.buttons))
    }

    /// ゲームの画面を出す。コントローラーを出す設定なら、その下に出す。
    fn show_game(&mut self, context: &egui::Context, pressed: Buttons) {
        if self.settings.is_controller_shown
            && let Some(system) = systems::info(self.game.first())
        {
            let gamepad = self.controls.as_ref().and_then(Controls::gamepad);
            let gamepad = gamepad.map(|_| &self.settings.gamepad);
            let session = self.session.as_ref();
            let has_tilt = session.is_some_and(Session::has_tilt_sensor);
            let buttons = system.buttons;
            let touched = controller::show(context, buttons, has_tilt, pressed, gamepad);
            if let Some(controls) = &mut self.controls {
                controls.touch(touched);
            }
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(context, |ui| {
                let (painter, area) = (ui.painter(), ui.max_rect());
                let elapsed = self.opening();
                let guide = elapsed.map_or(0.0, |elapsed| {
                    let rest = GUIDE_DURATION - elapsed;
                    rest.div_duration_f32(GUIDE_FADE).min(1.0)
                });
                // 画面のコントローラーには、キーボードでの開き方だけが、いつも書いてある。
                let controls = self.controls.as_ref();
                let has_gamepad = controls.and_then(Controls::gamepad).is_some();
                let has_guide = !self.settings.is_controller_shown || has_gamepad;
                let guide = if has_guide { guide } else { 0.0 };
                let color = looks::COLORS[self.settings.casing()].body;
                let color = casing::faded(context, color);
                let scene = Scene {
                    area,
                    playing: area,
                    paused: (area, 0.0),
                    casing: (!self.settings.is_bare).then_some(color),
                    // 案内と同じ所にあるので、案内が消えるのと入れ替わりに出す。
                    engraving: 1.0 - guide,
                    is_on: true,
                    scale: 1.0,
                };
                let shown = self.screens.draw(painter, &scene);
                if let Some(elapsed) = elapsed {
                    let darkness = 1.0 - elapsed.div_duration_f32(APPEAR).min(1.0);
                    let black = egui::Color32::BLACK.gamma_multiply(darkness);
                    painter.rect_filled(area, 0.0, black);
                }
                if guide > 0.0 {
                    draw_guide(painter, area, &shown, has_gamepad, guide);
                }
            });
    }

    /// ゲームを始めてからの時間。始めたときの案内が消えたら `None`。
    fn opening(&mut self) -> Option<Duration> {
        let elapsed = self.opened_at?.elapsed();
        if elapsed >= GUIDE_DURATION {
            self.opened_at = None;
            return None;
        }
        Some(elapsed)
    }

    fn show_notice(&mut self, context: &egui::Context) {
        let Some((text, shown_at)) = self.notice else {
            return;
        };
        let top = (egui::Align2::CENTER_TOP, [0.0, 8.0]);
        if !show_popup(context, "notice", top, text, shown_at, NOTICE_DURATION) {
            self.notice = None;
        }
    }

    fn show_volume(&mut self, context: &egui::Context) {
        let Some(changed_at) = self.volume_changed_at else {
            return;
        };
        let top = (egui::Align2::RIGHT_TOP, [-8.0, 8.0]);
        let label = self.volume.label();
        if !show_popup(context, "volume", top, &label, changed_at, VOLUME_DURATION) {
            self.volume_changed_at = None;
        }
    }
}

fn is_fullscreen(context: &egui::Context) -> bool {
    context.input(|input| input.viewport().fullscreen.unwrap_or(false))
}

/// メニューの開き方を、`opacity` の濃さで出す。
fn draw_guide(
    painter: &egui::Painter,
    area: egui::Rect,
    shown: &Shown,
    has_gamepad: bool,
    opacity: f32,
) {
    let caps: &[Cap] = if has_gamepad {
        &controls::MENU.map(Cap::Pad)
    } else {
        &[Cap::Key("Esc")]
    };
    let hint = Hint {
        caps,
        text: text!("pad.menu"),
    };
    let mut painter = painter.clone();
    painter.set_opacity(opacity);
    let width = hint.width(&painter);
    let center = shown.caption.unwrap_or_else(|| {
        // ゲームの上に重なるので、読めるように下を暗くする。
        let center = area.center_bottom() - vec2(0.0, GUIDE_BOTTOM);
        let back = egui::Rect::from_center_size(center, vec2(width + 28.0, 32.0));
        painter.rect_filled(back, 16.0, egui::Color32::from_black_alpha(190));
        center
    });
    let left = center - vec2(width / 2.0, 0.0);
    hint.draw(&painter, left, colors::TEXT);
}

/// どのコントローラーかを問わず、押しているボタン。左のスティックも、十字キーとして数える。
fn all_buttons(input: &Input) -> Buttons {
    let pads = input.pads.iter();
    pads.fold(Buttons::default(), |all, pad| {
        all | pad.buttons_with_stick()
    })
}

/// ゲームの画面を出していない間に、次に更新するまでの時間。
/// ゲームパッドの操作は、読むまでたまり続けるので、後ろにある間も読む。
fn shelf_interval(is_focused: bool) -> Duration {
    if is_focused {
        SHELF_INTERVAL
    } else {
        BACKGROUND_INTERVAL
    }
}

/// 決まった時間だけ、文字を重ねて出す。時間が過ぎていれば、出さずに `false` を返す。
fn show_popup(
    context: &egui::Context,
    id: &'static str,
    (align, offset): (egui::Align2, [f32; 2]),
    text: &str,
    shown_at: Instant,
    duration: Duration,
) -> bool {
    let rest = duration.saturating_sub(shown_at.elapsed());
    if rest.is_zero() {
        return false;
    }
    egui::Area::new(id.into())
        .anchor(align, offset)
        .show(context, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(text));
        });
    context.request_repaint_after(rest);
    true
}

impl eframe::App for App {
    fn update(&mut self, context: &egui::Context, _: &mut eframe::Frame) {
        let dropped = context.input(|input| {
            let file = input.raw.dropped_files.first()?;
            file.path.clone()
        });
        if let Some(path) = dropped {
            let is_asking = self.setup.as_ref().is_some_and(|one| one.games().is_some());
            if path.is_dir() && self.session.is_none() && is_asking {
                self.set_up_backups(path);
            } else if path.is_dir() && self.session.is_none() && self.setup.is_some() {
                self.set_up_games(path);
            } else if path.is_dir() && self.session.is_none() {
                self.choose_folder(path);
            } else if self.session.is_none()
                && self.shelf.is_customizing()
                && systems::info(&path).is_none()
            {
                self.set_picture(&path);
            } else {
                self.open(&path);
            }
        }
        // ほかのアプリで、ゲームを入れて戻ってきたとき。
        let is_focused = context.input(|input| input.focused);
        if is_focused && !self.was_focused {
            self.needs_reload |= self.is_adding_games || self.shelf.is_empty();
        }
        self.was_focused = is_focused;
        self.tell_backups();
        self.receive_video();
        self.save_before_close(context);
        self.follow_fullscreen(context);
        if !context.wants_keyboard_input() && is_newly_pressed(context, egui::Key::F) {
            self.toggle_fullscreen(context);
        }
        if !context.wants_keyboard_input() && self.volume.update(context) {
            self.volume_changed_at = Some(Instant::now());
        }

        self.show_screen(context, Self::exchange);
        self.log_error();
        self.log_volume(context);
        self.show_notice(context);
        self.show_error(context);
        self.show_volume(context);
        self.fit_window(context);
    }

    /// macOS の Cmd+Q は、閉じる前の確認を通らずに、ここへ来る。
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if let Some(session) = &mut self.session {
            session.stop();
        }
        if let Some(Err(error)) = self.session.as_ref().map(Session::flush) {
            self.journal.write(Kind::Error, error.to_string());
        }
        self.save_label();
        if let Err(error) = self.shelf.close_screens() {
            self.journal.write(Kind::Error, error);
        }
        self.log_end();
        // 作りかけの動画を、残さない。
        self.close_videos();
        self.journal.write(Kind::Game, text!("log.quit"));
        self.shelf.disconnect_tool();
        // 操作の記録を、最後まで書く。
        self.session = None;
        self.journal.flush();
        if let Some(keeper) = self.keeper.take() {
            keeper.finish(LAST_BACKUP);
        }
        // Touch Bar のある Mac では、winit がウィンドウを片付けたあとに、OS の中で落ちることがある。
        // 保存は済んでいるので、片付けずに終わる。
        #[cfg(target_os = "macos")]
        std::process::exit(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_core_api::CARTRIDGE_SAVE;
    use cartbox_test_support::TestFolder;
    use egui::{Event, Key, RawInput};
    use gamepads::Gamepad;
    use std::fs;

    /// 一時フォルダに置いたゲーム。
    struct Files(TestFolder);

    impl Files {
        fn new() -> Self {
            let files = Self(TestFolder::new());
            files.add_game("a.gb");
            files
        }

        /// 動かし続ける間、セーブの先頭のバイトを1ずつ増やし、画面に模様を出すゲームを置く。
        fn add_game(&self, name: &str) {
            let mut rom = vec![0; 0x8000];
            let program = [
                0x3E, 0x0A, 0xEA, 0x00, 0x00, // RAMを使えるようにする
                0x21, 0x00, 0xA0, 0x34, // INC (A000)
                0xEA, 0x00, 0x80, // 背景の絵に書く
                0x18, 0xFA, // INC へ戻る
            ];
            rom[0x0100..][..program.len()].copy_from_slice(&program);
            rom[0x0147] = 0x1B;
            rom[0x0149] = 2;
            fs::write(self.path(name), rom).unwrap();
        }

        /// 画面に何も出さず、セーブの先頭のバイトだけを増やし続けるゲームを置く。
        fn add_blank_game(&self, name: &str) {
            self.add_game(name);
            let mut rom = fs::read(self.path(name)).unwrap();
            // 絵に書く代わりに、INC へ戻る。
            rom[0x0109..][..2].copy_from_slice(&[0x18, 0xFD]);
            fs::write(self.path(name), rom).unwrap();
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.path().join(name)
        }

        /// `a.gb` のセーブ。置き場の外のゲームでは、名前に番号が付く。まだ無ければ、無い場所を返す。
        fn save(&self) -> PathBuf {
            let folder = self.path("data/saves/gb");
            let entries = fs::read_dir(&folder).into_iter().flatten().flatten();
            let mut paths = entries.map(|entry| entry.path());
            let found = paths.find(|path| {
                let name = path.file_name().unwrap().to_string_lossy();
                name == "a.sav" || name.starts_with("a [") && name.ends_with("].sav")
            });
            found.unwrap_or(folder.join("無い.sav"))
        }

        /// 保存できなくする。返したものを消すと、また保存できる。
        fn block_saving(&self) -> PathBuf {
            let save = self.save();
            if save.exists() {
                // 書きかけのファイルと同じ名前のフォルダがあると、書き込めない。
                let blocked = save.with_extension("sav.tmp");
                fs::create_dir(&blocked).unwrap();
                return blocked;
            }
            // 置き場と同じ名前のファイルがあると、フォルダを作れない。
            fs::create_dir_all(self.path("data/saves")).unwrap();
            let blocked = self.path("data/saves/gb");
            fs::write(&blocked, "").unwrap();
            blocked
        }

        fn unblock_saving(blocked: &Path) {
            if blocked.is_dir() {
                fs::remove_dir(blocked).unwrap();
            } else {
                fs::remove_file(blocked).unwrap();
            }
        }

        /// ゲームを開き、セーブが変わるまで進める。
        fn play(&self) -> App {
            let mut app = App {
                places: Some(systems::tests::places(self.0.path())),
                ..App::default()
            };
            app.open(&self.path("a.gb"));
            let before = save(&app);
            app.session.as_ref().unwrap().game().run_frame();
            assert_ne!(save(&app), before);
            app
        }
    }

    fn save(app: &App) -> Vec<u8> {
        let game = app.session.as_ref().unwrap().game();
        game.core.save(CARTRIDGE_SAVE).unwrap().to_vec()
    }

    /// `seconds` 秒後の自動の保存を行い、結果を画面に出す側へ渡す。
    fn save_after(app: &mut App, seconds: u64) {
        let now = Instant::now() + Duration::from_secs(seconds);
        app.session.as_ref().unwrap().update_saves(now);
        app.collect_errors();
    }

    /// やめてよければ、ゲームをやめて棚に戻る。
    fn leave(app: &mut App) {
        if app.can_leave("") {
            app.leave_game();
        }
    }

    /// ウィンドウを閉じる操作をして、実際に閉じるかを返す。
    fn close(app: &mut App) -> bool {
        let mut input = egui::RawInput::default();
        let viewport = input.viewports.entry(input.viewport_id).or_default();
        viewport.events.push(egui::ViewportEvent::Close);
        let output = egui::Context::default().run(input, |context| app.save_before_close(context));
        !output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::CancelClose)
    }

    #[test]
    fn reopening_a_game_reads_the_latest_changes() {
        let files = Files::new();
        let mut app = files.play();
        let before = save(&app);
        assert!(!files.save().exists());
        app.open(&files.path("a.gb"));
        assert!(app.error.is_none());
        assert_eq!(save(&app), before);
        assert_eq!(fs::read(files.save()).unwrap(), before);
    }

    #[test]
    fn failing_to_open_another_game_keeps_the_current_one() {
        let files = Files::new();
        let mut app = files.play();
        let before = save(&app);
        fs::write(files.path("b.gb"), [0; 100]).unwrap();
        app.open(&files.path("b.gb"));
        assert!(app.error.is_some());
        assert_eq!(save(&app), before);
    }

    #[test]
    fn closing_is_refused_once_when_saving_fails() {
        let files = Files::new();
        let mut app = files.play();
        let blocked = files.block_saving();
        assert!(!close(&mut app));
        assert!(app.error.is_some());
        // 保存できていない間は、止めた印を残す。
        save_after(&mut app, 0);
        assert!(close(&mut app));

        // 保存できたら、次に失敗したときは、また止める。
        Files::unblock_saving(&blocked);
        save_after(&mut app, 60);
        assert_eq!(fs::read(files.save()).unwrap(), save(&app));
        app.session.as_ref().unwrap().game().run_frame();
        let blocked = files.block_saving();
        assert!(!close(&mut app));

        // 別のゲームを開いたときも同じ。
        Files::unblock_saving(&blocked);
        app.open(&files.path("a.gb"));
        app.session.as_ref().unwrap().game().run_frame();
        let blocked = files.block_saving();
        assert!(!close(&mut app));
        Files::unblock_saving(&blocked);
        assert!(close(&mut app));
    }

    #[test]
    fn closing_is_confirmed_only_while_the_explanation_is_shown() {
        let files = Files::new();
        let mut app = files.play();
        files.block_saving();
        assert!(!close(&mut app));
        let explanation = app.error.clone();
        // 自動の保存が、また失敗する。
        save_after(&mut app, 60);
        assert_eq!(app.error, explanation);

        app.close_refused = Some(Instant::now() - ERROR_DURATION);
        assert!(!close(&mut app));
        assert!(close(&mut app));
    }

    #[test]
    fn other_failures_do_not_hide_the_confirmation() {
        let files = Files::new();
        files.add_blank_game("a.gb");
        let mut app = files.play();
        files.block_saving();
        leave(&mut app);
        let explanation = app.error.clone();
        assert!(app.session.is_some() && explanation.is_some());
        app.open_trim();
        assert!(app.trim.is_none());
        assert_eq!(app.error, explanation);
        app.open(&files.path("無い.gb"));
        assert_eq!(app.error, explanation);
    }

    #[test]
    fn sound_errors_wait_until_other_errors_are_gone() {
        let files = Files::new();
        let mut app = files.play();
        files.block_saving();
        assert!(!close(&mut app));
        let explanation = app.error.clone();
        app.session.as_ref().unwrap().game().sound_error = Some("音".to_owned());
        app.collect_errors();
        assert_eq!(app.error, explanation);

        app.error = None;
        app.collect_errors();
        assert_eq!(app.error.as_ref().unwrap().0, "音");
    }

    /// データの置き場も使うアプリ。ゲームは、一時フォルダのものを並べる。
    fn app_with_shelf(files: &Files) -> App {
        let mut app = App::new(Some(files.path("data")));
        app.controls = Some(Controls::keyboard_only());
        // 前から使っている人には、最初の画面は出ない。
        app.setup = None;
        app.choose_folder(files.0.path().to_owned());
        assert!(app.error.is_none());
        app
    }

    /// 選んだ場所が見つからない間は、遊び始めるときに知らせ、見つかったら写して知らせる。
    #[test]
    fn a_missing_backup_folder_is_told() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let folder = files.path("外付け");
        app.settings.backups = Some(folder.clone());
        app.set_places();
        app.start_keeper();
        let wait_for_trouble = |app: &mut App, has_trouble| {
            wait_until(|| {
                app.tell_backups();
                app.backup_trouble.is_some() == has_trouble
            });
        };
        wait_for_trouble(&mut app, true);
        assert!(app.error.is_none());
        app.open(&files.path("a.gb"));
        let (error, _) = app.error.take().unwrap();
        assert!(error.contains(&folder.display().to_string()), "{error}");
        app.session.as_ref().unwrap().game().run_frame();
        app.session.as_ref().unwrap().flush().unwrap();
        assert!(files.save().exists() && !folder.exists());

        fs::create_dir(&folder).unwrap();
        wait_for_trouble(&mut app, false);
        assert!(app.notice.is_some());
        assert!(folder.join("cartbox-backups/gb").is_dir());
        assert!(!files.path("data/backups/gb").exists());
        app.open(&files.path("a.gb"));
        assert!(app.error.is_none());

        // 見つかっても、書けないとき。
        app.keeper = None;
        fs::remove_dir_all(&folder).unwrap();
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("cartbox-backups"), "").unwrap();
        app.start_keeper();
        wait_for_trouble(&mut app, true);
        app.error = None;
        app.open(&files.path("a.gb"));
        let (error, _) = app.error.take().unwrap();
        assert!(error.starts_with("Couldn't copy backups"), "{error}");
        assert!(error.contains(&folder.display().to_string()), "{error}");

        // 知らせる前に無くなった問題は、もう知らせない。
        fs::remove_file(folder.join("cartbox-backups")).unwrap();
        wait_for_trouble(&mut app, false);
        app.open(&files.path("a.gb"));
        assert!(app.error.is_none());
    }

    /// 遊んでいる間に外れたことは、画面に出しても、出せなくても、記録に1回だけ残る。
    #[test]
    fn a_lost_backup_folder_is_logged_once() {
        for is_confirming in [false, true] {
            let files = Files::new();
            let mut app = app_with_shelf(&files);
            app.settings.backups = Some(files.path("外付け"));
            app.set_places();
            app.open(&files.path("a.gb"));
            assert!(app.error.is_none());
            app.close_refused = is_confirming.then(Instant::now);
            app.start_keeper();
            wait_until(|| {
                app.tell_backups();
                app.backup_trouble.is_some()
            });
            app.log_error();
            assert_eq!(app.error.is_some(), !is_confirming);
            let trouble = app.backup_trouble.clone().unwrap();
            let entries = app.journal.entries(|_| true);
            let told = entries.iter().filter(|entry| entry.text == trouble);
            assert_eq!(told.map(|entry| entry.count).sum::<usize>(), 1);
        }
    }

    /// 操作の記録を作れなくても、遊べる。ほかの説明を隠さずに知らせる。
    #[test]
    fn a_play_that_is_not_recorded_is_told() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        app.backup_trouble = Some("写せません".to_owned());
        // フォルダと同じ名前のファイルがあると、作れない。
        fs::write(files.path("data/plays"), "").unwrap();
        app.open(&files.path("a.gb"));
        assert!(app.session.is_some() && app.recording.is_none());
        app.collect_errors();
        assert_eq!(app.error.take().unwrap().0, "写せません");
        app.collect_errors();
        let (error, _) = app.error.take().unwrap();
        assert!(error.starts_with("This play can't be recorded"), "{error}");
        assert!(
            logged(&app)
                .iter()
                .any(|text| text.starts_with("Can't record input"))
        );
        app.session.as_ref().unwrap().game().run_frame();
        app.collect_errors();
        assert!(app.error.is_none());
    }

    /// 遊んでいる途中で、操作の記録に書けなくなったとき。
    #[test]
    fn a_recording_that_stops_is_told_once() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        app.open(&files.path("a.gb"));
        let places = app.places.as_ref().unwrap();
        let (core, saves) =
            systems::open(&app.game, app.settings.games.as_deref(), places).unwrap();
        let observer = Observer::new(app.journal.clone(), Some(Recorder::broken()));
        app.session = Some(Session::new(core, saves, observer));
        for is_first in [true, false] {
            app.session.as_ref().unwrap().game().run_frame();
            app.collect_errors();
            let error = app.error.take().map(|(error, _)| error);
            let is_told = error.is_some_and(|error| error.starts_with("Recording stopped partway"));
            assert_eq!(is_told, is_first);
        }
        assert!(
            logged(&app)
                .iter()
                .any(|text| text.starts_with("Stopped recording input"))
        );
    }

    /// 場所を選んでいなければ、ゲームと同じ場所に残す。
    #[test]
    fn backups_go_with_the_games() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        app.open(&files.path("a.gb"));
        app.session.as_ref().unwrap().game().run_frame();
        app.session.as_ref().unwrap().flush().unwrap();
        // 保存するときは、手元にだけ残す。
        assert!(!files.path("cartbox-backups").exists());
        app.start_keeper();
        app.keeper.take().unwrap().finish(Duration::from_secs(60));
        assert!(files.path("cartbox-backups/gb").is_dir());
        assert!(!files.path("data/backups/gb").exists());
    }

    /// したことを知らせる文字は、棚にも出る。
    #[test]
    fn notices_are_shown_on_the_shelf() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        let is_shown = || context.memory(|memory| memory.area_rect("notice").is_some());
        update_app(&mut app, &context, RawInput::default());
        assert!(!is_shown());
        app.notice = Some((text!("backup.sent"), Instant::now()));
        update_app(&mut app, &context, RawInput::default());
        assert!(app.session.is_none() && is_shown());
    }

    /// 初めて開いたときの画面の、出しているもの。
    fn first_run(files: &Files) -> App {
        let app = App::new(Some(files.path("data")));
        assert_eq!(app.setup.is_some(), picker::IS_AVAILABLE);
        app
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn games_can_be_kept_on_this_computer() {
        let files = Files::new();
        let mut app = first_run(&files);
        let context = egui::Context::default();
        app.controls = Some(Controls::keyboard_only());
        update(&mut app, &context, &[]);
        // 棚で使うキーは、まだ使えない。
        update(&mut app, &context, &[key(Key::C, true)]);
        assert!(app.assign.is_none() && app.preferences.is_none());
        let press = |app: &mut App, pressed| {
            for is_down in [true, false] {
                update(app, &context, &[key(pressed, is_down)]);
            }
        };
        press(&mut app, Key::X);
        assert_eq!(app.settings.language, Some(language()));
        press(&mut app, Key::X);
        // セーブと同じディスクなので、決める前に確かめる。
        assert!(app.setup.as_ref().unwrap().games().is_some());
        assert_eq!(app.settings.games, None);
        press(&mut app, Key::ArrowDown);
        press(&mut app, Key::X);
        assert!(app.setup.is_none());
        let games = files.path("data/games");
        assert_eq!(app.settings.games.as_ref(), Some(&games));
        assert!(games.is_dir() && app.are_games_inside());
        assert_eq!(app.place_names().0.as_deref(), Some("On this Mac"));

        // 入れたゲームは、戻ってきたときに並ぶ。
        update(&mut app, &context, &[]);
        assert!(app.shelf.is_empty());
        fs::copy(files.path("a.gb"), games.join("a.gb")).unwrap();
        let leave_and_return = |app: &mut App| {
            for focused in [false, true] {
                let raw = RawInput {
                    focused,
                    ..Default::default()
                };
                update_app(app, &context, raw);
            }
        };
        // 設定の画面を出したまま戻ってきても、同じ。
        app.open_preferences(Section::Places);
        leave_and_return(&mut app);
        assert!(app.shelf.is_empty());
        app.close_preferences();
        update(&mut app, &context, &[]);
        assert!(!app.shelf.is_empty());

        // 置き場を開いたあとは、もう並んでいても、足したものが並ぶ。
        fs::rename(games.join("a.gb"), games.join("b.gb")).unwrap();
        leave_and_return(&mut app);
        assert!(!app.shelf.select(&added(&games.join("b.gb"))));
        app.is_adding_games = true;
        leave_and_return(&mut app);
        assert!(app.shelf.select(&added(&games.join("b.gb"))));
        fs::rename(games.join("b.gb"), games.join("a.gb")).unwrap();

        // バックアップも、同じ場所に残す。
        app.open(&games.join("a.gb"));
        app.session.as_ref().unwrap().game().run_frame();
        app.session.as_ref().unwrap().flush().unwrap();
        app.start_keeper();
        app.keeper.take().unwrap().finish(Duration::from_secs(60));
        assert!(games.join("cartbox-backups/gb").is_dir());

        // 次からは、もう出さない。
        assert!(App::new(Some(files.path("data"))).setup.is_none());
    }

    fn added(game: &Path) -> Added {
        Added {
            game: game.to_owned(),
            note: String::new(),
        }
    }

    /// 最初の画面へフォルダをドラッグしたときも、選んだのと同じ。
    #[cfg(target_os = "macos")]
    #[test]
    fn folders_can_be_dropped_on_the_first_screens() {
        let files = Files::new();
        let mut app = first_run(&files);
        let context = egui::Context::default();
        let games = files.0.path().to_owned();
        drop_file(&mut app, &context, games.clone());
        let asked = |app: &App| {
            app.setup
                .as_ref()
                .and_then(Setup::games)
                .map(Path::to_owned)
        };
        assert_eq!(asked(&app), Some(games.clone()));
        // 同じディスクの場所では、まだ決めない。
        fs::create_dir(files.path("別")).unwrap();
        drop_file(&mut app, &context, files.path("別"));
        assert_eq!(asked(&app), Some(games.clone()));
        assert!(app.notice.is_some());
        drop_file(&mut app, &context, "/dev".into());
        assert!(app.setup.is_none());
        assert_eq!(app.settings.games, Some(games));
        assert_eq!(app.settings.backups, Some("/dev".into()));
        // 言語を決める前でも、見せていた言語を覚える。
        assert_eq!(app.settings.language, Some(language()));
    }

    /// ゲームを渡して起動したときは、やめたあとに、最初の画面を出す。
    #[cfg(target_os = "macos")]
    #[test]
    fn the_first_screens_wait_for_the_game() {
        let files = Files::new();
        let mut app = first_run(&files);
        let context = egui::Context::default();
        app.controls = Some(Controls::keyboard_only());
        app.open(&files.path("a.gb"));
        let is_setup_shown = |app: &mut App| {
            update(app, &context, &[]);
            app.setup.is_some() && app.session.is_none()
        };
        assert!(!is_setup_shown(&mut app));
        leave(&mut app);
        assert!(is_setup_shown(&mut app));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn backups_can_be_kept_elsewhere() {
        let files = Files::new();
        let mut app = first_run(&files);
        let games = files.0.path().to_owned();
        app.set_up_games(games.clone());
        let backups = files.path("外付け");
        fs::create_dir(&backups).unwrap();
        app.finish_setup(Some(backups.clone()));
        assert!(app.setup.is_none());
        assert_eq!(app.settings.games.as_ref(), Some(&games));
        assert_eq!(app.settings.backups.as_ref(), Some(&backups));
        let saved = Settings::load(&files.path("data/settings.json"));
        assert_eq!(saved.backups, Some(backups.clone()));
        let chosen = |app: &App| {
            let places = app.places.as_ref().unwrap();
            places.backups.chosen().map(Path::to_owned)
        };
        assert_eq!(chosen(&app), Some(backups));

        // ゲームの置き場を選ぶと、いつもゲームと同じ場所にする。
        app.choose_backups(games.clone());
        assert_eq!(app.settings.backups, None);
        assert_eq!(chosen(&app), Some(games));
        assert_eq!(app.place_names().1, "Same place as games");
    }

    #[test]
    fn videos_go_with_the_backups_until_a_place_is_chosen() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let folder = |app: &App| app.videos_folder(app.settings.videos.as_deref()).unwrap();
        let games = app.settings.games.clone().unwrap();
        assert_eq!(folder(&app), games.join("cartbox-videos"));
        assert_eq!(app.place_names().2, "Same place as backups");
        let [backups, videos] = ["外付け", "動画"].map(|name| files.path(name));
        app.choose_backups(backups.clone());
        assert_eq!(folder(&app), backups.join("cartbox-videos"));

        // 選んだあとは、バックアップの場所を変えても、そのまま。
        app.choose_videos(videos.clone());
        app.choose_backups(games.clone());
        assert_eq!(folder(&app), videos.join("cartbox-videos"));
        assert_eq!(app.place_names().2, videos.display().to_string());
        let saved = Settings::load(&files.path("data/settings.json"));
        assert_eq!(saved.videos, Some(videos.clone()));
        // 動画のフォルダそのものを選んでも、その中にもう1つ作らない。
        app.choose_videos(videos.join("cartbox-videos"));
        assert_eq!(folder(&app), videos.join("cartbox-videos"));

        // バックアップの場所を選ぶと、いつもバックアップと同じ場所にする。
        app.choose_videos(games.clone());
        assert_eq!(app.settings.videos, None);
        assert_eq!(folder(&app), games.join("cartbox-videos"));
    }

    /// 置き場を中のフォルダに選び直しても、続きから始まる。
    #[test]
    fn a_game_goes_on_after_another_folder_is_chosen() {
        let files = Files::new();
        fs::create_dir(files.path("roms")).unwrap();
        fs::rename(files.path("a.gb"), files.path("roms/a.gb")).unwrap();
        let mut app = app_with_shelf(&files);
        app.open(&files.path("roms/a.gb"));
        app.session.as_ref().unwrap().game().run_frame();
        let before = save(&app);
        leave(&mut app);
        app.choose_folder(files.path("roms"));
        app.open(&files.path("roms/a.gb"));
        assert_eq!(save(&app), before);
    }

    #[test]
    fn the_chosen_language_is_remembered() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        assert_eq!(app.settings.language, None);
        // 言語はアプリ全体で1つなので、ほかのテストの文が変わらないよう、いまと同じものを選ぶ。
        app.choose_language(language());
        app.save_settings();
        let app = App::new(Some(files.path("data")));
        assert_eq!(app.settings.language, Some(language()));
    }

    #[test]
    fn the_folder_is_remembered() {
        let files = Files::new();
        app_with_shelf(&files);
        let app = App::new(Some(files.path("data")));
        assert_eq!(app.settings.games, Some(files.0.path().to_owned()));
        assert!(app.error.is_none());

        // 置き場が無くなっていたら、知らせる。
        let mut app = app;
        app.choose_folder(files.path("無い"));
        assert!(app.error.is_some());
    }

    #[test]
    fn showing_the_controller_is_remembered() {
        let files = Files::new();
        let mut app = App::new(Some(files.path("data")));
        assert!(!app.settings.is_controller_shown);
        app.toggle_controller();
        assert!(app.notice.is_none());
        let mut app = App::new(Some(files.path("data")));
        assert!(app.settings.is_controller_shown);
        app.toggle_controller();
        assert!(app.notice.is_some());
        let app = App::new(Some(files.path("data")));
        assert!(!app.settings.is_controller_shown);
    }

    #[test]
    fn leaving_a_game_saves_it_and_its_picture() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let game = files.path("a.gb");
        assert_eq!(app.shelf.games(), [(game.as_path(), None)]);
        app.open(&game);
        for _ in 0..10 {
            app.session.as_ref().unwrap().game().run_frame();
        }
        let expected = save(&app);
        leave(&mut app);
        assert!(app.session.is_none());
        assert_eq!(fs::read(files.save()).unwrap(), expected);
        let label = labels::path(&files.path("data/labels"), "gb", &game);
        assert!(labels::load(&label).is_some());
        // 棚のカセットも、遊んだことになる。
        let played_at = labels::played_at(&label);
        assert!(played_at.is_some());
        assert_eq!(app.shelf.games(), [(game.as_path(), played_at)]);
    }

    #[test]
    fn opening_another_game_updates_the_cartridge_of_the_first_one() {
        let files = Files::new();
        files.add_game("b.gb");
        let mut app = app_with_shelf(&files);
        app.open(&files.path("a.gb"));
        for _ in 0..10 {
            app.session.as_ref().unwrap().game().run_frame();
        }
        app.open(&files.path("b.gb"));
        leave(&mut app);
        let games = app.shelf.games();
        let first = games.iter().find(|(game, _)| *game == files.path("a.gb"));
        assert!(first.unwrap().1.is_some());
    }

    #[test]
    fn a_game_left_on_a_blank_screen_is_the_recent_one() {
        let files = Files::new();
        files.add_blank_game("b.gb");
        let mut app = app_with_shelf(&files);
        app.shelf.set_view(browse::View {
            order: browse::Order::Recent,
            ..Default::default()
        });
        let context = egui::Context::default();
        update(&mut app, &context, &[]);
        update(&mut app, &context, &[key(Key::ArrowRight, true)]);
        update(&mut app, &context, &[key(Key::ArrowRight, false)]);
        assert_eq!(app.shelf.selected(), 1);
        app.open(&files.path("b.gb"));
        app.session.as_ref().unwrap().game().run_frame();
        leave(&mut app);
        // 遊んだものが先頭に来て、選ばれる。
        let (first, played_at) = app.shelf.games()[0];
        assert!(first == files.path("b.gb") && played_at.is_some());
        assert_eq!(app.shelf.selected(), 0);

        update(&mut app, &context, &[]);
        update(&mut app, &context, &[key(Key::ArrowRight, true)]);
        update(&mut app, &context, &[key(Key::ArrowRight, false)]);
        assert_eq!(app.shelf.selected(), 1);
        // 棚に無いゲームで遊んでも、選択は変わらない。
        let others = Files::new();
        app.open(&others.path("a.gb"));
        leave(&mut app);
        assert!(app.session.is_none());
        assert_eq!(app.shelf.selected(), 1);
    }

    #[test]
    fn the_time_played_is_added_up() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let game = files.path("a.gb");
        let playtimes = files.path("data/playtimes.json");
        for expected in ["90", "180"] {
            app.open(&game);
            app.session.as_ref().unwrap().game().played = Duration::from_secs(90);
            leave(&mut app);
            assert!(app.session.is_none());
            let saved = fs::read_to_string(&playtimes).unwrap();
            assert!(saved.contains(&format!(": {expected}")), "{saved}");
        }
    }

    #[test]
    fn the_screen_can_be_put_on_the_label() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let game = files.path("a.gb");
        let cover = labels::path(&files.path("data/covers"), "gb", &game);
        let context = egui::Context::default();
        app.open(&game);
        // まだ何も映っていない。
        app.open_trim();
        assert!(app.error.take().is_some() && app.trim.is_none());
        for _ in 0..60 {
            app.session.as_ref().unwrap().game().run_frame();
        }
        app.open_trim();
        update(&mut app, &context, &[]);
        update(&mut app, &context, &[key(Key::Escape, true)]);
        assert!(app.trim.is_none() && app.session.is_some() && !cover.exists());

        update(&mut app, &context, &[key(Key::Escape, false)]);
        app.open_trim();
        update(&mut app, &context, &[]);
        let before = app.trim.as_ref().unwrap().range();
        // 狭くしてから、右へ動かす。
        update(&mut app, &context, &[key(Key::S, true)]);
        update(&mut app, &context, &[key(Key::S, false)]);
        let narrowed = app.trim.as_ref().unwrap().range();
        assert!(narrowed.width() < before.width());
        update(&mut app, &context, &[key(Key::ArrowRight, true)]);
        update(&mut app, &context, &[key(Key::ArrowRight, false)]);
        let moved = app.trim.as_ref().unwrap().range();
        assert!((moved.left() - narrowed.left() - 1.0).abs() < 0.01);
        update(&mut app, &context, &[key(Key::Enter, true)]);
        assert!(app.error.is_none() && app.notice.is_some() && app.trim.is_none());
        let label = labels::load(&cover).unwrap();
        assert_eq!(label.size[0], moved.width().round() as usize);
    }

    /// 棚の最初のカセットの見た目を変える画面を出し、名前の後ろに「金」と書いている途中にする。
    fn write_name(app: &mut App, context: &egui::Context) {
        update(app, context, &[]);
        update(app, context, &[key(Key::E, true)]);
        update(app, context, &[key(Key::E, false)]);
        update(app, context, &[key(Key::Enter, true)]);
        update(app, context, &[key(Key::Enter, false)]);
        update(app, context, &[Event::Text("金".to_owned())]);
        assert!(app.shelf.is_customizing() && context.wants_keyboard_input());
    }

    #[test]
    fn a_name_being_written_is_kept_when_the_screen_ends() {
        let endings: [fn(&mut App, &Files); 2] = [
            |app, files| app.open(&files.path("a.gb")),
            |app, files| app.choose_folder(files.path("data")),
        ];
        for end in endings {
            let files = Files::new();
            let mut app = app_with_shelf(&files);
            write_name(&mut app, &egui::Context::default());
            let looks = files.path("data/cartridges.json");
            assert!(!looks.exists());
            // 開けなかったときは、書き続けられる。
            app.open(&files.path("無い.gb"));
            assert!(app.shelf.is_customizing() && !looks.exists());
            end(&mut app, &files);
            assert!(!app.shelf.is_customizing() && app.error.is_none());
            let saved = fs::read_to_string(&looks).unwrap();
            assert!(saved.contains("\"a金\""), "{saved}");
        }
    }

    /// アプリの更新を、始めから終わりまで1回行う。
    fn update_app(app: &mut App, context: &egui::Context, raw: RawInput) -> egui::FullOutput {
        let mut frame = eframe::Frame::_new_kittest();
        context.run(raw, |context| {
            eframe::App::update(app, context, &mut frame);
        })
    }

    /// ファイルをウィンドウへドラッグして、画面を1回更新する。
    fn drop_file(app: &mut App, context: &egui::Context, path: PathBuf) {
        let file = egui::DroppedFile {
            path: Some(path),
            ..Default::default()
        };
        let raw = RawInput {
            dropped_files: vec![file],
            ..Default::default()
        };
        update_app(app, context, raw);
    }

    #[test]
    fn dropped_files_are_used_by_their_kind() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        write_name(&mut app, &context);
        let picture = files.path("絵.png");
        let pixels = [1, 2, 3, 255].repeat(4);
        fs::write(&picture, labels::encode(2, 2, &pixels).unwrap()).unwrap();
        drop_file(&mut app, &context, picture);
        let cover = labels::path(&files.path("data/covers"), "gb", &files.path("a.gb"));
        assert!(cover.exists() && app.error.is_none());
        assert!(app.shelf.is_customizing() && app.session.is_none());

        let folder = files.path("別");
        fs::create_dir(&folder).unwrap();
        files.add_game("別/b.gb");
        drop_file(&mut app, &context, folder.clone());
        assert_eq!(app.settings.games.as_ref(), Some(&folder));
        assert_eq!(app.shelf.games(), [(folder.join("b.gb").as_path(), None)]);
        assert!(app.error.is_none() && !app.shelf.is_customizing());

        write_name(&mut app, &context);
        drop_file(&mut app, &context, files.path("a.gb"));
        assert!(app.session.is_some() && !app.shelf.is_customizing());
        assert_eq!(app.game.first(), files.path("a.gb"));
    }

    #[test]
    fn leaving_is_refused_once_when_saving_fails() {
        let files = Files::new();
        let mut app = files.play();
        files.block_saving();
        leave(&mut app);
        assert!(app.session.is_some() && app.error.is_some());
        leave(&mut app);
        assert!(app.session.is_none());
    }

    #[test]
    fn the_explanation_is_gone_after_saving_and_leaving() {
        let files = Files::new();
        let mut app = files.play();
        let blocked = files.block_saving();
        leave(&mut app);
        assert!(app.session.is_some() && app.error.is_some());
        Files::unblock_saving(&blocked);
        leave(&mut app);
        assert!(app.session.is_none() && app.error.is_none());
        assert!(files.save().exists());
    }

    fn key(key: Key, pressed: bool) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// 画面を1回更新し、次の更新までの時間を返す。
    /// 音の装置を開かないよう、ゲームは進めず、操作だけを読む。
    fn update_with(app: &mut App, context: &egui::Context, raw: RawInput) -> Duration {
        let raw = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(820.0, 740.0),
            )),
            ..raw
        };
        let output = context.run(raw, |context| {
            app.show_screen(context, |app, context| {
                assert!(app.assign.is_none());
                if app.session.is_none() {
                    return Buttons::default();
                }
                let controls = app.controls.as_mut().unwrap();
                let input = controls.read(context, &app.settings.gamepad, true);
                input.pads[0].buttons_with_stick()
            });
        });
        output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    }

    fn update(app: &mut App, context: &egui::Context, events: &[Event]) {
        let raw = RawInput {
            events: events.to_vec(),
            ..RawInput::default()
        };
        update_with(app, context, raw);
    }

    fn touch(app: &mut App, button: Button) {
        let controls = app.controls.as_mut().unwrap();
        controls.touch(Buttons::from_iter([button]));
    }

    /// ゲームパッドで、`down` だけを押したままにする。
    fn hold(app: &mut App, down: &[Button]) {
        app.controls.as_mut().unwrap().plug(Gamepad {
            down: down.iter().copied().collect(),
            ..Default::default()
        });
    }

    /// メニューを開ききるか、閉じきるか、暗くなりきるまで待つ。
    fn finish_menu(app: &mut App, context: &egui::Context) {
        app.menu.as_mut().unwrap().skip(Duration::from_secs(5));
        update(app, context, &[]);
    }

    /// キーを押して離す。
    fn tap(app: &mut App, context: &egui::Context, pressed: Key) {
        update(app, context, &[key(pressed, true)]);
        update(app, context, &[key(pressed, false)]);
    }

    /// メニューを開き、電源ボタンを選ぶ。
    fn pick_power(app: &mut App, context: &egui::Context) {
        tap(app, context, Key::Escape);
        finish_menu(app, context);
        tap(app, context, Key::ArrowLeft);
    }

    #[test]
    fn games_stop_while_the_menu_is_open() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.open(&files.path("a.gb"));
        // 進む前に止まっても、保存するものがあるようにする。
        app.session.as_ref().unwrap().game().run_frame();
        app.session.as_mut().unwrap().start(&context);
        tap(&mut app, &context, Key::Escape);
        let stopped = save(&app);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(save(&app), stopped);
        // 開いたときに、保存も済ませる。
        assert_eq!(fs::read(files.save()).unwrap(), stopped);

        // もう一度押すと、引っ込んでから、ゲームに戻る。
        finish_menu(&mut app, &context);
        tap(&mut app, &context, Key::Escape);
        assert!(app.menu.is_some());
        finish_menu(&mut app, &context);
        assert!(app.menu.is_none() && app.session.is_some());
    }

    #[test]
    fn a_button_that_closes_the_menu_does_not_reach_the_game() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.open(&files.path("a.gb"));
        tap(&mut app, &context, Key::Escape);
        finish_menu(&mut app, &context);
        update(&mut app, &context, &[key(Key::X, true)]);
        finish_menu(&mut app, &context);
        assert!(app.menu.is_none());
        let mut read = |events: &[Event]| {
            update(&mut app, &context, events);
            app.controls.as_ref().unwrap().is_ignoring()
        };
        assert!(read(&[]));
        assert!(!read(&[key(Key::X, false)]));
    }

    #[test]
    fn screens_opened_from_the_menu_return_to_it() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.open(&files.path("a.gb"));
        for _ in 0..60 {
            app.session.as_ref().unwrap().game().run_frame();
        }
        tap(&mut app, &context, Key::Escape);
        finish_menu(&mut app, &context);
        tap(&mut app, &context, Key::ArrowRight);
        tap(&mut app, &context, Key::X);
        assert!(app.preferences.is_some());
        // 左の項目の、一番上の「このゲーム」。
        tap(&mut app, &context, Key::A);
        tap(&mut app, &context, Key::A);
        tap(&mut app, &context, Key::X);
        assert!(app.trim.is_some());
        update(&mut app, &context, &[key(Key::Enter, true)]);
        // 貼るのに押したままのボタンで、また開かない。
        update(&mut app, &context, &[]);
        assert!(app.trim.is_none() && app.preferences.is_some() && app.notice.is_some());
        update(&mut app, &context, &[key(Key::Enter, false)]);

        tap(&mut app, &context, Key::C);
        assert!(app.assign.is_some());
        tap(&mut app, &context, Key::Escape);
        assert!(app.assign.is_none() && app.preferences.is_some());
        // 画面のコントローラーは、設定の画面でも切り替わる。
        tap(&mut app, &context, Key::H);
        assert!(app.settings.is_controller_shown);
        tap(&mut app, &context, Key::H);
        tap(&mut app, &context, Key::Escape);
        assert!(app.preferences.is_none() && app.menu.as_ref().unwrap().is_open());
        // 画面のコントローラーは、メニューの間は切り替えない。
        tap(&mut app, &context, Key::H);
        assert!(!app.settings.is_controller_shown);
    }

    #[test]
    fn the_left_stick_moves_the_menu() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.open(&files.path("a.gb"));
        for _ in 0..60 {
            app.session.as_ref().unwrap().game().run_frame();
        }
        tap(&mut app, &context, Key::Escape);
        finish_menu(&mut app, &context);
        // 右隣の、設定を選ぶ。
        let mut tilted = Gamepad::default();
        tilted.left.x = i16::MAX;
        app.controls.as_mut().unwrap().plug(tilted);
        update(&mut app, &context, &[]);
        hold(&mut app, &[Button::East]);
        update(&mut app, &context, &[]);
        assert!(app.preferences.is_some());
    }

    #[test]
    fn both_sticks_open_and_close_the_menu() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.open(&files.path("a.gb"));
        hold(&mut app, &controls::MENU);
        update(&mut app, &context, &[]);
        assert!(app.menu.is_some());
        // 押したままでは、閉じない。
        finish_menu(&mut app, &context);
        assert!(app.menu.as_ref().unwrap().is_open());

        hold(&mut app, &[]);
        update(&mut app, &context, &[]);
        hold(&mut app, &controls::MENU);
        update(&mut app, &context, &[]);
        assert!(!app.menu.as_ref().unwrap().is_open());
        finish_menu(&mut app, &context);
        assert!(app.menu.is_none());
        // 押したままでは、また開かない。
        update(&mut app, &context, &[]);
        assert!(app.menu.is_none() && app.session.is_some());
    }

    #[test]
    fn both_sticks_do_nothing_in_the_background() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.open(&files.path("a.gb"));
        let press = |app: &mut App, focused| {
            hold(app, &[]);
            update(app, &context, &[]);
            hold(app, &controls::MENU);
            let raw = RawInput {
                focused,
                ..RawInput::default()
            };
            update_with(app, &context, raw);
        };
        press(&mut app, false);
        assert!(app.menu.is_none());
        press(&mut app, true);
        finish_menu(&mut app, &context);
        press(&mut app, false);
        assert!(app.menu.as_ref().unwrap().is_open());
    }

    #[test]
    fn the_volume_is_shown_on_every_screen() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.open(&files.path("a.gb"));
        for _ in 0..60 {
            app.session.as_ref().unwrap().game().run_frame();
        }
        tap(&mut app, &context, Key::Escape);
        finish_menu(&mut app, &context);
        let is_shown = |app: &mut App| {
            let raw = RawInput {
                events: vec![key(Key::Num9, true), key(Key::Num9, false)],
                ..RawInput::default()
            };
            update_app(app, &context, raw);
            app.volume_changed_at.take().is_some()
        };
        assert!(is_shown(&mut app));
        for opened in [Key::T, Key::C] {
            tap(&mut app, &context, opened);
            assert!(app.trim.is_some() || app.assign.is_some());
            assert!(is_shown(&mut app), "{opened:?}");
            tap(&mut app, &context, Key::Escape);
            assert!(is_shown(&mut app), "{opened:?} を閉じたあと");
        }
        // 引っ込む途中と、電源を切ったあと。
        let endings: [fn(&mut Menu); 2] = [Menu::close, Menu::turn_off];
        for end in endings {
            let mut menu = Menu::new(None);
            menu.skip(Duration::from_secs(5));
            end(&mut menu);
            app.menu = Some(menu);
            assert!(is_shown(&mut app));
        }
    }

    #[test]
    fn keys_do_nothing_after_the_power_is_off() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.open(&files.path("a.gb"));
        pick_power(&mut app, &context);
        tap(&mut app, &context, Key::X);
        for pressed in [Key::Escape, Key::C, Key::T] {
            tap(&mut app, &context, pressed);
            assert!(app.session.is_some() && app.assign.is_none() && app.trim.is_none());
        }
        finish_menu(&mut app, &context);
        assert!(app.session.is_none() && app.menu.is_none());
    }

    /// ウィンドウをゲームの形に合わせる処理だけを動かし、ウィンドウへの頼みごとを返す。
    /// 音の装置を開かないよう、アプリの更新は通さない。`is_fullscreen` は、いまフル画面か。
    fn commands(
        app: &mut App,
        context: &egui::Context,
        is_fullscreen: bool,
    ) -> Vec<egui::ViewportCommand> {
        let mut raw = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE.into())),
            ..RawInput::default()
        };
        let viewport = raw.viewports.entry(raw.viewport_id).or_default();
        viewport.fullscreen = Some(is_fullscreen);
        viewport.monitor_size = Some(vec2(1440.0, 900.0));
        let output = context.run(raw, |context| {
            app.follow_fullscreen(context);
            app.fit_window(context);
        });
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .clone()
    }

    #[test]
    fn the_window_fits_the_game_while_only_the_screen_is_shown() {
        use egui::ViewportCommand::InnerSize;

        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.settings.is_bare = true;
        assert_eq!(commands(&mut app, &context, false), []);
        app.open(&files.path("a.gb"));
        // まだ何も映っていない。
        assert_eq!(commands(&mut app, &context, false), []);
        let session = app.session.as_ref().unwrap();
        app.screens.update(&context, session.game().core.as_ref());
        // フル画面の間は変えない。
        assert_eq!(commands(&mut app, &context, true), []);
        assert_eq!(commands(&mut app, &context, false), []);
        app.windowed_at = app.windowed_at.map(|at| at - WINDOWED);
        let fitted = InnerSize(vec2(800.0, 720.0));
        assert_eq!(commands(&mut app, &context, false), [fitted]);
        assert_eq!(commands(&mut app, &context, false), []);

        let original = InnerSize(SIZE.into());
        app.settings.is_bare = false;
        let restored = commands(&mut app, &context, false);
        assert_eq!(restored, std::slice::from_ref(&original));
        app.settings.is_bare = true;
        assert_eq!(commands(&mut app, &context, false).len(), 1);
        leave(&mut app);
        assert_eq!(commands(&mut app, &context, false), [original]);
        assert_eq!(commands(&mut app, &context, false), []);
    }

    #[test]
    fn the_window_returns_to_its_size_after_zooming() {
        use egui::ViewportCommand::InnerSize;

        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.settings.is_bare = true;
        app.open(&files.path("a.gb"));
        let session = app.session.as_ref().unwrap();
        app.screens.update(&context, session.game().core.as_ref());
        assert_eq!(commands(&mut app, &context, false).len(), 1);

        context.set_zoom_factor(2.0);
        assert_eq!(commands(&mut app, &context, false), []);
        app.settings.is_bare = false;
        // 2倍に拡大しているので、半分の長さで、元と同じ大きさになる。
        let original = InnerSize(Vec2::from(SIZE) / 2.0);
        assert_eq!(commands(&mut app, &context, false), [original]);
    }

    /// F を押して離し、アプリを1回更新して、ウィンドウへの頼みごとを返す。
    fn press_f(
        app: &mut App,
        context: &egui::Context,
        is_fullscreen: bool,
    ) -> Vec<egui::ViewportCommand> {
        let mut raw = RawInput {
            events: vec![key(Key::F, true), key(Key::F, false)],
            ..RawInput::default()
        };
        let viewport = raw.viewports.entry(raw.viewport_id).or_default();
        viewport.fullscreen = Some(is_fullscreen);
        let output = update_app(app, context, raw);
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .clone()
    }

    #[test]
    fn the_full_screen_is_toggled_and_remembered() {
        use egui::ViewportCommand::Fullscreen;

        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        let load = || Settings::load(&files.path("data/settings.json"));
        for is_fullscreen in [false, true] {
            let sent = press_f(&mut app, &context, is_fullscreen);
            assert_eq!(sent, [Fullscreen(!is_fullscreen)]);
            assert_eq!(load().is_fullscreen, is_fullscreen);
        }
        update_app(&mut app, &context, RawInput::default());
        assert!(!load().is_fullscreen);
    }

    #[test]
    fn writing_a_name_does_not_toggle_the_full_screen() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        write_name(&mut app, &context);
        let sent = press_f(&mut app, &context, false);
        let is_toggle = |command: &_| matches!(command, egui::ViewportCommand::Fullscreen(_));
        assert!(!sent.iter().any(is_toggle), "{sent:?}");
        assert!(app.shelf.is_customizing() && context.wants_keyboard_input());
    }

    #[test]
    fn what_is_chosen_in_the_settings_is_remembered() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.open(&files.path("a.gb"));
        let color = app.settings.casing();
        tap(&mut app, &context, Key::Escape);
        finish_menu(&mut app, &context);
        for pressed in [
            Key::ArrowRight,
            Key::X,
            // 広さ、本体の色の順に変える。
            Key::ArrowRight,
            Key::ArrowDown,
            Key::ArrowRight,
        ] {
            tap(&mut app, &context, pressed);
        }
        let settings = Settings::load(&files.path("data/settings.json"));
        assert_eq!(settings.casing(), color + 1);
        assert!(settings.is_bare);
        // 閉じたボタンでは、メニューまで閉じない。
        tap(&mut app, &context, Key::Z);
        assert!(app.preferences.is_none() && app.menu.as_ref().unwrap().is_open());
    }

    fn logged(app: &App) -> Vec<String> {
        let entries = app.journal.entries(|_| true).into_iter();
        entries.map(|entry| entry.text).collect()
    }

    #[test]
    fn what_happens_is_logged_and_can_be_replayed() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        app.start_journal(&files.path("data"));
        let context = egui::Context::default();
        app.open(&files.path("a.gb"));
        for _ in 0..120 {
            app.session.as_ref().unwrap().game().run_frame();
        }
        let mut input = Input::default();
        input.pads[0].buttons.set(Button::East, true);
        // 押したままでは、1回だけ残る。
        for _ in 0..3 {
            app.log_input(&input);
        }
        pick_power(&mut app, &context);
        tap(&mut app, &context, Key::X);
        finish_menu(&mut app, &context);
        assert!(app.session.is_none());
        app.open(&files.path("無い.gb"));
        app.log_error();
        app.log_error();
        let logged = logged(&app);
        let position = |text: &str| logged.iter().position(|one| one.contains(text));
        let order = ["Started “a”", "A", "Opened the menu", "Ended “a”"];
        let order =
            order.map(|text| position(text).unwrap_or_else(|| panic!("{text}: {logged:?}")));
        assert!(order.is_sorted(), "{logged:?}");
        assert!(position("Saved").is_some(), "{logged:?}");
        assert_eq!(logged.iter().filter(|text| *text == "A").count(), 1);
        let errors = app.journal.entries(|kind| kind == Kind::Error);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors.iter().all(|error| error.count == 1));

        let recordings = plays::find(&app.plays_folders(&files.path("a.gb")));
        assert_eq!(recordings.len(), 1);
        assert!(recordings[0].length.as_secs() >= 1 && recordings[0].picture().exists());
        let recording = recordings[0].path.display().to_string();
        let out = files.path("out");
        recording::replay(&[recording, out.display().to_string()]).unwrap();
        assert!(out.join("end.png").exists());
    }

    /// 遊んだものが並び、選んだ長さを覚える。
    #[test]
    #[cfg(target_os = "macos")]
    fn plays_can_be_turned_into_videos() {
        let files = Files::new();
        files.add_game("b.gb");
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.open(&files.path("a.gb"));
        for _ in 0..120 {
            app.session.as_ref().unwrap().game().run_frame();
        }
        leave(&mut app);
        update(&mut app, &context, &[]);
        app.open_videos();
        update(&mut app, &context, &[]);
        tap(&mut app, &context, Key::ArrowRight);
        assert_eq!(
            Settings::load(&files.path("data/settings.json")).video_minutes(),
            45
        );
        // 閉じるのに押したキーで、棚を動かさない。
        tap(&mut app, &context, Key::Z);
        assert!(app.videos.is_none() && app.session.is_none() && app.error.is_none());
        // 別のゲームを始めると、閉じる。
        app.open_videos();
        app.open(&files.path("a.gb"));
        assert!(app.videos.is_none() && app.session.is_some());
    }

    /// 置き場を読めないときは、遊んだ記録が無いことにしない。
    #[test]
    fn the_videos_screen_tells_when_the_games_cannot_be_read() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        let shows = |app: &mut App, text: &str| {
            app.error = None;
            app.open_videos();
            let output = update_app(app, &context, RawInput::default());
            output.shapes.iter().any(|one| match &one.shape {
                egui::Shape::Text(shape) => shape.galley.text() == text,
                _ => false,
            })
        };
        assert!(shows(&mut app, text!("film.empty")));
        app.choose_folder(files.path("無い"));
        assert!(shows(&mut app, text!("video.disconnected")));
    }

    /// メニューを出さずに、遊んでいる途中から開いたとき。
    #[test]
    fn buttons_that_close_the_settings_do_not_reach_the_game() {
        for closing in [Key::Z, Key::L] {
            let files = Files::new();
            let mut app = app_with_shelf(&files);
            let context = egui::Context::default();
            app.open(&files.path("a.gb"));
            tap(&mut app, &context, Key::L);
            assert!(app.preferences.is_some() && app.menu.is_none());
            // 画面を出している間から、押したままのボタン。
            update(&mut app, &context, &[key(Key::X, true)]);
            update(&mut app, &context, &[key(closing, true)]);
            assert!(app.preferences.is_none(), "{closing:?}");
            update(&mut app, &context, &[]);
            assert!(app.controls.as_ref().unwrap().is_ignoring(), "{closing:?}");
        }
    }

    #[test]
    fn changing_one_setting_does_not_change_the_others() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.open_preferences(Section::Screen);
        update(&mut app, &context, &[]);
        tap(&mut app, &context, Key::ArrowRight);
        assert!(app.settings.is_bare && app.settings.casing.is_none());
        let logged = logged(&app);
        let expected = ["Opened settings", "Changed the view to “Screen only”"];
        assert!(logged.ends_with(&expected.map(str::to_owned)), "{logged:?}");
    }

    #[test]
    fn the_log_is_opened_and_closed_with_a_key() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        tap(&mut app, &context, Key::L);
        assert!(app.preferences.as_ref().unwrap().section() == Section::Log);
        tap(&mut app, &context, Key::L);
        assert!(app.preferences.is_none());
        // ほかの項目を出している間は、ログに替わる。
        app.open_preferences(Section::Sound);
        update(&mut app, &context, &[]);
        tap(&mut app, &context, Key::L);
        assert!(app.preferences.as_ref().unwrap().section() == Section::Log);
    }

    #[test]
    fn the_settings_are_opened_from_the_shelf() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.open_preferences(Section::Screen);
        update(&mut app, &context, &[]);
        tap(&mut app, &context, Key::ArrowDown);
        tap(&mut app, &context, Key::ArrowDown);
        assert!(app.preferences.is_some() && app.shelf.games().len() == 1);
        tap(&mut app, &context, Key::Escape);
        assert!(app.preferences.is_none() && app.session.is_none());
        // ゲームを開くと、設定の画面は残らない。
        app.open_preferences(Section::Screen);
        app.open(&files.path("a.gb"));
        assert!(app.preferences.is_none() && app.session.is_some());
    }

    #[test]
    fn opening_a_game_closes_the_menu() {
        let files = Files::new();
        files.add_game("b.gb");
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        app.open(&files.path("a.gb"));
        tap(&mut app, &context, Key::Escape);
        app.open(&files.path("無い.gb"));
        assert!(app.menu.is_some());
        app.open(&files.path("b.gb"));
        assert!(app.menu.is_none() && app.session.is_some());
    }

    #[test]
    fn buttons_held_while_leaving_do_nothing_on_the_shelf() {
        for held in [Key::X, Key::Enter] {
            let files = Files::new();
            files.add_game("b.gb");
            let mut app = app_with_shelf(&files);
            let context = egui::Context::default();
            // 棚から始めたときと同じように、前に棚で読んだボタンがある。
            update(&mut app, &context, &[]);
            app.open(&files.path("a.gb"));
            pick_power(&mut app, &context);
            update(&mut app, &context, &[key(held, true)]);
            finish_menu(&mut app, &context);
            assert!(app.session.is_none());
            for _ in 0..2 {
                let state = (app.shelf.selected(), app.shelf.inserting());
                assert_eq!(state, (0, None), "{held:?}");
                update(&mut app, &context, &[]);
            }

            update(&mut app, &context, &[key(held, false)]);
            update(&mut app, &context, &[key(held, true)]);
            let state = (app.shelf.selected(), app.shelf.inserting());
            assert_eq!(state, (0, Some(0)), "{held:?}");
        }
    }

    #[test]
    fn a_button_touched_while_leaving_does_nothing_on_the_shelf() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        update(&mut app, &context, &[]);
        app.open(&files.path("a.gb"));
        pick_power(&mut app, &context);
        tap(&mut app, &context, Key::X);
        touch(&mut app, Button::East);
        finish_menu(&mut app, &context);
        assert!(app.session.is_none());
        update(&mut app, &context, &[]);
        assert_eq!(app.shelf.inserting(), None);
        touch(&mut app, Button::East);
        update(&mut app, &context, &[]);
        assert_eq!(app.shelf.inserting(), Some(0));
    }

    #[test]
    fn buttons_pressed_in_the_background_are_ignored() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        update(&mut app, &context, &[]);
        for focused in [false, false, true] {
            touch(&mut app, Button::East);
            let raw = RawInput {
                focused,
                ..RawInput::default()
            };
            update_with(&mut app, &context, raw);
            assert_eq!(app.shelf.inserting(), None);
        }
        update(&mut app, &context, &[]);
        assert_eq!(app.shelf.inserting(), None);
        touch(&mut app, Button::East);
        update(&mut app, &context, &[]);
        assert_eq!(app.shelf.inserting(), Some(0));
    }

    #[test]
    fn the_way_the_shelf_is_sorted_is_remembered() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        update(&mut app, &context, &[]);
        update(&mut app, &context, &[key(Key::S, true)]);
        update(&mut app, &context, &[key(Key::S, false)]);
        assert_eq!(app.shelf.view().tab, browse::Tab::Favorites);
        let settings = Settings::load(&files.path("data/settings.json"));
        assert_eq!(settings.shelf, *app.shelf.view());
        let app = App::new(Some(files.path("data")));
        assert_eq!(*app.shelf.view(), settings.shelf);
    }

    #[test]
    fn the_shelf_keeps_updating_slowly_in_the_background() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        let mut delay = Duration::ZERO;
        // 出し始めは、egui が続けて更新を求める。
        for _ in 0..3 {
            let raw = RawInput {
                focused: false,
                ..RawInput::default()
            };
            delay = update_with(&mut app, &context, raw);
        }
        assert!(delay > SHELF_INTERVAL && delay <= BACKGROUND_INTERVAL);
    }

    #[test]
    fn cartridges_appear_when_the_folder_comes_back() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        let folder = files.path("ディスク");
        app.choose_folder(folder.clone());
        assert!(app.error.is_some());
        // 知らせは、読み直すたびに出し直さない。
        app.error = None;
        app.shelf.expire_failure();
        update(&mut app, &context, &[]);
        assert!(app.error.is_none() && app.shelf.games().is_empty());

        fs::create_dir(&folder).unwrap();
        files.add_game("ディスク/c.gb");
        app.error = Some(("読めません".to_owned(), Instant::now()));
        app.shelf.expire_failure();
        // 後ろにある間も、読み直す。
        let raw = RawInput {
            focused: false,
            ..RawInput::default()
        };
        update_with(&mut app, &context, raw);
        assert_eq!(app.shelf.games(), [(folder.join("c.gb").as_path(), None)]);
        assert!(app.error.is_none());
    }

    #[test]
    fn a_game_added_to_the_previous_folder_is_announced() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        let folders = ["前", "次"].map(|name| files.path(name));
        for folder in &folders {
            fs::create_dir(folder).unwrap();
        }
        app.choose_folder(folders[0].clone());
        let tool = app.shelf.connect_fake_tool();
        update(&mut app, &context, &[]);
        app.choose_folder(folders[1].clone());
        tool.add(&folders[0].join("PS1/GAME-1.cue"));
        update(&mut app, &context, &[]);
        let (notice, _) = app.error.take().unwrap();
        let folder = folders[0].join("PS1");
        assert_eq!(notice, format!("“{}”: 足しました", folder.display()));
    }

    #[test]
    fn holding_the_button_does_not_skip_the_confirmation() {
        let files = Files::new();
        let mut app = files.play();
        app.controls = Some(Controls::keyboard_only());
        let context = egui::Context::default();
        files.block_saving();
        pick_power(&mut app, &context);
        app.error = None;
        for _ in 0..2 {
            update(&mut app, &context, &[key(Key::Enter, true)]);
            assert!(app.menu.as_ref().unwrap().is_open() && app.error.is_some());
        }
        update(&mut app, &context, &[key(Key::Enter, false)]);
        update(&mut app, &context, &[key(Key::Enter, true)]);
        assert!(!app.menu.as_ref().unwrap().is_open());
        finish_menu(&mut app, &context);
        assert!(app.session.is_none());
    }

    #[test]
    fn games_stop_while_the_mapping_is_changed() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        update(&mut app, &context, &[]);
        app.open(&files.path("a.gb"));
        app.session.as_mut().unwrap().start(&context);
        update(&mut app, &context, &[key(Key::Z, true), key(Key::C, true)]);
        assert!(app.assign.is_some());
        let stopped = save(&app);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(save(&app), stopped);

        // Esc は、ゲームではなく、割り当ての画面だけを閉じる。
        update(&mut app, &context, &[key(Key::Escape, true)]);
        assert!(app.assign.is_none() && app.session.is_some());
        // 閉じる前から押しているボタンは、ゲームに届かない。
        let read = |app: &mut App| {
            let mut input = Input::default();
            let _ = context.run(RawInput::default(), |context| {
                let controls = app.controls.as_mut().unwrap();
                input = controls.read(context, &app.settings.gamepad, true);
            });
            input.pads[0].buttons
        };
        assert_eq!(read(&mut app), Buttons::default());
        update(&mut app, &context, &[key(Key::Z, false)]);
        update(&mut app, &context, &[key(Key::Z, true)]);
        assert_eq!(read(&mut app), Buttons::from_iter([Button::South]));
    }

    #[test]
    fn opening_the_mapping_saves_the_game() {
        let files = Files::new();
        let mut app = files.play();
        app.controls = Some(Controls::keyboard_only());
        assert!(!files.save().exists());
        update(&mut app, &egui::Context::default(), &[key(Key::C, true)]);
        assert!(app.assign.is_some() && app.error.is_none());
        assert_eq!(fs::read(files.save()).unwrap(), save(&app));
    }

    #[test]
    fn opening_a_game_closes_the_mapping() {
        let files = Files::new();
        files.add_game("b.gb");
        let mut app = app_with_shelf(&files);
        app.open(&files.path("a.gb"));
        update(&mut app, &egui::Context::default(), &[key(Key::C, true)]);
        assert!(app.assign.is_some());
        app.open(&files.path("b.gb"));
        assert!(app.assign.is_none() && app.session.is_some());
    }

    #[test]
    fn the_mapping_can_be_opened_from_the_shelf() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        update(&mut app, &context, &[]);
        update(&mut app, &context, &[key(Key::C, true)]);
        assert!(app.assign.is_some());
        // 最初の働きを選んだまま、キーボードの B で閉じる。
        update(&mut app, &context, &[]);
        update(&mut app, &context, &[key(Key::Z, true)]);
        assert!(app.assign.is_none());
        update(&mut app, &context, &[]);
        assert_eq!(app.shelf.inserting(), None);
    }

    /// 棚の最初のカセットを差して、電源を入れる。
    fn turn_on(app: &mut App, context: &egui::Context) {
        update(app, context, &[]);
        update(app, context, &[key(Key::X, true)]);
        app.shelf.skip(Duration::from_secs(5));
        update(app, context, &[key(Key::X, false)]);
        assert!(!app.shelf.is_on());
        update(app, context, &[key(Key::X, true)]);
        update(app, context, &[key(Key::X, false)]);
        assert!(app.shelf.is_on());
    }

    #[test]
    fn the_mapping_cannot_be_opened_after_the_power_is_on() {
        let files = Files::new();
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        turn_on(&mut app, &context);
        update(&mut app, &context, &[key(Key::C, true)]);
        assert!(app.assign.is_none() && app.shelf.is_on());
        update(&mut app, &context, &[key(Key::C, false)]);
        // ゲーム中は、棚の電源が入ったままでも開ける。
        app.open(&files.path("a.gb"));
        assert!(app.shelf.is_on());
        update(&mut app, &context, &[key(Key::C, true)]);
        assert!(app.assign.is_some());
    }

    #[test]
    fn the_shelf_stays_when_the_game_is_gone_after_the_power_is_on() {
        let files = Files::new();
        files.add_game("b.gb");
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        turn_on(&mut app, &context);
        fs::remove_file(files.path("a.gb")).unwrap();
        app.shelf.skip(Duration::from_secs(5));
        assert!(app.error.is_none());
        update(&mut app, &context, &[]);
        assert!(app.session.is_none() && app.error.is_some());
        assert!(!app.shelf.is_on());

        update(&mut app, &context, &[key(Key::ArrowRight, true)]);
        update(&mut app, &context, &[key(Key::X, true)]);
        assert_eq!((app.shelf.selected(), app.shelf.inserting()), (1, Some(1)));
    }

    #[test]
    fn a_cartridge_being_inserted_is_forgotten_when_another_game_is_opened() {
        let files = Files::new();
        files.add_game("b.gb");
        let mut app = app_with_shelf(&files);
        let context = egui::Context::default();
        update(&mut app, &context, &[]);
        update(&mut app, &context, &[key(Key::X, true)]);
        assert_eq!(app.shelf.inserting(), Some(0));
        app.open(&files.path("b.gb"));
        leave(&mut app);
        assert_eq!(app.shelf.inserting(), None);
        update(&mut app, &context, &[]);
        assert!(app.session.is_none());
    }

    #[test]
    fn relative_paths_start_from_the_current_folder() {
        let folder = std::env::current_dir().unwrap();
        assert_eq!(absolute("a.gb".into()), folder.join("a.gb"));
        assert_eq!(absolute("./中/a.gb".into()), folder.join("中/a.gb"));
        let path = folder.join("a.gb");
        assert_eq!(absolute(path.clone()), path);
    }

    /// 条件を満たすまで待つ。
    fn wait_until(mut is_done: impl FnMut() -> bool) {
        let started_at = Instant::now();
        while !is_done() {
            assert!(started_at.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn games_run_by_themselves_until_stopped() {
        let files = Files::new();
        let mut app = files.play();
        let context = egui::Context::default();
        for _ in 0..2 {
            app.session.as_mut().unwrap().start(&context);
            for _ in 0..3 {
                app.session.as_ref().unwrap().game().has_advanced = false;
                wait_until(|| app.session.as_ref().unwrap().game().has_advanced);
            }
            app.session.as_mut().unwrap().stop();
            let stopped = save(&app);
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(save(&app), stopped);
        }
    }

    #[test]
    fn reopening_a_running_game_loses_nothing() {
        let files = Files::new();
        let mut app = files.play();
        app.session
            .as_mut()
            .unwrap()
            .start(&egui::Context::default());
        app.open(&files.path("a.gb"));
        assert!(app.error.is_none());
        assert_eq!(fs::read(files.save()).unwrap(), save(&app));
    }

    #[test]
    fn a_changed_disc_is_used_the_next_time() {
        let files = Files::new();
        let folder = files.path("ディスク");
        fs::create_dir(&folder).unwrap();
        let [one, two] =
            [1, 2].map(|disc| systems::tests::put_disc(&folder, &format!("G (Disc {disc})")));
        let mut app = App::new(Some(files.path("data")));
        app.choose_folder(folder.clone());
        app.open(&one);
        assert!(app.session.is_some(), "{:?}", app.error);
        assert_eq!(app.game.inserted(), 0);
        app.insert_disc(1);
        assert_eq!((app.game.inserted(), app.error.is_none()), (1, true));
        app.insert_disc(2);
        assert_eq!((app.game.inserted(), app.error.is_some()), (1, true));
        app.leave_game();

        let mut app = App::new(Some(files.path("data")));
        app.open(&one);
        assert_eq!((app.game.first(), app.game.inserted()), (&*one, 1));
        // セーブは、どのディスクを入れていても、1枚目のもの。
        app.session.as_ref().unwrap().flush().unwrap();
        assert!(!two.with_extension("sav").exists());
        app.insert_disc(0);
        app.leave_game();
        assert_eq!(app.shelf.files(&one).inserted(), 0);
        // 組にする前に、2枚目だけで遊んだ記録も使う。
        let folders = app.plays_folders_of_set(&app.shelf.files(&one));
        let [first, second] = [&one, &two].map(|disc| app.plays_folders(disc));
        assert_eq!(folders[..first.len()], first);
        assert!(second.iter().all(|folder| folders.contains(folder)));
        assert_eq!(HashSet::<_>::from_iter(&folders).len(), folders.len());
        assert!(
            !files.path("data/discs.json").exists() || {
                let saved = fs::read_to_string(files.path("data/discs.json")).unwrap();
                saved.trim() == "{}"
            }
        );
    }

    #[test]
    fn a_disc_opened_directly_is_used_the_next_time() {
        let files = Files::new();
        let folder = files.path("ディスク");
        fs::create_dir(&folder).unwrap();
        let [single, one, two] =
            ["A", "G (Disc 1)", "G (Disc 2)"].map(|name| systems::tests::put_disc(&folder, name));
        let mut app = App::new(Some(files.path("data")));
        app.choose_folder(folder.clone());
        // 1枚だけのゲームでは、何も覚えない。
        app.open(&single);
        assert!(app.session.is_some(), "{:?}", app.error);
        assert!(!files.path("data/discs.json").exists());
        app.open(&two);
        assert_eq!((app.game.first(), app.game.inserted()), (&*one, 1));
        app.leave_game();
        assert_eq!(app.shelf.files(&one).inserted(), 1);

        let mut app = App::new(Some(files.path("data")));
        app.open(&one);
        assert_eq!(app.game.inserted(), 1);
    }
}
