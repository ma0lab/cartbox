//! 操作の記録をもう一度動かして、動画にする。画面とは別のスレッドで作る。

use std::cmp::Ordering;
use std::fmt::Display;
use std::fs;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};
use std::{process, thread};

use cartbox_core_api::{Core, Detail};
use cartbox_text::text;
use eframe::egui;

use crate::movie::{Canvas, Format, Movie};
use crate::recording::{Replay, frame_length};
use crate::sets::GameFiles;

/// 動画の高さの下限。ドットがはっきり見え、動画のサイトでも画質が落ちにくい大きさにする。
const LEAST_HEIGHT: f32 = 1440.0;
/// 書きかけのファイルの名前の終わり。
const DRAFT: &str = ".part.mp4";
/// これだけ書き足されていなければ、もう使っていない。
const OLD_DRAFT: Duration = Duration::from_secs(3600);
/// やめるときに、書きかけのファイルが消えるのを待つ長さ。画面を固めないよう、残りは待たない。
const LONGEST_STOP: Duration = Duration::from_secs(2);
/// 動画に入れる範囲の、これだけ前から、細かい絵を描く。前のフレームの絵を使うゲームがある。
const WARM_UP: Duration = Duration::from_secs(1);
/// 動画にせずに動かすだけのときの、同じ長さを動画にするときと比べた手間。
const SKIPPING: f32 = 0.3;
/// 残り時間を見積もるまでに待つ時間。
const ESTIMATE_AFTER: Duration = Duration::from_secs(2);

/// できた動画。
#[derive(Debug, PartialEq, Eq)]
pub struct Film {
    pub path: PathBuf,
    /// 元のプレイのとおりにならなかったこと。
    pub trouble: Option<Trouble>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// ここ（秒）から、違う動きになった。
    Differs(u64),
    /// 記録がこわれていて、途中までになった。
    CutOff,
}

/// 動画に入れる、1回のプレイの中の範囲。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scene {
    /// 操作の記録。
    pub recording: PathBuf,
    pub from: Duration,
    pub to: Duration,
}

impl Scene {
    /// `time` に終わるフレームが、範囲の前・中・後のどれか。続きの範囲とは、抜けも重なりも無い。
    fn compare(&self, time: Duration) -> Ordering {
        // 範囲は、ミリ秒で決めてある。
        let time = time.as_millis();
        if time > self.to.as_millis() {
            Ordering::Greater
        } else if time > self.from.as_millis() {
            Ordering::Equal
        } else {
            Ordering::Less
        }
    }
}

/// 作る動画。
pub struct Order {
    /// つなぐ順に並べたもの。
    pub scenes: Vec<Scene>,
    /// いまのゲームのファイル。
    pub files: GameFiles,
    /// 置き場と、拡張子を除いた名前。
    pub folder: PathBuf,
    pub name: String,
}

/// 作っている動画。捨てると、作るのをやめて、書きかけのファイルを消す。
pub struct Filming {
    shared: Arc<Shared>,
    outcome: Receiver<Result<Film, String>>,
    /// 全部の手間（[`effort`]）。
    effort: Duration,
    started_at: Instant,
}

#[derive(Default)]
struct Shared {
    is_cancelled: AtomicBool,
    /// 済んだ手間（ミリ秒）。
    done: AtomicU64,
}

/// 動かす手間を、動画にする長さに直したもの。`skipped` は、動画にせずに動かす長さ。
fn effort(skipped: Duration, filmed: Duration) -> Duration {
    skipped.mul_f32(SKIPPING) + filmed
}

impl Filming {
    pub fn start(order: Order, context: &egui::Context) -> Self {
        let shared = Arc::new(Shared::default());
        let (sender, outcome) = channel();
        let scenes = order.scenes.iter();
        let efforts = scenes.map(|scene| effort(scene.from, scene.to.saturating_sub(scene.from)));
        let effort = efforts.sum();
        {
            let (shared, context) = (Arc::clone(&shared), context.clone());
            thread::spawn(move || {
                let _ = sender.send(make(&order, &shared));
                context.request_repaint();
            });
        }
        Self {
            shared,
            outcome,
            effort,
            started_at: Instant::now(),
        }
    }

