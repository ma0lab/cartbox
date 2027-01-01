use super::*;
use crate::cpu::gte::exact::Place;
use crate::video::Video;

const NOW: u64 = u64::MAX / 2;

/// 画面いっぱいに描ける設定で始める。
fn video(scale: usize) -> Video {
    let mut video = Video::default();
    video.set_scale(scale);
    send(&mut video, &[0xE300_0000, 0xE400_0000 | 1023 | 511 << 10]);
    video
}

fn send(video: &mut Video, words: &[u32]) {
    for word in words {
        video.write(*word, None, NOW);
    }
}

/// 1色の三角形か四角。頂点は、ゲームに渡る位置と、端数まで求めた位置と奥行き。
fn draw(video: &mut Video, command: u32, vertices: &[(i16, i16, [f32; 3])]) {
    video.write(command, None, NOW);
    for (x, y, [exact_x, exact_y, depth]) in vertices {
        let place = Place {
            x: *exact_x,
            y: *exact_y,
            depth: *depth,
        };
        video.write(vertex(*x, *y), Some(place), NOW);
    }
}

fn vertex(x: i16, y: i16) -> u32 {
    u32::from(x as u16) | u32::from(y as u16) << 16
}

fn dot(video: &Video, x: usize, y: usize) -> u32 {
    let fine = video.fine.as_ref().unwrap();
    fine.dots[fine.index(x, y)]
}

/// 左上の `width`×`height` の、塗られたところを `#` にする。
fn picture(video: &Video, width: usize, height: usize) -> Vec<String> {
    let mark = |x, y| if dot(video, x, y) == 0 { '.' } else { '#' };
    (0..height)
        .map(|y| (0..width).map(|x| mark(x, y)).collect())
        .collect()
}

/// どの細かいドットも、元のドットと同じ色か。塗った色の、元の色に残らない細かい違いは、気にしない。
fn assert_same(video: &Video) {
    let scale = video.fine.as_ref().unwrap().scale;
    for (x, y) in (0..80).flat_map(|y| (0..80).map(move |x| (x, y))) {
        let expected = widen(video.pixel((x / scale) as u32, (y / scale) as u32));
        assert_eq!(dot(video, x, y) & VISIBLE, expected & VISIBLE, "{x} {y}");
    }
}

/// でたらめな値の並び。
struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn below(&mut self, limit: u32) -> u32 {
        (self.next() >> 8) % limit
    }
}

