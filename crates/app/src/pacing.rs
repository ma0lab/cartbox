use std::time::Duration;

/// 一度に進める上限。スリープなどで止まっていた間の分を、まとめて早送りしないため。
const MAX_FRAMES: u32 = 4;

/// 実際の時間に合わせて、進めるフレーム数を決める。
#[derive(Default)]
pub struct Pacing {
    /// まだ進めていない時間（フレーム単位）。
    pending: f64,
}

impl Pacing {
    pub fn frames(&mut self, elapsed: Duration, frame_rate: f64) -> u32 {
        self.pending += elapsed.as_secs_f64() * frame_rate;
        let frames = self.pending.floor();
        self.pending -= frames;
        (frames as u32).min(MAX_FRAMES)
    }

    /// 次のフレームを進めるまでの時間。
    pub fn until_next(&self, frame_rate: f64) -> Duration {
        Duration::from_secs_f64((1.0 - self.pending).max(0.0) / frame_rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_speed_of_the_console_on_any_display() {
        for refresh_rate in [30.0, 60.0, 120.0, 144.0] {
            let mut pacing = Pacing::default();
            let step = Duration::from_secs_f64(1.0 / refresh_rate);
            let total: u32 = (0..(refresh_rate * 100.0) as u32)
                .map(|_| pacing.frames(step, 59.7275))
                .sum();
            assert!(total.abs_diff(5973) <= 1, "{refresh_rate}Hz: {total}");
        }
    }

    #[test]
    fn does_not_rush_after_a_long_pause() {
        let mut pacing = Pacing::default();
        assert_eq!(pacing.frames(Duration::from_secs(60), 60.0), MAX_FRAMES);
        assert_eq!(pacing.frames(Duration::ZERO, 60.0), 0);
    }
}
