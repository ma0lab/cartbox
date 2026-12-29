//! 互換BIOSの機能を、ゲームから呼ぶのと同じ方法で、1つずつ確かめる。

#[path = "console/calls.rs"]
mod calls;
mod console;

use std::cell::RefCell;

use calls::{NONE, text_of};
use cartbox_core_api::{Button, Buttons, Pad, PadKind, Stick};
use cartbox_ps1::Machine;
use cartbox_ps1::cpu::{Bus, Size};
use console::{A, B, Console, STACK};

const C: u32 = 0xC0;

/// テストで使うメモリ。
const MEMORY: u32 = 0x8001_0000;
const CODE: u32 = 0x8002_0000;
/// 通信の部品の、最初のレジスタ。
const SERIAL: u32 = 0x1F80_1040;

const S0: usize = 16;

impl Console {
    /// `address` の関数を呼んで、戻り値を返す。
    fn jump(&mut self, address: u32, arguments: &[u32]) -> u32 {
        self.enter(address, arguments);
        self.finish()
    }

    fn read_text(&mut self, address: u32) -> String {
        text_of(&self.bytes(address, 0x100))
    }

    fn print(&mut self, format: &str, arguments: &[u32]) -> String {
        let format = self.text(MEMORY + 0x1000, format);
        self.output.clear();
        self.call(A, 0x3F, &[&[format], arguments].concat());
        std::mem::take(&mut self.output)
    }

    fn wait_frames(&mut self, count: u64) {
        self.watch_frames(count, |_| ());
    }

    /// 1命令ごとに `watch` を呼びながら、`count` 画面を待つ。
    fn watch_frames(&mut self, count: u64, watch: impl Fn(&Machine)) {
        let end = self.machine.bus.frames() + count;
        let cpu = &mut self.machine.cpu;
        // その場で止まり続ける命令。
        cpu.pc = CODE + 0x8000;
        cpu.branch = Default::default();
        self.write(CODE + 0x8000, &0x1000_FFFF_u32.to_le_bytes());
        self.run_until(|machine| {
            watch(machine);
            machine.bus.frames() >= end && (CODE + 0x8000..=CODE + 0x8004).contains(&machine.cpu.pc)
        });
    }
}

#[test]
fn memory_map_is_the_documented_one() {
    let mut console = Console::new(Vec::new());
    // 0番地は、読まれても困らない値にしてある。
    let start = [0, 4, 8, 12].map(|address| console.word(address));
    assert_eq!(start, [3, 0x275A_0C80, 0x0340_0008, 0]);
    let vector = [0x80, 0x84, 0x88, 0x8C].map(|address| console.word(address));
    assert_eq!(vector, [0x3C1A_0000, 0x275A_0C80, 0x0340_0008, 0]);
    for (index, size) in [(0, 4 * 8), (1, 4), (2, 4 * 0xC0), (4, 16 * 0x1C)] {
        assert_eq!(console.word(0x104 + 8 * index), size, "{index}");
        let address = console.word(0x100 + 8 * index);
        assert!((0xA000_E000..0xA001_0000).contains(&address));
    }
    assert_eq!(console.word(0x60), 2);
    let table = console.call(B, 0x56, &[]);
    assert_eq!(console.word(table + 4 * 6), 0xC80);
    // C(80h) から先は、B(00h) からと重なる。
    assert_eq!(console.call(B, 0x57, &[]), table + 4 * 0x80);
}

/// ゲームが直接書き換える場所。資料の kernelbios の「BIOS Patches」にある。
#[test]
fn games_can_patch_the_kernel() {
    let mut console = Console::new(Vec::new());
    let first: Vec<_> = (0..14)
        .map(|index| console.word(0xC80 + 4 * index))
        .collect();
    assert_eq!(
        first,
        [
            0,
            0,
            0x241A_0100,
            0x8F5A_0008,
            0,
            0x8F5A_0000,
            0,
            0x235A_0008,
            0xAF41_0004,
            0xAF42_0008,
            0xAF43_000C,
            0xAF5F_007C,
            0x4002_6800,
            0,
        ]
    );
    for address in (0xCF0..0xD10).step_by(4) {
        assert_eq!(console.word(address), 0);
    }
    // 設定の置き場の番地を、A(9Dh) の命令から読み取る。
    let function = console.word(0x200 + 4 * 0x9D);
    let (high, low) = (console.word(function), console.word(function + 4));
    assert_eq!((high >> 26, low >> 26), (0x0F, 0x23));
    let place = (high << 16).wrapping_add(low as u16 as i16 as u32) - 8;
    assert_eq!(
        [0, 4, 8].map(|offset| console.word(place + offset)),
        [4, 16, STACK]
    );
    // B(5Bh) からのずれで、振動の値の置き場を決める機能。
    let function = console.word(0x874 + 4 * 0x5B);
    assert_eq!(console.word(function + 0x7A0) >> 26, 2);
}