    /// 作り終わるか、失敗していれば、その結果。
    pub fn outcome(&self) -> Option<Result<Film, String>> {
        match self.outcome.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(TryRecvError::Empty) => None,
            // 結果を送らずに、スレッドが異常終了した。
            Err(TryRecvError::Disconnected) => Some(Err(not_written(text!("film.stuck")))),
        }
    }

    /// どこまでできたか（0〜1）。
    pub fn progress(&self) -> f32 {
        let done = self.shared.done.load(Relaxed) as f32 / 1000.0;
        (done / self.effort.as_secs_f32().max(0.001)).min(1.0)
    }

    /// 残り時間の見積もり。始めてすぐは `None`。
    pub fn remaining(&self) -> Option<Duration> {
        let (spent, progress) = (self.started_at.elapsed(), self.progress());
        (spent >= ESTIMATE_AFTER && progress > 0.0)
            .then(|| spent.mul_f32((1.0 - progress) / progress))
    }
}

impl Drop for Filming {
    fn drop(&mut self) {
        self.shared.is_cancelled.store(true, Relaxed);
        // 受け取り済みなら、もう何も届かないので、待たない。
        if let Ok(Ok(film)) = self.outcome.recv_timeout(LONGEST_STOP) {
            // 誰も受け取らない動画は、動画にした印が付かないので、残さない。
            let _ = fs::remove_file(film.path);
        }
    }
}

/// ファイルの名前に使えない文字を除く。
pub fn file_name(name: &str) -> String {
    let name = name.trim_start_matches('.');
    name.replace(['/', '\\', ':', '\0'], " ")
}

fn make(order: &Order, shared: &Shared) -> Result<Film, String> {
    let Order { folder, name, .. } = order;
    // 外したディスクの場所に、フォルダを作らない。
    if let Some(place) = folder.parent()
        && !cartbox_library::is_connected(place)
    {
        return Err(text!("film.no_place", folder = place.display()));
    }
    fs::create_dir_all(folder).map_err(not_written)?;
    remove_old_drafts(folder);
    // できあがるまでは、見えない名前にする。やめてすぐ作り直しても、前のものとぶつからない。
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let number = COUNT.fetch_add(1, Relaxed);
    let draft = folder.join(format!(".{name} {}-{number}{DRAFT}", process::id()));
    let made = shoot(order, &draft, shared).and_then(|trouble| {
        // 仕上げている間に、やめたとき。
        if shared.is_cancelled.load(Relaxed) {
            return Err(String::new());
        }
        let path = unused(folder, name);
        fs::rename(&draft, &path).map_err(not_written)?;
        Ok(Film { path, trouble })
    });
    if made.is_err() {
        // OS は、書き込みに失敗したファイルを消さない。
        let _ = fs::remove_file(&draft);
    }
    made
}

/// 記録のとおりに動かして、`draft` に写す。元のプレイと違うところがあれば、最初のものを返す。
fn shoot(order: &Order, draft: &Path, shared: &Shared) -> Result<Option<Trouble>, String> {
    let mut camera = Camera::new(draft.to_owned());
    let mut trouble = None;
    // ここまでの手間と、動画の長さ。
    let (mut spent, mut filmed) = (Duration::ZERO, Duration::ZERO);
    for scene in &order.scenes {
        let replay = Replay::open(&scene.recording, Some(&order.files))?;
        let mut played = Duration::ZERO;
        let replayed = replay.run(false, |core, _| {
            if shared.is_cancelled.load(Relaxed) {
                return Err(String::new());
            }
            let next = played + frame_length(core);
            let place = scene.compare(next);
            if place == Ordering::Greater {
                return Ok(ControlFlow::Break(()));
            }
            played = next;
            // 重いので、動画に入れないところでは描かない。
            if played + WARM_UP >= scene.from {
                core.set_detail(Detail::Quadruple);
            }
            let done = effort(played.min(scene.from), played.saturating_sub(scene.from));
            let done = (spent + done).as_millis() as u64;
            shared.done.store(done, Relaxed);
            if place == Ordering::Equal {
                camera.take(core).map_err(not_written)?;
            }
            Ok(ControlFlow::Continue(()))
        })?;
        let differs = replayed.difference.map(|here| {
            let inside = Duration::from_secs(here.seconds).saturating_sub(scene.from);
            Trouble::Differs((filmed + inside).as_secs())
        });
        let cut_off = replayed.cut_off.map(|_| Trouble::CutOff);
        trouble = trouble.or(differs).or(cut_off);
        let length = scene.to.saturating_sub(scene.from);
        spent += effort(scene.from, length);
        filmed += length;
    }
    camera.finish().map_err(not_written)?;
    Ok(trouble)
}

