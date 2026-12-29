//! カセット。

mod clock;
mod mapper;
mod mbc7;

use cartbox_core_api::{CARTRIDGE_SAVE, LoadError, SaveError, SaveInfo, Tilt};
use cartbox_text::text;

use clock::Clock;
use mapper::{External, Kind, Mapper};
use mbc7::Mbc7;

const MIN_ROM_SIZE: usize = 0x8000;
const MBC2_RAM_SIZE: usize = 0x200;
/// これより大きい MBC3 のROMは、大容量版にしか載らない。
const MBC3_ROM_LIMIT: usize = 0x20_0000;

/// GBカラーに対応したソフトか。`rom` は、始めの部分だけでもよい。
pub fn is_color(rom: &[u8]) -> bool {
    rom.get(0x0143).is_some_and(|flag| flag & 0x80 != 0)
}

#[derive(Default)]
pub struct Cartridge {
    rom: Vec<u8>,
    mapper: Mapper,
    /// カセットのRAM。時計があるときは、保存用の形にした時計が後ろに続く。
    memory: Vec<u8>,
    ram_size: usize,
    clock: Option<Clock>,
    mbc7: Option<Mbc7>,
    /// 電池などがあり、電源を切っても残る。
    battery: bool,
    revision: u64,
}

impl Cartridge {
    pub fn new(rom: Vec<u8>) -> Result<Self, LoadError> {
        if rom.len() < MIN_ROM_SIZE || !rom.len().is_power_of_two() {
            return Err(LoadError::Invalid(text!(
                "rom.wrong_size",
                size = rom.len()
            )));
        }
        let mbc3 = Kind::Mbc3 {
            wide: rom.len() > MBC3_ROM_LIMIT,
        };
        let (kind, has_ram, battery) = match rom[0x0147] {
            0x00 => (Kind::RomOnly, false, false),
            0x01 => (Kind::Mbc1, false, false),
            0x02 => (Kind::Mbc1, true, false),
            0x03 => (Kind::Mbc1, true, true),
            0x05 => (Kind::Mbc2, true, false),
            0x06 => (Kind::Mbc2, true, true),
            0x08 => (Kind::RomOnly, true, false),
            0x09 => (Kind::RomOnly, true, true),
            0x0F => (mbc3, false, true),
            0x10 | 0x13 => (mbc3, true, true),
            0x11 => (mbc3, false, false),
            0x12 => (mbc3, true, false),
            0x19 => (Kind::Mbc5 { rumble: false }, false, false),
            0x1A => (Kind::Mbc5 { rumble: false }, true, false),
            0x1B => (Kind::Mbc5 { rumble: false }, true, true),
            0x1C => (Kind::Mbc5 { rumble: true }, false, false),
            0x1D => (Kind::Mbc5 { rumble: true }, true, false),
            0x1E => (Kind::Mbc5 { rumble: true }, true, true),
            0x22 => (Kind::Mbc7, true, true),
            kind => {
                return Err(LoadError::Unsupported(text!(
                    "rom.cartridge_kind",
                    kind = format!("{:02X}", kind)
                )));
            }
        };
        let ram_size = match (has_ram, kind) {
            (false, _) => 0,
            // RAMが MBC2 の中にあり、大きさの欄は使われない。
            (true, Kind::Mbc2) => MBC2_RAM_SIZE,
            // 電池の要らない部品に残す。大きさの欄は使われない。
            (true, Kind::Mbc7) => mbc7::EEPROM_SIZE,
            (true, _) => ram_size(rom[0x0149])?,
        };
        let clock = matches!(rom[0x0147], 0x0F | 0x10).then(Clock::default);
        let mut memory = vec![0xFF; ram_size];
        if let Some(clock) = &clock {
            memory.extend(clock.to_saved());
        }
        Ok(Self {
            rom,
            mapper: Mapper::new(kind),
            memory,
            ram_size,
            clock,
            mbc7: (kind == Kind::Mbc7).then(Mbc7::default),
            battery,
            revision: 0,
        })
    }

