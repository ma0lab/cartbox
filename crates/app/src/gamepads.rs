//! つないだゲームパッドを読む。
//!
//! ボタンは、共通のコントローラーの位置で表す。どの働きをさせるかは [`Mapping`] で決める。
//!
//! [`Mapping`]: crate::mapping::Mapping

use cartbox_core_api::{Button, Buttons, MAX_PADS, Stick};
use gilrs::{Axis, EventType, Gilrs};

const BUTTONS: [(gilrs::Button, Button); 16] = [
    (gilrs::Button::DPadUp, Button::Up),
    (gilrs::Button::DPadDown, Button::Down),
    (gilrs::Button::DPadLeft, Button::Left),
    (gilrs::Button::DPadRight, Button::Right),
    (gilrs::Button::South, Button::South),
    (gilrs::Button::East, Button::East),
    (gilrs::Button::West, Button::West),
    (gilrs::Button::North, Button::North),
    (gilrs::Button::LeftTrigger, Button::L1),
    (gilrs::Button::RightTrigger, Button::R1),
    (gilrs::Button::LeftTrigger2, Button::L2),
    (gilrs::Button::RightTrigger2, Button::R2),
    (gilrs::Button::LeftThumb, Button::L3),
    (gilrs::Button::RightThumb, Button::R3),
    (gilrs::Button::Start, Button::Start),
    (gilrs::Button::Select, Button::Select),
];

/// 1台のゲームパッド。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Gamepad {
    /// 押しているボタン。スティックの傾きは入れない。
    pub down: Buttons,
    /// 前に読んだあとで押されたボタン。もう離していても残る。
    pub tapped: Buttons,
    /// 付いていないスティックは、倒していないことにする。
    pub left: Stick,
    pub right: Stick,
    /// 左右ともスティックが付いているか。
    pub has_sticks: bool,
}

pub struct Gamepads {
    /// 使えない環境では `None`。
    gilrs: Option<Gilrs>,
}

impl Gamepads {
    pub fn new() -> Self {
        #[cfg(target_os = "macos")]
        apple::receive_in_background();
        Self {
            gilrs: Gilrs::new().ok(),
        }
    }

    /// ゲームパッドを開かない。つないであるものに、テストの結果が左右されないようにする。
    #[cfg(test)]
    pub fn none() -> Self {
        Self { gilrs: None }
    }

    /// OS の窓口で1台でも見つかれば、それだけを返す。両方を返すと、同じものを二重に数えるおそれがある。
    pub fn read(&mut self) -> Vec<Gamepad> {
        let Some(gilrs) = &mut self.gilrs else {
            return Vec::new();
        };
        // OS の窓口を使うときも、たまり続けないように読み進める。
        let gamepads = read_gilrs(gilrs);
        // USB でつないだ Xbox のコントローラーなどは、OS の窓口でしか読めない。
        #[cfg(target_os = "macos")]
        if let found @ [_, ..] = &apple::read()[..] {
            return found.to_vec();
        }
        gamepads
    }
}

fn read_gilrs(gilrs: &mut Gilrs) -> Vec<Gamepad> {
    let mut tapped = [Buttons::default(); MAX_PADS];
    // 読み進めると、ゲームパッドの状態も更新される。
    while let Some(event) = gilrs.next_event() {
        let EventType::ButtonPressed(button, _) = event.event else {
            continue;
        };
        let index = gilrs.gamepads().position(|(id, _)| id == event.id);
        if let Some(tapped) = index.and_then(|index| tapped.get_mut(index)) {
            *tapped = *tapped | pressed(|other| other == button);
        }
    }
    let gamepads = gilrs.gamepads().zip(tapped);
    gamepads
        .map(|((_, gamepad), tapped)| {
            let axes = [
                [Axis::LeftStickX, Axis::LeftStickY],
                [Axis::RightStickX, Axis::RightStickY],
            ];
            let has_sticks = axes
                .iter()
                .flatten()
                .all(|axis| gamepad.axis_code(*axis).is_some());
            // 付いていない軸は、0になる。
            let [left, right] = axes.map(|axes| stick(axes.map(|axis| gamepad.value(axis))));
            Gamepad {
                down: pressed(|button| gamepad.is_pressed(button)),
                tapped,
                left,
                right,
                has_sticks,
            }
        })
        .collect()
}

fn pressed(is_down: impl Fn(gilrs::Button) -> bool) -> Buttons {
    let down = BUTTONS.iter().filter(|(from, _)| is_down(*from));
    down.map(|(_, to)| *to).collect()
}

/// スティックの傾きを、共通のコントローラーの値に直す。右と上が正のものを受け取る。
fn stick([x, y]: [f32; 2]) -> Stick {
    let scale = |value: f32| (value * f32::from(i16::MAX)) as i16;
    Stick {
        x: scale(x),
        y: scale(-y),
    }
}

