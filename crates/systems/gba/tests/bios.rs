//! 互換BIOSの機能のテスト。
//!
//! 計算の答えは、mgba-emu/suite にある、実機で測った表と比べる。

use std::collections::BTreeSet;
use std::fs;

use cartbox_gba::Machine;
use cartbox_gba::cpu::registers::Mode;
use cartbox_gba::cpu::{Bus, Cpu, Timing};
use cartbox_test_support::testdata;

const N: Timing = Timing::NonSequential;
const SOURCE: u32 = 0x0200_0000;
const WORK: u32 = 0x0300_0000;
const VRAM: u32 = 0x0600_0000;
const ROM: u32 = 0x0800_0000;
const BRANCH_TO_ITSELF: u32 = 0xEAFF_FFFE;
/// 終わらないときに打ち切るクロック数（実機の約1秒）。
const MAX_CLOCKS: u64 = 1 << 24;

/// `code` を ROM の先頭に置いて、起動した直後の状態。
fn machine(code: &[u32]) -> Machine {
    Machine::new(code.iter().flat_map(|word| word.to_le_bytes()).collect())
}

/// 機能を1つ呼んで止まる ROM。
fn caller(number: u8) -> Machine {
    machine(&[0xEF00_0000 | u32::from(number) << 16, BRANCH_TO_ITSELF])
}

/// `is_done` が成り立つところまで動かす。
fn run_until(machine: &mut Machine, is_done: impl Fn(&Machine) -> bool) {
    let limit = machine.bus.clock() + MAX_CLOCKS;
    while !is_done(machine) {
        assert!(machine.bus.clock() < limit, "終わらない");
        machine.step();
    }
}

/// 同じ番地で回り続けるところまで動かす。
fn run(machine: &mut Machine) {
    run_until(machine, |machine| {
        machine.cpu.pipeline[0] == BRANCH_TO_ITSELF
    });
}

/// BIOS を抜けるところまで動かす。
fn leave_bios(machine: &mut Machine) {
    run_until(machine, |machine| machine.cpu.regs.r[15] >= 0x4000);
}

/// `arguments` を R0 から入れて機能を呼び、終わったあとの R0〜R3 を返す。
///
/// 決まりどおり、ほかのレジスタとモードが変わっていないことも確かめる。
fn call(machine: &mut Machine, arguments: &[u32]) -> [u32; 4] {
    machine.cpu.regs.r[..arguments.len()].copy_from_slice(arguments);
    for (index, register) in machine.cpu.regs.r[4..13].iter_mut().enumerate() {
        *register = 0x1111_1111 * (index as u32 + 1);
    }
    machine.cpu.regs.r[14] = 0x1234_5678;
    let before = machine.cpu.regs.clone();
    run(machine);
    let after = &machine.cpu.regs;
    assert_eq!(after.r[4..15], before.r[4..15]);
    assert_eq!(after.r[2], before.r[2]);
    assert_eq!(after.cpsr(), before.cpsr());
    after.r[..4].try_into().unwrap()
}

fn write(machine: &mut Machine, address: u32, bytes: &[u8]) {
    for (address, &byte) in (address..).zip(bytes) {
        machine.bus.write8(address, byte, N);
    }
}

fn read(machine: &mut Machine, address: u32, count: usize) -> Vec<u8> {
    (address..)
        .take(count)
        .map(|address| machine.bus.read8(address, N))
        .collect()
}

/// `source` を置いて機能を呼び、`destination` に書かれた `count` バイトを返す。
fn convert(number: u8, source: &[u8], destination: u32, count: usize) -> Vec<u8> {
    let mut machine = caller(number);
    write(&mut machine, SOURCE, source);
    let end = destination + count as u32;
    machine.bus.write32(end, 0x5A5A_5A5A, N);
    call(&mut machine, &[SOURCE, destination]);
    // 大きさを超えて書いていない。
    assert_eq!(machine.bus.read32(end, N), 0x5A5A_5A5A, "{number:X}h");
    read(&mut machine, destination, count)
}

/// 似た並びが何度も出る、でたらめなデータ。
fn sample(count: usize) -> Vec<u8> {
    let mut state = 1_u32;
    let mut data: Vec<u8> = Vec::new();
    while data.len() < count {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let value = (state >> 16) as u8;
        match state >> 28 {
            0..6 => data.push(value),
            6..10 => data.extend([value; 9]),
            _ => {
                let start = usize::from(value) % (data.len() + 1);
                let end = (start + 20).min(data.len());
                data.extend_from_within(start..end);
            }
        }
    }
    data.truncate(count);
    data
}

