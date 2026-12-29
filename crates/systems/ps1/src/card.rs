//! メモリーカード。1バイト受け取るたびに、1バイト返す。

use cartbox_core_api::{SaveError, SaveInfo};

use crate::controller::Answer;

/// 1枚目の端子に入れたカードのセーブのID。
pub const SAVE_ID: &str = "memcard1";
const SIZE: usize = 128 << 10;
/// 一度に読み書きする大きさ。
const SECTOR_SIZE: usize = 0x80;
const SECTORS: usize = SIZE / SECTOR_SIZE;

/// 何も入っていないカードの、先頭のブロックの並び。
const DIRECTORY: std::ops::Range<usize> = 1..16;
const BROKEN_LIST: std::ops::Range<usize> = 16..36;
/// 書き込みを試すためのセクター。中身は、先頭のセクターと同じ。
const TEST_SECTOR: usize = 63;

/// 最初に送られてくる、カードを呼ぶ番号。
const ADDRESS: u8 = 0x81;
const READ: u8 = b'R';
const WRITE: u8 = b'W';
const GET_ID: u8 = b'S';

/// 状態の値のうち、差し込んでから一度も書かれていない印。
const IS_NEW: u8 = 1 << 3;
/// 命令への返事に、いつも入る値。
const READY: [u8; 2] = [0x5A, 0x5D];
const ACCEPTED: [u8; 2] = [0x5C, 0x5D];
/// カードの大きさを尋ねる命令への、最後の返事。
const ID: [u8; 6] = [ACCEPTED[0], ACCEPTED[1], 0x04, 0x00, 0x00, 0x80];
const GOOD: u8 = 0x47;
const BAD_CHECKSUM: u8 = 0x4E;
const BAD_SECTOR: u8 = 0xFF;

pub struct Card {
    memory: Box<[u8]>,
    /// ゲームが中身を変えた回数。
    revision: u64,
    is_new: bool,
    /// 1回のやり取りで、次に受け取るものの順番。終わったか、ほかの機器が呼ばれていれば `None`。
    position: Option<usize>,
    command: u8,
    sector: usize,
    /// 書き込む中身。確かめる値が合うまで、カードには入れない。
    written: [u8; SECTOR_SIZE],
    checksum: u8,
    /// 1つ前に受け取った値。
    previous: u8,
}

impl Default for Card {
    /// 何も入っていない、すぐに使えるカード。
    fn default() -> Self {
        let mut memory = vec![0; SIZE];
        let mut write = |sector: usize, start: &[u8]| {
            let target = &mut memory[sector * SECTOR_SIZE..][..SECTOR_SIZE];
            target[..start.len()].copy_from_slice(start);
            target[SECTOR_SIZE - 1] = checksum(start);
        };
        for sector in [0, TEST_SECTOR] {
            write(sector, b"MC");
        }
        for sector in DIRECTORY {
            write(sector, &[0xA0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF]);
        }
        for sector in BROKEN_LIST {
            write(sector, &[0xFF; 4]);
        }
        Self {
            memory: memory.into(),
            revision: 0,
            is_new: true,
            position: Some(0),
            command: 0,
            sector: 0,
            written: [0; SECTOR_SIZE],
            checksum: 0,
            previous: 0,
        }
    }
}

fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |sum, byte| sum ^ byte)
}

impl Card {
    pub fn save_info(&self) -> SaveInfo {
        SaveInfo {
            id: SAVE_ID,
            size: SIZE,
            revision: self.revision,
        }
    }

    pub fn save(&self, id: &str) -> Option<&[u8]> {
        (id == SAVE_ID).then_some(&self.memory)
    }

    /// カードの中身を、そのまま並べた形だけを受け付ける。
    pub fn load_save(&mut self, id: &str, data: &[u8]) -> Result<(), SaveError> {
        self.save(id).ok_or(SaveError::UnknownId)?;
        if data.len() != SIZE {
            return Err(SaveError::WrongSize {
                expected: SIZE,
                actual: data.len(),
            });
        }
        self.memory.copy_from_slice(data);
        Ok(())
    }

    /// 電源を入れ直したところ。中身は残る。
    pub fn restarted(self) -> Self {
        Self {
            is_new: true,
            position: Some(0),
            ..self
        }
    }

    /// やり取りを、最初からにする。
    pub fn restart(&mut self) {
        self.position = Some(0);
    }

