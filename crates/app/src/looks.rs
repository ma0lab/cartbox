//! カセットの見た目。棚に出す名前と色を、ゲームごとに決める。

use eframe::egui::Color32;
use serde::{Deserialize, Serialize};

use crate::records::Records;

/// カセットの色。
#[derive(Debug)]
pub struct Shell {
    /// 設定のファイルに書く名前。
    pub name: &'static str,
    /// 本体の色。
    pub body: Color32,
    /// ラベルの絵が無いときの、地の色。
    pub paper: Color32,
    /// ラベルの文字の、縁の色。
    pub ink: Color32,
    /// ラメが入っているか。
    pub has_glitter: bool,
}

pub const COLORS: [Shell; 10] = [
    shell("gray", 0xBC_B6_B8, 0x8E_93_A6, 0x2E_30_3C),
    shell("black", 0x52_53_56, 0x6C_74_86, 0x1E_21_2A),
    shell("red", 0xC2_36_2E, 0xE0_6A_4E, 0x5E_12_0E),
    shell("blue", 0x2F_55_B0, 0x4F_86_DA, 0x12_26_58),
    shell("green", 0x2F_8A_54, 0x55_B0_74, 0x0E_3E_22),
    glitter("gold", 0xC6_9C_3A, 0xDD_B2_4C, 0x5A_3C_06),
    glitter("silver", 0xA9_AF_B8, 0x86_9A_B4, 0x26_34_46),
    shell("purple", 0x72_56_A8, 0x9A_7C_D0, 0x30_1C_58),
    shell("pink", 0xDA_7C_A2, 0xEC_9C_BE, 0x6A_1E_40),
    shell("teal", 0x2C_8E_94, 0x54_B4_B6, 0x0C_40_46),
];

const fn shell(name: &'static str, body: u32, paper: u32, ink: u32) -> Shell {
    const fn color(value: u32) -> Color32 {
        Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
    }
    Shell {
        name,
        body: color(body),
        paper: color(paper),
        ink: color(ink),
        has_glitter: false,
    }
}

const fn glitter(name: &'static str, body: u32, paper: u32, ink: u32) -> Shell {
    Shell {
        has_glitter: true,
        ..shell(name, body, paper, ink)
    }
}

/// `name` の色の番号。
pub fn find_color(name: &str) -> Option<usize> {
    COLORS.iter().position(|shell| shell.name == name)
}

/// 1つのカセットの見た目。決めていないものは `None`。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// [`COLORS`] の名前。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl Look {
    /// 選んだ色の番号。決めていなければ、機種の標準の色 `standard` にする。
    pub fn color(&self, standard: &str) -> usize {
        let chosen = self.color.as_deref().and_then(find_color);
        chosen.or_else(|| find_color(standard)).unwrap_or(0)
    }
}

/// すべてのカセットの見た目。
pub type Looks = Records<Look>;

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_test_support::TestFolder;
    use std::fs;
    use std::path::Path;

    #[test]
    fn looks_are_remembered_for_each_game() {
        let folder = TestFolder::new();
        let path = folder.path().join("data/cartridges.json");
        let game = Path::new("/ゲーム/a.gb");
        let look = Look {
            name: Some("ポケモン 金".to_owned()),
            color: Some("gold".to_owned()),
        };
        let mut looks = Looks::load(path.clone());
        assert_eq!(looks.get("gb", game), Look::default());
        looks
            .update("gb", game, |saved| saved.clone_from(&look))
            .unwrap();

        let mut looks = Looks::load(path.clone());
        assert_eq!(looks.get("gb", game), look);
        assert_eq!(looks.get("gb", Path::new("/別/a.gb")), Look::default());
        looks
            .update("gb", game, |look| *look = Look::default())
            .unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "{}");
    }

    #[test]
    fn broken_files_are_kept_aside() {
        let folder = TestFolder::new();
        let path = folder.path().join("cartridges.json");
        fs::write(&path, "{").unwrap();
        let mut looks = Looks::load(path.clone());
        looks
            .update("gb", Path::new("a.gb"), |look| {
                look.name = Some("a".to_owned());
            })
            .unwrap();
        let aside = folder.path().join("cartridges.json.bak");
        assert_eq!(fs::read_to_string(aside).unwrap(), "{");
        assert_ne!(fs::read_to_string(path).unwrap(), "{");
    }

    #[test]
    fn colors_come_from_the_choice_or_the_system() {
        let look = |color: &str| Look {
            name: None,
            color: Some(color.to_owned()),
        };
        assert_eq!(COLORS[look("red").color("black")].name, "red");
        assert_eq!(COLORS[look("虹色").color("black")].name, "black");
        assert_eq!(COLORS[Look::default().color("black")].name, "black");
    }

    #[test]
    fn every_system_has_a_known_color() {
        for system in crate::systems::all() {
            let name = system.cartridge_color;
            assert!(COLORS.iter().any(|shell| shell.name == name), "{name}");
        }
    }
}