#[test]
fn texts_are_handled() {
    let mut console = Console::new(Vec::new());
    let text = console.text(MEMORY, "aaab,,c");
    let other = console.text(MEMORY + 0x40, "aab");
    let target = MEMORY + 0x80;
    for (number, arguments, expected) in [
        (0x1B, vec![text], 7),
        (0x1B, vec![0], 0),
        (0x17, vec![text, text], 0),
        (
            0x17,
            vec![text, other],
            u32::from(b'a').wrapping_sub(b'b'.into()),
        ),
        (0x17, vec![0, other], NONE),
        (0x17, vec![text, 0], 1),
        (0x18, vec![text, other, 2], 0),
        (0x1C, vec![text, b'b'.into()], text + 3),
        (0x1E, vec![text, 0], text + 7),
        (0x1C, vec![text, b'z'.into()], 0),
        (0x1D, vec![text, b'a'.into()], text + 2),
        (0x20, vec![text, other], text),
        (0x21, vec![text, other], 4),
        (0x22, vec![other, text + 3], 2),
        // 途中まで同じだったときに、戻らない不具合。
        (0x24, vec![text, other], 0),
        (0x24, vec![text, other + 1], text + 2),
        (0x25, vec![b'a'.into()], b'A'.into()),
        (0x26, vec![b'Z'.into()], b'z'.into()),
        (0x0A, vec![b'z'.into()], 35),
        (0x0A, vec![b'-'.into()], 9_999_999),
        (0x0E, vec![-5_i32 as u32], 5),
        (0x19, vec![target, text], target),
        (0x16, vec![target, other, 2], target),
    ] {
        assert_eq!(console.call(A, number, &arguments), expected, "{number:x}");
    }
    assert_eq!(console.read_text(target), "aaab,,caa");
    console.call(A, 0x1A, &[target, other, 6]);
    assert_eq!(console.bytes(target, 8), b"aab\0\0\0ca");
}

#[test]
fn texts_are_split() {
    let mut console = Console::new(Vec::new());
    for (list, expected) in [
        (",", &["", "TEXT", "END"][..]),
        (",.", &["", "", "TEXT", "", "", "END"]),
    ] {
        let list = console.text(MEMORY, list);
        let mut text = console.text(MEMORY + 0x10, ",,TEXT,,,END");
        let mut tokens = Vec::new();
        loop {
            let token = console.call(A, 0x23, &[text, list]);
            if token == 0 {
                break;
            }
            tokens.push(console.read_text(token));
            text = 0;
        }
        assert_eq!(tokens, expected);
    }
}

#[test]
fn numbers_are_read_from_texts() {
    let mut console = Console::new(Vec::new());
    let end = MEMORY + 0x40;
    for (number, text, base, value, length) in [
        (0x0D, " \t-12x", 10, -12, 5),
        (0x0D, "0x1Fg", 10, 0x1F, 4),
        (0x0D, "0b101", 16, 5, 5),
        (0x0D, "o17", 10, 0o17, 3),
        (0x0D, "ff", 16, 0xFF, 2),
        (0x0D, "12", 99, 12, 2),
        (0x0C, "-1", 10, 0, 0),
    ] {
        let place = console.text(MEMORY, text);
        let result = console.call(A, number, &[place, end, base]);
        assert_eq!(result as i32, value, "{text}");
        assert_eq!(console.word(end), place + length, "{text}");
    }
    for (text, value) in [("-42", -42), ("017", 0o17), ("0x10", 16), ("0", 0)] {
        let place = console.text(MEMORY, text);
        assert_eq!(console.call(A, 0x10, &[place]) as i32, value, "{text}");
    }
    let place = console.text(MEMORY, "77,");
    assert_eq!(console.call(A, 0x12, &[place, end]), place + 2);
    assert_eq!(console.word(end), 77);
}

#[test]
fn values_are_printed() {
    let mut console = Console::new(Vec::new());
    let name = console.text(MEMORY, "cart");
    for (format, arguments, expected) in [
        ("%d %i %u", vec![NONE, 5, NONE], "-1 5 4294967295"),
        (
            "%x %X %#x %08x",
            vec![0xAB, 0xAB, 0xAB, 0xAB],
            "ab AB 0xab 000000ab",
        ),
        (
            "%5d|%-5d|%05d",
            vec![42, 42, -42_i32 as u32],
            "   42|42   |-0042",
        ),
        ("%+d % d", vec![1, 2], "+1  2"),
        ("%*d|%.3d", vec![-4_i32 as u32, 7, 7], "7   |007"),
        ("%s|%6s|%-6s|%.2s", vec![name; 4], "cart|  cart|cart  |ca"),
        ("%c%%%o", vec![b'A'.into(), 8], "A%10"),
        ("%hd", vec![0x1_FFFF], "-1"),
        ("%s", vec![0], "<NULL>"),
    ] {
        assert_eq!(console.print(format, &arguments), expected, "{format}");
    }
    console.print("12345%n", &[MEMORY + 0x100]);
    assert_eq!(console.word(MEMORY + 0x100), 5);
    console.call(A, 0x3E, &[name]);
    assert_eq!(console.output, "cart");
}

