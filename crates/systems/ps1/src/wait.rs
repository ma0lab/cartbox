//! メモリの設定と、外側の装置の待ち時間。

/// 設定で待ち時間が変わる装置。値は、設定のレジスタの番号。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Device {
    Expansion1 = 2,
    Expansion3 = 3,
    Bios = 4,
    Sound = 5,
    Disc = 6,
    Expansion2 = 7,
}

const DEVICES: [Device; 6] = [
    Device::Expansion1,
    Device::Expansion3,
    Device::Bios,
    Device::Sound,
    Device::Disc,
    Device::Expansion2,
];

const REGISTERS: usize = 9;
/// 全部の装置で使う、付け足しの時間。
const COMMON: usize = 8;
/// 本体の BIOS が、起動のときに入れる値。
const DEFAULTS: [u32; REGISTERS] = [
    0x1F00_0000,
    0x1F80_2000,
    0x0013_243F,
    0x0000_3022,
    0x0013_243F,
    0x2009_31E1,
    0x0002_0843,
    0x0007_0777,
    0x0003_1125,
];
/// メインメモリの設定の、本体の BIOS が入れる値。2MBが、4回くり返して見える。
const DEFAULT_RAM: u32 = 0xB88;

const MEGABYTE: u32 = 1 << 20;

/// 1回の読み書きにかかるクロック数。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Cycles {
    /// 一度に読み書きできるバイト数。
    width: u32,
    first: u32,
    /// 続けて読み書きする、2回目から。
    next: u32,
}

impl Cycles {
    /// `delay` は、設定のうちの、読むときか書くときの待ち時間。
    fn new(delay: u32, control: u32, common: u32) -> Self {
        let extra = |index: u32| {
            if control >> (8 + index) & 1 != 0 {
                common >> (4 * index) & 0xF
            } else {
                0
            }
        };
        let (recovery, floating, strobe) = (extra(0), extra(2), extra(3));
        Self {
            width: 1 + (control >> 12 & 1),
            // 実機で測った時間に合わせた。
            first: (delay + 3 + floating.max(1)).max(strobe + 6),
            next: (delay + 2 + recovery + floating).max(strobe + 2),
        }
    }

    fn of(self, bytes: u32) -> u32 {
        self.first + (bytes.div_ceil(self.width) - 1) * self.next
    }
}

pub struct Waits {
    registers: [u32; REGISTERS],
    ram: u32,
    /// 装置ごとの、読むときと書くときの時間。
    cycles: [[Cycles; 2]; DEVICES.len()],
}

impl Default for Waits {
    fn default() -> Self {
        let mut waits = Self {
            registers: DEFAULTS,
            ram: DEFAULT_RAM,
            cycles: Default::default(),
        };
        waits.update();
        waits
    }
}

impl Waits {
    fn update(&mut self) {
        let common = self.registers[COMMON];
        self.cycles = DEVICES.map(|device| {
            let control = self.registers[device as usize];
            [control >> 4, control].map(|delay| Cycles::new(delay & 0xF, control, common))
        });
    }

    /// `address` は、設定の並びの先頭からのずれ。
    pub fn read(&self, address: u32) -> u32 {
        self.registers[address as usize / 4]
    }

    pub fn write(&mut self, address: u32, value: u32) {
        let index = address as usize / 4;
        self.registers[index] = match index {
            0 | 1 => 0x1F00_0000 | value & 0xFF_FFFF,
            COMMON => value & 0xF_FFFF,
            _ => value & 0xAF1F_FFFF,
        };
        self.update();
    }

    pub fn ram(&self) -> u32 {
        self.ram
    }

    pub fn set_ram(&mut self, value: u32) {
        self.ram = value;
    }

    /// メインメモリとして使える番地の終わり。
    pub fn ram_end(&self) -> u32 {
        let bank = |bit: u32| MEGABYTE << (2 * (self.ram >> bit & 1) + (self.ram >> 11 & 1));
        let second = if self.ram >> 10 & 1 != 0 { bank(8) } else { 0 };
        bank(9) + second
    }

    /// 装置に割り当てられている大きさ。
    pub fn window(&self, device: Device) -> u32 {
        1 << (self.registers[device as usize] >> 16 & 0x1F)
    }

    /// `bytes` バイトを読むか書くのにかかるクロック数。
    pub fn cycles(&self, device: Device, bytes: u32, is_write: bool) -> u32 {
        self.cycles[device as usize - DEVICES[0] as usize][usize::from(is_write)].of(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ps1-tests の cpu/access-time で、実機が出した時間。
    #[test]
    fn default_settings_match_the_console() {
        let waits = Waits::default();
        for (device, expected) in [
            (Device::Expansion1, [7, 13, 25]),
            (Device::Expansion2, [11, 26, 56]),
            (Device::Expansion3, [6, 6, 10]),
            (Device::Bios, [7, 13, 25]),
            (Device::Disc, [8, 14, 26]),
            (Device::Sound, [18, 18, 39]),
        ] {
            let actual = [1, 2, 4].map(|bytes| waits.cycles(device, bytes, false));
            assert_eq!(actual, expected, "{device:?}");
        }
    }

    #[test]
    fn ram_size_follows_the_setting() {
        let mut waits = Waits::default();
        for (setting, megabytes) in [
            (0x000, 1),
            (0xB88, 8),
            (0x888, 2),
            (0xC80, 4),
            (0x400, 2),
            (0xF00, 16),
        ] {
            waits.set_ram(setting);
            assert_eq!(waits.ram_end(), megabytes * MEGABYTE, "{setting:#x}");
        }
    }
}