#[test]
fn the_picture_of_the_game_does_not_change() {
    for scale in [2, 4] {
        let mut videos = [video(1), video(scale)];
        let mut random = Random(0x1234_5678 + scale as u32);
        for _ in 0..3000 {
            let mut words = vec![match random.below(14) {
                0 => 0x0200_0000,
                1 => 0x8000_0000,
                2 => 0xA000_0000,
                3 => 0x0100_0000,
                4 => 0xE100_0000 | random.below(0x4000),
                5 => 0xE200_0000 | random.below(0x10_0000),
                6 => 0xE600_0000 | (random.below(4) * random.below(2)),
                7 => 0x4000_0000 | random.below(4) << 28 & 0x1000_0000,
                // 描く範囲は、上下や左右が逆のことも、メモリの外まであることもある。
                8 => 0xE300_0000 | (random.below(3) * random.below(0x10_0000) / 8),
                9 => 0xE400_0000 | (0xF_FFFF - random.below(3) * random.below(0x10_0000) / 8),
                10 => 0xE500_0000 | (random.below(2) * random.below(0x40_0000)),
                11 => 0x6000_0000 | random.below(32) << 24,
                _ => 0x2000_0000 | random.below(32) << 24,
            }];
            words[0] |= random.below(0x100_0000) * u32::from(words[0] >> 29 < 4);
            if words[0] >> 24 == 0xE1 {
                // 横のページと、色の混ぜ方だけを変える。
                words[0] &= 0xFF00_07FF;
            }
            let length = crate::video::packet_length(words[0]);
            let is_transfer = matches!(words[0] >> 29, 0 | 4 | 5);
            while words.len() < length {
                let size = if is_transfer && words.len() == length - 1 {
                    vertex(1 + random.below(40) as i16, 1 + random.below(24) as i16)
                } else {
                    vertex(random.below(400) as i16 - 40, random.below(300) as i16 - 40)
                };
                words.push(size);
            }
            if words[0] >> 29 == 5 {
                let (width, height) = (words[2] & 0xFFFF, words[2] >> 16);
                words.extend((0..(width * height).div_ceil(2)).map(|_| random.next()));
            }
            let places: Vec<_> = words
                .iter()
                .map(|word| {
                    let has_place = random.below(4) > 0;
                    has_place.then(|| Place {
                        x: f32::from(*word as i16) + random.below(100) as f32 / 100.0,
                        y: f32::from((*word >> 16) as i16) + random.below(100) as f32 / 100.0,
                        depth: 1.0 + random.below(1000) as f32,
                    })
                })
                .collect();
            for video in &mut videos {
                for (word, place) in words.iter().zip(&places) {
                    video.write(*word, *place, 0);
                }
            }
            assert_eq!(videos[0].ready_at(), videos[1].ready_at());
        }
        for (x, y) in (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y))) {
            assert_eq!(videos[0].pixel(x, y), videos[1].pixel(x, y), "{x} {y}");
        }
        for video in &mut videos {
            video.control(0x0300_0000, 0);
            video.capture();
        }
        assert_eq!(videos[0].frame(), videos[1].frame());
    }
}

#[test]
fn pictures_keep_their_dots() {
    let mut video = video(2);
    // 4×2 の絵。0は透明。
    send(&mut video, &[0xA000_0000, vertex(64, 0), vertex(4, 2)]);
    let colors = [0x001F, 0x8000, 0x03E0, 0, 0x7C00, 0x7FFF, 0, 0x1234];
    for pair in colors.chunks(2) {
        send(&mut video, &[pair[0] | pair[1] << 16]);
    }
    let page = 1 | 2 << 7;
    send(&mut video, &[0xE100_0000 | page]);
    // 四角形、塗りつぶし、線、写したもの。
    send(&mut video, &[0x6500_0000, vertex(3, 5), 0, vertex(4, 2)]);
    send(&mut video, &[0x02F8_0010, vertex(16, 3), vertex(16, 4)]);
    send(&mut video, &[0x40F8_F8F8, vertex(2, 9), vertex(12, 14)]);
    send(
        &mut video,
        &[0x8000_0000, vertex(3, 5), vertex(20, 20), vertex(4, 2)],
    );
    assert_same(&video);
    // 三角形を2つつないで描く、まっすぐな四角。左右に返したものもある。
    for (left, right) in [(0, 4), (3, 0)] {
        let y = 24 + 4 * left;
        let packet = [
            0x2D00_0000,
            vertex(8, y),
            left as u32,
            vertex(12, y),
            page << 16 | right as u32,
            vertex(8, y + 2),
            2 << 8 | left as u32,
            vertex(12, y + 2),
            2 << 8 | right as u32,
        ];
        send(&mut video, &packet);
        assert_ne!(video.pixel(10, y as u32), 0);
    }
    assert_same(&video);
}

#[test]
fn slanted_edges_are_drawn_finely() {
    let mut video = video(2);
    let corners = [vertex(1, 1), vertex(4, 1), vertex(1, 4)];
    send(
        &mut video,
        &[0x20FF_FFFF, corners[0], corners[1], corners[2]],
    );
    assert_eq!(
        picture(&video, 9, 9),
        [
            ".........",
            ".........",
            "..######.",
            "..#####..",
            "..####...",
            "..###....",
            "..##.....",
            "..#......",
            ".........",
        ]
    );
}

