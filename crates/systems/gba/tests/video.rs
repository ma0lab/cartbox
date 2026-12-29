//! 画面。レジスタとメモリに直接書いて、1フレーム後の色を確かめる。
//!
//! テストROMは nba-emu/hw-test と destoer/gba_tests。正解の画像と比べる。

use std::fs;

use cartbox_core_api::{Core, Input};
use cartbox_gba::Machine;
use cartbox_gba::cpu::{Bus, Timing};
use cartbox_test_support::{read_png, testdata};

const N: Timing = Timing::NonSequential;
const VRAM: u32 = 0x0600_0000;
const OBJECT_TILES: u32 = 0x0601_0000;

const RED: u16 = 0x001F;
const GREEN: u16 = 0x03E0;
const BLUE: u16 = 0x7C00;
const WHITE: u16 = 0x7FFF;

struct Screen(Machine);

impl Screen {
    /// V-Blank の始まりで、`control` を設定した画面。
    ///
    /// 色は、背景もスプライトも、1が赤、2が緑、3が青。背景の一番奥は黒。
    fn new(control: u16) -> Self {
        let mut machine = Machine::new(0xEAFF_FFFE_u32.to_le_bytes().to_vec());
        machine.run_frame(&Input::default());
        let mut screen = Self(machine);
        screen.register(0x00, control);
        for (index, color) in [RED, GREEN, BLUE].into_iter().enumerate() {
            for palette in [0x0500_0002, 0x0500_0202] {
                screen.write(palette + 2 * index as u32, color);
            }
        }
        // 出さないスプライト。
        for index in 0..128 {
            screen.write(0x0700_0000 + 8 * index, 0x200);
        }
        screen
    }

    fn write(&mut self, address: u32, value: u16) {
        self.0.bus.write16(address, value, N);
    }

    fn register(&mut self, offset: u32, value: u16) {
        self.write(0x0400_0000 + offset, value);
    }

    /// `address` から32バイトの、16色の文字を、1色で塗る。
    fn fill_tile(&mut self, address: u32, color: u16) {
        for offset in (0..32).step_by(2) {
            self.write(address + offset, color * 0x1111);
        }
    }

    fn object(&mut self, index: u32, attributes: [u16; 3]) {
        for (offset, value) in (0..).step_by(2).zip(attributes) {
            self.write(0x0700_0000 + 8 * index + offset, value);
        }
    }

    /// 設定を効かせてから、1フレーム描く。
    fn draw(&mut self) {
        for _ in 0..2 {
            self.0.run_frame(&Input::default());
        }
    }

    /// 出ている色を、15ビットに戻したもの。
    fn color(&self, x: usize, y: usize) -> u16 {
        let pixels = self.0.frame().pixels;
        let pixel = &pixels[4 * (240 * y + x)..][..4];
        assert_eq!(pixel[3], 0xFF);
        (0..3)
            .map(|index| u16::from(pixel[index] >> 3) << (5 * index))
            .sum()
    }

    fn colors<const LENGTH: usize>(&self, positions: [(usize, usize); LENGTH]) -> [u16; LENGTH] {
        positions.map(|(x, y)| self.color(x, y))
    }
}

/// BG0 の全体が赤、BG1 の全体が緑の画面。
fn two_backgrounds(control: u16) -> Screen {
    let mut screen = Screen::new(control | 0x0300);
    screen.fill_tile(VRAM + 0x4000, 1);
    screen.fill_tile(VRAM + 0x8000, 2);
    screen.register(0x08, 1 << 2);
    screen.register(0x0A, 2 << 2 | 1);
    screen
}

