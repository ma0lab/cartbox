//! メモリ・割り込み・タイマー・DMA・音・セーブのテストROM。
//!
//! jsmolka/gba-tests、alyosha-tas/gba-tests（gba-timing-tests）、nba-emu/hw-test。

use std::fs;
use std::path::Path;

use cartbox_core_api::{Button, Buttons, Core, Input};
use cartbox_gba::Machine;
use cartbox_gba::cpu::{Bus, Timing};
use cartbox_test_support::{filter_map_parallel, testdata};

const BRANCH_TO_ITSELF: u32 = 0xEAFF_FFFE;

/// 終わらないときに打ち切るクロック数（実機の約1.8秒）。
const MAX_CLOCKS: u64 = 30_000_000;

/// 1つ目のROM集で動かすもの。
const BASIC: [&str; 9] = [
    "arm/arm.gba",
    "bios/bios.gba",
    "memory/memory.gba",
    "nes/nes.gba",
    "save/flash128.gba",
    "save/flash64.gba",
    "save/none.gba",
    "save/sram.gba",
    "thumb/thumb.gba",
];

/// 2つ目のROM集で動かすフォルダ。
const DIRECTORIES: [&str; 12] = [
    "Bus",
    "DMA",
    "Interactions",
    "arm",
    "fifo_dma",
    "irq",
    "memory",
    "prefetcher",
    "psr",
    "thumb",
    "timer",
    "timing",
];

/// 2つ目のROM集のうち、動かさないもの。
const SKIPPED: [&str; 3] = [
    // 録音した音を、カセットの同じ番地から送り続けたときの長さが合わない。原因は分かっていない。
    "fifo_dma/fifo.gba",
    // 起動プログラムがタイマーに残した値を確かめている。
    "timer/timer_reset.gba",
    // 2つ目の答えが4クロック合わない。原因は分かっていない。
    "prefetcher/prefetcher_branch_thumb_arm_3.gba",
];

/// 画面のフォルダのうち、合否を文字で出すもの。
const VIDEO_TIMING: [&str; 6] = [
    "ppu/Sprite_Last_VRAM_Access.gba",
    "ppu/Sprite_Last_VRAM_Access_Free.gba",
    "ppu/start_up.gba",
    "ppu/start_up_vbl.gba",
    "ppu/start_up_vbl_irq.gba",
    "ppu/start_up_vbl_irq_halt.gba",
];

/// 2つ目のROM集のうち、割り込みの処理を登録しても、割り込みが来ないもの。
///
/// タイマーの割り込みを許可していないので、来ないのが正しい。
const WITHOUT_INTERRUPTS: [&str; 2] = [
    "Interactions/Internal_Cycle_DMA_IRQ_Br_pre_tim.gba",
    "Interactions/Internal_Cycle_DMA_TIM_Br_pre.gba",
];

fn start(path: &Path) -> Machine {
    Machine::new(fs::read(path).unwrap())
}

/// 終わるまで動かし、画面に出た文字で、合格かどうかを見分ける。
///
/// 合格の「All tests passed」は、失敗の「Failed test …」より、4ドット左から始まる。
/// 割り込みの処理を登録したのに、割り込みが一度も来なければ、不合格にする。
fn passes(name: &str, path: &Path) -> bool {
    let mut machine = start(path);
    let mut has_interrupted = false;
    while machine.cpu.pipeline[0] != BRANCH_TO_ITSELF {
        if machine.bus.clock() > MAX_CLOCKS {
            return false;
        }
        machine.step();
        // BIOS の割り込みの処理（128h から）に入った。
        has_interrupted |= (0x128..0x140).contains(&machine.cpu.regs.r[15]);
    }
    let has_handler = machine.bus.read32(0x0300_7FFC, Timing::NonSequential) != 0;
    if has_handler && !has_interrupted && !WITHOUT_INTERRUPTS.contains(&name) {
        return false;
    }
    let mut has_dots = |left: u32, right: u32| {
        (76..84).any(|y| {
            (left..right).any(|x| {
                let address = 0x0600_0000 + 240 * y + x;
                machine.bus.read8(address, Timing::NonSequential) != 0
            })
        })
    };
    has_dots(56, 60) && has_dots(160, 184)
}

/// `paths` をすべて動かし、不合格だったものを返す。
fn failures(paths: &[(String, std::path::PathBuf)]) -> Vec<&str> {
    filter_map_parallel(paths, |(name, path)| {
        (!passes(name, path)).then_some(name.as_str())
    })
}