    pub fn exchange(&mut self, value: u8) -> Answer {
        let Some(position) = self.position else {
            return Answer::NONE;
        };
        let answer = match position {
            0 if value == ADDRESS => Answer::more(0xFF),
            0 => Answer::NONE,
            1 => {
                self.command = value;
                Answer {
                    value: if self.is_new { IS_NEW } else { 0 },
                    has_more: matches!(value, READ | WRITE | GET_ID),
                }
            }
            2 | 3 => Answer::more(READY[position - 2]),
            _ => self.reply(position - 4, value),
        };
        self.position = answer.has_more.then_some(position + 1);
        self.previous = value;
        answer
    }

    /// 命令ごとの続き。`step` は、どの命令でも同じ部分の次から数える。
    fn reply(&mut self, step: usize, value: u8) -> Answer {
        match (self.command, step) {
            (GET_ID, _) => Answer {
                value: ID[step],
                has_more: step + 1 < ID.len(),
            },
            (_, 0) => {
                self.sector = usize::from(value) << 8;
                Answer::more(0)
            }
            (_, 1) => {
                self.sector |= usize::from(value);
                self.checksum = self.previous ^ value;
                Answer::more(self.previous)
            }
            (READ, _) => self.reply_to_read(step - 2),
            _ => self.reply_to_write(step - 2, value),
        }
    }

    fn reply_to_read(&mut self, step: usize) -> Answer {
        const DATA_END: usize = 4 + SECTOR_SIZE;
        let is_valid = self.sector < SECTORS;
        match step {
            0 | 1 => Answer::more(ACCEPTED[step]),
            2 if is_valid => Answer::more((self.sector >> 8) as u8),
            3 if is_valid => Answer::more(self.sector as u8),
            2 => Answer::more(0xFF),
            3 => Answer::last(0xFF),
            4..DATA_END => {
                let byte = self.memory[self.sector * SECTOR_SIZE + step - 4];
                self.checksum ^= byte;
                Answer::more(byte)
            }
            DATA_END => Answer::more(self.checksum),
            _ => Answer::last(GOOD),
        }
    }

    fn reply_to_write(&mut self, step: usize, value: u8) -> Answer {
        const ACCEPTED_START: usize = SECTOR_SIZE + 1;
        const ACCEPTED_END: usize = ACCEPTED_START + ACCEPTED.len();
        match step {
            ..ACCEPTED_START => {
                if step < SECTOR_SIZE {
                    self.written[step] = value;
                }
                // 最後に届くのは、確かめる値。合っていれば0になる。
                self.checksum ^= value;
                Answer::more(self.previous)
            }
            ACCEPTED_START..ACCEPTED_END => Answer::more(ACCEPTED[step - ACCEPTED_START]),
            _ if self.sector >= SECTORS => Answer::last(BAD_SECTOR),
            _ if self.checksum != 0 => Answer::last(BAD_CHECKSUM),
            _ => {
                self.write_sector();
                Answer::last(GOOD)
            }
        }
    }