#[test]
fn memory_is_copied_and_compared() {
    let mut console = Console::new(Vec::new());
    let (from, to) = (MEMORY, MEMORY + 0x40);
    console.write(from, b"abcdefgh");
    assert_eq!(console.call(A, 0x2A, &[to, from, 8]), to);
    assert_eq!(console.bytes(to, 8), b"abcdefgh");
    assert_eq!(console.call(A, 0x2A, &[0, from, 8]), 0);
    assert_eq!(console.call(A, 0x27, &[from, to + 1, 2]), from);
    assert_eq!(console.bytes(to, 4), b"aabd");
    assert_eq!(console.call(A, 0x2B, &[to, 0x1FF, 3]), to);
    assert_eq!(console.bytes(to, 4), [0xFF, 0xFF, 0xFF, b'd']);
    assert_eq!(console.call(A, 0x2B, &[to, 0, 0]), 0);
    console.call(A, 0x28, &[to, 2]);
    assert_eq!(console.bytes(to, 3), [0, 0, 0xFF]);
    // 重なっていても、正しく写す。
    console.call(A, 0x2C, &[from + 2, from, 6]);
    assert_eq!(console.bytes(from, 8), b"ababcdef");
    console.call(A, 0x2C, &[from, from + 2, 6]);
    assert_eq!(console.bytes(from, 8), b"abcdefef");
    assert_eq!(console.call(A, 0x2E, &[from, b'c'.into(), 8]), from + 2);
    assert_eq!(console.call(A, 0x2E, &[from, b'z'.into(), 8]), 0);
    // 違っていた値の、1つ先の差を返す不具合。
    console.write(from, &[1, 2, 9]);
    console.write(to, &[1, 3, 4]);
    assert_eq!(console.call(A, 0x2D, &[from, to, 3]), 5);
    assert_eq!(console.call(A, 0x2D, &[from, from, 3]), 0);
}

#[test]
fn heap_blocks_are_reused() {
    let mut console = Console::new(Vec::new());
    // 用意するまでは、割り当てられない。
    assert_eq!(console.call(A, 0x33, &[4]), 0);
    console.call(A, 0x39, &[MEMORY, 0x100]);
    let first = console.call(A, 0x33, &[5]);
    let second = console.call(A, 0x33, &[0x40]);
    assert_eq!((first, second), (MEMORY + 4, MEMORY + 0x10));
    for size in [0x100, NONE - 3, NONE] {
        assert_eq!(console.call(A, 0x33, &[size]), 0, "{size:x}");
    }
    console.write(second, b"keep");
    let moved = console.call(A, 0x38, &[second, 0x60]);
    assert_eq!(console.bytes(moved, 4), b"keep");
    console.call(A, 0x34, &[first]);
    // 続いた空きが、1つにまとまる。
    assert_eq!(console.call(A, 0x37, &[3, 0x10]), first);
    assert_eq!(console.bytes(first, 0x30), [0; 0x30]);
    console.call(A, 0x34, &[first]);
    console.call(A, 0x34, &[moved]);
    assert_eq!(console.call(A, 0x33, &[0xFC]), first);
    let block = console.call(B, 0x00, &[0x10]);
    assert!((0xA000_E000..0xA001_0000).contains(&block));
}

/// `return *a0 - *a1;`
const COMPARE: [u32; 5] = [
    0x8C82_0000, // lw v0, 0(a0)
    0x8CA3_0000, // lw v1, 0(a1)
    0,
    0x03E0_0008, // jr ra
    0x0043_1023, // subu v0, v0, v1
];

#[test]
fn arrays_are_sorted_and_searched() {
    let mut console = Console::new(Vec::new());
    console.write_code(CODE, &COMPARE);
    let mut values = Vec::new();
    console.call(A, 0x30, &[1]);
    let mut expected = 1_u32;
    for _ in 0..50 {
        let value = console.call(A, 0x2F, &[]);
        expected = expected.wrapping_mul(0x41C6_4E6D).wrapping_add(0x3039);
        assert_eq!(value, expected >> 16 & 0x7FFF);
        values.push(value);
    }
    let bytes: Vec<_> = values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    console.write(MEMORY, &bytes);
    let key = MEMORY + 0x1000;
    console.write(key, &values[20].to_le_bytes());
    let search = [key, MEMORY, 50, 4, CODE];
    assert_eq!(console.call(A, 0x35, &search), MEMORY + 80);

    console.call(A, 0x31, &[MEMORY, 50, 4, CODE]);
    let first = values[20];
    values.sort();
    let sorted: Vec<_> = (0..50)
        .map(|index| console.word(MEMORY + 4 * index))
        .collect();
    assert_eq!(sorted, values);
    let place = values.iter().position(|value| *value == first).unwrap() as u32;
    assert_eq!(console.call(A, 0x36, &search), MEMORY + 4 * place);
    console.write(key, &0x8000_u32.to_le_bytes());
    assert_eq!(console.call(A, 0x36, &search), 0);
}

