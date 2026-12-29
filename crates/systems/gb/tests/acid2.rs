//! dmg-acid2 と cgb-acid2。描いた画面を、正解の画像と1ドットずつ比べる。

use std::fs;

use cartbox_core_api::{Core, Input};
use cartbox_gb::Machine;
use cartbox_test_support::{read_png, testdata};

#[test]
fn dmg_matches_the_reference_image() {
    compare("dmg-acid2/dmg-acid2.gb", "dmg-acid2/reference-dmg.png");
}

#[test]
fn cgb_matches_the_reference_image() {
    compare("cgb-acid2/cgb-acid2.gbc", "cgb-acid2/reference.png");
}

fn compare(rom: &str, image: &str) {
    let rom = fs::read(testdata("gb", rom)).unwrap();
    let mut machine = Machine::new(rom).unwrap();
    for _ in 0..60 {
        machine.run_frame(&Input::default());
    }
    let frame = machine.frame();
    let actual: Vec<_> = frame
        .pixels
        .chunks_exact(4)
        .map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .collect();

    let (width, height, expected) = read_png(&testdata("gb", image));
    assert_eq!((frame.width, frame.height), (width, height));
    let wrong: Vec<_> = (0..actual.len())
        .filter(|index| actual[*index] != expected[*index])
        .map(|index| (index % width, index / width, actual[index], expected[index]))
        .collect();
    assert!(
        wrong.is_empty(),
        "{} ドットが違う。最初の10個（x, y, 実際, 正解）: {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(10)]
    );
}
