//! 外から持ってきたテストに入っていない、割り込み・キャッシュ・待ち時間・補助の部品を確かめる。

use super::*;

const RAM: u32 = 0x8000_0000;
/// キャッシュを使わない、同じメモリの番地。
const UNCACHED: u32 = 0xA000_0000;
const VECTOR: u32 = 0x8000_0080;
const START: u32 = 0x1000;

const NOP: u32 = 0;
const SYSCALL: u32 = 0x0C;
const RFE: u32 = 0x4200_0010;
/// 終わるまで8クロックかかる、GTE の計算（NCLIP）。
const NCLIP: u32 = 0x4A00_0006;

/// 即値の命令。
fn immediate(number: u32, rs: u32, rt: u32, value: u16) -> u32 {
    number << 26 | rs << 21 | rt << 16 | u32::from(value)
}

fn addiu(rt: u32, rs: u32, value: u16) -> u32 {
    immediate(0x09, rs, rt, value)
}

fn lw(rt: u32, rs: u32, offset: u16) -> u32 {
    immediate(0x23, rs, rt, offset)
}

/// `number` 番の部品のレジスタを読む（0）か書く（4）命令。
fn move_register(number: u32, direction: u32, rt: u32, rd: u32) -> u32 {
    (0x10 + number) << 26 | direction << 21 | rt << 16 | rd << 11
}

/// 64KBのメモリだけの外側。
struct TestBus {
    memory: Vec<u32>,
    clock: u64,
    /// 読んだ命令の数。
    fetched: usize,
    has_interrupt: bool,
}

impl TestBus {
    fn place(address: u32) -> Result<usize, BusError> {
        let index = (address & 0x1FFF_FFFF) as usize / 4;
        (index < 0x4000).then_some(index).ok_or(BusError)
    }

    fn put(&mut self, address: u32, words: &[u32]) {
        let index = Self::place(address).unwrap();
        self.memory[index..index + words.len()].copy_from_slice(words);
    }
}

impl Bus for TestBus {
    fn fetch(&mut self, address: u32, words: &mut [u32]) -> Result<(), BusError> {
        self.fetched += words.len();
        let index = Self::place(address)?;
        words.copy_from_slice(&self.memory[index..index + words.len()]);
        Ok(())
    }

    fn read(&mut self, address: u32, _: Size) -> Result<u32, BusError> {
        Ok(self.memory[Self::place(address)?] >> (8 * (address & 3)))
    }

    fn write(&mut self, address: u32, _: Size, value: u32) -> Result<(), BusError> {
        self.memory[Self::place(address)?] = value;
        Ok(())
    }

    fn idle(&mut self, cycles: u32) {
        self.clock += u64::from(cycles);
    }

    fn clock(&self) -> u64 {
        self.clock
    }

    fn has_interrupt(&self) -> bool {
        self.has_interrupt
    }
}

/// `START` に置いた命令から始める。GTE は使える設定にする。
fn start(code: &[u32]) -> (Cpu, TestBus) {
    let mut bus = TestBus {
        memory: vec![NOP; 0x4000],
        clock: 0,
        fetched: 0,
        has_interrupt: false,
    };
    bus.put(START, code);
    let mut cpu = Cpu {
        pc: RAM + START,
        ..Cpu::default()
    };
    cpu.cop0.status = 1 << 30;
    (cpu, bus)
}

fn run(cpu: &mut Cpu, bus: &mut TestBus, count: usize) {
    for _ in 0..count {
        cpu.step(bus);
    }
}

fn code(cpu: &Cpu) -> u32 {
    cpu.cop0.cause >> 2 & 31
}

#[test]
fn the_first_instruction_comes_from_the_bios() {
    let cpu = Cpu::default();
    assert_eq!((cpu.pc, cpu.cop0.is_cache_isolated()), (0xBFC0_0000, false));
    assert!(!cpu.cop0.accepts_interrupt());
}