#[test]
fn state_is_saved_and_restored() {
    let mut console = Console::new(Vec::new());
    console.machine.cpu.r[S0] = 0x1234;
    assert_eq!(console.call(A, 0x13, &[MEMORY]), 0);
    console.machine.cpu.r[S0] = 0;
    assert_eq!(console.call(A, 0x14, &[MEMORY, 7]), 7);
    assert_eq!(console.machine.cpu.r[S0], 0x1234);
}

const VBLANK: u32 = 0xF200_0003;

#[test]
fn events_are_delivered() {
    let mut console = Console::new(Vec::new());
    let handle = console.call(B, 0x08, &[5, 2, 0x2000, 0]);
    assert_eq!(handle, 0xF100_0000);
    let deliver = |console: &mut Console, expected| {
        console.call(B, 0x07, &[5, 2]);
        assert_eq!(console.call(B, 0x0B, &[handle]), expected);
        assert_eq!(console.call(B, 0x0B, &[handle]), 0);
    };
    // 許可するまでは、届かない。
    deliver(&mut console, 0);
    console.call(B, 0x0C, &[handle]);
    deliver(&mut console, 1);
    console.call(B, 0x07, &[5, 1]);
    console.call(B, 0x07, &[5, 2]);
    console.call(B, 0x20, &[5, 2]);
    assert_eq!(console.call(B, 0x0B, &[handle]), 0);
    console.call(B, 0x0D, &[handle]);
    deliver(&mut console, 0);
    assert_eq!(console.call(B, 0x0A, &[handle]), 0);
    console.call(B, 0x09, &[handle]);
    for index in 0..16 {
        assert_eq!(
            console.call(B, 0x08, &[5, 2, 0x2000, 0]),
            0xF100_0000 + index
        );
    }
    assert_eq!(console.call(B, 0x08, &[5, 2, 0x2000, 0]), NONE);
}

/// MEMORY の値を1つ増やす。
const COUNT: [u32; 6] = [
    0x3C08_8001, // lui t0, 0x8001
    0x8D09_0000, // lw t1, 0(t0)
    0,
    0x2529_0001, // addiu t1, t1, 1
    0x03E0_0008, // jr ra
    0xAD09_0000, // sw t1, 0(t0)
];

#[test]
fn vblank_calls_the_game() {
    let mut console = Console::new(Vec::new());
    console.write_code(CODE, &COUNT);
    console.open_event(VBLANK, 2, 0x1000, CODE);
    let waiting = console.open_event(VBLANK, 2, 0x2000, 0);
    console.call(B, 0x04, &[3]);
    let start = console.machine.bus.frames();
    for _ in 0..3 {
        assert_eq!(console.call(B, 0x0A, &[waiting]), 1);
    }
    // 数えはじめと V-Blank の順で、1つずれることがある。
    let frames = console.machine.bus.frames() - start;
    assert!((2..=3).contains(&frames), "{frames}");
    assert_eq!(console.word(MEMORY), 3);
    console.call(B, 0x05, &[3]);
    console.wait_frames(2);
    assert_eq!(console.word(MEMORY), 3);
}

#[test]
fn timers_are_set() {
    let mut console = Console::new(Vec::new());
    let event = console.open_event(0xF200_0002, 2, 0x2000, 0);
    assert_eq!(console.call(B, 0x02, &[2, 5000, 0x1001]), 1);
    assert_eq!(console.call(B, 0x04, &[2]), 1);
    assert_eq!(console.call(B, 0x06, &[2]), 1);
    assert!(console.call(B, 0x03, &[2]) < 1000);
    let start = console.machine.bus.clock();
    (0..3).for_each(|_| assert_eq!(console.call(B, 0x0A, &[event]), 1));
    let cycles = console.machine.bus.clock() - start;
    assert!((10_000..17_000).contains(&cycles), "{cycles}");
    assert_eq!(console.call(B, 0x02, &[3, 0, 0]), 0);
    // 前の設定を返す。
    assert_eq!(console.call(C, 0x0A, &[2, 0]), 1);
    assert_eq!(console.call(C, 0x0A, &[2, 1]), 0);
}