fn not_written(error: impl Display) -> String {
    text!("film.not_written", error = error)
}

/// 前に異常終了して残った、書きかけのファイルを消す。いま書いているものは、触らない。
fn remove_old_drafts(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let modified = entry.metadata().and_then(|data| data.modified()).ok();
        let age = modified.and_then(|time| time.elapsed().ok());
        if name.starts_with('.') && name.ends_with(DRAFT) && age.is_some_and(|age| age >= OLD_DRAFT)
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// まだ使っていない名前。前に作った動画を、上書きしない。
fn unused(folder: &Path, name: &str) -> PathBuf {
    let numbered = (2..).map(|number| format!("{name} ({number}).mp4"));
    let mut paths = std::iter::once(format!("{name}.mp4"))
        .chain(numbered)
        .map(|name| folder.join(name));
    paths
        .find(|path| path.symlink_metadata().is_err())
        .expect("名前は、いくつでも作れる")
}

/// 写した1画面。引き伸ばす前の大きさで持つ。
struct Shot {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
    shown_size: (f32, f32),
}

impl Shot {
    /// 細かく描いた映像があれば、それを写す。
    fn new(core: &dyn Core) -> Self {
        let frame = core.fine_frame();
        Self {
            width: frame.width,
            height: frame.height,
            pixels: frame.pixels.to_owned(),
            shown_size: frame.shown_size,
        }
    }
}

/// ゲームの画面と音を、動画に写す。
struct Camera {
    path: PathBuf,
    /// 最初のフレームで、大きさが決まってから作る。
    movie: Option<Movie<Shot>>,
}

impl Camera {
    fn new(path: PathBuf) -> Self {
        Self { path, movie: None }
    }

    fn take(&mut self, core: &dyn Core) -> Result<(), String> {
        let (shot, sound) = (Shot::new(core), core.audio());
        let movie = match &mut self.movie {
            Some(movie) => movie,
            None => {
                let mut enlarger = Enlarger::new(enlarged_size(shot.shown_size));
                let format = Format {
                    size: enlarger.size,
                    sample_rate: sound.sample_rate,
                };
                let draw = move |shot: Shot, canvas: Canvas<'_>| enlarger.draw(&shot, canvas);
                self.movie.insert(Movie::create(&self.path, format, draw)?)
            }
        };
        movie.add(sound.samples, shot)
    }

    fn finish(self) -> Result<(), String> {
        // 範囲に着く前に記録が終わると、1画面も写らない。
        let movie = self.movie.ok_or(text!("replay.unreadable"))?;
        movie.finish()
    }
}

/// 動画の幅と高さ。ドットの大きさがそろうよう、画面の整数倍にする。
fn enlarged_size((width, height): (f32, f32)) -> [usize; 2] {
    let scale = (LEAST_HEIGHT / height).ceil().max(1.0);
    // 動画の幅と高さは、偶数でなければならない。
    [width, height].map(|side| (side * scale).round() as usize & !1)
}

/// 引き伸ばした1ドットが、元のどのドットから来るか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source {
    pub first: usize,
    /// 元のドットの境目にかかるときの、次のドットの割合（256分の）。
    pub next: u32,
}

/// `from` ドットを、`to` ドットに引き伸ばすときの元。境目だけを混ぜ、ほかはぼかさない。
pub fn sources(from: usize, to: usize) -> Vec<Source> {
    let source = |place: usize| {
        let first = place * from / to;
        // 次のドットは、`(first + 1) * to / from` から始まる。
        let covered = ((place + 1) * from).saturating_sub((first + 1) * to);
        let next = (256 * covered / from) as u32;
        let has_next = first + 1 < from;
        Source {
            first,
            next: if has_next { next.min(256) } else { 0 },
        }
    };
    (0..to).map(source).collect()
}

