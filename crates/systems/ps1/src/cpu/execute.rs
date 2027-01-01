//! 命令の実行。

use super::gte::exact::Exact;
use super::{Branch, Bus, Cpu, Exception, Size, gte};

/// 割り算にかかるクロック数。
const DIVIDE_CYCLES: u64 = 36;

/// 命令に書かれているもの。
#[derive(Clone, Copy)]
struct Opcode(u32);

impl Opcode {
    fn rs(self) -> usize {
        self.0 as usize >> 21 & 31
    }

    fn rt(self) -> usize {
        self.0 as usize >> 16 & 31
    }

    fn rd(self) -> usize {
        self.0 as usize >> 11 & 31
    }

    fn shift(self) -> u32 {
        self.0 >> 6 & 31
    }

    fn unsigned(self) -> u32 {
        self.0 & 0xFFFF
    }

    fn signed(self) -> u32 {
        self.0 as i16 as u32
    }
}

/// 下から `bytes` バイトが1の値。
pub(super) fn low_bytes(bytes: u32) -> u32 {
    u32::MAX.checked_shr(32 - 8 * bytes).unwrap_or(0)
}

/// 掛け算にかかるクロック数。`magnitude` は、符号のほかに使っているビットの数。
fn multiply_cycles(magnitude: u32) -> u64 {
    match magnitude {
        0..=11 => 6,
        12..=20 => 9,
        _ => 13,
    }
}

impl Cpu {
    pub(super) fn execute<B: Bus>(&mut self, bus: &mut B, opcode: u32) -> Result<(), Exception> {
        let op = Opcode(opcode);
        let (s, t) = (self.r[op.rs()], self.r[op.rt()]);
        let value = match opcode >> 26 {
            0x00 => return self.execute_special(bus, op, s, t),
            0x01 => {
                let is_taken = (s as i32) < 0;
                // 分岐しなくても、戻る番地は入る。
                if opcode >> 17 & 0xF == 8 {
                    self.write_back(31, self.pc.wrapping_add(4));
                }
                self.branch_if(is_taken != (opcode & 1 << 16 != 0), op);
                return Ok(());
            }
            0x02 | 0x03 => {
                if opcode & 1 << 26 != 0 {
                    self.write_back(31, self.pc.wrapping_add(4));
                }
                self.jump(self.pc & 0xF000_0000 | (opcode & 0x03FF_FFFF) << 2);
                return Ok(());
            }
            0x04 => return self.branch_if_ok(s == t, op),
            0x05 => return self.branch_if_ok(s != t, op),
            0x06 => return self.branch_if_ok(s as i32 <= 0, op),
            0x07 => return self.branch_if_ok(s as i32 > 0, op),
            0x08 => add(s, op.signed())?,
            0x09 => s.wrapping_add(op.signed()),
            0x0A => ((s as i32) < op.signed() as i32).into(),
            0x0B => (s < op.signed()).into(),
            0x0C => s & op.unsigned(),
            0x0D => s | op.unsigned(),
            0x0E => s ^ op.unsigned(),
            0x0F => op.unsigned() << 16,
            0x10..=0x13 => return self.execute_coprocessor(bus, op, t),
            0x20..=0x26 => return self.execute_load(bus, op, s.wrapping_add(op.signed())),
            0x28..=0x2B | 0x2E => {
                return self.execute_store(bus, op, s.wrapping_add(op.signed()), t);
            }
            0x30..=0x33 | 0x38..=0x3B => {
                return self.execute_transfer(bus, op, s.wrapping_add(op.signed()));
            }
            _ => return Err(Exception::ReservedInstruction),
        };
        self.write_back(op.rt(), value);
        Ok(())
    }

    fn execute_special<B: Bus>(
        &mut self,
        bus: &mut B,
        op: Opcode,
        s: u32,
        t: u32,
    ) -> Result<(), Exception> {
        let value = match op.0 & 0x3F {
            0x00 => t << op.shift(),
            0x02 => t >> op.shift(),
            0x03 => (t as i32 >> op.shift()) as u32,
            0x04 => t << (s & 31),
            0x06 => t >> (s & 31),
            0x07 => (t as i32 >> (s & 31)) as u32,
            0x08 => {
                self.jump(s);
                return Ok(());
            }
            0x09 => {
                self.jump(s);
                self.pc.wrapping_add(4)
            }
            0x0C => return Err(Exception::Syscall),
            0x0D => return Err(Exception::Break),
            0x10 => {
                bus.wait_until(self.product_ready);
                self.hi
            }
            0x11 => {
                self.hi = s;
                return Ok(());
            }
            0x12 => {
                bus.wait_until(self.product_ready);
                self.lo
            }
            0x13 => {
                self.lo = s;
                return Ok(());
            }
            0x18..=0x1B => {
                self.multiply_or_divide(bus.clock(), op.0 & 3, s, t);
                return Ok(());
            }
            0x20 => add(s, t)?,
            0x21 => s.wrapping_add(t),
            0x22 => {
                let value = (s as i32).checked_sub(t as i32);
                value.ok_or(Exception::Overflow)? as u32
            }
            0x23 => s.wrapping_sub(t),
            0x24 => s & t,
            0x25 => s | t,
            0x26 => s ^ t,
            0x27 => !(s | t),
            0x2A => ((s as i32) < t as i32).into(),
            0x2B => (s < t).into(),
            _ => return Err(Exception::ReservedInstruction),
        };
        self.write_back(op.rd(), value);
        Ok(())
    }