#[test]
fn text_backgrounds_scroll_and_flip() {
    let mut screen = Screen::new(0x0100);
    // 1番の文字は、左上の1ドットだけが赤く、その右が緑。
    screen.write(VRAM + 0x4020, 0x0021);
    screen.register(0x08, 1 << 2);
    // 端の8ドットは、画面の左上から見えなくなり、反対側に回る。
    screen.write(VRAM, 1);
    for (column, flip) in [(2, 0), (4, 0x400), (6, 0x800), (8, 0xC00)] {
        screen.write(VRAM + 2 * (32 + column), 1 | flip);
    }
    screen.register(0x10, 4);
    screen.register(0x12, 8);
    screen.draw();
    assert_eq!(
        screen.colors([
            (12, 0),
            (13, 0),
            (35, 0),
            (34, 0),
            (44, 7),
            (67, 7),
            (12, 1)
        ]),
        [RED, GREEN, RED, GREEN, RED, RED, 0]
    );
    // 表は256ドットで繰り返す。
    screen.register(0x10, 256 - 100);
    screen.register(0x12, 256 - 50);
    screen.draw();
    assert_eq!(screen.color(100, 50), RED);
}

#[test]
fn text_maps_are_joined() {
    // `[大きさ, 横にずらす, 縦にずらす, 表の番号]`
    for (size, x, y, map) in [
        (1, 256, 0, 1),
        (1, 0, 256, 0),
        (2, 256, 0, 0),
        (2, 0, 256, 1),
        (3, 256, 0, 1),
        (3, 0, 256, 2),
        (3, 256, 256, 3),
    ] {
        let mut screen = Screen::new(0x0100);
        screen.fill_tile(VRAM + 0x4020, 1);
        screen.register(0x08, size << 14 | 1 << 2);
        screen.write(VRAM + 0x800 * map, 1);
        screen.register(0x10, x);
        screen.register(0x12, y);
        screen.draw();
        assert_eq!(screen.color(0, 0), RED, "{size} {x} {y}");
    }
}

#[test]
fn text_backgrounds_have_two_color_depths() {
    let mut screen = Screen::new(0x0100);
    screen.write(0x0500_0000 + 2 * 0x32, WHITE);
    // 16色では、3番のパレットの2番。
    screen.fill_tile(VRAM + 0x4020, 2);
    screen.write(VRAM, 3 << 12 | 1);
    screen.register(0x08, 1 << 2);
    screen.draw();
    assert_eq!(screen.color(0, 0), WHITE);
    // 256色では、番号がそのまま色になる。
    screen.write(VRAM + 0x4040, 0x3200);
    screen.register(0x08, 1 << 2 | 0x80);
    screen.draw();
    assert_eq!(screen.colors([(0, 0), (1, 0)]), [0, WHITE]);
}

#[test]
fn affine_backgrounds_wrap_or_end() {
    for (control, outside) in [(0, 0), (1 << 13, RED)] {
        let mut screen = Screen::new(0x0402);
        screen.write(VRAM + 0x4040, 0x0101);
        screen.write(VRAM, 1);
        screen.register(0x0C, control | 1 << 2);
        screen.draw();
        assert_eq!(
            screen.colors([(0, 0), (2, 0), (128, 0), (0, 128)]),
            [RED, 0, outside, outside]
        );
    }
}

#[test]
fn affine_maps_have_four_sizes() {
    for size in 0..4 {
        let mut screen = Screen::new(0x0402);
        // 表の (3, 2) が1番の文字で、その (0, 5) だけが赤い。
        let width = 16 << size;
        screen.write(VRAM + 2 * width + 2, 0x0100);
        screen.write(VRAM + 0x4040 + 8 * 5, 1);
        screen.register(0x0C, size << 14 | 1 << 2);
        screen.draw();
        assert_eq!(
            screen.colors([(24, 21), (24, 16), (25, 21), (24, 13)]),
            [RED, 0, 0, 0],
            "{size}"
        );
    }
}