#[test]
fn exceptions_keep_two_older_modes() {
    let (mut cpu, mut bus) = start(&[SYSCALL]);
    bus.put(VECTOR, &[RFE]);
    cpu.pc = START;
    cpu.cop0.status |= 0b01_0111;
    cpu.step(&mut bus);
    // ユーザーモードから、割り込みを禁じたカーネルモードに移る。
    assert_eq!((cpu.pc, code(&cpu)), (VECTOR, 8));
    assert_eq!(cpu.cop0.status & 0x3F, 0b01_1100);
    cpu.step(&mut bus);
    assert_eq!(cpu.cop0.status & 0x3F, 0b01_0111);
}

#[test]
fn exceptions_go_to_the_bios_while_booting() {
    let (mut cpu, mut bus) = start(&[SYSCALL]);
    cpu.cop0.status |= 1 << 22;
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0xBFC0_0180);
}

#[test]
fn interrupts_wait_until_they_are_enabled() {
    let (mut cpu, mut bus) = start(&[NOP; 4]);
    bus.has_interrupt = true;
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.pc, RAM + START + 8);
    // CAUSE では、許していなくても見える。
    assert_ne!(cpu.cop0.cause & 1 << 10, 0);
    cpu.cop0.status |= 1 << 10 | 1;
    cpu.step(&mut bus);
    assert_eq!((cpu.pc, code(&cpu)), (VECTOR, 0));
    assert_eq!(cpu.cop0.epc, RAM + START + 8);
    // 処理している間は、受け付けない。
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, VECTOR + 4);
}

#[test]
fn software_can_request_interrupts() {
    let (mut cpu, mut bus) = start(&[move_register(0, 4, 1, 13), NOP]);
    cpu.r[1] = u32::MAX;
    cpu.cop0.status |= 1 << 8 | 1;
    run(&mut cpu, &mut bus, 2);
    assert_eq!((cpu.pc, code(&cpu)), (VECTOR, 0));
    assert_eq!(cpu.cop0.cause & 0xFF00, 0x300);
}

#[test]
fn an_interrupt_after_a_branch_returns_to_the_branch() {
    // BEQ と BNE。0どうしを比べるので、BEQ だけが、2つ先へ飛ぶ。
    for (number, target, flags) in [(0x04, RAM + START + 12, 0b11), (0x05, 0, 0b10)] {
        let (mut cpu, mut bus) = start(&[immediate(number, 0, 0, 2), addiu(1, 0, 5)]);
        cpu.cop0.status |= 1 << 10 | 1;
        cpu.step(&mut bus);
        bus.has_interrupt = true;
        cpu.step(&mut bus);
        assert_eq!((cpu.pc, cpu.r[1]), (VECTOR, 0));
        assert_eq!(cpu.cop0.epc, RAM + START);
        assert_eq!((cpu.cop0.target, cpu.cop0.cause >> 30), (target, flags));
    }
}

#[test]
fn a_loaded_value_arrives_before_an_interrupt() {
    let (mut cpu, mut bus) = start(&[lw(1, 0, 0x100), NOP]);
    bus.put(0x100, &[77]);
    cpu.cop0.status |= 1 << 10 | 1;
    cpu.step(&mut bus);
    assert_eq!(cpu.r[1], 0);
    bus.has_interrupt = true;
    cpu.step(&mut bus);
    assert_eq!((cpu.pc, cpu.r[1]), (VECTOR, 77));
}

#[test]
fn an_interrupted_gte_command_is_still_executed() {
    let (mut cpu, mut bus) = start(&[NCLIP]);
    for (register, point) in [(12, 0), (13, 5), (14, 7 << 16)] {
        cpu.gte.write(register, point);
    }
    cpu.cop0.status |= 1 << 10 | 1;
    bus.has_interrupt = true;
    cpu.step(&mut bus);
    assert_eq!((cpu.pc, cpu.cop0.epc), (VECTOR, RAM + START));
    assert_eq!((code(&cpu), cpu.gte.read(24)), (0, 35));
}

