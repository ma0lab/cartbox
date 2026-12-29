//! SingleStepTests/r3000。命令を1つずつ、レジスタと読み書きを比べる。

use std::fs;

use cartbox_ps1::cpu::{Branch, Bus, BusError, Cpu, Load, Size};
use cartbox_test_support::{assert_no_failures, sorted_files, testdata};

/// 前から順に読む。
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, count: usize) -> &'a [u8] {
        let (bytes, rest) = self.0.split_at(count);
        self.0 = rest;
        bytes
    }

    fn word(&mut self) -> u32 {
        u32::from_le_bytes(self.bytes(4).try_into().unwrap())
    }

    fn long(&mut self) -> u64 {
        u64::from_le_bytes(self.bytes(8).try_into().unwrap())
    }
}

#[derive(Debug, PartialEq)]
struct State {
    r: [u32; 32],
    hi: u32,
    lo: u32,
    epc: u32,
    target: u32,
    cause: u32,
    pc: u32,
    branch: Branch,
    load: Load,
}

impl State {
    fn read(data: &mut Reader) -> Self {
        Self {
            r: std::array::from_fn(|_| data.word()),
            hi: data.word(),
            lo: data.word(),
            epc: data.word(),
            target: data.word(),
            cause: data.word(),
            pc: data.word(),
            branch: Branch {
                target: data.word(),
                is_slot: data.word() != 0,
                is_taken: data.word() != 0,
            },
            load: {
                let register = data.word() as i32;
                let value = data.word();
                match register {
                    // 無いことを表す。R0 に読んだものも、無いのと同じ。
                    ..=0 => Load::default(),
                    _ => Load {
                        register: register as usize,
                        value,
                    },
                }
            },
        }
    }

    fn to_cpu(&self) -> Cpu {
        let mut cpu = Cpu::default();
        cpu.r = self.r;
        cpu.hi = self.hi;
        cpu.lo = self.lo;
        cpu.pc = self.pc;
        cpu.branch = self.branch;
        cpu.load = self.load;
        cpu.cop0.status = 0;
        cpu.cop0.epc = self.epc;
        cpu.cop0.target = self.target;
        cpu.cop0.cause = self.cause;
        cpu
    }

    fn of(cpu: &Cpu) -> Self {
        Self {
            r: cpu.r,
            hi: cpu.hi,
            lo: cpu.lo,
            epc: cpu.cop0.epc,
            target: cpu.cop0.target,
            cause: cpu.cop0.cause,
            pc: cpu.pc,
            branch: cpu.branch,
            load: cpu.load,
        }
    }
}

/// 読み書き1回。値・種類・番地・バイト数。
type Access = (u32, u32, u32, u32);

const READ: u32 = 1;
const WRITE: u32 = 2;
const FETCH: u32 = 4;

/// データでは、3バイトの読み書きが、そろった2回に分かれている。番地のずれと大きさ。
fn pieces(address: u32, size: Size) -> &'static [(u32, Size)] {
    match (size, address & 1) {
        (Size::Byte, _) => &[(0, Size::Byte)],
        (Size::Half, _) => &[(0, Size::Half)],
        (Size::Triple, 0) => &[(0, Size::Half), (2, Size::Byte)],
        (Size::Triple, _) => &[(0, Size::Byte), (1, Size::Half)],
        (Size::Word, _) => &[(0, Size::Word)],
    }
}

/// 読み込みには、データにある値を順番に返す。
struct TestBus<'a> {
    expected: &'a [Access],
    accesses: Vec<Access>,
    has_interrupt: bool,
}

impl TestBus<'_> {
    fn record(&mut self, value: Option<u32>, kind: u32, address: u32, bytes: u32) -> u32 {
        let known = self.expected.get(self.accesses.len());
        let value = value.unwrap_or_else(|| known.map_or(0, |access| access.0));
        self.accesses.push((value, kind, address, bytes));
        value
    }
}

impl Bus for TestBus<'_> {
    fn fetch(&mut self, address: u32, words: &mut [u32]) -> Result<(), BusError> {
        assert_eq!(words.len(), 1);
        words[0] = self.record(None, FETCH, address, 4);
        Ok(())
    }

    fn read(&mut self, address: u32, size: Size) -> Result<u32, BusError> {
        Ok(pieces(address, size)
            .iter()
            .fold(0, |value, (offset, size)| {
                let read = self.record(None, READ, address + offset, size.bytes());
                value | (read & size.mask()) << (8 * offset)
            }))
    }

    fn write(&mut self, address: u32, size: Size, value: u32) -> Result<(), BusError> {
        for (offset, size) in pieces(address, size) {
            let value = value >> (8 * offset);
            self.record(Some(value), WRITE, address + offset, size.bytes());
        }
        Ok(())
    }

    fn idle(&mut self, _: u32) {}

    fn clock(&self) -> u64 {
        0
    }

    fn has_interrupt(&self) -> bool {
        self.has_interrupt
    }
}

/// 1件を読んで試す。違っていれば、その内容を返す。
fn run(data: &mut Reader) -> Option<String> {
    data.bytes(51); // 名前
    let opcode = data.word();
    data.bytes(4); // 命令の番地
    let (initial, expected) = (State::read(data), State::read(data));
    let count = data.word();
    let accesses: Vec<Access> = (0..count)
        .map(|_| {
            let (value, kind) = (data.long() as u32, data.word());
            (value, kind, data.long() as u32, data.word())
        })
        .collect();

    let mut cpu = initial.to_cpu();
    let mut bus = TestBus {
        expected: &accesses,
        accesses: Vec::new(),
        has_interrupt: initial.cause & 1 << 10 != 0,
    };
    cpu.step(&mut bus);
    let actual = State::of(&cpu);
    if actual == expected && bus.accesses == accesses {
        return None;
    }
    Some(format!(
        "{opcode:08x}\n  前   {initial:x?}\n  期待 {expected:x?}\n  実際 {actual:x?}\n  期待 {accesses:x?}\n  実際 {:x?}",
        bus.accesses
    ))
}

#[test]
fn every_instruction_matches() {
    let files = sorted_files(&testdata("ps1", "r3000"));
    assert_eq!(files.len(), 55);
    let mut failures = Vec::new();
    for file in &files {
        let data = fs::read(file).unwrap();
        let mut data = Reader(&data);
        let count = data.word();
        assert_eq!(count, 1000);
        let failed: Vec<_> = (0..count).filter_map(|_| run(&mut data)).collect();
        if let Some(first) = failed.first() {
            let name = file.file_name().unwrap().to_string_lossy();
            failures.push(format!("{name} {}件 {first}", failed.len()));
        }
    }
    assert_no_failures(&failures);
}
