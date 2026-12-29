//! 番号とタイトルの表の検査。

/// 番号とタイトルの表 `table` の、並び順と、1行ごとの形を確かめる。`is_key` は、番号の形が正しいか。
#[track_caller]
pub fn check_titles(table: &str, is_key: impl Fn(&str) -> bool) {
    let lines = table.lines().filter(|line| !line.starts_with('#'));
    let entries: Vec<_> = lines.map(|line| line.split_once('\t').unwrap()).collect();
    // 同じ番号が2つあっても、失敗する。
    assert!(!entries.is_empty() && entries.is_sorted_by(|(one, _), (next, _)| one < next));
    for (key, title) in entries {
        assert!(is_key(key), "{key}");
        assert!(!title.is_empty() && title.trim() == title, "{key}");
        assert!(!title.contains(char::is_control), "{key}");
    }
}
