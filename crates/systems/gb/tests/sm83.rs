//! SingleStepTests/sm83。全命令を1つずつ、レジスタ・メモリ・サイクルごとの読み書きまで比べる。

use std::collections::HashMap;
use std::fs;

use cartbox_gb::cpu::{Bus, Cpu, Registers, Stop};
use cartbox_test_support::{assert_no_failures, sorted_files, testdata};
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    name: String,
    initial: State,
    #[serde(rename = "final")]
    expected: State,
    cycles: Vec<(u16, u8, String)>,
}

#[derive(Deserialize)]
struct State {
    a: u8,
    f: u8,
    b: u8,
    c: u8,
    d: u8,
    e: u8,
    h: u8,
    l: u8,
    sp: u16,
    pc: u16,
    ime: u8,
    #[serde(default)]
    ei: u8,
    ram: Vec<(u16, u8)>,
}

impl State {
    fn registers(&self) -> Registers {
        Registers {
            a: self.a,
            f: self.f,
            b: self.b,
            c: self.c,
            d: self.d,
            e: self.e,
            h: self.h,
            l: self.l,
            sp: self.sp,
            pc: self.pc,
        }
    }
}

#[derive(Debug, PartialEq)]
enum Cycle {
    Read(u16, u8),
    Write(u16, u8),
    Idle,
}

struct TestBus {
    ram: HashMap<u16, u8>,
    cycles: Vec<Cycle>,
}

impl Bus for TestBus {
    fn read(&mut self, address: u16) -> u8 {
        let value = self.ram.get(&address).copied().unwrap_or(0xFF);
        self.cycles.push(Cycle::Read(address, value));
        value
    }

    fn write(&mut self, address: u16, value: u8) {
        self.ram.insert(address, value);
        self.cycles.push(Cycle::Write(address, value));
    }

    fn idle(&mut self) {
        self.cycles.push(Cycle::Idle);
    }

    fn pending_interrupts(&self) -> u8 {
        0
    }

    fn stop(&mut self) -> Stop {
        Stop::Stopped
    }

    fn stopped_cycle(&mut self) -> bool {
        self.idle();
        false
    }

    fn acknowledge_interrupt(&mut self, _: u32) {}
}

fn run(case: &Case) -> Result<(), String> {
    let mut cpu = Cpu::default();
    cpu.regs = case.initial.registers();
    cpu.ime = case.initial.ime != 0;
    let mut bus = TestBus {
        ram: case.initial.ram.iter().copied().collect(),
        cycles: Vec::new(),
    };
    let expected_cycles: Vec<_> = case
        .cycles
        .iter()
        .map(|(address, value, kind)| match kind.as_str() {
            "r-m" => Cycle::Read(*address, *value),
            "-wm" => Cycle::Write(*address, *value),
            "---" => Cycle::Idle,
            other => panic!("知らないサイクル: {other}"),
        })
        .collect();

    cpu.step(&mut bus);
    // HALT・STOP のデータには、止まっている間のサイクルも入っている。
    while bus.cycles.len() < expected_cycles.len()
        && matches!(case.name.get(..2), Some("76" | "10"))
    {
        cpu.step(&mut bus);
    }

    let check = |label: &str, ok: bool, detail: &dyn Fn() -> String| {
        if ok {
            Ok(())
        } else {
            Err(format!("{} の{label}: {}", case.name, detail()))
        }
    };
    let expected = case.expected.registers();
    check("レジスタ", cpu.regs == expected, &|| {
        format!("\n  期待 {expected:x?}\n  実際 {:x?}", cpu.regs)
    })?;
    check(
        "割り込み許可",
        cpu.ime == (case.expected.ime != 0) && cpu.ime_scheduled == (case.expected.ei != 0),
        &|| format!("ime={} 予約={}", cpu.ime, cpu.ime_scheduled),
    )?;
    for (address, value) in &case.expected.ram {
        let actual = bus.ram.get(address);
        check("メモリ", actual == Some(value), &|| {
            format!("{address:04x} 期待 {value:02x} 実際 {actual:02x?}")
        })?;
    }
    check("サイクル", bus.cycles == expected_cycles, &|| {
        format!("\n  期待 {expected_cycles:x?}\n  実際 {:x?}", bus.cycles)
    })
}

#[test]
fn every_instruction_matches() {
    let mut files = sorted_files(&testdata("gb", "sm83"));
    files.retain(|path| {
        path.extension()
            .is_some_and(|extension| extension == "json")
    });
    assert_eq!(files.len(), 500);

    let mut total = 0;
    let mut failures = Vec::new();
    for file in files {
        let cases: Vec<Case> = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        total += cases.len();
        // 同じ命令の失敗は、最初の1件だけを出す。
        failures.extend(cases.iter().find_map(|case| run(case).err()));
    }
    assert_no_failures(&failures);
    println!("{total} 件が一致");
}
