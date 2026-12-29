//! ゲームの画面の下に出すコントローラー。どのキーがどのボタンかを見せ、マウスでも押せる。

use cartbox_core_api::{Button, Buttons};
use cartbox_text::{get, text};
use eframe::egui::{
    self, Color32, Context, CornerRadius, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
    pos2, vec2,
};

use crate::colors::{FAINT, FLOOR, INK, PANEL, TEXT};
use crate::controls::key_name;
use crate::hints::{Cap, Hint};
use crate::mapping::Mapping;
use crate::tilt::HOP;
use crate::widgets::draw_text;

const PAD_HEIGHT: f32 = 128.0;
/// L と R があるときに、上に足す高さ。
const SHOULDER_ROW: f32 = 28.0;
const HINTS_HEIGHT: f32 = 32.0;
/// ボタンを並べる幅の上限。広いウィンドウで、左右に離れすぎないようにする。
const MAX_WIDTH: f32 = 640.0;
const MARGIN: f32 = 28.0;

/// 十字キーの、1つの向きの幅。
const ARM: f32 = 30.0;
const ROUND: f32 = 46.0;
/// 斜めに並ぶ丸いボタンの、左右の間。
const ROUND_STEP: f32 = ROUND + 16.0;
const SHOULDER: Vec2 = vec2(90.0, 20.0);
/// L2 と R2 もあるときの、L や R の1つの大きさ。
const SHORT_SHOULDER: Vec2 = vec2(66.0, 20.0);
/// 横に並ぶ L2 と L1 の、左の端どうしの間。間に、L2 のキーを書く。
const SHOULDER_STEP: f32 = 110.0;
/// ひし形に並べる4つのボタンの大きさと、ひし形のまん中からの長さ。
const DIAMOND: f32 = 38.0;
const DIAMOND_STEP: f32 = 32.0;
/// ひし形のまん中から、左右の端に書くキーや説明までの長さ。
const DIAMOND_LEFT: f32 = 80.0;
const DIAMOND_RIGHT: f32 = 104.0;
/// START と SELECT の、2つのまん中からの長さ。
const PILL_STEP: f32 = 38.0;
const PILL_SIZE: Vec2 = vec2(56.0, 15.0);
/// ボタンの外側で、押したことにする幅。
const SLACK: f32 = 4.0;

const CROSS: Color32 = Color32::from_rgb(0x3C, 0x41, 0x50);
const PILL: Color32 = Color32::from_rgb(0x4C, 0x52, 0x64);
const RED: Color32 = Color32::from_rgb(0xA6, 0x3A, 0x5B);
const BLACK: Color32 = Color32::from_rgb(0x17, 0x19, 0x20);
const LIT: Color32 = Color32::from_rgb(0xFF, 0xC4, 0x4D);

/// ボタン以外のキーの案内。文は、キーで持つ。
const HINTS: [Hint<'static>; 6] = [
    Hint {
        caps: &[Cap::Key("Esc")],
        text: "controller.menu",
    },
    Hint {
        caps: &[Cap::Key("9"), Cap::Key("0")],
        text: "controller.volume",
    },
    Hint {
        caps: &[Cap::Key("M")],
        text: "controller.mute",
    },
    Hint {
        caps: &[Cap::Key("T")],
        text: "controller.label",
    },
    Hint {
        caps: &[Cap::Key("C")],
        text: "controller.assign",
    },
    Hint {
        caps: &[Cap::Key("H")],
        text: "controller.hide",
    },
];

/// 十字キーの向きと、書く矢印。
const ARROWS: [(Button, &str, f32, f32); 4] = [
    (Button::Up, "↑", 0.0, -1.0),
    (Button::Down, "↓", 0.0, 1.0),
    (Button::Left, "←", -1.0, 0.0),
    (Button::Right, "→", 1.0, 0.0),
];

/// ボタンの形。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
    /// 十字キーの1つの向き。まん中から見た向きを持つ。
    Arm(Vec2),
    /// 丸いボタン。
    Round,
    /// 本体をはね上げるボタン。本物の本体には無い。
    Hop,
    /// ひし形に並ぶ、丸いボタンの1つ。ひし形のまん中から見た向きを持つ。
    Diamond(Vec2),
    /// START と SELECT。名前は下に書く。
    Pill,
    /// L と R。キーは、内側（左なら1、右なら-1の向き）に書く。
    Shoulder(f32),
}