    /// 結果はすぐに入れておき、読むときに、計算が終わるまで待つ。
    fn multiply_or_divide(&mut self, now: u64, kind: u32, s: u32, t: u32) {
        let (signed_s, signed_t) = (s as i32, t as i32);
        let cycles;
        (self.hi, self.lo) = match kind {
            0 | 1 => {
                let product;
                if kind == 0 {
                    product = (i64::from(signed_s) * i64::from(signed_t)) as u64;
                    cycles = multiply_cycles(32 - (signed_s ^ signed_s >> 31).leading_zeros());
                } else {
                    product = u64::from(s) * u64::from(t);
                    cycles = multiply_cycles(32 - s.leading_zeros());
                }
                ((product >> 32) as u32, product as u32)
            }
            _ => {
                cycles = DIVIDE_CYCLES;
                match (kind, t) {
                    (2, 0) => (s, if signed_s < 0 { 1 } else { u32::MAX }),
                    (2, _) => (
                        signed_s.wrapping_rem(signed_t) as u32,
                        signed_s.wrapping_div(signed_t) as u32,
                    ),
                    (_, 0) => (s, u32::MAX),
                    _ => (s % t, s / t),
                }
            }
        };
        self.product_ready = now + cycles;
    }

    fn jump(&mut self, target: u32) {
        self.branch = Branch {
            is_slot: true,
            is_taken: true,
            target,
        };
    }

    fn branch_if(&mut self, is_taken: bool, op: Opcode) {
        self.branch = Branch {
            is_slot: true,
            is_taken,
            target: self.pc.wrapping_add(op.signed() << 2),
        };
    }

    fn branch_if_ok(&mut self, is_taken: bool, op: Opcode) -> Result<(), Exception> {
        self.branch_if(is_taken, op);
        Ok(())
    }

    fn execute_load<B: Bus>(
        &mut self,
        bus: &mut B,
        op: Opcode,
        address: u32,
    ) -> Result<(), Exception> {
        let value = match op.0 >> 26 & 7 {
            0 => self.read(bus, address, Size::Byte)? as i8 as u32,
            1 => self.read(bus, address, Size::Half)? as i16 as u32,
            2 => {
                let bytes = (address & 3) + 1;
                let left = self.read_part(bus, address & !3, bytes)?;
                let kept = low_bytes(4 - bytes);
                left << (32 - 8 * bytes) | self.newest(op.rt()) & kept
            }
            3 => self.read(bus, address, Size::Word)?,
            4 => self.read(bus, address, Size::Byte)? & 0xFF,
            5 => self.read(bus, address, Size::Half)? & 0xFFFF,
            _ => {
                let bytes = 4 - (address & 3);
                let right = self.read_part(bus, address, bytes)?;
                right | self.newest(op.rt()) & !low_bytes(bytes)
            }
        };
        // 4バイトを2回に分けて読む命令でも、そろった番地なら、1回で全部が入る。
        if bus.tracks_exact() {
            self.set_exact(op.rt(), bus.exact(address & !3).for_value(value));
        }
        self.write_later(op.rt(), value);
        Ok(())
    }

    fn set_exact(&mut self, register: usize, exact: Exact) {
        // 0番には、何も入らない。
        if register != 0 {
            self.exact[register] = exact;
        }
    }

    /// まだレジスタに入っていない、前の命令が読んだ値も含めた、一番新しい値。
    fn newest(&self, register: usize) -> u32 {
        if self.arriving.register == register {
            self.arriving.value
        } else {
            self.r[register]
        }
    }

    /// 4バイトの中の、`start` から `bytes` バイトを読む。
    fn read_part<B: Bus>(&mut self, bus: &mut B, start: u32, bytes: u32) -> Result<u32, Exception> {
        let value = self.read(bus, start, Size::of(bytes))?;
        Ok(value & low_bytes(bytes))
    }

