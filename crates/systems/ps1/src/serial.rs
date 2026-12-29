//! コントローラーとメモリーカードの端子につながる、通信の部品（SIO0）。

use cartbox_core_api::Pad;

use crate::card::Card;
use crate::controller::{Answer, Controller};

/// 端子の数。
pub const PORTS: usize = 2;

const DATA: u32 = 0x040;
const STATUS: u32 = 0x044;
const MODE: u32 = 0x048;
const CONTROL: u32 = 0x04A;
const RATE: u32 = 0x04E;

/// STATUS のビット。
const CAN_WRITE: u32 = 1 << 0;
const HAS_DATA: u32 = 1 << 1;
const IS_IDLE: u32 = 1 << 2;
const IS_ANSWERED: u32 = 1 << 7;
const HAS_INTERRUPT: u32 = 1 << 9;

const MODE_MASK: u16 = 0x13F;

/// CONTROL のビット。
const SEND: u16 = 1 << 0;
const SELECT: u16 = 1 << 1;
/// 端子を選んでいなくても、1バイトだけ受け取る。
const RECEIVE: u16 = 1 << 2;
const CLEAR_INTERRUPT: u16 = 1 << 4;
const RESET: u16 = 1 << 6;
const SEND_INTERRUPT: u16 = 1 << 10;
const RECEIVE_INTERRUPT: u16 = 1 << 11;
const ANSWER_INTERRUPT: u16 = 1 << 12;
const PORT: u16 = 1 << 13;
const CONTROL_MASK: u16 = 0x3F2F;

const BITS: u64 = 8;
const QUEUE: usize = 8;

/// 1バイトを受け取った機器が、続きがあると知らせるまでの時間と、その長さ。
///
/// 本体の BIOS は、100クロックより早い合図を無視し、3386クロックまで待つ。
const ANSWER_DELAY: u64 = 400;
const ANSWER_LENGTH: u64 = 100;

/// 機器からの合図の、次の変わり目。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Signal {
    #[default]
    Off,
    StartsAt(u64),
    EndsAt(u64),
}

#[derive(Default)]
pub struct Serial {
    controllers: [Controller; PORTS],
    /// 1つ目の端子に入れるカード。
    card: Option<Card>,
    mode: u16,
    control: u16,
    rate: u16,
    /// 受け取って、まだ読まれていないもの。
    received: [u8; QUEUE],
    received_count: usize,
    /// 次に送るものと、書いたときに SEND が1だったか。
    waiting: Option<(u8, bool)>,
    /// 送っているものと、送り終わる時刻。
    sending: Option<(u8, u64)>,
    signal: Signal,
    has_interrupt: bool,
    /// CPU にまだ伝えていない割り込みがある。
    has_request: bool,
}

impl Serial {
    pub fn set_pads(&mut self, pads: &[Pad]) {
        for (controller, pad) in self.controllers.iter_mut().zip(pads) {
            controller.set_pad(*pad);
        }
    }

    pub fn card(&self) -> Option<&Card> {
        self.card.as_ref()
    }

    pub fn card_mut(&mut self) -> &mut Option<Card> {
        &mut self.card
    }

    /// 次に何かが変わる時刻。
    pub fn next_time(&self) -> Option<u64> {
        let signal = match self.signal {
            Signal::Off => None,
            Signal::StartsAt(time) | Signal::EndsAt(time) => Some(time),
        };
        let sent = self.sending.map(|(_, time)| time);
        signal.into_iter().chain(sent).min()
    }

    /// 割り込みを、一度だけ受け取る。
    pub fn take_request(&mut self) -> bool {
        std::mem::take(&mut self.has_request)
    }

    /// `now` までに終わったことを、順に反映する。
    pub fn advance(&mut self, now: u64) {
        while let Some(time) = self.next_time().filter(|time| *time <= now) {
            match self.signal {
                Signal::StartsAt(start) if start == time => {
                    self.signal = Signal::EndsAt(time + ANSWER_LENGTH);
                }
                Signal::EndsAt(end) if end == time => self.signal = Signal::Off,
                _ => self.finish_sending(time),
            }
            self.update_interrupt();
        }
    }

    fn is_selected(&self) -> bool {
        self.control & SELECT != 0
    }

    fn port(&self) -> usize {
        usize::from(self.control & PORT != 0)
    }

    fn finish_sending(&mut self, time: u64) {
        let Some((value, _)) = self.sending.take() else {
            return;
        };
        let answer = if self.is_selected() {
            self.exchange(value)
        } else {
            Answer::NONE
        };
        if self.control & (SELECT | RECEIVE) != 0 {
            // いっぱいなら、最後のものを上書きする。
            self.received_count = (self.received_count + 1).min(QUEUE);
            self.received[self.received_count - 1..].fill(answer.value);
            self.control &= !RECEIVE;
        }
        if answer.has_more {
            self.signal = Signal::StartsAt(time + ANSWER_DELAY);
        }
        self.start_sending(time);
    }

