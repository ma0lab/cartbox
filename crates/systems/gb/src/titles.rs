//! カセットの中に書かれている番号から、ゲームのタイトルを引く。

use cartbox_core_api::find_title;

use crate::media::is_color;

static TITLES: &str = include_str!("titles.tsv");

/// `header` は、カセットの始めの部分。
pub fn find(header: &[u8]) -> Option<&'static str> {
    // 番号が入っているのは、GBカラーに対応しているカセットだけ。古いものは、同じ所まで題名が続く。
    let code = header.get(0x13F..0x143).filter(|_| is_color(header))?;
    find_title(TITLES, std::str::from_utf8(code).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_core_api::HEADER_SIZE;
    use cartbox_test_support::check_titles;

    fn header(code: &[u8; 4], color: u8) -> Vec<u8> {
        let mut header = vec![0; HEADER_SIZE];
        header[0x13F..0x143].copy_from_slice(code);
        header[0x143] = color;
        header
    }

    #[test]
    fn titles_are_found_by_the_code_in_the_cartridge() {
        let gold = Some("ポケットモンスター 金");
        for (code, color, expected) in [
            (b"AAUJ", 0x80, gold),
            (b"AAUJ", 0xC0, gold),
            (b"AAUJ", 0x00, None),
            (b"ZZZZ", 0x80, None),
            (b"# GB", 0x80, None),
            (b"\xFFAUJ", 0x80, None),
        ] {
            assert_eq!(find(&header(code, color)), expected, "{code:?} {color:02X}");
        }
        assert_eq!(find(&header(b"AAUJ", 0x80)[..0x143]), None);
        assert_eq!(find(&[]), None);
    }

    #[test]
    fn every_line_has_a_code_and_a_title() {
        let is_letter = |letter: u8| letter.is_ascii_uppercase() || letter.is_ascii_digit();
        check_titles(TITLES, |code| {
            code.len() == 4 && code.bytes().all(is_letter)
        });
    }
}
