//! 互換BIOS。中身は `start.s` と C のファイルにあり、`tools/build-ps1-bios.sh` で組み立てる。

pub const BIOS_SIZE: usize = 512 << 10;

/// 起動の部分と、RAM に写して使う部分。
const CODE: &[u8] = include_bytes!("bios.bin");

/// 文字の絵。東雲フォント（パブリックドメイン）から、`tools/build-ps1-font.py` で作った。
const FONT: &[u8] = include_bytes!("font.bin");
const FONT_START: usize = 0x6_6000;

/// 本体の BIOS と同じ大きさと並びにしたもの。
pub fn image() -> Vec<u8> {
    let mut image = CODE.to_vec();
    image.resize(FONT_START, 0);
    image.extend(FONT);
    image.resize(BIOS_SIZE, 0);
    image
}
