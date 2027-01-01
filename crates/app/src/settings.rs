//! 覚えておく設定。

use std::path::{Path, PathBuf};
use std::{fs, io};

use cartbox_library::write_with_folder;
use cartbox_text::{Language, text};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use crate::browse::View;
use crate::disc_mark::DiscMark;
use crate::looks;
use crate::mapping::Mapping;

/// 選んでいないときの、本体の色。棚の本体に合わせる。
const CASING: &str = "black";
/// 前に選んでいた置き場を、覚えておく数。
const EARLIER_GAMES: usize = 10;

/// 動画1本の長さに選べるもの（分）。
pub const VIDEO_MINUTES: [u16; 6] = [10, 15, 20, 30, 45, 60];
const USUAL_VIDEO_MINUTES: u16 = 30;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 選んだ言語。選んでいなければ、OS の言語に合わせる。
    #[serde(deserialize_with = "or_default")]
    pub language: Option<Language>,
    /// ゲームを入れているフォルダ。
    pub games: Option<PathBuf>,
    /// 前に選んでいたゲームの置き場。新しいものが先。そこで遊んだゲームを、続きから始めるために使う。
    #[serde(deserialize_with = "or_default")]
    pub earlier_games: Vec<PathBuf>,
    /// バックアップを残す場所。選んでいなければ、ゲームと同じ場所。
    pub backups: Option<PathBuf>,
    /// 作った動画を保存する場所。選んでいなければ、バックアップと同じ場所。
    #[serde(deserialize_with = "or_default")]
    pub videos: Option<PathBuf>,
    /// 画面のコントローラーを出す。
    pub is_controller_shown: bool,
    /// 遊んでいるときの、画面のまわりの本体の色。[`looks::COLORS`] の名前。
    pub casing: Option<String>,
    /// 本体を出さず、ゲームの画面だけを大きく出す。
    pub is_bare: bool,
    /// Mac の画面いっぱいに出す。
    pub is_fullscreen: bool,
    /// ゲームパッドの割り当て。
    pub gamepad: Mapping,
    /// 動画1本の長さ（分）。
    #[serde(deserialize_with = "or_default")]
    pub video_minutes: Option<u16>,
    /// 棚の、何枚組かのディスクに添える印。
    #[serde(deserialize_with = "or_default")]
    pub disc_mark: DiscMark,
    /// 棚の並べ方。
    #[serde(deserialize_with = "or_default")]
    pub shelf: View,
}

impl Settings {
    /// 無いときと読めないときは、最初の設定にする。
    pub fn load(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default()
    }

    /// 本体の色の番号。
    pub fn casing(&self) -> usize {
        let chosen = self.casing.as_deref().and_then(looks::find_color);
        chosen.or_else(|| looks::find_color(CASING)).unwrap_or(0)
    }

    /// 動画1本の長さ（分）。[`VIDEO_MINUTES`] のどれか。
    pub fn video_minutes(&self) -> u16 {
        let chosen = self.video_minutes;
        let chosen = chosen.filter(|minutes| VIDEO_MINUTES.contains(minutes));
        chosen.unwrap_or(USUAL_VIDEO_MINUTES)
    }

    /// ゲームの置き場を変え、前のものを覚えておく。
    pub fn set_games(&mut self, folder: PathBuf) {
        let earlier = self.games.replace(folder.clone());
        self.earlier_games.splice(0..0, earlier);
        self.earlier_games.retain(|earlier| *earlier != folder);
        self.earlier_games.truncate(EARLIER_GAMES);
    }

    pub fn set_casing(&mut self, color: usize) {
        self.casing = Some(looks::COLORS[color].name.to_owned());
    }

    /// `before` から変わったことを、記録に残す言い方で返す。棚の並べ方は入れない。
    pub fn changes(&self, before: &Self) -> Vec<String> {
        let turned = |name: &str, is_on| {
            if is_on {
                text!("log.turned_on", name = name)
            } else {
                text!("log.turned_off", name = name)
            }
        };
        let mut changes = Vec::new();
        if self.games != before.games {
            let folder = self.games.as_deref().unwrap_or(Path::new(""));
            changes.push(text!("log.folder_changed", folder = folder.display()));
        }
        if self.backups != before.backups {
            changes.push(match &self.backups {
                Some(folder) => text!("log.backups_changed", folder = folder.display()),
                None => text!("log.backups_with_games").to_owned(),
            });
        }
        if self.videos != before.videos {
            changes.push(match &self.videos {
                Some(folder) => text!("log.videos_changed", folder = folder.display()),
                None => text!("log.videos_with_backups").to_owned(),
            });
        }
        if let Some(language) = self.language.filter(|_| self.language != before.language) {
            changes.push(text!("log.language_changed", name = language.name()));
        }
        if self.is_controller_shown != before.is_controller_shown {
            changes.push(turned(
                text!("settings.on_screen"),
                self.is_controller_shown,
            ));
        }
        if self.casing != before.casing {
            let color = looks::COLORS[self.casing()].name;
            changes.push(text!("log.casing_changed", color = color));
        }
        if self.is_bare != before.is_bare {
            let name = if self.is_bare {
                text!("settings.screen_only")
            } else {
                text!("settings.with_casing")
            };
            changes.push(text!("log.size_changed", name = name));
        }
        if self.is_fullscreen != before.is_fullscreen {
            changes.push(turned(text!("settings.fullscreen"), self.is_fullscreen));
        }
        if self.disc_mark != before.disc_mark {
            let name = self.disc_mark.name();
            changes.push(text!("log.disc_mark_changed", name = name));
        }
        if self.video_minutes() != before.video_minutes() {
            let minutes = self.video_minutes();
            changes.push(text!("log.video_length_changed", minutes = minutes));
        }
        if self.gamepad != before.gamepad {
            changes.push(text!("log.assign_changed").to_owned());
        }
        changes
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        write_with_folder(path, &serde_json::to_vec_pretty(self)?)
    }
}

