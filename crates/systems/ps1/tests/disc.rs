//! 互換BIOSの、ディスクからの起動とファイルの機能を確かめる。

#[path = "console/calls.rs"]
mod calls;
mod console;

use calls::{NONE, text_of};
use cartbox_core_api::{DATA_SIZE, Disc, LEAD_IN, disc_time};
use cartbox_ps1::Machine;
use cartbox_ps1::cpu::{Bus, Size};
use cartbox_test_support::TestDisc;
use console::{A, B, Console};

/// 起動したプログラムが、受け取ったものを書く場所。
const REPORT: u32 = 0x8001_0100;
/// テストで使うメモリ。
const MEMORY: u32 = 0x8003_0000;
/// 名前を渡すときの置き場。
const PATH: u32 = 0x8002_F000;

const FIRST_FILE: u32 = 40;
/// [`Console::boot`] に渡した1つ目のファイル。設定と、起動するプログラムの次に並ぶ。
const DATA_LBA: u32 = FIRST_FILE + 3;

/// ドライブのイベントと、その種類。
const DISC: u32 = 0xF000_0003;
const READ_DONE: u32 = 0x10;
const FINISHED: u32 = 0x20;
const FAILED: u32 = 0x8000;
/// イベントの知らせ方。関数を呼ぶか、印を付ける。
const CALLS: u32 = 0x1000;
const MARKS: u32 = 0x2000;

const DRIVE: u32 = 0x1F80_1800;
const INTERRUPT_ENABLED: u32 = 0x1F80_1074;
const DISC_INTERRUPT: u32 = 1 << 2;
/// 命令が届いたことを知らせる、ドライブの答え。
const ACKNOWLEDGE: u32 = 3;

/// 数え続けるプログラム。
const IDLE: u32 = 0x8004_0000;
/// [`FINISH_COUNT`] を増やす、イベントの関数。
const COUNT_FINISH: u32 = 0x8004_0040;
/// 次の読み込みを始める、イベントの関数。
const READ_NEXT: u32 = 0x8004_0080;
/// 上の3つが使う変数。
const IDLE_COUNT: u32 = 0x8004_0100;
const FINISH_COUNT: u32 = 0x8004_0104;
/// 次に、関数の中で待つ回数を置く。
const READS_LEFT: u32 = 0x8004_0108;
/// [`READ_NEXT`] が読み込む場所。
const NEXT_TARGET: u32 = 0x8003_4000;