    /// 電源を入れ直した状態にする。RAMと時計は残す。
    pub fn reset(&mut self) {
        self.mapper = Mapper::new(self.mapper.kind());
        self.mbc7 = self.mbc7.is_some().then(Mbc7::default);
    }

    /// GBカラーに対応したソフトか。
    pub fn supports_color(&self) -> bool {
        is_color(&self.rom)
    }

    pub fn header_checksum(&self) -> u8 {
        self.rom[0x014D]
    }

    /// 傾きセンサーがあるか。
    pub fn has_tilt_sensor(&self) -> bool {
        self.mbc7.is_some()
    }

    /// 傾きセンサーに、本体の傾きを伝える。
    pub fn set_tilt(&mut self, tilt: Tilt) {
        if let Some(mbc7) = &mut self.mbc7 {
            mbc7.set_tilt(tilt);
        }
    }

    /// 0000〜7FFF を読む。
    pub fn read_rom(&self, address: u16) -> u8 {
        self.rom[self.mapper.rom_offset(address) % self.rom.len()]
    }

    /// 0000〜7FFF への書き込みは、バンクの切り替えなどになる。
    pub fn write_rom(&mut self, address: u16, value: u8) {
        if self.mapper.write(address, value)
            && let Some(clock) = &mut self.clock
        {
            clock.latch();
            self.store_clock();
        }
    }

    /// A000〜BFFF を読む。
    pub fn read_ram(&self, address: u16) -> u8 {
        match self.mapper.external(address) {
            External::Ram(offset) if self.ram_size > 0 => {
                self.memory[offset % self.ram_size] | self.unused_ram_bits()
            }
            External::Clock(index) => self.clock.as_ref().map_or(0xFF, |clock| clock.read(index)),
            External::Register(index) => self.mbc7.as_ref().map_or(0xFF, |mbc7| mbc7.read(index)),
            _ => 0xFF,
        }
    }

    /// A000〜BFFF に書く。
    pub fn write_ram(&mut self, address: u16, value: u8) {
        match self.mapper.external(address) {
            External::Ram(offset) if self.ram_size > 0 => {
                let value = value | self.unused_ram_bits();
                let cell = &mut self.memory[offset % self.ram_size];
                if *cell != value {
                    *cell = value;
                    self.revision += 1;
                }
            }
            External::Clock(index) => {
                if let Some(clock) = &mut self.clock
                    && clock.write(index, value)
                {
                    self.store_clock();
                    self.revision += 1;
                }
            }
            External::Register(index) => {
                if let Some(mbc7) = &mut self.mbc7
                    && mbc7.write(index, value, &mut self.memory)
                {
                    self.revision += 1;
                }
            }
            _ => {}
        }
    }

    /// MBC2 のRAMは、1つの番地に4ビットしかない。残りは1が読める。
    fn unused_ram_bits(&self) -> u8 {
        if self.mapper.kind() == Kind::Mbc2 {
            0xF0
        } else {
            0
        }
    }

    /// 時計に現在の時刻（1970年からの秒数）を伝える。
    pub fn set_time(&mut self, unix_seconds: i64) {
        if let Some(clock) = &mut self.clock {
            clock.set_time(unix_seconds);
            self.store_clock();
        }
    }

    fn store_clock(&mut self) {
        if let Some(clock) = &self.clock {
            self.memory[self.ram_size..].copy_from_slice(&clock.to_saved());
        }
    }

    pub fn save_info(&self) -> Option<SaveInfo> {
        (self.battery && !self.memory.is_empty()).then_some(SaveInfo {
            id: CARTRIDGE_SAVE,
            size: self.memory.len(),
            revision: self.revision,
        })
    }

    /// RAMの中身。時計があるときは、その後ろに付く。
    pub fn save(&self, id: &str) -> Option<&[u8]> {
        self.save_info()
            .filter(|info| info.id == id)
            .map(|_| &self.memory[..])
    }