    fn execute_store<B: Bus>(
        &mut self,
        bus: &mut B,
        op: Opcode,
        address: u32,
        value: u32,
    ) -> Result<(), Exception> {
        let (start, bytes, value) = match op.0 >> 26 & 7 {
            0 => return self.write(bus, address, Size::Byte, value),
            1 => return self.write(bus, address, Size::Half, value),
            3 => (address, 4, value),
            2 => {
                let bytes = (address & 3) + 1;
                (address & !3, bytes, value >> (32 - 8 * bytes))
            }
            _ => {
                let bytes = 4 - (address & 3);
                (address, bytes, value)
            }
        };
        if bytes == 4 && bus.tracks_exact() {
            bus.set_exact(start, self.exact[op.rt()].for_value(value));
        }
        self.write(bus, start, Size::of(bytes), value)
    }

    fn execute_coprocessor<B: Bus>(
        &mut self,
        bus: &mut B,
        op: Opcode,
        t: u32,
    ) -> Result<(), Exception> {
        let number = op.0 >> 26 & 3;
        // 16番からの、意味のない値だけは、いつでも読める。
        let is_always_usable = number == 0 && op.rs() == 0 && op.rd() >= 16;
        if !is_always_usable && !self.cop0.is_usable(number) {
            return Err(Exception::CoprocessorUnusable);
        }
        match number {
            0 => self.execute_cop0(op, t),
            2 => {
                self.execute_gte(bus, op, t);
                Ok(())
            }
            // 無い部品でも、使う設定にしてあれば、何も起きない。
            _ => Ok(()),
        }
    }

    fn execute_cop0(&mut self, op: Opcode, t: u32) -> Result<(), Exception> {
        match (op.rs(), op.0 & 0x3F) {
            (0, _) => {
                let value = self.cop0.read(op.rd());
                self.write_later(op.rt(), value.ok_or(Exception::ReservedInstruction)?);
            }
            (4, _) => self.cop0.write(op.rd(), t),
            (2, _) | (16.., 1 | 2 | 6 | 8) => return Err(Exception::ReservedInstruction),
            (8, _) => return Err(Exception::CoprocessorUnusable),
            (16.., 0x10) => self.cop0.leave(),
            _ => {}
        }
        Ok(())
    }

    fn execute_gte<B: Bus>(&mut self, bus: &mut B, op: Opcode, t: u32) {
        match op.rs() {
            source @ (0 | 2) => {
                bus.wait_until(self.gte_ready);
                let register = op.rd() + 16 * source;
                self.write_later(op.rt(), self.gte.read(register));
                self.set_exact(op.rt(), self.gte.exact(register));
            }
            target @ (4 | 6) => {
                let register = op.rd() + 16 * (target - 4);
                self.gte.write(register, t);
                let exact = self.exact[op.rt()].for_value(t);
                self.gte.set_exact(register, exact);
            }
            // 条件はいつも成り立たない。
            8 => self.branch_if(op.rt() & 1 == 0, op),
            16.. => {
                bus.wait_until(self.gte_ready);
                self.gte.execute(op.0);
                self.gte_ready = bus.clock() + gte::cycles(op.0);
            }
            _ => {}
        }
    }

    /// 補助の部品とメモリの間の、直接の読み書き。
    fn execute_transfer<B: Bus>(
        &mut self,
        bus: &mut B,
        op: Opcode,
        address: u32,
    ) -> Result<(), Exception> {
        let number = op.0 >> 26 & 3;
        if !self.cop0.can_transfer(number) {
            return Err(Exception::CoprocessorUnusable);
        }
        // GTE のほかは、何が読み書きされるか分からないので、何もしない。
        if number != 2 {
            return Ok(());
        }
        if op.0 & 1 << 29 == 0 {
            let value = self.read(bus, address, Size::Word)?;
            self.gte.write(op.rt(), value);
            if bus.tracks_exact() {
                let exact = bus.exact(address).for_value(value);
                self.gte.set_exact(op.rt(), exact);
            }
            return Ok(());
        }
        bus.wait_until(self.gte_ready);
        if bus.tracks_exact() {
            bus.set_exact(address, self.gte.exact(op.rt()));
        }
        self.write(bus, address, Size::Word, self.gte.read(op.rt()))
    }
}

fn add(a: u32, b: u32) -> Result<u32, Exception> {
    let sum = (a as i32).checked_add(b as i32);
    sum.map(|sum| sum as u32).ok_or(Exception::Overflow)
}
