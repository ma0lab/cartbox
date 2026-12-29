//! mooneye-test-suite。実機で確認された、時間の細かい動きのテスト。

use std::fs;
use std::path::{Path, PathBuf};

use cartbox_gb::Machine;
use cartbox_test_support::{filter_map_parallel, testdata};

/// 終わらないときに打ち切るサイクル数（実機の20秒）。
const MAX_CYCLES: u64 = 20 * 1_048_576;

/// 初代 GB ではない機種だけの項目。ファイル名の末尾で見分ける。
const OTHER_MODELS: &[&str] = &["-S", "-dmg0", "-mgb", "-sgb", "-sgb2"];

/// まだ通らない項目。先頭が一致するものと、その理由。
const NOT_YET: &[(&str, &str)] = &[(
    "emulator-only/mbc1/multicart",
    "複数のゲームが入ったカセット",
)];

/// GBカラーで通る項目。
///
/// ROM は白黒専用と書かれているので、カラー対応に書き換えて動かす。`misc` のほかの項目は、
/// 白黒専用のソフトをカラーの本体で動かしたときの値を期待しているので、使わない。
const COLOR: &[&str] = &[
    "misc/boot_div-cgbABCDE.gb",
    "misc/ppu/vblank_stat_intr-C.gb",
];

fn passes(rom: Vec<u8>) -> bool {
    let Ok(mut machine) = Machine::new(rom) else {
        return false;
    };
    let mut output = Vec::new();
    while machine.bus.cycles() < MAX_CYCLES && !machine.cpu.is_locked() {
        machine.step();
        if let Some(byte) = machine.bus.take_serial_output() {
            output.push(byte);
            // 最後に、合格なら決まった6つの値、失敗なら 42 を6つ送る。
            if output.ends_with(&[3, 5, 8, 13, 21, 34]) {
                return true;
            }
            if output.ends_with(&[0x42; 6]) {
                return false;
            }
        }
    }
    false
}

fn collect_roms(directory: &Path, roms: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_roms(&path, roms);
        } else if path.extension().is_some_and(|extension| extension == "gb") {
            roms.push(path);
        }
    }
}

#[test]
fn matches_the_known_results() {
    let root = testdata("gb", "mooneye");
    let mut roms = Vec::new();
    for directory in ["acceptance", "emulator-only"] {
        collect_roms(&root.join(directory), &mut roms);
    }
    roms.retain(|path| {
        let name = path.file_stem().unwrap().to_str().unwrap();
        !OTHER_MODELS.iter().any(|suffix| name.ends_with(suffix))
    });
    roms.sort();
    assert!(roms.len() > 80, "{} 本しかない", roms.len());

    let unexpected = filter_map_parallel(&roms, |path| unexpected_result(&root, path));
    assert!(unexpected.is_empty(), "\n{}", unexpected.join("\n"));
}

#[test]
fn color_matches_the_known_results() {
    let root = testdata("gb", "mooneye");
    for name in COLOR {
        let mut rom = fs::read(root.join(name)).unwrap();
        rom[0x0143] = 0x80;
        assert!(passes(rom), "{name}");
    }
}

fn unexpected_result(root: &Path, path: &Path) -> Option<String> {
    let name = path.strip_prefix(root).unwrap().to_str().unwrap();
    let reason = NOT_YET
        .iter()
        .find(|(prefix, _)| name.starts_with(prefix))
        .map(|(_, reason)| reason);
    match (passes(fs::read(path).unwrap()), reason) {
        (true, None) | (false, Some(_)) => None,
        (false, None) => Some(format!("失敗: {name}")),
        (true, Some(reason)) => Some(format!("合格に変わった（{reason}）: {name}")),
    }
}
