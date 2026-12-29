//! カセットの待ち時間（WAITCNT）。

/// 1回の読み書きにかかるクロック数。`[続きでない, 続き]`。
type Cycles = [u32; 2];

pub struct Waits {
    control: u16,
    /// ROM の3つの範囲ごとの、16ビットの読み書き。
    rom: [Cycles; 3],
    save: u32,
}

impl Waits {
    pub fn new() -> Self {
        let mut waits = Self {
            control: 0,
            rom: [[0; 2]; 3],
            save: 0,
        };
        waits.write(0, 0xFFFF);
        waits
    }

    pub fn read(&self) -> u16 {
        self.control
    }

    pub fn write(&mut self, value: u16, mask: u16) {
        const FIRST: [u32; 4] = [4, 3, 2, 8];
        const SECOND: [u32; 3] = [2, 4, 8];

        self.control = (self.control & !mask | value & mask) & 0x5FFF;
        let first = |shift: u32| 1 + FIRST[usize::from(self.control >> shift & 3)];
        self.save = first(0);
        self.rom = std::array::from_fn(|index| {
            let shift = 2 + 3 * index as u32;
            let second = if self.control >> (shift + 2) & 1 != 0 {
                1
            } else {
                SECOND[index]
            };
            [first(shift), 1 + second]
        });
    }

    /// カセットの先読みを使うか。
    pub fn is_prefetch_enabled(&self) -> bool {
        self.control >> 14 & 1 != 0
    }

    /// ROM の `address` を16ビット読み書きする時間。
    pub fn rom(&self, address: u32, is_sequential: bool) -> u32 {
        self.rom[(address >> 25 & 3) as usize][usize::from(is_sequential)]
    }

    pub fn save(&self) -> u32 {
        self.save
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_selects_the_cycles() {
        const ROM: [u32; 3] = [0x0800_0000, 0x0A00_0000, 0x0C00_0000];
        let cycles = |waits: &Waits| {
            ROM.map(|address| [waits.rom(address, false), waits.rom(address, true)])
        };
        let mut waits = Waits::new();
        assert_eq!(cycles(&waits), [[5, 3], [5, 5], [5, 9]]);
        assert_eq!(waits.save(), 5);
        // 市販のカセットでよく使われる設定。
        waits.write(0x4317, 0xFFFF);
        assert_eq!(cycles(&waits), [[4, 2], [5, 5], [9, 9]]);
        assert_eq!(waits.save(), 9);
        assert!(waits.is_prefetch_enabled());
        // 上のバイトだけを書く。
        waits.write(0x0000, 0xFF00);
        assert_eq!(waits.read(), 0x0017);
    }
}
