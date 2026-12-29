//! 端子につながるコントローラー。1バイト受け取るたびに、1バイト返す。

use cartbox_core_api::{Button, Buttons, Pad, PadKind, Stick};

/// ボタンの値のビット0から順に並ぶ。押していると0になる。
const ORDER: [Button; 16] = [
    Button::Select,
    Button::L3,
    Button::R3,
    Button::Start,
    Button::Up,
    Button::Right,
    Button::Down,
    Button::Left,
    Button::L2,
    Button::R2,
    Button::L1,
    Button::R1,
    Button::North,
    Button::East,
    Button::South,
    Button::West,
];

/// 最初に送られてくる、コントローラーを呼ぶ番号。
const ADDRESS: u8 = 0x01;

/// 種類の番号。下の4ビットは、返す値の数（16ビット単位）。
const ID_BUTTONS: u8 = 0x41;
const ID_STICKS: u8 = 0x73;
const ID_SETTING: u8 = 0xF3;
/// 種類の番号の次に、いつも返す値。
const READY: u8 = 0x5A;

const READ: u8 = 0x42;
const SET_MODE: u8 = 0x43;
const SET_STICKS: u8 = 0x44;
const READ_STATE: u8 = 0x45;
const READ_MOTOR: u8 = 0x46;
const READ_GROUP: u8 = 0x47;
const READ_UNKNOWN: u8 = 0x48;
const READ_LIMIT: u8 = 0x4C;
const SET_MOTORS: u8 = 0x4D;
/// 設定のときだけ使える命令。
const SETTINGS: std::ops::RangeInclusive<u8> = 0x40..=0x4F;

/// 返事の長さ。呼ばれた番号の分も含む。
const SHORT: usize = 5;
const LONG: usize = 9;

/// 命令に付いてくる値の、最初の位置。
const PARAMETER: usize = 3;

/// 1回のやり取りの、どこまで進んだか。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Progress {
    #[default]
    Start,
    Command,
    /// 次に返す位置。
    Reply(usize),
    /// 終わったか、ほかの機器が呼ばれている。
    Done,
}

/// 1バイトへの返事。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer {
    pub value: u8,
    /// まだ続きがあると、知らせるか。
    pub has_more: bool,
}

impl Answer {
    /// 何もつながっていないときと同じ。
    pub const NONE: Self = Self {
        value: 0xFF,
        has_more: false,
    };

    pub fn more(value: u8) -> Self {
        Self {
            value,
            has_more: true,
        }
    }

    pub fn last(value: u8) -> Self {
        Self {
            value,
            has_more: false,
        }
    }

    /// 同じ端子につながる2つの機器の返事を合わせる。黙っているほうは、線に触らない。
    pub fn or(self, other: Self) -> Self {
        Self {
            value: self.value & other.value,
            has_more: self.has_more || other.has_more,
        }
    }
}

pub struct Controller {
    pad: Pad,
    /// スティックの値も返すか。
    has_sticks: bool,
    is_setting: bool,
    /// どの値で、どのモーターを動かすか。設定を読み返すためだけに持つ。
    motors: [u8; 6],
    progress: Progress,
    command: u8,
    reply: [u8; LONG],
    length: usize,
}

impl Default for Controller {
    fn default() -> Self {
        Self {
            pad: Pad::default(),
            has_sticks: false,
            is_setting: false,
            motors: [0xFF; 6],
            progress: Progress::default(),
            command: 0,
            reply: [0; LONG],
            length: 0,
        }
    }
}

impl Controller {
    pub fn set_pad(&mut self, pad: Pad) {
        if pad.kind != self.pad.kind {
            *self = Self::default();
        }
        self.pad = pad;
    }

    /// やり取りを、最初からにする。
    pub fn restart(&mut self) {
        self.progress = Progress::Start;
    }

