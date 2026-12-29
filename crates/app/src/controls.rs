//! キーボードとゲームパッドを、共通のコントローラーに直す。

use cartbox_core_api::{Button, Buttons, Input, MAX_PADS, PadKind, Stick};
use eframe::egui::{Context, Event, Key, Modifiers};

use crate::gamepads::{Gamepad, Gamepads};
use crate::mapping::Mapping;

/// SELECT は Shift。egui では左右を区別できないので、どちらでも押せる。
const KEYS: [(Key, Button); 13] = [
    (Key::ArrowUp, Button::Up),
    (Key::ArrowDown, Button::Down),
    (Key::ArrowLeft, Button::Left),
    (Key::ArrowRight, Button::Right),
    (Key::X, Button::East),
    (Key::Z, Button::South),
    (Key::D, Button::West),
    (Key::E, Button::North),
    (Key::Enter, Button::Start),
    (Key::A, Button::L1),
    (Key::S, Button::R1),
    (Key::Q, Button::L2),
    (Key::W, Button::R2),
];

/// ゲームパッドで、メニューを開くのに同時に押すボタン。割り当てを変えても、同じものを使う。
pub const MENU: [Button; 2] = [Button::L3, Button::R3];

pub struct Controls {
    gamepads: Gamepads,
    /// ゲームパッドで押している、割り当てる前のボタン。スティックの傾きは入れない。
    /// つないでいなければ `None`。
    gamepad: Option<Buttons>,
    /// 前にフレームを進めたあとで押されたボタン。もう離していても残す。
    tapped: [Buttons; MAX_PADS],
    /// 画面のコントローラーで押しているボタン。
    touched: Buttons,
    /// 1人目が押したままでも、離すまで無かったことにするボタン。
    ignored: Buttons,
    /// 前に読んだ、1人目が押しているボタン。
    held: Buttons,
    /// 1人目が倒したままでも、中央の近くに戻るまで、倒していないことにする左右のスティック。
    ignored_sticks: [bool; 2],
    /// 前に読んだときに、1人目が左右のスティックを倒していたか。
    held_sticks: [bool; 2],
    /// 最後に読んだときに、[`MENU`] がすべて押された。
    is_menu_pressed: bool,
    /// つないであることにするゲームパッド。
    #[cfg(test)]
    plugged: Option<Gamepad>,
}

/// 画面に出す、ボタンに割り当てたキーの名前。割り当てていなければ `None`。
pub fn key_name(button: Button) -> Option<&'static str> {
    if button == Button::Select {
        return Some("Shift");
    }
    let (key, _) = KEYS.iter().find(|(_, other)| *other == button)?;
    Some(key.name())
}

/// キーが新しく押されたか。押したままのキーリピートと、Cmd などとの組み合わせは数えない。
pub fn is_newly_pressed(context: &Context, key: Key) -> bool {
    context.input(|input| {
        input.events.iter().any(|event| {
            matches!(event, Event::Key { key: other, pressed: true, repeat: false, modifiers, .. }
                if *other == key && !is_shortcut(modifiers))
        })
    })
}

/// Cmd+H や Cmd+0 のような、OS や egui が使う組み合わせか。Shift は SELECT なので、含めない。
pub fn is_shortcut(modifiers: &Modifiers) -> bool {
    modifiers.command || modifiers.ctrl || modifiers.alt
}

/// 選んでいるものを決めるボタンが押されたか。
pub fn is_decided(pressed: Buttons) -> bool {
    pressed.is_pressed(Button::East) || pressed.is_pressed(Button::Start)
}

impl Controls {
    pub fn new() -> Self {
        Self::with(Gamepads::new())
    }

    /// ゲームパッドを開かない。つないであるものに、テストの結果が左右されないようにする。
    #[cfg(test)]
    pub fn keyboard_only() -> Self {
        Self::with(Gamepads::none())
    }

    fn with(gamepads: Gamepads) -> Self {
        Self {
            gamepads,
            gamepad: None,
            tapped: Default::default(),
            touched: Buttons::default(),
            ignored: Buttons::default(),
            held: Buttons::default(),
            ignored_sticks: [false; 2],
            held_sticks: [false; 2],
            is_menu_pressed: false,
            #[cfg(test)]
            plugged: None,
        }
    }

