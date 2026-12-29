use cartbox_text::text;
use eframe::egui::{Context, Event, Key};

use crate::controls::is_shortcut;

/// 音量の段の数。
pub const STEPS: u8 = 10;

pub struct Volume {
    /// 0〜[`STEPS`]。
    level: u8,
    is_muted: bool,
}

impl Default for Volume {
    fn default() -> Self {
        Self {
            level: 7,
            is_muted: false,
        }
    }
}

impl Volume {
    /// キーで変える。変えたときに `true` を返す。
    pub fn update(&mut self, context: &Context) -> bool {
        context.input(|input| {
            let mut has_changed = false;
            for event in &input.events {
                let Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } = event
                else {
                    continue;
                };
                if is_shortcut(modifiers) {
                    continue;
                }
                match key {
                    Key::Num9 => self.lower(),
                    Key::Num0 => self.raise(),
                    Key::M if !repeat => self.toggle_mute(),
                    _ => continue,
                }
                has_changed = true;
            }
            has_changed
        })
    }

    /// 音に掛ける大きさ（0〜1）。耳には、2乗すると段の間がそろって聞こえる。
    pub fn gain(&self) -> f32 {
        (f32::from(self.shown_level()) / f32::from(STEPS)).powi(2)
    }

    pub fn label(&self) -> String {
        if self.is_muted {
            text!("settings.mute").to_owned()
        } else {
            text!(
                "volume.level",
                percent = u32::from(self.level) * 100 / u32::from(STEPS)
            )
        }
    }

    /// 聞こえる音量の段。ミュートの間は0。
    pub fn shown_level(&self) -> u8 {
        if self.is_muted { 0 } else { self.level }
    }

    pub fn is_muted(&self) -> bool {
        self.is_muted
    }

    pub fn toggle_mute(&mut self) {
        self.is_muted = !self.is_muted;
    }

    pub fn raise(&mut self) {
        self.set(self.level + 1);
    }

    pub fn lower(&mut self) {
        self.set(self.level.saturating_sub(1));
    }

    /// 音量を変えたら、ミュートはやめる。
    pub fn set(&mut self, level: u8) {
        self.level = level.min(STEPS);
        self.is_muted = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Modifiers, RawInput};

    fn press(volume: &mut Volume, key: Key, repeat: bool) -> bool {
        press_with(volume, key, repeat, Modifiers::NONE)
    }

    fn press_with(volume: &mut Volume, key: Key, repeat: bool, modifiers: Modifiers) -> bool {
        let mut raw = RawInput::default();
        // egui は、押したままのキーかどうかを自分で見分ける。
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        raw.events.push(event(true));
        if repeat {
            raw.events.push(event(true));
        }
        let mut has_changed = false;
        let _ = Context::default().run(raw, |context| has_changed = volume.update(context));
        has_changed
    }

    #[test]
    fn keys_change_the_volume_within_the_range() {
        let mut volume = Volume::default();
        assert_eq!(volume.label(), "Volume 70%");
        for _ in 0..20 {
            assert!(press(&mut volume, Key::Num0, false));
        }
        assert_eq!(
            (volume.label().as_str(), volume.gain()),
            ("Volume 100%", 1.0)
        );
        for _ in 0..20 {
            press(&mut volume, Key::Num9, false);
        }
        assert_eq!((volume.label().as_str(), volume.gain()), ("Volume 0%", 0.0));
        assert!(!press(&mut volume, Key::X, false));
    }

    #[test]
    fn shortcuts_do_not_change_the_volume() {
        for key in [Key::Num9, Key::Num0, Key::M] {
            for modifiers in [Modifiers::COMMAND, Modifiers::CTRL, Modifiers::ALT] {
                let mut volume = Volume::default();
                assert!(!press_with(&mut volume, key, false, modifiers));
                assert_eq!(volume.label(), "Volume 70%", "{key:?} {modifiers:?}");
            }
            let mut volume = Volume::default();
            assert!(press_with(&mut volume, key, false, Modifiers::SHIFT));
        }
    }

    #[test]
    fn muting_keeps_the_volume() {
        let mut volume = Volume::default();
        let gain = volume.gain();
        // 押したままにしても、1回だけ切り替わる。
        press(&mut volume, Key::M, true);
        assert_eq!((volume.label().as_str(), volume.gain()), ("Mute", 0.0));
        press(&mut volume, Key::M, false);
        assert_eq!(volume.gain(), gain);

        press(&mut volume, Key::M, false);
        press(&mut volume, Key::Num9, false);
        assert_eq!(volume.label(), "Volume 60%");
    }
}
