//! ゲームパッドのボタンの割り当て。

use std::collections::BTreeMap;

use cartbox_core_api::{Button, Buttons};
use cartbox_text::{get, text};
use serde::{Deserialize, Serialize};

/// 割り当てを変えられるボタン。設定のファイルに書く名前と、画面に出す Xbox での名前。
///
/// 十字キーは変えられない。変えると、割り当ての画面で選べなくなる。
const BUTTONS: [(Button, &str, &str); 12] = [
    (Button::South, "south", "mapping.a"),
    (Button::East, "east", "mapping.b"),
    (Button::West, "west", "mapping.x"),
    (Button::North, "north", "mapping.y"),
    (Button::L1, "l1", "LB"),
    (Button::R1, "r1", "RB"),
    (Button::L2, "l2", "LT"),
    (Button::R2, "r2", "RT"),
    (Button::L3, "l3", "mapping.left_stick"),
    (Button::R3, "r3", "mapping.right_stick"),
    (Button::Start, "start", "mapping.menu"),
    (Button::Select, "select", "mapping.view"),
];

const DIRECTIONS: [Button; 4] = [Button::Up, Button::Down, Button::Left, Button::Right];

/// 割り当て。1つのボタンは、いつも1つの働きだけをする。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "BTreeMap<String, String>", into = "BTreeMap<String, String>")]
pub struct Mapping {
    /// [`BUTTONS`] の順に、その働きをするゲームパッドのボタン。
    sources: [Button; BUTTONS.len()],
}

impl Default for Mapping {
    /// 同じ位置のボタンにする。
    fn default() -> Self {
        Self {
            sources: BUTTONS.map(|(button, ..)| button),
        }
    }
}

impl Mapping {
    /// `target` の働きをする、ゲームパッドのボタン。
    pub fn source(&self, target: Button) -> Button {
        index(target).map_or(target, |index| self.sources[index])
    }

    /// `target` の働きを、`source` のボタンに変える。`source` の前の働きは、入れ替わりで、
    /// `target` の前のボタンに移る。十字キーでは、何もせずに `false` を返す。
    pub fn assign(&mut self, target: Button, source: Button) -> bool {
        let old = self.sources.iter().position(|other| *other == source);
        let (Some(target), Some(old)) = (index(target), old) else {
            return false;
        };
        self.sources.swap(target, old);
        true
    }

    /// ゲームパッドで押しているボタンを、その働きに直す。
    pub fn apply(&self, down: Buttons) -> Buttons {
        let targets = BUTTONS.iter().map(|(target, ..)| *target);
        targets
            .chain(DIRECTIONS)
            .filter(|target| down.is_pressed(self.source(*target)))
            .collect()
    }
}

fn index(button: Button) -> Option<usize> {
    BUTTONS.iter().position(|(other, ..)| *other == button)
}

/// 画面に出す、ゲームパッドのボタンの名前。
pub fn source_name(button: Button) -> &'static str {
    index(button).map_or(text!("pad.dpad"), |index| get(BUTTONS[index].2))
}

/// 押しているもののうち、割り当てに使えるボタンを1つ選ぶ。
pub fn assignable(down: Buttons) -> Option<Button> {
    let mut buttons = BUTTONS.iter().map(|(button, ..)| *button);
    buttons.find(|button| down.is_pressed(*button))
}

/// 変えたところだけを書く。
impl From<Mapping> for BTreeMap<String, String> {
    fn from(mapping: Mapping) -> Self {
        let pairs = BUTTONS.iter().zip(mapping.sources);
        pairs
            .filter(|((target, ..), source)| target != source)
            .filter_map(|((_, target, _), source)| {
                let source = BUTTONS[index(source)?].1;
                Some(((*target).to_owned(), source.to_owned()))
            })
            .collect()
    }
}

/// 知らない名前は読み飛ばす。どんな内容でも、1つのボタンが2つの働きをすることは無い。
impl From<BTreeMap<String, String>> for Mapping {
    fn from(names: BTreeMap<String, String>) -> Self {
        let button = |name: &str| {
            let found = BUTTONS.iter().find(|(_, other, _)| *other == name);
            found.map(|(button, ..)| *button)
        };
        let mut mapping = Self::default();
        for (target, source) in &names {
            if let (Some(target), Some(source)) = (button(target), button(source)) {
                mapping.assign(target, source);
            }
        }
        mapping
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Buttons {
        let buttons = BUTTONS.iter().map(|(button, ..)| *button);
        buttons.chain(DIRECTIONS).collect()
    }

    #[test]
    fn buttons_start_at_the_same_place() {
        let mapping = Mapping::default();
        for button in BUTTONS
            .map(|(button, ..)| button)
            .into_iter()
            .chain(DIRECTIONS)
        {
            let buttons = Buttons::from_iter([button]);
            assert_eq!(mapping.apply(buttons), buttons, "{button:?}");
        }
    }

    #[test]
    fn assigning_a_used_button_swaps_them() {
        let mut mapping = Mapping::default();
        assert!(mapping.assign(Button::East, Button::South));
        let apply = |mapping: &Mapping, button| mapping.apply(Buttons::from_iter([button]));
        assert_eq!(
            apply(&mapping, Button::South),
            Buttons::from_iter([Button::East])
        );
        assert_eq!(
            apply(&mapping, Button::East),
            Buttons::from_iter([Button::South])
        );
        // 使っていないボタンに変えても、同じになる。
        assert!(mapping.assign(Button::East, Button::West));
        assert_eq!(mapping.source(Button::East), Button::West);
        assert_eq!(mapping.source(Button::West), Button::South);
        assert_eq!(mapping.apply(all()), all());
        // もう一度同じボタンを選んでも、変わらない。
        let before = mapping.clone();
        assert!(mapping.assign(Button::East, Button::West));
        assert_eq!(mapping, before);
    }

    #[test]
    fn direction_buttons_cannot_be_assigned() {
        let mut mapping = Mapping::default();
        assert!(!mapping.assign(Button::East, Button::Up));
        assert!(!mapping.assign(Button::Up, Button::East));
        assert_eq!(mapping, Mapping::default());
        assert_eq!(assignable(Buttons::from_iter(DIRECTIONS)), None);
        let both = Buttons::from_iter([Button::Up, Button::L2]);
        assert_eq!(assignable(both), Some(Button::L2));
    }

    #[test]
    fn saved_mappings_can_be_restored() {
        let mut mapping = Mapping::default();
        assert_eq!(serde_json::to_string(&mapping).unwrap(), "{}");
        // どの順に入れ替えたものも、元に戻る。
        for (target, source) in [
            (Button::East, Button::South),
            (Button::South, Button::R2),
            (Button::Start, Button::East),
            (Button::L1, Button::Start),
            (Button::R1, Button::L1),
        ] {
            mapping.assign(target, source);
            let saved = serde_json::to_string(&mapping).unwrap();
            assert_eq!(serde_json::from_str::<Mapping>(&saved).unwrap(), mapping);
        }
    }

    #[test]
    fn broken_mappings_keep_every_button_usable() {
        for saved in [
            r#"{"east": "south", "south": "south", "l1": "south"}"#,
            r#"{"east": "up", "turbo": "south", "south": "ない"}"#,
        ] {
            let mapping: Mapping = serde_json::from_str(saved).unwrap();
            assert_eq!(mapping.apply(all()), all(), "{saved}");
        }
    }
}
