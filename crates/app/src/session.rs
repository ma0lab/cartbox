//! 遊んでいるゲーム。画面とは別のスレッドで進めるので、画面の更新が遅れても音が途切れない。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cartbox_core_api::{Clock, Core, Detail, Input};
use cartbox_library::{Changes, Error, Saves};
use cartbox_text::text;
use chrono::Local;
use eframe::egui;

use crate::journal::Kind;
use crate::observer::Observer;
use crate::pacing::Pacing;
use crate::priority;
use crate::speaker::Speaker;
use crate::tilt::Motion;

/// スピーカーを開けなかったときに、やり直すまでの時間。
const SPEAKER_RETRY: Duration = Duration::from_secs(2);
/// セーブを保存する時期が来たかを、確かめる間隔。
const SAVE_INTERVAL: Duration = Duration::from_millis(100);

pub struct Session {
    shared: Arc<Shared>,
    runner: Option<Runner>,
    has_tilt_sensor: bool,
}

impl Session {
    pub fn new(mut core: Box<dyn Core>, saves: Saves, observer: Observer) -> Self {
        // これより細かいと、遊びながらでは間に合わない。
        core.set_detail(Detail::Double);
        let has_tilt_sensor = core.has_tilt_sensor();
        let game = Game {
            core,
            input: Input::default(),
            motion: has_tilt_sensor.then(Motion::default),
            gain: 0.0,
            has_advanced: false,
            played: Duration::ZERO,
            is_saved: true,
            save_error: None,
            sound_error: None,
            recording_error: None,
            observer,
        };
        Self {
            shared: Arc::new(Shared {
                game: Mutex::new(game),
                saves: Mutex::new(saves),
            }),
            runner: None,
            has_tilt_sensor,
        }
    }

    /// 本体の傾きで操作するゲームか。
    pub fn has_tilt_sensor(&self) -> bool {
        self.has_tilt_sensor
    }

    /// 借りている間は、ゲームが進まない。
    pub fn game(&self) -> MutexGuard<'_, Game> {
        self.shared.game()
    }

    /// まだ保存していない変更を、すべて保存する。
    pub fn flush(&self) -> Result<(), Error> {
        self.shared.save(Instant::now(), Saves::unsaved)
    }

    /// ゲームがセーブを書き終えていれば、保存する。
    #[cfg(test)]
    pub fn update_saves(&self, now: Instant) {
        self.shared.update_saves(now);
    }

    /// ゲームを進め始める。すでに進めていれば、何もしない。
    pub fn start(&mut self, context: &egui::Context) {
        self.runner
            .get_or_insert_with(|| Runner::start(&self.shared, context.clone()));
    }

    /// ゲームを止める。もう一度 [`Session::start`] を呼ぶと、続きから進める。
    pub fn stop(&mut self) {
        self.runner = None;
    }
}

/// スレッドの間で共有するもの。両方を借りるときは、先に `saves` を借りる。
struct Shared {
    game: Mutex<Game>,
    saves: Mutex<Saves>,
}

impl Shared {
    fn game(&self) -> MutexGuard<'_, Game> {
        self.game.lock().unwrap()
    }

    fn update_saves(&self, now: Instant) {
        if let Err(error) = self.save(now, Saves::finished) {
            self.game().save_error = Some(error.to_string());
        }
    }

    /// ファイルに書いている間は、ゲームを借りない。音が途切れないようにするため。
    fn save(
        &self,
        now: Instant,
        copy: impl FnOnce(&mut Saves, &dyn Core, Instant) -> Changes,
    ) -> Result<(), Error> {
        let mut saves = self.saves.lock().unwrap();
        let changes = copy(&mut saves, self.game().core.as_ref(), now);
        let has_changed = !changes.is_empty();
        let result = saves.store(changes, now);
        let journal = {
            let mut game = self.game();
            game.is_saved = saves.is_saved();
            game.observer.journal().clone()
        };
        if has_changed && result.is_ok() {
            journal.write(Kind::Save, text!("log.saved"));
        }
        result
    }
}