#[test]
fn critical_sections_stop_interrupts() {
    let mut console = Console::new(Vec::new());
    console.write_code(CODE, &[0x0000_000C, 0x03E0_0008, 0]);
    let enter = |console: &mut Console| {
        let result = console.jump(CODE, &[1]);
        assert_eq!(console.machine.cpu.cop0.status & 0x401, 0);
        result
    };
    assert_eq!(enter(&mut console), 1);
    assert_eq!(enter(&mut console), 0);
    console.jump(CODE, &[2]);
    assert_eq!(console.machine.cpu.cop0.status & 0x401, 0x401);
    // 番号の無いものは、イベントになる。
    let event = console.open_event(0xF000_0010, 0x4000, 0x2000, 0);
    console.jump(CODE, &[9]);
    assert_eq!(console.call(B, 0x0B, &[event]), 1);
}

#[test]
fn threads_take_turns() {
    let mut console = Console::new(Vec::new());
    // 1つ目のスレッドに戻る。
    console.write_code(
        CODE,
        &[
            0x3C04_FF00, // lui a0, 0xFF00
            0x2409_0010, // addiu t1, zero, 0x10
            0x240A_00B0, // addiu t2, zero, 0xB0
            0x0140_0008, // jr t2
            0x3C10_5555, // lui s0, 0x5555
        ],
    );
    let thread = console.call(B, 0x0E, &[CODE, STACK - 0x1000, 0x77]);
    assert_eq!(thread, 0xFF00_0001);
    console.machine.cpu.r[S0] = 0x1234;
    assert_eq!(console.call(B, 0x10, &[thread]), 1);
    assert_eq!(console.machine.cpu.r[S0], 0x1234);
    let table = console.word(0x110);
    let place = table + 0xC0 + 8;
    assert_eq!(console.word(place + 4 * S0 as u32), 0x5555_0000);
    assert_eq!(console.word(place + 4 * 28), 0x77);
    console.call(B, 0x0F, &[thread]);
    for index in 1..4 {
        assert_eq!(
            console.call(B, 0x0E, &[CODE, STACK, 0]),
            0xFF00_0000 + index
        );
    }
    assert_eq!(console.call(B, 0x0E, &[CODE, STACK, 0]), NONE);
}

#[test]
fn configuration_changes_the_tables() {
    let mut console = Console::new(Vec::new());
    console.call(A, 0x9C, &[20, 6, 0x8010_0000]);
    let place = MEMORY;
    console.call(A, 0x9D, &[place, place + 4, place + 8]);
    let values = [0, 4, 8].map(|offset| console.word(place + offset));
    assert_eq!(values, [20, 6, 0x8010_0000]);
    assert_eq!(console.word(0x114), 6 * 0xC0);
    assert_eq!(console.word(0x124), 20 * 0x1C);
    // 入りきらないときと、スレッドが無いときは、何も変えない。
    let tables = console.bytes(0x100, 0x28);
    for (events, threads) in [(271, 4), (16, 41), (16, 0), (0x924_9249, 1), (1, 1 << 26)] {
        console.call(A, 0x9C, &[events, threads, STACK]);
        assert_eq!(console.bytes(0x100, 0x28), tables, "{events} {threads}");
        console.call(A, 0x9D, &[place, place + 4, place + 8]);
        assert_eq!([0, 4].map(|offset| console.word(place + offset)), [20, 6]);
    }
    // ちょうど入る。
    console.call(A, 0x9C, &[263, 4, STACK]);
    assert_eq!(console.word(0x124), 263 * 0x1C);
    let last = console.word(0x120) + 263 * 0x1C;
    assert!((0xA000_FFE0..=0xA001_0000).contains(&last), "{last:x}");
    assert_eq!(console.call(A, 0xB4, &[0]), 0x1995_1204);
    assert_eq!(console.call(A, 0xB4, &[5]), 2048);
    let version = console.call(A, 0xB4, &[2]);
    assert!(console.read_text(version).starts_with("CARTBOX"));
}

#[test]
fn pictures_are_sent_to_vram() {
    let mut console = Console::new(Vec::new());
    let pixels: Vec<_> = (0..64_u16).flat_map(|value| value.to_le_bytes()).collect();
    console.write(MEMORY, &pixels);
    console.call(A, 0x46, &[8, 1, 16, 4, MEMORY]);
    console.call(A, 0x47, &[8, 101, 16, 4, MEMORY]);
    assert_eq!(console.call(A, 0x4E, &[]), 0);
    let video = console.machine.bus.video();
    for index in 0..64 {
        let (x, y) = (8 + index % 16, 1 + index / 16);
        assert_eq!(video.pixel(x, y), index as u16);
        assert_eq!(video.pixel(x, y + 100), index as u16);
    }
}