    pub fn exchange(&mut self, value: u8) -> Answer {
        if self.pad.kind == PadKind::Disconnected {
            return Answer::NONE;
        }
        match self.progress {
            Progress::Start if value == ADDRESS => {
                self.progress = Progress::Command;
                Answer::more(0xFF)
            }
            Progress::Command if self.accepts(value) => {
                self.start(value);
                self.progress = Progress::Reply(2);
                Answer::more(self.reply[1])
            }
            Progress::Reply(position) => {
                let answer = Answer {
                    value: self.reply[position],
                    has_more: position + 1 < self.length,
                };
                self.progress = if answer.has_more {
                    Progress::Reply(position + 1)
                } else {
                    Progress::Done
                };
                self.receive(position, value);
                answer
            }
            _ => {
                self.progress = Progress::Done;
                Answer::NONE
            }
        }
    }

    fn accepts(&self, command: u8) -> bool {
        match command {
            READ => true,
            SET_MODE => self.pad.kind == PadKind::Sticks,
            _ => self.is_setting && SETTINGS.contains(&command),
        }
    }

    /// 命令への返事を用意する。
    fn start(&mut self, command: u8) {
        self.command = command;
        self.reply = [0; LONG];
        self.reply[2] = READY;
        let (id, length) = match (self.is_setting, self.has_sticks) {
            (true, _) => (ID_SETTING, LONG),
            (_, true) => (ID_STICKS, LONG),
            _ => (ID_BUTTONS, SHORT),
        };
        self.reply[1] = id;
        self.length = length;
        match command {
            READ => self.reply_with_input(),
            SET_MODE if !self.is_setting => self.reply_with_input(),
            READ_STATE => {
                self.reply[PARAMETER..].copy_from_slice(&[1, 2, self.has_sticks.into(), 2, 1, 0]);
            }
            READ_GROUP => self.reply[PARAMETER..].copy_from_slice(&[0, 0, 2, 0, 1, 0]),
            SET_MOTORS => self.reply[PARAMETER..].copy_from_slice(&self.motors),
            _ => {}
        }
    }

    fn reply_with_input(&mut self) {
        // スティックの値を返さない間は、左のスティックを十字キーの代わりにする。
        let is_long = self.length == LONG;
        let buttons = if is_long {
            self.pad.buttons
        } else {
            self.pad
                .buttons_with_stick()
                .without(Buttons::from_iter([Button::L3, Button::R3]))
        };
        let bits = !buttons.bits(&ORDER);
        self.reply[PARAMETER..SHORT].copy_from_slice(&bits.to_le_bytes());
        if is_long {
            let Pad { left, right, .. } = self.pad;
            let tilts = [right, left].map(|Stick { x, y }| [x, y]);
            for (reply, tilt) in self.reply[SHORT..].iter_mut().zip(tilts.as_flattened()) {
                // 真ん中が 80h で、左と上の端が0。
                *reply = (tilt >> 8) as u8 ^ 0x80;
            }
        }
    }