#[test]
fn fractions_of_the_corners_are_used() {
    let mut video = video(4);
    // 透ける面は、縁を広げない。
    let corners = [
        (1, 1, [1.5, 1.25, 1.0]),
        (3, 1, [3.0, 1.25, 1.0]),
        (1, 2, [1.5, 2.0, 1.0]),
        (3, 2, [3.0, 2.0, 1.0]),
    ];
    send(&mut video, &[0xE100_0020]);
    draw(&mut video, 0x2AFF_FFFF, &corners);
    let rows = picture(&video, 14, 10);
    for (y, row) in rows.iter().enumerate() {
        let is_inside = (5..8).contains(&y);
        let expected = if is_inside {
            "......######.."
        } else {
            ".............."
        };
        assert_eq!(row, expected, "{y}");
    }
    // 描く位置をずらす設定も、効く。
    send(&mut video, &[0xE500_0000 | 8]);
    draw(&mut video, 0x2AFF_FFFF, &corners);
    assert_ne!(dot(&video, 32 + 6, 5), 0);
    assert_eq!(dot(&video, 32 + 5, 5), 0);
}

#[test]
fn narrow_gaps_between_shapes_are_filled() {
    // 下の辺を2つに分けた点が、少しだけ上にずれている。
    let top = [
        (0, 0, [0.0, 0.0, 1.0]),
        (16, 0, [16.0, 0.0, 1.0]),
        (0, 4, [0.0, 4.0, 1.0]),
        (16, 4, [16.0, 4.0, 1.0]),
    ];
    let bottom = [
        (0, 4, [0.0, 4.0, 1.0]),
        (8, 4, [8.0, 4.4, 1.0]),
        (0, 8, [0.0, 8.0, 1.0]),
        (8, 8, [8.0, 8.0, 1.0]),
    ];
    let mut video = video(4);
    draw(&mut video, 0x28FF_0000, &top);
    draw(&mut video, 0x2800_00FF, &bottom);
    let column =
        |video: &Video, x: usize| -> Vec<u32> { (0..33).map(|y| dot(video, x, y)).collect() };
    let colors = column(&video, 30);
    assert!(colors[..32].iter().all(|color| *color != 0), "{colors:x?}");
    // 広げるのは、1ドットだけ。描ける範囲の外には出ない。
    assert_ne!(dot(&video, 4, 32), 0);
    assert_eq!(dot(&video, 4, 33), 0);
    assert_ne!(dot(&video, 32, 24), 0);
    assert_eq!(dot(&video, 33, 24), 0);
    let mut video = self::video(4);
    send(&mut video, &[0xE400_0000 | 3 | 3 << 10]);
    draw(&mut video, 0x28FF_0000, &top);
    assert_ne!(dot(&video, 15, 15), 0);
    assert_eq!((dot(&video, 16, 15), dot(&video, 15, 16)), (0, 0));
}

#[test]
fn textures_follow_the_depth() {
    let mut video = video(2);
    // 横に並ぶ色が、0から順に増える絵。
    send(&mut video, &[0xA000_0000, vertex(64, 0), vertex(32, 1)]);
    for pair in 0..16 {
        send(
            &mut video,
            &[0x8000_8000 | (2 * pair) | (2 * pair + 1) << 16],
        );
    }
    let mut draw = |depths: [f32; 2]| {
        send(&mut video, &[0x0200_0000, 0, vertex(32, 4)]);
        let page = 1 | 2 << 7;
        let corners = [(0, 0), (32, 0), (0, 2), (32, 2)];
        video.write(0x2D00_0000, None, NOW);
        for (index, (x, y)) in corners.into_iter().enumerate() {
            let place = Place {
                x: f32::from(x),
                y: f32::from(y),
                depth: depths[index % 2],
            };
            video.write(vertex(x, y), Some(place), NOW);
            video.write(page << 16 | [0, 31][index % 2], None, NOW);
        }
        // 真ん中の、赤の値。
        (dot(&video, 32, 1) & 0xFF) >> 3
    };
    assert_eq!(draw([5.0, 5.0]), 15);
    // 右が3倍遠いと、画面の真ん中は、絵の4分の1のところになる。
    assert_eq!(draw([1.0, 3.0]), 7);
}

