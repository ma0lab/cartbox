//! メモリーカードを、互換BIOSの機能で、ゲームと同じように使う。

#[path = "console/calls.rs"]
mod calls;
mod console;

use calls::{NONE, RETURN, text_of};
use cartbox_core_api::{Button, Buttons, Core, Pad, PadKind};
use cartbox_ps1::cpu::Bus;
use console::{A, B, Console};

const C: u32 = 0xC0;
const RA: usize = 31;

const TEXT: u32 = 0x8001_0000;
const ENTRY: u32 = 0x8001_0100;
const PADS: u32 = 0x8001_0200;
const DATA: u32 = 0x8002_0000;
const COPY: u32 = 0x8004_0000;
const CODE: u32 = 0x8005_0000;

const SECTOR: usize = 0x80;
const BLOCK: usize = 0x2000;

const READ: u32 = 1;
const WRITE: u32 = 2;
const CREATE: u32 = 0x200;
const BACKGROUND: u32 = 0x8000;

/// イベントの種類。
const LOW: u32 = 0xF000_0011;
const HIGH: u32 = 0xF400_0001;
const DONE: u32 = 0x0004;
const TIMEOUT: u32 = 0x0100;
const NEW: u32 = 0x2000;
const FAILED: u32 = 0x8000;
const RESULTS: [u32; 4] = [DONE, TIMEOUT, NEW, FAILED];
const VBLANK: u32 = 0xF200_0003;

const INTERRUPT_ENABLED: u32 = 0x1F80_1074;
const CARD_INTERRUPT: u32 = 1 << 7;

/// 失敗の理由。
const NOT_FOUND: u32 = 0x02;
const GENERAL: u32 = 0x10;
const EXISTS: u32 = 0x11;
const OTHER_DEVICE: u32 = 0x12;
const UNALIGNED: u32 = 0x16;
const NO_SPACE: u32 = 0x1C;

/// カードを使う用意をしたところ。
fn console() -> Console {
    let mut console = Console::new(Vec::new());
    start(&mut console);
    console
}

/// `card` の中身のカードを入れて、使う用意をしたところ。
fn console_with(card: &[u8]) -> Console {
    let mut console = Console::new(Vec::new());
    console.machine.load_save("memcard1", card).unwrap();
    start(&mut console);
    console
}

fn start(console: &mut Console) {
    let pad = Pad {
        kind: PadKind::Buttons,
        buttons: Buttons::from_iter([Button::South]),
        ..Pad::default()
    };
    console.machine.bus.set_pads(&[pad]);
    console.call(B, 0x12, &[PADS, 0x22, PADS + 0x40, 0x22]);
    console.call(B, 0x4A, &[1]);
    console.call(B, 0x4B, &[]);
    console.call(A, 0x70, &[]);
}

impl Console {
    fn card(&self) -> &[u8] {
        self.machine.save("memcard1").unwrap()
    }

    /// 目次の `block` 番（1〜15）の状態・大きさ・次・名前。
    fn entry(&self, block: usize) -> (u8, u32, u16, String) {
        let entry = &self.card()[block * SECTOR..][..SECTOR];
        assert_eq!(entry.iter().fold(0, |sum, byte| sum ^ byte), 0, "{block}");
        (
            entry[0],
            u32::from_le_bytes(entry[4..8].try_into().unwrap()),
            u16::from_le_bytes(entry[8..10].try_into().unwrap()),
            text_of(&entry[10..31]),
        )
    }

    /// 名前を1つ受け取る機能を呼ぶ。
    fn on_path(&mut self, number: u32, path: &str) -> u32 {
        let path = self.text(TEXT, path);
        self.call(B, number, &[path])
    }

    fn open(&mut self, path: &str, mode: u32) -> u32 {
        let path = self.text(TEXT, path);
        self.call(B, 0x32, &[path, mode])
    }

    fn create(&mut self, path: &str, blocks: u32) -> u32 {
        let file = self.open(path, WRITE | CREATE | blocks << 16);
        if file != NONE {
            assert_eq!(self.call(B, 0x36, &[file]), file);
        }
        file
    }

