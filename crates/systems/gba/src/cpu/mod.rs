//! GBA の CPU（ARM7TDMI）。
//!
//! 時間はクロック単位。[`Bus`] の読み書きと `idle` が、それぞれかかった分を進める。
//!
//! 掛け算のあとのキャリーは、変えずに残す。資料では「意味のない値になる」とだけ書かれている。

mod alu;
mod arm;
mod memory;
pub mod registers;
mod thumb;

use registers::{FLAG_C, FLAG_N, FLAG_V, FLAG_Z, IRQ_DISABLED, MODE_MASK, Mode, Registers, THUMB};

/// 続きの番地への読み書きかどうか。カセットなどは、続きの方が速い。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Timing {
    #[default]
    NonSequential,
    Sequential,
}

/// CPU から見た外側。
///
/// 番地は、そろっていないまま渡す（保存用のメモリが、下のビットを使うため）。
/// 16・32ビットの読み書きでは、バスが番地をそろえる。
pub trait Bus {
    /// Thumb の命令を読む。
    fn fetch16(&mut self, address: u32, timing: Timing) -> u16;
    /// ARM の命令を読む。
    fn fetch32(&mut self, address: u32, timing: Timing) -> u32;
    fn read8(&mut self, address: u32, timing: Timing) -> u8;
    fn read16(&mut self, address: u32, timing: Timing) -> u16;
    fn read32(&mut self, address: u32, timing: Timing) -> u32;
    fn write8(&mut self, address: u32, value: u8, timing: Timing);
    fn write16(&mut self, address: u32, value: u16, timing: Timing);
    fn write32(&mut self, address: u32, value: u32, timing: Timing);
    /// メモリを使わずに `cycles` クロック進める。
    fn idle(&mut self, cycles: u32);
    /// IME が1で、IE と IF の両方が立っているものがあるか。時間は進めない。
    ///
    /// CPSR の I ビットは、CPU が見る。HALT からの復帰は IME を見ないので、これを使わない。
    fn has_interrupt(&self) -> bool;
    /// SWP の読み書きの間。ほかの装置は、間に入れない。
    fn set_locked(&mut self, _is_locked: bool) {}
}

#[derive(Debug, Clone, Default)]
pub struct Cpu {
    pub regs: Registers,
    /// 先に読んである命令。先頭を、次に実行する。
    pub pipeline: [u32; 2],
    /// 次の命令の読み込みが、続きの番地になるか。
    pub next_fetch: Timing,
    /// いまの命令で、別の番地へ移った。
    has_jumped: bool,
    /// 次の命令の前に、割り込みを受け付けないか。
    ///
    /// I ビットを変えても、受け付けに効くのは、もう1つ後の命令から。
    is_irq_blocked: bool,
}

impl Cpu {
    /// 起動プログラムが終わった直後の状態。
    pub fn after_boot() -> Self {
        let mut cpu = Self::default();
        for (mode, stack) in [
            (Mode::Supervisor, 0x0300_7FE0),
            (Mode::Irq, 0x0300_7FA0),
            (Mode::System, 0x0300_7F00),
        ] {
            cpu.regs.set_cpsr(mode as u32);
            cpu.regs.r[13] = stack;
        }
        cpu
    }

    /// `address` から動かし始める。
    pub fn start(&mut self, bus: &mut impl Bus, address: u32) {
        self.jump(bus, address);
    }

    /// 1命令、または割り込みの受け付け1回を進める。
    pub fn step(&mut self, bus: &mut impl Bus) {
        let is_interrupted = bus.has_interrupt() && !self.is_irq_blocked;
        self.is_irq_blocked = self.regs.has_flag(IRQ_DISABLED);
        let opcode = self.pipeline[0];
        self.pipeline[0] = self.pipeline[1];
        self.pipeline[1] = self.fetch(bus, self.regs.r[15], self.next_fetch);
        self.next_fetch = Timing::Sequential;

        self.has_jumped = false;
        let is_thumb = self.is_thumb();
        let size = self.opcode_size();
        if is_interrupted {
            // 読んだ命令は捨てる。戻り先は、どちらの状態でも、実行しなかった命令の4つ先にする。
            let link = self.regs.r[15].wrapping_sub(if is_thumb { 0 } else { 4 });
            self.enter_exception(bus, Mode::Irq, 0x18, link);
        } else if is_thumb {
            self.execute_thumb(bus, opcode as u16);
        } else if self.is_met(opcode >> 28) {
            self.execute_arm(bus, opcode);
        }
        if !self.has_jumped {
            self.regs.r[15] = self.regs.r[15].wrapping_add(size);
        }
    }

    fn is_thumb(&self) -> bool {
        self.regs.has_flag(THUMB)
    }

