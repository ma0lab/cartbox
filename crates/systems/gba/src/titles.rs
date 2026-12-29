//! カセットの中に書かれている番号から、ゲームのタイトルを引く。

use cartbox_core_api::find_title;

static TITLES: &str = include_str!("titles.tsv");

/// `header` は、カセットの始めの部分。
pub fn find(header: &[u8]) -> Option<&'static str> {
    let code = header.get(0xAC..0xB0)?;
    find_title(TITLES, std::str::from_utf8(code).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_core_api::HEADER_SIZE;
    use cartbox_test_support::check_titles;

    fn header(code: &[u8; 4]) -> Vec<u8> {
        let mut header = vec![0; HEADER_SIZE];
        header[0xAC..0xB0].copy_from_slice(code);
        header
    }

    #[test]
    fn titles_are_found_by_the_code_in_the_cartridge() {
        for (code, expected) in [
            (b"AXVJ", Some("ポケットモンスター ルビー")),
            (b"BPRJ", Some("ポケットモンスター ファイアレッド")),
            (b"ZZZZ", None),
            (b"\0\0\0\0", None),
            (b"\xFFXVJ", None),
        ] {
            assert_eq!(find(&header(code)), expected, "{code:?}");
        }
        assert_eq!(find(&header(b"AXVJ")[..0xAF]), None);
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