    fn error(&mut self) -> u32 {
        self.call(B, 0x54, &[])
    }

    /// `path` に合う名前を、順に全部探す。
    fn find(&mut self, path: &str) -> Vec<String> {
        let path = self.text(TEXT, path);
        let mut names = Vec::new();
        let mut found = self.call(B, 0x42, &[path, ENTRY]);
        while found != 0 {
            assert_eq!(found, ENTRY);
            names.push(text_of(&self.bytes(ENTRY, 20)));
            found = self.call(B, 0x43, &[ENTRY]);
        }
        names
    }

    /// `class` の結果のイベントを、全部用意する。
    fn events(&mut self, class: u32) -> [u32; 4] {
        RESULTS.map(|result| self.open_event(class, result, 0x2000, 0))
    }

    /// どれかのイベントが来るまで待って、その結果を返す。
    fn wait(&mut self, events: [u32; 4]) -> u32 {
        for _ in 0..1_000 {
            for (event, result) in events.into_iter().zip(RESULTS) {
                if self.call(B, 0x0B, &[event]) == 1 {
                    return result;
                }
            }
            for _ in 0..1_000 {
                self.machine.bus.idle(100);
                // 割り込みを受け付ける。
                self.call(B, 0x5C, &[0]);
            }
        }
        panic!("イベントが来ない");
    }

    /// 割り込みを受け付けながら、`count` 画面を待つ。
    fn wait_frames(&mut self, count: u64) {
        let end = self.machine.bus.frames() + count;
        while self.machine.bus.frames() < end {
            self.machine.bus.idle(100);
            self.call(B, 0x5C, &[0]);
        }
        // 最後の V-Blank の処理が終わるまで。
        self.call(B, 0x5C, &[0]);
    }

    /// カードとのやり取りの途中まで進める。
    fn wait_until_moving(&mut self) {
        for _ in 0..100_000 {
            if self.word(INTERRUPT_ENABLED) & CARD_INTERRUPT != 0 {
                return;
            }
            self.call(B, 0x5C, &[0]);
        }
        panic!("始まらない");
    }

    /// イベントが来るたびに、[`DATA`] の値を1つ増やす。
    fn count_events(&mut self, class: u32, spec: u32) {
        self.write_words(DATA, &[0]);
        self.write_code(
            CODE,
            &[
                0x3C08_0000 | DATA >> 16, // lui t0, DATA
                0x8D09_0000,              // lw t1, 0(t0)
                0,
                0x2529_0001, // addiu t1, t1, 1
                0x03E0_0008, // jr ra
                0xAD09_0000, // sw t1, 0(t0)
            ],
        );
        self.open_event(class, spec, 0x1000, CODE);
    }

    /// 1ブロックのファイルに、`data` を書く。
    fn fill(&mut self, path: &str, data: &[u8]) {
        self.write(DATA, data);
        let file = self.open(path, WRITE);
        let size = data.len() as u32;
        assert_eq!(self.call(B, 0x35, &[file, DATA, size]), size);
        self.call(B, 0x36, &[file]);
    }
}

/// `sector` の中の1バイトを変えて、確かめる値を合わせる。
fn change_byte(card: &mut [u8], sector: usize, offset: usize, value: u8) {
    let sector = &mut card[sector * SECTOR..][..SECTOR];
    sector[SECTOR - 1] ^= sector[offset] ^ value;
    sector[offset] = value;
}

fn pattern(size: usize, seed: usize) -> Vec<u8> {
    (0..size)
        .map(|index| ((index + seed) * 7 + index / 251) as u8)
        .collect()
}