pub struct Game {
    pub core: Box<dyn Core>,
    pub input: Input,
    /// 傾きで操作するゲームでの、本体の動き。
    motion: Option<Motion>,
    /// 音に掛ける大きさ（0〜1）。
    pub gain: f32,
    /// 前に画面を更新したあとで、フレームを進めた。
    pub has_advanced: bool,
    /// 進めた時間。遊んだ時間として数える側が取り出す。
    pub played: Duration,
    /// ゲームが書いたものを、すべて保存し終えた。
    pub is_saved: bool,
    /// 保存の失敗。画面に出す側が取り出す。
    pub save_error: Option<String>,
    /// 音の失敗。1回しか知らせないので、画面に出せるときにだけ取り出す。
    pub sound_error: Option<String>,
    /// 操作の記録の失敗。音の失敗と同じように取り出す。
    pub recording_error: Option<String>,
    observer: Observer,
}

impl Game {
    /// 無い番号のときは `false` を返し、何も変えない。
    pub fn insert_disc(&mut self, index: usize) -> bool {
        let is_inserted = self.core.insert_disc(Some(index));
        if is_inserted {
            self.observer.insert_disc(index);
        }
        is_inserted
    }

    pub fn run_frame(&mut self) {
        let seconds = 1.0 / self.core.frame_rate();
        self.input.clock = clock();
        if let Some(motion) = &mut self.motion {
            self.input.tilt = motion.advance(&self.input.pads[0], seconds as f32);
        }
        self.observer.before(&self.input);
        let started_at = Instant::now();
        self.core.run_frame(&self.input);
        let limit = Duration::from_secs_f64(seconds);
        self.observer.measure(started_at.elapsed(), limit);
        self.observer.after(self.core.as_ref());
        if let Some(error) = self.observer.recording_error.take() {
            self.recording_error = Some(error);
        }
        self.has_advanced = true;
        self.played += Duration::from_secs_f64(seconds);
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        self.observer.finish(self.core.as_ref());
    }
}