/// 種類と大きさの入った、圧縮したデータの先頭。
fn header(kind: u8, size: usize) -> Vec<u8> {
    (u32::from(kind) | (size as u32) << 8)
        .to_le_bytes()
        .to_vec()
}

#[test]
fn math_matches_the_hardware() {
    let text = fs::read_to_string(testdata("gba", "mgba-suite").join("bios-math.c")).unwrap();
    let mut count = 0;
    for line in text.lines().filter(|line| line.starts_with("\t{ \"")) {
        let (_, values) = line.split_once("\", ").unwrap();
        let values: Vec<u32> = values
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(|word| match word.strip_prefix("0x") {
                Some(hex) => u32::from_str_radix(hex, 16).unwrap(),
                None => word.parse().unwrap(),
            })
            .collect();
        let [number, x, y, results @ ..] = &values[..] else {
            panic!("{line}");
        };
        let opcode = 0xEF00_0000 | number << 16;
        let mut machine = machine(&[opcode, BRANCH_TO_ITSELF]);
        let registers = call(&mut machine, &[*x, *y, opcode, 0]);
        assert_eq!(registers, results[..4], "{line}");
        assert_eq!(machine.cpu.regs.cpsr(), results[4], "{line}");
        count += 1;
    }
    assert_eq!(count, 123);
}

#[test]
fn division_truncates_toward_zero() {
    let values = [1, 2, 3, 7, 10, 1234, 0x7FFF, 0x1_0000, i32::MAX, i32::MIN];
    let values = values.into_iter().flat_map(|x: i32| [x, x.wrapping_neg()]);
    for number in values.clone().chain([0]) {
        for divisor in values.clone() {
            let quotient = number.wrapping_div(divisor);
            let expected = [
                quotient as u32,
                number.wrapping_rem(divisor) as u32,
                0,
                quotient.unsigned_abs(),
            ];
            let (number, divisor) = (number as u32, divisor as u32);
            assert_eq!(call(&mut caller(0x06), &[number, divisor, 0]), expected);
            assert_eq!(call(&mut caller(0x07), &[divisor, number, 0]), expected);
        }
    }
}

#[test]
fn square_root_is_rounded_down() {
    for number in (0..100).chain([
        0xFFFF,
        0x1_0000,
        2 << 30,
        0xFFFE_0000,
        0xFFFE_0001,
        u32::MAX,
    ]) {
        let root = call(&mut caller(0x08), &[number])[0];
        assert_eq!(root, number.isqrt(), "{number:X}");
    }
}

/// 角度の上位8ビットの sin と cos。小数14ビットで、残りは切り捨てる。
fn sine_cosine(angle: u16) -> (i32, i32) {
    let sine = |index: u16| {
        let angle = f64::from(index & 0xFF) / 128.0 * std::f64::consts::PI;
        // 計算の誤差で、ちょうどの値が1つ小さくならないようにする。
        ((angle.sin() * f64::from(0x4000)) * 1e6).round() as i64 / 1_000_000
    };
    let index = angle >> 8;
    (sine(index) as i32, sine(index + 64) as i32)
}