#[test]
fn a_file_is_written_and_read_back() {
    let mut console = console();
    assert_eq!(console.create("bu00:BISLPS-00001SAVE", 2), 2);
    assert_eq!(
        console.entry(1),
        (0x51, 0x4000, 1, "BISLPS-00001SAVE".to_owned())
    );
    assert_eq!(console.entry(2), (0x53, 0, 0xFFFF, String::new()));

    let data = pattern(2 * BLOCK, 3);
    console.write(DATA, &data);
    let file = console.open("bu00:BISLPS-00001SAVE", WRITE);
    let written = console.call(B, 0x35, &[file, DATA, data.len() as u32]);
    assert_eq!(written, data.len() as u32);
    console.call(B, 0x36, &[file]);
    assert_eq!(console.card()[BLOCK..3 * BLOCK], data);

    // 途中から、ブロックの境目をまたいで読む。
    let file = console.open("bu00:BISLPS-0000?SAVE", READ);
    let start = BLOCK - SECTOR;
    assert_eq!(
        console.call(B, 0x33, &[file, start as u32, 0]),
        start as u32
    );
    assert_eq!(console.call(B, 0x34, &[file, COPY, 0x100]), 0x100);
    assert_eq!(console.bytes(COPY, 0x100), data[start..][..0x100]);
    // 終わりをこえる分は、読まない。
    console.call(B, 0x33, &[file, 0x3F80, 0]);
    assert_eq!(console.call(B, 0x34, &[file, COPY, 0x100]), 0x80);
    assert_eq!(console.call(B, 0x34, &[file, COPY, 0x80]), NONE);
    assert_eq!(console.error(), UNALIGNED);
    console.call(B, 0x33, &[file, 0, 0]);
    assert_eq!(console.call(B, 0x34, &[file, COPY, 0x81]), NONE);
    assert_eq!(console.error(), UNALIGNED);
}

#[test]
fn saves_survive_the_power_and_move_to_another_console() {
    let mut first = console();
    first.create("bu00:SAVE", 1);
    let revision = first.machine.saves()[0].revision;
    assert!(revision > 0);
    let card = first.card().to_vec();
    first.machine.reset();
    assert_eq!(first.card(), card);

    let mut second = console_with(&card);
    assert_eq!(second.machine.saves()[0].revision, 0);
    assert_eq!(second.find("bu00:*"), ["SAVE"]);
    assert!(second.machine.load_save("cartridge", &card).is_err());
    assert!(second.machine.load_save("memcard1", &card[1..]).is_err());
    assert_eq!(second.machine.save("cartridge"), None);
}

#[test]
fn files_are_found_erased_and_restored() {
    let mut console = console();
    for (name, blocks) in [("ALPHA", 1), ("BETA", 3), ("ALTO", 1)] {
        console.create(&format!("bu00:{name}"), blocks);
    }
    assert_eq!(console.find("bu00:*"), ["ALPHA", "BETA", "ALTO"]);
    assert_eq!(console.find("bu00:AL*"), ["ALPHA", "ALTO"]);
    assert_eq!(console.find("bu00:AL?O"), ["ALTO"]);
    assert_eq!(console.find("bu00:ALT"), [""; 0]);
    assert_eq!(console.word(ENTRY + 0x14), 0x50);
    assert_eq!(console.word(ENTRY + 0x18), 0x2000);
    assert_eq!(console.word(ENTRY + 0x20), 5 * 64);

    assert_eq!(console.on_path(0x45, "bu00:BETA"), 1);
    assert_eq!(
        [2, 3, 4].map(|block| console.entry(block).0),
        [0xA1, 0xA2, 0xA3]
    );
    assert_eq!(console.find("bu00:*"), ["ALPHA", "ALTO"]);
    assert_eq!(console.on_path(0x45, "bu00:BETA"), 0);
    assert_eq!(console.error(), NOT_FOUND);

    // 消したファイルだけを探す。
    console.call(C, 0x1A, &[1]);
    assert_eq!(console.call(C, 0x1D, &[]), 1);
    assert_eq!(console.find("bu00:*"), ["BETA"]);
    assert_eq!(console.word(ENTRY + 0x14), 0xA0);
    console.call(C, 0x1A, &[0]);

    assert_eq!(console.on_path(0x46, "bu00:BETA"), 1);
    assert_eq!(
        [2, 3, 4].map(|block| console.entry(block).0),
        [0x51, 0x52, 0x53]
    );
    assert_eq!(console.on_path(0x46, "bu00:BETA"), 0);
    assert_eq!(console.error(), EXISTS);

    // 一部がほかのファイルに使われたら、戻せない。
    console.on_path(0x45, "bu00:BETA");
    console.create("bu00:NEW", 1);
    assert_eq!(console.entry(2).3, "NEW");
    assert_eq!(console.on_path(0x46, "bu00:BETA"), 0);
}