/// 引数とスタックを [`REPORT`] に書き、`mark` を書いて止まるプログラム。
fn program(mark: u32) -> Vec<u8> {
    let code = [
        0x3C08_8001,        // lui   t0, 0x8001
        0xAD04_0100,        // sw    a0, 0x100(t0)
        0xAD05_0104,        // sw    a1, 0x104(t0)
        0xAD1D_0108,        // sw    sp, 0x108(t0)
        0x2409_0000 | mark, // addiu t1, zero, mark
        0xAD09_010C,        // sw    t1, 0x10C(t0)
        0x1000_FFFF,        // b     .
        0,
    ];
    let mut file = b"PS-X EXE".to_vec();
    file.resize(DATA_SIZE, 0);
    for (offset, value) in [
        (0x10, 0x8001_0000_u32),
        (0x18, 0x8001_0000),
        (0x1C, DATA_SIZE as u32),
        (0x30, 0x801F_FFF0),
    ] {
        file[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    file.extend(code.iter().flat_map(|word| word.to_le_bytes()));
    file.resize(2 * DATA_SIZE, 0);
    file
}

/// フォルダの中の1項目。
fn record(name: &[u8], lba: u32, size: u32, is_folder: bool) -> Vec<u8> {
    let mut record = vec![0; 33];
    record[2..6].copy_from_slice(&lba.to_le_bytes());
    record[6..10].copy_from_slice(&lba.to_be_bytes());
    record[10..14].copy_from_slice(&size.to_le_bytes());
    record[14..18].copy_from_slice(&size.to_be_bytes());
    record[25] = u8::from(is_folder) << 1;
    record[32] = name.len() as u8;
    record.extend(name);
    record.resize(record.len().next_multiple_of(2) + 14, 0);
    record[0] = record.len() as u8;
    record
}

/// セクターをまたがないように、項目を並べる。
fn folder(records: &[Vec<u8>]) -> Vec<u8> {
    let mut data = Vec::new();
    for record in records {
        if data.len() % DATA_SIZE + record.len() > DATA_SIZE {
            data.resize(data.len().next_multiple_of(DATA_SIZE), 0);
        }
        data.extend(record);
    }
    data.resize(data.len().next_multiple_of(DATA_SIZE), 0);
    data
}

/// `files` の入ったディスク。フォルダは、1段だけ使える。
fn disc(files: &[(&str, Vec<u8>)]) -> Vec<Box<dyn Disc>> {
    let mut disc = TestDisc::new(2000);
    let mut folders = vec![""];
    for (path, _) in files {
        if let Some((name, _)) = path.split_once('\\')
            && !folders.contains(&name)
        {
            folders.push(name);
        }
    }
    let folder_lba = |index: usize| 22 + 4 * index as u32;
    let mut contents = vec![Vec::new(); folders.len()];
    let mut lba = FIRST_FILE;
    for (path, data) in files {
        let (parent, name) = path.split_once('\\').unwrap_or(("", path));
        let index = folders.iter().position(|name| *name == parent).unwrap();
        contents[index].push(record(name.as_bytes(), lba, data.len() as u32, false));
        disc.write(lba, data);
        lba += data.len().div_ceil(DATA_SIZE) as u32;
    }
    for (index, name) in folders.iter().enumerate().skip(1) {
        let record = record(name.as_bytes(), folder_lba(index), DATA_SIZE as u32, true);
        contents[0].insert(index - 1, record);
    }
    let mut table = Vec::new();
    for (index, name) in folders.iter().enumerate() {
        let name = if index == 0 { "\0" } else { name };
        table.extend([name.len() as u8, 0]);
        table.extend(folder_lba(index).to_le_bytes());
        table.extend([1, 0]);
        table.extend(name.as_bytes());
        table.resize(table.len().next_multiple_of(2), 0);

        let (own, parent) = (folder_lba(index), folder_lba(0));
        let with_size = |size: u32| {
            let first = [
                record(b"\0", own, size, true),
                record(b"\x01", parent, size, true),
            ];
            folder(&[&first[..], &contents[index]].concat())
        };
        let size = with_size(0).len() as u32;
        disc.write(own, &with_size(size));
    }
    let mut volume = vec![0; DATA_SIZE];
    volume[..6].copy_from_slice(b"\x01CD001");
    volume[0x84..0x88].copy_from_slice(&(table.len() as u32).to_le_bytes());
    volume[0x8C..0x90].copy_from_slice(&18_u32.to_le_bytes());
    disc.write(16, &volume);
    disc.write(18, &table);
    vec![Box::new(disc)]
}

/// 0から数えた値が並ぶ中身。
fn counting(size: usize) -> Vec<u8> {
    let words = (0..size as u32).step_by(4);
    words.flat_map(u32::to_le_bytes).take(size).collect()
}

fn ram(machine: &Machine, address: u32) -> u32 {
    machine.bus.ram()[address as usize % 0x20_0000 / 4]
}

/// 割り込みの処理の外にいて、次の機能を呼べるか。
fn is_idle(machine: &Machine) -> bool {
    machine.cpu.pc == IDLE + 4 && machine.cpu.load.register == 0
}

impl Console {
    /// 起動したプログラムが `mark` を書くまで進める。
    fn wait_for(&mut self, mark: u32) {
        self.run_until(|machine| ram(machine, REPORT + 0xC) == mark);
    }

    /// 設定のファイルから、`program(1)` を起動する。
    fn boot(files: &[(&str, Vec<u8>)]) -> Self {
        let mut all = vec![
            ("SYSTEM.CNF;1", b"BOOT = cdrom:\\MAIN.EXE;1\r\n".to_vec()),
            ("MAIN.EXE;1", program(1)),
        ];
        all.extend_from_slice(files);
        let mut console = Self::new(disc(&all));
        console.wait_for(1);
        console
    }

    fn path(&mut self, path: &str) -> u32 {
        self.text(PATH, path)
    }

    /// 割り込みを待つ間に使うプログラムを置いて、起動する。
    fn boot_with_events() -> Self {
        let mut console = Self::boot(&[("A.DAT;1", counting(20 * DATA_SIZE))]);
        console.write_code(
            IDLE,
            &[
                0x3C08_8004, // lui   t0, 0x8004
                0x8D09_0100, // lw    t1, 0x100(t0)
                0,
                0x2529_0001, // addiu t1, t1, 1
                0x1000_FFFC, // b     -4
                0xAD09_0100, // sw    t1, 0x100(t0)
            ],
        );
        console.write_code(
            COUNT_FINISH,
            &[
                0x3C08_8004, // lui   t0, 0x8004
                0x8D09_0104, // lw    t1, 0x104(t0)
                0,
                0x2529_0001, // addiu t1, t1, 1
                0x03E0_0008, // jr    ra
                0xAD09_0104, // sw    t1, 0x104(t0)
            ],
        );
        console.write_code(
            READ_NEXT,
            &[
                0x27BD_FFE8, // addiu sp, sp, -0x18
                0xAFBF_0014, // sw    ra, 0x14(sp)
                0x3C08_8004, // lui   t0, 0x8004
                0x8D09_0108, // lw    t1, 0x108(t0)
                0,
                0x1120_000E, // beqz  t1, 終わり
                0x2529_FFFF, // addiu t1, t1, -1
                0xAD09_0108, // sw    t1, 0x108(t0)
                0x2404_0001, // addiu a0, zero, 1
                0x3C05_8003, // lui   a1, 0x8003
                0x34A5_4000, // ori   a1, a1, 0x4000
                0x2406_0080, // addiu a2, zero, 0x80
                0x240A_00A0, // addiu t2, zero, 0xA0
                0x0140_F809, // jalr  t2
                0x2409_007E, // addiu t1, zero, 0x7E
                0x3C08_8004, // lui   t0, 0x8004
                0x8D08_010C, // lw    t0, 0x10C(t0)
                0,
                0x1D00_FFFF, // bgtz  t0, その場
                0x2508_FFFF, // addiu t0, t0, -1
                0x8FBF_0014, // 終わり: lw ra, 0x14(sp)
                0,
                0x03E0_0008, // jr    ra
                0x27BD_0018, // addiu sp, sp, 0x18
            ],
        );
        console.write_words(IDLE_COUNT, &[0; 4]);
        console
    }

    /// `steps` 命令の間、割り込みだけを受ける。そのあとも、プログラムが進むことを確かめる。
    fn idle(&mut self, steps: usize) {
        self.enter(IDLE, &[]);
        for _ in 0..steps {
            self.step();
        }
        let count = self.word(IDLE_COUNT) + 10;
        self.run_until(|machine| ram(machine, IDLE_COUNT) >= count && is_idle(machine));
    }

    /// 待たない仕事が、`count` 回終わるまで待つ。
    fn wait_for_finishes(&mut self, count: u32) {
        self.enter(IDLE, &[]);
        self.run_until(|machine| ram(machine, FINISH_COUNT) >= count && is_idle(machine));
        assert_eq!(self.word(FINISH_COUNT), count);
    }

    fn event(&mut self, spec: u32, mode: u32, function: u32) -> u32 {
        self.open_event(DISC, spec, mode, function)
    }

    /// 印の付く、読み終えた・仕事が終わった・失敗した、のイベント。
    fn marks(&mut self) -> [u32; 3] {
        [READ_DONE, FINISHED, FAILED].map(|spec| self.event(spec, MARKS, 0))
    }

    /// 印が付いていたか。
    fn is_marked(&mut self, event: u32) -> bool {
        self.call(B, 0x0B, &[event]) == 1
    }

    /// ファイルの始まりへ、待たずに動き始める。
    fn start_seeking(&mut self) {
        self.write(MEMORY, &disc_time(DATA_LBA + LEAD_IN));
        assert_eq!(self.call(A, 0x78, &[MEMORY]), 1);
    }

    fn write_register(&mut self, address: u32, value: u32) {
        let size = if address < DRIVE {
            Size::Word
        } else {
            Size::Byte
        };
        self.machine.bus.write(address, size, value).unwrap();
    }

    /// BIOS を通さずに、ドライブに命令を送る。
    fn send(&mut self, command: u32, parameters: &[u32]) {
        self.write_register(DRIVE, 0);
        for parameter in parameters {
            self.write_register(DRIVE + 2, *parameter);
        }
        self.write_register(DRIVE + 1, command);
    }

    /// ドライブに残っている答えの種類。無ければ0。
    fn answer(&mut self) -> u32 {
        self.write_register(DRIVE, 1);
        self.machine.bus.read(DRIVE + 3, Size::Byte).unwrap() & 7
    }

    /// 答えを待って確かめる。
    fn take_answer(&mut self) -> u32 {
        while self.answer() == 0 {
            self.idle(100);
        }
        let answer = self.answer();
        self.write_register(DRIVE + 3, 0x1F);
        answer
    }

    fn disc_interrupt(&mut self) -> u32 {
        self.word(INTERRUPT_ENABLED) & DISC_INTERRUPT
    }

    fn open(&mut self, path: &str) -> u32 {
        let path = self.path(path);
        self.call(A, 0x00, &[path, 1])
    }

    /// 名前で探した結果の、名前と大きさ。
    fn entry(&mut self) -> (String, u32) {
        let name = text_of(&self.bytes(MEMORY, 20));
        (name, self.word(MEMORY + 0x18))
    }
}

#[test]
fn settings_choose_the_program() {
    let settings = "BOOT=cdrom:\\EXE\\game_123.45;1 hello world\r\nTCB = 5\r\nEVENT = 1A\r\nSTACK = 801F8000\r\n";
    let mut console = Console::new(disc(&[
        ("SYSTEM.CNF;1", settings.into()),
        ("PSX.EXE;1", program(1)),
        ("EXE\\GAME_123.45;1", program(2)),
    ]));
    console.wait_for(2);
    assert_eq!(console.word(REPORT), 1);
    assert_eq!(console.word(REPORT + 4), 0);
    assert_eq!(console.word(REPORT + 8), 0x801F_8000);
    assert_eq!(console.bytes(0x8000_0180, 12), b"hello world\0");
    console.call(A, 0x9D, &[MEMORY, MEMORY + 4, MEMORY + 8]);
    let settings = [0, 4, 8].map(|offset| console.word(MEMORY + offset));
    assert_eq!(settings, [0x1A, 5, 0x801F_8000]);
}

#[test]
fn discs_without_settings_start_the_default_program() {
    let mut console = Console::new(disc(&[("PSX.EXE;1", program(3))]));
    console.wait_for(3);
    assert_eq!(console.word(REPORT + 8), 0x801F_FF00);
}

#[test]
fn inserting_a_disc_starts_the_game() {
    let mut console = Console::new(disc(&[("PSX.EXE;1", program(4))]));
    console.machine.bus.insert_disc(None);
    for _ in 0..1 << 21 {
        console.step();
    }
    assert_ne!(console.word(REPORT + 0xC), 4);
    console.machine.bus.insert_disc(Some(0));
    console.wait_for(4);
}

#[test]
fn files_are_read_by_the_sector() {
    let data = counting(5000);
    let mut console = Console::boot(&[("A.DAT;1", data.clone()), ("DATA\\B.DAT;1", vec![7; 10])]);
    let file = console.open("cdrom:\\A.DAT;1");
    assert_eq!(file, 2);
    assert_eq!(console.call(A, 0x02, &[file, MEMORY, 2048]), 2048);
    assert_eq!(console.bytes(MEMORY, 2048), data[..2048]);
    // 残りは、最後のセクターまで読む。
    assert_eq!(console.call(B, 0x34, &[file, MEMORY, 8192]), 4096);
    assert_eq!(console.bytes(MEMORY, 2952), data[2048..]);
    assert_eq!(console.call(B, 0x34, &[file, MEMORY, 2048]), NONE);
    assert_eq!(console.call(B, 0x54, &[]), 0x16);
    assert_eq!(console.call(B, 0x55, &[file]), 0x16);

    assert_eq!(console.call(A, 0x01, &[file, 4096, 0]), 4096);
    assert_eq!(
        console.call(A, 0x01, &[file, 2048_u32.wrapping_neg(), 1]),
        2048
    );
    assert_eq!(console.call(A, 0x01, &[file, 0, 2]), NONE);
    assert_eq!(console.call(A, 0x02, &[file, MEMORY, 100]), NONE);
    console.call(A, 0x02, &[file, MEMORY, 2048]);
    assert_eq!(console.word(MEMORY), 2048);
    assert_eq!(console.call(A, 0x04, &[file]), file);
    assert_eq!(console.call(A, 0x04, &[file]), NONE);
    assert_eq!(console.call(B, 0x54, &[]), 9);

    // 大文字と小文字、版の番号の有無は、どちらでもよい。
    for path in [
        "cdrom:\\data\\b.dat;1",
        "cdrom0:DATA\\B.DAT",
        "cdrom:\\\\DATA\\B.DAT;1",
    ] {
        let file = console.open(path);
        assert_eq!(file, 2, "{path}");
        assert_eq!(console.call(A, 0x02, &[file, MEMORY, 2048]), 2048);
        assert_eq!(console.word(MEMORY), 0x0707_0707);
        console.call(A, 0x04, &[file]);
    }
    for (path, error) in [
        ("cdrom:\\C.DAT;1", 2),
        ("cdrom:\\NONE\\A.DAT;1", 2),
        ("cdrom:\\DATA;1", 2),
        ("sim:\\A.DAT;1", 0x13),
        ("A.DAT;1", 0x13),
    ] {
        assert_eq!(console.open(path), NONE, "{path}");
        assert_eq!(console.call(B, 0x54, &[]), error, "{path}");
    }
    for expected in 2..16 {
        assert_eq!(console.open("cdrom:\\A.DAT;1"), expected);
    }
    assert_eq!(console.open("cdrom:\\A.DAT;1"), NONE);
    assert_eq!(console.call(B, 0x54, &[]), 0x18);
}

#[test]
fn folders_are_searched_by_name() {
    // フォルダの一覧が、2セクターにまたがる数。
    let names: Vec<_> = (10..60).map(|index| format!("FILE{index}.DAT;1")).collect();
    let mut files: Vec<_> = names.iter().map(|name| (&name[..], vec![0; 4])).collect();
    files.push(("DATA\\X.BIN;1", vec![0; 5]));
    files.push(("DATA\\Y.BIN;1", vec![0; 6]));
    let mut console = Console::boot(&files);
    let path = console.path("cdrom:\\FILE*");
    let mut found = Vec::new();
    let mut result = console.call(B, 0x42, &[path, MEMORY]);
    while result != 0 {
        assert_eq!(result, MEMORY);
        found.push(console.entry().0);
        result = console.call(B, 0x43, &[MEMORY]);
    }
    assert_eq!(found, names);

    let path = console.path("cdrom:\\FILE?9.DAT;1");
    console.call(B, 0x42, &[path, MEMORY]);
    assert_eq!(console.entry(), ("FILE19.DAT;1".to_owned(), 4));
    let path = console.path("cdrom:NONE*");
    assert_eq!(console.call(B, 0x42, &[path, MEMORY]), 0);

    // いまのフォルダを変えると、名前だけで探せる。
    assert_eq!(console.open("cdrom:X.BIN;1"), NONE);
    let path = console.path("cdrom:\\DATA");
    assert_eq!(console.call(B, 0x40, &[path]), 1);
    assert_eq!(console.open("cdrom:X.BIN;1"), 2);
    assert_ne!(console.open("cdrom:\\FILE10.DAT;1"), NONE);
    let path = console.path("cdrom:*");
    console.call(B, 0x42, &[path, MEMORY]);
    assert_eq!(console.entry(), ("X.BIN;1".to_owned(), 5));
    console.call(B, 0x43, &[MEMORY]);
    assert_eq!(console.entry(), ("Y.BIN;1".to_owned(), 6));
    assert_eq!(console.call(B, 0x43, &[MEMORY]), 0);
    let path = console.path("cdrom:\\NONE");
    assert_eq!(console.call(B, 0x40, &[path]), 0);
}

#[test]
fn text_goes_to_the_first_two_files() {
    let mut console = Console::boot(&[]);
    console.output.clear();
    let text = console.text(MEMORY, "abc");
    assert_eq!(console.call(A, 0x03, &[1, text, 3]), 3);
    assert_eq!(console.call(A, 0x09, &[0x64, 1]), 1);
    assert_eq!(console.output, "abcd");
    assert_eq!(console.call(A, 0x07, &[1]), 0);
}

#[test]
fn programs_are_loaded_and_replaced() {
    let mut console = Console::boot(&[("SUB\\NEXT.EXE;1", program(5))]);
    let path = console.path("cdrom:\\SUB\\NEXT.EXE;1");
    assert_eq!(console.call(A, 0x41, &[path, MEMORY]), 1);
    let header = [0, 8, 12, 32].map(|offset| console.word(MEMORY + offset));
    assert_eq!(header, [0x8001_0000, 0x8001_0000, 0x800, 0x801F_FFF0]);
    assert_eq!(console.word(REPORT + 0xC), 1);
    assert_eq!(console.call(A, 0x42, &[path, MEMORY]), 1);
    assert_eq!(console.word(0x8001_0010), 0x2409_0005);
    // 読み込んだところは、0で始まる。
    assert_eq!(console.word(REPORT + 0xC), 0);
    let path = console.path("cdrom:\\NONE.EXE;1");
    assert_eq!(console.call(A, 0x42, &[path, MEMORY]), 0);

    // 名前の大文字と版の番号は、補われる。
    let path = console.path("cdrom:\\sub\\next.exe");
    console.enter_function(A, 0x51, &[path, 0x801E_0000, 0x10]);
    console.wait_for(5);
    assert_eq!(console.word(REPORT + 8), 0x801E_0010);
}

#[test]
fn sectors_are_read_without_files() {
    let data = counting(3 * DATA_SIZE);
    let mut console = Console::boot(&[("A.DAT;1", data.clone())]);
    let path = console.path("cdrom:\\A.DAT;1");
    let lba = console.call(A, 0xA4, &[path]);
    assert_eq!(console.call(A, 0xA5, &[3, lba, MEMORY]), 3);
    assert_eq!(console.bytes(MEMORY, data.len()), data);
    let path = console.path("cdrom:\\B.DAT;1");
    assert_eq!(console.call(A, 0xA4, &[path]), NONE);
    assert_eq!(console.call(A, 0xA6, &[]), 2);
    console.machine.bus.insert_disc(None);
    // 先に、ふたが開いた知らせが届く。
    for reason in [0x08, 0x80] {
        assert_eq!(console.call(A, 0xA5, &[1, lba, MEMORY]), NONE);
        console.call(A, 0x94, &[MEMORY, MEMORY + 4]);
        assert_eq!(console.word(MEMORY), 0x11);
        assert_eq!(console.word(MEMORY + 4), reason);
    }
}

#[test]
fn background_reading_finishes_with_events() {
    let data = counting(2 * DATA_SIZE);
    let mut console = Console::boot(&[("A.DAT;1", data.clone())]);
    let path = console.path("cdrom:\\A.DAT;1");
    let position = console.call(A, 0xA4, &[path]) + LEAD_IN;
    console.write(MEMORY, &disc_time(position));
    let [read, finished, error] = console.marks();
    assert_eq!(console.call(A, 0x78, &[MEMORY]), 1);
    assert_eq!(console.call(B, 0x0B, &[finished]), 0);
    assert_eq!(console.call(B, 0x0A, &[finished]), 1);
    assert_eq!(console.call(A, 0x7E, &[2, MEMORY, 0x80]), 1);
    assert_eq!(console.call(B, 0x0A, &[finished]), 1);
    assert_eq!(console.call(B, 0x0B, &[read]), 1);
    assert_eq!(console.bytes(MEMORY, data.len()), data);
    assert_eq!(console.call(A, 0x7C, &[MEMORY]), 1);
    assert_eq!(console.call(B, 0x0A, &[finished]), 1);
    assert_eq!(console.bytes(MEMORY, 1), [2]);
    assert_eq!(console.call(A, 0x81, &[0x80]), 1);
    assert_eq!(console.call(B, 0x0A, &[finished]), 1);
    assert_eq!(console.call(B, 0x0B, &[error]), 0);

    console.machine.bus.insert_disc(None);
    console.call(A, 0x7E, &[1, MEMORY, 0x80]);
    assert_eq!(console.call(B, 0x0A, &[error]), 1);
}

#[test]
fn waiting_calls_finish_the_background_work_first() {
    let mut console = Console::boot_with_events();
    let [read, finished, error] = console.marks();
    console.start_seeking();
    assert_eq!(console.call(A, 0xA6, &[]), 2);
    assert!(console.is_marked(finished));

    for steps in [0, 100_000, 400_000] {
        console.start_seeking();
        assert_eq!(console.call(B, 0x0A, &[finished]), 1);
        console.write(MEMORY, &[0; 3 * DATA_SIZE]);
        console.call(A, 0x7E, &[3, MEMORY, 0x80]);
        console.idle(steps);
        assert_eq!(console.call(A, 0xA6, &[]), 2, "{steps}");
        assert!(console.is_marked(read), "{steps}");
        assert!(console.is_marked(finished), "{steps}");
        assert!(console.bytes(MEMORY, 3 * DATA_SIZE) == counting(3 * DATA_SIZE));
    }
    assert!(!console.is_marked(error));
    console.idle(1000);
}

#[test]
fn background_work_can_be_stopped() {
    let mut console = Console::boot_with_events();
    let [_, finished, error] = console.marks();
    for steps in [0, 100_000, 400_000] {
        console.start_seeking();
        assert_eq!(console.call(B, 0x0A, &[finished]), 1);
        console.call(A, 0x7E, &[20, MEMORY, 0x80]);
        console.idle(steps);
        assert_eq!(console.call(A, 0x72, &[]), 1);
        console.idle(500_000);
        assert_eq!(console.disc_interrupt(), 0, "{steps}");
        assert!(!console.is_marked(finished), "{steps}");
        assert!(!console.is_marked(error), "{steps}");
    }
    // 仕事が無ければ、ゲームが直接送った命令の答えを残す。
    console.send(0x01, &[]);
    while console.answer() == 0 {
        console.idle(100);
    }
    assert_eq!(console.call(A, 0x72, &[]), 1);
    assert_eq!(console.answer(), ACKNOWLEDGE);
}

/// 1セクターを読み、`spec` のイベントの関数から、続けて `count` 回読む。
fn read_from_events(spec: u32, count: u32, delay: u32, interrupt: u32) {
    let name = format!("{spec:x} {count} {delay} {interrupt}");
    let mut console = Console::boot_with_events();
    console.write_register(INTERRUPT_ENABLED, interrupt);
    console.event(FINISHED, CALLS, COUNT_FINISH);
    console.start_seeking();
    console.wait_for_finishes(1);
    assert_eq!(console.disc_interrupt(), interrupt, "{name}");

    console.event(spec, CALLS, READ_NEXT);
    console.write_words(READS_LEFT, &[count, delay]);
    console.write(NEXT_TARGET, &[0xEE; DATA_SIZE]);
    console.call(A, 0x7E, &[1, MEMORY, 0x80]);
    console.wait_for_finishes(2 + count);
    assert_eq!(console.word(READS_LEFT), 0, "{name}");
    assert_eq!(console.disc_interrupt(), interrupt, "{name}");
    assert!(console.bytes(MEMORY, DATA_SIZE) == counting(DATA_SIZE));
    if count != 0 {
        // 行き先を決めずに読むと、最後に読んだセクターから続く。
        assert!(
            console.bytes(NEXT_TARGET, DATA_SIZE) == counting(DATA_SIZE),
            "{name}"
        );
    }
}

#[test]
fn events_can_start_the_next_read() {
    read_from_events(READ_DONE, 1, 0, 0);
    read_from_events(FINISHED, 1, 0, 0);
    // 関数が終わる前に、次の答えが届く。
    read_from_events(FINISHED, 1, 100_000, 0);
}

#[test]
fn background_work_restores_the_interrupt() {
    for interrupt in [0, DISC_INTERRUPT] {
        read_from_events(FINISHED, 0, 0, interrupt);
        read_from_events(FINISHED, 2, 0, interrupt);
        read_from_events(READ_DONE, 2, 0, interrupt);
    }
}

#[test]
fn waiting_calls_discard_commands_sent_directly() {
    // 読んでいる途中に送った命令。次のセクターが届く前と、届いたあと。
    for steps in (0..160_000).step_by(20_000) {
        let mut console = Console::boot_with_events();
        console.send(0x0E, &[0x80]);
        assert_eq!(console.take_answer(), ACKNOWLEDGE);
        console.send(0x06, &[]);
        for _ in 0..3 {
            console.take_answer();
        }
        console.idle(steps);
        console.send(0x01, &[]);
        assert_eq!(console.call(A, 0xA6, &[]), 0x22, "{steps}");
    }

    // 止まり終わるのを待っている命令。
    let mut console = Console::boot_with_events();
    console.send(0x06, &[]);
    console.take_answer();
    console.take_answer();
    console.send(0x09, &[]);
    while console.take_answer() != ACKNOWLEDGE {}
    console.send(0x15, &[]);
    assert_ne!(console.call(A, 0xA6, &[]), NONE);
    assert_eq!(console.call(A, 0xA5, &[1, DATA_LBA, MEMORY]), 1);
    assert!(console.bytes(MEMORY, DATA_SIZE) == counting(DATA_SIZE));
}

#[test]
fn the_drive_can_be_set_up_during_another_setup() {
    for steps in (0..=300_000).step_by(50_000) {
        let mut console = Console::boot_with_events();
        console.send(0x0A, &[]);
        assert_eq!(console.take_answer(), ACKNOWLEDGE);
        console.idle(steps);
        assert_eq!(console.call(A, 0x71, &[]), 1, "{steps}");
        assert_eq!(console.call(A, 0xA5, &[1, DATA_LBA, MEMORY]), 1);
        assert!(console.bytes(MEMORY, DATA_SIZE) == counting(DATA_SIZE));
    }
}

#[test]
fn games_can_add_their_own_devices() {
    let mut console = Console::boot(&[]);
    let name = console.path("sim");
    // 名前だけの装置。
    console.write(MEMORY, &[0; 0x50]);
    console.write(MEMORY, &name.to_le_bytes());
    assert_eq!(console.call(B, 0x47, &[MEMORY]), 1);
    let path = MEMORY + 0x100;
    console.write(path, b"sim1f:x\0");
    let file = console.call(B, 0x32, &[path, 1]);
    assert_eq!(file, 2);
    let files = console.word(0x140);
    assert_eq!(console.word(files + 0x2C * file + 4), 0x1F);
    assert_eq!(console.call(B, 0x48, &[name]), 1);
    assert_eq!(console.call(B, 0x32, &[path, 1]), NONE);
    assert_eq!(console.call(B, 0x48, &[name]), 0);
}
