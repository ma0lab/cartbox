//! 互換BIOSが起動した本体。

use cartbox_core_api::Disc;
use cartbox_ps1::Machine;

/// 機能を呼ぶ番地。番号は T1 に入れる。
pub const A: u32 = 0xA0;
pub const B: u32 = 0xB0;

/// BIOS の起動が終わったことを、割り込みを受け付け始めたことで見分ける。
const INTERRUPT_ENABLED: u32 = 1;
const MAX_BOOT_STEPS: usize = 1 << 20;
/// 割り込みを受け付けたときに移る番地。
const EXCEPTION: u32 = 0x8000_0080;
/// 機能を呼ぶときのスタック。
pub const STACK: u32 = 0x801F_FF00;

const A0: usize = 4;
const T1: usize = 9;
const SP: usize = 29;

pub struct Console {
    pub machine: Machine,
    /// プログラムが出した文字。
    pub output: String,
}

impl Console {
    /// 起動が終わるまで進める。
    pub fn new(discs: Vec<Box<dyn Disc>>) -> Self {
        let mut console = Self {
            machine: Machine::new(discs),
            output: String::new(),
        };
        for _ in 0..MAX_BOOT_STEPS {
            if console.machine.cpu.cop0.status & INTERRUPT_ENABLED != 0 {
                return console;
            }
            console.step();
        }
        panic!("起動しない: {:08x}", console.machine.cpu.pc);
    }

    pub fn step(&mut self) {
        let cpu = &self.machine.cpu;
        // 文字を1つ出す機能が呼ばれた。文字列を出す機能も、B(3Dh) を通る。
        let is_print = matches!((cpu.pc & 0x1FFF_FFFF, cpu.r[T1]), (A, 0x3C) | (B, 0x3D));
        let letter = char::from(cpu.r[A0] as u8);
        self.machine.step();
        // 先に割り込みを受け付けたら、終わってから、もう一度ここを通る。
        if is_print && self.machine.cpu.pc != EXCEPTION {
            self.output.push(letter);
        }
    }

    /// `address` の関数を呼び始める。
    pub fn enter(&mut self, address: u32, arguments: &[u32]) {
        for (index, argument) in arguments.iter().enumerate() {
            match index {
                0..4 => self.machine.cpu.r[A0 + index] = *argument,
                _ => self.write(STACK + 4 * index as u32, &argument.to_le_bytes()),
            }
        }
        let cpu = &mut self.machine.cpu;
        cpu.r[SP] = STACK;
        cpu.pc = address;
        cpu.branch = Default::default();
    }

    /// `table` の `number` 番の機能を呼び始める。
    pub fn enter_function(&mut self, table: u32, number: u32, arguments: &[u32]) {
        self.machine.cpu.r[T1] = number;
        self.enter(table, arguments);
    }

    /// メインメモリに書く。
    pub fn write(&mut self, address: u32, bytes: &[u8]) {
        let ram = self.machine.bus.ram_mut();
        for (address, byte) in (address as usize & 0x1F_FFFF..).zip(bytes) {
            let word = &mut ram[address / 4];
            let shift = 8 * (address % 4);
            *word = *word & !(0xFF << shift) | u32::from(*byte) << shift;
        }
    }
}
