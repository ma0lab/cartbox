//! カセット。

mod backup;
mod clock;
mod eeprom;
mod flash;
mod port;

use cartbox_core_api::{Clock as Time, SaveError, SaveInfo};

use backup::Backup;
use clock::Clock;
use port::Port;

/// ROM の先頭の、ゲームの名前などが入る部分の大きさ。
pub const HEADER_SIZE: usize = 0xC0;
/// ROM の最大の大きさ。
pub const MAX_SIZE: usize = 0x200_0000;

/// ROM は、128KB の境目で、番地を入れ直す必要がある。
pub const PAGE_MASK: u32 = 0x1_FFFF;

/// 時計のあるカセットの ROM に入っている印。
const CLOCK_MARK: &[u8] = b"SIIRTC_V";

#[derive(Default)]
pub struct Cartridge {
    rom: Vec<u8>,
    /// カセットの中で数えている、次に読む番地。続きの読み込みでは、外からの番地は使われない。
    next: u32,
    /// 次も、続きとして読めるか。128KB の境目では、番地を入れ直す必要がある。
    can_continue: bool,
    backup: Backup,
    /// 時計をつないだ端子。時計のあるカセットだけにある。
    port: Option<Port>,
}

impl Cartridge {
    pub fn new(mut rom: Vec<u8>) -> Self {
        rom.truncate(MAX_SIZE);
        let has_clock = marks(&rom).any(|mark| mark.starts_with(CLOCK_MARK));
        let mut cartridge = Self {
            backup: Backup::new(&rom),
            port: has_clock.then(Port::default),
            rom,
            next: 0,
            can_continue: false,
        };
        cartridge.store_clock();
        cartridge
    }

    /// 電源を入れ直した状態にする。セーブと時計は残す。
    pub fn reset(&mut self) {
        self.next = 0;
        self.can_continue = false;
        self.backup.reset();
        if let Some(port) = &mut self.port {
            port.reset();
        }
    }

    /// カセットの外を読んだ。続きの番地でも、番地を入れ直す必要がある。
    pub fn disconnect(&mut self) {
        self.can_continue = false;
    }

    pub fn can_continue(&self) -> bool {
        self.can_continue
    }

    /// 16ビット読む。
    pub fn read(&mut self, address: u32, is_sequential: bool) -> u16 {
        let current = self.advance(address, is_sequential);
        if self.is_eeprom(address)
            && let Some(bit) = self.backup.read_bit()
        {
            return bit.into();
        }
        let port = self.port.as_ref();
        port.and_then(|port| port.read(offset(current)))
            .unwrap_or_else(|| self.peek(current))
    }

    /// 書き込みでも、番地は進む。
    pub fn write(&mut self, address: u32, value: u16, is_sequential: bool) {
        let current = self.advance(address, is_sequential);
        if self.is_eeprom(address) {
            self.backup.write_bit(value & 1 != 0);
        }
        if let Some(port) = &mut self.port
            && port.write(offset(current), value)
        {
            self.store_clock();
            self.backup.mark_changed();
        }
    }

    /// 読み書きする番地を返し、次の番地へ進む。
    fn advance(&mut self, address: u32, is_sequential: bool) -> u32 {
        if !is_sequential {
            self.next = address;
        }
        let current = self.next;
        self.next = current.wrapping_add(2);
        self.can_continue = address.wrapping_add(2) & PAGE_MASK != 0;
        current
    }

    /// EEPROM につながる番地か。16MB より大きい ROM では、最後の256バイトだけになる。
    fn is_eeprom(&self, address: u32) -> bool {
        address >> 24 == 0x0D
            && (self.rom.len() <= MAX_SIZE / 2 || address & 0xFF_FF00 == 0xFF_FF00)
    }

    /// 番地を進めずに、ROM を読む。
    pub fn peek(&self, address: u32) -> u16 {
        let offset = offset(address);
        self.rom
            .get(offset..offset + 2)
            .map_or((offset >> 1) as u16, |bytes| {
                u16::from_le_bytes([bytes[0], bytes[1]])
            })
    }

    /// セーブ用のメモリ（0E00_0000 から）を1バイト読む。
    pub fn read_save(&self, address: u32) -> u8 {
        self.backup.read(address)
    }

    pub fn write_save(&mut self, address: u32, value: u8) {
        self.backup.write(address, value);
    }

    /// 時計に現在の時刻を伝える。
    pub fn set_time(&mut self, time: Time) {
        if let Some(port) = &mut self.port {
            port.clock.set_time(time);
            self.store_clock();
        }
    }