#[test]
fn characters_have_their_places() {
    let mut console = Console::new(Vec::new());
    for (code, address) in [
        (0x8140, 0xBFC6_6000),
        (0x817F, NONE),
        (0x8180, 0xBFC6_6000 + 30 * 63),
        (0x81FC, 0xBFC6_6000 + 30 * 146),
        // 数字の0。
        (0x824F, 0xBFC6_6000 + 30 * 147),
        (0x84BE, 0xBFC6_9D68 - 30),
        (0x84BF, NONE),
        // 「亜」と、一番後ろの「腕」。
        (0x889F, 0xBFC6_9D68),
        (0x9872, 0xBFC7_F8DE - 30),
        (0x9873, NONE),
        (0x0041, NONE),
    ] {
        assert_eq!(console.call(B, 0x51, &[code]), address, "{code:x}");
    }
    assert_eq!(console.call(B, 0x53, &[0x88A0]), 30);
}

fn sticks(buttons: &[Button]) -> Pad {
    Pad {
        kind: PadKind::Sticks,
        buttons: buttons.iter().copied().collect::<Buttons>(),
        left: Stick::default(),
        right: Stick::default(),
    }
}

#[test]
fn pads_are_read_every_frame() {
    let mut console = Console::new(Vec::new());
    let buffers = [MEMORY, MEMORY + 0x40];
    console.machine.bus.set_pads(&[sticks(&[Button::South])]);
    console.call(B, 0x12, &[buffers[0], 0x22, buffers[1], 0x22]);
    console.call(B, 0x13, &[]);
    console.wait_frames(2);
    assert_eq!(console.bytes(buffers[0], 5), [0, 0x41, 0xFF, 0xBF, 0]);
    // つないでいないほうは、失敗の印になる。
    assert_eq!(console.bytes(buffers[1], 1), [0xFF]);

    console.machine.bus.set_pads(&[Pad::default(), sticks(&[])]);
    console.wait_frames(2);
    assert_eq!(console.bytes(buffers[0], 1), [0xFF]);
    assert_eq!(console.bytes(buffers[1], 4), [0, 0x41, 0xFF, 0xFF]);

    console.call(B, 0x14, &[]);
    console.machine.bus.set_pads(&[sticks(&[])]);
    console.wait_frames(2);
    assert_eq!(console.bytes(buffers[0], 1), [0xFF]);
}

#[test]
fn simple_pads_are_read_into_one_word() {
    let mut console = Console::new(Vec::new());
    assert_eq!(console.call(B, 0x15, &[1, MEMORY]), 0);
    assert_eq!(console.call(B, 0x15, &[0x2000_0001, MEMORY]), 2);
    console.machine.bus.set_pads(&[sticks(&[Button::Start])]);
    console.wait_frames(2);
    // 1台目が下の半分で、先に届くボタンが上に来る。
    assert_eq!(console.word(MEMORY), 0xFFFF_F7FF);
}

#[test]
fn characters_have_pictures() {
    let mut console = Console::new(Vec::new());
    let mut picture = |code: u32| -> Vec<u16> {
        let address = console.call(B, 0x51, &[code]);
        let bytes = console.bytes(address, 30);
        let rows = bytes.as_chunks::<2>().0.iter();
        rows.map(|row| u16::from_be_bytes(*row)).collect()
    };
    // 全角の空白。
    assert_eq!(picture(0x8140), [0; 15]);
    // 「一」は、横の線が1本。
    let line = picture(0x88EA);
    assert!(line.iter().any(|row| row.count_ones() >= 12));
    assert!(line.iter().filter(|row| **row != 0).count() <= 3);
    // 縦の罫線は、上下がつながる。
    let line = picture(0x84A0);
    assert!(line[0] != 0 && line.iter().all(|row| *row == line[0]));
    // 半角の文字は、1文字15バイトで 21h から並ぶ。
    let letter = |code: u32| 0xBFC7_F8DE + 15 * (code - 0x21);
    let bar = console.bytes(letter(b'|'.into()), 15);
    assert!(bar.iter().filter(|row| **row == bar[7]).count() >= 10);
    assert_ne!(bar[7], 0);
    assert_ne!(console.bytes(letter(b'~'.into()), 15), [0; 15]);
}

/// コントローラーを読み始める。
fn start_pads(console: &mut Console) {
    console.call(B, 0x12, &[MEMORY, 0x22, MEMORY + 0x40, 0x22]);
    console.call(B, 0x13, &[]);
}

#[test]
fn pads_are_read_after_the_game_used_the_port() {
    // 受け取った値を読まずに残したときと、割り込みの印を消さずに残したとき。
    for (control, is_received) in [(0x0003, false), (0x1003, true)] {
        let mut console = Console::new(Vec::new());
        let bus = &mut console.machine.bus;
        bus.set_pads(&[sticks(&[Button::South])]);
        bus.write(SERIAL + 8, Size::Half, 0x0D).unwrap();
        bus.write(SERIAL + 0xE, Size::Half, 0x88).unwrap();
        bus.write(SERIAL + 0xA, Size::Half, control).unwrap();
        bus.write(SERIAL, Size::Byte, 1).unwrap();
        (0..400).for_each(|_| bus.idle(10));
        if is_received {
            bus.read(SERIAL, Size::Byte).unwrap();
        }
        bus.write(SERIAL + 0xA, Size::Half, 0).unwrap();
        start_pads(&mut console);
        console.wait_frames(2);
        let result = console.bytes(MEMORY, 4);
        assert_eq!(result, [0, 0x41, 0xFF, 0xBF], "{control:x}");
    }
}

