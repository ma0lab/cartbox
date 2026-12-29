//! OS で選んでいる言語。

use cartbox_text::Language;

/// OS で使いたい順に並べてある言語のうち、最初の、対応している言語。
pub fn language() -> Language {
    let codes = preferred();
    Language::first_of(codes.iter().map(String::as_str))
}

/// 使いたい順に並んだ、言語のコード。
#[cfg(target_os = "macos")]
fn preferred() -> Vec<String> {
    let codes = objc2_foundation::NSLocale::preferredLanguages();
    codes.iter().map(|code| code.to_string()).collect()
}

/// 使いたい順に並んだ、言語のコード。
#[cfg(not(target_os = "macos"))]
fn preferred() -> Vec<String> {
    // 前にあるものほど、優先される。`LANGUAGE` には、いくつも並ぶことがある。
    let names = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"];
    let values = names.iter().filter_map(|name| std::env::var(name).ok());
    values
        .flat_map(|value| value.split(':').map(str::to_owned).collect::<Vec<_>>())
        .collect()
}
