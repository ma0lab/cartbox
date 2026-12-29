//! CPU から見える窓口。命令の材料と答え、セクターの中身の受け渡し、割り込み。

use cartbox_core_api::DATA_SIZE;

/// 材料と答えの、入る数。
const QUEUE: usize = 16;

/// 状態のビット。
pub const IS_STREAMING: u8 = 1 << 2;
const PARAMETERS_EMPTY: u8 = 1 << 3;
const PARAMETERS_WRITABLE: u8 = 1 << 4;
const HAS_ANSWER: u8 = 1 << 5;
const HAS_DATA: u8 = 1 << 6;
const IS_BUSY: u8 = 1 << 7;

/// 割り込みの種類が入る部分。
const KIND: u8 = 0x07;
/// 割り込みのうち、音を直接送る機能の分も含めた、使われている部分。
const INTERRUPTS: u8 = 0x1F;

/// 書かれたあとに、ドライブの側ですること。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// 命令が届いた。
    Command(u8),
    /// 割り込みが確かめられた。次の答えを出せる。
    Acknowledged,
    /// 最後に知らせたセクターを、読めるようにする。
    Data,
    /// 音量の1つが書かれた。左から左、左から右、右から右、右から左の順。
    Volume(usize),
    /// 書いた音量を使う。
    ApplyVolumes,
}

#[derive(Default)]
pub struct Port {
    bank: u8,
    parameters: Vec<u8>,
    answer: [u8; QUEUE],
    answer_length: usize,
    answer_next: usize,
    /// 出ている割り込みの種類と、CPU に伝えるもの。
    interrupt: u8,
    enabled: u8,
    /// セクターの中身と、次に読むところ。
    data: Vec<u8>,
    data_next: usize,
}

impl Port {
    pub fn has_interrupt(&self) -> bool {
        self.interrupt != 0
    }

    /// CPU への合図。
    pub fn is_signaled(&self) -> bool {
        self.interrupt & self.enabled & INTERRUPTS != 0
    }

    /// `kind` の割り込みを出して、答えを読めるようにする。
    pub fn send(&mut self, kind: u8, answer: &[u8]) {
        self.interrupt = kind;
        self.answer = [0; QUEUE];
        self.answer[..answer.len()].copy_from_slice(answer);
        self.answer_length = answer.len();
        self.answer_next = 0;
    }

    pub fn take_parameters(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.parameters)
    }

    /// 読めるようにする中身を入れる。
    pub fn set_data(&mut self, data: &[u8]) {
        self.data.clear();
        self.data.extend_from_slice(data);
        self.data_next = 0;
    }

    pub fn has_data(&self) -> bool {
        self.data_next < self.data.len()
    }

    /// 中身を1バイト読む。終わりまで読んだら、終わり近くの同じ値が続く。
    pub fn read_data(&mut self) -> u8 {
        if let Some(value) = self.data.get(self.data_next) {
            self.data_next += 1;
            return *value;
        }
        let back = if self.data.len() == DATA_SIZE { 8 } else { 4 };
        let last = self.data.len().checked_sub(back);
        last.map_or(0, |index| self.data[index])
    }

    fn read_answer(&mut self) -> u8 {
        let value = self.answer[self.answer_next];
        self.answer_next = (self.answer_next + 1) % QUEUE;
        self.answer_length = self.answer_length.saturating_sub(1);
        value
    }

    pub fn read(&mut self, register: u32, is_busy: bool) -> u8 {
        let bit = |value: bool, bit: u8| if value { bit } else { 0 };
        match register {
            0 => {
                self.bank
                    | bit(self.parameters.is_empty(), PARAMETERS_EMPTY)
                    | bit(self.parameters.len() < QUEUE, PARAMETERS_WRITABLE)
                    | bit(self.answer_length != 0, HAS_ANSWER)
                    | bit(self.has_data(), HAS_DATA)
                    | bit(is_busy, IS_BUSY)
            }
            1 => self.read_answer(),
            2 => self.read_data(),
            _ if self.bank & 1 == 0 => self.enabled | !INTERRUPTS,
            _ => self.interrupt | !INTERRUPTS,
        }
    }

    pub fn write(&mut self, register: u32, value: u8) -> Option<Request> {
        match (register, self.bank) {
            (0, _) => self.bank = value & 3,
            (1, 0) => return Some(Request::Command(value)),
            (2, 0) if self.parameters.len() < QUEUE => self.parameters.push(value),
            (3, 0) if value & 1 << 7 == 0 => self.data.clear(),
            // 読んでいる途中のものは、最初に戻さない。
            (3, 0) if !self.has_data() => return Some(Request::Data),
            (2, 1) => self.enabled = value & INTERRUPTS,
            (3, 1) => {
                if value & 1 << 6 != 0 {
                    self.parameters.clear();
                }
                let had_interrupt = self.has_interrupt();
                self.interrupt &= !(value & KIND);
                // 答えは、次の答えが来るまで読める。
                if had_interrupt && !self.has_interrupt() {
                    return Some(Request::Acknowledged);
                }
            }
            (2, 2) => return Some(Request::Volume(0)),
            (3, 2) => return Some(Request::Volume(1)),
            (1, 3) => return Some(Request::Volume(2)),
            (2, 3) => return Some(Request::Volume(3)),
            (3, 3) => return Some(Request::ApplyVolumes),
            // 残りは、メモリの圧縮された音を鳴らす機能。使うゲームは知られていない。
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_repeat_after_the_end() {
        let mut port = Port::default();
        port.send(3, &[1, 2, 3]);
        assert_ne!(port.read(0, false) & HAS_ANSWER, 0);
        let mut expected = [0; QUEUE];
        expected[..3].copy_from_slice(&[1, 2, 3]);
        for _ in 0..2 {
            let answer: [u8; QUEUE] = std::array::from_fn(|_| port.read(1, false));
            assert_eq!(answer, expected);
            assert_eq!(port.read(0, false) & HAS_ANSWER, 0);
        }
    }

    #[test]
    fn interrupts_are_cleared_by_writing_one() {
        let mut port = Port::default();
        port.send(3, &[]);
        assert!(!port.is_signaled());
        port.write(0, 1);
        port.write(2, 0xFF);
        assert!(port.is_signaled());
        assert_eq!(port.read(3, false), 0xE3);
        assert_eq!(port.write(3, 1), None);
        assert_eq!(port.read(3, false), 0xE2);
        assert_eq!(port.write(3, 0x1F), Some(Request::Acknowledged));
        assert_eq!(port.write(3, 0x1F), None);
        port.write(0, 0);
        assert_eq!(port.read(3, false), 0xFF);
    }

    #[test]
    fn data_is_padded_with_a_byte_near_the_end() {
        let mut port = Port::default();
        let data: Vec<u8> = (0..DATA_SIZE).map(|index| (index / 8) as u8).collect();
        assert_eq!(port.write(3, 0x80), Some(Request::Data));
        port.set_data(&data);
        assert_eq!(port.read_data(), 0);
        // 読んでいる途中で頼まれても、最初に戻らない。
        assert_eq!(port.write(3, 0x80), None);
        (1..DATA_SIZE).for_each(|_| _ = port.read_data());
        assert_eq!(port.read(0, false) & HAS_DATA, 0);
        assert_eq!(port.read_data(), 0xFF);
        port.set_data(&data);
        assert_eq!(port.write(3, 0), None);
        assert_eq!(port.read(0, true) & (HAS_DATA | IS_BUSY), IS_BUSY);
    }
}