    /// 命令に付いてきた値を受け取る。
    fn receive(&mut self, position: usize, value: u8) {
        let Some(index) = position.checked_sub(PARAMETER) else {
            return;
        };
        match (self.command, index) {
            (SET_MODE, 0) => self.is_setting = value == 1,
            (SET_STICKS, 0) if value <= 1 => self.has_sticks = value == 1,
            (READ_MOTOR, 0) => {
                let last = match value {
                    0 => [1, 2, 0, 10],
                    1 => [1, 1, 1, 20],
                    _ => [0; 4],
                };
                self.reply[SHORT..].copy_from_slice(&last);
            }
            (READ_UNKNOWN, 0) => self.reply[7] = u8::from(value <= 1),
            (READ_LIMIT, 0) => {
                self.reply[6] = match value {
                    0 => 4,
                    1 => 7,
                    _ => 0,
                };
            }
            (SET_MOTORS, _) => self.motors[index] = value,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn controller(kind: PadKind) -> Controller {
        let mut controller = Controller::default();
        controller.set_pad(Pad {
            kind,
            buttons: Buttons::from_iter([Button::Start, Button::South]),
            left: Stick {
                x: i16::MIN,
                y: 0x1234,
            },
            right: Stick { x: i16::MAX, y: 0 },
        });
        controller
    }

    /// 1回のやり取りをして、呼ばれた番号の分を除いた返事を返す。
    fn talk(controller: &mut Controller, command: &[u8]) -> Vec<u8> {
        controller.restart();
        assert!(controller.exchange(ADDRESS).has_more);
        let mut reply = Vec::new();
        for value in command.iter().copied().chain(std::iter::repeat(0)) {
            let answer = controller.exchange(value);
            reply.push(answer.value);
            if !answer.has_more {
                break;
            }
        }
        assert_eq!(controller.exchange(0), Answer::NONE);
        reply
    }

    #[test]
    fn buttons_are_zero_while_pressed() {
        let reply = talk(&mut controller(PadKind::Buttons), &[READ]);
        // START と、左のスティックの分の「左」。
        assert_eq!(reply, [0x41, 0x5A, !0x88, !0x40]);
    }

    #[test]
    fn sticks_are_reported_after_the_game_asks() {
        let mut controller = controller(PadKind::Sticks);
        assert_eq!(talk(&mut controller, &[READ])[0], 0x41);
        talk(&mut controller, &[SET_MODE, 0, 1]);
        // 設定の間は、いつもスティックの値が付く。
        let input = [!0x08, !0x40, 0xFF, 0x80, 0x00, 0x92];
        assert_eq!(talk(&mut controller, &[READ])[..2], [0xF3, 0x5A]);
        assert_eq!(talk(&mut controller, &[READ])[2..], input);
        assert_eq!(talk(&mut controller, &[READ_STATE])[2..5], [1, 2, 0]);
        talk(&mut controller, &[SET_STICKS, 0, 1, 3]);
        assert_eq!(talk(&mut controller, &[READ_STATE])[2..5], [1, 2, 1]);
        assert_eq!(talk(&mut controller, &[SET_MODE, 0, 0])[2..], [0; 6]);
        let reply = talk(&mut controller, &[READ]);
        assert_eq!(reply[..2], [0x73, 0x5A]);
        assert_eq!(reply[2..], input);
    }

    #[test]
    fn settings_are_read_back() {
        let mut controller = controller(PadKind::Sticks);
        talk(&mut controller, &[SET_MODE, 0, 1]);
        for (command, expected) in [
            (&[READ_MOTOR, 0, 0][..], [0, 0, 1, 2, 0, 10]),
            (&[READ_MOTOR, 0, 1], [0, 0, 1, 1, 1, 20]),
            (&[READ_GROUP], [0, 0, 2, 0, 1, 0]),
            (&[READ_LIMIT, 0, 1], [0, 0, 0, 7, 0, 0]),
            (&[READ_UNKNOWN, 0, 1], [0, 0, 0, 0, 1, 0]),
            (&[SET_MOTORS, 0, 0, 1, 0xFF, 0xFF, 0xFF, 0xFF], [0xFF; 6]),
            (&[SET_MOTORS], [0, 1, 0xFF, 0xFF, 0xFF, 0xFF]),
        ] {
            assert_eq!(
                talk(&mut controller, command)[2..],
                expected,
                "{command:X?}"
            );
        }
    }

    #[test]
    fn other_devices_are_ignored() {
        let mut pad = controller(PadKind::Buttons);
        // メモリーカードを呼んでいる。
        assert_eq!(pad.exchange(0x81), Answer::NONE);
        assert_eq!(pad.exchange(ADDRESS), Answer::NONE);
        // 設定の命令は、スティックの無いものには通じない。
        pad.restart();
        pad.exchange(ADDRESS);
        assert_eq!(pad.exchange(SET_MODE), Answer::NONE);
        assert_eq!(
            controller(PadKind::Disconnected).exchange(ADDRESS),
            Answer::NONE
        );
    }
}