    /// 次のフレームに渡す入力。キーボードは、1台目のゲームパッドと一緒に1人目になる。
    /// `has_advanced` は、前に読んだ入力でフレームを進めたかどうか。
    pub fn read(&mut self, context: &Context, mapping: &Mapping, has_advanced: bool) -> Input {
        let gamepads = self.gamepads.read();
        #[cfg(test)]
        let gamepads = self.plugged.map_or(gamepads, |gamepad| vec![gamepad]);
        self.combine(context, mapping, has_advanced, &gamepads)
    }

    fn combine(
        &mut self,
        context: &Context,
        mapping: &Mapping,
        has_advanced: bool,
        gamepads: &[Gamepad],
    ) -> Input {
        // 今回の更新で押されたボタンは次のフレームに渡すので、集める前に消す。
        if has_advanced {
            self.tapped = Default::default();
        }
        self.collect_taps(context);
        for (tapped, gamepad) in self.tapped.iter_mut().zip(gamepads) {
            *tapped = *tapped | mapping.apply(gamepad.tapped);
        }
        let gamepad = gamepads
            .iter()
            .map(|gamepad| gamepad.down | gamepad.tapped)
            .reduce(|all, buttons| all | buttons);
        let before = std::mem::replace(&mut self.gamepad, gamepad);
        let is_menu_held = |down: Buttons| MENU.iter().all(|button| down.is_pressed(*button));
        self.is_menu_pressed =
            gamepad.is_some_and(is_menu_held) && !before.is_some_and(is_menu_held);
        let mut input = Input::default();
        for (pad, tapped) in input.pads.iter_mut().zip(self.tapped) {
            pad.buttons = tapped;
        }
        for (pad, gamepad) in input.pads.iter_mut().zip(gamepads) {
            pad.buttons = pad.buttons | mapping.apply(gamepad.down);
            (pad.left, pad.right) = (gamepad.left, gamepad.right);
            pad.kind = if gamepad.has_sticks {
                PadKind::Sticks
            } else {
                PadKind::Buttons
            };
        }
        // ゲームパッドが無くても、キーボードで遊べる。
        if gamepads.is_empty() {
            input.pads[0].kind = PadKind::Buttons;
        }
        let first = &mut input.pads[0].buttons;
        context.input(|state| press(first, |key| state.key_down(key)));
        self.held = *first;
        // 離したものは、次に押したときから数える。
        let released = self.ignored.without(*first);
        self.ignored = self.ignored.without(released);
        *first = first.without(self.ignored);
        let first = &mut input.pads[0];
        for (index, stick) in [&mut first.left, &mut first.right].into_iter().enumerate() {
            self.held_sticks[index] = stick.is_tilted();
            self.ignored_sticks[index] &= stick.is_tilted();
            if self.ignored_sticks[index] {
                *stick = Stick::default();
            }
        }
        for pad in &mut input.pads {
            release_opposites(&mut pad.buttons);
        }
        input
    }

    /// 画面のコントローラーで押しているボタンを、次に読む入力に足す。
    pub fn touch(&mut self, buttons: Buttons) {
        self.touched = buttons;
    }

    /// 最後に [`Controls::read`] で読んだ、割り当てる前のゲームパッドのボタン。
    pub fn gamepad(&self) -> Option<Buttons> {
        self.gamepad
    }

    /// 最後に [`Controls::read`] で読んだときに、ゲームパッドで [`MENU`] が新しく押されたか。
    pub fn is_menu_pressed(&self) -> bool {
        self.is_menu_pressed
    }

    /// いま1人目が押しているボタンと、倒しているスティックを、離すまで無かったことにする。
    pub fn ignore_held(&mut self) {
        self.ignored = self.held;
        self.ignored_sticks = self.held_sticks;
        self.tapped = Default::default();
    }

    /// 次に読むときから、`gamepad` だけをつないであることにする。
    #[cfg(test)]
    pub fn plug(&mut self, gamepad: Gamepad) {
        self.plugged = Some(gamepad);
    }

    /// 離すまで無かったことにしているボタンかスティックがあるか。
    #[cfg(test)]
    pub fn is_ignoring(&self) -> bool {
        self.ignored != Buttons::default() || self.ignored_sticks != [false; 2]
    }