#[test]
fn files_use_scattered_blocks() {
    let mut console = console();
    for name in ["A", "B", "C"] {
        console.create(&format!("bu00:{name}"), 1);
    }
    console.on_path(0x45, "bu00:B");
    console.create("bu00:LONG", 3);
    assert_eq!(console.entry(2), (0x51, 0x6000, 3, "LONG".to_owned()));
    assert_eq!(console.entry(4), (0x52, 0, 4, String::new()));
    assert_eq!(console.entry(5), (0x53, 0, 0xFFFF, String::new()));
    // ブロックの境目をまたいで書く。
    let data = pattern(4 * SECTOR, 5);
    console.write(DATA, &data);
    let file = console.open("bu00:LONG", WRITE);
    for (source, position) in [(0, BLOCK - SECTOR), (2 * SECTOR, 2 * BLOCK - SECTOR)] {
        console.call(B, 0x33, &[file, position as u32, 0]);
        console.call(B, 0x35, &[file, DATA + source as u32, 2 * SECTOR as u32]);
    }
    let card = console.card();
    let ends = [3 * BLOCK - SECTOR, 4 * BLOCK, 5 * BLOCK - SECTOR, 5 * BLOCK];
    for (start, part) in ends.into_iter().zip(data.chunks(SECTOR)) {
        assert_eq!(card[start..][..SECTOR], *part, "{start:x}");
    }
}

#[test]
fn a_full_card_is_reported() {
    let mut console = console();
    assert_eq!(console.create("bu00:BIG", 16), NONE);
    assert_eq!(console.error(), NO_SPACE);
    assert_ne!(console.create("bu00:BIG", 15), NONE);
    assert_eq!(console.entry(1), (0x51, 0x1E000, 1, "BIG".to_owned()));
    assert_eq!(console.create("bu00:MORE", 1), NONE);
    assert_eq!(console.error(), NO_SPACE);
    assert_eq!(console.create("bu00:BIG", 1), NONE);
    assert_eq!(console.error(), EXISTS);
    assert_eq!(console.open("bu00:MORE", READ), NONE);
    assert_eq!(console.error(), NOT_FOUND);
}

#[test]
fn files_are_renamed() {
    let mut console = console();
    console.create("bu00:OLD", 1);
    console.create("bu00:OTHER", 1);
    let mut rename = |new: &str| {
        let old = console.text(TEXT, "bu00:OLD");
        let new = console.text(TEXT + 0x40, new);
        let result = console.call(B, 0x44, &[old, new]);
        (result, console.error())
    };
    assert_eq!(rename("bu00:OTHER"), (0, EXISTS));
    assert_eq!(rename("bu10:NEW"), (0, OTHER_DEVICE));
    assert_eq!(rename("bu00:NEW").0, 1);
    assert_eq!(rename("bu00:NEWER"), (0, NOT_FOUND));
    assert_eq!(console.entry(1).3, "NEW");
}

#[test]
fn a_broken_card_is_formatted() {
    let blank = Console::new(Vec::new()).card().to_vec();
    let mut console = console_with(&[0xFF; 0x20000]);
    assert_eq!(console.open("bu00:SAVE", READ), NONE);
    assert_eq!(console.error(), GENERAL);
    // 目次の読み込みは、中身がおかしいことを「新しいカード」と知らせる。
    let events = console.events(HIGH);
    assert_eq!(console.call(A, 0xAC, &[0]), 1);
    assert_eq!(console.wait(events), NEW);

    assert_eq!(console.on_path(0x41, "bu00:"), 1);
    // 目次のあとの、使われないセクターは、書き換えない。
    for sectors in [0..36, 63..64] {
        let range = sectors.start * SECTOR..sectors.end * SECTOR;
        assert_eq!(console.card()[range.clone()], blank[range]);
    }
    assert_ne!(console.create("bu00:SAVE", 1), NONE);
}