    fn store_clock(&mut self) {
        if let Some(port) = &self.port {
            self.backup.set_trailer(&port.clock.to_saved());
        }
    }

    pub fn save_info(&self) -> Option<SaveInfo> {
        self.backup.save_info()
    }

    /// セーブの中身。時計があるときは、その後ろに付く。
    pub fn save(&self, id: &str) -> Option<&[u8]> {
        self.backup.save(id)
    }

    /// 時計のあるカセットでは、時計の付いていないセーブも読める。
    pub fn load_save(&mut self, id: &str, data: &[u8]) -> Result<(), SaveError> {
        let has_clock = self.port.is_some() && data.len() % 0x200 == Clock::SAVED_SIZE;
        let (memory, clock) = if has_clock {
            data.split_at(data.len() - Clock::SAVED_SIZE)
        } else {
            (data, &[][..])
        };
        if !self.backup.load(id, memory)? {
            let expected = self.save(id).map_or(0, <[u8]>::len);
            let actual = data.len();
            return Err(SaveError::WrongSize { expected, actual });
        }
        if let Some(port) = &mut self.port {
            port.clock = clock.try_into().map(Clock::from_saved).unwrap_or_default();
            self.store_clock();
        }
        Ok(())
    }
}

/// ROM の中の位置。
fn offset(address: u32) -> usize {
    address as usize & (MAX_SIZE - 2)
}