#[test]
fn affine_backgrounds_are_transformed() {
    let mut screen = Screen::new(0x0403);
    screen.write(VRAM + 2 * (240 * 10 + 20), RED);
    // 縦横2倍で、絵の (10, 5) から出す。
    screen.register(0x20, 0x80);
    screen.register(0x26, 0x80);
    screen.register(0x28, 10 << 8);
    screen.register(0x2C, 5 << 8);
    screen.draw();
    assert_eq!(
        screen.colors([(20, 10), (21, 11), (19, 10), (22, 10), (20, 12)]),
        [RED, RED, 0, 0, 0]
    );
    // 90度回す。画面の右が、絵の下になる。
    screen.register(0x20, 0);
    screen.register(0x22, 0x100);
    screen.register(0x24, 0x100);
    screen.register(0x26, 0);
    screen.register(0x28, 0);
    screen.register(0x2C, 0);
    screen.draw();
    assert_eq!(screen.color(10, 20), RED);
}

#[test]
fn bitmaps_are_shown() {
    for (mode, offset, value, position) in [
        (3, 2 * (240 * 159 + 239), RED, (239, 159)),
        (4, 240 * 159 + 238, 0x0100, (239, 159)),
        (5, 2 * (160 * 127 + 159), RED, (159, 127)),
    ] {
        for frame in 0..2 {
            // モード3は、1枚だけ。
            let base = if mode == 3 {
                0
            } else {
                0xA000 * u32::from(frame)
            };
            let mut screen = Screen::new(0x0400 | frame << 4 | mode);
            screen.write(VRAM + base + offset, value);
            screen.draw();
            let (x, y) = position;
            assert_eq!(
                screen.colors([(x, y), (x - 1, y)]),
                [RED, 0],
                "{mode} {frame}"
            );
        }
    }
}

#[test]
fn modes_choose_the_backgrounds() {
    // 出る背景。ビットごとに BG0〜3。
    for (mode, visible) in [
        (0, 0b1111),
        (1, 0b0111),
        (2, 0b1100),
        (3, 0b0100),
        (4, 0b0100),
        (5, 0b0100),
    ] {
        for index in 0..4 {
            let mut screen = Screen::new(1 << (8 + index) | mode);
            // 番号も絵も、すべて1にする。
            for offset in (0..0x5000).step_by(2) {
                screen.write(VRAM + offset, 0x0101);
            }
            screen.register(0x08 + 2 * index, 0x80);
            screen.draw();
            let is_visible = screen.color(0, 0) != 0;
            assert_eq!(is_visible, visible >> index & 1 != 0, "{mode} {index}");
        }
    }
}

#[test]
fn layers_follow_their_priority() {
    let mut screen = two_backgrounds(0);
    screen.draw();
    assert_eq!(screen.color(0, 0), RED);
    // 同じ順なら、番号の小さい背景が手前。
    screen.register(0x08, 1 << 2 | 1);
    screen.draw();
    assert_eq!(screen.color(0, 0), RED);
    screen.register(0x08, 1 << 2 | 2);
    screen.draw();
    assert_eq!(screen.color(0, 0), GREEN);

    // スプライトは、同じ順の背景より手前。
    screen.register(0x00, 0x1300);
    screen.fill_tile(OBJECT_TILES, 3);
    for (priority, color) in [(1, BLUE), (2, GREEN)] {
        screen.object(0, [0, 0, priority << 10]);
        screen.draw();
        assert_eq!(screen.color(0, 0), color, "{priority}");
    }
}

#[test]
fn overlapping_objects_follow_their_priority() {
    let mut screen = Screen::new(0x1000);
    screen.fill_tile(OBJECT_TILES, 1);
    screen.fill_tile(OBJECT_TILES + 32, 2);
    // 同じ順なら、番号の小さいほうが上。
    for (first, second, color) in [(0, 0, RED), (1, 0, GREEN), (0, 1, RED)] {
        screen.object(0, [0, 0, first << 10]);
        screen.object(1, [0, 0, second << 10 | 1]);
        screen.draw();
        assert_eq!(screen.color(0, 0), color, "{first} {second}");
    }
}

