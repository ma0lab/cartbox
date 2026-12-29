//! ps1-tests の gte-fuzz。実機で記録した、レジスタの値と計算の結果を比べる。

use std::fs;

use cartbox_ps1::cpu::gte::Gte;
use cartbox_test_support::{assert_no_failures, testdata};

/// `r[番号] = 0x値` を読む。
fn register(line: &str) -> (usize, u32) {
    let (register, value) = line.split_once(" = 0x").unwrap();
    let register = register.trim_start_matches("r[").trim_end_matches(']');
    let value = u32::from_str_radix(value, 16).unwrap();
    (register.parse().unwrap(), value)
}

/// `GTE 0x01 RTPS (sf=0, lm=1, tx=2, vx=1, mx=0)` を、命令に直す。
fn opcode(line: &str) -> u32 {
    let number = u32::from_str_radix(&line[6..8], 16).unwrap();
    let (_, options) = line.split_once('(').unwrap();
    let options = options.trim_end_matches(')').split(", ");
    options.fold(number, |opcode, option| {
        let (name, value) = option.split_once('=').unwrap();
        let place = match name {
            "lm" => 10,
            "tx" => 13,
            "vx" => 15,
            "mx" => 17,
            "sf" => 19,
            _ => panic!("知らない設定: {name}"),
        };
        opcode | value.parse::<u32>().unwrap() << place
    })
}

#[test]
fn every_command_matches_the_console() {
    let path = "ps1-tests/gte-fuzz/gte_valid_0xc0ffee_50.log";
    let log = fs::read_to_string(testdata("ps1", path)).unwrap();
    let mut gte = Gte::default();
    let (mut command, mut count) = ("", 0);
    let mut failures: Vec<String> = Vec::new();
    let mut failed = "";
    for line in log.lines() {
        if let Some(line) = line.strip_prefix("> ") {
            let (register, value) = register(line);
            gte.write(register, value);
            command = "読み書きだけ";
        } else if line.starts_with("GTE ") {
            command = line;
            gte.execute(opcode(line));
        } else if let Some(line) = line.strip_prefix("< ") {
            let (register, expected) = register(line);
            count += 1;
            let actual = gte.read(register);
            // 1つの計算につき、最初の違いだけを出す。
            if actual != expected && failed != command {
                failed = command;
                failures.push(format!("{command} r[{register}] {actual:#010x} {line}"));
            }
        }
    }
    assert_eq!(count, 64 * 50 * 23);
    assert_no_failures(&failures);
}