    fn write_sector(&mut self) {
        self.is_new = false;
        let target = &mut self.memory[self.sector * SECTOR_SIZE..][..SECTOR_SIZE];
        // カードを確かめるためだけの書き込みでは、中身が変わらない。
        if *target != self.written {
            target.copy_from_slice(&self.written);
            self.revision += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1回のやり取りをして、呼ばれた番号の分を除いた返事を返す。
    fn talk(card: &mut Card, command: &[u8]) -> Vec<u8> {
        card.restart();
        assert!(card.exchange(ADDRESS).has_more);
        let mut reply = Vec::new();
        for value in command.iter().copied().chain(std::iter::repeat(0)) {
            let answer = card.exchange(value);
            reply.push(answer.value);
            if !answer.has_more {
                break;
            }
        }
        assert_eq!(card.exchange(0), Answer::NONE);
        reply
    }

    fn write(card: &mut Card, sector: u16, data: &[u8; SECTOR_SIZE], sum: u8) -> Vec<u8> {
        let [high, low] = sector.to_be_bytes();
        let start = [WRITE, 0, 0, high, low];
        talk(card, &[&start[..], data, &[sum]].concat())
    }

    #[test]
    fn a_new_card_is_formatted() {
        let card = Card::default();
        assert_eq!(card.memory.len(), SIZE);
        let sector = |number: usize| &card.memory[number * SECTOR_SIZE..][..SECTOR_SIZE];
        assert_eq!((&sector(0)[..3], sector(0)[127]), (&b"MC\0"[..], 0x0E));
        assert_eq!(sector(63), sector(0));
        for number in 1..16 {
            assert_eq!(
                sector(number)[..10],
                [0xA0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF]
            );
            assert_eq!(sector(number)[127], 0xA0);
        }
        for number in 16..36 {
            assert_eq!(sector(number)[..5], [0xFF, 0xFF, 0xFF, 0xFF, 0]);
            assert_eq!(sector(number)[127], 0);
        }
    }

    #[test]
    fn a_sector_is_written_and_read_back() {
        let mut card = Card::default();
        let mut data = [0; SECTOR_SIZE];
        (0..).zip(&mut data).for_each(|(value, byte)| *byte = value);
        let sum = checksum(&data) ^ 0x01 ^ 0x23;
        let reply = write(&mut card, 0x123, &data, sum);
        // 状態と、決まった値。番地と中身には、1つ前に送ったものが返る。
        assert_eq!(reply[..6], [0x08, 0x5A, 0x5D, 0x00, 0x01, 0x23]);
        assert_eq!(reply[6..133], data[..127]);
        assert_eq!(reply[133..], [127, 0x5C, 0x5D, 0x47]);
        assert_eq!(card.memory[0x123 * SECTOR_SIZE..][..SECTOR_SIZE], data);
        assert_eq!(card.save_info().revision, 1);

        let reply = talk(&mut card, &[READ, 0, 0, 0x01, 0x23]);
        // 一度書くと、差し込んだばかりの印が消える。
        assert_eq!(
            reply[..9],
            [0x00, 0x5A, 0x5D, 0x00, 0x01, 0x5C, 0x5D, 0x01, 0x23]
        );
        assert_eq!(reply[9..137], data);
        assert_eq!(reply[137..], [sum, 0x47]);
    }

    #[test]
    fn writing_the_same_data_is_not_a_change() {
        let mut card = Card::default();
        let mut data = [0; SECTOR_SIZE];
        data[..2].copy_from_slice(b"MC");
        data[127] = 0x0E;
        // 中身を確かめる値は0になる。
        write(&mut card, 0x3F, &data, 0x3F);
        assert_eq!(card.save_info().revision, 0);
        assert_eq!(talk(&mut card, &[READ])[0], 0);
        assert_eq!(talk(&mut card.restarted(), &[READ])[0], IS_NEW);
    }

    #[test]
    fn broken_requests_change_nothing() {
        let mut card = Card::default();
        let before = card.memory.to_vec();
        assert_eq!(write(&mut card, 2, &[1; 128], 0x55).last(), Some(&0x4E));
        assert_eq!(write(&mut card, 0x400, &[1; 128], 4).last(), Some(&0xFF));
        assert_eq!(card.memory[..], before);
        assert_eq!(card.save_info().revision, 0);
        // 無いセクターを読むと、番地の代わりに FFFFh を返して終わる。
        let reply = talk(&mut card, &[READ, 0, 0, 0x04, 0x00]);
        assert_eq!(reply[5..], [0x5C, 0x5D, 0xFF, 0xFF]);
        assert_eq!(talk(&mut card, b"X"), [IS_NEW]);
    }

    #[test]
    fn the_size_is_reported() {
        let reply = talk(&mut Card::default(), &[GET_ID]);
        assert_eq!(
            reply,
            [0x08, 0x5A, 0x5D, 0x5C, 0x5D, 0x04, 0x00, 0x00, 0x80]
        );
    }

    #[test]
    fn controllers_are_ignored() {
        let mut card = Card::default();
        assert_eq!(card.exchange(0x01), Answer::NONE);
        assert_eq!(card.exchange(ADDRESS), Answer::NONE);
    }

    #[test]
    fn only_a_whole_card_is_loaded() {
        let mut card = Card::default();
        let data: Vec<u8> = (0..SIZE).map(|index| index as u8).collect();
        assert!(matches!(
            card.load_save(SAVE_ID, &data[1..]),
            Err(SaveError::WrongSize { expected: SIZE, .. })
        ));
        assert!(matches!(
            card.load_save("cartridge", &data),
            Err(SaveError::UnknownId)
        ));
        card.load_save(SAVE_ID, &data).unwrap();
        assert_eq!(card.save(SAVE_ID), Some(&data[..]));
        assert_eq!(card.save_info().revision, 0);
    }
}
