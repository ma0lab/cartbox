//! メモリの読み書き。ARM と Thumb の命令で共用する。

use super::{Bus, Cpu, Timing};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Size {
    Byte,
    Half,
    Word,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Load {
    Unsigned(Size),
    SignedByte,
    SignedHalf,
}

impl Load {
    /// そろっていない番地では、読んだ値が回転する。
    fn read(self, bus: &mut impl Bus, address: u32) -> u32 {
        let timing = Timing::NonSequential;
        match self {
            Self::Unsigned(Size::Byte) => bus.read8(address, timing).into(),
            Self::Unsigned(Size::Half) => {
                u32::from(bus.read16(address, timing)).rotate_right(8 * (address & 1))
            }
            Self::Unsigned(Size::Word) => {
                bus.read32(address, timing).rotate_right(8 * (address & 3))
            }
            Self::SignedByte => i32::from(bus.read8(address, timing).cast_signed()).cast_unsigned(),
            Self::SignedHalf => {
                let value = i32::from(bus.read16(address, timing).cast_signed());
                // そろっていない番地では、上の8ビットだけの値になる。
                (value >> (8 * (address & 1))).cast_unsigned()
            }
        }
    }
}

/// 複数のレジスタの読み書き。
pub(super) struct BlockTransfer {
    pub base: usize,
    /// ビットごとに R0〜R15 を表す。
    pub list: u32,
    pub is_load: bool,
    pub is_up: bool,
    /// 読み書きの前に番地を動かす。
    pub is_pre: bool,
    pub writes_back: bool,
    /// ユーザーモードのレジスタを使う。R15 を読み込むときは、CPSR を SPSR から戻す。
    pub is_user: bool,
}

impl Cpu {
    /// 読んで、`target` に入れる。
    pub(super) fn load(&mut self, bus: &mut impl Bus, kind: Load, address: u32, target: usize) {
        let value = kind.read(bus, address);
        self.internal_cycles(bus, 1);
        self.write_register(bus, target, value);
    }

    pub(super) fn store(&mut self, bus: &mut impl Bus, size: Size, address: u32, value: u32) {
        let timing = Timing::NonSequential;
        match size {
            Size::Byte => bus.write8(address, value as u8, timing),
            Size::Half => bus.write16(address, value as u16, timing),
            Size::Word => bus.write32(address, value, timing),
        }
        self.next_fetch = Timing::NonSequential;
    }

    /// 読んでから書く。
    pub(super) fn swap(
        &mut self,
        bus: &mut impl Bus,
        size: Size,
        address: u32,
        source: u32,
        target: usize,
    ) {
        bus.set_locked(true);
        let value = Load::Unsigned(size).read(bus, address);
        self.store(bus, size, address, source);
        bus.set_locked(false);
        self.internal_cycles(bus, 1);
        self.write_register(bus, target, value);
    }

    pub(super) fn transfer_block(&mut self, bus: &mut impl Bus, transfer: &BlockTransfer) {
        let base = self.regs.r[transfer.base];
        // 何も選ばないと、R15 だけを読み書きし、番地は16個分動く。
        let (list, length) = match transfer.list {
            0 => (1 << 15, 0x40),
            list => (list, 4 * list.count_ones()),
        };
        // どの向きでも、番号の小さいレジスタが、小さい番地に来る。
        let (lowest, written_back) = if transfer.is_up {
            (base, base.wrapping_add(length))
        } else {
            let lowest = base.wrapping_sub(length);
            (lowest, lowest)
        };
        let mut address = if transfer.is_pre == transfer.is_up {
            lowest.wrapping_add(4)
        } else {
            lowest
        };

        let has_pc = list >> 15 != 0;
        let is_user = transfer.is_user && !(transfer.is_load && has_pc);
        // R15 への書き戻しは、動きが決まっていない。何もしない。
        let writes_back = transfer.writes_back && transfer.base != 15;
        let mut timing = Timing::NonSequential;
        let mut loaded_pc = None;
        if transfer.is_load && writes_back {
            // 読み込む中に同じレジスタがあれば、読んだ値が残る。
            *self.block_register(transfer.base, is_user) = written_back;
        }
        let mut rest = list;
        while rest != 0 {
            let index = rest.trailing_zeros() as usize;
            rest &= rest - 1;
            if transfer.is_load {
                let value = bus.read32(address, timing);
                if index == 15 {
                    loaded_pc = Some(value);
                } else {
                    *self.block_register(index, is_user) = value;
                }
            } else {
                let mut value = *self.block_register(index, is_user);
                if index == 15 {
                    value = value.wrapping_add(self.opcode_size());
                }
                bus.write32(address, value, timing);
                // 最初の1つを書いた後で動くので、2つ目以降なら、動いた後の値が書かれる。
                if writes_back {
                    *self.block_register(transfer.base, is_user) = written_back;
                }
            }
            address = address.wrapping_add(4);
            timing = Timing::Sequential;
        }

        self.next_fetch = Timing::NonSequential;
        if transfer.is_load {
            self.internal_cycles(bus, 1);
        }
        if let Some(address) = loaded_pc {
            if transfer.is_user
                && let Some(spsr) = self.regs.spsr()
            {
                self.regs.set_cpsr(spsr);
            }
            self.jump(bus, address);
        }
    }

    fn block_register(&mut self, index: usize, is_user: bool) -> &mut u32 {
        if is_user {
            self.regs.user(index)
        } else {
            &mut self.regs.r[index]
        }
    }

    /// レジスタに入れる。R15 なら、その番地へ移る。
    pub(super) fn write_register(&mut self, bus: &mut impl Bus, index: usize, value: u32) {
        if index == 15 {
            self.jump(bus, value);
        } else {
            self.regs.r[index] = value;
        }
    }
}