#[test]
fn affine_values_rotate_and_scale() {
    let entries: Vec<(i16, i16, u16)> = (0..256)
        .map(|index| {
            (
                0x100 + 7 * index,
                0x180 - 9 * index,
                (index as u16) << 8 | 0x5A,
            )
        })
        .collect();
    let matrix = |(x, y, angle): (i16, i16, u16)| {
        let (sine, cosine) = sine_cosine(angle);
        let (x, y) = (i32::from(x), i32::from(y));
        [
            (x * cosine) >> 14,
            -((x * sine) >> 14),
            (y * sine) >> 14,
            (y * cosine) >> 14,
        ]
    };
    let count = entries.len() as u32;

    // 動く絵。並べて書くときと、OAM の形に合わせて書くとき。
    let source: Vec<u8> = entries
        .iter()
        .flat_map(|&(x, y, angle)| [x as u16, y as u16, angle, 0])
        .flat_map(u16::to_le_bytes)
        .collect();
    for stride in [2, 8] {
        let mut machine = caller(0x0F);
        write(&mut machine, SOURCE, &source);
        call(&mut machine, &[SOURCE, WORK, count, stride]);
        let expected = entries.iter().flat_map(|&entry| matrix(entry));
        for (address, expected) in (WORK..).step_by(stride as usize).zip(expected) {
            assert_eq!(machine.bus.read16(address, N), expected as u16);
        }
    }

    // 背景。絵の中心が、画面の中心に来る。
    let center = [0x1_2345_i32, -0x6789];
    let screen = [120_i16, -80];
    let source: Vec<u8> = entries
        .iter()
        .flat_map(|&(x, y, angle)| {
            let halves = [
                screen[0] as u16,
                screen[1] as u16,
                x as u16,
                y as u16,
                angle,
                0,
            ];
            center
                .into_iter()
                .flat_map(i32::to_le_bytes)
                .chain(halves.into_iter().flat_map(u16::to_le_bytes))
                .collect::<Vec<u8>>()
        })
        .collect();
    let mut machine = caller(0x0E);
    write(&mut machine, SOURCE, &source);
    call(&mut machine, &[SOURCE, WORK, count]);
    for (address, &entry) in (WORK..).step_by(16).zip(&entries) {
        let [a, b, c, d] = matrix(entry);
        for (address, expected) in (address..).step_by(2).zip([a, b, c, d]) {
            assert_eq!(machine.bus.read16(address, N), expected as u16);
        }
        let [x, y] = screen.map(i32::from);
        let start = [center[0] - a * x - b * y, center[1] - c * x - d * y];
        for (address, expected) in (address + 8..).step_by(4).zip(start) {
            assert_eq!(machine.bus.read32(address, N), expected as u32);
        }
    }
}

#[test]
fn copies_and_fills() {
    const FILL: u32 = 1 << 24;
    const WORDS: u32 = 1 << 26;
    let data = sample(64);
    // 番号、個数、書かれるバイト数、埋めるときの1つ分のバイト数
    for (number, control, count, unit) in [
        (0x0B, 5, 10, 2),
        (0x0B, 5 | FILL, 10, 2),
        (0x0B, 5 | WORDS, 20, 4),
        (0x0B, 5 | WORDS | FILL, 20, 4),
        // 32バイトの倍数に切り上げる。
        (0x0C, 9, 64, 4),
        (0x0C, 9 | FILL, 64, 4),
        (0x0B, 0, 0, 2),
        (0x0C, 0, 0, 4),
    ] {
        let mut machine = caller(number);
        write(&mut machine, SOURCE, &data);
        call(&mut machine, &[SOURCE, WORK, control]);
        let mut expected = data[..count].to_vec();
        if control & FILL != 0 {
            expected = data[..unit].repeat(count / unit);
        }
        expected.extend([0; 8]);
        assert_eq!(read(&mut machine, WORK, count + 8), expected, "{control:X}");
    }
}

#[test]
fn bios_is_not_copied() {
    for (number, source, control) in [
        (0x0B, 0, 4),
        (0x0B, 0, 4 | 1 << 26),
        (0x0C, 0, 8),
        // 端が BIOS にかかる。
        (0x0B, 0x01FF_FFF0, 4),
        (0x0B, 0xFFFF_FFF0, 0x10),
    ] {
        let mut machine = caller(number);
        call(&mut machine, &[source, WORK, control]);
        assert_eq!(read(&mut machine, WORK, 32), [0; 32]);
    }
    for number in 0x11..=0x18 {
        call(&mut caller(number), &[0, WORK]);
    }
}

/// 1ビットの先頭に、種類を8つ分ずつまとめる。
fn compress_lz77(data: &[u8], min_distance: usize) -> Vec<u8> {
    let mut output = header(0x10, data.len());
    let mut position = 0;
    while position < data.len() {
        let flags = output.len();
        output.push(0);
        for bit in (0..8).rev() {
            if position >= data.len() {
                break;
            }
            let longest = (min_distance..=position.min(0x1000))
                .map(|distance| {
                    let length = (0..18.min(data.len() - position))
                        .take_while(|i| data[position + i] == data[position + i - distance])
                        .count();
                    (length, distance)
                })
                .max();
            match longest {
                Some((length @ 3.., distance)) => {
                    let value = (length - 3) << 12 | (distance - 1);
                    output.extend((value as u16).to_be_bytes());
                    output[flags] |= 1 << bit;
                    position += length;
                }
                _ => {
                    output.push(data[position]);
                    position += 1;
                }
            }
        }
    }
    output
}

