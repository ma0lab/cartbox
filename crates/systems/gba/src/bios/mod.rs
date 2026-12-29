//! 互換BIOS。中身は `bios.s` にあり、`tools/build-gba-bios.sh` で組み立てる。

pub const BIOS_SIZE: usize = 0x4000;
pub const BIOS: &[u8; BIOS_SIZE] = include_bytes!("bios.bin");

/// ふつうに動かすと見えない、レジスタへの書き込みを確かめる。ほかは tests/bios.rs にある。
#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::{Bus, Cpu, Timing};
    use crate::memory::{load, store};

    const RETURN: u32 = 0x100;
    /// 終わらないときに打ち切る命令数。
    const MAX_STEPS: u32 = 1 << 20;

    /// レジスタも、ただのメモリに見える外側。
    struct FlatBus {
        registers: [u8; 0x400],
        memory: Vec<u8>,
        /// 16ビットの書き込み。
        halves: Vec<u16>,
    }

    impl FlatBus {
        fn place(&mut self, address: u32) -> (&mut [u8], usize) {
            match address >> 24 {
                0x04 => (&mut self.registers, address as usize & 0x3FF),
                _ => (&mut self.memory, address as usize & 0x7FFF),
            }
        }

        fn read(&mut self, address: u32, size: u32) -> u32 {
            let (memory, offset) = self.place(address);
            load(memory, offset, size)
        }

        fn write(&mut self, address: u32, size: u32, value: u32) {
            let (memory, offset) = self.place(address);
            store(memory, offset, size, value);
        }
    }

    impl Bus for FlatBus {
        fn fetch16(&mut self, _: u32, _: Timing) -> u16 {
            unreachable!()
        }
        fn fetch32(&mut self, address: u32, _: Timing) -> u32 {
            load(BIOS, address as usize, 4)
        }
        fn read8(&mut self, address: u32, _: Timing) -> u8 {
            self.read(address, 1) as u8
        }
        fn read16(&mut self, address: u32, _: Timing) -> u16 {
            self.read(address, 2) as u16
        }
        fn read32(&mut self, address: u32, _: Timing) -> u32 {
            self.read(address, 4)
        }
        fn write8(&mut self, address: u32, value: u8, _: Timing) {
            self.write(address, 1, value.into());
        }
        fn write16(&mut self, address: u32, value: u16, _: Timing) {
            self.halves.push(value);
            self.write(address, 2, value.into());
        }
        fn write32(&mut self, address: u32, value: u32, _: Timing) {
            self.write(address, 4, value);
        }
        fn idle(&mut self, _: u32) {}
        fn has_interrupt(&self) -> bool {
            false
        }
    }

    /// レジスタを `fill` で埋めて、`number` の機能を、番地の表から直接呼ぶ。
    fn call(number: usize, argument: u32, fill: impl Fn(&mut FlatBus)) -> FlatBus {
        let mut bus = FlatBus {
            registers: [0xFF; 0x400],
            memory: vec![0; 0x8000],
            halves: Vec::new(),
        };
        fill(&mut bus);
        let mut cpu = Cpu::after_boot();
        cpu.regs.r[0] = argument;
        cpu.regs.r[14] = RETURN;
        cpu.start(&mut bus, load(BIOS, 0x200 + 4 * number, 4));
        for _ in 0..MAX_STEPS {
            if cpu.regs.r[15] == RETURN + 8 {
                return bus;
            }
            cpu.step(&mut bus);
        }
        panic!("終わらない");
    }

    #[test]
    fn sound_bias_moves_step_by_step() {
        for (bias, level, last) in [
            (0xC000, 1, 0xC200),
            (0xC200, 0, 0xC000),
            (0x43FE, 7, 0x4200),
            (0x0200, 1, 0x0200),
        ] {
            let bus = call(0x19, level, |bus| bus.write(0x0400_0088, 2, bias));
            let mut previous = bias as u16;
            for value in bus.halves {
                assert_eq!(value.abs_diff(previous), 2);
                previous = value;
            }
            assert_eq!(previous, last);
        }
    }

    #[test]
    fn halt_and_stop_write_different_values() {
        for (number, value) in [(0x02, 0x00), (0x03, 0x80)] {
            assert_eq!(call(number, 0, |_| {}).registers[0x301], value);
        }
    }

    #[test]
    fn registers_are_reset_by_the_flags() {
        // 初めの値が0ではないもの
        let special = [
            (0x000, 0x0080),
            (0x020, 0x0100),
            (0x026, 0x0100),
            (0x030, 0x0100),
            (0x036, 0x0100),
            (0x088, 0x0200),
            (0x134, 0x8000),
            // 1を書いて、要求を消す。
            (0x202, 0xFFFF),
        ];
        for (flag, ranges) in [
            (
                0x80,
                &[0x004..0x058, 0x0B0..0x0E0, 0x100..0x110, 0x200..0x20C][..],
            ),
            (0x40, &[0x060..0x08A, 0x090..0x0A0]),
            (
                0x20,
                &[0x120..0x12C, 0x134..0x136, 0x140..0x142, 0x150..0x15C],
            ),
        ] {
            let mut bus = call(0x01, flag, |_| {});
            for offset in (0..0x400).step_by(2) {
                let is_reset = offset == 0 || ranges.iter().any(|range| range.contains(&offset));
                let first = special.iter().find(|(place, _)| *place == offset);
                let value = bus.read(0x0400_0000 + offset, 2);
                if is_reset {
                    assert_eq!(value, first.map_or(0, |first| first.1), "{offset:X}");
                } else if value != 0xFFFF {
                    // 使われていない番地は、巻き込んでもよい。
                    assert!(
                        matches!(offset, 0x08A..0x090 | 0x136 | 0x142),
                        "{flag:X} {offset:X}"
                    );
                }
            }
        }
    }
}
