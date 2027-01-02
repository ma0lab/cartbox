use std::time::Duration;

/// 遅れを取り戻す上限（フレーム単位）。スリープなどで止まっていた間の分を、まとめて早送りしないため。
const MAX_LATE: f64 = 4.0;
/// 遅れているときに、1フレームごとに休む時間。画面を更新する側が、進めたフレームを受け取れるようにする。
const SHORTEST_REST: Duration = Duration::from_micros(500);

/// 実際の時間に合わせて、フレームを1つずつ進める。
#[derive(Default)]
pub struct Pacing {
    /// まだ進めていない時間（フレーム単位）。
    pending: f64,
}

impl Pacing {
    /// 前に呼んでから `elapsed` たった。次のフレームを進める時期なら `true` を返す。
    ///
    /// 遅れていても、まとめて進めず、次に呼んだときに持ち越す。途中のフレームも画面に出すため。
    pub fn is_due(&mut self, elapsed: Duration, frame_rate: f64) -> bool {
        self.pending = (self.pending + elapsed.as_secs_f64() * frame_rate).min(MAX_LATE);
        let is_due = self.pending >= 1.0;
        if is_due {
            self.pending -= 1.0;
        }
        is_due
    }

    /// 次に [`Pacing::is_due`] を呼ぶまで、休む時間。遅れていなければ、次のフレームの時期まで。
    pub fn rest(&self, frame_rate: f64) -> Duration {
        if self.pending >= 1.0 {
            SHORTEST_REST
        } else {
            // 端数の切り捨てで0になると、時間が進まない。
            Duration::from_secs_f64((1.0 - self.pending) / frame_rate).max(Duration::from_nanos(1))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 59.7275;

    /// 1フレームを進めるのに `work` かかるゲームを、`seconds` だけ動かしたときの、進んだフレームの数。
    fn run(work: Duration, seconds: u64) -> u32 {
        let mut pacing = Pacing::default();
        let (mut frames, mut now, mut elapsed) = (0, Duration::ZERO, Duration::ZERO);
        while now < Duration::from_secs(seconds) {
            let is_due = pacing.is_due(elapsed, RATE);
            frames += u32::from(is_due);
            elapsed = if is_due { work } else { Duration::ZERO } + pacing.rest(RATE);
            now += elapsed;
        }
        frames
    }

    #[test]
    fn keeps_the_speed_of_the_console() {
        for work in [0, 1000, 8000, 15_000, 16_500] {
            let frames = run(Duration::from_micros(work), 100);
            assert!(frames.abs_diff(5973) <= 2, "{work}マイクロ秒: {frames}");
        }
    }

    /// 間に合わないときも、休みすぎず、出せるだけの速さを出す。
    #[test]
    fn slow_games_lose_little_time() {
        for (work, least) in [(18, 53), (25, 38), (50, 19)] {
            let frames = run(Duration::from_millis(work), 100);
            assert!(frames >= least * 100, "{work}ミリ秒: {frames}");
        }
    }

    #[test]
    fn does_not_rush_after_a_long_pause() {
        let mut pacing = Pacing::default();
        assert!(pacing.is_due(Duration::from_secs(60), 60.0));
        let rest = (0..10).filter(|_| pacing.is_due(Duration::ZERO, 60.0));
        assert_eq!(rest.count(), 3);
    }
}