#[test]
fn drawn_pictures_are_pasted_finely() {
    let mut video = video(2);
    let corners = [vertex(64, 0), vertex(72, 0), vertex(64, 8)];
    send(
        &mut video,
        &[0x20FF_FFFF, corners[0], corners[1], corners[2]],
    );
    // 描いた三角形を、絵として貼る。
    send(&mut video, &[0xE100_0000 | 1 | 2 << 7]);
    send(&mut video, &[0x6500_0000, 0, 0, vertex(8, 8)]);
    for (x, y) in (0..16).flat_map(|y| (0..16).map(move |x| (x, y))) {
        assert_eq!(dot(&video, x, y), dot(&video, 128 + x, y), "{x} {y}");
    }
    assert_ne!(dot(&video, 14, 1), dot(&video, 15, 1));
}

#[test]
fn colors_are_smooth_and_blended() {
    let mut video = video(2);
    // 元の色では同じになる、わずかな明るさの違い。
    send(
        &mut video,
        &[0x3000_0080, 0, 0x87, vertex(16, 0), 0x80, vertex(0, 16)],
    );
    let reds: Vec<_> = (0..24).map(|x| dot(&video, x, 0) & 0xFF).collect();
    assert!(
        reds.is_sorted() && reds[0] == 0x80 && reds[23] > 0x83,
        "{reds:x?}"
    );
    let back = 0x0040_80C0;
    for (mode, expected) in [
        (0, 0x0050_70A0),
        (1, 0x00A0_E0FF),
        (2, 0x0000_2040),
        (3, 0x0058_98E0),
    ] {
        assert_eq!(blend(mode, back, 0x0060_6080), expected, "{mode}");
    }
}

#[test]
fn the_mask_protects_fine_dots() {
    let mut video = video(2);
    let square = |x: i16| [vertex(x, 0), vertex(2, 2)];
    // 印をつけて塗ったところは、印を調べる設定では、変わらない。
    send(&mut video, &[0xE600_0001, 0x60FF_0000]);
    send(&mut video, &square(0));
    send(
        &mut video,
        &[
            0xE600_0002,
            0x60_00FF,
            vertex(0, 0),
            vertex(4, 0),
            vertex(0, 4),
        ],
    );
    send(
        &mut video,
        &[0x2000_00FF, vertex(0, 0), vertex(4, 0), vertex(0, 4)],
    );
    assert_eq!(dot(&video, 0, 0) & 0x00FF_FFFF, 0x00FF_0000);
    assert_eq!(dot(&video, 4, 0) & 0x00FF_FFFF, 0x0000_00FF);
}

#[test]
fn frames_are_fine_but_not_too_large() {
    let mut video = video(4);
    send(&mut video, &[0x0200_00F8, 0, vertex(1008, 500)]);
    video.control(0x0300_0000, 0);
    for (mode, size) in [
        (0, (1024, 960)),
        (1, (1280, 960)),
        (1 << 6, (1472, 960)),
        (2, (1024, 960)),
        (3, (1280, 960)),
        (1 << 2 | 1 << 5 | 3, (1280, 960)),
    ] {
        video.control(0x0800_0000 | mode, 0);
        video.control(0x0600_0000 | 600 | 3160 << 12, 0);
        video.capture();
        let (width, height, pixels) = video.fine_frame();
        assert_eq!((width, height), size, "{mode:x}");
        assert_eq!(pixels.len(), 4 * width * height);
        let middle = 4 * (width * height / 2 + width / 2);
        assert_eq!(pixels[middle..middle + 4], [0xFF, 0, 0, 0xFF], "{mode:x}");
    }
}

