//! Thumb（16ビット）の命令。

use super::alu::{Shift, add, multiply_cycles};
use super::memory::{BlockTransfer, Load, Size};
use super::registers::FLAG_C;
use super::{Bus, Cpu};

/// `opcode` の `shift` から3ビットの、レジスタの番号。
fn register(opcode: u16, shift: u32) -> usize {
    usize::from(opcode >> shift & 7)
}

fn bit(opcode: u16, index: u32) -> bool {
    opcode >> index & 1 != 0
}

const SP: usize = 13;
const LR: usize = 14;
const PC: usize = 15;

impl Cpu {
    pub(super) fn execute_thumb(&mut self, bus: &mut impl Bus, opcode: u16) {
        let byte = u32::from(opcode & 0xFF);
        let high_target = register(opcode, 8);
        match opcode >> 12 {
            0x0 | 0x1 if opcode >> 11 != 3 => self.shift_by_immediate(opcode),
            0x1 => {
                let operand = match register(opcode, 6) {
                    value if bit(opcode, 10) => value as u32,
                    index => self.regs.r[index],
                };
                let left = self.regs.r[register(opcode, 3)];
                self.regs.r[register(opcode, 0)] =
                    self.add_or_subtract(left, operand, bit(opcode, 9));
            }
            0x2 if !bit(opcode, 11) => {
                self.regs.r[high_target] = byte;
                self.regs.set_nz(byte);
            }
            0x2 => {
                self.add_or_subtract(self.regs.r[high_target], byte, true);
            }
            0x3 => {
                let left = self.regs.r[high_target];
                self.regs.r[high_target] = self.add_or_subtract(left, byte, bit(opcode, 11));
            }
            0x4 => match opcode >> 10 & 3 {
                0 => self.process_registers(bus, opcode),
                1 => self.use_high_registers(bus, opcode),
                _ => {
                    let address = self.aligned_pc().wrapping_add(byte << 2);
                    self.load(bus, Load::Unsigned(Size::Word), address, high_target);
                }
            },
            0x5 => self.transfer_with_register(bus, opcode),
            0x6..=0x8 => {
                let offset = u32::from(opcode >> 6 & 0x1F);
                let (size, scale) = match opcode >> 12 {
                    0x6 => (Size::Word, 2),
                    0x7 => (Size::Byte, 0),
                    _ => (Size::Half, 1),
                };
                let address = self.regs.r[register(opcode, 3)].wrapping_add(offset << scale);
                self.load_or_store(bus, bit(opcode, 11), size, address, register(opcode, 0));
            }
            0x9 => {
                let address = self.regs.r[SP].wrapping_add(byte << 2);
                self.load_or_store(bus, bit(opcode, 11), Size::Word, address, high_target);
            }
            0xA => {
                let base = if bit(opcode, 11) {
                    self.regs.r[SP]
                } else {
                    self.aligned_pc()
                };
                self.regs.r[high_target] = base.wrapping_add(byte << 2);
            }
            0xB => match opcode >> 8 & 0xF {
                0x0 => {
                    let offset = (byte & 0x7F) << 2;
                    let sp = self.regs.r[SP];
                    self.regs.r[SP] = if bit(opcode, 7) {
                        sp.wrapping_sub(offset)
                    } else {
                        sp.wrapping_add(offset)
                    };
                }
                0x4 | 0x5 | 0xC | 0xD => self.push_or_pop(bus, opcode),
                _ => self.undefined(bus),
            },
            0xC => self.transfer_block(
                bus,
                &BlockTransfer {
                    base: high_target,
                    list: byte,
                    is_load: bit(opcode, 11),
                    is_up: true,
                    is_pre: false,
                    writes_back: true,
                    is_user: false,
                },
            ),
            0xD => match u32::from(opcode >> 8 & 0xF) {
                0xE => self.undefined(bus),
                0xF => self.software_interrupt(bus),
                condition if self.is_met(condition) => {
                    let offset = i32::from((opcode as u8).cast_signed()) << 1;
                    self.jump(bus, self.regs.r[PC].wrapping_add_signed(offset));
                }
                _ => {}
            },
            0xE if !bit(opcode, 11) => {
                // 11ビットの符号つきの値を、2倍する。
                let offset = i32::from((opcode << 5).cast_signed() >> 4);
                self.jump(bus, self.regs.r[PC].wrapping_add_signed(offset));
            }
            0xF => self.branch_with_link(bus, opcode),
            _ => self.undefined(bus),
        }
    }

    fn aligned_pc(&self) -> u32 {
        self.regs.r[PC] & !3
    }

    /// 足し算か引き算をして、フラグをすべて変える。
    fn add_or_subtract(&mut self, left: u32, right: u32, is_subtract: bool) -> u32 {
        if is_subtract {
            self.add_with_flags(left, !right, true)
        } else {
            self.add_with_flags(left, right, false)
        }
    }

    fn add_with_flags(&mut self, left: u32, right: u32, carry: bool) -> u32 {
        let (result, carry, overflow) = add(left, right, carry);
        self.regs.set_nz(result);
        self.regs.set_carry(carry);
        self.regs.set_overflow(overflow);
        result
    }