#[test]
fn pads_can_be_started_and_stopped_during_an_interrupt() {
    for number in [0x13, 0x14] {
        let mut console = Console::new(Vec::new());
        // B(nn) を呼んでから、MEMORY の値を1つ増やす。
        let call = [
            0x27BD_FFE8,          // addiu sp, sp, -0x18
            0xAFBF_0014,          // sw ra, 0x14(sp)
            0x240A_00B0,          // addiu t2, zero, 0xB0
            0x0140_F809,          // jalr t2
            0x2409_0000 | number, // addiu t1, zero, number
            0x8FBF_0014,          // lw ra, 0x14(sp)
            0x27BD_0018,          // addiu sp, sp, 0x18
        ];
        console.write_code(CODE, &[&call[..], &COUNT].concat());
        console.open_event(VBLANK, 2, 0x1000, CODE);
        console.call(B, 0x04, &[3]);
        console.wait_frames(3);
        assert!(console.word(MEMORY) >= 2, "{number:x}");
    }
}

/// ゲームが、B(5Bh) からのずれで書き換える場所と、呼ぶ場所。
#[test]
fn games_can_patch_the_pad_functions() {
    let mut console = Console::new(Vec::new());
    let function = console.word(0x874 + 4 * 0x5B);
    for (offset, count) in [(0x594, 11), (0x9C8, 5), (0x1988, 1), (0x3D8, 4), (0x4DC, 5)] {
        console.write_code(function + offset, &vec![0; count]);
    }
    console.machine.bus.set_pads(&[sticks(&[Button::South])]);
    start_pads(&mut console);
    console.wait_frames(2);
    assert_eq!(console.bytes(MEMORY, 4), [0, 0x41, 0xFF, 0xBF]);
    console.jump(function + 0x894, &[]);
    console.write(MEMORY, &[0x55]);
    console.wait_frames(2);
    assert_eq!(console.bytes(MEMORY, 1), [0x55]);
    console.jump(function + 0x884, &[]);
    console.wait_frames(2);
    assert_eq!(console.bytes(MEMORY, 1), [0]);

    // 決めた値は、読む命令の2つあとから送られる。
    let output = MEMORY + 0x80;
    console.write(output, &[0x12, 0x34]);
    console.jump(function + 0x7A0, &[output, 2, 0, 0]);
    console.wait_frames(1);
    let sent = RefCell::new(Vec::new());
    console.watch_frames(1, |machine| {
        let cpu = &machine.cpu;
        let code = machine.bus.ram()[(cpu.pc & 0x1F_FFFF) as usize / 4];
        let [base, value] = [21, 16].map(|shift| cpu.r[(code >> shift & 31) as usize]);
        // sb で、通信の部品に書いている。
        if code >> 26 == 0x28 && base.wrapping_add(code as i16 as u32) == SERIAL {
            sent.borrow_mut().push(value as u8);
        }
    });
    // 最後の1つは、もう一方の端子を呼ぶ番号。
    assert_eq!(sent.into_inner(), [0x01, 0x42, 0, 0x12, 0x34, 0x01]);

    // 前の設定を返す。
    assert_eq!(console.call(B, 0x5B, &[0]), 1);
    assert_eq!(console.call(B, 0x5B, &[1]), 0);
}

#[test]
fn the_exit_hook_receives_what_is_left() {
    let mut console = Console::new(Vec::new());
    // 残っている V-Blank の要求を数えて消し、B(17h) で戻る。
    console.write_code(
        CODE,
        &[
            0x3C08_1F80, // lui t0, 0x1F80
            0x8D09_1070, // lw t1, 0x1070(t0)
            0xAD00_1070, // sw zero, 0x1070(t0)
            0x3129_0001, // andi t1, t1, 1
            0x3C08_8001, // lui t0, 0x8001
            0x8D0A_0000, // lw t2, 0(t0)
            0,
            0x0149_5021, // addu t2, t2, t1
            0xAD0A_0000, // sw t2, 0(t0)
            0x240A_00B0, // addiu t2, zero, 0xB0
            0x0140_0008, // jr t2
            0x2409_0017, // addiu t1, zero, 0x17
        ],
    );
    let state = MEMORY + 0x100;
    console.write_words(state, &[CODE, STACK - 0x1000]);
    console.call(B, 0x12, &[0; 4]);
    console.call(B, 0x13, &[]);
    console.call(B, 0x19, &[state]);
    console.wait_frames(2);
    assert_eq!(console.word(MEMORY), 0);
    // 要求を消す部分を、ゲームが0で埋める。
    let function = console.word(0x874 + 4 * 0x5B);
    console.write_code(function + 0x62C, &[0; 9]);
    console.wait_frames(3);
    let count = console.word(MEMORY);
    assert!((2..=3).contains(&count), "{count}");

    // 元に戻すと、呼ばれなくなる。呼ばれたら、そこで止まる。
    console.call(C, 0x0D, &[0, 1]);
    let state = console.call(B, 0x18, &[]);
    assert_eq!(console.word(state), console.word(0x874 + 4 * 0x17));
    console.write_code(CODE, &[0x1000_FFFF, 0]);
    console.wait_frames(2);
}