#[test]
fn unusable_addresses_are_reported() {
    for (address, is_user, expected) in [
        (0x102, false, 4),
        (0xA000_0100, true, 4),
        // 何も無い番地。
        (0x0100_0000, false, 7),
    ] {
        let (mut cpu, mut bus) = start(&[]);
        bus.put(START, &[lw(2, 1, 0)]);
        cpu.pc = START;
        cpu.r[1] = address;
        cpu.cop0.status |= u32::from(is_user) << 1;
        cpu.step(&mut bus);
        assert_eq!(code(&cpu), expected, "{address:#x}");
        let bad = if expected == 4 { address } else { 0 };
        assert_eq!(cpu.cop0.bad_address, bad);
    }
}

#[test]
fn a_bad_jump_fails_at_its_target() {
    for (target, expected) in [(0x2002, 4), (0x0100_0000, 6)] {
        // JR R1
        let (mut cpu, mut bus) = start(&[1 << 21 | 8, NOP]);
        cpu.r[1] = target;
        run(&mut cpu, &mut bus, 3);
        assert_eq!((code(&cpu), cpu.cop0.epc), (expected, target));
    }
}

#[test]
fn coprocessors_need_permission() {
    const UNUSABLE: Option<u32> = Some(11);
    const RESERVED: Option<u32> = Some(10);
    let (read_id, read_gte) = (move_register(0, 0, 1, 15), move_register(2, 0, 1, 1));
    for (opcode, status, expected) in [
        // COP0 は、カーネルモードならいつでも使える。
        (read_id, 0, None),
        (read_id, 1 << 1, UNUSABLE),
        (read_id, 1 << 28 | 1 << 1, None),
        // 意味のない値が読めるだけの番号は、使えないときでも失敗しない。
        (move_register(0, 0, 1, 16), 1 << 1, None),
        (move_register(0, 0, 1, 31), 1 << 1, None),
        (move_register(0, 4, 1, 16), 1 << 1, UNUSABLE),
        // 無いレジスタと、仮想メモリの命令。
        (move_register(0, 0, 1, 4), 0, RESERVED),
        (0x4200_0001, 0, RESERVED),
        (0x43E0_0000, 0, None),
        (read_gte, 0, UNUSABLE),
        (read_gte, 1 << 30, None),
        // 無い部品も、使う設定にしてあれば、失敗しない。
        (0x4400_0000, 0, UNUSABLE),
        (0x4400_0000, 1 << 29, None),
        (0x4C00_0000, 0, UNUSABLE),
        (0x4C00_0000, 1 << 31, None),
        // メモリとの直接の読み書きは、COP0 でも設定がいる。
        (immediate(0x38, 0, 1, 0x100), 0, UNUSABLE),
        (immediate(0x38, 0, 1, 0x100), 1 << 28, None),
        (immediate(0x3A, 0, 1, 0x100), 0, UNUSABLE),
        (immediate(0x3A, 0, 1, 0x100), 1 << 30, None),
        (immediate(0x3B, 0, 1, 0x100), 1 << 31, None),
    ] {
        let (mut cpu, mut bus) = start(&[opcode]);
        cpu.pc = START;
        cpu.cop0.status = status;
        cpu.step(&mut bus);
        let actual = (cpu.pc != START + 4).then(|| code(&cpu));
        assert_eq!(actual, expected, "{opcode:#x} {status:#x}");
    }
}

#[test]
fn only_some_bits_of_cop0_can_be_written() {
    let registers = [
        // デバッグ用。
        (3, 0x1234_5678, 0x1234_5678),
        (5, 0x2345_6789, 0x2345_6789),
        (7, u32::MAX, 0xFF80_F03F),
        (9, 0x3456_789A, 0x3456_789A),
        (11, 0x4567_89AB, 0x4567_89AB),
        (12, u32::MAX, 0xF27F_FF3F),
        // 意味のない値。
        (16, u32::MAX, 0x20),
        (31, u32::MAX, 0x20),
    ];
    let mut cop0 = Cop0::default();
    for (register, value, _) in registers {
        cop0.write(register, value);
    }
    for (register, _, expected) in registers {
        assert_eq!(cop0.read(register), Some(expected), "{register}");
    }
}

