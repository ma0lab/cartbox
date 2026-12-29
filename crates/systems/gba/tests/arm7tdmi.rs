//! SingleStepTests/ARM7TDMI。命令を1つずつ、レジスタと、読み書きの順番・時刻まで比べる。

use std::fs;

use cartbox_gba::cpu::registers::{FLAG_C, Mode, Registers, THUMB};
use cartbox_gba::cpu::{Bus, Cpu, Timing};
use cartbox_test_support::{assert_no_failures, sorted_files, testdata};

const MODES: [Mode; 6] = [
    Mode::User,
    Mode::Fiq,
    Mode::Supervisor,
    Mode::Abort,
    Mode::Irq,
    Mode::Undefined,
];

/// 4バイトずつの値の並びを、前から読む。
struct Words<'a>(&'a [u8]);

impl Words<'_> {
    fn next(&mut self) -> u32 {
        let (word, rest) = self.0.split_first_chunk().expect("データが途中で終わった");
        self.0 = rest;
        u32::from_le_bytes(*word)
    }

    fn array<const N: usize>(&mut self) -> [u32; N] {
        std::array::from_fn(|_| self.next())
    }

    fn skip(&mut self, count: usize) {
        self.0 = &self.0[4 * count..];
    }
}

#[derive(Debug, PartialEq)]
struct State {
    /// ユーザーモードの R0〜R15。
    r: [u32; 16],
    /// FIQ の R8〜R12。
    fiq: [u32; 5],
    /// ユーザー以外のモードの R13・R14。
    stacks: [[u32; 2]; 5],
    cpsr: u32,
    spsrs: [u32; 5],
    pipeline: [u32; 2],
    is_sequential: bool,
}

impl State {
    fn read(words: &mut Words) -> Self {
        words.skip(2); // 大きさと、データの種類
        let r = words.array();
        let fiq = words.array();
        Self {
            r,
            fiq,
            stacks: std::array::from_fn(|_| words.array()),
            cpsr: words.next(),
            spsrs: words.array(),
            pipeline: words.array(),
            is_sequential: words.next() & 1 != 0,
        }
    }

    fn to_cpu(&self) -> Cpu {
        let mut regs = Registers::default();
        regs.set_cpsr(Mode::User as u32);
        regs.r = self.r;
        for ((mode, stack), spsr) in MODES[1..].iter().zip(self.stacks).zip(self.spsrs) {
            regs.set_cpsr(*mode as u32);
            if *mode == Mode::Fiq {
                regs.r[8..13].copy_from_slice(&self.fiq);
            }
            regs.r[13..15].copy_from_slice(&stack);
            regs.set_spsr(spsr);
        }
        regs.set_cpsr(self.cpsr);
        let mut cpu = Cpu::default();
        cpu.regs = regs;
        cpu.pipeline = self.pipeline;
        cpu.next_fetch = if self.is_sequential {
            Timing::Sequential
        } else {
            Timing::NonSequential
        };
        cpu
    }

