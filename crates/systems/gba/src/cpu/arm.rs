//! ARM（32ビット）の命令。

use super::alu::{Shift, add, multiply_cycles};
use super::memory::{BlockTransfer, Load, Size};
use super::registers::{FLAG_C, FLAG_N, FLAG_V, FLAG_Z, MODE_MASK, Mode};
use super::{Bus, Cpu};

/// `opcode` の `shift` から4ビットの、レジスタの番号。
fn register(opcode: u32, shift: u32) -> usize {
    (opcode >> shift & 0xF) as usize
}

fn bit(opcode: u32, index: u32) -> bool {
    opcode >> index & 1 != 0
}

/// ビット22で選ぶ、読み書きの大きさ。
fn byte_or_word(opcode: u32) -> Size {
    if bit(opcode, 22) {
        Size::Byte
    } else {
        Size::Word
    }
}

impl Cpu {
    pub(super) fn execute_arm(&mut self, bus: &mut impl Bus, opcode: u32) {
        match opcode >> 25 & 7 {
            0b000 if opcode & 0x0FFF_FFF0 == 0x012F_FF10 => {
                self.branch_exchange(bus, self.regs.r[register(opcode, 0)]);
            }
            0b000 if opcode & 0x90 == 0x90 => match opcode >> 5 & 3 {
                0 => self.multiply_or_swap(bus, opcode),
                _ => self.transfer_half(bus, opcode),
            },
            0b000 | 0b001 if opcode & 0x0190_0000 == 0x0100_0000 => {
                self.transfer_psr(bus, opcode);
            }
            0b000 | 0b001 => self.process_data(bus, opcode),
            0b011 if bit(opcode, 4) => self.undefined(bus),
            0b010 | 0b011 => self.transfer_single(bus, opcode),
            0b100 => self.transfer_block(
                bus,
                &BlockTransfer {
                    base: register(opcode, 16),
                    list: opcode & 0xFFFF,
                    is_load: bit(opcode, 20),
                    is_up: bit(opcode, 23),
                    is_pre: bit(opcode, 24),
                    writes_back: bit(opcode, 21),
                    is_user: bit(opcode, 22),
                },
            ),
            0b101 => {
                if bit(opcode, 24) {
                    self.regs.r[14] = self.regs.r[15].wrapping_sub(4);
                }
                // 24ビットの符号つきの値を、4倍する。
                let offset = (opcode << 8).cast_signed() >> 6;
                self.jump(bus, self.regs.r[15].wrapping_add_signed(offset));
            }
            0b111 if bit(opcode, 24) => self.software_interrupt(bus),
            0b111 if opcode & 0x0F00_0F10 == 0x0E00_0E10 => self.transfer_cp14(bus, opcode),
            // CP14 のレジスタの読み書きのほかは、コプロセッサーの命令は例外になる。
            _ => self.undefined(bus),
        }
    }

    fn process_data(&mut self, bus: &mut impl Bus, opcode: u32) {
        let carry = self.regs.has_flag(FLAG_C);
        let mut pc_offset = 0;
        let (operand, shifter_carry) = if bit(opcode, 25) {
            let amount = opcode >> 7 & 0x1E;
            Shift::RotateRight.by_register(opcode & 0xFF, amount, carry)
        } else {
            let shift = Shift::from_bits(opcode >> 5);
            if bit(opcode, 4) {
                // ずらす量を読むのに1サイクル使い、その間に R15 が進む。
                let amount = self.regs.r[register(opcode, 8)] & 0xFF;
                self.internal_cycles(bus, 1);
                pc_offset = 4;
                let value = self.read_with_pc(register(opcode, 0), pc_offset);
                shift.by_register(value, amount, carry)
            } else {
                let value = self.regs.r[register(opcode, 0)];
                shift.by_immediate(value, opcode >> 7 & 0x1F, carry)
            }
        };
        let left = self.read_with_pc(register(opcode, 16), pc_offset);

        let operation = opcode >> 21 & 0xF;
        let arithmetic = match operation {
            0x2 | 0xA => Some(add(left, !operand, true)),
            0x3 => Some(add(operand, !left, true)),
            0x4 | 0xB => Some(add(left, operand, false)),
            0x5 => Some(add(left, operand, carry)),
            0x6 => Some(add(left, !operand, carry)),
            0x7 => Some(add(operand, !left, carry)),
            _ => None,
        };
        let result = match operation {
            0x0 | 0x8 => left & operand,
            0x1 | 0x9 => left ^ operand,
            0xC => left | operand,
            0xD => operand,
            0xE => left & !operand,
            0xF => !operand,
            _ => arithmetic.map_or(0, |(result, _, _)| result),
        };

        let target = register(opcode, 12);
        if bit(opcode, 20) {
            // 例外から戻る命令。SPSR の無いモードでは、ふつうにフラグを変える。
            if let Some(spsr) = self.regs.spsr()
                && target == 15
            {
                self.regs.set_cpsr(spsr);
            } else {
                self.regs.set_nz(result);
                if let Some((_, carry, overflow)) = arithmetic {
                    self.regs.set_carry(carry);
                    self.regs.set_overflow(overflow);
                } else {
                    self.regs.set_carry(shifter_carry);
                }
            }
        }
        // 8〜B は、比べるだけで、結果を残さない。
        if !(0x8..=0xB).contains(&operation) {
            self.write_register(bus, target, result);
        }
    }