/// macOS の、ゲームパッドの窓口（Game Controller）。
#[cfg(target_os = "macos")]
mod apple {
    use cartbox_core_api::{Button, Buttons, MAX_PADS};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Sel};
    use objc2::{class, msg_send, sel};

    use super::{Gamepad, stick};

    #[link(name = "GameController", kind = "framework")]
    unsafe extern "C" {}

    fn dpad() -> [(Sel, Button); 4] {
        [
            (sel!(up), Button::Up),
            (sel!(down), Button::Down),
            (sel!(left), Button::Left),
            (sel!(right), Button::Right),
        ]
    }

    fn buttons() -> [(Sel, Button); 12] {
        [
            (sel!(buttonA), Button::South),
            (sel!(buttonB), Button::East),
            (sel!(buttonX), Button::West),
            (sel!(buttonY), Button::North),
            (sel!(leftShoulder), Button::L1),
            (sel!(rightShoulder), Button::R1),
            (sel!(leftTrigger), Button::L2),
            (sel!(rightTrigger), Button::R2),
            (sel!(leftThumbstickButton), Button::L3),
            (sel!(rightThumbstickButton), Button::R3),
            (sel!(buttonMenu), Button::Start),
            (sel!(buttonOptions), Button::Select),
        ]
    }

    /// アプリが後ろにある間も、操作を受け取るようにする。ゲームは、後ろでも進むため。
    pub fn receive_in_background() {
        let class = class!(GCController);
        // macOS 11.3 から使える。
        if class
            .class_method(sel!(setShouldMonitorBackgroundEvents:))
            .is_some()
        {
            // SAFETY: この窓口で公開されている呼び方で、あることも確かめている。
            let () = unsafe { msg_send![class, setShouldMonitorBackgroundEvents: true] };
        }
    }

    pub fn read() -> Vec<Gamepad> {
        // SAFETY: どれも、この窓口で公開されている呼び方で、返る型も合っている。
        let controllers: Retained<AnyObject> =
            unsafe { msg_send![class!(GCController), controllers] };
        let count: usize = unsafe { msg_send![&controllers, count] };
        let gamepads = (0..count).filter_map(|index| {
            let controller: Retained<AnyObject> =
                unsafe { msg_send![&controllers, objectAtIndex: index] };
            // 十字キー・4つのボタン・スティックなどがそろったものだけを使う。
            child(&controller, sel!(extendedGamepad))
        });
        let gamepads = gamepads.take(MAX_PADS);
        gamepads
            .map(|gamepad| {
                let down = pressed(&gamepad, &buttons());
                let dpad = child(&gamepad, sel!(dpad)).map(|pad| pressed(&pad, &dpad()));
                let tilt = |name| {
                    let part = child(&gamepad, name)?;
                    let axis = |name| child(&part, name).map_or(0.0, |axis| value(&axis));
                    Some(stick([axis(sel!(xAxis)), axis(sel!(yAxis))]))
                };
                let left = tilt(sel!(leftThumbstick));
                let right = tilt(sel!(rightThumbstick));
                // 押した知らせは受け取っていないので、読んだときに押しているものだけになる。
                Gamepad {
                    down: down | dpad.unwrap_or_default(),
                    tapped: Buttons::default(),
                    left: left.unwrap_or_default(),
                    right: right.unwrap_or_default(),
                    has_sticks: left.is_some() && right.is_some(),
                }
            })
            .collect()
    }

    /// `parent` の部品。このゲームパッドに無ければ `None`。`name` は、部品を返すものだけを渡す。
    fn child(parent: &AnyObject, name: Sel) -> Option<Retained<AnyObject>> {
        // SAFETY: 引数が無く、部品か nil を返す。
        unsafe { msg_send![parent, performSelector: name] }
    }

    fn pressed(parent: &AnyObject, buttons: &[(Sel, Button)]) -> Buttons {
        let down = buttons.iter().filter(|(name, _)| {
            // SAFETY: ボタンの部品だけを渡している。
            child(parent, *name).is_some_and(|button| unsafe { msg_send![&button, isPressed] })
        });
        down.map(|(_, button)| *button).collect()
    }

    fn value(axis: &AnyObject) -> f32 {
        // SAFETY: 軸の部品だけを渡している。
        unsafe { msg_send![axis, value] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_are_named_by_their_place() {
        for (from, to) in [
            (gilrs::Button::DPadUp, Button::Up),
            (gilrs::Button::DPadDown, Button::Down),
            (gilrs::Button::DPadLeft, Button::Left),
            (gilrs::Button::DPadRight, Button::Right),
            (gilrs::Button::South, Button::South),
            (gilrs::Button::East, Button::East),
            (gilrs::Button::West, Button::West),
            (gilrs::Button::North, Button::North),
            (gilrs::Button::LeftTrigger, Button::L1),
            (gilrs::Button::RightTrigger, Button::R1),
            (gilrs::Button::LeftTrigger2, Button::L2),
            (gilrs::Button::RightTrigger2, Button::R2),
            (gilrs::Button::LeftThumb, Button::L3),
            (gilrs::Button::RightThumb, Button::R3),
            (gilrs::Button::Start, Button::Start),
            (gilrs::Button::Select, Button::Select),
        ] {
            let buttons = pressed(|down| down == from);
            assert_eq!(buttons, Buttons::from_iter([to]), "{from:?}");
        }
    }

    #[test]
    fn sticks_point_right_and_down() {
        assert_eq!(stick([0.0, 0.0]), Stick::default());
        let corner = Stick {
            x: i16::MAX,
            y: i16::MAX,
        };
        assert_eq!(stick([1.0, -1.0]), corner);
        assert_eq!(stick([-2.0, 0.0]).x, i16::MIN, "範囲の外");
        assert!(!stick([0.5, -0.5]).is_tilted() && stick([0.51, 0.0]).is_tilted());
    }
}