#[test]
fn handlers_are_added_and_removed() {
    let mut console = Console::new(Vec::new());
    let handler = MEMORY + 0x100;
    let check = CODE + 0x100;
    let syscall = CODE + 0x200;
    console.write_code(CODE, &COUNT);
    // 1を返す。
    console.write_code(check, &[0x03E0_0008, 0x2402_0001]);
    console.write_code(syscall, &[0x0000_000C, 0x03E0_0008, 0]);
    console.write_words(handler, &[0, CODE, check, 0]);
    // 同じものを2回登録しても、1回だけ呼ばれる。
    for _ in 0..2 {
        assert_eq!(console.call(C, 0x01, &[0]), 0);
        console.call(C, 0x02, &[0, handler]);
    }
    console.jump(syscall, &[0]);
    assert_eq!(console.word(MEMORY), 1);
    assert_eq!(console.call(C, 0x03, &[0, handler]), handler);
    assert_eq!(console.call(C, 0x03, &[0, handler]), 0);
    console.jump(syscall, &[0]);
    assert_eq!(console.word(MEMORY), 1);
    // 割り込みは、syscall の処理を通り過ぎて、次の優先順まで届く。
    console.call(B, 0x04, &[3]);
    console.wait_frames(2);
}

#[test]
fn the_default_handler_can_clear_interrupts() {
    let mut console = Console::new(Vec::new());
    let event = console.open_event(0xF000_0001, 0x1000, 0x2000, 0);
    // V-Blank を、最後の処理まで残す。
    console.call(C, 0x0A, &[3, 0]);
    console.call(C, 0x0D, &[0, 1]);
    console.call(B, 0x04, &[3]);
    let start = console.machine.bus.frames();
    (0..3).for_each(|_| assert_eq!(console.call(B, 0x0A, &[event]), 1));
    let frames = console.machine.bus.frames() - start;
    assert!((2..=3).contains(&frames), "{frames}");
}

#[test]
fn games_can_handle_unknown_exceptions() {
    let mut console = Console::new(Vec::new());
    // 止まったところの次の命令へ進める。
    let epc = console.word(0x110) + 0x88;
    console.write_code(
        CODE,
        &[
            0x3C08_0000 | epc >> 16,    // lui t0, epc の上半分
            0x3508_0000 | epc & 0xFFFF, // ori t0, t0, epc の下半分
            0x8D09_0000,                // lw t1, 0(t0)
            0,
            0x2529_0004, // addiu t1, t1, 4
            0x03E0_0008, // jr ra
            0xAD09_0000, // sw t1, 0(t0)
        ],
    );
    // break。
    console.write_code(CODE + 0x100, &[0x0000_000D, 0x03E0_0008, 0]);
    console.write_words(0x200 + 4 * 0x40, &[CODE]);
    let event = console.open_event(0xF000_0010, 0x1000, 0x2000, 0);
    console.jump(CODE + 0x100, &[]);
    assert_eq!(console.call(B, 0x0B, &[event]), 1);
}

#[test]
fn programs_are_started() {
    let mut console = Console::new(Vec::new());
    // 2つの値の和を、MEMORY に置く。
    console.write_code(
        CODE,
        &[
            0x0085_4821, // addu t1, a0, a1
            0x3C08_8001, // lui t0, 0x8001
            0x03E0_0008, // jr ra
            0xAD09_0000, // sw t1, 0(t0)
        ],
    );
    let (header, cleared) = (MEMORY + 0x100, MEMORY + 0x200);
    console.write(cleared, &[0xFF; 16]);
    let start = [CODE, 0, 0, 0, 0, 0, cleared, 8, STACK - 0x1000, 0x10];
    console.write_words(header, &start);
    assert_eq!(console.call(A, 0x43, &[header, 3, 4]), 1);
    assert_eq!(console.word(MEMORY), 7);
    let expected = [[0; 8], [0xFF; 8]].concat();
    assert_eq!(console.bytes(cleared, 16), expected);
}