#[test]
fn objects_have_twelve_sizes() {
    for (shape, sizes) in [
        [(8, 8), (16, 16), (32, 32), (64, 64)],
        [(16, 8), (32, 8), (32, 16), (64, 32)],
        [(8, 16), (8, 32), (16, 32), (32, 64)],
    ]
    .into_iter()
    .enumerate()
    {
        for (size, expected) in sizes.into_iter().enumerate() {
            let mut screen = Screen::new(0x1040);
            for tile in 0..64 {
                screen.fill_tile(OBJECT_TILES + 32 * tile, 1);
            }
            screen.object(0, [(shape as u16) << 14, (size as u16) << 14, 0]);
            screen.draw();
            let width = (0..240).filter(|x| screen.color(*x, 0) == RED).count();
            let height = (0..160).filter(|y| screen.color(0, *y) == RED).count();
            assert_eq!((width, height), expected, "{shape} {size}");
        }
    }
}

#[test]
fn objects_have_sizes_and_mappings() {
    // 1番目の文字の右、1番目の文字の下に当たる番号。
    for (control, right, below) in [(0x1000, 5, 36), (0x1040, 5, 6)] {
        let mut screen = Screen::new(control);
        for (tile, color) in [(4, 1), (right, 2), (below, 3)] {
            screen.fill_tile(OBJECT_TILES + 32 * tile, color);
        }
        // 16×16。左と上は、画面の外から始まる。
        screen.object(0, [252, 1 << 14 | 508, 4]);
        screen.object(1, [100, 1 << 14 | 1 << 12 | 1 << 13 | 200, 4]);
        screen.draw();
        assert_eq!(
            screen.colors([(0, 0), (4, 0), (0, 4), (12, 0), (0, 12)]),
            [RED, GREEN, BLUE, 0, 0]
        );
        // 縦横に裏返したもの。
        assert_eq!(
            screen.colors([(215, 115), (207, 115), (215, 107), (216, 115)]),
            [RED, GREEN, BLUE, 0]
        );
    }
}

#[test]
fn objects_have_256_colors() {
    let mut screen = Screen::new(0x1000);
    screen.write(0x0500_0200 + 2 * 200, WHITE);
    screen.write(OBJECT_TILES + 64, 200);
    screen.object(0, [1 << 13, 0, 2]);
    screen.draw();
    assert_eq!(screen.colors([(0, 0), (1, 0)]), [WHITE, 0]);
    // 16×16。番号の順なら、下の段は4つ先。表の形なら、奇数の番号は1つ前から始まる。
    for (control, tile, below) in [(0x1040, 2, 6), (0x1000, 3, 34)] {
        let mut screen = Screen::new(control);
        screen.write(OBJECT_TILES + 32 * 2, 1);
        screen.write(OBJECT_TILES + 32 * below, 2);
        screen.object(0, [1 << 13, 1 << 14, tile]);
        screen.draw();
        assert_eq!(
            screen.colors([(0, 0), (0, 8)]),
            [RED, GREEN],
            "{control:04X}"
        );
    }
}

#[test]
fn objects_have_16_palettes() {
    let mut screen = Screen::new(0x1000);
    screen.write(0x0500_0200 + 2 * 0x31, WHITE);
    screen.fill_tile(OBJECT_TILES, 1);
    screen.object(0, [0, 0, 3 << 12]);
    screen.draw();
    assert_eq!(screen.color(0, 0), WHITE);
}

#[test]
fn objects_are_transformed() {
    let mut screen = Screen::new(0x1000);
    screen.fill_tile(OBJECT_TILES, 1);
    // 2番目の組で、縦横2倍。
    for (index, value) in [0x80, 0, 0, 0x80].into_iter().enumerate() {
        screen.write(0x0700_0026 + 8 * index as u32, value);
    }
    // はみ出した分は切れる。範囲を2倍にすると、全部出る。
    screen.object(0, [1 << 8 | 20, 1 << 9 | 20, 0]);
    screen.object(1, [3 << 8 | 60, 1 << 9 | 60, 0]);
    screen.draw();
    assert_eq!(
        screen.colors([(20, 20), (27, 27), (28, 20), (60, 60), (75, 75), (76, 60)]),
        [RED, RED, 0, RED, RED, 0]
    );
}

