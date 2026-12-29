//! GB の CPU（SM83）。
//!
//! 時間は M サイクル（4クロック）単位。[`Bus`] の `read`・`write`・`idle`・`stopped_cycle` が、
//! それぞれ1サイクル進める。

mod alu;
mod execute;

use alu::{FLAG_C, FLAG_H, FLAG_N, FLAG_Z};
use cartbox_text::text;

/// CPU から見た外側。`read`・`write` は、読み書きしてから1サイクル進める。
pub trait Bus {
    fn read(&mut self, address: u16) -> u8;
    fn write(&mut self, address: u16, value: u8);
    /// メモリを使わずに1サイクル進める。
    fn idle(&mut self);
    /// 要求があり、許可もされている割り込み（ビット0〜4）。時間は進めない。
    fn pending_interrupts(&self) -> u8;
    /// STOP を実行する。
    fn stop(&mut self) -> Stop;
    /// STOP で止まっている間の1サイクルを進める。ボタンが押されて復帰するときに `true` を返す。
    fn stopped_cycle(&mut self) -> bool;
    /// 受け付けた割り込みの要求を消す。時間は進めない。
    fn acknowledge_interrupt(&mut self, bit: u32);
}

/// STOP で起きること。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// ボタンが押されるまで止まる。
    Stopped,
    /// ボタンが押されているので、HALT と同じになる。
    Halted,
    /// GBカラーで、速さを切り替え終えた。
    SpeedSwitched,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Registers {
    pub a: u8,
    pub f: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
    pub e: u8,
    pub h: u8,
    pub l: u8,
    pub sp: u16,
    pub pc: u16,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Running,
    /// 割り込みが来るまで止まる。
    Halted,
    /// ボタンが押されるまで、本体ごと止まる。
    Stopped,
    /// 存在しない命令を実行して、動かなくなった。
    Locked,
}

#[derive(Debug, Clone, Default)]
pub struct Cpu {
    pub regs: Registers,
    /// 割り込みを受け付けるか。
    pub ime: bool,
    /// EI の効果は、次の命令の後から出る。
    pub ime_scheduled: bool,
    mode: Mode,
    /// HALT の不具合で、次の命令の読み込みで PC が進まない。
    halt_bug: bool,
}

