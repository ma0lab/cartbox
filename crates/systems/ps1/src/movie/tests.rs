use super::*;

const DECODE: u32 = 1 << 29;
const GRAY8: u32 = 1 << 27;
const COLOR24: u32 = 2 << 27;
const COLOR15: u32 = 3 << 27;
const SIGNED: u32 = 1 << 26;
/// 明るさだけの、何も無いブロック。
const EMPTY_BLOCK: u32 = 0xFE00_0400;
const PADDING: u32 = 0xFE00_FE00;

fn movie() -> Movie {
    let mut movie = Movie::default();
    movie.control(CONTROL_INPUT_DMA | CONTROL_OUTPUT_DMA);
    movie
}

/// ほどき終わるまで待つ。
fn wait(movie: &mut Movie, now: &mut u64) {
    while let Some(time) = movie.next_time(*now) {
        *now = time;
        movie.advance(time);
    }
}

#[test]
fn reset_forgets_the_command() {
    let mut movie = movie();
    movie.write(DECODE | COLOR15 | 64, 0);
    (0..32).for_each(|_| movie.write(EMPTY_BLOCK, 0));
    assert_ne!(movie.next_time(0), None);
    movie.control(CONTROL_RESET);
    assert_eq!(movie.status(), 0x8004_0000);
    assert_eq!(movie.next_time(0), None);
}

#[test]
fn unknown_commands_only_change_the_status() {
    let mut movie = movie();
    movie.write(0xFE00_1234, 0);
    assert_eq!(movie.status(), 0x8784_1234);
}

#[test]
fn blocks_take_time() {
    let (mut movie, mut now) = (movie(), 100);
    movie.write(DECODE | GRAY8 | 32, now);
    (0..31).for_each(|_| movie.write(EMPTY_BLOCK, now));
    assert_eq!(movie.next_time(now), None);
    movie.write(EMPTY_BLOCK, now);
    assert_eq!(movie.next_time(now), Some(now + BLOCK_CYCLES));
    assert!(!movie.offers_dma(16, now));
    now += BLOCK_CYCLES;
    movie.advance(now);
    assert!(movie.offers_dma(16, now));
    assert!(!movie.offers_dma(32, now));
    wait(&mut movie, &mut now);
    assert!(movie.offers_dma(32, now));
    // 32個のブロックが、途中で止まらずに、全部出てくる。
    let mut words = 0;
    while movie.status() & STATUS_EMPTY == 0 {
        assert_eq!(movie.read(now).value, 0x8080_8080);
        words += 1;
        wait(&mut movie, &mut now);
    }
    assert_eq!(words, 32 * 16);
    assert_eq!(movie.status() & STATUS_BUSY, 0);
}

#[test]
fn the_last_part_is_offered_even_if_it_is_short() {
    let (mut movie, mut now) = (movie(), 0);
    movie.write(DECODE | GRAY8 | 32, now);
    movie.write(EMPTY_BLOCK, now);
    (0..31).for_each(|_| movie.write(PADDING, now));
    assert!(!movie.offers_dma(32, now));
    wait(&mut movie, &mut now);
    assert!(movie.offers_dma(32, now));
    movie.control(0);
    assert!(!movie.offers_dma(32, now));
}

#[test]
fn the_next_command_waits_for_the_blocks() {
    let (mut movie, mut now) = (movie(), 0);
    movie.write(DECODE | GRAY8 | 32, now);
    (0..32).for_each(|_| movie.write(EMPTY_BLOCK, now));
    movie.write(DECODE | COLOR15 | 8, now);
    assert!(!movie.accepts_dma());
    wait(&mut movie, &mut now);
    let mut words = 0;
    while !movie.accepts_dma() {
        movie.read(now);
        words += 1;
        wait(&mut movie, &mut now);
    }
    while movie.status() & STATUS_EMPTY == 0 {
        movie.read(now);
        words += 1;
    }
    assert_eq!(words, 32 * 16);
    assert_eq!(movie.status() & 0xFFFF, 7);
}

#[test]
fn values_after_the_next_command_wait_too() {
    let (mut movie, mut now) = (movie(), 0);
    for format in [GRAY8, GRAY8 | SIGNED] {
        movie.write(DECODE | format | 32, now);
        (0..32).for_each(|_| movie.write(EMPTY_BLOCK, now));
    }
    wait(&mut movie, &mut now);
    let mut words = Vec::new();
    while movie.status() & STATUS_EMPTY == 0 {
        words.push(movie.read(now).value);
        wait(&mut movie, &mut now);
    }
    let expected = [[0x8080_8080; 32 * 16], [0; 32 * 16]];
    assert_eq!(words, expected.as_flattened());
    assert_eq!(movie.status() & STATUS_BUSY, 0);
}

/// 先に `early` 語を CPU で読み、残りを `size` 語ずつ DMA で移して、出てきた語数を返す。
fn transfer(format: u32, size: u32, early: usize) -> usize {
    const INPUT: u32 = 96;

    let (mut movie, mut now) = (movie(), 0);
    movie.write(DECODE | format | INPUT, now);
    let mut words = 0;
    loop {
        if words < early && !movie.output.is_empty() {
            movie.read(now);
            words += 1;
        } else if movie.accepts_dma() {
            (0..32).for_each(|_| movie.write(EMPTY_BLOCK, now));
        } else if movie.offers_dma(size, now) {
            for _ in 0..size {
                // 足りなくてよいのは、最後のまとまりだけ。
                if movie.output.is_empty() {
                    assert!(movie.is_finished(), "{size} {early} {words}");
                    break;
                }
                movie.read(now);
                words += 1;
            }
        } else if let Some(time) = movie.next_time(now) {
            now = time;
            movie.advance(now);
        } else {
            return words;
        }
    }
}

#[test]
fn transfers_of_any_size_reach_the_end() {
    // 6つ組が16個で、明るさのブロックは64個。
    for (format, total) in [(COLOR24, 64 * 48), (COLOR15, 64 * 32)] {
        let sizes = (1..=32).map(|size| (size, 0));
        for (size, early) in sizes.chain((1..=16).map(|early| (32, early))) {
            assert_eq!(transfer(format, size, early), total, "{size} {early}");
        }
    }
}