#[test]
fn values_from_the_gte_arrive_one_instruction_later() {
    let read = move_register(2, 0, 1, 30);
    let (mut cpu, mut bus) = start(&[move_register(2, 4, 2, 30), read, addiu(3, 1, 0), NOP]);
    (cpu.r[1], cpu.r[2]) = (5, 9);
    run(&mut cpu, &mut bus, 4);
    assert_eq!((cpu.r[3], cpu.r[1]), (5, 9));
}

#[test]
fn the_gte_exchanges_words_with_memory() {
    let load = immediate(0x32, 0, 24, 0x100);
    let store = immediate(0x3A, 0, 24, 0x104);
    let (mut cpu, mut bus) = start(&[load, store]);
    bus.put(0x100, &[0x1234_5678]);
    run(&mut cpu, &mut bus, 2);
    assert_eq!(bus.memory[0x104 / 4], 0x1234_5678);
}

#[test]
fn reading_a_result_waits_for_the_calculation() {
    // 掛け算・割り算の命令の、値と、かかる時間。
    for (function, value, cycles) in [
        (0x18, 0x7FF, 6),
        (0x18, 0xFFFF_F800, 6),
        (0x18, 0x800, 9),
        (0x18, 0xFFF0_0000, 9),
        (0x18, 0x10_0000, 13),
        (0x19, 0xF_FFFF, 9),
        (0x19, 0xFFFF_F800, 13),
        (0x1A, 1, 36),
    ] {
        // 計算して、すぐに LO を読む。
        let (mut cpu, mut bus) = start(&[1 << 21 | 2 << 16 | function, 3 << 11 | 0x12]);
        (cpu.r[1], cpu.r[2]) = (value, 1);
        run(&mut cpu, &mut bus, 2);
        assert_eq!(bus.clock, 1 + cycles, "{function:#x} {value:#x}");
        assert_eq!(cpu.r[3], value);
    }
    // メモリに書くときも、待つ。
    let (mut cpu, mut bus) = start(&[NCLIP, immediate(0x3A, 0, 24, 0x100)]);
    run(&mut cpu, &mut bus, 2);
    assert_eq!(bus.clock, 1 + 8);
    // 間に別の命令を入れると、その分だけ待たない。
    let (mut cpu, mut bus) = start(&[NCLIP, NOP, NOP, NCLIP, move_register(2, 0, 1, 24)]);
    run(&mut cpu, &mut bus, 5);
    assert_eq!(bus.clock, 1 + 8 + 8);
}

/// キャッシュの中身を捨てる。
fn flush(cpu: &mut Cpu) {
    let control = cpu.cache.control;
    cpu.cache.control |= 1 << 2;
    for address in (0..0x1000).step_by(16) {
        cpu.cache.write(address, 0);
    }
    cpu.cache.control = control;
}

#[test]
fn cached_code_runs_until_it_is_flushed() {
    // 自分に戻り続ける。
    let code = [addiu(1, 0, 1), immediate(0x04, 0, 0, 0xFFFE), NOP];
    let (mut cpu, mut bus) = start(&code);
    cpu.cache.control = 1 << 11 | 1 << 8;
    run(&mut cpu, &mut bus, 6);
    assert_eq!((bus.fetched, cpu.r[1]), (4, 1));
    // 書き換えても、前の命令が動く。
    bus.put(START, &[addiu(1, 0, 2)]);
    run(&mut cpu, &mut bus, 3);
    assert_eq!((bus.fetched, cpu.r[1]), (4, 1));
    // キャッシュを使わない番地では、すぐに変わる。
    let mut other = cpu.clone();
    other.pc = UNCACHED + START;
    run(&mut other, &mut bus, 3);
    assert_eq!((bus.fetched, other.r[1]), (7, 2));

    flush(&mut cpu);
    run(&mut cpu, &mut bus, 3);
    assert_eq!((bus.fetched, cpu.r[1]), (11, 2));
}

