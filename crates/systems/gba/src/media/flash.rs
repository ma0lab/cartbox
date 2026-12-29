//! フラッシュメモリ。決まった順に書き込むと、命令になる。
//!
//! 実物では、消去と書き込みに時間がかかる。ここでは、すぐに終わる。

const BANK_SIZE: usize = 0x1_0000;
const SECTOR_SIZE: usize = 0x1000;

/// 命令の前に書く、番地と値。
const UNLOCK: [(usize, u8); 2] = [(0x5555, 0xAA), (0x2AAA, 0x55)];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// 命令の前に書く値が、いくつ済んだか。
    Unlocking(usize),
    /// 次の書き込みを、メモリに書く。
    Program,
    /// 次の書き込みで、バンクを選ぶ。
    SelectBank,
}

pub struct Flash {
    banks: usize,
    bank: usize,
    state: State,
    /// 次の命令で消す。
    is_erasing: bool,
    /// メモリの代わりに、部品の種類の番号が読める。
    shows_id: bool,
}

impl Flash {
    /// 64KB のバンクが `banks` 個ある部品。
    pub fn new(banks: usize) -> Self {
        Self {
            banks,
            bank: 0,
            state: State::Unlocking(0),
            is_erasing: false,
            shows_id: false,
        }
    }

    pub fn banks(&self) -> usize {
        self.banks
    }

    pub fn size(&self) -> usize {
        self.banks * BANK_SIZE
    }

    /// メーカーと部品の番号。どちらも、ゲームが対応している部品の1つ。
    fn id(&self) -> [u8; 2] {
        if self.banks == 1 {
            [0x32, 0x1B] // Panasonic の 64KB
        } else {
            [0xC2, 0x09] // Macronix の 128KB
        }
    }

    pub fn read(&self, memory: &[u8], address: u32) -> u8 {
        let offset = address as usize % BANK_SIZE;
        match self.id().get(offset) {
            Some(id) if self.shows_id => *id,
            _ => memory[self.bank * BANK_SIZE + offset],
        }
    }

    /// 書き込む。メモリの中身が変わったときに `true` を返す。
    pub fn write(&mut self, memory: &mut [u8], address: u32, value: u8) -> bool {
        let offset = address as usize % BANK_SIZE;
        let state = std::mem::replace(&mut self.state, State::Unlocking(0));
        match state {
            State::Unlocking(done) if done < UNLOCK.len() => {
                if (offset, value) == UNLOCK[done] {
                    self.state = State::Unlocking(done + 1);
                } else if value == 0xF0 {
                    self.cancel();
                }
                false
            }
            State::Unlocking(_) => self.run(memory, offset, value),
            State::Program => {
                let cell = &mut memory[self.bank * BANK_SIZE + offset];
                // 1を0にすることしかできない。1に戻すには、消去する。
                let value = *cell & value;
                std::mem::replace(cell, value) != value
            }
            State::SelectBank => {
                if offset == 0 {
                    self.bank = usize::from(value) % self.banks;
                }
                false
            }
        }
    }

    fn run(&mut self, memory: &mut [u8], offset: usize, command: u8) -> bool {
        let is_erasing = std::mem::take(&mut self.is_erasing);
        match (command, offset) {
            (0x10, 0x5555) if is_erasing => return erase(memory),
            (0x30, _) if is_erasing => {
                let start = self.bank * BANK_SIZE + offset / SECTOR_SIZE * SECTOR_SIZE;
                return erase(&mut memory[start..start + SECTOR_SIZE]);
            }
            (0x80, 0x5555) => self.is_erasing = true,
            (0x90, 0x5555) => self.shows_id = true,
            (0xA0, 0x5555) => self.state = State::Program,
            (0xB0, 0x5555) if self.banks > 1 => self.state = State::SelectBank,
            (0xF0, _) => self.cancel(),
            _ => {}
        }
        false
    }

    fn cancel(&mut self) {
        self.is_erasing = false;
        self.shows_id = false;
    }
}

fn erase(memory: &mut [u8]) -> bool {
    let has_changed = memory.iter().any(|value| *value != 0xFF);
    memory.fill(0xFF);
    has_changed
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Chip(Flash, Vec<u8>);

    impl Chip {
        fn new(banks: usize) -> Self {
            Self(Flash::new(banks), vec![0xFF; banks * BANK_SIZE])
        }

        fn write(&mut self, address: u32, value: u8) -> bool {
            self.0.write(&mut self.1, address, value)
        }

        fn command(&mut self, command: u8) {
            self.command_at(0x5555, command);
        }

        fn command_at(&mut self, address: u32, command: u8) -> bool {
            self.write(0x5555, 0xAA);
            self.write(0x2AAA, 0x55);
            self.write(address, command)
        }

        fn program(&mut self, address: u32, value: u8) -> bool {
            self.command(0xA0);
            self.write(address, value)
        }

        fn read(&self, address: u32) -> u8 {
            self.0.read(&self.1, address)
        }
    }

    #[test]
    fn games_can_identify_the_chip() {
        for (banks, id) in [(1, [0x32, 0x1B]), (2, [0xC2, 0x09])] {
            let mut chip = Chip::new(banks);
            chip.command(0x90);
            assert_eq!([0, 1].map(|address| chip.read(address)), id);
            chip.command(0xF0);
            assert_eq!([0, 1].map(|address| chip.read(address)), [0xFF; 2]);
            // 前置きの無い F0 でも、終わる。
            chip.command(0x90);
            chip.write(0, 0xF0);
            assert_eq!(chip.read(0), 0xFF);
        }
    }

    #[test]
    fn programming_only_clears_bits() {
        let mut chip = Chip::new(1);
        assert!(!chip.write(0x10, 0x00), "命令が無ければ、書けない");
        assert!(chip.program(0x10, 0xF0));
        assert!(!chip.program(0x10, 0xFF));
        assert!(chip.program(0x10, 0x3C));
        assert_eq!(chip.read(0x10), 0x30);
        // 1つの命令で書けるのは、1バイトだけ。
        assert!(!chip.write(0x11, 0x00));
    }

    #[test]
    fn a_sector_is_erased_in_the_selected_bank() {
        let mut chip = Chip::new(2);
        for bank in [0, 1] {
            chip.command(0xB0);
            chip.write(0, bank);
            for address in [0x0FFF, 0x1000, 0x1FFF, 0x2000] {
                chip.program(address, 0x10 + bank);
            }
        }
        chip.command(0x80);
        assert!(chip.command_at(0x1000, 0x30));
        let read = |chip: &Chip| [0x0FFF, 0x1000, 0x1FFF, 0x2000].map(|address| chip.read(address));
        assert_eq!(read(&chip), [0x11, 0xFF, 0xFF, 0x11]);
        chip.command(0xB0);
        chip.write(0, 0);
        assert_eq!(read(&chip), [0x10; 4]);
        // 前の命令が無ければ、消えない。
        assert!(!chip.command_at(0x1000, 0x30));
        assert!(!chip.command_at(0x5555, 0x10));
    }

    #[test]
    fn erasing_the_chip_clears_every_bank() {
        let mut chip = Chip::new(2);
        chip.1.fill(0);
        chip.command(0x80);
        assert!(chip.command_at(0x5555, 0x10));
        assert!(chip.1.iter().all(|value| *value == 0xFF));
    }

    #[test]
    fn small_chips_have_no_banks() {
        let mut chip = Chip::new(1);
        chip.program(0, 0x12);
        chip.command(0xB0);
        chip.write(0, 1);
        assert_eq!(chip.read(0), 0x12);
    }
}
