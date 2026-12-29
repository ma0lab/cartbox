//! 入りきらない名前を、選んだときに1回だけ、ゆっくり流して全部見せる。

use std::path::{Path, PathBuf};

/// 選んでから流し始めるまで・流し終わってから戻り始めるまで・戻るのにかける秒数。
const WAIT: f32 = 0.8;
const HOLD: f32 = 1.2;
const BACK: f32 = 0.4;
/// 1秒に流す長さ。
const SPEED: f32 = 34.0;

#[derive(Default)]
pub struct Marquee {
    /// 選んでいるゲームと、選んだ時刻。番号は、並べ直すと別のゲームのものになる。
    chosen: Option<(PathBuf, f64)>,
}

/// 名前の出し方。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    /// これから流す。
    Waiting,
    /// 左へ、この長さだけずらす。
    Moving(f32),
    Done,
}

impl Marquee {
    /// `game` を選んでいる。変わったら、始めから流す。
    pub fn follow(&mut self, game: &Path, now: f64) {
        let chosen = self.chosen.as_ref();
        if chosen.is_none_or(|(chosen, _)| chosen != game) {
            self.chosen = Some((game.to_owned(), now));
        }
    }

    /// `hidden` だけ入りきらない名前の、いまの出し方。
    pub fn phase(&self, hidden: f32, now: f64) -> Phase {
        let Some((_, start)) = self.chosen.as_ref().filter(|_| hidden > 0.0) else {
            return Phase::Done;
        };
        let time = (now - start) as f32 - WAIT;
        let end = hidden / SPEED;
        if time < 0.0 {
            Phase::Waiting
        } else if time < end + HOLD {
            Phase::Moving((time * SPEED).min(hidden))
        } else if time < end + HOLD + BACK {
            let left = 1.0 - (time - end - HOLD) / BACK;
            Phase::Moving(hidden * left * left)
        } else {
            Phase::Done
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_is_shown_once() {
        let [game, other] = ["a.gb", "b.gb"].map(Path::new);
        let mut marquee = Marquee::default();
        assert_eq!(marquee.phase(68.0, 0.0), Phase::Done);
        marquee.follow(game, 10.0);
        // 68の長さを、2秒で流す。
        for (time, expected) in [
            (10.5, Phase::Waiting),
            (11.8, Phase::Moving(34.0)),
            (12.9, Phase::Moving(68.0)),
            (13.9, Phase::Moving(68.0)),
            (14.5, Phase::Done),
            (60.0, Phase::Done),
        ] {
            marquee.follow(game, time);
            match (marquee.phase(68.0, time), expected) {
                (Phase::Moving(shift), Phase::Moving(expected)) => {
                    assert!((shift - expected).abs() < 0.1, "{time} {shift}");
                }
                (phase, expected) => assert_eq!(phase, expected, "{time}"),
            }
        }
        // 選び直すと、もう1回流れる。
        marquee.follow(other, 61.0);
        marquee.follow(game, 62.0);
        assert_eq!(marquee.phase(68.0, 62.5), Phase::Waiting);
        // 全部入っていれば、流れない。
        assert_eq!(marquee.phase(0.0, 62.5), Phase::Done);
    }
}
