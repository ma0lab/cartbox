//! いくつかの画面で共通の色。

use eframe::egui::Color32;

/// 部屋の壁の、上の端と下の端。
pub const WALL: [Color32; 2] = [
    Color32::from_rgb(0x1C, 0x1F, 0x29),
    Color32::from_rgb(0x0F, 0x11, 0x17),
];
/// 画面の下の、操作の案内などを置く所。
pub const FLOOR: Color32 = Color32::from_rgb(0x0A, 0x0B, 0x10);
/// 暗い色の上の文字。
pub const TEXT: Color32 = Color32::from_rgb(0xF2, 0xF3, 0xF7);
/// [`TEXT`] より控えめな文字。
pub const FAINT: Color32 = Color32::from_rgb(0x9A, 0xA0, 0xB0);
/// 選んでいるものの印。
pub const HIGHLIGHT: Color32 = Color32::WHITE;
/// 文字やボタンをのせる板。
pub const PANEL: Color32 = Color32::from_rgb(0x28, 0x2C, 0x39);
/// 気をつけてほしいことの印。
pub const AMBER: Color32 = Color32::from_rgb(0xF2, 0xB5, 0x3C);
/// 明るい色の上の文字。
pub const INK: Color32 = Color32::from_rgb(0x1A, 0x1C, 0x24);