    fn of(cpu: &Cpu) -> Self {
        let mut regs = cpu.regs.clone();
        let cpsr = regs.cpsr();
        let mut fiq = [0; 5];
        let mut stacks = [[0; 2]; 5];
        let mut spsrs = [0; 5];
        for (index, mode) in MODES[1..].iter().enumerate() {
            regs.set_cpsr(*mode as u32);
            if *mode == Mode::Fiq {
                fiq.copy_from_slice(&regs.r[8..13]);
            }
            stacks[index].copy_from_slice(&regs.r[13..15]);
            spsrs[index] = regs.spsr().unwrap();
        }
        regs.set_cpsr(Mode::User as u32);
        Self {
            r: regs.r,
            fiq,
            stacks,
            cpsr,
            spsrs,
            pipeline: cpu.pipeline,
            is_sequential: cpu.next_fetch == Timing::Sequential,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Fetch,
    Read,
    Write,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Access {
    kind: Kind,
    size: u32,
    address: u32,
    value: u32,
    cycle: u32,
    is_sequential: bool,
}

impl Access {
    fn read(words: &mut Words) -> Self {
        let [kind, size, address, value, cycle, flags] = words.array();
        Self {
            kind: match kind {
                0 => Kind::Fetch,
                1 => Kind::Read,
                2 => Kind::Write,
                other => panic!("知らない読み書き: {other}"),
            },
            size,
            address: address & !(size - 1),
            value: truncate(value, size),
            // データの書き込みだけ、時刻が1つ前になっている。
            cycle: cycle + u32::from(kind == 2),
            is_sequential: flags & 1 != 0,
        }
    }
}

fn truncate(value: u32, size: u32) -> u32 {
    if size == 4 {
        value
    } else {
        value & ((1 << (8 * size)) - 1)
    }
}

struct Case {
    initial: State,
    expected: State,
    accesses: Vec<Access>,
    opcode: u32,
}

impl Case {
    fn read(file: &str, words: &mut Words) -> Self {
        words.skip(1); // 大きさ
        let initial = State::read(words);
        let mut expected = State::read(words);
        // データの R15 には、飛び先のそろっていない下のビットが残っている。
        let is_thumb = expected.cpsr & THUMB != 0;
        expected.r[15] &= if is_thumb { !1 } else { !3 };
        words.skip(2);
        let count = words.next();
        let mut accesses: Vec<_> = (0..count).map(|_| Access::read(words)).collect();
        words.skip(2);
        let opcode = words.next();
        words.skip(1); // 命令の番地

        // 資料では1サイクルかかる内部の処理が、データに入っていないもの。
        let lacks_internal_cycle = match file {
            // 存在しない命令。
            "arm_cdp.json.bin" | "arm_mcr_mrc.json.bin" | "arm_stc_ldc.json.bin" => true,
            // 何も選ばない読み込み。ARM の方のデータには入っている。
            "thumb_ldm_stm.json.bin" => opcode & 0x08FF == 0x0800,
            "thumb_push_pop.json.bin" => opcode & 0x09FF == 0x0800,
            _ => false,
        };
        if lacks_internal_cycle {
            // 飛び先の命令の読み込みが、1つずつ遅れる。
            let fetches = accesses
                .iter_mut()
                .filter(|access| access.kind == Kind::Fetch);
            for access in fetches.skip(1) {
                access.cycle += 1;
            }
        }
        Self {
            initial,
            expected,
            accesses,
            opcode,
        }
    }
}

/// 読み込みには、データにある値を順番に返す。
struct TestBus<'a> {
    expected: &'a [Access],
    accesses: Vec<Access>,
    cycle: u32,
}

impl TestBus<'_> {
    fn record(&mut self, kind: Kind, size: u32, address: u32, value: u32, timing: Timing) -> u32 {
        self.cycle += 1;
        let value = if kind == Kind::Write {
            value
        } else {
            self.expected
                .get(self.accesses.len())
                .map_or(0, |access| access.value)
        };
        self.accesses.push(Access {
            kind,
            size,
            address: address & !(size - 1),
            value,
            cycle: self.cycle,
            is_sequential: timing == Timing::Sequential,
        });
        value
    }
}

impl Bus for TestBus<'_> {
    fn fetch16(&mut self, address: u32, timing: Timing) -> u16 {
        self.record(Kind::Fetch, 2, address, 0, timing) as u16
    }

    fn fetch32(&mut self, address: u32, timing: Timing) -> u32 {
        self.record(Kind::Fetch, 4, address, 0, timing)
    }

    fn read8(&mut self, address: u32, timing: Timing) -> u8 {
        self.record(Kind::Read, 1, address, 0, timing) as u8
    }

    fn read16(&mut self, address: u32, timing: Timing) -> u16 {
        self.record(Kind::Read, 2, address, 0, timing) as u16
    }

    fn read32(&mut self, address: u32, timing: Timing) -> u32 {
        self.record(Kind::Read, 4, address, 0, timing)
    }

    fn write8(&mut self, address: u32, value: u8, timing: Timing) {
        self.record(Kind::Write, 1, address, value.into(), timing);
    }

    fn write16(&mut self, address: u32, value: u16, timing: Timing) {
        self.record(Kind::Write, 2, address, value.into(), timing);
    }

    fn write32(&mut self, address: u32, value: u32, timing: Timing) {
        self.record(Kind::Write, 4, address, value, timing);
    }

