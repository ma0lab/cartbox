//! 遊んでいるゲームを見張り、止まったことや遅れを、記録に残す。

use std::thread;
use std::time::{Duration, Instant};

use cartbox_core_api::{Core, Input};
use cartbox_text::text;

use crate::journal::{Journal, Kind};
use crate::recording::{Recorder, checksum, frame_length, second};

/// 画面がこの回数だけ続けて同じなら、止まったかもしれないとみなす。1回は、約1秒。
const STILL_CHECKS: u32 = 10;
/// 遅れを数えるフレームの数と、そのうち何フレーム遅れたら知らせるか。
const SPEED_FRAMES: u32 = 300;
const LATE_FRAMES: u32 = 30;
/// 遅れを知らせてから、次に知らせるまでの時間。
const LATE_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct Observer {
    journal: Journal,
    recorder: Option<Recorder>,
    /// 記録に書けなくなったことを知らせる文。遊んでいる人に知らせる側が取り出す。
    pub recording_error: Option<String>,
    /// 進めたフレームの数と、その長さ。
    frames: u64,
    played: Duration,
    /// 次に画面を確かめるフレーム。
    next_check: u64,
    /// 前に確かめたときの、画面の中身。
    screen: Option<u32>,
    still_checks: u32,
    speed: Speed,
}

/// 遅れたフレームの数え方。
#[derive(Default)]
struct Speed {
    frames: u32,
    late: u32,
    longest: Duration,
    told_at: Option<Instant>,
}

impl Observer {
    pub fn new(journal: Journal, recorder: Option<Recorder>) -> Self {
        Self {
            journal,
            recorder,
            ..Self::default()
        }
    }

    pub fn journal(&self) -> &Journal {
        &self.journal
    }

    /// フレームを進める前に呼ぶ。
    pub fn before(&mut self, input: &Input) {
        let frames = self.frames;
        self.record(|recorder| recorder.input(frames, input));
    }

    /// フレームを進めた後に呼ぶ。
    pub fn after(&mut self, core: &dyn Core) {
        self.frames += 1;
        // フレームの速さは、途中で変わることがある。
        self.played += frame_length(core);
        if self.frames < self.next_check {
            return;
        }
        self.next_check = self.frames + second(core);
        let screen = self.record_screen(core);
        if self.screen.replace(screen) != Some(screen) {
            self.still_checks = 0;
            return;
        }
        self.still_checks += 1;
        // 同じ画面が続く間は、1回だけ知らせる。
        if self.still_checks == STILL_CHECKS {
            let text = text!("log.still", seconds = STILL_CHECKS);
            self.journal.write_with(Kind::Notice, text, core.status());
        }
    }

    /// 遊び終えたときに呼ぶ。前に確かめたあとの分も、記録の長さに入れる。
    pub fn finish(&mut self, core: &dyn Core) {
        if self.frames > 0 {
            self.record_screen(core);
        }
    }

    /// いまの画面を記録し、その中身を確かめる値を返す。
    fn record_screen(&mut self, core: &dyn Core) -> u32 {
        let (frames, played, screen) = (self.frames, self.played, checksum(core));
        self.record(|recorder| recorder.screen(frames, played, screen));
        screen
    }

    pub fn insert_disc(&mut self, index: usize) {
        let frames = self.frames;
        self.record(|recorder| recorder.disc(frames, index));
    }

    /// 1フレームを進めるのにかかった時間を数える。`limit` を超えると、遅れになる。
    pub fn measure(&mut self, spent: Duration, limit: Duration) {
        let speed = &mut self.speed;
        speed.frames += 1;
        speed.late += u32::from(spent > limit);
        speed.longest = speed.longest.max(spent);
        if speed.frames < SPEED_FRAMES {
            return;
        }
        let is_new = speed.told_at.is_none_or(|at| at.elapsed() >= LATE_INTERVAL);
        if speed.late >= LATE_FRAMES && is_new {
            speed.told_at = Some(Instant::now());
            let text = text!("log.slow", total = SPEED_FRAMES, late = speed.late);
            let longest = text!(
                "log.longest_frame",
                time = format!("{:.1}", 1000.0 * speed.longest.as_secs_f64())
            );
            self.journal.write_with(Kind::Notice, text, vec![longest]);
        }
        (speed.frames, speed.late, speed.longest) = (0, 0, Duration::ZERO);
    }

    /// 操作の記録に書く。書けなくなったら、やめて知らせる。
    fn record(&mut self, write: impl FnOnce(&mut Recorder) -> std::io::Result<()>) {
        if let Some(recorder) = &mut self.recorder
            && let Err(error) = write(recorder)
        {
            // 書き終わるのを待つので、ゲームを止めないよう、別のスレッドで捨てる。
            let recorder = self.recorder.take();
            thread::spawn(move || drop(recorder));
            let text = text!("log.recording_stopped", error = error);
            self.journal.write(Kind::Notice, text);
            self.recording_error = Some(text!("video.recording_stopped", error = error));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_core_api::{Audio, Frame};

    /// `color` だけの画面を出し続ける。
    struct Still {
        pixels: [u8; 4],
    }

    impl Core for Still {
        fn reset(&mut self) {}

        fn run_frame(&mut self, _: &Input) {}

        fn frame_rate(&self) -> f64 {
            60.0
        }

        fn frame(&self) -> Frame<'_> {
            Frame::square(1, 1, &self.pixels)
        }

        fn audio(&self) -> Audio<'_> {
            unimplemented!()
        }

        fn status(&self) -> Vec<String> {
            vec!["CPU 0100".to_owned()]
        }
    }

    #[test]
    fn a_still_screen_is_told_once() {
        let mut observer = Observer::default();
        let mut core = Still { pixels: [0; 4] };
        let run = |observer: &mut Observer, core: &Still, seconds: u64| {
            for _ in 0..seconds * 60 {
                observer.after(core);
            }
            observer.journal().entries(|kind| kind == Kind::Notice)
        };
        assert!(run(&mut observer, &core, 10).is_empty());
        let entries = run(&mut observer, &core, 30);
        assert_eq!((entries.len(), entries[0].count), (1, 1));
        assert_eq!(entries[0].details, ["CPU 0100"]);
        // 画面が変わってから、また止まると、もう一度知らせる。
        core.pixels[0] = 1;
        let entries = run(&mut observer, &core, 11);
        assert_eq!(entries[0].count, 2);
    }

    #[test]
    fn slow_frames_are_told_sometimes() {
        let mut observer = Observer::default();
        let limit = Duration::from_millis(16);
        let run = |observer: &mut Observer, late: u32| {
            for frame in 0..SPEED_FRAMES {
                let spent = if frame < late { 2 * limit } else { limit };
                observer.measure(spent, limit);
            }
            observer.journal().entries(|_| true).len()
        };
        assert_eq!(run(&mut observer, LATE_FRAMES - 1), 0);
        assert_eq!(run(&mut observer, LATE_FRAMES), 1);
        assert_eq!(run(&mut observer, SPEED_FRAMES), 1);
        observer.speed.told_at = Some(Instant::now() - LATE_INTERVAL);
        assert_eq!(run(&mut observer, SPEED_FRAMES), 2);
    }
}