#[test]
fn objects_are_slanted() {
    let mut screen = Screen::new(0x1000);
    // 左上の1ドットだけが緑。
    screen.fill_tile(OBJECT_TILES, 1);
    screen.write(OBJECT_TILES, 0x1112);
    // 1行下がるごとに、絵の1ドット右から出す。
    for (index, value) in [0x100, 0x100, 0, 0x100].into_iter().enumerate() {
        screen.write(0x0700_0006 + 8 * index as u32, value);
    }
    screen.object(0, [1 << 8, 0, 0]);
    screen.draw();
    assert_eq!(
        screen.colors([(3, 0), (4, 0), (0, 7), (4, 7), (5, 7)]),
        [0, GREEN, RED, RED, 0]
    );
}

#[test]
fn tall_objects_appear_only_at_one_end() {
    // 縦128ドット。下の端（256）をまたぐと、上にだけ出る。
    for (y, rows) in [(128, 128..160), (140, 0..12)] {
        let mut screen = Screen::new(0x1040);
        for tile in 0..64 {
            screen.fill_tile(OBJECT_TILES + 32 * tile, 1);
        }
        for (index, value) in [0x80, 0, 0, 0x80].into_iter().enumerate() {
            screen.write(0x0700_0006 + 8 * index as u32, value);
        }
        screen.object(0, [3 << 8 | y, 3 << 14, 0]);
        screen.draw();
        for row in 0..160 {
            let is_shown = screen.color(0, row) == RED;
            assert_eq!(is_shown, rows.contains(&row), "{y} {row}");
        }
    }
}

#[test]
fn bitmaps_hide_the_first_half_of_the_object_tiles() {
    let mut screen = Screen::new(0x1003);
    screen.fill_tile(OBJECT_TILES + 32 * 511, 1);
    screen.fill_tile(OBJECT_TILES + 32 * 512, 1);
    screen.object(0, [0, 0, 511]);
    screen.object(1, [0, 8, 512]);
    screen.draw();
    assert_eq!(screen.colors([(0, 0), (8, 0)]), [0, RED]);
}

#[test]
fn a_line_has_a_limited_time_for_objects() {
    // 64ドットのスプライトは、1行に19個まで。H-Blank を空けると14個まで。
    for (control, count) in [(0x1000, 19), (0x1020, 14)] {
        let mut screen = Screen::new(control);
        for tile in 0..8 {
            screen.fill_tile(OBJECT_TILES + 32 * tile, 1);
        }
        for index in 0..count {
            // 0の文字だけを使うので、見えない。
            screen.object(index, [0, 3 << 14, 0x200]);
        }
        screen.object(count, [0, 3 << 14 | 100, 0]);
        screen.draw();
        let is_whole = screen.color(163, 0) == RED;
        assert!(!is_whole, "{control:04X}");
        screen.object(0, [0x200, 0, 0]);
        screen.draw();
        assert_eq!(screen.color(163, 0), RED, "{control:04X}");
    }
}

#[test]
fn windows_choose_the_layers() {
    let mut screen = two_backgrounds(0x7000);
    screen.register(0x40, 10 << 8 | 20);
    screen.register(0x44, 10 << 8 | 20);
    screen.register(0x42, 15 << 8 | 30);
    screen.register(0x46, 15 << 8 | 30);
    // 窓0は BG0、窓1は BG1、外は何も出さない。
    screen.register(0x48, 0x0201);
    screen.register(0x4A, 0);
    screen.draw();
    assert_eq!(
        screen.colors([
            (10, 10),
            (19, 19),
            (15, 15),
            (20, 20),
            (29, 29),
            (9, 10),
            (30, 29)
        ]),
        [RED, RED, RED, GREEN, GREEN, 0, 0]
    );
    // 終わりが始まりより左にあると、端から反対側へ続く。
    screen.register(0x40, 200 << 8 | 20);
    screen.draw();
    assert_eq!(
        screen.colors([(0, 10), (19, 10), (20, 10), (199, 10), (200, 10), (239, 10)]),
        [RED, RED, 0, 0, RED, RED]
    );
}