#[test]
fn unreadable_cards_are_formatted_only_when_asked() {
    for (is_automatic, expected) in [(0, NONE), (1, 2)] {
        let mut console = console_with(&[0; 0x20000]);
        console.call(A, 0xAD, &[is_automatic]);
        assert_eq!(console.create("bu00:SAVE", 1), expected);
    }
}

#[test]
fn broken_sectors_are_replaced() {
    let mut card = Console::new(Vec::new()).card().to_vec();
    // 2つ目のブロックの、最初のセクターが壊れている。
    card[16 * SECTOR..][..4].copy_from_slice(&64_u32.to_le_bytes());
    card[17 * SECTOR - 1] = 64;
    let mut console = console_with(&card);
    console.create("bu00:SAVE", 1);
    let data = pattern(2 * SECTOR, 1);
    console.write(DATA, &data);
    let file = console.open("bu00:SAVE", WRITE);
    assert_eq!(console.call(B, 0x35, &[file, DATA, 0x100]), 0x100);
    assert_eq!(console.card()[36 * SECTOR..][..SECTOR], data[..SECTOR]);
    assert_eq!(console.card()[64 * SECTOR..][..SECTOR], [0; SECTOR]);
    assert_eq!(console.card()[65 * SECTOR..][..SECTOR], data[SECTOR..]);
}

/// タイトル画面などで、カードがあるかを確かめる手順。
#[test]
fn games_check_the_card_with_events() {
    let mut console = console();
    let (low, high) = (console.events(LOW), console.events(HIGH));
    assert_eq!(console.call(A, 0xAB, &[0]), 1);
    assert_eq!(console.wait(high), NEW);
    assert_eq!(console.wait(low), NEW);
    // 新しいカードだと分かったことを伝える。
    assert_eq!(console.call(A, 0xAF, &[0]), 1);
    assert_eq!(console.wait(low), DONE);
    assert_eq!(console.call(A, 0xAB, &[0]), 1);
    assert_eq!(console.wait(high), DONE);
    assert_eq!(console.wait(low), DONE);
    assert_eq!(console.call(A, 0xAC, &[0]), 1);
    assert_eq!(console.wait(high), DONE);
    assert_eq!(console.call(B, 0x58, &[]), 0);
    // 確かめただけでは、カードの中身は変わらない。
    assert_eq!(console.machine.saves()[0].revision, 0);

    // 2枚目は、入っていない。
    assert_eq!(console.call(A, 0xAB, &[0x10]), 1);
    assert_eq!(console.wait(high), TIMEOUT);
    assert_eq!(console.call(B, 0x58, &[]), 0x10);
    assert_eq!(console.call(B, 0x5C, &[1]), 0x11);
    assert_eq!(console.open("bu10:SAVE", READ), NONE);
    assert_eq!(console.error(), GENERAL);
}

#[test]
fn files_are_read_in_the_background() {
    let mut console = console();
    console.create("bu00:SAVE", 1);
    let data = pattern(BLOCK, 9);
    console.write(DATA, &data);
    let high = console.events(HIGH);
    let file = console.open("bu00:SAVE", WRITE | BACKGROUND);
    let done = console.events(file);
    assert_eq!(console.call(B, 0x35, &[file, DATA, 0x2000]), 0);
    // 動いている間は、次を始められない。
    assert_eq!(console.call(B, 0x35, &[file, DATA, 0x2000]), NONE);
    assert_eq!(console.wait(high), DONE);
    assert_eq!(console.wait(done), DONE);
    assert_eq!(console.card()[BLOCK..2 * BLOCK], data);

    console.call(B, 0x33, &[file, 0x80, 0]);
    assert_eq!(console.call(B, 0x34, &[file, COPY, 0x80]), 0);
    assert_eq!(console.wait(high), DONE);
    assert_eq!(console.bytes(COPY, 0x80), data[0x80..0x100]);
}

