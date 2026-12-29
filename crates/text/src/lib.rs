//! 画面とログに出す文。英語は `en.json`、日本語は `ja.json` に、同じキーで書く。
//!
//! 文は [`text!`] で取り出す。言語は、アプリ全体で1つ。

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    #[serde(rename = "en")]
    English,
    #[serde(rename = "ja")]
    Japanese,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::English, Self::Japanese];

    /// その言語での、自分の名前。
    pub fn name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Japanese => "日本語",
        }
    }

    /// 使いたい順に並んだ言語のコード（例: `ja-JP`）のうち、最初に見つかった、対応している言語。無ければ英語。
    pub fn first_of<'a>(codes: impl IntoIterator<Item = &'a str>) -> Self {
        let mut found = codes.into_iter().filter_map(|code| {
            match code
                .split(['-', '_', '.'])
                .next()?
                .to_ascii_lowercase()
                .as_str()
            {
                "en" => Some(Self::English),
                "ja" => Some(Self::Japanese),
                _ => None,
            }
        });
        found.next().unwrap_or_default()
    }

    fn texts(self) -> &'static HashMap<String, String> {
        static TEXTS: [OnceLock<HashMap<String, String>>; 2] = [const { OnceLock::new() }; 2];
        TEXTS[self as usize].get_or_init(|| {
            let json = match self {
                Self::English => include_str!("en.json"),
                Self::Japanese => include_str!("ja.json"),
            };
            serde_json::from_str(json).expect("文のファイルは、テストで確かめてある")
        })
    }

    /// `key` の文。無ければ、`key` をそのまま返す。
    pub fn text(self, key: &'static str) -> &'static str {
        self.texts().get(key).map_or(key, String::as_str)
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Language::English as u8);

/// いまの言語。
pub fn language() -> Language {
    if CURRENT.load(Ordering::Relaxed) == Language::Japanese as u8 {
        Language::Japanese
    } else {
        Language::English
    }
}

pub fn set_language(language: Language) {
    CURRENT.store(language as u8, Ordering::Relaxed);
}

/// いまの言語の、`key` の文。
pub fn get(key: &'static str) -> &'static str {
    language().text(key)
}

/// 文の中の `{名前}` を、`values` の値に替える。替えた値の中は、もう見ない。
pub fn fill(text: &str, values: &[(&str, &dyn std::fmt::Display)]) -> String {
    let mut filled = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        filled.push_str(before);
        let found = after.split_once('}').and_then(|(name, after)| {
            let value = values.iter().find(|(other, _)| *other == name);
            value.map(|(_, value)| (value, after))
        });
        rest = match found {
            Some((value, after)) => {
                filled.push_str(&value.to_string());
                after
            }
            None => {
                filled.push('{');
                after
            }
        };
    }
    filled.push_str(rest);
    filled
}

/// いまの言語の文。`text!("キー")` は `&'static str`、`text!("キー", 名前 = 値)` は `String` になる。
#[macro_export]
macro_rules! text {
    ($key:literal) => {
        $crate::get($key)
    };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::fill($crate::get($key), &[$((stringify!($name), &$value)),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::Path;

    /// 文の中の `{名前}`。
    fn names(text: &str) -> BTreeSet<&str> {
        let parts = text.split('{').skip(1);
        parts
            .filter_map(|part| Some(part.split_once('}')?.0))
            .collect()
    }

    #[test]
    fn both_languages_have_the_same_texts() {
        let [english, japanese] = Language::ALL.map(Language::texts);
        let keys = |texts: &'static HashMap<String, String>| texts.keys().collect::<BTreeSet<_>>();
        assert_eq!(keys(english), keys(japanese));
        for (key, text) in english {
            assert!(!text.is_empty() && !japanese[key].is_empty(), "{key}");
            assert_eq!(names(text), names(&japanese[key]), "{key}");
        }
    }

    /// 英語の文に、日本語が残っていない。
    #[test]
    fn english_is_written_in_english() {
        for (key, text) in Language::English.texts() {
            // かな・漢字と、全角の記号。
            let is_japanese =
                |letter| matches!(letter, '\u{3000}'..='\u{9FFF}' | '\u{FF00}'..='\u{FFEF}');
            assert!(!text.contains(is_japanese), "{key}: {text}");
        }
    }

    #[test]
    fn texts_change_with_the_language() {
        assert_eq!(language(), Language::English);
        assert_eq!(text!("menu.resume"), "Resume");
        set_language(Language::Japanese);
        assert_eq!(text!("menu.resume"), "つづける");
        assert_eq!(text!("disc.number", number = 2), "2枚目");
        set_language(Language::English);
        assert_eq!(text!("disc.number", number = 2), "Disc 2");
        assert_eq!(get("無いキー"), "無いキー");
    }

    #[test]
    fn the_first_supported_language_is_chosen() {
        for (codes, expected) in [
            (&["ja-JP", "en-US"][..], Language::Japanese),
            (&["en-JP", "ja-JP"], Language::English),
            (&["fr-FR", "ja"], Language::Japanese),
            (&["ja_JP.UTF-8"], Language::Japanese),
            (&["fr-FR", "zh-Hans"], Language::English),
            // 違う言語の、似たコード。
            (&["jam", "jav"], Language::English),
            (&["C", ""], Language::English),
            (&[], Language::English),
        ] {
            assert_eq!(
                Language::first_of(codes.iter().copied()),
                expected,
                "{codes:?}"
            );
        }
    }

    #[test]
    fn values_are_put_in_as_they_are() {
        let fill = |text, a: &str, b: &str| super::fill(text, &[("a", &a), ("b", &b)]);
        assert_eq!(fill("{b}と{a}と{a}", "1", "2"), "2と1と1");
        assert_eq!(fill("{a}{b}", "{b}", "{a}"), "{b}{a}");
        assert_eq!(fill("{c} {a", "1", "2"), "{c} {a");
        assert_eq!(fill("", "1", "2"), "");
    }

    fn sources(folder: &Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(fs::read_to_string(path).unwrap());
            }
        }
    }

    /// 使っているキーがすべてあり、使っていないキーは無い。
    #[test]
    fn every_key_is_used_and_every_used_key_exists() {
        let mut found = Vec::new();
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        for entry in fs::read_dir(here.parent().unwrap()).unwrap() {
            let folder = entry.unwrap().path();
            if folder.is_dir() && folder != here {
                sources(&folder, &mut found);
            }
        }
        let texts = Language::English.texts();
        let mut unused: BTreeSet<_> = texts.keys().map(String::as_str).collect();
        for source in &found {
            for part in source.split("text!(").skip(1) {
                let key = part.trim_start().strip_prefix('"');
                if let Some((key, _)) = key.and_then(|key| key.split_once('"')) {
                    assert!(texts.contains_key(key), "{key}");
                }
            }
            unused.retain(|key| !source.contains(&format!("\"{key}\"")));
        }
        assert!(unused.is_empty(), "{unused:?}");
    }
}