    fn read_with_pc(&self, index: usize, pc_offset: u32) -> u32 {
        let value = self.regs.r[index];
        if index == 15 {
            value.wrapping_add(pc_offset)
        } else {
            value
        }
    }

    fn transfer_psr(&mut self, bus: &mut impl Bus, opcode: u32) {
        let uses_spsr = bit(opcode, 22);
        let is_write = bit(opcode, 21);
        let is_immediate = bit(opcode, 25);
        if !is_immediate && opcode & 0xF0 != 0 || is_immediate && !is_write {
            return self.undefined(bus);
        }
        if !is_write {
            let cpsr = self.regs.cpsr();
            let value = if uses_spsr {
                self.regs.spsr().unwrap_or(cpsr)
            } else {
                cpsr
            };
            return self.write_register(bus, register(opcode, 12), value);
        }

        let value = if is_immediate {
            (opcode & 0xFF).rotate_right(opcode >> 7 & 0x1E)
        } else {
            self.regs.r[register(opcode, 0)]
        };
        // ビット16〜19が、1バイトずつの、書くかどうか。
        let mut mask = (0..4)
            .filter(|index| bit(opcode, 16 + index))
            .fold(0, |mask, index| mask | 0xFF << (8 * index));
        if uses_spsr {
            if let Some(spsr) = self.regs.spsr() {
                self.regs.set_spsr(spsr & !mask | value & mask);
            }
        } else {
            if self.regs.cpsr() & MODE_MASK == Mode::User as u32 {
                // ユーザーモードで変えられるのは、フラグだけ。
                mask &= 0xFF00_0000;
            }
            self.regs.set_cpsr(self.regs.cpsr() & !mask | value & mask);
        }
    }

    /// CP14 のレジスタの読み書き。書いても何も起きず、読むと、先に読んだ命令が返る。
    fn transfer_cp14(&mut self, bus: &mut impl Bus, opcode: u32) {
        if !bit(opcode, 20) {
            return self.internal_cycles(bus, 1);
        }
        self.internal_cycles(bus, 2);
        let value = self.pipeline[1];
        match register(opcode, 12) {
            // R15 には入れず、フラグだけを変える。
            15 => {
                let flags = FLAG_N | FLAG_Z | FLAG_C | FLAG_V;
                self.regs
                    .set_cpsr(self.regs.cpsr() & !flags | value & flags);
            }
            target => self.regs.r[target] = value,
        }
    }

    fn multiply_or_swap(&mut self, bus: &mut impl Bus, opcode: u32) {
        match opcode >> 20 & 0xFF {
            0x00..=0x03 => self.multiply(bus, opcode),
            0x08..=0x0F => self.multiply_long(bus, opcode),
            0x10 | 0x14 => self.swap(
                bus,
                byte_or_word(opcode),
                self.regs.r[register(opcode, 16)],
                self.regs.r[register(opcode, 0)],
                register(opcode, 12),
            ),
            _ => self.undefined(bus),
        }
    }