    /// 時計のあるカセットでは、時計の付いていないセーブと、古い形式の時計も読める。
    pub fn load_save(&mut self, id: &str, data: &[u8]) -> Result<(), SaveError> {
        let expected = self.save(id).ok_or(SaveError::UnknownId)?.len();
        let wrong_size = SaveError::WrongSize {
            expected,
            actual: data.len(),
        };
        let (ram, clock) = data
            .split_at_checked(self.ram_size)
            .ok_or(wrong_size.clone())?;
        match (&mut self.clock, clock.len()) {
            (None, 0) => {}
            (Some(current), 0) => *current = Clock::default(),
            (Some(current), Clock::SAVED_SIZE | Clock::OLD_SAVED_SIZE) => {
                *current = Clock::from_saved(clock);
            }
            _ => return Err(wrong_size),
        }
        self.memory[..self.ram_size].copy_from_slice(ram);
        self.store_clock();
        Ok(())
    }
}

/// ROMの 0149 に書かれた、RAMの大きさ。
fn ram_size(code: u8) -> Result<usize, LoadError> {
    Ok(match code {
        0 => 0,
        1 => 0x800,
        2 => 0x2000,
        3 => 0x8000,
        4 => 0x2_0000,
        5 => 0x1_0000,
        _ => {
            return Err(LoadError::Invalid(text!(
                "rom.ram_size",
                code = format!("{:02X}", code)
            )));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BANK_SIZE: usize = 0x4000;

    /// 各バンクの先頭に、バンク番号を書いたROM。RAMは32KB。
    fn rom(kind: u8, banks: usize) -> Vec<u8> {
        let mut rom = vec![0; banks * BANK_SIZE];
        for bank in 0..banks {
            rom[bank * BANK_SIZE..][..2].copy_from_slice(&(bank as u16).to_le_bytes());
        }
        rom[0x0147] = kind;
        rom[0x0149] = 3;
        rom
    }

    fn cartridge(kind: u8, banks: usize) -> Cartridge {
        Cartridge::new(rom(kind, banks)).unwrap()
    }

    /// 4000〜7FFF に見えているバンクの番号。
    fn rom_bank(cartridge: &Cartridge) -> u16 {
        u16::from_le_bytes([0x4000, 0x4001].map(|address| cartridge.read_rom(address)))
    }

    /// 4つのバンクに違う値を書き、読み返す。
    fn write_and_read_ram_banks(cartridge: &mut Cartridge) -> [u8; 4] {
        for bank in 0..4 {
            cartridge.write_rom(0x4000, bank);
            cartridge.write_ram(0xA000, 0x10 + bank);
        }
        [0, 1, 2, 3].map(|bank| {
            cartridge.write_rom(0x4000, bank);
            cartridge.read_ram(0xA000)
        })
    }

    #[test]
    fn mbc1_switches_banks() {
        let mut cartridge = Cartridge::new(rom(0x01, 64)).unwrap();
        assert_eq!(cartridge.read_rom(0x4000), 1);
        cartridge.write_rom(0x2000, 5);
        assert_eq!(cartridge.read_rom(0x4000), 5);
        cartridge.write_rom(0x2000, 0);
        assert_eq!(cartridge.read_rom(0x4000), 1);
        cartridge.write_rom(0x4000, 1);
        assert_eq!(cartridge.read_rom(0x4000), 33);
        assert_eq!(cartridge.read_rom(0x0000), 0);
        cartridge.write_rom(0x6000, 1);
        assert_eq!(cartridge.read_rom(0x0000), 32);
        cartridge.reset();
        assert_eq!(cartridge.read_rom(0x0000), 0);
        assert_eq!(cartridge.read_rom(0x4000), 1);
    }

    #[test]
    fn mbc1_wraps_banks_beyond_the_rom() {
        let mut cartridge = Cartridge::new(rom(0x01, 16)).unwrap();
        // 0を1に直すのは5ビット全部が0のときだけなので、0x10 はバンク0になる。
        cartridge.write_rom(0x2000, 0x10);
        assert_eq!(cartridge.read_rom(0x4000), 0);
        cartridge.write_rom(0x2000, 0x1F);
        assert_eq!(cartridge.read_rom(0x4000), 15);
    }

    #[test]
    fn ram_needs_to_be_enabled() {
        for kind in [0x03, 0x06, 0x10, 0x1B] {
            let mut cartridge = cartridge(kind, 4);
            cartridge.write_ram(0xA000, 0x35);
            assert_eq!(cartridge.save_info().unwrap().revision, 0, "{kind:02X}");
            cartridge.write_rom(0x0000, 0x0A);
            assert_eq!(cartridge.read_ram(0xA000), 0xFF, "{kind:02X}");
            cartridge.write_ram(0xA000, 0xF5);
            assert_eq!(cartridge.read_ram(0xA000), 0xF5, "{kind:02X}");
            cartridge.write_rom(0x0000, 0x00);
            assert_eq!(cartridge.read_ram(0xA000), 0xFF, "{kind:02X}");
        }
    }

    #[test]
    fn mbc1_switches_ram_only_in_the_advanced_mode() {
        let mut cartridge = cartridge(0x03, 4);
        cartridge.write_rom(0x0000, 0x0A);
        assert_eq!(write_and_read_ram_banks(&mut cartridge), [0x13; 4]);
        cartridge.write_rom(0x6000, 1);
        assert_eq!(
            write_and_read_ram_banks(&mut cartridge),
            [0x10, 0x11, 0x12, 0x13]
        );
    }

    #[test]
    fn mbc2_has_512_half_bytes() {
        let mut cartridge = cartridge(0x06, 16);
        assert_eq!(cartridge.save_info().unwrap().size, 512);
        cartridge.write_rom(0x0000, 0x0A);
        cartridge.write_ram(0xA001, 0x35);
        assert_eq!(cartridge.read_ram(0xA001), 0xF5);
        assert_eq!(cartridge.read_ram(0xA201), 0xF5);
        // 番地の8ビット目で、RAMの許可とROMの切り替えを見分ける。
        cartridge.write_rom(0x0100, 0x1C);
        assert_eq!(rom_bank(&cartridge), 12);
        assert_eq!(cartridge.read_ram(0xA001), 0xF5);
    }

    #[test]
    fn mbc3_switches_banks() {
        let mut mbc3 = cartridge(0x13, 128);
        mbc3.write_rom(0x2000, 0x7F);
        assert_eq!(rom_bank(&mbc3), 127);
        // 番号は7ビットなので、0x80 は0と同じ。
        mbc3.write_rom(0x2000, 0x80);
        assert_eq!(rom_bank(&mbc3), 1);
        mbc3.write_rom(0x0000, 0x0A);
        assert_eq!(
            write_and_read_ram_banks(&mut mbc3),
            [0x10, 0x11, 0x12, 0x13]
        );

        let mut wide = cartridge(0x13, 256);
        wide.write_rom(0x2000, 0x80);
        assert_eq!(rom_bank(&wide), 128);
    }

    #[test]
    fn mbc5_switches_banks() {
        let mut mbc5 = cartridge(0x1B, 512);
        assert_eq!(rom_bank(&mbc5), 1);
        mbc5.write_rom(0x2000, 0);
        assert_eq!(rom_bank(&mbc5), 0);
        mbc5.write_rom(0x3000, 1);
        mbc5.write_rom(0x2000, 0x23);
        assert_eq!(rom_bank(&mbc5), 0x123);
        // 許可は、8ビット全部が一致したときだけ。
        mbc5.write_rom(0x0000, 0x1A);
        mbc5.write_ram(0xA000, 0);
        assert_eq!(mbc5.read_ram(0xA000), 0xFF);
        mbc5.write_rom(0x0000, 0x0A);
        assert_eq!(
            write_and_read_ram_banks(&mut mbc5),
            [0x10, 0x11, 0x12, 0x13]
        );
    }

    #[test]
    fn rumble_does_not_change_the_ram_bank() {
        let mut cartridge = cartridge(0x1E, 4);
        cartridge.write_rom(0x0000, 0x0A);
        cartridge.write_ram(0xA000, 0x42);
        cartridge.write_rom(0x4000, 0x08);
        assert_eq!(cartridge.read_ram(0xA000), 0x42);
    }

    #[test]
    fn mbc7_has_registers_behind_two_locks() {
        let mut mbc7 = cartridge(0x22, 64);
        assert!(mbc7.has_tilt_sensor());
        assert_eq!(mbc7.save_info().unwrap().size, 256);
        for bank in [0, 1, 63] {
            mbc7.write_rom(0x2000, bank);
            assert_eq!(rom_bank(&mbc7), u16::from(bank));
        }
        for (first, second, is_open) in
            [(0x0A, 0x00, false), (0x00, 0x40, false), (0x0A, 0x40, true)]
        {
            mbc7.write_rom(0x0000, first);
            mbc7.write_rom(0x4000, second);
            assert_eq!(mbc7.read_ram(0xA060) == 0x00, is_open);
        }
        mbc7.set_tilt(Tilt {
            x: 0,
            y: Tilt::ONE_G,
        });
        mbc7.write_ram(0xA000, 0x55);
        mbc7.write_ram(0xA010, 0xAA);
        // 番地の4〜7ビット目だけで決まる。
        let values = [0xA020, 0xAF3F, 0xA040, 0xA051].map(|address| mbc7.read_ram(address));
        assert_eq!(values, [0xD0, 0x81, 0x60, 0x81]);
        assert_eq!(mbc7.read_ram(0xB060), 0xFF);
        mbc7.reset();
        assert_eq!(mbc7.read_ram(0xA060), 0xFF);
        assert!(!cartridge(0x1B, 4).has_tilt_sensor());
    }

    #[test]
    fn mbc7_saves_what_is_written_bit_by_bit() {
        let mut mbc7 = cartridge(0x22, 4);
        mbc7.write_rom(0x0000, 0x0A);
        mbc7.write_rom(0x4000, 0x40);
        // 書き込みを許す命令と、2番に 1234 を書く命令。
        for bits in ["10011000000", "101000000100001001000110100"] {
            mbc7.write_ram(0xA080, 0x00);
            for bit in bits.bytes() {
                let input = (bit - b'0') << 1;
                mbc7.write_ram(0xA080, 0x80 | input);
                mbc7.write_ram(0xA080, 0xC0 | input);
            }
        }
        assert_eq!(mbc7.save_info().unwrap().revision, 1);
        let saved = mbc7.save(CARTRIDGE_SAVE).unwrap().to_vec();
        assert_eq!(saved[4..6], [0x12, 0x34]);

        let mut after = cartridge(0x22, 4);
        after.load_save(CARTRIDGE_SAVE, &saved).unwrap();
        assert_eq!(after.save(CARTRIDGE_SAVE).unwrap(), saved);
    }

    #[test]
    fn clock_is_read_after_latching() {
        let mut cartridge = cartridge(0x10, 4);
        cartridge.set_time(1_000);
        cartridge.write_rom(0x0000, 0x0A);
        cartridge.write_rom(0x4000, 0x09);
        cartridge.write_ram(0xA000, 5);
        assert_eq!(cartridge.save_info().unwrap().revision, 1);
        cartridge.set_time(1_060);
        for value in [0, 1] {
            assert_eq!(cartridge.read_ram(0xA000), 0);
            cartridge.write_rom(0x6000, value);
        }
        assert_eq!(cartridge.read_ram(0xBFFF), 6);
        // 0に戻すまで、もう一度は写らない。
        cartridge.set_time(1_120);
        cartridge.write_rom(0x6000, 1);
        assert_eq!(cartridge.read_ram(0xA000), 6);
        // 時計が進んだだけでは、保存の対象にしない。
        assert_eq!(cartridge.save_info().unwrap().revision, 1);
    }

    #[test]
    fn revision_changes_only_with_the_contents() {
        let mut cartridge = cartridge(0x1B, 4);
        cartridge.write_rom(0x0000, 0x0A);
        for value in [1, 1, 2] {
            cartridge.write_ram(0xA000, value);
        }
        assert_eq!(cartridge.save_info().unwrap().revision, 2);

        let mut cartridge = self::cartridge(0x10, 4);
        cartridge.write_rom(0x0000, 0x0A);
        cartridge.write_rom(0x4000, 0x08);
        // 秒は6ビットなので、0x45 は5と同じ。
        for value in [5, 5, 0x45, 6] {
            cartridge.write_ram(0xA000, value);
        }
        assert_eq!(cartridge.save_info().unwrap().revision, 2);
    }

    #[test]
    fn saves_are_restored_with_the_time_while_off() {
        let mut before = cartridge(0x10, 4);
        before.set_time(1_000);
        before.write_rom(0x0000, 0x0A);
        before.write_ram(0xBFFF, 0x42);
        let saved = before.save(CARTRIDGE_SAVE).unwrap().to_vec();
        assert_eq!(saved.len(), 0x8000 + Clock::SAVED_SIZE);

        let minutes = |size: usize| {
            let mut after = cartridge(0x10, 4);
            after.load_save(CARTRIDGE_SAVE, &saved[..size]).unwrap();
            assert_eq!(after.save_info().unwrap().revision, 0);
            after.set_time(1_000 + 7 * 60);
            after.write_rom(0x0000, 0x0A);
            assert_eq!(after.read_ram(0xBFFF), 0x42);
            after.write_rom(0x6000, 1);
            after.write_rom(0x4000, 0x09);
            after.read_ram(0xA000)
        };
        assert_eq!(minutes(saved.len()), 7);
        assert_eq!(minutes(0x8000 + Clock::OLD_SAVED_SIZE), 7);
        // 時計が付いていないセーブは、読み込んだときから進む。
        assert_eq!(minutes(0x8000), 0);
    }

    #[test]
    fn saves_of_a_wrong_size_change_nothing() {
        for (kind, sizes) in [
            (0x10, &[0, 0x2000, 0x8001, 0x8000 + 49][..]),
            (0x13, &[0x2000, 0x8000 + 48]),
            (0x22, &[0, 255, 512]),
        ] {
            let mut cartridge = cartridge(kind, 4);
            let before = cartridge.save(CARTRIDGE_SAVE).unwrap().to_vec();
            for &size in sizes {
                let result = cartridge.load_save(CARTRIDGE_SAVE, &vec![1; size]);
                let expected = before.len();
                assert_eq!(
                    result,
                    Err(SaveError::WrongSize {
                        expected,
                        actual: size
                    })
                );
                assert_eq!(cartridge.save(CARTRIDGE_SAVE).unwrap(), before);
            }
        }
    }

    #[test]
    fn only_cartridges_with_a_battery_have_a_save() {
        for kind in [0x00, 0x02, 0x08, 0x12, 0x1A] {
            let mut cartridge = cartridge(kind, 2);
            assert_eq!(cartridge.save_info(), None, "{kind:02X}");
            assert_eq!(cartridge.save(CARTRIDGE_SAVE), None, "{kind:02X}");
            assert_eq!(
                cartridge.load_save(CARTRIDGE_SAVE, &[]),
                Err(SaveError::UnknownId)
            );
        }
        // 時計だけのカセットもある。
        assert_eq!(cartridge(0x0F, 2).save_info().unwrap().size, 48);
    }

    #[test]
    fn reset_keeps_the_save() {
        let mut cartridge = cartridge(0x1B, 4);
        cartridge.write_rom(0x0000, 0x0A);
        cartridge.write_ram(0xA000, 0x42);
        cartridge.reset();
        assert_eq!(cartridge.read_ram(0xA000), 0xFF);
        cartridge.write_rom(0x0000, 0x0A);
        assert_eq!(cartridge.read_ram(0xA000), 0x42);
    }

    #[test]
    fn rejects_broken_and_unsupported_roms() {
        assert!(matches!(
            Cartridge::new(vec![0; 100]),
            Err(LoadError::Invalid(_))
        ));
        assert!(matches!(
            Cartridge::new(rom(0xFE, 2)),
            Err(LoadError::Unsupported(_))
        ));
    }
}