#[test]
fn lz77_is_expanded() {
    let data = sample(5000);
    assert_eq!(convert(0x11, &compress_lz77(&data, 1), WORK, 5000), data);
    // 16ビットずつ書くと、直前の1バイトは、まだ読めない。
    assert_eq!(convert(0x12, &compress_lz77(&data, 2), VRAM, 5000), data);
}

#[test]
fn run_length_is_expanded() {
    let data = sample(3000);
    let mut source = header(0x30, data.len());
    let mut rest = &data[..];
    while !rest.is_empty() {
        let same = rest.iter().take(130).take_while(|&&x| x == rest[0]).count();
        if same >= 3 {
            source.extend([0x80 | (same - 3) as u8, rest[0]]);
            rest = &rest[same..];
        } else {
            let count = rest.len().min(5);
            source.push(count as u8 - 1);
            source.extend(&rest[..count]);
            rest = &rest[count..];
        }
    }
    assert_eq!(convert(0x14, &source, WORK, 3000), data);
    assert_eq!(convert(0x15, &source, VRAM, 3000), data);
}

#[test]
fn differences_are_added_up() {
    let data = sample(1000);
    let mut source = header(0x81, data.len());
    let previous = [0].iter().chain(&data);
    source.extend(data.iter().zip(previous).map(|(x, y)| x.wrapping_sub(*y)));
    assert_eq!(convert(0x16, &source, WORK, 1000), data);
    assert_eq!(convert(0x17, &source, VRAM, 1000), data);

    let mut source = header(0x82, data.len());
    let mut previous = 0;
    for pair in data.chunks(2) {
        let value = u16::from_le_bytes(pair.try_into().unwrap());
        source.extend(value.wrapping_sub(previous).to_le_bytes());
        previous = value;
    }
    assert_eq!(convert(0x18, &source, VRAM, 1000), data);
}

/// 値の小さいものほど短い、片側だけに伸びる木で表す。
///
/// 節の番地は、2つ組ごとに数える。左の子が値、右の子が次の節。
fn compress_huffman(data: &[u8], bits: usize, count: usize) -> Vec<u8> {
    let mut source = header(0x20 | bits as u8, data.len());
    let mut tree = vec![0];
    // 根と、右に続く節。最後の節は、両方が値。
    for value in 0..count - 1 {
        let is_last = value == count - 2;
        let node = if is_last { 0xC0 } else { 0x80 };
        if value == 0 {
            tree.push(node);
        } else {
            *tree.last_mut().unwrap() = node;
        }
        tree.extend([value as u8, value as u8 + 1]);
    }
    while !(source.len() + tree.len()).is_multiple_of(4) {
        tree.push(0);
    }
    tree[0] = (tree.len() / 2 - 1) as u8;
    source.extend(&tree);

    let mut stream = Vec::new();
    for &byte in data {
        for shift in (0..8).step_by(bits) {
            let value = usize::from(byte >> shift) & ((1 << bits) - 1);
            stream.extend(vec![true; value]);
            if value != count - 1 {
                stream.push(false);
            }
        }
    }
    for chunk in stream.chunks(32) {
        let word = (0..32).fold(0, |word, i| {
            word << 1 | u32::from(chunk.get(i).copied().unwrap_or(false))
        });
        source.extend(word.to_le_bytes());
    }
    source
}

#[test]
fn huffman_is_expanded() {
    let data = sample(400);
    let source = compress_huffman(&data, 4, 16);
    assert_eq!(convert(0x13, &source, VRAM, 400), data);

    let data: Vec<u8> = data.iter().map(|x| x % 40).collect();
    let source = compress_huffman(&data, 8, 40);
    assert_eq!(convert(0x13, &source, VRAM, 400), data);
}