/// 画面を引き伸ばして、動画の形に直す。
#[derive(Default)]
struct Enlarger {
    /// 引き伸ばしたあとの幅と高さ。
    size: [usize; 2],
    /// `columns` と `rows` を作ったときの、元の幅と高さ。
    from: [usize; 2],
    columns: Vec<Source>,
    rows: Vec<Source>,
    /// 混ぜる前の、次の行。
    below: Vec<u8>,
}

impl Enlarger {
    fn new(size: [usize; 2]) -> Self {
        Self {
            size,
            ..Self::default()
        }
    }

    fn draw(&mut self, shot: &Shot, canvas: Canvas<'_>) {
        let from = [shot.width, shot.height];
        if self.from != from {
            // 途中で、ドットの数が変わる機種がある。
            self.from = from;
            self.columns = sources(from[0], self.size[0]);
            self.rows = sources(from[1], self.size[1]);
        }
        let Canvas { pixels, stride } = canvas;
        let width = 4 * self.size[0];
        self.below.resize(width, 0);
        let row = |index: usize| &shot.pixels[4 * shot.width * index..][..4 * shot.width];
        for (y, source) in self.rows.iter().enumerate() {
            let (above, rest) = pixels.split_at_mut(stride * y);
            let line = &mut rest[..width];
            // 同じ行のくり返しは、写すだけにする。
            if y > 0 && source.next == 0 && self.rows[y - 1] == *source {
                line.copy_from_slice(&above[stride * (y - 1)..][..width]);
                continue;
            }
            widen(row(source.first), &self.columns, line);
            if source.next > 0 {
                widen(row(source.first + 1), &self.columns, &mut self.below);
                for (color, next) in line.iter_mut().zip(&self.below) {
                    *color = mix(*color, *next, source.next);
                }
            }
        }
    }
}

/// RGBA の1行を、横に引き伸ばして、BGRA にする。
fn widen(row: &[u8], columns: &[Source], out: &mut [u8]) {
    for (pixel, source) in out.chunks_exact_mut(4).zip(columns) {
        let color = |index: usize| &row[4 * index..][..4];
        let first = color(source.first);
        for (out, place) in pixel.iter_mut().zip([2, 1, 0, 3]) {
            *out = if source.next == 0 {
                first[place]
            } else {
                mix(first[place], color(source.first + 1)[place], source.next)
            };
        }
    }
}