#[test]
fn neighbors_are_averaged_when_there_are_many_dots() {
    let mut video = video(4);
    // 1ドットおきの縦じまを、横に半分にまとめる。
    let fine = video.fine.as_mut().unwrap();
    for (index, dot) in fine.dots.iter_mut().enumerate() {
        *dot = if index % 2 == 0 { 0x0000_00FF } else { 0 };
    }
    fine.show(&View {
        size: (640, 240),
        columns: 0..640,
        rows: 8..240,
        origin: (0, 0),
    });
    let (width, height, pixels) = fine.frame().unwrap();
    assert_eq!((width, height), (1280, 960));
    assert_eq!(pixels[..4], [0, 0, 0, 0xFF]);
    assert_eq!(pixels[4 * width * 32..][..4], [0x7F, 0, 0, 0xFF]);
}

#[test]
fn movies_are_shown_as_they_are() {
    let mut video = video(2);
    video.control(0x0300_0000, 0);
    video.control(0x0800_0001, 0);
    video.capture();
    assert_eq!(video.fine_frame().0, 640);
    // 24ビットの色。
    video.control(0x0800_0011, 0);
    video.capture();
    assert_eq!(video.fine_frame(), video.frame());
    video.control(0x0800_0001, 0);
    video.control(0x0300_0001, 0);
    video.capture();
    assert_eq!(video.fine_frame(), video.frame());
}

#[test]
fn drawing_finely_can_start_and_stop_at_any_time() {
    let mut video = video(1);
    send(&mut video, &[0x60FF_FFFF, vertex(1, 1), vertex(3, 2)]);
    video.control(0x0300_0000, 0);
    video.capture();
    assert_eq!(video.fine_frame(), video.frame());
    video.set_scale(2);
    assert_same(&video);
    // まだ映していない。
    assert_eq!(video.fine_frame(), video.frame());
    video.capture();
    assert_eq!(video.fine_frame().0, 2 * video.frame().0);
    video.set_scale(1);
    assert_eq!(video.fine_frame(), video.frame());
}

#[test]
fn shapes_outside_of_the_area_are_not_drawn() {
    // 上下や左右が逆の範囲と、メモリより下の範囲。
    for (top_left, bottom_right) in [
        (100 << 10, 1023 | 50 << 10),
        (600 << 10, 1023 | 1000 << 10),
        (200, 100 | 511 << 10),
    ] {
        let mut video = video(2);
        send(
            &mut video,
            &[0xE300_0000 | top_left, 0xE400_0000 | bottom_right],
        );
        let corners = [
            (0, 0, [0.0, 0.0, 1.0]),
            (300, 0, [300.0, 0.0, 1.0]),
            (0, 300, [0.0, 300.0, 1.0]),
        ];
        draw(&mut video, 0x20FF_FFFF, &corners);
        assert!(video.fine.unwrap().dots.iter().all(|dot| *dot == 0));
    }
    // メモリの右下の角より、さらに右。
    let mut video = video(2);
    send(&mut video, &[0xE500_0000 | 1000]);
    let corners = [
        (500, 500, [500.0, 500.0, 1.0]),
        (600, 500, [600.0, 500.0, 1.0]),
        (500, 520, [500.0, 520.0, 1.0]),
    ];
    draw(&mut video, 0x20FF_FFFF, &corners);
    assert!(video.fine.unwrap().dots.iter().all(|dot| *dot == 0));
}

#[test]
fn overlapping_copies_match_the_original() {
    for (from, to) in [(0, 1), (1, 0), (0, 20)] {
        let mut video = video(2);
        send(&mut video, &[0xA000_0000, vertex(0, 0), vertex(32, 1)]);
        for pair in 0..16 {
            send(&mut video, &[(2 * pair + 1) | (2 * pair + 2) << 16]);
        }
        send(
            &mut video,
            &[0x8000_0000, vertex(from, 0), vertex(to, 0), vertex(30, 1)],
        );
        assert_same(&video);
    }
}