#[test]
fn windows_choose_the_objects_and_effects() {
    let mut screen = two_backgrounds(0x3000);
    screen.fill_tile(OBJECT_TILES, 3);
    screen.object(0, [0, 8, 0]);
    screen.object(1, [0, 40, 0]);
    // 左の32ドットは BG0 だけ。外は、スプライトと、BG0 を黒くする効果もある。
    screen.register(0x40, 32);
    screen.register(0x44, 160);
    screen.register(0x48, 0x0001);
    screen.register(0x4A, 0x0031);
    screen.register(0x50, 3 << 6 | 1);
    screen.register(0x54, 16);
    screen.draw();
    assert_eq!(
        screen.colors([(0, 0), (8, 0), (32, 0), (40, 0)]),
        [RED, RED, 0, BLUE]
    );
}

#[test]
fn objects_can_be_a_window() {
    let mut screen = two_backgrounds(0x9000);
    screen.fill_tile(OBJECT_TILES, 1);
    screen.object(0, [2 << 10 | 8, 8, 0]);
    screen.register(0x4A, 0x0201);
    screen.draw();
    assert_eq!(
        screen.colors([(7, 8), (8, 8), (15, 15), (16, 8)]),
        [RED, GREEN, GREEN, RED]
    );
}

#[test]
fn object_windows_have_no_mosaic() {
    let mut screen = two_backgrounds(0x9000);
    screen.fill_tile(OBJECT_TILES, 1);
    // 4ドットのモザイクの途中から、窓が始まる。
    screen.object(0, [1 << 12, 0, 0]);
    screen.object(1, [2 << 10, 2, 0]);
    screen.register(0x4C, 0x0300);
    screen.register(0x4A, 0x0201);
    screen.draw();
    assert_eq!(
        screen.colors([(1, 0), (2, 0), (3, 0), (4, 0)]),
        [RED, GREEN, GREEN, GREEN]
    );
}

#[test]
fn colors_are_blended() {
    let mut screen = two_backgrounds(0);
    // BG0 と BG1 を、半分ずつ混ぜる。
    screen.register(0x50, 0x0241);
    screen.register(0x52, 0x0808);
    screen.draw();
    assert_eq!(screen.color(0, 0), 15 << 5 | 15);
    // 割合の合計が1を超えても、色はあふれない。
    screen.register(0x52, 0x1F1F);
    screen.draw();
    assert_eq!(screen.color(0, 0), RED | GREEN);
    // すぐ下が相手でなければ、混ざらない。
    screen.register(0x50, 0x2041);
    screen.draw();
    assert_eq!(screen.color(0, 0), RED);
    // 明るくする、暗くする。
    for (effect, color) in [(2, 15 << 10 | 15 << 5 | 31), (3, 16)] {
        screen.register(0x50, effect << 6 | 1);
        screen.register(0x54, 8);
        screen.draw();
        assert_eq!(screen.color(0, 0), color, "{effect}");
    }
}

#[test]
fn effects_stop_at_16() {
    let mut screen = two_backgrounds(0);
    // BG0 も BG1 も、暗い赤。
    screen.write(0x0500_0002, 8);
    screen.write(0x0500_0004, 8);
    // 下の BG1 だけの割合を、最大にする。
    screen.register(0x50, 0x0241);
    screen.register(0x52, 0x1F00);
    screen.draw();
    assert_eq!(screen.color(0, 0), 8);
    for (effect, color) in [(2, WHITE), (3, 0)] {
        screen.register(0x50, effect << 6 | 1);
        screen.register(0x54, 31);
        screen.draw();
        assert_eq!(screen.color(0, 0), color, "{effect}");
    }
}