#[test]
fn single_sectors_are_accessed() {
    let mut console = console();
    let data = pattern(SECTOR, 2);
    console.write(DATA, &data);
    assert_eq!(console.call(B, 0x4E, &[0, 0x401, DATA]), 0);
    // 差し込んだばかりのカードには、そのままでは書けない。
    assert_eq!(console.call(B, 0x4E, &[0, 0x3FF, DATA]), 1);
    assert_eq!(console.call(B, 0x5C, &[0]), 4);
    assert_eq!(console.call(B, 0x4F, &[0, 0x3FF, COPY]), 0);
    assert_eq!(console.call(B, 0x5D, &[0]), 0x21);
    console.call(B, 0x50, &[]);
    assert_eq!(console.call(B, 0x4E, &[0, 0x3FF, DATA]), 1);
    assert_eq!(console.call(B, 0x5D, &[0]), 1);
    assert_eq!(console.card()[0x3FF * SECTOR..], data);
    assert_eq!(console.call(B, 0x4F, &[0, 0x3FF, COPY]), 1);
    assert_eq!(console.call(B, 0x5D, &[0]), 1);
    assert_eq!(console.bytes(COPY, SECTOR), data);
    // 無いセクターは、受け付けるが、失敗する。
    assert_eq!(console.call(B, 0x4F, &[0, 0x400, COPY]), 1);
    assert_eq!(console.call(B, 0x5D, &[0]), 0x21);
}

/// イベントが来たときに、割り込みの中で、ゲームの関数を呼ぶ使い方。
#[test]
fn games_are_called_for_each_sector() {
    let mut console = console();
    console.count_events(LOW, DONE);
    let high = console.events(HIGH);
    console.call(A, 0xAC, &[0]);
    assert_eq!(console.wait(high), DONE);
    // 先頭・試し書き・目次の15・壊れたセクターの20。
    assert_eq!(console.word(DATA), 37);
}

#[test]
fn a_card_pulled_out_while_writing_is_a_timeout() {
    let mut console = console();
    console.create("bu00:SAVE", 1);
    let high = console.events(HIGH);
    let file = console.open("bu00:SAVE", WRITE | BACKGROUND);
    console.call(B, 0x35, &[file, DATA, 0x2000]);
    console.wait_until_moving();
    let card = console.machine.bus.card_mut().take();
    assert_eq!(console.wait(high), TIMEOUT);
    // 差し直せば、また使える。
    *console.machine.bus.card_mut() = card;
    assert_eq!(console.find("bu00:*"), ["SAVE"]);
}

#[test]
fn pads_are_read_while_the_card_is_used() {
    let mut console = console();
    console.write(PADS, &[0x55; 4]);
    console.create("bu00:SAVE", 1);
    assert_eq!(console.bytes(PADS, 4), [0, 0x41, 0xFF, 0xBF]);
    // コントローラーを読まない設定でも、カードは使える。
    console.call(B, 0x4A, &[0]);
    console.write(PADS, &[0x55; 4]);
    assert_eq!(console.find("bu00:*"), ["SAVE"]);
    assert_eq!(console.bytes(PADS, 4), [0x55; 4]);
}

#[test]
fn closing_a_file_does_not_redirect_background_writing() {
    // 空いた置き場は、次に開くファイルか、名前で探す機能に使われる。
    let others: [fn(&mut Console); 2] = [
        |console| assert_ne!(console.open("bu00:FIRST", READ), NONE),
        |console| assert_eq!(console.find("bu00:F*"), ["FIRST"]),
    ];
    for use_file in others {
        let mut console = console();
        console.create("bu00:FIRST", 1);
        console.create("bu00:SECOND", 1);
        let (first, second) = (pattern(BLOCK, 1), pattern(BLOCK, 77));
        console.fill("bu00:FIRST", &first);
        let high = console.events(HIGH);
        console.write(DATA, &second);
        let file = console.open("bu00:SECOND", WRITE | BACKGROUND);
        assert_eq!(console.call(B, 0x35, &[file, DATA, BLOCK as u32]), 0);
        console.call(B, 0x36, &[file]);
        use_file(&mut console);
        assert_eq!(console.wait(high), DONE);
        assert!(console.card()[BLOCK..2 * BLOCK] == first);
        assert!(console.card()[2 * BLOCK..3 * BLOCK] == second);
    }
}