/// 新しい版の値などで読めない項目だけを、最初の設定にする。ほかの設定まで失わないようにする。
pub fn or_default<'de, D: Deserializer<'de>, T: Default + DeserializeOwned>(
    from: D,
) -> Result<T, D::Error> {
    let value = serde_json::Value::deserialize(from)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browse::{Order, Tab};
    use cartbox_core_api::Button;
    use cartbox_test_support::TestFolder;

    #[test]
    fn earlier_game_folders_are_remembered() {
        let mut settings = Settings::default();
        for folder in ["/a", "/b", "/a", "/a"] {
            settings.set_games(folder.into());
        }
        assert_eq!(settings.games, Some("/a".into()));
        assert_eq!(settings.earlier_games, [PathBuf::from("/b")]);
        for number in 0..20 {
            settings.set_games(format!("/{number}").into());
        }
        assert_eq!(settings.earlier_games.len(), EARLIER_GAMES);
        assert_eq!(settings.earlier_games[0], PathBuf::from("/18"));
    }

    #[test]
    fn broken_settings_are_replaced() {
        let folder = TestFolder::new();
        let path = folder.path().join("data/settings.json");
        assert_eq!(Settings::load(&path), Settings::default());
        let mut settings = Settings {
            language: Some(Language::Japanese),
            games: Some("/ゲーム".into()),
            earlier_games: vec!["/前のゲーム".into()],
            backups: Some("/外付け".into()),
            videos: Some("/動画".into()),
            is_controller_shown: true,
            casing: None,
            is_bare: true,
            is_fullscreen: false,
            gamepad: Mapping::default(),
            video_minutes: Some(45),
            disc_mark: DiscMark::Count,
            shelf: View {
                tab: Tab::System("gba".to_owned()),
                order: Order::Name,
            },
        };
        settings.gamepad.assign(Button::East, Button::South);
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        // 知らない項目は、読み飛ばす。
        fs::write(
            &path,
            r#"{"language": "ja", "games": "/ゲーム", "earlier_games": ["/前のゲーム"], "backups": "/外付け", "is_controller_shown": true, "is_bare": true, "new": 1}"#,
        )
        .unwrap();
        // 前の版のファイルには、割り当てと並べ方が無い。
        settings.gamepad = Mapping::default();
        settings.shelf = View::default();
        settings.video_minutes = None;
        settings.disc_mark = DiscMark::Both;
        settings.videos = None;
        assert_eq!(Settings::load(&path), settings);
        assert_eq!(settings.video_minutes(), USUAL_VIDEO_MINUTES);
        fs::write(&path, "{").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
    }

    #[test]
    fn an_unknown_language_does_not_reset_other_settings() {
        let folder = TestFolder::new();
        let path = folder.path().join("settings.json");
        for language in ["\"fr\"", "null", "1"] {
            fs::write(
                &path,
                format!(r#"{{"language": {language}, "is_bare": true}}"#),
            )
            .unwrap();
            let settings = Settings::load(&path);
            assert!(
                settings.language.is_none() && settings.is_bare,
                "{language}"
            );
        }
    }

    #[test]
    fn an_unknown_disc_mark_does_not_reset_other_settings() {
        let folder = TestFolder::new();
        let path = folder.path().join("settings.json");
        for mark in ["\"star\"", "null", "1"] {
            fs::write(
                &path,
                format!(r#"{{"disc_mark": {mark}, "is_bare": true}}"#),
            )
            .unwrap();
            let settings = Settings::load(&path);
            assert!(
                settings.disc_mark == DiscMark::default() && settings.is_bare,
                "{mark}"
            );
        }
    }

    #[test]
    fn unknown_views_do_not_reset_other_settings() {
        let folder = TestFolder::new();
        let path = folder.path().join("settings.json");
        let mut expected = Settings {
            games: Some("/ゲーム".into()),
            ..Settings::default()
        };
        expected.gamepad.assign(Button::East, Button::South);
        let mut saved = serde_json::to_value(&expected).unwrap();
        for (shelf, order) in [
            (r#"{"order":"new"}"#, Order::Name),
            (r#"{"tab":{"new":1},"order":"recent"}"#, Order::Recent),
            // 前の版には、縦一列の並べ方があった。
            (r#"{"order":"recent","arrangement":"rows"}"#, Order::Recent),
            ("1", Order::Name),
        ] {
            saved["shelf"] = serde_json::from_str(shelf).unwrap();
            fs::write(&path, saved.to_string()).unwrap();
            expected.shelf.order = order;
            assert_eq!(Settings::load(&path), expected, "{shelf}");
        }
    }

    #[test]
    fn the_casing_is_black_until_a_known_color_is_chosen() {
        let mut settings = Settings::default();
        let black = looks::find_color("black").unwrap();
        assert_eq!(settings.casing(), black);
        settings.casing = Some("無い色".to_owned());
        assert_eq!(settings.casing(), black);
        for color in 0..looks::COLORS.len() {
            settings.set_casing(color);
            assert_eq!(settings.casing(), color);
        }
    }

    #[test]
    fn a_failed_write_leaves_no_temporary_file() {
        let folder = TestFolder::new();
        let path = folder.path().join("settings.json");
        // フォルダには、ファイルを上書きできない。
        fs::create_dir(&path).unwrap();
        assert!(Settings::default().save(&path).is_err());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
