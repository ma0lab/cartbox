use std::ops::BitOr;

/// 同時に使えるコントローラーの数。
pub const MAX_PADS: usize = 4;

/// 1フレーム分の入力。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Input {
    pub pads: [Pad; MAX_PADS],
    /// 本体の傾き。[`Core::has_tilt_sensor`] のゲームで使う。
    ///
    /// [`Core::has_tilt_sensor`]: crate::Core::has_tilt_sensor
    pub tilt: Tilt,
    pub clock: Clock,
}

/// 本体の傾きや動きで、画面と平行にかかる加速度。右と下に傾けたときが正。
///
/// 傾けただけなら [`Tilt::ONE_G`] まで。本体を振ると、それより大きくなる。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tilt {
    pub x: i16,
    pub y: i16,
}

impl Tilt {
    /// 重力と同じ大きさ。まっすぐに立てたときの値になる。
    pub const ONE_G: i16 = 0x1000;
}

/// 現在の時刻。カセットや本体に時計がある機種で使う。
///
/// コアは自分で時計を見ず、この値だけを使う。電源を切っていた間の経過時間は、
/// セーブに残した時刻との差で求める。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Clock {
    /// 1970年1月1日0時（UTC）からの秒数。
    pub unix_seconds: i64,
    /// UTCとの時差（秒）。日本は32400。
    pub utc_offset_seconds: i32,
}

impl Clock {
    /// 時差を足した秒数。日付や時刻を表示する機種で使う。
    pub fn local_seconds(self) -> i64 {
        self.unix_seconds + i64::from(self.utc_offset_seconds)
    }
}

/// 共通のコントローラー。機種のボタンへの割り当ては、各コアが行う。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pad {
    pub kind: PadKind,
    /// スティックの傾きは入っていない。
    pub buttons: Buttons,
    /// スティックが片方だけのものでは、[`PadKind::Buttons`] でも値が入る。
    pub left: Stick,
    pub right: Stick,
}

impl Pad {
    /// 左のスティックも、十字キーとして数えたボタン。スティックの無い機種や、メニューで使う。
    /// 十字キーを左右（上下）のどちらかに押している間は、その向きのスティックの傾きを使わない。
    pub fn buttons_with_stick(&self) -> Buttons {
        let mut buttons = self.buttons;
        for (tilt, before, after) in [
            (self.left.x, Button::Left, Button::Right),
            (self.left.y, Button::Up, Button::Down),
        ] {
            if buttons.is_pressed(before) || buttons.is_pressed(after) {
                continue;
            }
            buttons.set(before, tilt < -STICK_THRESHOLD);
            buttons.set(after, tilt > STICK_THRESHOLD);
        }
        buttons
    }
}

/// コントローラーの種類。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PadKind {
    /// つないでいない。
    #[default]
    Disconnected,
    /// 十字キーとボタンだけ。
    Buttons,
    /// 左右のスティックも付いている。
    Sticks,
}

/// スティックを、これより大きく倒すと、十字キーを押したことにする。
const STICK_THRESHOLD: i16 = i16::MAX / 2;

/// 右と下が正。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stick {
    pub x: i16,
    pub y: i16,
}

impl Stick {
    /// 十字キーを押したことになるほど、倒しているか。
    pub fn is_tilted(self) -> bool {
        [self.x, self.y]
            .iter()
            .any(|tilt| tilt.unsigned_abs() > STICK_THRESHOLD.unsigned_abs())
    }
}

/// 名前は位置で決める（South は、右側4つの下のボタン）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Button {
    Up,
    Down,
    Left,
    Right,
    South,
    East,
    West,
    North,
    L1,
    R1,
    L2,
    R2,
    L3,
    R3,
    Start,
    Select,
}

/// 押されているボタンの集まり。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Buttons(u16);

impl Buttons {
    pub fn set(&mut self, button: Button, pressed: bool) {
        let bit = 1 << button as u8;
        if pressed {
            self.0 |= bit;
        } else {
            self.0 &= !bit;
        }
    }

    pub fn is_pressed(self, button: Button) -> bool {
        self.0 & (1 << button as u8) != 0
    }

    /// `order` の順に、ビット0から並べた値。押していると1になる。
    pub fn bits(self, order: &[Button]) -> u16 {
        let bit = |(index, button): (usize, &Button)| u16::from(self.is_pressed(*button)) << index;
        order.iter().enumerate().map(bit).sum()
    }

    /// `other` で押されているボタンを除いたもの。
    pub fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

/// どちらかで押されているボタン。
impl BitOr for Buttons {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl FromIterator<Button> for Buttons {
    fn from_iter<T: IntoIterator<Item = Button>>(pressed: T) -> Self {
        let mut buttons = Self::default();
        for button in pressed {
            buttons.set(button, true);
        }
        buttons
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_time_includes_the_offset() {
        let clock = Clock {
            unix_seconds: 100,
            utc_offset_seconds: 32_400,
        };
        assert_eq!(clock.local_seconds(), 32_500);
    }

    #[test]
    fn buttons_are_independent() {
        let mut buttons = Buttons::default();
        buttons.set(Button::Up, true);
        buttons.set(Button::Select, true);
        buttons.set(Button::Up, false);
        assert!(!buttons.is_pressed(Button::Up));
        assert!(buttons.is_pressed(Button::Select));
        assert!(!buttons.is_pressed(Button::Start));
    }

    #[test]
    fn bits_follow_the_given_order() {
        let buttons = Buttons::from_iter([Button::Up, Button::East, Button::Select]);
        let order = [Button::East, Button::Down, Button::Select];
        assert_eq!(buttons.bits(&order), 0b101);
        assert_eq!(buttons.bits(&[Button::Up; 16]), 0xFFFF);
        assert_eq!(buttons.bits(&[]), 0);
    }

    #[test]
    fn buttons_can_be_added_and_removed() {
        let one = Buttons::from_iter([Button::Up, Button::East]);
        let other = Buttons::from_iter([Button::East, Button::Select]);
        let both = Buttons::from_iter([Button::Up, Button::East, Button::Select]);
        assert_eq!(one | other, both);
        assert_eq!(one.without(other), Buttons::from_iter([Button::Up]));
        assert_eq!(one.without(one), Buttons::default());
    }

    #[test]
    fn the_left_stick_works_as_the_direction_buttons() {
        use Button::{Down, East, Left, Right, Up};
        const HALF: i16 = i16::MAX / 2;
        for (x, y, pressed, expected) in [
            (0, 0, vec![], vec![]),
            (HALF, -HALF, vec![], vec![]),
            (HALF + 1, 0, vec![], vec![Right]),
            (i16::MIN, 3000, vec![], vec![Left]),
            (0, -HALF - 1, vec![], vec![Up]),
            (i16::MAX, i16::MAX, vec![East], vec![Right, Down, East]),
            // 十字キーのほうを使う。もう一方の向きには、スティックも効く。
            (i16::MAX, 0, vec![Left], vec![Left]),
            (i16::MAX, i16::MIN, vec![Down], vec![Right, Down]),
        ] {
            let pad = Pad {
                buttons: Buttons::from_iter(pressed),
                left: Stick { x, y },
                right: Stick {
                    x: i16::MAX,
                    y: i16::MAX,
                },
                ..Pad::default()
            };
            let expected = Buttons::from_iter(expected);
            assert_eq!(pad.buttons_with_stick(), expected, "{x} {y}");
            let is_tilted = [x, y].iter().any(|tilt| !(-HALF..=HALF).contains(tilt));
            assert_eq!(pad.left.is_tilted(), is_tilted, "{x} {y}");
        }
    }
}