#[test]
fn the_card_can_be_stopped_while_it_is_used() {
    for number in [0x4A, 0x4C] {
        for delay in (0..3_000).step_by(600) {
            let mut console = console();
            console.call(A, 0xAC, &[0]);
            console.wait_until_moving();
            console.machine.bus.idle(delay);
            console.call(B, number, &[0]);
            assert_eq!(console.word(INTERRUPT_ENABLED) & CARD_INTERRUPT, 0);
            // 割り込みが続いていたら、ここが終わらない。
            console.wait_frames(2);
        }
    }
}

#[test]
fn the_card_can_be_set_up_again_in_a_critical_section() {
    for delay in (0..3_000).step_by(600) {
        let mut console = console();
        console.create("bu00:SAVE", 1);
        console.call(A, 0xAC, &[0]);
        console.wait_until_moving();
        let status = console.machine.cpu.cop0.status;
        console.machine.cpu.cop0.status = status & !1;
        // 返事の割り込みが、受け付けられないまま残る。
        console.machine.bus.idle(delay);
        console.call(B, 0x4A, &[0]);
        console.machine.cpu.cop0.status = status;
        assert_eq!(console.find("bu00:*"), ["SAVE"]);
    }
}

#[test]
fn stopped_writing_continues_after_a_restart() {
    let mut console = console();
    console.create("bu00:SAVE", 1);
    let data = pattern(BLOCK, 6);
    console.write(DATA, &data);
    let high = console.events(HIGH);
    let file = console.open("bu00:SAVE", WRITE | BACKGROUND);
    console.call(B, 0x35, &[file, DATA, BLOCK as u32]);
    console.wait_frames(10);
    console.wait_until_moving();
    console.call(B, 0x4C, &[]);
    let revision = console.machine.saves()[0].revision;
    console.wait_frames(5);
    assert_eq!(console.machine.saves()[0].revision, revision);
    console.call(B, 0x4B, &[]);
    assert_eq!(console.wait(high), DONE);
    assert!(console.card()[BLOCK..2 * BLOCK] == data);
}

#[test]
fn a_wrong_checksum_in_the_first_sector_is_ignored() {
    let mut first = console();
    first.create("bu00:SAVE", 1);
    let mut card = first.card().to_vec();
    card[SECTOR - 1] = 0;
    let mut console = console_with(&card);
    console.call(A, 0xAD, &[1]);
    assert_ne!(console.open("bu00:SAVE", READ), NONE);
    assert_eq!(console.card()[..63 * SECTOR], card[..63 * SECTOR]);
}

#[test]
fn an_unreadable_entry_ends_the_file() {
    let mut first = console();
    first.create("bu00:LONG", 3);
    first.create("bu00:OTHER", 1);
    let mut card = first.card().to_vec();
    // 2つ目のブロックの続きが OTHER になっていて、確かめる値が合わない。
    card[2 * SECTOR + 8] = 3;
    let mut console = console_with(&card);
    assert_eq!(console.on_path(0x45, "bu00:LONG"), 1);
    assert_eq!(console.find("bu00:*"), ["OTHER"]);
    assert_eq!(console.entry(4).0, 0x51);
}

#[test]
fn an_interrupted_restore_does_not_share_blocks() {
    for count in 1..=3 {
        let mut console = console();
        console.create("bu00:LONG", 3);
        console.on_path(0x45, "bu00:LONG");
        let path = console.text(TEXT, "bu00:LONG");
        console.enter_function(B, 0x46, &[path]);
        console.machine.cpu.r[RA] = RETURN;
        // `count` 個のブロックを戻したところで、カードを抜く。
        console.run_until(|machine| {
            let card = machine.save("memcard1").unwrap();
            let is_used = |block: &usize| card[block * SECTOR] >> 4 == 5;
            (1..4).filter(is_used).count() == count
        });
        let card = console.machine.bus.card_mut().take();
        console.run_until(|machine| machine.cpu.pc == RETURN);
        *console.machine.bus.card_mut() = card;

        assert_ne!(console.create("bu00:NEW", 1), NONE, "{count}");
        let data = pattern(BLOCK, count);
        console.fill("bu00:NEW", &data);
        console.on_path(0x45, "bu00:LONG");
        assert_eq!(console.find("bu00:*"), ["NEW"], "{count}");
        let block = (1..16).find(|block| console.entry(*block).3 == "NEW");
        let block = block.unwrap();
        assert!(console.card()[block * BLOCK..][..BLOCK] == data, "{count}");
    }
}

