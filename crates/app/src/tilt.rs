//! コントローラーの操作を、本体の傾きに直す。傾きで操作するゲームで使う。

use cartbox_core_api::{Button, Pad, Stick, Tilt};

/// 本体をはね上げるボタン。
pub const HOP: Button = Button::R1;

/// いっぱいに傾けたときの大きさ。[`Tilt::ONE_G`] を1とする。
const MAX_TILT: f32 = 0.6;
/// 十字キーを押してから、いっぱいに傾くまでの秒数。
const LEAN_TIME: f32 = 0.25;
/// スティックに合わせるときと、平らに戻すときに、いっぱいの傾きの分だけ動く秒数。
///
/// 急に変えると、はね上げたことになるゲームがある。
const FOLLOW_TIME: f32 = 0.1;
/// はね上げたときの大きさと、続ける秒数。
const HOP_FORCE: f32 = 1.5;
const HOP_TIME: f32 = 0.06;
/// 触っていないスティックの、小さなずれを無かったことにする範囲。
const DEAD_ZONE: f32 = 0.1;

/// 本体の動き。1フレームごとに進める。
#[derive(Default)]
pub struct Motion {
    /// 左右と上下の傾き（-1〜1）。
    lean: [f32; 2],
    /// はね上げている残りの秒数。
    hop: f32,
    was_hop_pressed: bool,
}

impl Motion {
    /// `seconds` だけ進めたときの傾き。
    pub fn advance(&mut self, pad: &Pad, seconds: f32) -> Tilt {
        let Stick { x, y } = pad.left;
        for (lean, tilt, before, after) in [
            (0, x, Button::Left, Button::Right),
            (1, y, Button::Up, Button::Down),
        ] {
            let [before, after] = [before, after].map(|button| pad.buttons.is_pressed(button));
            let lean = &mut self.lean[lean];
            *lean = match (before, after) {
                (true, false) => lean_toward(*lean, -1.0, seconds),
                (false, true) => lean_toward(*lean, 1.0, seconds),
                _ => approach(*lean, stick_lean(tilt), seconds / FOLLOW_TIME),
            };
        }
        let is_hop_pressed = pad.buttons.is_pressed(HOP);
        self.hop = if is_hop_pressed && !self.was_hop_pressed {
            HOP_TIME
        } else {
            self.hop - seconds
        };
        self.was_hop_pressed = is_hop_pressed;
        // 斜めでも、いっぱいの傾きを超えない。
        let [x, y] = self.lean;
        let scale = MAX_TILT / x.hypot(y).max(1.0);
        let y = if self.hop > 0.0 {
            -HOP_FORCE
        } else {
            y * scale
        };
        let force = |value: f32| (value * f32::from(Tilt::ONE_G)) as i16;
        Tilt {
            x: force(x * scale),
            y: force(y),
        }
    }
}

/// 十字キーで `side`（-1か1）に傾ける。反対に傾いていれば、先に平らまで戻す。
fn lean_toward(lean: f32, side: f32, seconds: f32) -> f32 {
    if lean * side < 0.0 {
        approach(lean, 0.0, seconds / FOLLOW_TIME)
    } else {
        approach(lean, side, seconds / LEAN_TIME)
    }
}

/// `target` に、多くても `step` だけ近づける。
fn approach(value: f32, target: f32, step: f32) -> f32 {
    value + (target - value).clamp(-step, step)
}