/// ゲームを進めるスレッドと、セーブを保存するスレッド。捨てると、止まるまで待つ。
struct Runner {
    is_stopped: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl Runner {
    fn start(shared: &Arc<Shared>, context: egui::Context) -> Self {
        let is_stopped = Arc::new(AtomicBool::new(false));
        let play = {
            let (shared, is_stopped) = (Arc::clone(shared), Arc::clone(&is_stopped));
            move || play(&shared, &is_stopped, &context)
        };
        let save = {
            let (shared, is_stopped) = (Arc::clone(shared), Arc::clone(&is_stopped));
            move || {
                while !is_stopped.load(Ordering::Relaxed) {
                    shared.update_saves(Instant::now());
                    thread::park_timeout(SAVE_INTERVAL);
                }
            }
        };
        Self {
            is_stopped,
            threads: vec![thread::spawn(play), thread::spawn(save)],
        }
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.is_stopped.store(true, Ordering::Relaxed);
        for thread in self.threads.drain(..) {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

fn play(shared: &Shared, is_stopped: &AtomicBool, context: &egui::Context) {
    let frame_rate = shared.game().core.frame_rate();
    priority::keep_time(Duration::from_secs_f64(1.0 / frame_rate));
    let mut output = Output::default();
    let mut pacing = Pacing::default();
    let mut updated_at = Instant::now();
    while !is_stopped.load(Ordering::Relaxed) {
        output.keep_open(shared);
        let mut game = shared.game();
        let frame_rate = game.core.frame_rate();
        let now = Instant::now();
        let elapsed = now - std::mem::replace(&mut updated_at, now);
        let frames = pacing.frames(elapsed, frame_rate);
        for _ in 0..frames {
            game.run_frame();
            if let Some(speaker) = &mut output.speaker {
                speaker.play(game.core.audio(), game.gain);
            }
        }
        // 画面を更新する側は、ゲームを借りることがある。先に返して、待ち合わせを防ぐ。
        drop(game);
        if frames > 0 {
            // `request_repaint` は、1回の要求で2回描く。待ち時間が0でなければ、1回で済む。
            context.request_repaint_after(Duration::from_nanos(1));
        }
        thread::sleep(pacing.until_next(frame_rate));
    }
}

/// 音の出口。使えなくなったら、開き直す。
#[derive(Default)]
struct Output {
    speaker: Option<Speaker>,
    /// 前に開けなかった時刻。
    failed_at: Option<Instant>,
}

impl Output {
    /// 開けない間も、音なしで遊べる。失敗は、最初の1回だけ知らせる。
    fn keep_open(&mut self, shared: &Shared) {
        if self
            .speaker
            .as_ref()
            .is_some_and(|speaker| !speaker.is_broken())
            || self
                .failed_at
                .is_some_and(|at| at.elapsed() < SPEAKER_RETRY)
        {
            return;
        }
        // 前のものを閉じてから、開き直す。
        self.speaker = None;
        match Speaker::open() {
            Ok(speaker) => {
                self.speaker = Some(speaker);
                self.failed_at = None;
            }
            Err(error) => {
                if self.failed_at.replace(Instant::now()).is_none() {
                    shared.game().sound_error = Some(text!("sound.failed", error = error));
                }
            }
        }
    }
}

fn clock() -> Clock {
    let now = Local::now();
    Clock {
        unix_seconds: now.timestamp(),
        utc_offset_seconds: now.offset().local_minus_utc(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sets::GameFiles;
    use cartbox_core_api::{Audio, Button, Frame};

    #[test]
    fn only_games_with_a_sensor_are_tilted() {
        let folder = cartbox_test_support::TestFolder::new();
        for (kind, has_tilt) in [(0x22, true), (0x00, false)] {
            let mut rom = vec![0; 0x8000];
            rom[0x0100..0x0102].copy_from_slice(&[0x18, 0xFE]); // JR -2
            rom[0x0147] = kind;
            let path = folder.path().join("game.gb");
            std::fs::write(&path, rom).unwrap();
            let places = crate::systems::tests::places(folder.path());
            let (core, saves) =
                crate::systems::open(&GameFiles::single(path), None, &places).unwrap();
            let session = Session::new(core, saves, Observer::default());
            assert_eq!(session.has_tilt_sensor(), has_tilt);
            let mut game = session.game();
            game.input.pads[0].buttons.set(Button::Right, true);
            game.run_frame();
            assert_eq!(game.input.tilt.x > 0, has_tilt);
        }
    }

    /// 遊んでいる間は、3D を縦横2倍の細かさで描く。
    #[test]
    fn games_are_drawn_finely_while_playing() {
        struct Asked(Arc<Mutex<Option<Detail>>>);
        impl Core for Asked {
            fn reset(&mut self) {}
            fn run_frame(&mut self, _: &Input) {}
            fn frame_rate(&self) -> f64 {
                60.0
            }
            fn frame(&self) -> Frame<'_> {
                Frame::square(1, 1, &[0; 4])
            }
            fn set_detail(&mut self, detail: Detail) {
                *self.0.lock().unwrap() = Some(detail);
            }
            fn audio(&self) -> Audio<'_> {
                Audio {
                    sample_rate: 48_000,
                    samples: &[],
                }
            }
        }
        let folder = cartbox_test_support::TestFolder::new();
        let path = folder.path().join("game.gb");
        std::fs::write(&path, vec![0; 0x8000]).unwrap();
        let places = crate::systems::tests::places(folder.path());
        let (_, saves) = crate::systems::open(&GameFiles::single(path), None, &places).unwrap();
        let asked = Arc::new(Mutex::new(None));
        let core = Box::new(Asked(Arc::clone(&asked)));
        let _session = Session::new(core, saves, Observer::default());
        assert_eq!(*asked.lock().unwrap(), Some(Detail::Double));
    }
}