    /// 選んでいる端子の機器と、1バイトずつ取りかえる。
    fn exchange(&mut self, value: u8) -> Answer {
        let port = self.port();
        let answer = self.controllers[port].exchange(value);
        match &mut self.card {
            Some(card) if port == 0 => answer.or(card.exchange(value)),
            _ => answer,
        }
    }

    /// 選ぶのをやめると、どの機器も、やり取りを最初からにする。
    fn restart_devices(&mut self) {
        self.controllers.iter_mut().for_each(Controller::restart);
        if let Some(card) = &mut self.card {
            card.restart();
        }
    }

    fn start_sending(&mut self, now: u64) {
        if self.sending.is_some() {
            return;
        }
        // 書いたときに SEND が1なら、そのあと0になっても送る。
        let can_send = self.control & SEND != 0;
        let is_ready = |(_, could_send): &mut (u8, bool)| *could_send || can_send;
        if let Some((value, _)) = self.waiting.take_if(is_ready) {
            let factor = match self.mode & 3 {
                2 => 16,
                3 => 64,
                _ => 1,
            };
            let cycles = ((u64::from(self.rate) * factor) & !1).max(1);
            self.sending = Some((value, now + BITS * cycles));
        }
    }

    /// 条件がそろっていて、まだ出していなければ、割り込みを出す。
    fn update_interrupt(&mut self) {
        let status = self.status_bits();
        let wanted = 1 << (self.control >> 8 & 3);
        let is_met = [
            (SEND_INTERRUPT, status & (CAN_WRITE | IS_IDLE) != 0),
            (RECEIVE_INTERRUPT, self.received_count >= wanted),
            (ANSWER_INTERRUPT, status & IS_ANSWERED != 0),
        ]
        .into_iter()
        .any(|(bit, is_met)| self.control & bit != 0 && is_met);
        if is_met && !self.has_interrupt {
            self.has_interrupt = true;
            self.has_request = true;
        }
    }

    fn status_bits(&self) -> u32 {
        let is_waiting = self.waiting.is_some();
        [
            (CAN_WRITE, !is_waiting),
            (HAS_DATA, self.received_count > 0),
            (IS_IDLE, !is_waiting && self.sending.is_none()),
            (IS_ANSWERED, matches!(self.signal, Signal::EndsAt(_))),
            (HAS_INTERRUPT, self.has_interrupt),
        ]
        .into_iter()
        .map(|(bit, is_set)| if is_set { bit } else { 0 })
        .sum()
    }

    /// 32ビットずつ読む。
    pub fn read(&mut self, address: u32) -> u32 {
        match address {
            DATA => {
                let [first, second, third, fourth, ..] = self.received;
                let value = u32::from_le_bytes([first, second, third, fourth]);
                self.received.copy_within(1.., 0);
                self.received_count = self.received_count.saturating_sub(1);
                value
            }
            STATUS => self.status_bits(),
            MODE => u32::from(self.mode) | u32::from(self.control) << 16,
            _ => u32::from(self.rate) << 16,
        }
    }

    /// 16ビットずつ書く。
    pub fn write(&mut self, address: u32, value: u16, now: u64) {
        match address {
            DATA => {
                self.waiting = Some((value as u8, self.control & SEND != 0));
                self.start_sending(now);
            }
            MODE => self.mode = value & MODE_MASK,
            CONTROL => self.write_control(value, now),
            RATE => self.rate = value,
            _ => {}
        }
        self.update_interrupt();
    }

