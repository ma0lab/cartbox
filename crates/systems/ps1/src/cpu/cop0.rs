//! 例外と割り込みを受け持つ部分（COP0）。

use super::{Branch, Exception};

/// SR のビット。
const INTERRUPT_ENABLED: u32 = 1;
const USER_MODE: u32 = 1 << 1;
const CACHE_ISOLATED: u32 = 1 << 16;
const BOOT_VECTORS: u32 = 1 << 22;
const COP0_ENABLED: u32 = 1 << 28;
/// 書き込めるビット。
const STATUS_MASK: u32 = 0xF27F_FF3F;

/// DCIC の番号と、書き込めるビット。
const DCIC: usize = 7;
const DCIC_MASK: u32 = 0xFF80_F03F;

/// CAUSE のビット。
const SOFTWARE_INTERRUPTS: u32 = 0x300;
const INTERRUPT: u32 = 1 << 10;
const INTERRUPTS: u32 = 0xFF00;
const BRANCH_TAKEN: u32 = 1 << 30;
const IN_SLOT: u32 = 1 << 31;

#[derive(Debug, Clone)]
pub struct Cop0 {
    pub status: u32,
    pub cause: u32,
    /// 例外が起きた番地。分岐の次の命令で起きたときは、分岐の番地。
    pub epc: u32,
    /// 分岐の次の命令で例外が起きたときの、分岐の飛び先。
    pub target: u32,
    pub bad_address: u32,
    /// デバッグ用のレジスタ（3・5・7・9・11番）。値を置くためだけに使うゲームがある。
    debug: [u32; 5],
}

impl Default for Cop0 {
    fn default() -> Self {
        Self {
            status: BOOT_VECTORS,
            cause: 0,
            epc: 0,
            target: 0,
            bad_address: 0,
            debug: [0; 5],
        }
    }
}

impl Exception {
    fn code(self) -> u32 {
        match self {
            Self::Interrupt => 0,
            Self::LoadAddress(_) => 4,
            Self::StoreAddress(_) => 5,
            Self::FetchBus => 6,
            Self::DataBus => 7,
            Self::Syscall => 8,
            Self::Break => 9,
            Self::ReservedInstruction => 10,
            Self::CoprocessorUnusable => 11,
            Self::Overflow => 12,
        }
    }
}

impl Cop0 {
    /// 無い番号は `None`。
    pub(super) fn read(&self, register: usize) -> Option<u32> {
        Some(match register {
            3 | 5 | 7 | 9 | 11 => self.debug[register / 2 - 1],
            6 => self.target,
            8 => self.bad_address,
            12 => self.status,
            13 => self.cause,
            14 => self.epc,
            15 => 2,
            // 意味のない値が読める。
            16.. => 0x20,
            _ => return None,
        })
    }

    pub(super) fn write(&mut self, register: usize, value: u32) {
        match register {
            DCIC => self.debug[DCIC / 2 - 1] = value & DCIC_MASK,
            3 | 5 | 9 | 11 => self.debug[register / 2 - 1] = value,
            12 => self.status = value & STATUS_MASK,
            13 => {
                self.cause = self.cause & !SOFTWARE_INTERRUPTS | value & SOFTWARE_INTERRUPTS;
            }
            _ => {}
        }
    }

    pub(super) fn set_interrupt(&mut self, is_requested: bool) {
        if is_requested {
            self.cause |= INTERRUPT;
        } else {
            self.cause &= !INTERRUPT;
        }
    }

    pub(super) fn accepts_interrupt(&self) -> bool {
        self.status & INTERRUPT_ENABLED != 0 && self.status & self.cause & INTERRUPTS != 0
    }

    pub(super) fn is_cache_isolated(&self) -> bool {
        self.status & CACHE_ISOLATED != 0
    }

    /// いまのモードで使える番地か。
    pub(super) fn can_use(&self, address: u32) -> bool {
        address < 0x8000_0000 || self.status & USER_MODE == 0
    }

    /// 補助の部品 `number` の命令を使えるか。
    pub(super) fn is_usable(&self, number: u32) -> bool {
        self.can_transfer(number) || number == 0 && self.status & USER_MODE == 0
    }

    /// 補助の部品 `number` とメモリの間で、直接読み書きできるか。
    pub(super) fn can_transfer(&self, number: u32) -> bool {
        self.status & COP0_ENABLED << number != 0
    }

    /// 例外を受け付け、次に実行する番地を返す。
    pub(super) fn enter(
        &mut self,
        exception: Exception,
        address: u32,
        slot: Branch,
        opcode: u32,
    ) -> u32 {
        if let Exception::LoadAddress(bad) | Exception::StoreAddress(bad) = exception {
            self.bad_address = bad;
        }
        self.cause = self.cause & INTERRUPTS | exception.code() << 2 | (opcode >> 26 & 3) << 28;
        self.epc = address;
        if slot.is_slot {
            self.cause |= IN_SLOT;
            self.epc = address.wrapping_sub(4);
            if slot.is_taken {
                self.cause |= BRANCH_TAKEN;
                self.target = slot.target;
            }
        }
        // 前の設定を、2つ前まで覚える。
        self.status = self.status & !0x3F | self.status << 2 & 0x3F;
        if self.status & BOOT_VECTORS != 0 {
            0xBFC0_0180
        } else {
            0x8000_0080
        }
    }

    /// 例外から戻る前に、前の設定に戻す（RFE）。
    pub(super) fn leave(&mut self) {
        self.status = self.status & !0xF | self.status >> 2 & 0xF;
    }
}