/// 画面に並べた、1つのボタン。
struct Place {
    button: Button,
    /// 本体に書かれている名前。十字キーでは矢印。
    name: &'static str,
    shape: Shape,
    rect: Rect,
}

/// 出している間に使う高さ。`buttons` は [`SystemInfo::buttons`]。
///
/// [`SystemInfo::buttons`]: cartbox_core_api::SystemInfo::buttons
pub fn height(buttons: &[(Button, &str)]) -> f32 {
    pad_height(buttons) + HINTS_HEIGHT
}

fn pad_height(buttons: &[(Button, &str)]) -> f32 {
    let has_shoulders = buttons.iter().any(|(button, _)| is_shoulder(*button));
    PAD_HEIGHT + if has_shoulders { SHOULDER_ROW } else { 0.0 }
}

fn is_shoulder(button: Button) -> bool {
    matches!(button, Button::L1 | Button::R1 | Button::L2 | Button::R2)
}

/// 多くのゲームでの働き。
fn action(button: Button) -> Option<&'static str> {
    match button {
        Button::East => Some(text!("common.confirm")),
        Button::South => Some(text!("common.back")),
        _ => None,
    }
}

/// 画面の下に出し、マウスで押しているボタンを返す。`pressed` のボタンは光らせる。
/// `has_tilt` なら、本体の傾きで操作するゲームに合わせる。
/// ゲームパッドをつないでいるときは、割り当てを `gamepad` に渡すと、キーの代わりにボタンを書く。
pub fn show(
    context: &Context,
    buttons: &'static [(Button, &'static str)],
    has_tilt: bool,
    pressed: Buttons,
    gamepad: Option<&Mapping>,
) -> Buttons {
    let panel = egui::TopBottomPanel::bottom("controller")
        .exact_height(height(buttons))
        .frame(egui::Frame::new().fill(PANEL))
        .show_separator_line(false);
    let response = panel.show(context, |ui| {
        let area = ui.max_rect();
        let (pad, hints) = area.split_top_bottom_at_y(area.top() + pad_height(buttons));
        let places = places(pad, buttons, has_tilt);
        for place in &places {
            let is_pressed = pressed.is_pressed(place.button);
            place.draw(ui.painter(), is_pressed, has_tilt, gamepad);
        }
        draw_hints(ui.painter(), hints);
        clicked(ui, pad, &places)
    });
    response.inner
}