#[test]
fn translucent_objects_are_always_blended() {
    let mut screen = two_backgrounds(0x1000);
    screen.fill_tile(OBJECT_TILES, 3);
    screen.object(0, [1 << 10, 0, 0]);
    // 効果を選んでいなくても、相手が選ばれていれば混ざる。
    screen.register(0x50, 0x0100);
    screen.register(0x52, 0x0808);
    screen.draw();
    assert_eq!(screen.colors([(0, 0), (8, 0)]), [15 << 10 | 15, RED]);
}

#[test]
fn backgrounds_have_a_mosaic() {
    let mut screen = Screen::new(0x0403);
    // 絵の (4, 3) だけが赤い。4×3ドットのマスの左上。
    screen.write(VRAM + 2 * (240 * 3 + 4), RED);
    screen.register(0x0C, 0x40);
    screen.register(0x4C, 0x23);
    screen.draw();
    assert_eq!(
        screen.colors([(4, 3), (7, 5), (3, 3), (8, 3), (4, 2), (4, 6)]),
        [RED, RED, 0, 0, 0, 0]
    );
}

#[test]
fn text_backgrounds_have_a_mosaic() {
    let mut screen = Screen::new(0x0100);
    // 文字の (4, 3) だけが赤い。4×3ドットのマスの左上。
    screen.write(VRAM + 0x4020 + 4 * 3 + 2, 1);
    screen.write(VRAM, 1);
    screen.register(0x08, 1 << 2 | 0x40);
    screen.register(0x4C, 0x23);
    screen.draw();
    assert_eq!(
        screen.colors([(4, 3), (7, 5), (3, 3), (8, 3), (4, 2), (4, 6)]),
        [RED, RED, 0, 0, 0, 0]
    );
}

#[test]
fn objects_have_a_vertical_mosaic() {
    let mut screen = Screen::new(0x1000);
    // 一番上の行が赤、その2行下が緑。
    screen.write(OBJECT_TILES, 0x1111);
    screen.write(OBJECT_TILES + 4 * 2, 0x2222);
    screen.object(0, [1 << 12 | 2, 0, 0]);
    screen.register(0x4C, 0x3000);
    screen.draw();
    // マスは画面の上から4行ずつ。スプライトの上には、はみ出さない。
    assert_eq!(
        screen.colors([(0, 1), (0, 2), (0, 3), (0, 4), (0, 7), (0, 8)]),
        [0, RED, RED, GREEN, GREEN, 0]
    );
}

#[test]
fn blank_screen_is_white() {
    let mut screen = two_backgrounds(0x80);
    screen.draw();
    assert_eq!(screen.colors([(0, 0), (239, 159)]), [WHITE; 2]);
}

#[test]
fn changes_in_the_middle_of_a_line_split_it() {
    let mut screen = Screen::new(0);
    screen.draw();
    // 100行目の、まん中あたり。
    while screen.0.bus.read16(0x0400_0006, N) != 100 {}
    let start = screen.0.bus.next_vblank() - 60 * 1232;
    let left = start + 500 - screen.0.bus.clock();
    screen.0.bus.idle(left as u32);
    screen.write(0x0500_0000, RED);
    // 最初のドットは46クロック目に出て、あとは4クロックごと。
    let written = screen.0.bus.clock() - start;
    let border = (written - 46).div_ceil(4) as usize;
    screen.0.run_frame(&Input::default());
    assert_eq!(
        screen.colors([(0, 100), (border - 1, 100), (border, 100), (0, 101)]),
        [0, 0, RED, RED]
    );
}

#[test]
fn video_memories_are_slower_while_drawing() {
    let mut screen = two_backgrounds(0x1000);
    for index in 0..128 {
        screen.object(index, [0, 0, 0]);
    }
    screen.draw();
    let bus = &mut screen.0.bus;
    // `line` 行目の途中で、100回読む時間。
    let mut cycles = |address, line| {
        while bus.read16(0x0400_0006, N) != line {}
        bus.idle(100);
        let start = bus.clock();
        for _ in 0..100 {
            bus.read16(address, N);
        }
        bus.clock() - start
    };
    for address in [VRAM, 0x0700_0000] {
        assert_eq!(cycles(address, 170), 100, "{address:08X}");
        assert!(cycles(address, 3) > 100, "{address:08X}");
    }
}