    fn multiply(&mut self, bus: &mut impl Bus, opcode: u32) {
        let multiplier = self.regs.r[register(opcode, 8)];
        let mut result = self.regs.r[register(opcode, 0)].wrapping_mul(multiplier);
        let mut cycles = multiply_cycles(multiplier, true);
        if bit(opcode, 21) {
            result = result.wrapping_add(self.regs.r[register(opcode, 12)]);
            cycles += 1;
        }
        self.internal_cycles(bus, cycles);
        if bit(opcode, 20) {
            self.regs.set_nz(result);
        }
        self.write_register(bus, register(opcode, 16), result);
    }

    fn multiply_long(&mut self, bus: &mut impl Bus, opcode: u32) {
        let left = self.regs.r[register(opcode, 0)];
        let right = self.regs.r[register(opcode, 8)];
        let (low, high) = (register(opcode, 12), register(opcode, 16));
        let is_signed = bit(opcode, 22);
        let mut result = if is_signed {
            (i64::from(left.cast_signed()) * i64::from(right.cast_signed())).cast_unsigned()
        } else {
            u64::from(left) * u64::from(right)
        };
        let mut cycles = multiply_cycles(right, is_signed) + 1;
        if bit(opcode, 21) {
            let sum = u64::from(self.regs.r[high]) << 32 | u64::from(self.regs.r[low]);
            result = result.wrapping_add(sum);
            cycles += 1;
        }
        self.internal_cycles(bus, cycles);
        if bit(opcode, 20) {
            // N は64ビットの一番上、Z は64ビット全体で決まる。
            self.regs
                .set_nz((result >> 32) as u32 | u32::from(result as u32 != 0));
        }
        self.write_register(bus, low, result as u32);
        self.write_register(bus, high, (result >> 32) as u32);
    }

    /// 1つのレジスタの、32ビットか8ビットの読み書き。
    fn transfer_single(&mut self, bus: &mut impl Bus, opcode: u32) {
        let offset = if bit(opcode, 25) {
            let shift = Shift::from_bits(opcode >> 5);
            let value = self.regs.r[register(opcode, 0)];
            let carry = self.regs.has_flag(FLAG_C);
            shift.by_immediate(value, opcode >> 7 & 0x1F, carry).0
        } else {
            opcode & 0xFFF
        };
        let size = byte_or_word(opcode);
        self.transfer(bus, opcode, offset, Load::Unsigned(size), size);
    }

    /// 1つのレジスタの、16ビットか符号つきの読み書き。
    fn transfer_half(&mut self, bus: &mut impl Bus, opcode: u32) {
        let offset = if bit(opcode, 22) {
            opcode >> 4 & 0xF0 | opcode & 0xF
        } else {
            self.regs.r[register(opcode, 0)]
        };
        let load = match opcode >> 5 & 3 {
            1 => Load::Unsigned(Size::Half),
            // 書く側の符号つきは、あとの世代の CPU の命令。
            _ if !bit(opcode, 20) => return self.undefined(bus),
            2 => Load::SignedByte,
            _ => Load::SignedHalf,
        };
        self.transfer(bus, opcode, offset, load, Size::Half);
    }

    fn transfer(&mut self, bus: &mut impl Bus, opcode: u32, offset: u32, load: Load, store: Size) {
        let (base, target) = (register(opcode, 16), register(opcode, 12));
        let is_pre = bit(opcode, 24);
        let old = self.regs.r[base];
        let moved = if bit(opcode, 23) {
            old.wrapping_add(offset)
        } else {
            old.wrapping_sub(offset)
        };
        let address = if is_pre { moved } else { old };
        // 後から動かすときは、いつも書き戻す。R15 への書き戻しは、動きが決まっていないので、何もしない。
        let writes_back = (!is_pre || bit(opcode, 21)) && base != 15;

        if bit(opcode, 20) {
            if writes_back {
                self.regs.r[base] = moved;
            }
            // 同じレジスタなら、読んだ値が残る。
            self.load(bus, load, address, target);
        } else {
            let value = self.read_with_pc(target, 4);
            self.store(bus, store, address, value);
            if writes_back {
                self.regs.r[base] = moved;
            }
        }
    }
}
