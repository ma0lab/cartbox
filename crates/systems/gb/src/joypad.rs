use cartbox_core_api::{Button, Buttons};

use crate::Model;

/// 十字キー。FF00 のビット0から順に並ぶ。
const DIRECTIONS: [Button; 4] = [Button::Right, Button::Left, Button::Up, Button::Down];
/// A・B・SELECT・START。共通のコントローラーでは、右が A、下が B になる。
const ACTIONS: [Button; 4] = [Button::East, Button::South, Button::Select, Button::Start];

const SELECT_DIRECTIONS: u8 = 1 << 4;
const SELECT_ACTIONS: u8 = 1 << 5;

/// ボタン。選んだ組の状態が、FF00 の下位4ビットに出る。押されていると0になる。
pub struct Joypad {
    /// FF00 のビット4〜5。0の組が選ばれている。
    select: u8,
    buttons: Buttons,
}

impl Joypad {
    pub fn after_boot(model: Model) -> Self {
        Self {
            select: match model {
                Model::Original => 0,
                Model::Color => SELECT_DIRECTIONS | SELECT_ACTIONS,
            },
            buttons: Buttons::default(),
        }
    }

    /// ボタンの状態を変え、割り込みを出すときに `true` を返す。
    pub fn set_buttons(&mut self, buttons: Buttons) -> bool {
        self.update(self.select, buttons)
    }

    /// FF00 に書き、割り込みを出すときに `true` を返す。
    pub fn write(&mut self, value: u8) -> bool {
        self.update(value & (SELECT_DIRECTIONS | SELECT_ACTIONS), self.buttons)
    }

    pub fn read(&self) -> u8 {
        0xC0 | self.select | self.lines()
    }

    /// 選んだ組のボタンが、どれか押されているか。
    pub fn is_pressed(&self) -> bool {
        self.lines() != 0x0F
    }

    fn update(&mut self, select: u8, buttons: Buttons) -> bool {
        let was_pressed = self.is_pressed();
        self.select = select;
        self.buttons = buttons;
        // 4本の線はまとめて見られるので、押したまま2つ目を押しても割り込まない。
        !was_pressed && self.is_pressed()
    }

    fn lines(&self) -> u8 {
        let mut lines = 0x0F;
        for (bit, group) in [(SELECT_DIRECTIONS, DIRECTIONS), (SELECT_ACTIONS, ACTIONS)] {
            if self.select & bit != 0 {
                continue;
            }
            lines &= !(self.buttons.bits(&group) as u8);
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_button_has_its_own_bit() {
        let mut joypad = Joypad::after_boot(Model::Original);
        for (select, group) in [
            (
                SELECT_ACTIONS,
                [Button::Right, Button::Left, Button::Up, Button::Down],
            ),
            (
                SELECT_DIRECTIONS,
                [Button::East, Button::South, Button::Select, Button::Start],
            ),
        ] {
            joypad.write(select);
            for (bit, button) in group.into_iter().enumerate() {
                joypad.set_buttons(Buttons::from_iter([button]));
                assert_eq!(joypad.read(), 0xCF & !(1 << bit) | select, "{button:?}");
            }
        }
    }

    #[test]
    fn unselected_buttons_are_hidden() {
        let mut joypad = Joypad::after_boot(Model::Original);
        joypad.set_buttons(Buttons::from_iter([Button::Right, Button::Start]));
        joypad.write(0xFF);
        assert_eq!((joypad.read(), joypad.is_pressed()), (0xFF, false));
        // 両方を選ぶと、どちらかが押されていれば0になる。
        joypad.write(0x00);
        assert_eq!((joypad.read(), joypad.is_pressed()), (0xC6, true));
    }

    #[test]
    fn interrupts_only_on_the_first_press() {
        let mut joypad = Joypad::after_boot(Model::Original);
        joypad.write(SELECT_DIRECTIONS);
        assert!(
            !joypad.set_buttons(Buttons::from_iter([Button::Up])),
            "選んでいない組"
        );
        assert!(joypad.set_buttons(Buttons::from_iter([Button::Up, Button::East])));
        assert!(
            !joypad.set_buttons(Buttons::from_iter([Button::Up, Button::East])),
            "押したまま"
        );
        assert!(
            !joypad.set_buttons(Buttons::from_iter([
                Button::Up,
                Button::East,
                Button::South
            ])),
            "2つ目"
        );
        assert!(
            !joypad.set_buttons(Buttons::from_iter([Button::Up])),
            "離したとき"
        );
        // 押したまま組を選んでも、割り込む。
        assert!(joypad.write(SELECT_ACTIONS));
    }
}