#[test]
fn both_pictures_use_the_same_palette() {
    let mut video = video(2);
    let set_color = |video: &mut Video, color| {
        send(video, &[0xA000_0000, vertex(0, 256), vertex(1, 1), color]);
    };
    // 1ドットが4ビットの絵。どのドットも、色の表の0番。
    let palette = 256 << 6 << 16;
    let triangle = |video: &mut Video, width: i16| {
        let words = [
            0x2500_0000,
            vertex(0, 0),
            palette,
            vertex(width, 0),
            1 << 16,
            vertex(0, 8),
            0,
        ];
        send(video, &words);
    };
    set_color(&mut video, 0x001F);
    // 面積の無い図形では、色の表は読まれない。
    triangle(&mut video, 0);
    set_color(&mut video, 0x03E0);
    triangle(&mut video, 8);
    assert_eq!(video.pixel(1, 1), 0x03E0);
    assert_eq!(dot(&video, 2, 2), widen(0x03E0));
    // 表が読み直されないうちに始めても、同じ色になる。
    set_color(&mut video, 0x7C00);
    video.set_scale(1);
    video.set_scale(2);
    triangle(&mut video, 8);
    assert_eq!(video.pixel(1, 1), 0x03E0);
    assert_eq!(dot(&video, 2, 2), widen(0x03E0));
}

#[test]
fn drawing_finely_can_start_in_the_middle_of_a_command() {
    let mut video = video(1);
    let place = |x: f32, y: f32| Some(Place { x, y, depth: 1.0 });
    video.write(0x20FF_FFFF, None, NOW);
    video.write(vertex(0, 0), place(0.0, 0.0), NOW);
    video.set_scale(2);
    video.write(vertex(8, 0), place(8.0, 0.0), NOW);
    video.write(vertex(0, 8), place(0.0, 8.0), NOW);
    let rows = picture(&video, 16, 1);
    assert_eq!(rows[0], "################");
}

#[test]
fn transparent_borders_are_not_spread() {
    let mut video = video(2);
    // 左の端だけが透明な絵を、赤い背景の右の、緑の背景に貼る。
    send(
        &mut video,
        &[0xA000_0000, vertex(64, 0), vertex(2, 1), 0x7C00_0000],
    );
    send(&mut video, &[0x6000_00FF, vertex(0, 0), vertex(8, 8)]);
    send(&mut video, &[0x6000_FF00, vertex(8, 0), vertex(8, 8)]);
    video.write(0x2D00_0000, None, NOW);
    for (index, (x, y)) in [(8, 2), (12, 2), (8, 4), (12, 4)].into_iter().enumerate() {
        let place = Place {
            x: f32::from(x),
            y: f32::from(y),
            depth: 1.0,
        };
        video.write(vertex(x, y), Some(place), NOW);
        let page = 1 | 2 << 7;
        video.write(page << 16 | [0, 2][index % 2], None, NOW);
    }
    assert_eq!(dot(&video, 15, 6) & 0x00FF_FFFF, 0x0000_00FF);
    assert_eq!(dot(&video, 17, 3) & 0x00FF_FFFF, 0x0000_FF00);
    assert_eq!(dot(&video, 22, 6) & 0x00FF_FFFF, 0x00FF_0000);
}

#[test]
fn a_single_far_place_does_not_bend_the_shape() {
    let corners = |x: f32| {
        [
            (2, 2, [x, x, 1.0]),
            (12, 2, [0.0; 3]),
            (2, 12, [0.0; 3]),
            (12, 12, [0.0; 3]),
        ]
    };
    for (x, first) in [(3.0, 6), (6.0, 4)] {
        let mut video = video(2);
        video.write(0x2AFF_FFFF, None, NOW);
        for (index, (left, top, [x, y, depth])) in corners(x).into_iter().enumerate() {
            let place = (index == 0).then_some(Place { x, y, depth });
            video.write(vertex(left, top), place, NOW);
        }
        // 近い位置だけを使う。遠ければ、ゲームの値のまま。
        let start = (0..24).find(|at| dot(&video, *at, *at) != 0);
        assert_eq!(start, Some(first), "{x}");
    }
}