#[test]
fn bits_are_widened() {
    // 元の幅、先の幅、足す値、元のデータ、答え
    for (from, to, offset, source, expected) in [
        (1, 4, 0, &[0b1010_0101][..], &[0x1010_0101_u32][..]),
        (1, 8, 5, &[0x0F], &[0x0606_0606, 0]),
        // 0にも足す。
        (1, 8, 5 | 1 << 31, &[0x0F], &[0x0606_0606, 0x0505_0505]),
        (2, 4, 1, &[0b1110_0100, 0xFF], &[0x4444_4320]),
        (4, 8, 0x10, &[0x21, 0x03], &[0x0013_1211]),
        (8, 16, 0, &[0x12, 0x34], &[0x0034_0012]),
        (8, 32, 1, &[0x12, 0x00], &[0x13, 0]),
        (4, 4, 0, &[1, 2, 3, 4], &[0x0403_0201]),
    ] {
        let mut machine = caller(0x10);
        write(&mut machine, SOURCE + 0x101, source);
        write(&mut machine, SOURCE, &(source.len() as u16).to_le_bytes());
        write(&mut machine, SOURCE + 2, &[from, to]);
        machine.bus.write32(SOURCE + 4, offset, N);
        call(&mut machine, &[SOURCE + 0x101, VRAM, SOURCE]);
        for (address, &expected) in (VRAM..).step_by(4).zip(expected.iter().chain(&[0])) {
            assert_eq!(machine.bus.read32(address, N), expected, "{from} {to}");
        }
    }
}

#[test]
fn midi_keys_become_frequencies() {
    let frequency = |rate: u32, key: u32, fine: u32| {
        let mut machine = caller(0x1F);
        machine.bus.write32(SOURCE + 4, rate, N);
        call(&mut machine, &[SOURCE, key, fine])[0]
    };
    // 1オクターブ下がるごとに、ちょうど半分になる。
    assert_eq!(frequency(0x1234_5678, 168, 0), 0x1234_5678 / 2);
    assert_eq!(frequency(0x1234_5678, 60, 0), 0x1234_5678 >> 10);
    for (key, fine) in [
        (60, 0),
        (69, 0),
        (100, 128),
        (168, 100),
        (179, 255),
        (0, 1),
        (11, 200),
    ] {
        let rate = 0xF000_0000_u32;
        let pitch = (f64::from(key) + f64::from(fine) / 256.0 - 180.0) / 12.0;
        let expected = f64::from(rate) * pitch.exp2();
        let actual = f64::from(frequency(rate, key, fine));
        assert!((actual / expected - 1.0).abs() < 0.001, "{key} {fine}");
    }
    // 高すぎるものは、一番高い音にする。
    assert_eq!(
        frequency(0x8000_0000, 255, 0),
        frequency(0x8000_0000, 179, 255)
    );
}

#[test]
fn others_return() {
    assert_eq!(call(&mut caller(0x0D), &[])[0], 0xBAAE_187F);
    // 通信の相手がいない。
    assert_eq!(call(&mut caller(0x25), &[0, 0])[0], 1);
    // 音楽の再生と、番号の無い機能は、何もしない。
    for number in (0x1A..=0x1E).chain(0x20..=0x24).chain(0x28..=0xFF) {
        assert_eq!(call(&mut caller(number), &[1, 2, 3, 4]), [1, 2, 3, 4]);
    }
}

/// 割り込みの処理。来たものを消して、待つ機能のための印に足す。
const HANDLER: [u32; 9] = [
    0xE3A0_0301, // MOV R0, #04000000
    0xE590_1200, // LDR R1, [R0, #200]
    0xE001_1821, // AND R1, R1, R1, LSR #16
    0xE280_2C02, // ADD R2, R0, #200
    0xE1C2_10B2, // STRH R1, [R2, #2]
    0xE150_20B8, // LDRH R2, [R0, #-8]
    0xE182_2001, // ORR R2, R2, R1
    0xE140_20B8, // STRH R2, [R0, #-8]
    0xE12F_FF1E, // BX LR
];

/// `number` を呼ぶ。V-Blank と、タイマー0の割り込みを許可し、`flags` が来たことにしておく。
fn waiter(number: u8, flags: u16) -> Machine {
    waiter_with(&HANDLER, number, flags)
}