    fn opcode_size(&self) -> u32 {
        if self.is_thumb() { 2 } else { 4 }
    }

    fn fetch(&self, bus: &mut impl Bus, address: u32, timing: Timing) -> u32 {
        if self.is_thumb() {
            bus.fetch16(address, timing).into()
        } else {
            bus.fetch32(address, timing)
        }
    }

    /// 命令を読み直して、別の番地へ移る。
    fn jump(&mut self, bus: &mut impl Bus, address: u32) {
        let size = self.opcode_size();
        let address = address & !(size - 1);
        let next = address.wrapping_add(size);
        self.pipeline = [
            self.fetch(bus, address, Timing::NonSequential),
            self.fetch(bus, next, Timing::Sequential),
        ];
        self.regs.r[15] = next.wrapping_add(size);
        self.next_fetch = Timing::Sequential;
        self.has_jumped = true;
        self.is_irq_blocked = self.regs.has_flag(IRQ_DISABLED);
    }

    /// 番地のビット0で ARM と Thumb を選んで移る。
    fn branch_exchange(&mut self, bus: &mut impl Bus, address: u32) {
        self.regs.set_flag(THUMB, address & 1 != 0);
        self.jump(bus, address);
    }

    fn enter_exception(&mut self, bus: &mut impl Bus, mode: Mode, vector: u32, link: u32) {
        let cpsr = self.regs.cpsr();
        self.regs
            .set_cpsr(cpsr & !(MODE_MASK | THUMB) | IRQ_DISABLED | mode as u32);
        self.regs.set_spsr(cpsr);
        self.regs.r[14] = link;
        self.jump(bus, vector);
    }

    fn software_interrupt(&mut self, bus: &mut impl Bus) {
        let link = self.regs.r[15].wrapping_sub(self.opcode_size());
        self.enter_exception(bus, Mode::Supervisor, 0x08, link);
    }

    fn undefined(&mut self, bus: &mut impl Bus) {
        bus.idle(1);
        let link = self.regs.r[15].wrapping_sub(self.opcode_size());
        self.enter_exception(bus, Mode::Undefined, 0x04, link);
    }

    /// メモリを使わないサイクルを進める。次の命令の読み込みは、続きの扱いにならない。
    fn internal_cycles(&mut self, bus: &mut impl Bus, count: u32) {
        bus.idle(count);
        self.next_fetch = Timing::NonSequential;
    }