#[test]
fn entries_are_not_moved_by_the_broken_sector_list() {
    let mut card = Console::new(Vec::new()).card().to_vec();
    // 目次の1つ目が、壊れたセクターの一覧にある。
    change_byte(&mut card, 16, 0, 1);
    for offset in 1..4 {
        change_byte(&mut card, 16, offset, 0);
    }
    let mut console = console_with(&card);
    assert_ne!(console.create("bu00:SAVE", 1), NONE);
    assert_eq!(console.entry(1).3, "SAVE");
    // 目次を忘れさせて、読み直す。
    console.call(A, 0x70, &[]);
    assert_eq!(console.find("bu00:*"), ["SAVE"]);
}

#[test]
fn setup_turns_off_automatic_formatting() {
    let mut console = console_with(&[0xFF; 0x20000]);
    console.call(A, 0xAD, &[1]);
    console.call(A, 0x70, &[]);
    assert_eq!(console.open("bu00:SAVE", READ), NONE);
    assert_eq!(console.card()[..SECTOR], [0xFF; SECTOR]);
}

#[test]
fn a_swapped_card_is_not_overwritten() {
    let mut other = console();
    other.create("bu00:OTHER", 1);
    // 差し込んだばかりの印を付ける。
    other.machine.reset();
    let mut console = console();
    assert_eq!(console.find("bu00:*"), [""; 0]);
    *console.machine.bus.card_mut() = other.machine.bus.card_mut().take();
    let before = console.card().to_vec();
    // 裏で使う設定では、覚えている目次を、確かめずに使う。
    let mode = WRITE | CREATE | BACKGROUND | 1 << 16;
    assert_eq!(console.open("bu00:SAVE", mode), NONE);
    assert_eq!(console.error(), GENERAL);
    assert!(console.card() == before);
    assert_eq!(console.find("bu00:*"), ["OTHER"]);
}

#[test]
fn files_of_odd_sizes_stay_in_the_buffer() {
    let mut first = console();
    first.create("bu00:SAVE", 1);
    let mut card = first.card().to_vec();
    // 1010h バイト。
    change_byte(&mut card, 1, 4, 0x10);
    change_byte(&mut card, 1, 5, 0x10);
    let mut console = console_with(&card);
    console.write(COPY, &[0xAA; 2 * BLOCK]);
    let file = console.open("bu00:SAVE", READ);
    assert_eq!(console.call(B, 0x34, &[file, COPY, 0x1100]), 0x1080);
    assert_eq!(console.bytes(COPY, 0x1080), [0; 0x1080]);
    let rest = console.bytes(COPY + 0x1080, 2 * BLOCK - 0x1080);
    assert!(rest.iter().all(|byte| *byte == 0xAA));
}

#[test]
fn long_names_are_cut_the_same_way_everywhere() {
    let mut console = console();
    let path = "bu00:ABCDEFGHIJKLMNOPQRSTUVWX";
    assert_ne!(console.create(path, 1), NONE);
    assert_eq!(console.create(path, 1), NONE);
    assert_eq!(console.error(), EXISTS);
    assert_ne!(console.open(path, READ), NONE);
    assert_eq!(console.find("bu00:*"), ["ABCDEFGHIJKLMNOPQRST"]);
}

#[test]
fn no_vblank_is_missed_while_the_card_is_read() {
    let mut console = console();
    let high = console.events(HIGH);
    console.wait_frames(1);
    console.count_events(VBLANK, 2);
    let start = console.machine.bus.frames();
    console.call(A, 0xAC, &[0]);
    assert_eq!(console.wait(high), DONE);
    console.wait_frames(1);
    let frames = console.machine.bus.frames() - start;
    assert!(frames > 30, "{frames}");
    assert_eq!(u64::from(console.word(DATA)), frames);
}
