//! レジスタと、モードごとの切り替え。

pub const FLAG_N: u32 = 1 << 31;
pub const FLAG_Z: u32 = 1 << 30;
pub const FLAG_C: u32 = 1 << 29;
pub const FLAG_V: u32 = 1 << 28;
/// IRQ を受け付けない。
pub const IRQ_DISABLED: u32 = 1 << 7;
/// Thumb の命令を実行する。
pub const THUMB: u32 = 1 << 5;

pub(super) const MODE_MASK: u32 = 0x1F;

/// CPU のモード。値は CPSR の下位5ビット。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Mode {
    User = 0x10,
    Fiq = 0x11,
    Irq = 0x12,
    Supervisor = 0x13,
    Abort = 0x17,
    Undefined = 0x1B,
    System = 0x1F,
}

/// R13・R14 と SPSR の組。システムモードは、ユーザーモードと同じものを使う。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bank {
    User,
    Fiq,
    Irq,
    Supervisor,
    Abort,
    Undefined,
}

impl Bank {
    /// 決まりの無いモードの値は、ユーザーモードとして扱う。
    fn of(psr: u32) -> Self {
        match psr & MODE_MASK {
            0x11 => Self::Fiq,
            0x12 => Self::Irq,
            0x13 => Self::Supervisor,
            0x17 => Self::Abort,
            0x1B => Self::Undefined,
            _ => Self::User,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registers {
    /// いまのモードで見えている R0〜R15。
    ///
    /// 命令を実行している間の R15 は、その命令の2つ先の番地を指す。
    pub r: [u32; 16],
    cpsr: u32,
    /// 見えていない方の R8〜R12。FIQ モードだけが、専用のものを持つ。
    hidden_high: [u32; 5],
    /// モードごとの R13・R14。いまのモードの分は `r` にあり、ここの値は古い。
    stacks: [[u32; 2]; 6],
    /// モードごとの SPSR。ユーザーモードの分は使わない。
    spsrs: [u32; 6],
}

impl Default for Registers {
    /// 電源を入れた直後の状態。
    fn default() -> Self {
        Self {
            r: [0; 16],
            cpsr: 0xC0 | Mode::Supervisor as u32,
            hidden_high: [0; 5],
            stacks: [[0; 2]; 6],
            spsrs: [0; 6],
        }
    }
}

impl Registers {
    pub fn cpsr(&self) -> u32 {
        self.cpsr
    }

    /// CPSR を書き換える。モードが変わると、`r` の R8〜R14 も入れ替わる。
    pub fn set_cpsr(&mut self, value: u32) {
        // モードのビット4は、いつも1。
        let value = value | 0x10;
        let (old, new) = (Bank::of(self.cpsr), Bank::of(value));
        self.cpsr = value;
        if old == new {
            return;
        }
        if old == Bank::Fiq || new == Bank::Fiq {
            self.r[8..13].swap_with_slice(&mut self.hidden_high);
        }
        self.stacks[old as usize].copy_from_slice(&self.r[13..15]);
        self.r[13..15].copy_from_slice(&self.stacks[new as usize]);
    }

    /// いまのモードの SPSR。ユーザーモードとシステムモードには無い。
    pub fn spsr(&self) -> Option<u32> {
        match Bank::of(self.cpsr) {
            Bank::User => None,
            bank => Some(self.spsrs[bank as usize]),
        }
    }

    /// いまのモードの SPSR を書き換える。SPSR の無いモードでは、何も起きない。
    pub fn set_spsr(&mut self, value: u32) {
        self.spsrs[Bank::of(self.cpsr) as usize] = value;
    }

    /// ユーザーモードから見たレジスタ。
    pub(super) fn user(&mut self, index: usize) -> &mut u32 {
        let bank = Bank::of(self.cpsr);
        match index {
            8..13 if bank == Bank::Fiq => &mut self.hidden_high[index - 8],
            13..15 if bank != Bank::User => &mut self.stacks[Bank::User as usize][index - 13],
            _ => &mut self.r[index],
        }
    }

    pub(super) fn has_flag(&self, mask: u32) -> bool {
        self.cpsr & mask != 0
    }

    pub(super) fn set_flag(&mut self, mask: u32, value: bool) {
        self.cpsr = if value {
            self.cpsr | mask
        } else {
            self.cpsr & !mask
        };
    }

    pub(super) fn set_nz(&mut self, result: u32) {
        self.set_flag(FLAG_N, result >> 31 != 0);
        self.set_flag(FLAG_Z, result == 0);
    }

    pub(super) fn set_carry(&mut self, value: bool) {
        self.set_flag(FLAG_C, value);
    }

    pub(super) fn set_overflow(&mut self, value: bool) {
        self.set_flag(FLAG_V, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_mode_has_its_own_stack_registers() {
        let modes = [
            Mode::User,
            Mode::Fiq,
            Mode::Irq,
            Mode::Supervisor,
            Mode::Abort,
            Mode::Undefined,
        ];
        let mut regs = Registers::default();
        for mode in modes {
            regs.set_cpsr(mode as u32);
            regs.r[13] = mode as u32;
            regs.r[14] = mode as u32 + 0x100;
            regs.set_spsr(mode as u32 + 0x200);
        }
        for mode in modes {
            regs.set_cpsr(mode as u32);
            assert_eq!(regs.r[13..15], [mode as u32, mode as u32 + 0x100]);
            let spsr = (mode != Mode::User).then_some(mode as u32 + 0x200);
            assert_eq!(regs.spsr(), spsr);
        }
        regs.set_cpsr(Mode::System as u32);
        assert_eq!(regs.r[13], Mode::User as u32);
    }

    #[test]
    fn only_fiq_has_its_own_high_registers() {
        let mut regs = Registers::default();
        regs.r[7..13].fill(1);
        regs.set_cpsr(Mode::Fiq as u32);
        assert_eq!(regs.r[7..13], [1, 0, 0, 0, 0, 0]);
        regs.r[8..13].fill(2);
        assert_eq!(*regs.user(8), 1);
        regs.set_cpsr(Mode::Irq as u32);
        assert_eq!(regs.r[7..13], [1; 6]);
    }
}
