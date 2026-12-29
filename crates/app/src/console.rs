//! 画面の下にある、ゲーム機の本体。カセットを差し込む口と、電源などの押しボタンがある。

use cartbox_text::text;
use eframe::egui::{
    Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::icons::Icon;
use crate::scenery::gradient;
use crate::widgets::{draw_lamp, emblem};

pub const HEIGHT: f32 = 86.0;

/// 本体の左右と上にあけるすき間。
const MARGIN: Vec2 = vec2(14.0, 8.0);
const CORNER: u8 = 24;
/// 部品のまん中の、本体の上の端からの長さ。
const MIDDLE: f32 = 33.0;
/// 口のまわりの台。狭いウィンドウでは、これより短くする。
const STAND: Vec2 = vec2(272.0, 32.0);
/// 台の端から口までの、左右と上下の余白。
const HOLE_MARGIN: Vec2 = vec2(14.0, 8.0);
const BUTTON_RADIUS: f32 = 17.0;
const BUTTON_STEP: f32 = 48.0;
/// 端のボタンのまん中の、本体の端からの長さ。
const BUTTON_SIDE: f32 = 36.0;
/// ランプのまん中の、本体の左の端からの長さ。
const LAMP_LEFT: f32 = 76.0;
/// 通気口の左の端と、1本の大きさ・本数。
const VENT_LEFT: f32 = 188.0;
const VENT_SIZE: Vec2 = vec2(52.0, 4.0);
const VENTS: usize = 5;

/// 本体の、上の端と下の端の色。
const BODY: [Color32; 2] = [
    Color32::from_rgb(0x48, 0x4D, 0x5C),
    Color32::from_rgb(0x24, 0x27, 0x31),
];
const STAND_COLOR: Color32 = Color32::from_rgb(0x17, 0x19, 0x20);
/// 口の中の、左右の支え。
const PIN: Color32 = Color32::from_rgb(0x34, 0x37, 0x42);
const BUTTON: Color32 = Color32::from_rgb(0x34, 0x38, 0x44);
pub const BUTTON_INK: Color32 = Color32::from_rgb(0xE2, 0xE4, 0xEC);
/// 本体に刻んだ文字。
const ENGRAVED: Color32 = Color32::from_rgb(0x1A, 0x1C, 0x24);
/// 使えないボタンの絵の色。
const OFF: Color32 = Color32::from_rgb(0x5A, 0x5F, 0x6D);

/// 本体の部品の場所。
pub struct Console {
    body: Rect,
    stand: Rect,
}

impl Console {
    /// `buttons` は、右側に置くボタンの数の上限。
    pub fn new(area: Rect, buttons: usize) -> Self {
        let body = Rect::from_min_max(
            area.min + MARGIN,
            pos2(area.right() - MARGIN.x, area.bottom()),
        );
        // ウィンドウのまん中に置く。狭ければ、左右のボタンの間に収める。
        let side = BUTTON_SIDE + BUTTON_RADIUS + 14.0;
        let left = body.left() + side;
        let right = body.right() - side - BUTTON_STEP * (buttons - 1) as f32;
        let width = STAND.x.min(right - left);
        let center = body.center().x;
        let center = center.min(right - width / 2.0).max(left + width / 2.0);
        let middle = pos2(center, body.top() + MIDDLE);
        let stand = Rect::from_center_size(middle, vec2(width, STAND.y));
        Self { body, stand }
    }

    /// カセットが入っていく所。
    pub fn hole(&self) -> Pos2 {
        self.stand.center() + vec2(0.0, 3.0)
    }

    /// 右から `index` 番目のボタンのまん中。
    pub fn button(&self, index: usize) -> Pos2 {
        let left = BUTTON_SIDE + BUTTON_STEP * index as f32;
        self.body.right_top() + vec2(-left, MIDDLE)
    }

    /// 本体を描く。`light` は、ランプの色。電源が入っていなければ `None`。
    pub fn draw(&self, ui: &Ui, light: Option<Color32>) {
        let painter = ui.painter();
        // 上の縁は明るく、彫った所の下の縁には光が当たる。
        let shine = Color32::from_white_alpha(34);

        let corner = CornerRadius {
            nw: CORNER,
            ne: CORNER,
            sw: 0,
            se: 0,
        };
        let (top, rest) = self
            .body
            .split_top_bottom_at_y(self.body.top() + f32::from(CORNER));
        // 下の角は丸めないので、縁の線が下に出ないよう、画面の外まで広げる。
        let whole = self.body.with_max_y(self.body.bottom() + 20.0);
        let top = painter.with_clip_rect(top);
        top.rect_filled(whole, corner, BODY[0]);
        gradient(painter, rest, BODY[0], BODY[1]);
        let edge = Stroke::new(1.5, Color32::from_white_alpha(80));
        top.rect_stroke(whole, corner, edge, StrokeKind::Inside);
        // 上下の部品の合わせ目。
        for (y, color) in [
            (13.0, Color32::from_black_alpha(90)),
            (12.0, Color32::from_white_alpha(30)),
        ] {
            let seam = self.body.with_min_y(self.body.bottom() - y);
            painter.rect_filled(seam.with_max_y(seam.top() + 1.0), 0.0, color);
        }

        painter.rect_filled(self.stand.translate(vec2(0.0, 1.5)), 9.0, shine);
        painter.rect_filled(self.stand, 9.0, STAND_COLOR);
        let hole = self.stand.shrink2(HOLE_MARGIN);
        painter.rect_filled(hole, 4.0, Color32::BLACK);
        let floor = hole.shrink2(vec2(6.0, 1.0));
        gradient(
            painter,
            floor.with_min_y(floor.bottom() - 5.0),
            Color32::TRANSPARENT,
            Color32::from_white_alpha(40),
        );
        for side in [-1.0, 1.0] {
            let center = hole.center() + vec2(side * (hole.width() / 2.0 - 14.0), 0.0);
            let pin = Rect::from_center_size(center, vec2(3.0, 11.0));
            painter.rect_filled(pin, 1.0, PIN);
        }

        self.draw_left(ui, shine, light);
    }

    /// ランプ・刻んだ文字・通気口。狭いウィンドウでは、入るものだけを出す。
    fn draw_left(&self, ui: &Ui, shine: Color32, light: Option<Color32>) {
        let painter = ui.painter();
        let fits = |right: f32| right + 12.0 <= self.stand.left();
        let lamp = self.body.left_top() + vec2(LAMP_LEFT, MIDDLE);
        if fits(lamp.x + 15.0) {
            draw_lamp(painter, lamp, light);
        }
        let text = emblem(painter, 13.0);
        let corner = lamp + vec2(16.0, -text.size().y / 2.0);
        if fits(corner.x + text.size().x) {
            let below = corner + vec2(0.0, 1.0);
            painter.galley(below, text.clone(), Color32::from_white_alpha(46));
            painter.galley(corner, text, ENGRAVED);
        }
        let vents = self.body.left_top() + vec2(VENT_LEFT, MIDDLE - 20.0);
        if fits(vents.x + VENT_SIZE.x) {
            for index in 0..VENTS {
                let corner = vents + vec2(0.0, 9.0 * index as f32);
                let vent = Rect::from_min_size(corner, VENT_SIZE);
                painter.rect_filled(vent.translate(vec2(0.0, 1.0)), 2.0, shine);
                painter.rect_filled(vent, 2.0, Color32::from_black_alpha(170));
            }
        }
    }

    /// 電源のまん中。
    pub fn power(&self) -> Pos2 {
        self.body.left_top() + vec2(BUTTON_SIDE, MIDDLE)
    }

    /// 電源ボタン。`is_ready` でなければ、暗くする。押されたら `true`。
    pub fn show_power(&self, ui: &Ui, is_ready: bool, is_on: bool) -> bool {
        let ink = if is_ready { BUTTON_INK } else { OFF };
        let response = push_button(
            ui,
            self.power(),
            Icon::Power,
            ink,
            text!("console.power"),
            is_on,
        );
        is_chosen(response, text!("console.power"), is_on)
    }

    /// 右から `index` 番目の押しボタン。マウスを乗せると、`name` が出る。押されたら `true`。
    /// 電源が入っている（`is_on`）間は、押せない。
    pub fn show_button(&self, ui: &Ui, index: usize, icon: Icon, name: &str, is_on: bool) -> bool {
        let response = push_button(ui, self.button(index), icon, BUTTON_INK, name, false);
        is_chosen(response, name, is_on)
    }
}

/// マウスを乗せたボタンの名前を出し、押されたかを返す。
/// 電源が入ると、画面が暗くなってゲームが始まるので、名前を残さず、押しても何もしない。
fn is_chosen(response: Response, name: &str, is_on: bool) -> bool {
    !is_on && response.on_hover_text(name).clicked()
}

/// 本体の押しボタン。押している間と、`is_down` の間は、沈む。
pub fn push_button(
    ui: &Ui,
    center: Pos2,
    icon: Icon,
    ink: Color32,
    name: &str,
    is_down: bool,
) -> Response {
    let area = Rect::from_center_size(center, Vec2::splat(2.0 * BUTTON_RADIUS));
    // キーボードで選べるようにすると、Enter が、差し込むのとクリックの両方になる。
    let response = ui.interact(area, ui.id().with(name), Sense::CLICK);
    let mut cap = BUTTON;
    if response.hovered() {
        cap = cap.lerp_to_gamma(Color32::WHITE, 0.14);
    }
    let shade = cap.lerp_to_gamma(Color32::BLACK, 0.4);
    let edge = cap.lerp_to_gamma(Color32::WHITE, 0.22);
    let down = |y: f32| center + vec2(0.0, y);
    let is_down = is_down || response.is_pointer_button_down_on();
    let sunk = if is_down { 1.5 } else { 0.0 };
    let painter = ui.painter();
    for (center, radius, color) in [
        (down(1.0), 4.0, Color32::from_white_alpha(34)),
        (down(0.0), 3.5, Color32::from_black_alpha(170)),
        (down(1.5), 1.0, shade),
        (down(sunk - 1.0), 0.5, edge),
        (down(sunk), 0.0, cap),
    ] {
        painter.circle_filled(center, BUTTON_RADIUS + radius, color);
    }
    icon.draw(painter, down(sunk), 7.5, ink);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn console(width: f32, buttons: usize) -> (Rect, Console) {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(width, HEIGHT));
        (area, Console::new(area, buttons))
    }

    #[test]
    fn parts_do_not_overlap_in_any_window() {
        let widths = crate::systems::all().map(|system| system.cartridge_size.0);
        let widest = widths.fold(0.0, f32::max) * crate::shelf::SCALE;
        for width in [crate::MIN_SIZE[0], crate::SIZE[0], 2000.0] {
            for buttons in [crate::shelf::CONSOLE_BUTTONS, crate::menu::BUTTONS] {
                let (area, console) = console(width, buttons);
                assert!(console.body.contains_rect(console.stand), "{width}");
                let last = console.button(buttons - 1);
                assert!(console.stand.right() < last.x - BUTTON_RADIUS - 4.0);
                assert!(console.stand.left() > console.power().x + BUTTON_RADIUS + 4.0);
                // 一番広いカセットが、口に入る。
                assert!(console.stand.width() - 2.0 * HOLE_MARGIN.x > widest);
                for index in 0..buttons {
                    let size = Vec2::splat(2.0 * BUTTON_RADIUS);
                    let button = Rect::from_center_size(console.button(index), size);
                    assert!(area.contains_rect(button), "{width} {index}");
                }
            }
        }
    }

    #[test]
    fn the_hole_is_in_the_middle_when_there_is_room() {
        // 棚とメニューで、カセットの場所が変わらない。
        for buttons in [crate::shelf::CONSOLE_BUTTONS, crate::menu::BUTTONS] {
            let (area, console) = console(crate::SIZE[0], buttons);
            assert_eq!(console.hole().x, area.center().x);
        }
    }
}