impl Cpu {
    /// 不具合を調べるときのための、動いているか、何を待っているか。
    pub fn mode_name(&self) -> &'static str {
        match self.mode {
            Mode::Running => text!("cpu.running"),
            Mode::Halted => text!("cpu.halted"),
            Mode::Stopped => text!("cpu.stopped"),
            Mode::Locked => text!("cpu.locked"),
        }
    }

    /// 起動プログラムが終わった直後の状態（GBカラー）。
    ///
    /// ソフトは、A の値で、カラーの本体かどうかを見分ける。
    pub fn after_color_boot() -> Self {
        Self {
            regs: Registers {
                a: 0x11,
                f: 0x80,
                b: 0x00,
                c: 0x00,
                d: 0xFF,
                e: 0x56,
                h: 0x00,
                l: 0x0D,
                sp: 0xFFFE,
                pc: 0x0100,
            },
            ..Self::default()
        }
    }

    /// 起動プログラムが終わった直後の状態（初代 GB）。
    ///
    /// F には、ROM の 014D（ヘッダーのチェックサム）を確かめた計算の結果が残る。
    pub fn after_boot(header_checksum: u8) -> Self {
        Self {
            regs: Registers {
                a: 0x01,
                f: if header_checksum == 0 { 0x80 } else { 0xB0 },
                b: 0x00,
                c: 0x13,
                d: 0x00,
                e: 0xD8,
                h: 0x01,
                l: 0x4D,
                sp: 0xFFFE,
                pc: 0x0100,
            },
            ..Self::default()
        }
    }

    pub fn is_locked(&self) -> bool {
        self.mode == Mode::Locked
    }

    pub fn step(&mut self, bus: &mut impl Bus) {
        match self.mode {
            Mode::Running => {}
            Mode::Halted if bus.pending_interrupts() != 0 => self.mode = Mode::Running,
            Mode::Halted | Mode::Locked => return bus.idle(),
            Mode::Stopped => {
                if bus.stopped_cycle() {
                    self.mode = Mode::Running;
                }
                return;
            }
        }

        let accepts_interrupt = self.ime;
        if std::mem::take(&mut self.ime_scheduled) {
            self.ime = true;
        }
        if accepts_interrupt && bus.pending_interrupts() != 0 {
            self.dispatch_interrupt(bus);
        } else {
            let opcode = self.fetch(bus);
            self.execute(bus, opcode);
        }
    }

    fn dispatch_interrupt(&mut self, bus: &mut impl Bus) {
        self.ime = false;
        // 最初の1サイクルは、捨てられる命令の読み込み。
        bus.idle();
        bus.idle();
        bus.idle();
        let [high, low] = self.regs.pc.to_be_bytes();
        self.push_byte(bus, high);
        // 上位バイトの書き込みで IE が変わるか、ここまでに別の要求が出ると、飛び先も変わる。
        let pending = bus.pending_interrupts();
        self.push_byte(bus, low);
        self.regs.pc = if pending == 0 {
            0x0000
        } else {
            let bit = pending.trailing_zeros();
            bus.acknowledge_interrupt(bit);
            0x0040 + 8 * bit as u16
        };
    }

    fn halt(&mut self, bus: &impl Bus) {
        if bus.pending_interrupts() == 0 {
            self.mode = Mode::Halted;
        } else if self.ime {
            // EI の直後の HALT。割り込みから HALT へ戻る。
            self.regs.pc = self.regs.pc.wrapping_sub(1);
        } else {
            self.halt_bug = true;
        }
    }

    fn stop(&mut self, bus: &mut impl Bus) {
        match bus.stop() {
            Stop::Stopped => self.mode = Mode::Stopped,
            // 割り込みの要求がもうあれば、次の命令の前に、また動き出す。
            Stop::Halted => self.mode = Mode::Halted,
            Stop::SpeedSwitched => {}
        }
    }

    fn fetch(&mut self, bus: &mut impl Bus) -> u8 {
        let value = bus.read(self.regs.pc);
        if !std::mem::take(&mut self.halt_bug) {
            self.regs.pc = self.regs.pc.wrapping_add(1);
        }
        value
    }

    fn fetch16(&mut self, bus: &mut impl Bus) -> u16 {
        let low = self.fetch(bus);
        let high = self.fetch(bus);
        u16::from_le_bytes([low, high])
    }

    fn push_byte(&mut self, bus: &mut impl Bus, value: u8) {
        self.regs.sp = self.regs.sp.wrapping_sub(1);
        bus.write(self.regs.sp, value);
    }

    fn push(&mut self, bus: &mut impl Bus, value: u16) {
        let [high, low] = value.to_be_bytes();
        self.push_byte(bus, high);
        self.push_byte(bus, low);
    }

    fn pop_byte(&mut self, bus: &mut impl Bus) -> u8 {
        let value = bus.read(self.regs.sp);
        self.regs.sp = self.regs.sp.wrapping_add(1);
        value
    }

    fn pop(&mut self, bus: &mut impl Bus) -> u16 {
        let low = self.pop_byte(bus);
        let high = self.pop_byte(bus);
        u16::from_le_bytes([low, high])
    }

    fn flag(&self, mask: u8) -> bool {
        self.regs.f & mask != 0
    }

    fn set_flags(&mut self, z: bool, n: bool, h: bool, c: bool) {
        self.regs.f = u8::from(z) * FLAG_Z
            + u8::from(n) * FLAG_N
            + u8::from(h) * FLAG_H
            + u8::from(c) * FLAG_C;
    }

    fn bc(&self) -> u16 {
        u16::from_be_bytes([self.regs.b, self.regs.c])
    }

    fn de(&self) -> u16 {
        u16::from_be_bytes([self.regs.d, self.regs.e])
    }

    fn hl(&self) -> u16 {
        u16::from_be_bytes([self.regs.h, self.regs.l])
    }

    fn set_hl(&mut self, value: u16) {
        [self.regs.h, self.regs.l] = value.to_be_bytes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IE: usize = 0xFFFF;
    const IF: usize = 0xFF0F;

    struct Ram {
        memory: Vec<u8>,
        cycles: usize,
        /// このサイクルの終わりに、割り込み0を要求する。
        request_at: Option<usize>,
        is_button_pressed: bool,
    }

    impl Ram {
        fn tick(&mut self) {
            self.cycles += 1;
            if self.request_at == Some(self.cycles) {
                self.memory[IF] |= 1;
            }
        }
    }

    impl Bus for Ram {
        fn read(&mut self, address: u16) -> u8 {
            let value = self.memory[usize::from(address)];
            self.tick();
            value
        }

        fn write(&mut self, address: u16, value: u8) {
            self.memory[usize::from(address)] = value;
            self.tick();
        }

        fn idle(&mut self) {
            self.tick();
        }

        fn pending_interrupts(&self) -> u8 {
            self.memory[IE] & self.memory[IF] & 0x1F
        }

        fn stop(&mut self) -> Stop {
            if self.is_button_pressed {
                Stop::Halted
            } else {
                Stop::Stopped
            }
        }

        fn stopped_cycle(&mut self) -> bool {
            self.cycles += 1;
            self.is_button_pressed
        }

        fn acknowledge_interrupt(&mut self, bit: u32) {
            self.memory[IF] &= !(1 << bit);
        }
    }

    /// C000 に命令を置き、SP を D000 にした状態。
    fn start(program: &[u8]) -> (Cpu, Ram) {
        let mut cpu = Cpu::default();
        cpu.regs.pc = 0xC000;
        cpu.regs.sp = 0xD000;
        let mut memory = vec![0; 0x10000];
        memory[0xC000..][..program.len()].copy_from_slice(program);
        let bus = Ram {
            memory,
            cycles: 0,
            request_at: None,
            is_button_pressed: false,
        };
        (cpu, bus)
    }

    #[test]
    fn interrupt_takes_five_cycles_and_picks_the_lowest_bit() {
        let (mut cpu, mut bus) = start(&[0x00]);
        cpu.ime = true;
        bus.memory[IE] = 0x1F;
        bus.memory[IF] = 0b1_0100;
        cpu.step(&mut bus);
        assert_eq!((cpu.regs.pc, bus.cycles, cpu.ime), (0x0050, 5, false));
        assert_eq!(bus.memory[IF], 0b1_0000);
        assert_eq!(bus.memory[0xCFFE..0xD000], [0x00, 0xC0]);
    }

    #[test]
    fn interrupt_is_cancelled_when_the_push_clears_ie() {
        let (mut cpu, mut bus) = start(&[0x00]);
        cpu.ime = true;
        cpu.regs.sp = 0x0000; // 上位バイト C0 が IE に書かれる
        bus.memory[IE] = 0x04;
        bus.memory[IF] = 0x04;
        cpu.step(&mut bus);
        assert_eq!((cpu.regs.pc, bus.memory[IF]), (0x0000, 0x04));
    }

    #[test]
    fn interrupt_target_is_decided_after_the_fourth_cycle() {
        for (cycle, target, left) in [(4, 0x0040, 0x04), (5, 0x0050, 0x01)] {
            let (mut cpu, mut bus) = start(&[0x00]);
            cpu.ime = true;
            bus.memory[IE] = 0x1F;
            bus.memory[IF] = 0x04;
            bus.request_at = Some(cycle);
            cpu.step(&mut bus);
            assert_eq!((cpu.regs.pc, bus.memory[IF]), (target, left), "{cycle}");
        }
    }

    #[test]
    fn interrupt_returns_to_halt_right_after_ei() {
        let (mut cpu, mut bus) = start(&[0xFB, 0x76, 0x00]);
        bus.memory[IE] = 0x04;
        bus.memory[IF] = 0x04;
        for _ in 0..3 {
            cpu.step(&mut bus);
        }
        assert_eq!(cpu.regs.pc, 0x0050);
        assert_eq!(bus.memory[0xCFFE..0xD000], [0x01, 0xC0]);
    }

    #[test]
    fn ei_takes_effect_after_the_next_instruction() {
        let (mut cpu, mut bus) = start(&[0xFB, 0x00, 0x00]);
        bus.memory[IE] = 0x04;
        bus.memory[IF] = 0x04;
        cpu.step(&mut bus);
        cpu.step(&mut bus);
        assert_eq!(cpu.regs.pc, 0xC002);
        cpu.step(&mut bus);
        assert_eq!(cpu.regs.pc, 0x0050);
    }

    #[test]
    fn di_right_after_ei_keeps_interrupts_off() {
        let (mut cpu, mut bus) = start(&[0xFB, 0xF3, 0x00]);
        bus.memory[IE] = 0x04;
        bus.memory[IF] = 0x04;
        for _ in 0..3 {
            cpu.step(&mut bus);
        }
        assert_eq!((cpu.regs.pc, cpu.ime), (0xC003, false));
    }

    #[test]
    fn halt_waits_for_an_interrupt_request() {
        let (mut cpu, mut bus) = start(&[0x76, 0x3C]);
        bus.memory[IE] = 0x04;
        for _ in 0..10 {
            cpu.step(&mut bus);
        }
        assert_eq!((cpu.regs.pc, cpu.regs.a), (0xC001, 0));
        bus.memory[IF] = 0x04;
        cpu.step(&mut bus);
        assert_eq!((cpu.regs.pc, cpu.regs.a), (0xC002, 1));
    }

    #[test]
    fn stop_waits_for_a_button_and_ignores_interrupts() {
        let (mut cpu, mut bus) = start(&[0x10, 0x00, 0x3C]);
        cpu.step(&mut bus);
        bus.memory[IE] = 0x04;
        bus.memory[IF] = 0x04;
        for _ in 0..10 {
            cpu.step(&mut bus);
        }
        assert_eq!((cpu.regs.pc, cpu.regs.a), (0xC001, 0));
        bus.is_button_pressed = true;
        for _ in 0..3 {
            cpu.step(&mut bus);
        }
        assert_eq!((cpu.regs.pc, cpu.regs.a), (0xC003, 1));
    }

    #[test]
    fn stop_with_a_held_button_waits_for_an_interrupt() {
        let (mut cpu, mut bus) = start(&[0x10, 0x00, 0x3C]);
        bus.is_button_pressed = true;
        for _ in 0..10 {
            cpu.step(&mut bus);
        }
        assert_eq!((cpu.regs.pc, cpu.regs.a), (0xC001, 0));
        bus.memory[IE] = 0x04;
        bus.memory[IF] = 0x04;
        for _ in 0..2 {
            cpu.step(&mut bus);
        }
        assert_eq!((cpu.regs.pc, cpu.regs.a), (0xC003, 1));
    }

    #[test]
    fn halt_bug_reads_the_next_byte_twice() {
        let (mut cpu, mut bus) = start(&[0x76, 0x3C, 0x00]);
        bus.memory[IE] = 0x04;
        bus.memory[IF] = 0x04;
        for _ in 0..3 {
            cpu.step(&mut bus);
        }
        assert_eq!((cpu.regs.pc, cpu.regs.a), (0xC002, 2));
    }
}
