//! 型番から、ゲームのタイトルを引く。

use cartbox_core_api::find_title;

static TITLES: &str = include_str!("titles.tsv");

/// 型番の、文字の部分の長さ。
const MAKER_LENGTH: usize = 4;

/// `name` が型番だけなら、そのタイトルを返す。
///
/// `SLPS-01951` のほかに、`SLPS_019.51` のような、ディスクの中のファイルの書き方も受け付ける。
pub fn find(name: &str) -> Option<&'static str> {
    let mut serial = name.replace(['-', '_', '.', ' '], "").to_ascii_uppercase();
    if !serial.is_char_boundary(MAKER_LENGTH) {
        return None;
    }
    serial.insert(MAKER_LENGTH, '-');
    find_title(TITLES, &serial)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_test_support::check_titles;

    #[test]
    fn titles_are_found_by_serial() {
        let title = Some("チョコボレーシング ～幻界へのロード～");
        for name in ["SLPS-01951", "slps01951", "SLPS_019.51", "SLPS 01951"] {
            assert_eq!(find(name), title, "{name}");
        }
        assert_eq!(find("SLPS-02205"), Some("チョロQワンダフォー!"));
    }

    #[test]
    fn later_discs_have_numbers() {
        assert_eq!(find("SLPS-01919"), Some("To Heart"));
        assert_eq!(find("SLPS-01920"), Some("To Heart（ディスク2）"));
        assert_eq!(find("SLPS-01231"), Some("parasite eve（ディスク2）"));
    }

    #[test]
    fn other_names_have_no_title() {
        for name in [
            "",
            "SLP",
            "SLPS",
            "SLPS-99999",
            "SLPS-01951 (1)",
            "チョコボ",
            "aあい",
            "# PS1",
        ] {
            assert_eq!(find(name), None, "{name}");
        }
    }

    #[test]
    fn every_line_has_a_serial_and_a_title() {
        check_titles(TITLES, |serial| {
            serial.split_once('-').is_some_and(|(maker, number)| {
                maker.len() == MAKER_LENGTH
                    && maker.bytes().all(|letter| letter.is_ascii_uppercase())
                    && number.len() == 5
                    && number.bytes().all(|digit| digit.is_ascii_digit())
            })
        });
        for (serial, title) in TITLES.lines().filter_map(|line| line.split_once('\t')) {
            let has_rest = title.contains('#') || title.ends_with(',') || title.ends_with(" -");
            assert!(!has_rest, "{serial}");
        }
    }

    #[test]
    fn discs_of_a_set_share_the_title() {
        let lines = TITLES.lines().filter_map(|line| line.split_once('\t'));
        let mut count = 0;
        for (serial, title) in lines {
            let Some((name, number)) = title
                .strip_suffix('）')
                .and_then(|title| title.split_once("（ディスク"))
            else {
                continue;
            };
            let (maker, own) = serial.split_once('-').unwrap();
            let (own, number): (u32, u32) = (own.parse().unwrap(), number.parse().unwrap());
            let first = format!("{maker}-{:05}", own + 1 - number);
            assert_eq!(find(&first), Some(name), "{serial}");
            count += 1;
        }
        assert!(count > 200);
    }
}