/// 割り込みの処理を選べる [`waiter`]。
fn waiter_with(handler: &[u32], number: u8, flags: u16) -> Machine {
    let mut code = vec![0xEF00_0000 | u32::from(number) << 16, BRANCH_TO_ITSELF];
    code.extend(handler);
    let mut machine = machine(&code);
    let bus = &mut machine.bus;
    bus.write32(0x0300_7FFC, ROM + 8, N);
    bus.write16(0x0300_7FF8, flags, N);
    bus.write16(0x0400_0004, 1 << 3, N);
    bus.write16(0x0400_0200, 1 << 3 | 1, N);
    // 1000h 数えるごとに割り込む。
    bus.write32(0x0400_0100, 0x00C0_F000, N);
    machine
}

#[test]
fn interrupts_are_waited_for() {
    const VBLANK: u16 = 1;
    const TIMER0: u16 = 1 << 3;
    // 起動してから、最初の V-Blank まで。
    let vblank = 41_000..42_000;
    // 番号、R0、R1、前に来ていた割り込み、戻る時刻
    for (number, r0, r1, flags, clocks) in [
        (0x05, 9, 9, 0, vblank.clone()),
        // 前に来ていたものは、数えない。
        (0x05, 0, 0, VBLANK, vblank.clone()),
        (0x04, 1, VBLANK, VBLANK, vblank.clone()),
        (0x04, 0, VBLANK, 0, vblank.clone()),
        (0x04, 0, VBLANK, TIMER0, vblank),
        (0x04, 1, TIMER0, TIMER0, 4096..4600),
        (0x04, 1, TIMER0 | VBLANK, 0, 4096..4600),
        // 前に来ていれば、すぐに戻る。
        (0x04, 0, VBLANK, VBLANK, 0..200),
    ] {
        let mut machine = waiter(number, flags);
        // IME は、機能が1にする。
        call(&mut machine, &[r0, r1.into()]);
        let clock = machine.bus.clock();
        assert!(
            clocks.contains(&clock),
            "{number} {r0} {r1} {flags}: {clock}"
        );
        assert_eq!(machine.bus.read16(0x0400_0208, N), 1);
        // 待っていたものは消え、ほかのものは残る。
        let waited = if number == 0x05 { VBLANK } else { r1 };
        assert_eq!(machine.bus.read16(0x0300_7FF8, N) & waited, 0);
        if flags & !waited != 0 {
            assert_ne!(machine.bus.read16(0x0300_7FF8, N), 0);
        }
    }
}

/// タイマー0を、`delay` クロック後に鳴らす。その次は、10000h クロック後まで鳴らない。
fn ring_once(machine: &mut Machine, delay: u16) {
    machine.bus.write32(0x0400_0100, 0, N);
    let counter = delay.wrapping_neg();
    machine
        .bus
        .write32(0x0400_0100, 0x00C0_0000 | u32::from(counter), N);
    machine.bus.write16(0x0400_0100, 0, N);
}

#[test]
fn interrupt_is_not_missed_at_any_moment() {
    const TIMER0: u32 = 1 << 3;
    for delay in 1..=400 {
        let mut machine = waiter(0x04, 0);
        ring_once(&mut machine, delay);
        let start = machine.bus.clock();
        call(&mut machine, &[0, TIMER0]);
        let clocks = machine.bus.clock() - start;
        assert!(clocks < u64::from(delay) + 400, "{delay}: {clocks}");
    }
}

#[test]
fn functions_can_be_interrupted_and_nested() {
    const ARGUMENTS: [u32; 2] = [-1000_i32 as u32, 7];
    // 割り込みの処理の中で、100 / 7 を計算して、WORK に書く。
    let mut handler = HANDLER[..8].to_vec();
    handler.extend([
        0xE3A0_0064, // MOV R0, #100
        0xE3A0_1007, // MOV R1, #7
        0xEF06_0000, // SWI 06h
        0xE3A0_1403, // MOV R1, #03000000
        0xE581_0000, // STR R0, [R1]
        0xE12F_FF1E, // BX LR
    ]);
    let mut machine = caller(0x06);
    let start = machine.bus.clock();
    let expected = call(&mut machine, &ARGUMENTS);
    let clocks = (machine.bus.clock() - start) as u16;

    let mut places = BTreeSet::new();
    for delay in 1..=clocks {
        let mut machine = waiter_with(&handler, 0x06, 0);
        machine.bus.write16(0x0400_0208, 1, N);
        ring_once(&mut machine, delay);
        // モードとほかのレジスタは、call が確かめる。
        assert_eq!(call(&mut machine, &ARGUMENTS), expected, "{delay}");
        if machine.bus.read16(0x0300_7FF8, N) != 0 {
            assert_eq!(machine.bus.read32(WORK, N), 100 / 7, "{delay}");
            // 割り込みのスタックに残った、戻り先。
            places.insert(machine.bus.read32(0x0300_7F9C, N) - 4);
        }
    }
    // 番地の表（200h〜5FFh）より後ろは、割り算の途中。
    let count = places.range(0x600..0x4000).count();
    assert!(count > 20, "{count}");
}

