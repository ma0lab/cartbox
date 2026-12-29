//! 命令の実行。

use super::alu::{FLAG_C, FLAG_Z};
use super::{Bus, Cpu, Mode};

impl Cpu {
    pub(super) fn execute(&mut self, bus: &mut impl Bus, opcode: u8) {
        // 命令のビット3〜5。レジスタや計算の番号になる。
        let middle = opcode >> 3 & 7;
        match opcode {
            0x00 => {}
            0x10 => self.stop(bus),
            0x76 => self.halt(bus),

            // 8ビットの転送
            0x40..=0x7F => {
                let value = self.read_operand(bus, opcode);
                self.write_operand(bus, middle, value);
            }
            0x06 | 0x0E | 0x16 | 0x1E | 0x26 | 0x2E | 0x36 | 0x3E => {
                let value = self.fetch(bus);
                self.write_operand(bus, middle, value);
            }
            0x02 | 0x12 | 0x22 | 0x32 => {
                let address = self.indirect_address(opcode);
                bus.write(address, self.regs.a);
            }
            0x0A | 0x1A | 0x2A | 0x3A => {
                let address = self.indirect_address(opcode);
                self.regs.a = bus.read(address);
            }
            0xE0 => {
                let offset = self.fetch(bus);
                bus.write(0xFF00 | u16::from(offset), self.regs.a);
            }
            0xF0 => {
                let offset = self.fetch(bus);
                self.regs.a = bus.read(0xFF00 | u16::from(offset));
            }
            0xE2 => bus.write(0xFF00 | u16::from(self.regs.c), self.regs.a),
            0xF2 => self.regs.a = bus.read(0xFF00 | u16::from(self.regs.c)),
            0xEA => {
                let address = self.fetch16(bus);
                bus.write(address, self.regs.a);
            }
            0xFA => {
                let address = self.fetch16(bus);
                self.regs.a = bus.read(address);
            }

            // 16ビットの転送
            0x01 | 0x11 | 0x21 | 0x31 => {
                let value = self.fetch16(bus);
                self.set_pair(opcode, value);
            }
            0x08 => {
                let address = self.fetch16(bus);
                let [low, high] = self.regs.sp.to_le_bytes();
                bus.write(address, low);
                bus.write(address.wrapping_add(1), high);
            }
            0xF8 => {
                let offset = self.fetch(bus);
                let value = self.sp_plus(offset);
                self.set_hl(value);
                bus.idle();
            }
            0xF9 => {
                self.regs.sp = self.hl();
                bus.idle();
            }
            0xC1 | 0xD1 | 0xE1 => {
                let value = self.pop(bus);
                self.set_pair(opcode, value);
            }
            0xF1 => {
                let [a, f] = self.pop(bus).to_be_bytes();
                self.regs.a = a;
                self.regs.f = f & 0xF0;
            }
            0xC5 | 0xD5 | 0xE5 => {
                bus.idle();
                let value = self.pair(opcode);
                self.push(bus, value);
            }
            0xF5 => {
                bus.idle();
                self.push(bus, u16::from_be_bytes([self.regs.a, self.regs.f]));
            }

            // 計算
            0x80..=0xBF => {
                let value = self.read_operand(bus, opcode);
                self.alu(middle, value);
            }
            0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => {
                let value = self.fetch(bus);
                self.alu(middle, value);
            }
            0x04 | 0x0C | 0x14 | 0x1C | 0x24 | 0x2C | 0x34 | 0x3C => {
                let value = self.read_operand(bus, middle);
                let result = self.increment(value);
                self.write_operand(bus, middle, result);
            }
            0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D => {
                let value = self.read_operand(bus, middle);
                let result = self.decrement(value);
                self.write_operand(bus, middle, result);
            }
            0x03 | 0x13 | 0x23 | 0x33 => {
                self.set_pair(opcode, self.pair(opcode).wrapping_add(1));
                bus.idle();
            }
            0x0B | 0x1B | 0x2B | 0x3B => {
                self.set_pair(opcode, self.pair(opcode).wrapping_sub(1));
                bus.idle();
            }
            0x09 | 0x19 | 0x29 | 0x39 => {
                self.add_hl(self.pair(opcode));
                bus.idle();
            }
            0xE8 => {
                let offset = self.fetch(bus);
                self.regs.sp = self.sp_plus(offset);
                bus.idle();
                bus.idle();
            }
            0x07 | 0x0F | 0x17 | 0x1F => {
                self.regs.a = self.shift(middle, self.regs.a);
                self.regs.f &= !FLAG_Z;
            }
            0x27 => self.decimal_adjust(),
            0x2F => {
                self.regs.a = !self.regs.a;
                self.set_flags(self.flag(FLAG_Z), true, true, self.flag(FLAG_C));
            }
            0x37 => self.set_flags(self.flag(FLAG_Z), false, false, true),
            0x3F => self.set_flags(self.flag(FLAG_Z), false, false, !self.flag(FLAG_C)),
            0xCB => {
                let opcode = self.fetch(bus);
                self.execute_cb(bus, opcode);
            }

            // 分岐
            0x18 => self.jump_relative(bus, true),
            0x20 | 0x28 | 0x30 | 0x38 => self.jump_relative(bus, self.condition(opcode)),
            0xC3 => self.jump(bus, true),
            0xC2 | 0xCA | 0xD2 | 0xDA => self.jump(bus, self.condition(opcode)),
            0xE9 => self.regs.pc = self.hl(),
            0xCD => self.call(bus, true),
            0xC4 | 0xCC | 0xD4 | 0xDC => self.call(bus, self.condition(opcode)),
            0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF => {
                bus.idle();
                self.push(bus, self.regs.pc);
                self.regs.pc = u16::from(opcode & 0x38);
            }
            0xC9 => self.ret(bus),
            0xC0 | 0xC8 | 0xD0 | 0xD8 => {
                bus.idle();
                if self.condition(opcode) {
                    self.ret(bus);
                }
            }
            0xD9 => {
                self.ret(bus);
                self.ime = true;
            }

            // 割り込み
            0xF3 => self.ime = false,
            0xFB => self.ime_scheduled = true,

            0xD3 | 0xDB | 0xDD | 0xE3 | 0xE4 | 0xEB | 0xEC | 0xED | 0xF4 | 0xFC | 0xFD => {
                self.mode = Mode::Locked;
            }
        }
    }