    fn is_met(&self, condition: u32) -> bool {
        let flag = |mask| self.regs.has_flag(mask);
        let result = match condition >> 1 {
            0 => flag(FLAG_Z),
            1 => flag(FLAG_C),
            2 => flag(FLAG_N),
            3 => flag(FLAG_V),
            4 => flag(FLAG_C) && !flag(FLAG_Z),
            5 => flag(FLAG_N) == flag(FLAG_V),
            6 => !flag(FLAG_Z) && flag(FLAG_N) == flag(FLAG_V),
            _ => true,
        };
        // 奇数は、1つ前の条件の逆。
        result != (condition & 1 != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROGRAM: u32 = 0x100;

    #[derive(Default)]
    struct Ram {
        memory: Vec<u8>,
        cycles: u32,
        has_interrupt: bool,
    }

    impl Ram {
        fn read<const N: usize>(&mut self, address: u32) -> [u8; N] {
            self.cycles += 1;
            let address = address as usize & !(N - 1);
            self.memory[address..][..N].try_into().unwrap()
        }

        fn write<const N: usize>(&mut self, address: u32, value: [u8; N]) {
            self.cycles += 1;
            let address = address as usize & !(N - 1);
            self.memory[address..][..N].copy_from_slice(&value);
        }
    }

    impl Bus for Ram {
        fn fetch16(&mut self, address: u32, _: Timing) -> u16 {
            u16::from_le_bytes(self.read(address))
        }

        fn fetch32(&mut self, address: u32, _: Timing) -> u32 {
            u32::from_le_bytes(self.read(address))
        }

        fn read8(&mut self, address: u32, _: Timing) -> u8 {
            u8::from_le_bytes(self.read(address))
        }

        fn read16(&mut self, address: u32, _: Timing) -> u16 {
            u16::from_le_bytes(self.read(address))
        }

        fn read32(&mut self, address: u32, _: Timing) -> u32 {
            u32::from_le_bytes(self.read(address))
        }

        fn write8(&mut self, address: u32, value: u8, _: Timing) {
            self.write(address, value.to_le_bytes());
        }

        fn write16(&mut self, address: u32, value: u16, _: Timing) {
            self.write(address, value.to_le_bytes());
        }

        fn write32(&mut self, address: u32, value: u32, _: Timing) {
            self.write(address, value.to_le_bytes());
        }

        fn idle(&mut self, cycles: u32) {
            self.cycles += cycles;
        }

        fn has_interrupt(&self) -> bool {
            self.has_interrupt
        }
    }

    fn start(state: u32, program: &[u8]) -> (Cpu, Ram) {
        let mut bus = Ram {
            memory: vec![0; 0x1000],
            ..Ram::default()
        };
        bus.memory[PROGRAM as usize..][..program.len()].copy_from_slice(program);
        let mut cpu = Cpu::default();
        cpu.regs.set_cpsr(Mode::System as u32 | state);
        cpu.start(&mut bus, PROGRAM);
        bus.cycles = 0;
        (cpu, bus)
    }

    fn start_arm(program: &[u32]) -> (Cpu, Ram) {
        let bytes: Vec<_> = program.iter().flat_map(|op| op.to_le_bytes()).collect();
        start(0, &bytes)
    }

    fn start_thumb(program: &[u16]) -> (Cpu, Ram) {
        let bytes: Vec<_> = program.iter().flat_map(|op| op.to_le_bytes()).collect();
        start(THUMB, &bytes)
    }

    #[test]
    fn interrupt_returns_to_the_skipped_instruction() {
        // SUBS PC, LR, #4
        let return_from_interrupt = 0xE25E_F004_u32.to_le_bytes();
        for (mut cpu, mut bus, size) in [
            // MOV R0, #1
            {
                let (cpu, bus) = start_arm(&[0xE3A0_0001; 3]);
                (cpu, bus, 4)
            },
            {
                let (cpu, bus) = start_thumb(&[0x2001; 3]);
                (cpu, bus, 2)
            },
        ] {
            bus.memory[0x18..0x1C].copy_from_slice(&return_from_interrupt);
            cpu.step(&mut bus);
            let cpsr = cpu.regs.cpsr();
            cpu.regs.r[0] = 0;

            bus.has_interrupt = true;
            bus.cycles = 0;
            cpu.step(&mut bus);
            assert_eq!((cpu.regs.r[0], bus.cycles), (0, 3));
            assert_eq!(cpu.regs.r[15], 0x18 + 8);
            assert_eq!(cpu.regs.cpsr(), IRQ_DISABLED | Mode::Irq as u32);
            assert_eq!(cpu.regs.spsr(), Some(cpsr));

            // 受け付けた後は、要求が残っていても、次の命令へ進む。
            cpu.step(&mut bus);
            assert_eq!(cpu.regs.r[15], PROGRAM + size * 3);
            assert_eq!(cpu.regs.cpsr(), cpsr);
            bus.has_interrupt = false;
            cpu.step(&mut bus);
            assert_eq!(cpu.regs.r[0], 1);
        }
    }

    #[test]
    fn interrupt_waits_while_disabled() {
        let (mut cpu, mut bus) = start_arm(&[0xE3A0_0001; 3]);
        cpu.regs.set_cpsr(Mode::System as u32 | IRQ_DISABLED);
        cpu.start(&mut bus, PROGRAM);
        bus.has_interrupt = true;
        cpu.step(&mut bus);
        assert_eq!((cpu.regs.r[0], cpu.regs.r[15]), (1, PROGRAM + 12));
    }

    #[test]
    fn changing_the_interrupt_flag_takes_effect_one_instruction_later() {
        const ENABLE: u32 = 0xE321_F01F; // MSR CPSR_c, #1F
        const DISABLE: u32 = 0xE321_F09F; // MSR CPSR_c, #9F
        const NOP: u32 = 0xE1A0_0000;

        // 許可した直後の命令は、割り込みより先に実行される。
        let (mut cpu, mut bus) = start_arm(&[ENABLE, NOP, NOP]);
        cpu.regs.set_cpsr(Mode::System as u32 | IRQ_DISABLED);
        cpu.start(&mut bus, PROGRAM);
        bus.has_interrupt = true;
        for _ in 0..3 {
            cpu.step(&mut bus);
        }
        assert_eq!(cpu.regs.cpsr() & 0x1F, Mode::Irq as u32);
        assert_eq!(cpu.regs.r[14], PROGRAM + 8 + 4);

        // 禁止した直後には、まだ受け付ける。
        let (mut cpu, mut bus) = start_arm(&[DISABLE, NOP, NOP]);
        cpu.step(&mut bus);
        bus.has_interrupt = true;
        cpu.step(&mut bus);
        assert_eq!(cpu.regs.cpsr() & 0x1F, Mode::Irq as u32);
        assert_eq!(cpu.regs.r[14], PROGRAM + 4 + 4);
    }

    /// 命令の最後にある内部サイクルは、テストデータでは確かめられない。
    #[test]
    fn instructions_take_the_documented_cycles() {
        let arm = [
            (0xE3A0_0001, 1), // MOV R0, #1
            (0xE1A0_0211, 2), // MOV R0, R1, LSL R2
            (0xE591_0000, 3), // LDR R0, [R1]
            (0xE591_F000, 5), // LDR PC, [R1]
            (0xE581_0000, 2), // STR R0, [R1]
            (0xE891_000C, 4), // LDMIA R1, {R2, R3}
            (0xE881_000C, 3), // STMIA R1, {R2, R3}
            (0xE101_0090, 4), // SWP R0, R0, [R1]
            (0xE000_0291, 2), // MUL R0, R1, R2
            (0xE020_0291, 3), // MLA R0, R1, R2, R0
            (0xE080_3291, 3), // UMULL R3, R0, R1, R2
            (0xE0A0_3291, 4), // UMLAL R3, R0, R1, R2
            (0xEA00_0000, 3), // B
            (0xEF00_0000, 3), // SWI
            (0xEE00_0000, 4), // CDP（存在しない命令）
            (0x0A00_0000, 1), // BEQ（条件に合わない）
        ];
        for (opcode, cycles) in arm {
            let (mut cpu, mut bus) = start_arm(&[opcode]);
            cpu.regs.r[1] = 0x200;
            cpu.step(&mut bus);
            assert_eq!(bus.cycles, cycles, "{opcode:08x}");
        }
        let thumb = [
            (0x2001, 1), // MOV R0, #1
            (0x4090, 2), // LSL R0, R2
            (0x4350, 2), // MUL R0, R2
            (0x6808, 3), // LDR R0, [R1]
            (0x6008, 2), // STR R0, [R1]
            (0xBC05, 4), // POP {R0, R2}
            (0xBD01, 6), // POP {R0, PC}
            (0xB405, 3), // PUSH {R0, R2}
            (0xE000, 3), // B
            (0xDF00, 3), // SWI
        ];
        for (opcode, cycles) in thumb {
            let (mut cpu, mut bus) = start_thumb(&[opcode]);
            cpu.regs.r[1] = 0x200;
            cpu.regs.r[13] = 0x200;
            cpu.step(&mut bus);
            assert_eq!(bus.cycles, cycles, "{opcode:04x}");
        }
    }

    #[test]
    fn undefined_instruction_returns_to_the_next_one() {
        // 条件が E の分岐は、Thumb には無い。
        let (mut cpu, mut bus) = start_thumb(&[0xDE00, 0x2001]);
        bus.memory[4..8].copy_from_slice(&0xE1B0_F00E_u32.to_le_bytes()); // MOVS PC, LR
        cpu.step(&mut bus);
        assert_eq!(cpu.regs.cpsr(), IRQ_DISABLED | Mode::Undefined as u32);
        assert_eq!((cpu.regs.r[14], cpu.regs.r[15]), (PROGRAM + 2, 4 + 8));
        cpu.step(&mut bus);
        cpu.step(&mut bus);
        assert_eq!(
            (cpu.regs.r[0], cpu.regs.cpsr()),
            (1, Mode::System as u32 | THUMB)
        );
    }

    #[test]
    fn cp14_access_is_not_an_exception() {
        const NEXT_FETCH: u32 = 0xA123_4567;
        for (opcode, r0, flags) in [
            (0xEE10_0E10, NEXT_FETCH, FLAG_V), // MRC p14, 0, R0, C0, C0
            (0xEE10_FE10, 0, FLAG_N | FLAG_C), // MRC p14, 0, R15, C0, C0
            (0xEE00_0E10, 0, FLAG_V),          // MCR p14, 0, R0, C0, C0
        ] {
            let (mut cpu, mut bus) = start_arm(&[opcode, 0, NEXT_FETCH]);
            cpu.regs.set_cpsr(cpu.regs.cpsr() | FLAG_V);
            cpu.step(&mut bus);
            assert_eq!(cpu.regs.cpsr(), Mode::System as u32 | flags, "{opcode:08x}");
            assert_eq!((cpu.regs.r[0], cpu.regs.r[15]), (r0, PROGRAM + 12));
        }
    }

    #[test]
    fn multiply_keeps_carry() {
        // MULS R0, R1, R2
        let (mut cpu, mut bus) = start_arm(&[0xE010_0291]);
        cpu.regs.set_cpsr(cpu.regs.cpsr() | FLAG_C | FLAG_V);
        cpu.step(&mut bus);
        assert_eq!(cpu.regs.cpsr() & 0xF000_0000, FLAG_Z | FLAG_C | FLAG_V);
    }
}
