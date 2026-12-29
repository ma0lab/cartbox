//! Blargg のテストROM。結果は、通信ケーブルかカセットのRAMに文字で出る。

use std::fs;

use cartbox_core_api::{CARTRIDGE_SAVE, Core};
use cartbox_gb::Machine;
use cartbox_test_support::testdata;

/// 終わらないときに打ち切る命令数。
const MAX_STEPS: u64 = 100_000_000;

fn run(path: &str) -> String {
    let rom = fs::read(testdata("gb", "blargg").join(path)).unwrap();
    let mut machine = Machine::new(rom).unwrap();
    let mut output = String::new();
    for _ in 0..MAX_STEPS {
        machine.step();
        if let Some(byte) = machine.bus.take_serial_output() {
            output.push(char::from(byte));
            if output.contains("Passed") || output.contains("Failed") {
                return output;
            }
        }
        assert!(!machine.cpu.is_locked(), "{path}: 停止した\n{output}");
    }
    panic!("{path}: 終わらない\n{output}");
}

#[test]
fn cpu_instrs_individual() {
    for name in [
        "01-special",
        "02-interrupts",
        "03-op sp,hl",
        "04-op r,imm",
        "05-op rp",
        "06-ld r,r",
        "07-jr,jp,call,ret,rst",
        "08-misc instrs",
        "09-op r,r",
        "10-bit ops",
        "11-op a,(hl)",
    ] {
        let output = run(&format!("cpu_instrs/individual/{name}.gb"));
        assert!(output.contains("Passed"), "{output}");
    }
}

#[test]
fn cpu_instrs_combined() {
    let output = run("cpu_instrs/cpu_instrs.gb");
    println!("{output}");
    assert!(output.contains("Passed"), "{output}");
}

/// 結果をカセットのRAMに書くテスト。合格なら `Ok`、どちらでも画面に出た文字を返す。
fn run_with_memory(path: &str) -> Result<String, String> {
    /// 結果の番号のあとに書かれる目印。
    const MARK: [u8; 3] = [0xDE, 0xB0, 0x61];
    const RUNNING: u8 = 0x80;

    let mut rom = fs::read(testdata("gb", "blargg").join(path)).unwrap();
    // 結果を読めるよう、電池とRAMのあるカセットにする。
    rom[0x0147] = 0x03;
    rom[0x0149] = 2;
    let mut machine = Machine::new(rom).unwrap();
    let mut is_running = false;
    for _ in 0..MAX_STEPS {
        machine.step();
        let memory = machine.save(CARTRIDGE_SAVE).unwrap();
        if memory[1..4] != MARK {
            continue;
        }
        is_running |= memory[0] == RUNNING;
        if is_running && memory[0] != RUNNING {
            let text = memory[4..].split(|byte| *byte == 0).next().unwrap();
            let text = String::from_utf8_lossy(text).into_owned();
            return if memory[0] == 0 { Ok(text) } else { Err(text) };
        }
    }
    panic!("{path}: 終わらない");
}

/// 音の12個のテスト。`last` は、機種で名前が違う12番目。
fn check_sound(directory: &str, last: &str) {
    let failures: Vec<_> = [
        "01-registers",
        "02-len ctr",
        "03-trigger",
        "04-sweep",
        "05-sweep details",
        "06-overflow on trigger",
        "07-len sweep period sync",
        "08-len ctr during power",
        "09-wave read while on",
        "10-wave trigger while on",
        "11-regs after power",
        last,
    ]
    .into_iter()
    .filter_map(|name| run_with_memory(&format!("{directory}/rom_singles/{name}.gb")).err())
    .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn dmg_sound_individual() {
    check_sound("dmg_sound", "12-wave write while on");
}

#[test]
fn cgb_sound_individual() {
    check_sound("cgb_sound", "12-wave");
}

#[test]
fn interrupt_time() {
    let result = run_with_memory("interrupt_time/interrupt_time.gb");
    assert!(result.is_ok(), "{}", result.unwrap_err());
}

#[test]
fn dmg_sound_combined() {
    let result = run_with_memory("dmg_sound/dmg_sound.gb");
    assert!(result.is_ok(), "{}", result.unwrap_err());
}
