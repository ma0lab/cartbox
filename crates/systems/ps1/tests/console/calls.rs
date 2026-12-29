//! 互換BIOSの機能を、ゲームと同じ方法で呼ぶ。

use cartbox_ps1::Machine;
use cartbox_ps1::cpu::{Bus, Size};

use crate::console::{A, B, Console};

/// 機能から戻ってくる番地。命令は置かない。
pub const RETURN: u32 = 0x801F_FF80;
/// 失敗したときの戻り値。
pub const NONE: u32 = u32::MAX;
const MAX_STEPS: usize = 1 << 26;

const V0: usize = 2;
const SP: usize = 29;
const RA: usize = 31;

/// 0で終わる文字列。0が無ければ、全部を文字列にする。
pub fn text_of(bytes: &[u8]) -> String {
    let text = bytes.split(|byte| *byte == 0).next().unwrap();
    String::from_utf8(text.to_vec()).unwrap()
}

impl Console {
    pub fn run_until(&mut self, is_done: impl Fn(&Machine) -> bool) {
        for _ in 0..MAX_STEPS {
            if is_done(&self.machine) {
                return;
            }
            self.step();
        }
        panic!("終わらない: {:08x}", self.machine.cpu.pc);
    }

    /// `table` の `number` 番の機能を呼んで、戻り値を返す。
    pub fn call(&mut self, table: u32, number: u32, arguments: &[u32]) -> u32 {
        self.enter_function(table, number, arguments);
        self.finish()
    }

    /// 呼び始めた関数が終わるまで進めて、戻り値を返す。
    pub fn finish(&mut self) -> u32 {
        let start = self.machine.cpu.pc;
        let sp = self.machine.cpu.r[SP];
        self.machine.cpu.r[RA] = RETURN;
        self.run_until(|machine| machine.cpu.pc == RETURN);
        let cpu = &self.machine.cpu;
        assert_eq!(cpu.r[SP], sp, "{start:x}");
        // 最後の命令がメモリを読んでいたら、呼んだ側が使うのが早すぎる。
        assert_eq!(cpu.load.register, 0, "{start:x}");
        cpu.r[V0]
    }

    /// イベントを開いて、届くようにする。
    pub fn open_event(&mut self, class: u32, spec: u32, mode: u32, function: u32) -> u32 {
        let event = self.call(B, 0x08, &[class, spec, mode, function]);
        self.call(B, 0x0C, &[event]);
        event
    }

    /// 終わりの印を付けて、文字列を置く。
    pub fn text(&mut self, address: u32, text: &str) -> u32 {
        self.write(address, text.as_bytes());
        self.write(address + text.len() as u32, &[0]);
        address
    }

    pub fn bytes(&mut self, address: u32, count: usize) -> Vec<u8> {
        let byte = |address| self.machine.bus.read(address, Size::Byte).unwrap() as u8;
        (address..address + count as u32).map(byte).collect()
    }

    pub fn word(&mut self, address: u32) -> u32 {
        self.machine.bus.read(address, Size::Word).unwrap()
    }

    pub fn write_words(&mut self, address: u32, words: &[u32]) {
        for (address, word) in (address..).step_by(4).zip(words) {
            self.write(address, &word.to_le_bytes());
        }
    }

    /// 命令を置く。
    pub fn write_code(&mut self, address: u32, code: &[u32]) {
        self.write_words(address, code);
        self.call(A, 0x44, &[]);
    }
}