/// ボタンの位置。置き場所を決めていないボタンは、出さない。
fn places(pad: Rect, buttons: &[(Button, &'static str)], has_tilt: bool) -> Vec<Place> {
    let width = pad.width().min(MAX_WIDTH) - 2.0 * MARGIN;
    let pad = Rect::from_center_size(pad.center(), vec2(width, pad.height()));
    // L と R の分は、上に足す。
    let top = pad.bottom() - PAD_HEIGHT;
    let cross = pos2(pad.left() + 1.5 * ARM, top + 8.0 + 1.5 * ARM);
    let mut places = Vec::new();
    for (button, name, x, y) in ARROWS {
        let direction = vec2(x, y);
        places.push(Place {
            button,
            name,
            shape: Shape::Arm(direction),
            rect: Rect::from_center_size(cross + direction * ARM, vec2(ARM, ARM)),
        });
    }
    let has = |button| buttons.iter().any(|(other, _)| *other == button);
    let (has_diamond, has_triggers) = (has(Button::North), has(Button::L2));
    let diamond = pos2(pad.right() - DIAMOND_RIGHT, top + 60.0);
    let mut middle = pad.center().x;
    if has_diamond {
        // 狭いウィンドウでは、ひし形に当たらない所まで左に寄せる。
        let half = PILL_STEP + PILL_SIZE.x / 2.0 + 12.0;
        middle = middle.min(diamond.x - DIAMOND_LEFT - half);
    }
    if has_tilt {
        // はね上げるボタンにも、当たらない所まで寄せる。
        let hop = pad.right() - 2.0 * ROUND_STEP - ROUND;
        middle = middle.min(hop - PILL_STEP - PILL_SIZE.x / 2.0 - 24.0);
    }
    let pill = |x: f32| {
        let rect = Rect::from_center_size(pos2(middle + x, top + 48.0), PILL_SIZE);
        (Shape::Pill, rect)
    };
    // 丸いボタンは、2つなら斜めに、4つならひし形に並べる。
    let round = |x: f32, y: f32| {
        if has_diamond {
            let direction = vec2(x, y);
            let center = diamond + direction * DIAMOND_STEP;
            let rect = Rect::from_center_size(center, Vec2::splat(DIAMOND));
            return (Shape::Diamond(direction), rect);
        }
        let center = pos2(pad.right() - ROUND / 2.0, top + 31.0);
        let center = center + vec2((x - 1.0) * ROUND_STEP, y * 15.0);
        let rect = Rect::from_center_size(center, Vec2::splat(ROUND));
        (Shape::Round, rect)
    };
    // `inner` は内側の向き、`index` は外側から数えた番号。
    let shoulder = |inner: f32, index: f32| {
        let size = if has_triggers {
            SHORT_SHOULDER
        } else {
            SHOULDER
        };
        let edge = if inner > 0.0 { pad.left() } else { pad.right() };
        let x = edge + inner * (index * SHOULDER_STEP + size.x / 2.0);
        let rect = Rect::from_center_size(pos2(x, pad.top() + 19.0), size);
        (Shape::Shoulder(inner), rect)
    };
    let first = if has_triggers { 1.0 } else { 0.0 };
    for &(button, name) in buttons {
        let (shape, rect) = match button {
            Button::Select => pill(-PILL_STEP),
            Button::Start => pill(PILL_STEP),
            Button::South => round(0.0, 1.0),
            Button::East => round(1.0, 0.0),
            Button::West if has_diamond => round(-1.0, 0.0),
            Button::North => round(0.0, -1.0),
            Button::L1 => shoulder(1.0, first),
            Button::R1 => shoulder(-1.0, first),
            Button::L2 => shoulder(1.0, 0.0),
            Button::R2 => shoulder(-1.0, 0.0),
            _ => continue,
        };
        places.push(Place {
            button,
            name,
            shape,
            rect,
        });
    }
    if has_tilt {
        let (_, rect) = round(-1.0, 2.0);
        places.push(Place {
            button: HOP,
            name: text!("controller.hop"),
            shape: Shape::Hop,
            rect,
        });
    }
    places
}

/// マウスで押しているボタン。押したまま動かすと、動いた先のボタンに変わる。
fn clicked(ui: &egui::Ui, pad: Rect, places: &[Place]) -> Buttons {
    // キーボードで選べるようにすると、Enter が START とクリックの両方になる。
    let sense = Sense::CLICK | Sense::DRAG;
    let response = ui.interact(pad, ui.id().with("pad"), sense);
    let is_down =
        response.is_pointer_button_down_on() && ui.input(|input| input.pointer.primary_down());
    // 画面を1回更新する間に押して離したときは、クリックだけが届く。
    if !(is_down || response.clicked()) {
        return Buttons::default();
    }
    let position = response.interact_pointer_pos();
    let button = position.and_then(|position| button_at(places, position));
    Buttons::from_iter(button)
}

fn button_at(places: &[Place], position: Pos2) -> Option<Button> {
    let hit = places.iter().filter(|place| place.contains(position));
    // すき間の無いボタンの間では、近いほうにする。
    let distance = |place: &&Place| place.rect.center().distance_sq(position);
    let nearest = hit.min_by(|one, other| distance(one).total_cmp(&distance(other)));
    Some(nearest?.button)
}

impl Place {
    /// `position` を押すと、このボタンを押したことになるか。
    fn contains(&self, position: Pos2) -> bool {
        match self.shape {
            // 四角で見ると、斜めの隣と重なる。
            Shape::Diamond(_) => self.rect.center().distance(position) <= DIAMOND / 2.0 + SLACK,
            _ => self.rect.expand(SLACK).contains(position),
        }
    }

    fn draw(&self, painter: &Painter, is_pressed: bool, has_tilt: bool, gamepad: Option<&Mapping>) {
        let cap = match gamepad {
            Some(mapping) => Some(Cap::Pad(mapping.source(self.button))),
            None => key_name(self.button).map(Cap::Key),
        };
        // 押すものを、ボタンのまん中から `offset` だけ離して書く。
        let draw_cap = |offset| {
            if let Some(cap) = cap {
                cap.draw(painter, self.rect.center() + offset);
            }
        };
        let fill = |color| if is_pressed { LIT } else { color };
        let ink = if is_pressed { INK } else { Color32::WHITE };
        let center = self.rect.center();
        match self.shape {
            Shape::Arm(direction) => {
                let corners = outer_corners(direction, 6);
                painter.rect_filled(self.rect, corners, fill(CROSS));
                draw_text(painter, center, self.name, 15.0, ink);
                // 十字のまん中と、下の説明は、1回だけ書く。
                if self.button == Button::Down {
                    let middle = self.rect.translate(-direction * ARM);
                    painter.rect_filled(middle, 0.0, CROSS);
                    let below = center + vec2(0.0, ARM / 2.0 + 11.0);
                    let text = match (gamepad.is_some(), has_tilt) {
                        (true, false) => text!("controller.move_pad"),
                        (false, false) => text!("controller.move_keys"),
                        (true, true) => text!("controller.tilt_stick"),
                        (false, true) => text!("controller.tilt_keys"),
                    };
                    draw_text(painter, below, text, 12.0, FAINT);
                }
            }
            Shape::Round => {
                painter.circle_filled(center, ROUND / 2.0, fill(RED));
                draw_text(painter, center, self.name, 18.0, ink);
                draw_cap(vec2(0.0, 38.0));
                let below = center + vec2(0.0, 57.0);
                let action = action(self.button).unwrap_or_default();
                draw_text(painter, below, action, 12.0, FAINT);
            }
            Shape::Hop => {
                painter.circle_filled(center, ROUND / 2.0, fill(PILL));
                for y in [-8.0, 1.0] {
                    let tip = center + vec2(0.0, y);
                    let line = [tip + vec2(-8.0, 7.0), tip, tip + vec2(8.0, 7.0)];
                    painter.add(egui::Shape::line(line.to_vec(), Stroke::new(2.6, ink)));
                }
                draw_cap(vec2(0.0, 38.0));
                let below = center + vec2(0.0, 57.0);
                draw_text(painter, below, self.name, 12.0, FAINT);
            }
            Shape::Diamond(direction) => {
                painter.circle_filled(center, DIAMOND / 2.0, fill(BLACK));
                if !is_pressed {
                    let edge = Stroke::new(1.0, Color32::from_white_alpha(30));
                    painter.circle_stroke(center, DIAMOND / 2.0 - 0.5, edge);
                }
                let color = symbol_color(self.name);
                let ink = if is_pressed { INK } else { color };
                draw_symbol(painter, self.name, center, ink);
                // 上と下のボタンのキーも、横に書く。左のボタンだけは、左に書く。
                let side = if direction.x < 0.0 { -1.0 } else { 1.0 };
                let width = cap.map_or(0.0, |cap| cap.size(painter).x);
                let x = side * ((DIAMOND + width) / 2.0 + 6.0) - width / 2.0;
                let hint = Hint {
                    caps: cap.as_slice(),
                    text: action(self.button).unwrap_or_default(),
                };
                hint.draw(painter, center + vec2(x, direction.y * 8.0), FAINT);
            }
            Shape::Pill => {
                painter.rect_filled(self.rect, self.rect.height() / 2.0, fill(PILL));
                let below = center + vec2(0.0, 19.0);
                draw_text(painter, below, self.name, 12.0, FAINT);
                draw_cap(vec2(0.0, 39.0));
            }
            Shape::Shoulder(inner) => {
                painter.rect_filled(self.rect, 7.0, fill(PILL));
                draw_text(painter, center, self.name, 13.0, ink);
                let width = cap.map_or(0.0, |cap| cap.size(painter).x);
                draw_cap(vec2(inner * ((self.rect.width() + width) / 2.0 + 7.0), 0.0));
            }
        }
    }
}

/// ひし形に並ぶボタンに書く、記号の色。
fn symbol_color(name: &str) -> Color32 {
    match name {
        "△" => Color32::from_rgb(0x6F, 0xCF, 0xA8),
        "○" => Color32::from_rgb(0xF0, 0x7A, 0x72),
        "×" => Color32::from_rgb(0x86, 0xAE, 0xF0),
        "□" => Color32::from_rgb(0xE8, 0x98, 0xC8),
        _ => TEXT,
    }
}

/// ボタンの名前を書く。記号は、文字だと大きさがそろわないので、線で描く。
fn draw_symbol(painter: &Painter, name: &str, center: Pos2, color: Color32) {
    const RADIUS: f32 = 8.0;
    let stroke = Stroke::new(2.2, color);
    match name {
        "○" => {
            painter.circle_stroke(center, RADIUS, stroke);
        }
        "×" => {
            for y in [-7.0, 7.0] {
                let arm = vec2(7.0, y);
                painter.line_segment([center - arm, center + arm], stroke);
            }
        }
        "□" => {
            let square = Rect::from_center_size(center, Vec2::splat(14.4));
            painter.rect_stroke(square, 1.0, stroke, StrokeKind::Middle);
        }
        "△" => {
            // 重心を少し下げると、丸のまん中に見える。
            let middle = center + vec2(0.0, 1.1);
            let corners = [-90.0_f32, 30.0, 150.0]
                .map(|angle| middle + Vec2::angled(angle.to_radians()) * (RADIUS + 1.1));
            painter.add(egui::Shape::closed_line(corners.to_vec(), stroke));
        }
        _ => draw_text(painter, center, name, 18.0, color),
    }
}

/// `direction` の側の2つの角だけを丸める。
fn outer_corners(direction: Vec2, radius: u8) -> CornerRadius {
    let corner = |x: f32, y: f32| {
        if direction.x * x + direction.y * y > 0.0 {
            radius
        } else {
            0
        }
    };
    CornerRadius {
        nw: corner(-1.0, -1.0),
        ne: corner(1.0, -1.0),
        sw: corner(-1.0, 1.0),
        se: corner(1.0, 1.0),
    }
}

/// ボタン以外のキーの案内を、左右いっぱいに並べる。
fn draw_hints(painter: &Painter, area: Rect) {
    painter.rect_filled(area, 0.0, FLOOR);
    let hints = HINTS.map(|hint| Hint {
        text: get(hint.text),
        ..hint
    });
    let widths = hints.each_ref().map(|hint| hint.width(painter));
    // 狭いウィンドウでは、端の余白を減らして入れる。
    let width = (MAX_WIDTH - 2.0 * MARGIN).min(area.width() - 24.0);
    let gap = (width - widths.iter().sum::<f32>()) / (hints.len() - 1) as f32;
    let mut left = pos2(area.center().x - width / 2.0, area.center().y);
    for (hint, width) in hints.iter().zip(widths) {
        hint.draw(painter, left, FAINT);
        left.x += width + gap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartbox_core_api::SystemInfo;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(820.0, 740.0));

    /// すべてのボタンがある機種。
    const BUTTONS: &[(Button, &str)] = &[
        (Button::East, "○"),
        (Button::South, "×"),
        (Button::West, "□"),
        (Button::North, "△"),
        (Button::Start, "START"),
        (Button::Select, "SELECT"),
        (Button::L1, "L1"),
        (Button::R1, "R1"),
        (Button::L2, "L2"),
        (Button::R2, "R2"),
    ];

    fn places_on(
        screen: Rect,
        buttons: &'static [(Button, &'static str)],
        has_tilt: bool,
    ) -> Vec<Place> {
        let top = screen.bottom() - height(buttons);
        let size = vec2(screen.width(), pad_height(buttons));
        places(Rect::from_min_size(pos2(0.0, top), size), buttons, has_tilt)
    }

    fn center_of(button: Button) -> Pos2 {
        let places = places_on(SCREEN, BUTTONS, false);
        let place = places.iter().find(|place| place.button == button);
        place.unwrap().rect.center()
    }

    fn update(context: &Context, events: Vec<Event>) -> Buttons {
        let raw = RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let mut buttons = Buttons::default();
        let _ = context.run(raw, |context| {
            buttons = show(context, BUTTONS, false, Buttons::default(), None);
        });
        buttons
    }

    fn mouse(position: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: position,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    /// egui は、前の更新で出した部品の位置で、マウスの相手を決める。
    fn context() -> Context {
        let context = Context::default();
        update(&context, vec![]);
        context
    }

    #[test]
    fn every_button_can_be_held_with_the_mouse() {
        for button in [
            Button::Up,
            Button::Down,
            Button::Left,
            Button::Right,
            Button::East,
            Button::South,
            Button::West,
            Button::North,
            Button::Start,
            Button::Select,
            Button::L1,
            Button::R1,
            Button::L2,
            Button::R2,
        ] {
            let (context, position) = (context(), center_of(button));
            let expected = Buttons::from_iter([button]);
            let events = vec![Event::PointerMoved(position), mouse(position, true)];
            assert_eq!(update(&context, events), expected);
            for _ in 0..100 {
                assert_eq!(update(&context, vec![]), expected);
            }
            update(&context, vec![mouse(position, false)]);
            assert_eq!(update(&context, vec![]), Buttons::default());
        }
    }

    #[test]
    fn every_button_of_every_system_has_its_own_place() {
        // 一番小さいウィンドウでも、重ならない。
        let screen = Rect::from_min_size(Pos2::ZERO, crate::MIN_SIZE.into());
        let systems = crate::systems::all().map(|system| (system, false));
        // はね上げるボタンは、R1 の無い機種で使う。
        let has_free = |system: &&SystemInfo| system.buttons.iter().all(|(used, _)| *used != HOP);
        let tilted = crate::systems::all().filter(has_free);
        for (system, has_tilt) in systems.chain(tilted.map(|system| (system, true))) {
            let places = places_on(screen, system.buttons, has_tilt);
            let count = 4 + system.buttons.len() + usize::from(has_tilt);
            assert_eq!(places.len(), count, "{}", system.id);
            for (index, place) in places.iter().enumerate() {
                let button = place.button;
                assert!(screen.contains_rect(place.rect), "{button:?}");
                assert!(key_name(button).is_some(), "{button:?}");
                let pressed = button_at(&places, place.rect.center());
                assert_eq!(pressed, Some(button), "{button:?}");
                for other in &places[..index] {
                    let is_apart = match (place.shape, other.shape) {
                        (Shape::Diamond(_), Shape::Diamond(_)) => {
                            let distance = place.rect.center().distance(other.rect.center());
                            distance > DIAMOND
                        }
                        _ => !place.rect.shrink(0.1).intersects(other.rect),
                    };
                    assert!(is_apart, "{button:?} {:?}", other.button);
                }
            }
        }
    }

    #[test]
    fn the_nearest_button_is_pressed_between_two() {
        let places = places_on(SCREEN, BUTTONS, false);
        let [up, right] = [Button::North, Button::East].map(center_of);
        assert_eq!(
            button_at(&places, up.lerp(right, 0.495)),
            Some(Button::North)
        );
        assert_eq!(
            button_at(&places, up.lerp(right, 0.505)),
            Some(Button::East)
        );
        // 4つのまん中は、どれでもない。
        assert_eq!(button_at(&places, pos2(up.x, right.y)), None);
    }

    #[test]
    fn short_clicks_are_not_lost() {
        let (context, position) = (context(), center_of(Button::East));
        let events = vec![
            Event::PointerMoved(position),
            mouse(position, true),
            mouse(position, false),
        ];
        assert_eq!(update(&context, events), Buttons::from_iter([Button::East]));
        assert_eq!(update(&context, vec![]), Buttons::default());
    }

    #[test]
    fn hopping_is_shown_only_with_a_tilt_sensor() {
        let system = crate::systems::info(std::path::Path::new("game.gb")).unwrap();
        let places = places_on(SCREEN, system.buttons, true);
        let hop = places.iter().find(|place| place.button == HOP);
        let position = hop.unwrap().rect.center();
        for (has_tilt, expected) in [(true, Some(HOP)), (false, None)] {
            let context = Context::default();
            let events = vec![Event::PointerMoved(position), mouse(position, true)];
            let mut buttons = Buttons::default();
            for events in [vec![], events] {
                let raw = RawInput {
                    screen_rect: Some(SCREEN),
                    events,
                    ..Default::default()
                };
                let _ = context.run(raw, |context| {
                    let pressed = Buttons::default();
                    buttons = show(context, system.buttons, has_tilt, pressed, None);
                });
            }
            assert_eq!(buttons, Buttons::from_iter(expected));
        }
    }

    #[test]
    fn sliding_changes_the_direction() {
        let (context, position) = (context(), center_of(Button::Left));
        update(
            &context,
            vec![Event::PointerMoved(position), mouse(position, true)],
        );
        for (position, expected) in [
            (center_of(Button::Down), Some(Button::Down)),
            (pos2(10.0, 10.0), None),
            (center_of(Button::Right), Some(Button::Right)),
        ] {
            let buttons = update(&context, vec![Event::PointerMoved(position)]);
            assert_eq!(buttons, Buttons::from_iter(expected));
        }
    }
}