fn stick_lean(tilt: i16) -> f32 {
    let tilt = f32::from(tilt) / f32::from(i16::MAX);
    let size = (tilt.abs() - DEAD_ZONE).max(0.0) / (1.0 - DEAD_ZONE);
    size.min(1.0).copysign(tilt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_core_api::Buttons;

    const FRAME: f32 = 1.0 / 60.0;
    const FULL: i16 = (MAX_TILT * Tilt::ONE_G as f32) as i16;

    fn keys(buttons: &[Button]) -> Pad {
        Pad {
            buttons: Buttons::from_iter(buttons.iter().copied()),
            ..Pad::default()
        }
    }

    fn stick(x: f32, y: f32) -> Pad {
        let scale = |value: f32| (value * f32::from(i16::MAX)) as i16;
        Pad {
            left: Stick {
                x: scale(x),
                y: scale(y),
            },
            ..Pad::default()
        }
    }

    /// `frames` フレームの間、同じ操作を続けたときの、最後の傾き。
    fn hold(motion: &mut Motion, pad: Pad, frames: usize) -> Tilt {
        let tilts = (0..frames).map(|_| motion.advance(&pad, FRAME));
        tilts.last().unwrap()
    }

    #[test]
    fn keys_tilt_little_by_little() {
        for (button, x, y) in [
            (Button::Left, -FULL, 0),
            (Button::Right, FULL, 0),
            (Button::Up, 0, -FULL),
            (Button::Down, 0, FULL),
        ] {
            let mut motion = Motion::default();
            let short = hold(&mut motion, keys(&[button]), 3);
            assert_eq!(
                (short.x.signum(), short.y.signum()),
                (x.signum(), y.signum())
            );
            assert!((short.x + short.y).abs() < FULL / 4, "{button:?}");
            assert_eq!(hold(&mut motion, keys(&[button]), 13), Tilt { x, y });
            assert_eq!(hold(&mut motion, keys(&[]), 7), Tilt::default());
        }
    }

    #[test]
    fn slants_are_not_steeper() {
        let mut motion = Motion::default();
        let tilt = hold(&mut motion, keys(&[Button::Right, Button::Down]), 60);
        assert_eq!(tilt.x, tilt.y);
        let size = f32::from(tilt.x).hypot(f32::from(tilt.y));
        assert!((size - f32::from(FULL)).abs() < 2.0, "{size}");
    }

    #[test]
    fn the_stick_tilts_as_far_as_it_is_moved() {
        let mut motion = Motion::default();
        // 触っていないときの、小さなずれ。
        assert_eq!(hold(&mut motion, stick(0.05, -0.05), 60), Tilt::default());
        let half = hold(&mut motion, stick(-0.55, 0.0), 60);
        assert!((half.x + FULL / 2).abs() < 3, "{half:?}");
        assert_eq!(
            hold(&mut motion, stick(0.0, 1.0), 60),
            Tilt { x: 0, y: FULL }
        );
    }

    #[test]
    fn the_tilt_never_jumps_without_a_hop() {
        let mut motion = Motion::default();
        let mut before = Tilt::default();
        let limit = (f32::from(FULL) * FRAME / FOLLOW_TIME) as i16 + 2;
        for pad in [
            keys(&[Button::Up]),
            keys(&[Button::Down]),
            stick(0.0, -1.0),
            stick(0.0, 1.0),
            keys(&[]),
        ] {
            for _ in 0..20 {
                let tilt = motion.advance(&pad, FRAME);
                assert!((tilt.y - before.y).abs() <= limit);
                before = tilt;
            }
        }
    }

    #[test]
    fn a_hop_is_one_short_push() {
        let mut motion = Motion::default();
        hold(&mut motion, keys(&[Button::Right]), 30);
        let pad = keys(&[Button::Right, HOP]);
        let mut pushes = |frames: usize, pad: &Pad| {
            let tilts = (0..frames).map(|_| motion.advance(pad, FRAME));
            let up = tilts.filter(|tilt| tilt.y < -Tilt::ONE_G);
            up.inspect(|tilt| assert_eq!(tilt.x, FULL)).count()
        };
        // 押し続けても、1回だけ。離してから押すと、またはねる。
        assert_eq!(pushes(60, &pad), 4);
        assert_eq!(pushes(1, &keys(&[Button::Right])), 0);
        assert_eq!(pushes(60, &pad), 4);
    }
}