/// `next` を、256分の `part` だけ混ぜる。
fn mix(first: u8, next: u8, part: u32) -> u8 {
    ((u32::from(first) * (256 - part) + u32::from(next) * part) >> 8) as u8
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn videos_are_whole_multiples_of_the_screen() {
        assert_eq!(enlarged_size((160.0, 144.0)), [1600, 1440]);
        assert_eq!(enlarged_size((240.0, 160.0)), [2160, 1440]);
        assert_eq!(enlarged_size((320.0, 240.0)), [1920, 1440]);
        assert_eq!(enlarged_size((321.0, 1441.0)), [320, 1440]);
    }

    /// 細かく描いた映像でも、出す大きさは変わらない。
    #[test]
    fn finely_drawn_frames_are_filmed() {
        let mut core = crate::screens::tests::Fine::default();
        let size = |core: &dyn Core| {
            let shot = Shot::new(core);
            (shot.width, shot.height, shot.shown_size)
        };
        assert_eq!(size(&core), (3, 2, (3.0, 2.0)));
        core.set_detail(Detail::Double);
        assert_eq!(size(&core), (6, 4, (3.0, 2.0)));
    }

    /// `from` を縦横に引き伸ばし、赤の値だけを返す。
    fn enlarge(from: [usize; 2], levels: &[u8], size: [usize; 2]) -> Vec<Vec<u8>> {
        let pixels: Vec<u8> = levels
            .iter()
            .flat_map(|level| [*level, 0, 7, 255])
            .collect();
        let shot = Shot {
            width: from[0],
            height: from[1],
            pixels,
            shown_size: (from[0] as f32, from[1] as f32),
        };
        let mut enlarger = Enlarger::new(size);
        // 行の終わりに、使わない所がある。
        let stride = 4 * size[0] + 16;
        let mut out = vec![0; stride * size[1]];
        enlarger.draw(
            &shot,
            Canvas {
                pixels: &mut out,
                stride,
            },
        );
        let lines = out.chunks_exact(stride);
        let lines = lines.map(|line| {
            let pixels = line[..4 * size[0]].chunks_exact(4);
            let red = |pixel: &[u8]| {
                assert_eq!((pixel[0], pixel[1], pixel[3]), (7, 0, 255));
                pixel[2]
            };
            pixels.map(red).collect()
        });
        lines.collect()
    }

    #[test]
    fn dots_stay_sharp_when_enlarged() {
        let out = enlarge([2, 2], &[10, 20, 30, 40], [4, 4]);
        assert_eq!(
            out,
            [
                [10, 10, 20, 20],
                [10, 10, 20, 20],
                [30, 30, 40, 40],
                [30, 30, 40, 40]
            ]
        );
        // 割り切れないときは、境目のドットだけを混ぜる。
        let out = enlarge([2, 1], &[0, 200], [3, 1]);
        assert_eq!(out, [[0, 100, 200]]);
        let out = enlarge([1, 2], &[0, 200], [1, 5]);
        assert_eq!(out.concat(), [0, 0, 100, 200, 200]);
    }

    #[test]
    fn every_frame_is_in_one_scene() {
        let ends = [0, 333, 1000, 1001, 5000];
        let scenes = ends.windows(2).map(|ends| Scene {
            recording: PathBuf::new(),
            from: Duration::from_millis(ends[0]),
            to: Duration::from_millis(ends[1]),
        });
        let scenes: Vec<_> = scenes.collect();
        let frame = Duration::from_secs_f64(1.0 / 59.7275);
        let mut time = frame;
        while time.as_millis() <= 5000 {
            let count = scenes
                .iter()
                .filter(|scene| scene.compare(time) == Ordering::Equal);
            assert_eq!(count.count(), 1, "{time:?}");
            time += frame;
        }
    }

    #[test]
    fn names_can_be_used_for_files() {
        assert_eq!(file_name("..a/b:c 第1回"), "a b c 第1回");
    }

    #[cfg(target_os = "macos")]
    pub mod mac {
        use super::*;
        use crate::journal::Journal;
        use crate::movie::tests::seconds;
        use crate::observer::Observer;
        use crate::plays;
        use crate::recording::{Recorder, checksum};
        use crate::systems;
        use cartbox_core_api::Input;
        use cartbox_test_support::{TestFolder, sorted_files, wait_for};
        use std::time::SystemTime;

        /// 何もしないゲーム。
        fn put_game(folder: &Path) -> GameFiles {
            let mut rom = vec![0; 0x8000];
            rom[0x0100..0x0102].copy_from_slice(&[0x18, 0xFE]);
            let game = folder.join("a.gb");
            fs::write(&game, rom).unwrap();
            GameFiles::single(game)
        }

        /// 何もしないゲームと、それを `seconds` 秒遊んだ記録。
        pub fn record(folder: &Path, seconds: u64) -> (GameFiles, PathBuf) {
            let files = put_game(folder);
            let mut core = systems::load(&files).unwrap();
            let make = |path: &Path| Recorder::new(path, &files, core.as_ref());
            let (path, mut recorder) = plays::create(&folder.join("plays"), make).unwrap();
            let mut played = Duration::ZERO;
            for frame in 1.. {
                recorder.input(frame - 1, &Input::default()).unwrap();
                core.run_frame(&Input::default());
                played += frame_length(core.as_ref());
                if frame % 60 == 0 || played.as_secs() == seconds {
                    let screen = checksum(core.as_ref());
                    recorder.screen(frame, played, screen).unwrap();
                }
                if played.as_secs() == seconds {
                    break;
                }
            }
            (files, path)
        }

        /// `ranges` は、記録と、その中の範囲（ミリ秒）。
        pub fn order(files: &GameFiles, folder: &Path, ranges: &[(&Path, u64, u64)]) -> Order {
            let scene = |(recording, from, to): &(&Path, u64, u64)| Scene {
                recording: (*recording).to_owned(),
                from: Duration::from_millis(*from),
                to: Duration::from_millis(*to),
            };
            Order {
                scenes: ranges.iter().map(scene).collect(),
                files: files.clone(),
                folder: folder.to_owned(),
                name: "a".to_owned(),
            }
        }

        fn film(order: Order) -> Result<Film, String> {
            let filming = Filming::start(order, &egui::Context::default());
            let outcome = wait_for(|| filming.outcome());
            assert!(outcome.is_err() || filming.progress() > 0.95);
            outcome
        }

        /// 外したディスクの場所に、フォルダを作らない。
        #[test]
        fn a_film_is_not_made_when_its_place_is_missing() {
            let folder = TestFolder::new();
            let (files, path) = record(folder.path(), 1);
            let place = folder.path().join("外したディスク");
            let out = place.join("cartbox-videos");
            let error = film(order(&files, &out, &[(&path, 0, 1000)])).err();
            let expected = text!("film.no_place", folder = place.display());
            assert_eq!(error, Some(expected));
            assert!(!place.exists());
        }

        #[test]
        fn plays_are_joined_and_cut() {
            let folder = TestFolder::new();
            let (files, first) = record(folder.path(), 3);
            let (_, second) = record(folder.path(), 2);
            let out = folder.path().join("movies");
            // 1本目は始めの2秒、2本目は、残りと、次のプレイの始めの1秒。
            let one = film(order(&files, &out, &[(&first, 0, 2000)])).unwrap();
            let ranges: [(&Path, _, _); 2] = [(&first, 2000, 3000), (&second, 0, 1000)];
            let two = film(order(&files, &out, &ranges)).unwrap();
            for made in [&one, &two] {
                let length = seconds(&made.path);
                assert!((length - 2.0).abs() < 0.05, "{length}");
                assert_eq!(made.trouble, None);
            }
            // 書きかけのファイルは残らず、前の動画も消えない。
            assert!(two.path.ends_with("a (2).mp4"));
            assert_eq!(sorted_files(&out), [two.path, one.path]);
        }

        /// 遊んでいる間に録ったものが、遊んだ長さの動画になる。
        #[test]
        fn a_watched_play_becomes_a_video_of_the_same_length() {
            let folder = TestFolder::new();
            let files = put_game(folder.path());
            let mut core = systems::load(&files).unwrap();
            let plays = folder.path().join("plays");
            let make = |path: &Path| Recorder::new(path, &files, core.as_ref());
            let (path, recorder) = plays::create(&plays, make).unwrap();
            let mut observer = Observer::new(Journal::default(), Some(recorder));
            // 画面を確かめる間隔の途中で終わる。
            for _ in 0..130 {
                observer.before(&Input::default());
                core.run_frame(&Input::default());
                observer.after(core.as_ref());
            }
            observer.finish(core.as_ref());
            drop(observer);

            let played = 130.0 * frame_length(core.as_ref()).as_secs_f64();
            let [play] = &plays::find(&[plays])[..] else {
                panic!("1回だけ遊んだ");
            };
            assert!((play.length.as_secs_f64() - played).abs() < 0.01);
            let end = play.length.as_millis() as u64;
            let out = folder.path().join("movies");
            let made = film(order(&files, &out, &[(&path, 0, end)])).unwrap();
            assert_eq!(made.trouble, None);
            let length = seconds(&made.path);
            assert!((length - played).abs() < 0.05, "{length}");
        }

        #[test]
        fn differences_are_told_by_the_time_in_the_video() {
            let folder = TestFolder::new();
            let (files, path) = record(folder.path(), 4);
            let text = fs::read_to_string(&path).unwrap();
            let changed: Vec<_> = text
                .lines()
                .map(|line| match line.strip_prefix("{\"screen\":[180,") {
                    Some(rest) => {
                        format!("{{\"screen\":[180,{},1]}}", rest.split(',').next().unwrap())
                    }
                    None => line.to_owned(),
                })
                .collect();
            assert_ne!(changed.join("\n"), text.trim_end());
            fs::write(&path, changed.join("\n") + "\n").unwrap();
            let out = folder.path().join("movies");
            let made = film(order(&files, &out, &[(&path, 1000, 4000)])).unwrap();
            assert_eq!(made.trouble, Some(Trouble::Differs(2)));
            // 違うところより前だけなら、知らせない。
            let made = film(order(&files, &out, &[(&path, 0, 2000)])).unwrap();
            assert_eq!(made.trouble, None);
        }

        #[test]
        fn stopping_removes_the_unfinished_video() {
            let folder = TestFolder::new();
            let (files, path) = record(folder.path(), 60);
            let out = folder.path().join("movies");
            let whole = order(&files, &out, &[(&path, 0, 60_000)]);
            let filming = Filming::start(whole, &egui::Context::default());
            wait_for(|| (filming.progress() > 0.0).then_some(()));
            drop(filming);
            assert!(sorted_files(&out).is_empty());

            fs::remove_file(files.first()).unwrap();
            assert!(film(order(&files, &out, &[(&path, 0, 60_000)])).is_err());
        }

        /// 受け取る前に捨てると、動画にした印が付かない。
        #[test]
        fn videos_nobody_received_are_removed() {
            let folder = TestFolder::new();
            let (files, path) = record(folder.path(), 1);
            let out = folder.path().join("movies");
            let start = || {
                let whole = order(&files, &out, &[(&path, 0, 1000)]);
                Filming::start(whole, &egui::Context::default())
            };
            let filming = start();
            wait_for(|| out.join("a.mp4").exists().then_some(()));
            drop(filming);
            assert!(sorted_files(&out).is_empty());

            let filming = start();
            let made = wait_for(|| filming.outcome()).unwrap();
            drop(filming);
            assert_eq!(sorted_files(&out), [made.path]);
        }

        /// 範囲の前で記録がこわれていると、何も写らない。
        #[test]
        fn recordings_broken_before_the_scene_are_told() {
            let folder = TestFolder::new();
            let (files, path) = record(folder.path(), 4);
            let text = fs::read_to_string(&path).unwrap();
            let broken = text.replacen("{\"screen\":[60,", "{\"scr", 1);
            assert_ne!(broken, text);
            fs::write(&path, broken).unwrap();
            let out = folder.path().join("movies");
            let error = film(order(&files, &out, &[(&path, 2000, 4000)])).unwrap_err();
            assert_eq!(error, not_written(text!("replay.unreadable")));
            assert!(sorted_files(&out).is_empty());
        }

        /// 失敗しても、書きかけのファイルを残さない。前に残ったものも消す。
        #[test]
        fn drafts_are_removed() {
            let folder = TestFolder::new();
            let (files, path) = record(folder.path(), 1);
            let out = folder.path().join("movies");
            fs::create_dir_all(&out).unwrap();
            let put = |name: &str, age: u64| {
                let file = fs::File::create(out.join(name)).unwrap();
                let time = SystemTime::now() - Duration::from_secs(age);
                file.set_modified(time).unwrap();
                out.join(name)
            };
            let old = put(".a 1-0.part.mp4", 7200);
            let kept = [put(".b 1-0.part.mp4", 5), put("c.part.mp4", 7200)];
            let whole = || order(&files, &out, &[(&path, 0, 1000)]);
            let made = film(whole()).unwrap();
            assert!(!old.exists() && kept.iter().all(|path| path.exists()));
            assert_eq!(sorted_files(&out).len(), 3);

            let shared = Shared::default();
            shared.is_cancelled.store(true, Relaxed);
            assert!(make(&whole(), &shared).is_err());
            // 名前が長すぎて、変えられないとき。
            let long = Order {
                name: "x".repeat(245),
                ..whole()
            };
            assert!(make(&long, &Shared::default()).is_err());
            assert_eq!(sorted_files(&out).len(), 3);
            assert!(made.path.exists());
        }
    }
}