/// 使っている部品の印がありうる場所。印は、4バイトの境目から始まる。
fn marks(rom: &[u8]) -> impl Iterator<Item = &[u8]> {
    (0..rom.len()).step_by(4).map(|start| &rom[start..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_core_api::CARTRIDGE_SAVE;

    /// `marks` の印を入れた ROM。
    fn rom(size: usize, marks: &[&str]) -> Vec<u8> {
        let mut rom = vec![0; size];
        for (index, mark) in marks.iter().enumerate() {
            rom[0x100 + 0x20 * index..][..mark.len()].copy_from_slice(mark.as_bytes());
        }
        rom
    }

    fn cartridge(marks: &[&str]) -> Cartridge {
        Cartridge::new(rom(0x1000, marks))
    }

    fn save_size(cartridge: &Cartridge) -> Option<usize> {
        cartridge.save_info().map(|info| info.size)
    }

    #[test]
    fn the_mark_selects_the_save() {
        for (mark, size) in [
            ("SRAM_V113", Some(0x8000)),
            ("SRAM_F_V102", Some(0x8000)),
            ("FLASH_V126", Some(0x1_0000)),
            ("FLASH512_V131", Some(0x1_0000)),
            ("FLASH1M_V103", Some(0x2_0000)),
            ("EEPROM_V124", Some(0x200)),
            ("FLASH2M_V100", None),
            ("", None),
        ] {
            assert_eq!(save_size(&cartridge(&[mark])), size, "{mark}");
        }
        // 境目からずれた文字は、印ではない。
        assert_eq!(save_size(&cartridge(&[" SRAM_V113"])), None);
    }

    #[test]
    fn the_clock_follows_the_save() {
        let cartridge = cartridge(&["FLASH1M_V103", "SIIRTC_V001"]);
        assert_eq!(save_size(&cartridge), Some(0x2_0010));
        assert_eq!(cartridge.save(CARTRIDGE_SAVE).unwrap().len(), 0x2_0010);
        assert_eq!(cartridge.save("memcard1"), None);
    }

    #[test]
    fn common_forms_of_a_save_can_be_loaded() {
        const CLOCK: &str = "SIIRTC_V001";
        for (marks, loaded, size) in [
            (&["SRAM_V113"][..], 0x8000, 0x8000),
            (&["SRAM_V113"], 0x1_0000, 0x8000),
            (&["FLASH1M_V103"], 0x2_0000, 0x2_0000),
            (&["EEPROM_V124"], 0x200, 0x200),
            (&["EEPROM_V124"], 0x2000, 0x2000),
            (&["FLASH1M_V103", CLOCK], 0x2_0000, 0x2_0010),
            (&["FLASH1M_V103", CLOCK], 0x2_0010, 0x2_0010),
            (&["EEPROM_V124", CLOCK], 0x2010, 0x2010),
        ] {
            let mut cartridge = cartridge(marks);
            let data = vec![0x12; loaded];
            assert_eq!(cartridge.load_save(CARTRIDGE_SAVE, &data), Ok(()));
            let info = cartridge.save_info().unwrap();
            assert_eq!((info.size, info.revision), (size, 0), "{marks:?}");
            let save = cartridge.save(CARTRIDGE_SAVE).unwrap();
            let memory = size / 0x200 * 0x200;
            assert_eq!(save[..memory], data[..memory]);
        }
    }

    #[test]
    fn wrong_saves_change_nothing() {
        let mut cartridge = cartridge(&["FLASH1M_V103"]);
        let before = cartridge.save(CARTRIDGE_SAVE).unwrap().to_vec();
        for actual in [0, 0x1_0000, 0x2_0010] {
            assert_eq!(
                cartridge.load_save(CARTRIDGE_SAVE, &vec![0; actual]),
                Err(SaveError::WrongSize {
                    expected: 0x2_0000,
                    actual
                })
            );
        }
        assert_eq!(
            cartridge.load_save("memcard1", &before),
            Err(SaveError::UnknownId)
        );
        assert_eq!(cartridge.save(CARTRIDGE_SAVE), Some(&before[..]));
    }

    #[test]
    fn the_saved_clock_continues() {
        let time = |unix_seconds| Time {
            unix_seconds,
            utc_offset_seconds: 0,
        };
        let marks = ["SRAM_V113", "SIIRTC_V001"];
        let mut first = cartridge(&marks);
        first.set_time(time(1_798_355_480));
        // 時計を、最初の日に戻す命令を送る。
        first.write(0x0800_00C6, 7, false);
        first.write(0x0800_00C4, 5, false);
        for bit in [0, 1, 1, 0, 0, 0, 0, 0] {
            first.write(0x0800_00C4, 4 | bit << 1, false);
            first.write(0x0800_00C4, 5 | bit << 1, false);
        }
        first.set_time(time(1_798_355_490));
        assert_eq!(
            first.save_info().unwrap().revision,
            1,
            "進むだけでは増えない"
        );

        let mut second = cartridge(&marks);
        let save = first.save(CARTRIDGE_SAVE).unwrap();
        second.load_save(CARTRIDGE_SAVE, save).unwrap();
        second.set_time(time(1_798_355_495));
        let clock = &second.save(CARTRIDGE_SAVE).unwrap()[0x8000..];
        assert_eq!(clock[..8], [0, 1, 1, 0, 0, 0, 0x15, 0]);
    }

    #[test]
    fn reset_keeps_the_save() {
        let mut cartridge = cartridge(&["SRAM_V113"]);
        cartridge.write_save(0x0E00_0010, 0x12);
        cartridge.reset();
        assert_eq!(cartridge.read_save(0x0E00_0010), 0x12);
    }

    #[test]
    fn eeprom_uses_the_end_of_a_large_cartridge() {
        for (size, address, is_eeprom) in [
            (0x1000, 0x0D00_0000, true),
            (0x1000, 0x0CFF_FFFE, false),
            (0x100_0000, 0x0D00_0000, true),
            (0x200_0000, 0x0D00_0000, false),
            (0x200_0000, 0x0DFF_FF00, true),
        ] {
            let mut cartridge = Cartridge::new(rom(size, &["EEPROM_V124"]));
            // 何も頼んでいない EEPROM は、1を返す。
            let is_ready = cartridge.read(address, false) == 1;
            assert_eq!(is_ready, is_eeprom, "{size:x} {address:x}");
        }
    }

    #[test]
    fn the_clock_stays_when_the_eeprom_grows() {
        let mut clock = [0x26, 0x12, 0x27, 0, 0x16, 0x11, 0x20, 0x40].to_vec();
        clock.extend(1_798_355_480_i64.to_le_bytes());
        let mut cartridge = cartridge(&["EEPROM_V124", "SIIRTC_V001"]);
        let data = [vec![0x12; 0x200], clock.clone()].concat();
        cartridge.load_save(CARTRIDGE_SAVE, &data).unwrap();
        assert_eq!(cartridge.save(CARTRIDGE_SAVE), Some(&data[..]));

        // 大きい EEPROM を読む命令。
        for bit in "11000000000000000".bytes() {
            cartridge.write(0x0D00_0000, (bit - b'0').into(), false);
        }
        cartridge.read(0x0D00_0000, false);
        let expected = [vec![0x12; 0x200], vec![0xFF; 0x1E00], clock].concat();
        assert_eq!(save_size(&cartridge), Some(0x2010));
        assert_eq!(cartridge.save(CARTRIDGE_SAVE), Some(&expected[..]));
    }

    #[test]
    fn the_port_appears_only_with_a_clock() {
        for (mark, value) in [("SIIRTC_V001", 1), ("", 0)] {
            let mut cartridge = cartridge(&[mark]);
            cartridge.write(0x0800_00C8, 1, false);
            assert_eq!(cartridge.read(0x0800_00C8, false), value);
        }
    }
}