    fn write_control(&mut self, value: u16, now: u64) {
        if value & RESET != 0 {
            *self = Self {
                controllers: std::mem::take(&mut self.controllers),
                card: self.card.take(),
                ..Self::default()
            };
            self.restart_devices();
            return;
        }
        if value & CLEAR_INTERRUPT != 0 {
            self.has_interrupt = false;
        }
        let changed = self.control ^ value;
        self.control = value & CONTROL_MASK;
        if changed & (SELECT | PORT) != 0 {
            self.restart_devices();
            self.signal = Signal::Off;
        }
        self.start_sending(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_core_api::PadKind;

    /// 普段の設定で、1バイトを送るのにかかるクロック数。
    const BYTE: u64 = 8 * 0x88;

    fn serial(port: u16) -> Serial {
        let mut serial = Serial::default();
        let pad = Pad {
            kind: PadKind::Buttons,
            ..Pad::default()
        };
        serial.set_pads(&[pad]);
        serial.write(MODE, 0x0D, 0);
        serial.write(RATE, 0x88, 0);
        let control = SEND | SELECT | ANSWER_INTERRUPT | (port * PORT);
        serial.write(CONTROL, control, 0);
        serial
    }

    #[test]
    fn a_byte_is_answered_with_a_signal() {
        let mut serial = serial(0);
        serial.write(DATA, 0x01, 0);
        assert_eq!(serial.read(STATUS), CAN_WRITE);
        assert_eq!(serial.next_time(), Some(BYTE));
        serial.advance(BYTE);
        assert_eq!(serial.read(STATUS), CAN_WRITE | IS_IDLE | HAS_DATA);
        assert_eq!(serial.read(DATA) as u8, 0xFF);
        assert!(!serial.take_request());

        serial.advance(BYTE + ANSWER_DELAY);
        let answered = CAN_WRITE | IS_IDLE | IS_ANSWERED | HAS_INTERRUPT;
        assert_eq!(serial.read(STATUS), answered);
        assert!(serial.take_request());
        assert!(!serial.take_request());
        // 合図が続いている間は、消しても、すぐにまた出る。
        let control = serial.control;
        serial.write(CONTROL, control | CLEAR_INTERRUPT, 0);
        assert!(serial.take_request());

        serial.advance(BYTE + ANSWER_DELAY + ANSWER_LENGTH);
        serial.write(CONTROL, control | CLEAR_INTERRUPT, 0);
        assert_eq!(serial.read(STATUS), CAN_WRITE | IS_IDLE);
        assert!(!serial.take_request());
        assert_eq!(serial.next_time(), None);
    }

    #[test]
    fn an_empty_port_does_not_answer() {
        let mut serial = serial(1);
        serial.write(DATA, 0x01, 0);
        serial.advance(10 * BYTE);
        assert_eq!(serial.read(DATA) as u8, 0xFF);
        assert!(!serial.take_request());
    }

    #[test]
    fn the_card_shares_the_first_port() {
        for (port, answers) in [(0, [0xFF, 0x08, 0x5A]), (1, [0xFF; 3])] {
            let mut serial = serial(port);
            *serial.card_mut() = Some(Card::default());
            let mut now = 0;
            for (value, answer) in [0x81, 0x52, 0x00].into_iter().zip(answers) {
                serial.write(DATA, value, now);
                now += BYTE + ANSWER_DELAY + ANSWER_LENGTH;
                serial.advance(now);
                assert_eq!(serial.read(DATA) as u8, answer);
                assert_eq!(serial.take_request(), port == 0);
                let control = serial.control;
                serial.write(CONTROL, control | CLEAR_INTERRUPT, now);
            }
        }
    }

    #[test]
    fn one_byte_can_wait_behind_another() {
        let mut serial = serial(0);
        serial.write(DATA, 0x01, 0);
        serial.write(DATA, 0x42, 0);
        assert_eq!(serial.read(STATUS), 0);
        serial.advance(BYTE);
        assert_eq!(serial.read(STATUS), CAN_WRITE | HAS_DATA);
        serial.advance(2 * BYTE);
        assert_eq!(serial.read(DATA) & 0xFFFF, 0x41FF);
        assert_eq!(serial.read(DATA) as u8, 0x41);
        assert_eq!(serial.read(STATUS) & HAS_DATA, 0);
    }

    #[test]
    fn sending_waits_until_it_is_allowed() {
        let mut serial = Serial::default();
        serial.write(RATE, 0x88, 0);
        serial.write(DATA, 0x01, 0);
        assert_eq!(serial.next_time(), None);
        serial.write(CONTROL, SEND, 50);
        assert_eq!(serial.next_time(), Some(50 + BYTE));
        serial.write(CONTROL, RESET, 60);
        assert_eq!(serial.next_time(), None);
        assert_eq!(serial.read(MODE + 4), 0);
    }

    #[test]
    fn permission_to_send_is_remembered_for_each_byte() {
        for (is_allowed, expected) in [(true, Some(2 * BYTE)), (false, None)] {
            let mut serial = Serial::default();
            serial.write(RATE, 0x88, 0);
            serial.write(CONTROL, SEND, 0);
            serial.write(DATA, 0x01, 0);
            // 前のものを送っている間に、次のものを書く。
            if !is_allowed {
                serial.write(CONTROL, 0, 0);
            }
            serial.write(DATA, 0x42, 0);
            serial.write(CONTROL, 0, 0);
            serial.advance(BYTE);
            assert_eq!(serial.next_time(), expected);
        }
    }
}
