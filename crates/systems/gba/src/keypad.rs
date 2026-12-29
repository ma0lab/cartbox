//! ボタンと、ボタンによる割り込み。

use cartbox_core_api::{Button, Buttons};

/// KEYINPUT のビット0から順に並ぶ。共通のコントローラーでは、右が A、下が B になる。
const ORDER: [Button; 10] = [
    Button::East,
    Button::South,
    Button::Select,
    Button::Start,
    Button::Right,
    Button::Left,
    Button::Up,
    Button::Down,
    Button::R1,
    Button::L1,
];

const MASK: u16 = (1 << ORDER.len()) - 1;
/// 割り込みを使う。
const CONTROL_INTERRUPT: u16 = 1 << 14;
/// 選んだボタンが、すべて押されたときに割り込む。0なら、どれか1つでよい。
const CONTROL_ALL: u16 = 1 << 15;

#[derive(Default)]
pub struct Keypad {
    /// 押しているボタン。ビットの並びは KEYINPUT と同じで、押すと1。
    pressed: u16,
    control: u16,
}

impl Keypad {
    /// KEYINPUT を読む。押していると0になる。
    pub fn read(&self) -> u16 {
        !self.pressed & MASK
    }

    /// KEYCNT を読む。
    pub fn read_control(&self) -> u16 {
        self.control
    }

    /// ボタンの状態を変え、割り込みを出すときに `true` を返す。
    pub fn set_buttons(&mut self, buttons: Buttons) -> bool {
        self.update(buttons.bits(&ORDER), self.control)
    }

    /// KEYCNT に書き、割り込みを出すときに `true` を返す。
    pub fn write_control(&mut self, value: u16, mask: u16) -> bool {
        let control = self.control & !mask | value & mask;
        let control = control & (MASK | CONTROL_INTERRUPT | CONTROL_ALL);
        self.update(self.pressed, control)
    }

    /// 条件がそろったときに、1回だけ割り込む。
    fn update(&mut self, pressed: u16, control: u16) -> bool {
        let was_met = self.is_met();
        (self.pressed, self.control) = (pressed, control);
        !was_met && self.is_met()
    }

    fn is_met(&self) -> bool {
        let selected = self.control & MASK;
        let is_met = if self.control & CONTROL_ALL != 0 {
            self.pressed & selected == selected
        } else {
            self.pressed & selected != 0
        };
        is_met && self.control & CONTROL_INTERRUPT != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_button_has_its_own_bit() {
        for (bit, button) in [
            Button::East,
            Button::South,
            Button::Select,
            Button::Start,
            Button::Right,
            Button::Left,
            Button::Up,
            Button::Down,
            Button::R1,
            Button::L1,
        ]
        .into_iter()
        .enumerate()
        {
            let mut keypad = Keypad::default();
            keypad.set_buttons(Buttons::from_iter([button]));
            assert_eq!(keypad.read(), 0x3FF & !(1 << bit), "{button:?}");
        }
        // GBA に無いボタン。
        let mut keypad = Keypad::default();
        keypad.set_buttons(Buttons::from_iter([Button::North, Button::L2]));
        assert_eq!(keypad.read(), 0x3FF);
    }

    #[test]
    fn interrupts_when_the_condition_is_met() {
        for (control, expected) in [
            (0x0003, [false, false, false]),
            (0x4003, [true, false, false]),
            (0xC003, [false, true, false]),
        ] {
            let mut keypad = Keypad::default();
            assert!(!keypad.write_control(control, 0xFFFF));
            let (a, b) = (Button::East, Button::South);
            let interrupts = [vec![a], vec![a, b], vec![b, a]]
                .map(|pressed| keypad.set_buttons(Buttons::from_iter(pressed)));
            assert_eq!(interrupts, expected, "{control:04x}");
            assert!(!keypad.set_buttons(Buttons::default()));
        }
    }

    #[test]
    fn selecting_a_held_button_interrupts() {
        let mut keypad = Keypad::default();
        keypad.set_buttons(Buttons::from_iter([Button::East]));
        assert!(!keypad.write_control(0x3C01, 0x00FF));
        assert!(keypad.write_control(0x7C00, 0xFF00));
        assert_eq!(keypad.read_control(), 0x4001);
    }
}
