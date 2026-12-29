use std::sync::Arc;

use eframe::egui::{Context, FontData, FontDefinitions, FontFamily, FontTweak};

/// 日本語を表示できる、OS に入っているフォント。
/// 数は、文字を行のまん中に置くために下げる量（文字の大きさとの比）。
const CANDIDATES: &[(&str, f32)] = &[
    ("/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc", 0.22),
    ("C:\\Windows\\Fonts\\YuGothM.ttc", 0.0),
];

/// 標準のフォントには日本語が無いため、OS のフォントを使う。
/// 英数字と高さがずれないよう、標準のフォントより先に置く。
pub fn install(context: &Context) {
    let font = CANDIDATES
        .iter()
        .find_map(|(path, offset)| Some((std::fs::read(path).ok()?, *offset)));
    let Some((data, y_offset_factor)) = font else {
        return;
    };
    let data = FontData::from_owned(data).tweak(FontTweak {
        y_offset_factor,
        ..Default::default()
    });
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("japanese".into(), Arc::new(data));
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, "japanese".into());
    }
    context.set_fonts(fonts);
}