    fn shift_by_immediate(&mut self, opcode: u16) {
        let shift = Shift::from_bits(u32::from(opcode >> 11));
        let value = self.regs.r[register(opcode, 3)];
        let amount = u32::from(opcode >> 6 & 0x1F);
        let (result, carry) = shift.by_immediate(value, amount, self.regs.has_flag(FLAG_C));
        self.regs.r[register(opcode, 0)] = result;
        self.regs.set_nz(result);
        self.regs.set_carry(carry);
    }

    fn process_registers(&mut self, bus: &mut impl Bus, opcode: u16) {
        let target = register(opcode, 0);
        let left = self.regs.r[target];
        let right = self.regs.r[register(opcode, 3)];
        let carry = self.regs.has_flag(FLAG_C);
        let operation = opcode >> 6 & 0xF;
        let result = match operation {
            0x0 | 0x8 => left & right,
            0x1 => left ^ right,
            0x2 | 0x3 | 0x4 | 0x7 => {
                let shift = match operation {
                    0x2 => Shift::Left,
                    0x3 => Shift::LogicalRight,
                    0x4 => Shift::ArithmeticRight,
                    _ => Shift::RotateRight,
                };
                let (result, carry) = shift.by_register(left, right & 0xFF, carry);
                self.internal_cycles(bus, 1);
                self.regs.set_carry(carry);
                result
            }
            0x5 => self.add_with_flags(left, right, carry),
            0x6 => self.add_with_flags(left, !right, carry),
            0x9 => self.add_or_subtract(0, right, true),
            0xA => self.add_or_subtract(left, right, true),
            0xB => self.add_or_subtract(left, right, false),
            0xC => left | right,
            0xD => {
                self.internal_cycles(bus, multiply_cycles(left, true));
                left.wrapping_mul(right)
            }
            0xE => left & !right,
            _ => !right,
        };
        self.regs.set_nz(result);
        // TST・CMP・CMN は、結果を残さない。
        if !matches!(operation, 0x8 | 0xA | 0xB) {
            self.regs.r[target] = result;
        }
    }

    /// R8〜R15 も使える命令。
    fn use_high_registers(&mut self, bus: &mut impl Bus, opcode: u16) {
        let target = register(opcode, 0) | usize::from(opcode >> 4 & 8);
        let right = self.regs.r[usize::from(opcode >> 3 & 0xF)];
        let left = self.regs.r[target];
        match opcode >> 8 & 3 {
            0 => self.write_register(bus, target, left.wrapping_add(right)),
            1 => {
                self.add_or_subtract(left, right, true);
            }
            2 => self.write_register(bus, target, right),
            _ => self.branch_exchange(bus, right),
        }
    }

    fn load_or_store(
        &mut self,
        bus: &mut impl Bus,
        is_load: bool,
        size: Size,
        address: u32,
        index: usize,
    ) {
        if is_load {
            self.load(bus, Load::Unsigned(size), address, index);
        } else {
            self.store(bus, size, address, self.regs.r[index]);
        }
    }

    fn transfer_with_register(&mut self, bus: &mut impl Bus, opcode: u16) {
        let offset = self.regs.r[register(opcode, 6)];
        let address = self.regs.r[register(opcode, 3)].wrapping_add(offset);
        let index = register(opcode, 0);
        let is_load = bit(opcode, 11);
        match opcode >> 9 & 7 {
            0b000 | 0b100 => self.load_or_store(bus, is_load, Size::Word, address, index),
            0b010 | 0b110 => self.load_or_store(bus, is_load, Size::Byte, address, index),
            0b001 | 0b101 => self.load_or_store(bus, is_load, Size::Half, address, index),
            0b011 => self.load(bus, Load::SignedByte, address, index),
            _ => self.load(bus, Load::SignedHalf, address, index),
        }
    }

    fn push_or_pop(&mut self, bus: &mut impl Bus, opcode: u16) {
        let is_load = bit(opcode, 11);
        // ビット8は、書くときは R14、読むときは R15。
        let extra = if is_load { PC } else { LR };
        let list = u32::from(opcode & 0xFF) | u32::from(bit(opcode, 8)) << extra;
        self.transfer_block(
            bus,
            &BlockTransfer {
                base: SP,
                list,
                is_load,
                is_up: is_load,
                is_pre: !is_load,
                writes_back: true,
                is_user: false,
            },
        );
    }

    /// BL は、2つの命令で1つの分岐になる。
    fn branch_with_link(&mut self, bus: &mut impl Bus, opcode: u16) {
        let offset = u32::from(opcode & 0x7FF);
        if bit(opcode, 11) {
            let target = self.regs.r[LR].wrapping_add(offset << 1);
            self.regs.r[LR] = self.regs.r[PC].wrapping_sub(2) | 1;
            self.jump(bus, target);
        } else {
            let offset = (offset << 21).cast_signed() >> 9;
            self.regs.r[LR] = self.regs.r[PC].wrapping_add_signed(offset);
        }
    }
}
