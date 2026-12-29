//! カセットの中で、ROMとRAMのどこが見えるかを切り替える部品（MBC）。

const ROM_BANK_SIZE: usize = 0x4000;
const RAM_BANK_SIZE: usize = 0x2000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    RomOnly,
    Mbc1,
    Mbc2,
    /// `wide` は、ROMのバンク番号が8ビットある大容量版。
    Mbc3 {
        wide: bool,
    },
    /// `rumble` は、RAMのバンク番号の1ビットを振動に使う。
    Mbc5 {
        rumble: bool,
    },
    Mbc7,
}

/// A000〜BFFF に見えているもの。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum External {
    Nothing,
    /// RAMの先頭からの位置。RAMの大きさを超えることがある。
    Ram(usize),
    /// 時計の値の番号（0〜4）。
    Clock(usize),
    /// MBC7 のレジスタの番号（0〜15）。
    Register(u8),
}

#[derive(Default)]
pub struct Mapper {
    kind: Kind,
    ram_enabled: bool,
    rom_bank: u16,
    /// MBC1 では、ROMのバンク番号の上位にも使う。MBC3 では、8以上で時計を選ぶ。
    /// MBC7 では、2つめの許可に使う。
    ram_bank: u8,
    /// MBC1 だけで使う。
    advanced: bool,
    /// MBC3 で、時計の値を写す書き込みの直前の値。
    latch: bool,
}

impl Mapper {
    /// 電源を入れた直後の状態。
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            ram_enabled: kind == Kind::RomOnly,
            rom_bank: 1,
            ram_bank: 0,
            advanced: false,
            latch: false,
        }
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// 0000〜7FFF に見えている、ROMの先頭からの位置。ROMの大きさを超えることがある。
    pub fn rom_offset(&self, address: u16) -> usize {
        let upper = address >= 0x4000;
        let high = usize::from(self.ram_bank) << 5;
        let bank = match self.kind {
            Kind::Mbc1 if upper => high | usize::from(self.rom_bank),
            Kind::Mbc1 if self.advanced => high,
            _ if upper => usize::from(self.rom_bank),
            _ => 0,
        };
        bank * ROM_BANK_SIZE + usize::from(address) % ROM_BANK_SIZE
    }

    /// A000〜BFFF に見えているもの。
    pub fn external(&self, address: u16) -> External {
        if !self.ram_enabled {
            return External::Nothing;
        }
        let offset = usize::from(address) % RAM_BANK_SIZE;
        let bank = usize::from(self.ram_bank);
        match self.kind {
            Kind::RomOnly | Kind::Mbc2 => External::Ram(offset),
            Kind::Mbc1 if !self.advanced => External::Ram(offset),
            Kind::Mbc7 if self.ram_bank == 0x40 && address < 0xB000 => {
                External::Register((address >> 4 & 0x0F) as u8)
            }
            Kind::Mbc7 => External::Nothing,
            Kind::Mbc3 { .. } if bank > 0x0C => External::Nothing,
            Kind::Mbc3 { .. } if bank >= 0x08 => External::Clock(bank - 0x08),
            _ => External::Ram(bank * RAM_BANK_SIZE + offset),
        }
    }

    /// 0000〜7FFF への書き込み。時計の値を写すときに `true` を返す。
    pub fn write(&mut self, address: u16, value: u8) -> bool {
        let enables_ram = value & 0x0F == 0x0A;
        match self.kind {
            Kind::RomOnly => {}
            Kind::Mbc1 => match address >> 13 {
                0 => self.ram_enabled = enables_ram,
                1 => self.rom_bank = u16::from(value & 0x1F).max(1),
                2 => self.ram_bank = value & 0x03,
                _ => self.advanced = value & 1 != 0,
            },
            Kind::Mbc2 => match address {
                0x4000.. => {}
                _ if address & 0x0100 == 0 => self.ram_enabled = enables_ram,
                _ => self.rom_bank = u16::from(value & 0x0F).max(1),
            },
            Kind::Mbc3 { wide } => match address >> 13 {
                0 => self.ram_enabled = enables_ram,
                1 => {
                    let mask = if wide { 0xFF } else { 0x7F };
                    self.rom_bank = u16::from(value & mask).max(1);
                }
                2 => self.ram_bank = value & 0x0F,
                _ => {
                    let before = std::mem::replace(&mut self.latch, value & 1 != 0);
                    return !before && self.latch;
                }
            },
            Kind::Mbc5 { rumble } => match address >> 12 {
                // ほかの種類と違い、8ビット全部を見る。
                0 | 1 => self.ram_enabled = value == 0x0A,
                // 0番のバンクも、そのまま選べる。
                2 => self.rom_bank = self.rom_bank & 0x100 | u16::from(value),
                3 => self.rom_bank = self.rom_bank & 0xFF | u16::from(value & 1) << 8,
                4 | 5 => self.ram_bank = value & if rumble { 0x07 } else { 0x0F },
                _ => {}
            },
            Kind::Mbc7 => match address >> 13 {
                0 => self.ram_enabled = enables_ram,
                // 0番のバンクも、そのまま選べる。
                1 => self.rom_bank = u16::from(value),
                2 => self.ram_bank = value,
                _ => {}
            },
        }
        false
    }
}