fn run_rom(path: &str, frames: usize) -> Machine {
    let mut machine = Machine::new(fs::read(testdata("gba", path)).unwrap());
    for _ in 0..frames {
        machine.run_frame(&Input::default());
    }
    machine
}

/// 正解の画像から、画面の各ドットの中心の色を取り出す。`area` は、画像の中の画面の範囲。
fn reference(path: &str, area: Option<[usize; 4]>) -> Vec<[u8; 3]> {
    let (image_width, image_height, image) = read_png(&testdata("gba", path));
    let [left, top, width, height] = area.unwrap_or([0, 0, image_width, image_height]);
    let mut colors = Vec::new();
    for y in 0..160 {
        for x in 0..240 {
            let x = left + (2 * x + 1) * width / 480;
            let y = top + (2 * y + 1) * height / 320;
            colors.push(image[y * image_width + x]);
        }
    }
    colors
}

/// 違うドットの一覧。`tolerance` は、画像を作ったときの色の変換の差。
fn differences(machine: &Machine, expected: &[[u8; 3]], tolerance: u8) -> Vec<(usize, usize)> {
    let pixels = machine.frame().pixels;
    pixels
        .chunks_exact(4)
        .zip(expected)
        .enumerate()
        .filter(|(_, (actual, expected))| {
            actual
                .iter()
                .zip(*expected)
                .any(|(a, b)| a.abs_diff(*b) > tolerance)
        })
        .map(|(index, _)| (index % 240, index / 240))
        .collect()
}

#[test]
fn windows_changed_in_the_frame_match_the_reference_image() {
    let machine = run_rom("destoer/window_midframe.gba", 60);
    let expected = reference("destoer/window_midframe.png", None);
    assert_eq!(differences(&machine, &expected, 4), []);
}

#[test]
fn object_mosaic_matches_the_reference_image() {
    let machine = run_rom("hw-test/sprite-hmosaic.gba", 60);
    // ほかのエミュレーターのウィンドウの写真。
    let expected = reference("hw-test/sprite-hmosaic.png", Some([68, 116, 1920, 1280]));
    assert_eq!(differences(&machine, &expected, 60), []);
}

#[test]
fn reference_point_is_read_at_the_start_of_the_line() {
    let machine = run_rom("hw-test/bgx.gba", 60);
    let expected = reference("hw-test/bgx.png", Some([1, 1, 1082, 722]));
    assert_eq!(differences(&machine, &expected, 60), []);
}

#[test]
fn display_control_takes_effect_after_two_lines() {
    let machine = run_rom("hw-test/dispcnt-latch.gba", 60);
    let expected = reference("hw-test/dispcnt-latch.png", Some([1, 0, 601, 401]));
    // 画像は、別の色の変換で作られている。
    let convert = |color: &[u8]| -> [u8; 3] {
        match color {
            [255, 0, 0, _] => [218, 93, 113],
            [0, 255, 0, _] => [124, 198, 73],
            [255, 255, 255, _] => [238; 3],
            _ => [25, 81, 111],
        }
    };
    let pixels = machine.frame().pixels;
    for (index, (actual, expected)) in pixels.chunks_exact(4).zip(&expected).enumerate() {
        let (x, y) = (index % 240, index / 240);
        // 右のほうは、画像の縮め方のせいで、文字の縁がにじんでいる。
        if x < 170 {
            let actual = convert(actual);
            let is_same = (0..3).all(|index| actual[index].abs_diff(expected[index]) < 40);
            assert!(is_same, "{x},{y}: {actual:?} {expected:?}");
        }
    }
}