    fn execute_cb(&mut self, bus: &mut impl Bus, opcode: u8) {
        let middle = opcode >> 3 & 7;
        let value = self.read_operand(bus, opcode);
        let result = match opcode >> 6 {
            0 => self.shift(middle, value),
            1 => {
                let zero = value & 1 << middle == 0;
                self.set_flags(zero, false, true, self.flag(FLAG_C));
                return;
            }
            2 => value & !(1 << middle),
            _ => value | 1 << middle,
        };
        self.write_operand(bus, opcode, result);
    }

    fn jump_relative(&mut self, bus: &mut impl Bus, taken: bool) {
        let offset = self.fetch(bus) as i8;
        if taken {
            self.regs.pc = self.regs.pc.wrapping_add_signed(i16::from(offset));
            bus.idle();
        }
    }

    fn jump(&mut self, bus: &mut impl Bus, taken: bool) {
        let address = self.fetch16(bus);
        if taken {
            self.regs.pc = address;
            bus.idle();
        }
    }

    fn call(&mut self, bus: &mut impl Bus, taken: bool) {
        let address = self.fetch16(bus);
        if taken {
            bus.idle();
            self.push(bus, self.regs.pc);
            self.regs.pc = address;
        }
    }

    fn ret(&mut self, bus: &mut impl Bus) {
        self.regs.pc = self.pop(bus);
        bus.idle();
    }

    /// 命令のビット3〜4で決まる条件（NZ・Z・NC・C）。
    fn condition(&self, opcode: u8) -> bool {
        match opcode >> 3 & 3 {
            0 => !self.flag(FLAG_Z),
            1 => self.flag(FLAG_Z),
            2 => !self.flag(FLAG_C),
            _ => self.flag(FLAG_C),
        }
    }

    /// 下位3ビットで選ぶ値。6は HL の指すメモリ。
    fn read_operand(&mut self, bus: &mut impl Bus, index: u8) -> u8 {
        match index & 7 {
            0 => self.regs.b,
            1 => self.regs.c,
            2 => self.regs.d,
            3 => self.regs.e,
            4 => self.regs.h,
            5 => self.regs.l,
            6 => bus.read(self.hl()),
            _ => self.regs.a,
        }
    }

    fn write_operand(&mut self, bus: &mut impl Bus, index: u8, value: u8) {
        match index & 7 {
            0 => self.regs.b = value,
            1 => self.regs.c = value,
            2 => self.regs.d = value,
            3 => self.regs.e = value,
            4 => self.regs.h = value,
            5 => self.regs.l = value,
            6 => bus.write(self.hl(), value),
            _ => self.regs.a = value,
        }
    }

    /// 命令のビット4〜5で選ぶ、16ビットの組（BC・DE・HL・SP）。
    fn pair(&self, opcode: u8) -> u16 {
        match opcode >> 4 & 3 {
            0 => self.bc(),
            1 => self.de(),
            2 => self.hl(),
            _ => self.regs.sp,
        }
    }

    fn set_pair(&mut self, opcode: u8, value: u16) {
        let [high, low] = value.to_be_bytes();
        match opcode >> 4 & 3 {
            0 => (self.regs.b, self.regs.c) = (high, low),
            1 => (self.regs.d, self.regs.e) = (high, low),
            2 => (self.regs.h, self.regs.l) = (high, low),
            _ => self.regs.sp = value,
        }
    }

    /// 命令のビット4〜5で選ぶ番地（BC・DE・HL を使って+1・HL を使って-1）。
    fn indirect_address(&mut self, opcode: u8) -> u16 {
        let hl = self.hl();
        match opcode >> 4 & 3 {
            0 => return self.bc(),
            1 => return self.de(),
            2 => self.set_hl(hl.wrapping_add(1)),
            _ => self.set_hl(hl.wrapping_sub(1)),
        }
        hl
    }
}