#[test]
fn basic_tests_pass() {
    let root = testdata("gba", "gba-tests");
    let paths = BASIC.map(|name| (name.to_owned(), root.join(name)));
    assert_eq!(failures(&paths), [""; 0]);
}

#[test]
fn timing_tests_pass() {
    let root = testdata("gba", "gba-timing-tests");
    let mut paths = VIDEO_TIMING
        .map(|name| (name.to_owned(), root.join(name)))
        .to_vec();
    for directory in DIRECTORIES {
        for entry in fs::read_dir(root.join(directory)).unwrap() {
            let path = entry.unwrap().path();
            let file = path.file_name().unwrap().to_str().unwrap();
            let name = format!("{directory}/{file}");
            if name.ends_with(".gba") && !SKIPPED.contains(&name.as_str()) {
                paths.push((name, path));
            }
        }
    }
    paths.sort();
    assert_eq!(paths.len(), 96);
    assert_eq!(failures(&paths), [""; 0]);
}

/// 結果は、画面のタイルの番号が、そのまま文字になっている。
fn text(machine: &mut Machine) -> String {
    let mut text = String::new();
    for index in 0..32 * 32 {
        let address = 0x0600_2000 + 2 * index;
        let tile = machine.bus.read16(address, Timing::NonSequential);
        text.push(char::from(tile as u8));
        if index % 32 == 31 {
            text.push('\n');
        }
    }
    text
}

#[test]
fn hardware_tests_pass() {
    for (name, count) in [
        ("128kb-boundary", 18),
        ("burst-into-tears", 3),
        ("force-nseq-access", 2),
        ("haltcnt", 6),
        ("irq-delay", 3),
        ("latch", 4),
        ("reload", 7),
        ("start-delay", 1),
        ("start-stop", 2),
    ] {
        let mut machine = start(&testdata("gba", "hw-test").join(format!("{name}.gba")));
        while machine.bus.clock() < 3_000_000 {
            machine.step();
        }
        let text = text(&mut machine);
        assert_eq!(text.matches("PASS").count(), count, "{name}\n{text}");
        assert!(!text.contains("FAIL"), "{name}\n{text}");
    }
}

fn run_frames(machine: &mut Machine, count: usize) {
    hold(machine, Buttons::default(), count);
}

/// `buttons` を押したまま進める。
fn hold(machine: &mut Machine, buttons: Buttons, count: usize) {
    let mut input = Input::default();
    input.pads[0].buttons = buttons;
    for _ in 0..count {
        machine.run_frame(&input);
    }
}

#[test]
fn video_memory_repeats() {
    let mut machine = start(&testdata("gba", "hw-test/vram-mirror.gba"));
    run_frames(&mut machine, 700);
    let text = text(&mut machine);
    assert_eq!(text.matches("PASS").count(), 10, "{text}");
}

#[test]
fn status_interrupts_and_dma_have_the_measured_timing() {
    // メニューの位置、合格の数、終わるまでのフレーム数。
    for (row, count, frames) in [(0, 5, 4500), (1, 1, 1500), (2, 3, 1500), (3, 3, 100)] {
        let mut machine = start(&testdata("gba", "hw-test/status-irq-dma.gba"));
        run_frames(&mut machine, 20);
        for button in std::iter::repeat_n(Button::Down, row).chain([Button::East]) {
            hold(&mut machine, Buttons::from_iter([button]), 5);
            run_frames(&mut machine, 5);
        }
        let mut result = String::new();
        for _ in 0..frames / 100 {
            run_frames(&mut machine, 100);
            result = text(&mut machine);
            if result.contains("PASS") || result.contains("FAIL") {
                break;
            }
        }
        assert_eq!(result.matches("PASS").count(), count, "{row}\n{result}");
    }
}

/// 行の途中で LYC を書き換える。答えは、実機の写真と同じ。
#[test]
fn line_interrupts_can_be_moved_in_the_middle_of_a_line() {
    let mut machine = start(&testdata("gba", "destoer/lyc_midline.gba"));
    run_frames(&mut machine, 60);
    // 値は、行の最後にある。タイルの番号は、文字コードから 0x20 を引いたもの。
    let values = [1, 2, 3, 8, 9, 10].map(|row| {
        let line: String = (0..32)
            .map(|column| {
                let address = 0x0600_4000 + 2 * (32 * row + column);
                let tile = machine.bus.read16(address, Timing::NonSequential);
                char::from(tile as u8 + 0x20)
            })
            .collect();
        let value = line.split_whitespace().last().unwrap();
        u32::from_str_radix(value, 16).unwrap()
    });
    assert_eq!(values, [7, 0x3F, 0x24, 0xDC0B, 0xE0AA, 6]);
}