    fn collect_taps(&mut self, context: &Context) {
        // 画面のコントローラーが出ていない間も残らないよう、1回だけ使う。
        self.tapped[0] = self.tapped[0] | std::mem::take(&mut self.touched);
        context.input(|state| {
            for event in &state.events {
                // `key_pressed` は、押したままのキーリピートも数えるので使わない。
                if let Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    ..
                } = event
                {
                    press(&mut self.tapped[0], |from| from == *key);
                }
            }
            // Shift は、押したことがイベントに出ない。
            if state.modifiers.shift {
                self.tapped[0].set(Button::Select, true);
            }
        });
    }
}

fn press(buttons: &mut Buttons, is_down: impl Fn(Key) -> bool) {
    for (from, to) in &KEYS {
        if is_down(*from) {
            buttons.set(*to, true);
        }
    }
}

/// 実機の十字キーは、反対の向きを同時に押せない。両方押されたら、どちらも離した扱いにする。
fn release_opposites(buttons: &mut Buttons) {
    for (one, other) in [(Button::Up, Button::Down), (Button::Left, Button::Right)] {
        if buttons.is_pressed(one) && buttons.is_pressed(other) {
            buttons.set(one, false);
            buttons.set(other, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::RawInput;

    /// キーを押す（`true`）・離す（`false`）操作を1回の更新で渡し、1人目のボタンを読む。
    /// `has_advanced` は、その前にフレームを進めたかどうか。
    fn update(
        controls: &mut Controls,
        context: &Context,
        keys: &[(Key, bool)],
        has_advanced: bool,
    ) -> Buttons {
        let events = keys.iter().map(|&(key, pressed)| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        let raw = RawInput {
            events: events.collect(),
            ..Default::default()
        };
        read(controls, context, raw, has_advanced)
    }

    fn read(
        controls: &mut Controls,
        context: &Context,
        raw: RawInput,
        has_advanced: bool,
    ) -> Buttons {
        let mut input = Input::default();
        let _ = context.run(raw, |context| {
            input = controls.read(context, &Mapping::default(), has_advanced);
        });
        assert_eq!(input.pads[1..], Input::default().pads[1..]);
        assert_eq!(input.pads[0].kind, PadKind::Buttons);
        input.pads[0].buttons
    }

    #[test]
    fn keys_press_the_expected_buttons() {
        for (key, button) in [
            (Key::ArrowUp, Button::Up),
            (Key::ArrowDown, Button::Down),
            (Key::ArrowLeft, Button::Left),
            (Key::ArrowRight, Button::Right),
            (Key::X, Button::East),
            (Key::Z, Button::South),
            (Key::D, Button::West),
            (Key::E, Button::North),
            (Key::Enter, Button::Start),
            (Key::A, Button::L1),
            (Key::S, Button::R1),
            (Key::Q, Button::L2),
            (Key::W, Button::R2),
        ] {
            let (mut controls, context) = (Controls::keyboard_only(), Context::default());
            let expected = Buttons::from_iter([button]);
            let buttons = update(&mut controls, &context, &[(key, true)], false);
            assert_eq!(buttons, expected, "{key:?}");
            let buttons = update(&mut controls, &context, &[], true);
            assert_eq!(buttons, expected, "{key:?} を押したまま");
        }
    }

    #[test]
    fn shift_presses_select() {
        let raw = RawInput {
            modifiers: Modifiers::SHIFT,
            ..Default::default()
        };
        let buttons = read(
            &mut Controls::keyboard_only(),
            &Context::default(),
            raw,
            false,
        );
        assert_eq!(buttons, Buttons::from_iter([Button::Select]));
    }

    #[test]
    fn gamepads_press_the_assigned_buttons() {
        let mut mapping = Mapping::default();
        mapping.assign(Button::East, Button::West);
        let (mut controls, context) = (Controls::keyboard_only(), Context::default());
        let gamepad = |down: &[Button], tapped: &[Button]| Gamepad {
            down: down.iter().copied().collect(),
            tapped: tapped.iter().copied().collect(),
            ..Default::default()
        };
        // 倒していても、十字キーには混ぜない。
        let sticks = [Stick { x: i16::MAX, y: 2 }, Stick { x: 3, y: 4 }];
        let first = Gamepad {
            left: sticks[0],
            right: sticks[1],
            has_sticks: true,
            ..gamepad(&[Button::West, Button::Up], &[Button::L1])
        };
        // 左のスティックだけが付いているもの。
        let second = Gamepad {
            left: sticks[0],
            ..gamepad(&[Button::East], &[])
        };
        let mut input = Input::default();
        let _ = context.run(RawInput::default(), |context| {
            input = controls.combine(context, &mapping, false, &[first, second]);
        });
        let expected = Buttons::from_iter([Button::East, Button::Up, Button::L1]);
        assert_eq!(input.pads[0].buttons, expected);
        assert_eq!(input.pads[1].buttons, Buttons::from_iter([Button::West]));
        assert_eq!([input.pads[0].left, input.pads[0].right], sticks);
        assert_eq!(input.pads[1].left, sticks[0]);
        let kinds = input.pads.map(|pad| pad.kind);
        let expected = [PadKind::Sticks, PadKind::Buttons];
        assert_eq!(kinds[..2], expected);
        assert_eq!(kinds[2..], [PadKind::Disconnected; 2]);
        let down = Buttons::from_iter([Button::West, Button::Up, Button::L1, Button::East]);
        assert_eq!(controls.gamepad(), Some(down));
    }

    #[test]
    fn both_sticks_open_the_menu_once() {
        let (mut controls, context) = (Controls::keyboard_only(), Context::default());
        let mut read = |down: &[Button]| {
            let gamepad = Gamepad {
                down: down.iter().copied().collect(),
                ..Default::default()
            };
            let _ = context.run(RawInput::default(), |context| {
                controls.combine(context, &Mapping::default(), true, &[gamepad]);
            });
            controls.is_menu_pressed()
        };
        assert!(!read(&[Button::L3]));
        assert!(read(&MENU));
        assert!(!read(&MENU), "押したまま");
        assert!(!read(&[Button::R3]));
        assert!(read(&MENU));
    }

    #[test]
    fn released_buttons_work_again() {
        let (mut controls, context) = (Controls::keyboard_only(), Context::default());
        let keys = [(Key::X, true), (Key::ArrowUp, true)];
        update(&mut controls, &context, &keys, true);
        controls.ignore_held();
        let buttons = update(&mut controls, &context, &[], true);
        assert_eq!(buttons, Buttons::default(), "押したまま");
        let buttons = update(&mut controls, &context, &[(Key::Z, true)], true);
        assert_eq!(buttons, Buttons::from_iter([Button::South]));
        update(&mut controls, &context, &[(Key::X, false)], true);
        let buttons = update(&mut controls, &context, &[(Key::X, true)], true);
        assert_eq!(buttons, Buttons::from_iter([Button::East, Button::South]));
    }

    #[test]
    fn released_sticks_work_again() {
        let (mut controls, context) = (Controls::keyboard_only(), Context::default());
        let [center, near, down] = [0, 10_000, i16::MAX].map(|y| Stick { x: 0, y });
        let read = |controls: &mut Controls, left, right| {
            let gamepad = Gamepad {
                left,
                right,
                has_sticks: true,
                ..Default::default()
            };
            let mut input = Input::default();
            let _ = context.run(RawInput::default(), |context| {
                let mapping = Mapping::default();
                input = controls.combine(context, &mapping, true, &[gamepad, gamepad]);
            });
            // 2人目は、そのまま。
            assert_eq!([input.pads[1].left, input.pads[1].right], [left, right]);
            [input.pads[0].left, input.pads[0].right]
        };
        assert_eq!(read(&mut controls, down, center), [down, center]);
        controls.ignore_held();
        for _ in 0..2 {
            // 倒していなかったほうは、すぐに使える。
            let sticks = read(&mut controls, down, down);
            assert_eq!(sticks, [center, down], "倒したまま");
        }
        assert_eq!(read(&mut controls, near, down), [near, down]);
        assert!(!controls.is_ignoring());
        assert_eq!(read(&mut controls, down, down), [down, down]);
        controls.ignore_held();
        assert_eq!(read(&mut controls, down, down), [center, center]);
    }

    #[test]
    fn opposite_directions_cancel_out() {
        for (one, other) in [
            (Key::ArrowLeft, Key::ArrowRight),
            (Key::ArrowUp, Key::ArrowDown),
        ] {
            let keys = [(one, true), (other, true), (Key::X, true)];
            let buttons = update(
                &mut Controls::keyboard_only(),
                &Context::default(),
                &keys,
                false,
            );
            assert_eq!(buttons, Buttons::from_iter([Button::East]), "{one:?}");
        }
    }

    #[test]
    fn short_presses_last_until_a_frame_runs() {
        let (mut controls, context) = (Controls::keyboard_only(), Context::default());
        let expected = Buttons::from_iter([Button::East]);
        let keys = [(Key::X, true), (Key::X, false)];
        assert_eq!(update(&mut controls, &context, &keys, false), expected);
        assert_eq!(update(&mut controls, &context, &[], false), expected);
        let buttons = update(&mut controls, &context, &[], true);
        assert_eq!(buttons, Buttons::default());
    }

    #[test]
    fn short_presses_right_after_a_frame_last_until_the_next_one() {
        let (mut controls, context) = (Controls::keyboard_only(), Context::default());
        let expected = Buttons::from_iter([Button::East]);
        let keys = [(Key::X, true), (Key::X, false)];
        assert_eq!(update(&mut controls, &context, &keys, true), expected);
        assert_eq!(update(&mut controls, &context, &[], false), expected);
    }

    #[test]
    fn touched_buttons_last_until_a_frame_runs() {
        let (mut controls, context) = (Controls::keyboard_only(), Context::default());
        let expected = Buttons::from_iter([Button::Start]);
        controls.touch(expected);
        // 前のフレームが終わったあとで押したものは、次のフレームに渡す。
        assert_eq!(update(&mut controls, &context, &[], true), expected);
        assert_eq!(update(&mut controls, &context, &[], false), expected);
        let buttons = update(&mut controls, &context, &[], true);
        assert_eq!(buttons, Buttons::default());
    }

    #[test]
    fn only_the_plain_key_is_newly_pressed() {
        let is_pressed_by = |modifiers, count| {
            let event = Event::Key {
                key: Key::H,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };
            let context = Context::default();
            let mut is_pressed = false;
            for _ in 0..count {
                let raw = RawInput {
                    events: vec![event.clone()],
                    ..Default::default()
                };
                let _ = context.run(raw, |context| {
                    is_pressed = is_newly_pressed(context, Key::H);
                    assert!(!is_newly_pressed(context, Key::Escape));
                });
            }
            is_pressed
        };
        assert!(is_pressed_by(Modifiers::NONE, 1));
        assert!(is_pressed_by(Modifiers::SHIFT, 1));
        // 押したままにしても、1回だけ数える。
        assert!(!is_pressed_by(Modifiers::NONE, 2));
        assert!(!is_pressed_by(Modifiers::COMMAND, 1));
    }

    #[test]
    fn buttons_have_key_names() {
        assert_eq!(key_name(Button::East), Some("X"));
        assert_eq!(key_name(Button::South), Some("Z"));
        assert_eq!(key_name(Button::Start), Some("Enter"));
        assert_eq!(key_name(Button::Select), Some("Shift"));
        assert_eq!(key_name(Button::L1), Some("A"));
        assert_eq!(key_name(Button::R1), Some("S"));
        assert_eq!(key_name(Button::West), Some("D"));
        assert_eq!(key_name(Button::North), Some("E"));
        assert_eq!(key_name(Button::L2), Some("Q"));
        assert_eq!(key_name(Button::R2), Some("W"));
        assert_eq!(key_name(Button::L3), None);
    }

    #[test]
    fn turning_around_never_releases_both_directions() {
        let (mut controls, context) = (Controls::keyboard_only(), Context::default());
        update(&mut controls, &context, &[(Key::ArrowLeft, true)], false);
        // 押したままのキーリピートは、新しく押した扱いにしない。
        let buttons = update(&mut controls, &context, &[(Key::ArrowLeft, true)], true);
        assert_eq!(buttons, Buttons::from_iter([Button::Left]));
        let keys = [(Key::ArrowLeft, false), (Key::ArrowRight, true)];
        let buttons = update(&mut controls, &context, &keys, false);
        assert_eq!(buttons, Buttons::from_iter([Button::Right]));
    }
}