#[test]
fn halt_ends_without_ime() {
    for (number, argument) in [(0x02, 0xFF), (0x03, 0xFF), (0x27, 0)] {
        let mut machine = waiter(number, 0);
        call(&mut machine, &[1, 2, argument, 4]);
        assert!((4096..4300).contains(&machine.bus.clock()));
        assert_eq!(machine.bus.read16(0x0400_0208, N), 0);
    }
}

#[test]
fn soft_reset_restarts_the_software() {
    for (flag, start) in [(0, ROM), (1, SOURCE)] {
        let mut machine = caller(0x00);
        machine.bus.write32(SOURCE, BRANCH_TO_ITSELF, N);
        machine.bus.write32(0x0300_7DFC, 1, N);
        machine.bus.write32(0x0300_7E00, 1, N);
        machine.bus.write8(0x0300_7FFA, flag, N);
        machine.bus.write16(0x0400_0208, 1, N);
        machine.cpu.regs.r[..13].fill(1);
        machine.step();
        leave_bios(&mut machine);
        // 起動した直後と同じになる。
        let mut registers = machine.cpu.regs.clone();
        let mut expected = Cpu::after_boot().regs;
        // 計算の結果のフラグには、決まりが無い。
        assert_eq!(registers.cpsr() & 0xFF, expected.cpsr());
        assert_eq!(registers.r[..13], [0; 13]);
        assert_eq!(registers.r[13..], [0x0300_7F00, start, start + 8]);
        for mode in [Mode::Supervisor, Mode::Irq] {
            registers.set_cpsr(mode as u32);
            expected.set_cpsr(mode as u32);
            assert_eq!(registers.r[13..15], expected.r[13..15]);
        }
        assert_eq!(machine.bus.read32(0x0300_7DFC, N), 1);
        assert_eq!(read(&mut machine, 0x0300_7E00, 0x200), [0; 0x200]);
        assert_eq!(machine.bus.read32(0, N), 0xE129_F000);
        assert_eq!(machine.bus.read16(0x0400_0208, N), 0);
    }
}

#[test]
fn memory_is_cleared_by_the_flags() {
    // 番地と、消えるビット（8は、消えない）
    let places = [
        (0x0200_0000, 0),
        (0x0203_FFFC, 0),
        (0x0300_0000, 1),
        (0x0300_7DFC, 1),
        (0x0300_7E00, 8),
        (0x0500_0000, 2),
        (0x0500_03FC, 2),
        (0x0600_0000, 3),
        (0x0601_7FFC, 3),
        (0x0700_0000, 4),
        (0x0700_03FC, 4),
        // 画面、DMA、待ち時間のレジスタ
        (0x0400_0008, 7),
        (0x0400_00B8, 7),
        (0x0400_0204, 7),
    ];
    for bit in 0..8 {
        let mut machine = caller(0x01);
        for (address, _) in places {
            machine.bus.write32(address, 0x0101_0101, N);
        }
        let before = places.map(|(address, _)| machine.bus.read32(address, N));
        call(&mut machine, &[1 << bit]);
        for ((address, owner), before) in places.into_iter().zip(before) {
            let expected = if owner == bit { 0 } else { before };
            assert_eq!(
                machine.bus.read32(address, N),
                expected,
                "{bit} {address:X}"
            );
        }
        // 画面は、いつも白くなる。
        assert_eq!(machine.bus.read16(0x0400_0000, N), 0x80);
    }
}

#[test]
fn hard_reset_boots_again() {
    let mut machine = caller(0x26);
    machine.bus.write32(WORK, 1, N);
    machine.step();
    leave_bios(&mut machine);
    assert_eq!(machine.cpu.regs.r[15], ROM + 8);
    assert_eq!(machine.bus.read32(WORK, N), 0);
}
