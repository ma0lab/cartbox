//! 計算とフラグ。

use super::Cpu;

pub const FLAG_Z: u8 = 0x80;
pub const FLAG_N: u8 = 0x40;
pub const FLAG_H: u8 = 0x20;
pub const FLAG_C: u8 = 0x10;

impl Cpu {
    /// A との計算。番号は命令のビット3〜5。
    pub(super) fn alu(&mut self, operation: u8, value: u8) {
        let carry = self.flag(FLAG_C);
        match operation {
            0 => self.add(value, false),
            1 => self.add(value, carry),
            2 => self.regs.a = self.compare(value, false),
            3 => self.regs.a = self.compare(value, carry),
            4 => {
                self.regs.a &= value;
                self.set_flags(self.regs.a == 0, false, true, false);
            }
            5 => {
                self.regs.a ^= value;
                self.set_flags(self.regs.a == 0, false, false, false);
            }
            6 => {
                self.regs.a |= value;
                self.set_flags(self.regs.a == 0, false, false, false);
            }
            _ => {
                self.compare(value, false);
            }
        }
    }

    fn add(&mut self, value: u8, carry: bool) {
        let a = self.regs.a;
        let sum = u16::from(a) + u16::from(value) + u16::from(carry);
        let half = (a & 0x0F) + (value & 0x0F) + u8::from(carry) > 0x0F;
        self.regs.a = sum as u8;
        self.set_flags(self.regs.a == 0, false, half, sum > 0xFF);
    }

    /// 引き算の結果を返し、フラグだけを変える。
    fn compare(&mut self, value: u8, carry: bool) -> u8 {
        let a = self.regs.a;
        let borrow = u16::from(value) + u16::from(carry);
        let result = a.wrapping_sub(value).wrapping_sub(u8::from(carry));
        let half = (a & 0x0F) < (value & 0x0F) + u8::from(carry);
        self.set_flags(result == 0, true, half, u16::from(a) < borrow);
        result
    }

    pub(super) fn increment(&mut self, value: u8) -> u8 {
        let result = value.wrapping_add(1);
        let carry = self.flag(FLAG_C);
        self.set_flags(result == 0, false, value & 0x0F == 0x0F, carry);
        result
    }

    pub(super) fn decrement(&mut self, value: u8) -> u8 {
        let result = value.wrapping_sub(1);
        let carry = self.flag(FLAG_C);
        self.set_flags(result == 0, true, value & 0x0F == 0, carry);
        result
    }

    pub(super) fn add_hl(&mut self, value: u16) {
        let hl = self.hl();
        let (sum, carry) = hl.overflowing_add(value);
        let half = (hl & 0x0FFF) + (value & 0x0FFF) > 0x0FFF;
        self.set_flags(self.flag(FLAG_Z), false, half, carry);
        self.set_hl(sum);
    }

    /// SP に符号つきの値を足す。フラグは、下位8ビットの足し算で決まる。
    pub(super) fn sp_plus(&mut self, offset: u8) -> u16 {
        let sp = self.regs.sp;
        let low = sp as u8;
        let half = (low & 0x0F) + (offset & 0x0F) > 0x0F;
        self.set_flags(false, false, half, low.checked_add(offset).is_none());
        sp.wrapping_add_signed(i16::from(offset as i8))
    }

    /// 回転とずらし。番号は CB 命令のビット3〜5。
    pub(super) fn shift(&mut self, operation: u8, value: u8) -> u8 {
        let carry_in = u8::from(self.flag(FLAG_C));
        let (high, low) = (value >> 7, value & 1);
        let (result, carry) = match operation {
            0 => (value.rotate_left(1), high),
            1 => (value.rotate_right(1), low),
            2 => (value << 1 | carry_in, high),
            3 => (value >> 1 | carry_in << 7, low),
            4 => (value << 1, high),
            5 => (value >> 1 | value & 0x80, low),
            6 => (value.rotate_left(4), 0),
            _ => (value >> 1, low),
        };
        self.set_flags(result == 0, false, false, carry != 0);
        result
    }

    /// 足し算・引き算の後の A を、10進の表し方に直す。
    pub(super) fn decimal_adjust(&mut self) {
        let a = self.regs.a;
        let subtract = self.flag(FLAG_N);
        let mut carry = self.flag(FLAG_C);
        let mut adjust = 0;
        if self.flag(FLAG_H) || (!subtract && a & 0x0F > 0x09) {
            adjust |= 0x06;
        }
        if carry || (!subtract && a > 0x99) {
            adjust |= 0x60;
            carry = true;
        }
        self.regs.a = if subtract {
            a.wrapping_sub(adjust)
        } else {
            a.wrapping_add(adjust)
        };
        self.set_flags(self.regs.a == 0, subtract, false, carry);
    }
}