#[test]
fn a_cache_line_is_filled_from_the_wanted_word() {
    let (mut cpu, mut bus) = start(&[]);
    for (control, offset, fetched) in [
        (1 << 11 | 1 << 8, 0, 4),
        (1 << 11 | 1 << 8, 4, 3),
        (1 << 11 | 1 << 8, 12, 1),
        (1 << 11, 0, 2),
        (1 << 11, 4, 3),
        // 使わない設定。
        (0, 0, 1),
    ] {
        cpu.cache = Cache::default();
        cpu.cache.control = control;
        bus.fetched = 0;
        cpu.pc = START + offset;
        cpu.step(&mut bus);
        assert_eq!(bus.fetched, fetched, "{control:#x} {offset}");
    }
    // 続きから読んだ行の、前のほうの命令。行の先頭から読み直す。
    cpu.cache = Cache::default();
    cpu.cache.control = 1 << 11 | 1 << 8;
    for (offset, fetched) in [(12, 1), (4, 4), (0, 0)] {
        bus.fetched = 0;
        cpu.pc = START + offset;
        cpu.step(&mut bus);
        assert_eq!(bus.fetched, fetched, "{offset}");
    }
    // 同じ行を使う、別の番地。
    cpu.cache = Cache::default();
    cpu.cache.control = 1 << 11 | 1 << 8;
    for address in [START, START + 0x1000, START] {
        bus.fetched = 0;
        cpu.pc = address;
        cpu.step(&mut bus);
        assert_eq!(bus.fetched, 4);
    }
}

#[test]
fn a_failed_fetch_is_not_cached() {
    let (mut cpu, mut bus) = start(&[]);
    cpu.cache.control = 1 << 11 | 1 << 8;
    for _ in 0..2 {
        cpu.pc = 0x0100_0000;
        cpu.step(&mut bus);
        assert_eq!(code(&cpu), 6);
    }
}

#[test]
fn isolated_writes_do_not_reach_memory() {
    let store = immediate(0x2B, 0, 1, 0x100);
    let (mut cpu, mut bus) = start(&[store, lw(2, 0, 0x100), NOP]);
    cpu.pc = UNCACHED + START;
    cpu.cache.control = 1 << 11;
    cpu.cop0.status |= 1 << 16;
    cpu.r[1] = 0xABCD;
    run(&mut cpu, &mut bus, 3);
    assert_eq!((bus.memory[0x100 / 4], cpu.r[2]), (0, 0xABCD));
}

#[test]
fn small_isolated_reads_use_the_wanted_bytes() {
    let (mut cpu, mut bus) = start(&[]);
    cpu.cache.control = 1 << 11;
    cpu.cop0.status |= 1 << 16;
    cpu.cache.write(0x100, 0x8877_6655);
    for (offset, size, mask, expected) in [
        (0, Size::Byte, 0xFF, 0x55),
        (1, Size::Byte, 0xFF, 0x66),
        (3, Size::Byte, 0xFF, 0x88),
        (0, Size::Half, 0xFFFF, 0x6655),
        (2, Size::Half, 0xFFFF, 0x8877),
        (0, Size::Word, u32::MAX, 0x8877_6655),
    ] {
        let value = cpu.read(&mut bus, 0x100 + offset, size).unwrap();
        assert_eq!(value & mask, expected, "{offset} {size:?}");
    }
}

#[test]
fn tags_can_be_read_while_isolated() {
    let (mut cpu, mut bus) = start(&[]);
    cpu.cache.control = 1 << 11 | 1 << 8;
    // 行の後ろの2つだけを読む。
    cpu.pc = START + 8;
    cpu.step(&mut bus);
    cpu.cache.control |= 1 << 2;
    cpu.cop0.status |= 1 << 16;
    // 下の4ビットが「読んである」の印で、その上が、番地の一致。
    for (address, expected) in [
        (START, 0b1_1100),
        (START + 0x1000, 0b0_1100),
        (START + 0x10, 0),
    ] {
        let value = cpu.read(&mut bus, address, Size::Word);
        assert_eq!(value, Ok(expected), "{address:#x}");
    }
}

#[test]
fn the_cache_is_controlled_through_an_address() {
    let (mut cpu, mut bus) = start(&[]);
    cpu.write(&mut bus, CACHE_CONTROL, Size::Word, 0x1E988)
        .unwrap();
    assert_eq!(cpu.cache.control, 0x1E988);
    assert_eq!(cpu.read(&mut bus, CACHE_CONTROL, Size::Word), Ok(0x1E988));
}