    fn idle(&mut self, cycles: u32) {
        self.cycle += cycles;
    }

    fn has_interrupt(&self) -> bool {
        false
    }
}

fn run(case: &Case) -> Result<(), String> {
    let mut cpu = case.initial.to_cpu();
    let mut bus = TestBus {
        expected: &case.accesses,
        accesses: Vec::new(),
        cycle: 0,
    };
    cpu.step(&mut bus);
    let actual = State::of(&cpu);
    if actual == case.expected && bus.accesses == case.accesses {
        return Ok(());
    }
    Err(format!(
        "{:08x}\n  前   {:x?}\n  期待 {:x?}\n  実際 {actual:x?}\n  期待 {:x?}\n  実際 {:x?}",
        case.opcode, case.initial, case.expected, case.accesses, bus.accesses
    ))
}

/// 実機での動きが決まっていないか、データの方が間違っているもの。
fn is_excluded(file: &str, opcode: u32) -> bool {
    let is_pc = |shift: u32| opcode >> shift & 0xF == 15;
    let writes_back = opcode & 1 << 24 == 0 || opcode & 1 << 21 != 0;
    match file {
        // 実機では存在しない命令。データでは、ふつうの分岐になっている（配布元の issue 2）。
        "thumb_undefined_bcc.json.bin" => true,
        // GBA では例外にならない CP14 の読み書き。データでは、これも例外になっている。
        "arm_mcr_mrc.json.bin" => opcode & 0xF00 == 0xE00,
        // R15 への MRS。
        "arm_mrs.json.bin" => is_pc(12),
        // R15 を使う SWP と掛け算。
        "arm_swp.json.bin" => [0, 12, 16].into_iter().any(is_pc),
        // MUL は、ビット12〜15を使わない。
        "arm_mul_mla.json.bin" => {
            [0, 8, 16].into_iter().any(is_pc) || is_pc(12) && opcode & 1 << 21 != 0
        }
        "arm_mull_mlal.json.bin" => [0, 8, 12, 16].into_iter().any(is_pc),
        // R15 への書き戻し。
        "arm_ldr_str_immediate_offset.json.bin"
        | "arm_ldr_str_register_offset.json.bin"
        | "arm_ldrh_strh.json.bin"
        | "arm_ldrsb_ldrsh.json.bin" => is_pc(16) && writes_back,
        "arm_ldm_stm.json.bin" => is_pc(16) && opcode & 1 << 21 != 0,
        _ => false,
    }
}

/// フラグを変える掛け算か。キャリーが、意味のない値になる。
fn is_flag_setting_multiply(file: &str, opcode: u32) -> bool {
    match file {
        "arm_mul_mla.json.bin" | "arm_mull_mlal.json.bin" => opcode & 1 << 20 != 0,
        "thumb_data_proc.json.bin" => opcode >> 6 & 0xF == 0xD,
        _ => false,
    }
}

#[test]
fn every_instruction_matches() {
    let mut files = sorted_files(&testdata("gba", "arm7tdmi"));
    files.retain(|path| path.extension().is_some_and(|extension| extension == "bin"));
    assert_eq!(files.len(), 45);

    let mut total = 0;
    let mut failures = Vec::new();
    for file in files {
        let name = file.file_name().unwrap().to_str().unwrap();
        let data = fs::read(&file).unwrap();
        let mut words = Words(&data);
        assert_eq!(words.next(), 0xD33D_BAE0);
        let count = words.next();
        let mut failure = None;
        for _ in 0..count {
            let mut case = Case::read(name, &mut words);
            if is_flag_setting_multiply(name, case.opcode) {
                case.expected.cpsr = case.expected.cpsr & !FLAG_C | case.initial.cpsr & FLAG_C;
            }
            if is_excluded(name, case.opcode) {
                continue;
            }
            total += 1;
            // 同じ種類の失敗は、最初の1件だけを出す。
            if failure.is_none() {
                failure = run(&case).err();
            }
        }
        failures.extend(failure.map(|message| format!("{name} {message}")));
    }
    assert_no_failures(&failures);
    println!("{total} 件が一致");
}
