//! ゲームの画面から、カセットのラベルにする範囲を選ぶ画面。

use cartbox_core_api::{Button, Buttons, Frame};
use cartbox_text::text;
use eframe::egui::{
    self, Color32, ColorImage, Context, CursorIcon, Key, Painter, Pos2, Rect, Sense, Stroke,
    StrokeKind, TextureOptions, Vec2, pos2, vec2,
};

use crate::colors::{FAINT, HIGHLIGHT, INK, PANEL, TEXT};
use crate::controls::is_newly_pressed;
use crate::covers::{self, Extended};
use crate::hints::{Cap, Hint};
use crate::mapping::Mapping;
use crate::scenery::{draw_wall, gradient};
use crate::shelf::Cartridge;
use crate::widgets::{WHOLE, draw_text};

const MARGIN: f32 = 28.0;
const TITLE_HEIGHT: f32 = 62.0;
const HINTS_HEIGHT: f32 = 48.0;
/// 右に、カセットの見本を置く幅。
const PREVIEW_WIDTH: f32 = 150.0;
const GAP: f32 = 22.0;
const BUTTON_HEIGHT: f32 = 34.0;
const BUTTON_GAP: f32 = 10.0;
/// 角をつかめる、角からの距離。
const REACH: f32 = 16.0;
/// 角に出す印の、線の長さと太さ。
const HANDLE: Vec2 = vec2(16.0, 5.0);

/// 一番狭くしたときの、一番広いときと比べた幅。
const MIN_WIDTH: f32 = 0.25;
/// 押したままにしてから、続けて動き始めるまでの秒数。
const REPEAT_DELAY: f32 = 0.3;
/// 押したままのときに、1秒で動くドット数。
const SPEED: f32 = 60.0;
/// 1回押したときと、押したままの1秒で、大きさが変わる割合。
const ZOOM_STEP: f32 = 1.05;
const ZOOM_SPEED: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// いまの範囲をラベルにする。
    Done,
    Cancel,
}

/// 選んでいる途中の画面。
pub struct Trim {
    range: Range,
    /// 止めたときのゲームの画面。
    picture: Extended,
    /// 見本に出すカセット。
    cartridge: Cartridge,
    /// 大きく出す、ドットのはっきりしたものと、見本に貼る、なめらかなもの。
    textures: Option<[egui::TextureHandle; 2]>,
    /// 前に読んだボタンと、それを押し続けている秒数。
    /// `None` のときは、次に読んだものを、前から押していたとみなす。
    held: Option<(Buttons, f32)>,
    /// マウスでつかんでいるもの。
    grip: Option<Grip>,
}

/// マウスでつかんだ所。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Grip {
    Inside,
    /// [`CORNERS`] の番号と、マウスから角までのずれ。
    Corner(usize, Vec2),
}

/// 角の、まん中から見た向き。
const CORNERS: [Vec2; 4] = [
    vec2(-1.0, -1.0),
    vec2(1.0, -1.0),
    vec2(-1.0, 1.0),
    vec2(1.0, 1.0),
];

impl Trim {
    /// 1色だけの画面では、始められない。`ratio` は、ラベルの縦横の比。
    pub fn new(frame: Frame<'_>, ratio: f32, cartridge: Cartridge) -> Result<Self, String> {
        let picture = Extended::new(frame, ratio)?;
        Ok(Self {
            range: Range::widest(vec2(picture.width as f32, picture.height as f32), ratio),
            picture,
            cartridge,
            textures: None,
            held: None,
            grip: None,
        })
    }

    /// 範囲を選ぶ、まわりを足した画面。
    pub fn frame(&self) -> Frame<'_> {
        self.picture.frame()
    }

    /// 選んだ範囲。画面のドットで数える。
    pub fn range(&self) -> Rect {
        self.range.area
    }

    /// 画面を出し、したことを返す。`down` は押しているボタンで、後ろにある間は `None`。
    pub fn show(
        &mut self,
        context: &Context,
        down: Option<Buttons>,
        gamepad: Option<&Mapping>,
    ) -> Option<Change> {
        // 決まった間隔で更新するので、続けて描いているときのための `stable_dt` では、実際より短くなる。
        let seconds = context.input(|input| input.unstable_dt).min(0.1);
        let pressed = self.read(down, seconds);
        let clicked = self.draw(context, gamepad);
        if is_newly_pressed(context, Key::Escape) || pressed.is_pressed(Button::South) {
            Some(Change::Cancel)
        } else if pressed.is_pressed(Button::East) || pressed.is_pressed(Button::Start) {
            Some(Change::Done)
        } else {
            clicked
        }
    }

    /// ボタンで範囲を動かし、新しく押されたボタンを返す。
    fn read(&mut self, down: Option<Buttons>, seconds: f32) -> Buttons {
        let held = std::mem::replace(&mut self.held, down.map(|down| (down, 0.0)));
        let (Some(down), Some((before, time))) = (down, held) else {
            return Buttons::default();
        };
        if down == before {
            self.held = Some((down, time + seconds));
        }
        let is_repeating = down == before && time >= REPEAT_DELAY;
        let pressed = down.without(before);
        // 押した瞬間は1ドットだけ動かして、細かく合わせられるようにする。
        let amount = |button, once: f32, repeating: f32| {
            if pressed.is_pressed(button) {
                once
            } else if is_repeating && down.is_pressed(button) {
                repeating
            } else {
                0.0
            }
        };
        let step = |button| amount(button, 1.0, SPEED * seconds);
        self.range.shift(vec2(
            step(Button::Right) - step(Button::Left),
            step(Button::Down) - step(Button::Up),
        ));
        let zoom = |button| amount(button, ZOOM_STEP.ln(), ZOOM_SPEED.ln() * seconds);
        self.range
            .scale((zoom(Button::L1) - zoom(Button::R1)).exp());
        pressed
    }

    /// 画面を描き、クリックされたボタンの働きを返す。
    fn draw(&mut self, context: &Context, gamepad: Option<&Mapping>) -> Option<Change> {
        let frame = self.picture.frame();
        let size = [frame.width, frame.height];
        let textures = self.textures.get_or_insert_with(|| {
            [TextureOptions::NEAREST, TextureOptions::LINEAR].map(|options| {
                let image = ColorImage::from_rgba_unmultiplied(size, frame.pixels);
                context.load_texture("trim", image, options)
            })
        });
        let [texture, label] = textures.clone();
        let panel = egui::CentralPanel::default().frame(egui::Frame::new());
        let response = panel.show(context, |ui| {
            let area = ui.max_rect();
            let painter = ui.painter().clone();
            draw_wall(&painter, area);
            let title = pos2(area.center().x, area.top() + 22.0);
            draw_text(&painter, title, text!("trim.title"), 20.0, TEXT);
            let note = text!("trim.note");
            draw_text(&painter, title + vec2(0.0, 25.0), note, 13.0, FAINT);

            let size = vec2(size[0] as f32, size[1] as f32);
            let places = Places::new(area, size);
            let scale = places.picture.width() / size.x;
            // 画面いっぱいの枠の角も、少し外からつかめるようにする。
            let grip = places.picture.expand(REACH);
            let response = ui.interact(grip, ui.id().with("picture"), Sense::DRAG);
            self.drag(&response, places.picture.min, scale);
            if response.contains_pointer() {
                let (scroll, pinch) =
                    ui.input(|input| (input.smooth_scroll_delta.y, input.zoom_delta()));
                self.range.scale((-scroll / 400.0).exp() / pinch);
            }

            painter.image(texture.id(), places.picture, WHOLE, Color32::WHITE);
            let range = self.range.area * scale;
            let range = range.translate(places.picture.min.to_vec2());
            draw_shade(&painter, places.picture, range);
            let stroke = Stroke::new(2.0, HIGHLIGHT);
            painter.rect_stroke(range, 2.0, stroke, StrokeKind::Outside);
            draw_handles(&painter, range);

            let range = self.range.area;
            let uv = Rect::from_min_max(
                (range.min.to_vec2() / size).to_pos2(),
                (range.max.to_vec2() / size).to_pos2(),
            );
            self.cartridge.set_picture(&label, uv);
            self.cartridge.draw_centered(&painter, places.preview);
            draw_hints(&painter, area, gamepad);

            let mut clicked = None;
            for (place, change, text, fill, ink) in [
                (
                    places.done,
                    Change::Done,
                    text!("trim.done"),
                    HIGHLIGHT,
                    INK,
                ),
                (
                    places.cancel,
                    Change::Cancel,
                    text!("common.cancel"),
                    PANEL,
                    TEXT,
                ),
            ] {
                // キーボードで選べるようにすると、Enter が、決めるのとクリックの両方になる。
                let response = ui.interact(place, ui.id().with(text), Sense::CLICK);
                painter.rect_filled(place, 8.0, fill);
                draw_text(&painter, place.center(), text, 14.0, ink);
                if response.clicked() {
                    clicked = Some(change);
                }
            }
            clicked
        });
        response.inner
    }

    /// マウスで、枠を動かすか、角を引く。`corner` は画面の左上、`scale` は1ドットの大きさ。
    fn drag(&mut self, response: &egui::Response, corner: Pos2, scale: f32) {
        let on_screen = |point: Pos2| corner + point.to_vec2() * scale;
        let grip_at = |position: Pos2| {
            let corners = CORNERS.iter().enumerate();
            corners
                .map(|(index, side)| (index, on_screen(self.range.corner(*side)) - position))
                .find(|(_, away)| away.x.abs().max(away.y.abs()) <= REACH)
                .map_or(Grip::Inside, |(index, away)| Grip::Corner(index, away))
        };
        if response.drag_started() {
            // 動き始めたと分かるまでに、少し進んでいる。押した所から数える。
            let origin = response.ctx.input(|input| input.pointer.press_origin());
            self.grip = origin.map(grip_at);
        }
        if let Some(position) = response.hover_pos().or(response.interact_pointer_pos()) {
            response
                .ctx
                .set_cursor_icon(match self.grip.unwrap_or_else(|| grip_at(position)) {
                    Grip::Corner(0 | 3, _) => CursorIcon::ResizeNwSe,
                    Grip::Corner(..) => CursorIcon::ResizeNeSw,
                    Grip::Inside if self.grip.is_some() => CursorIcon::Grabbing,
                    Grip::Inside => CursorIcon::Grab,
                });
        }
        if response.dragged() {
            match (self.grip, response.interact_pointer_pos()) {
                (Some(Grip::Corner(index, away)), Some(position)) => {
                    let to = (position + away - corner) / scale;
                    self.range.pull(CORNERS[index], to.to_pos2());
                }
                (Some(Grip::Inside), _) => self.range.shift(response.drag_delta() / scale),
                _ => {}
            }
        }
        if response.drag_stopped() {
            self.grip = None;
        }
    }
}

/// 選んでいる範囲。いつも画面の中にあり、縦横の比は変わらない。
struct Range {
    area: Rect,
    screen: Vec2,
    ratio: f32,
}

impl Range {
    /// 入るうちで一番広い範囲を、まん中に置く。
    fn widest(screen: Vec2, ratio: f32) -> Self {
        let center = (screen / 2.0).to_pos2();
        Self {
            area: Rect::from_center_size(center, covers::widest(screen, ratio)),
            screen,
            ratio,
        }
    }

    fn shift(&mut self, by: Vec2) {
        self.place(self.area.center() + by, self.area.width());
    }

    /// まん中を動かさずに、大きさを変える。
    fn scale(&mut self, by: f32) {
        self.place(self.area.center(), self.area.width() * by);
    }

    fn corner(&self, side: Vec2) -> Pos2 {
        self.area.center() + side * self.area.size() / 2.0
    }

    /// `side` の角を `to` のあたりへ動かす。向かいの角は動かさない。
    fn pull(&mut self, side: Vec2, to: Pos2) {
        let fixed = self.corner(-side);
        let length = (to - fixed) * side;
        // 向かいの角から、その向きの画面の端まで。
        let space = vec2(
            if side.x > 0.0 {
                self.screen.x - fixed.x
            } else {
                fixed.x
            },
            if side.y > 0.0 {
                self.screen.y - fixed.y
            } else {
                fixed.y
            },
        );
        let narrowest = MIN_WIDTH * covers::widest(self.screen, self.ratio).x;
        let width = length.x.max(length.y * self.ratio);
        let width = width
            .min(covers::widest(space, self.ratio).x)
            .max(narrowest);
        let size = vec2(width, width / self.ratio);
        self.place(fixed + side * size / 2.0, width);
    }

    fn place(&mut self, center: Pos2, width: f32) {
        let widest = covers::widest(self.screen, self.ratio);
        let width = width.clamp(MIN_WIDTH * widest.x, widest.x);
        let half = vec2(width, width / self.ratio) / 2.0;
        // 計算の誤差で、下限が上限を超えることがある。
        let keep = |value: f32, half: f32, size: f32| value.min(size - half).max(half);
        let center = pos2(
            keep(center.x, half.x, self.screen.x),
            keep(center.y, half.y, self.screen.y),
        );
        self.area = Rect::from_center_size(center, 2.0 * half);
    }
}

/// ものの位置。
struct Places {
    picture: Rect,
    preview: Rect,
    done: Rect,
    cancel: Rect,
}

impl Places {
    /// `size` は、ゲームの画面の大きさ。
    fn new(area: Rect, size: Vec2) -> Self {
        let body = area
            .shrink2(vec2(MARGIN, 0.0))
            .with_min_y(area.top() + TITLE_HEIGHT)
            .with_max_y(area.bottom() - HINTS_HEIGHT);
        let space = vec2(body.width() - PREVIEW_WIDTH - GAP, body.height());
        let size = size * (space.x / size.x).min(space.y / size.y);
        // 絵と見本を合わせて、まん中に置く。
        let left = body.center().x - (size.x + GAP + PREVIEW_WIDTH) / 2.0;
        let picture = Rect::from_min_size(pos2(left, body.center().y - size.y / 2.0), size);
        let side = Rect::from_min_size(
            pos2(picture.right() + GAP, body.top()),
            vec2(PREVIEW_WIDTH, body.height()),
        );
        // ボタンは、見本の下に置く。広いウィンドウでも、離れすぎないようにする。
        let buttons = 2.0 * BUTTON_HEIGHT + BUTTON_GAP;
        let height = side.height().min(200.0 + buttons);
        let side = Rect::from_center_size(side.center(), vec2(side.width(), height));
        let button = |bottom: f32| {
            let bottom = side.bottom() - bottom;
            side.with_max_y(bottom).with_min_y(bottom - BUTTON_HEIGHT)
        };
        Self {
            picture,
            preview: side.with_max_y(side.bottom() - buttons),
            done: button(BUTTON_HEIGHT + BUTTON_GAP),
            cancel: button(0.0),
        }
    }
}

/// `picture` のうち、`range` の外を暗くする。
fn draw_shade(painter: &Painter, picture: Rect, range: Rect) {
    for area in [
        picture.with_max_y(range.top()),
        picture.with_min_y(range.bottom()),
        range.with_min_x(picture.left()).with_max_x(range.left()),
        range.with_min_x(range.right()).with_max_x(picture.right()),
    ] {
        if area.is_positive() {
            // 縁をぼかさない描き方にして、継ぎ目に線が出ないようにする。
            let shade = Color32::from_black_alpha(170);
            gradient(painter, area, shade, shade);
        }
    }
}

/// 角をつかめることが分かる、かぎ形の印。
fn draw_handles(painter: &Painter, range: Rect) {
    for side in CORNERS {
        let corner = range.center() + side * (range.size() / 2.0 + Vec2::splat(1.0));
        for size in [HANDLE, vec2(HANDLE.y, HANDLE.x)] {
            let center = corner - side * (size - Vec2::splat(HANDLE.y)) / 2.0;
            painter.rect_filled(Rect::from_center_size(center, size), 1.5, HIGHLIGHT);
        }
    }
}

fn draw_hints(painter: &Painter, area: Rect, gamepad: Option<&Mapping>) {
    let cap = |button, key| Cap::of(button, key, gamepad);
    let caps = [
        (
            vec![cap(Button::Up, text!("trim.arrows"))],
            text!("trim.move"),
        ),
        (
            vec![cap(Button::L1, "A"), cap(Button::R1, "S")],
            text!("trim.resize"),
        ),
        (vec![cap(Button::East, "Enter")], text!("trim.done")),
        (vec![cap(Button::South, "Esc")], text!("common.cancel")),
    ];
    let hints = caps.each_ref().map(|(caps, text)| Hint { caps, text });
    let widths = hints.each_ref().map(|hint| hint.width(painter));
    let used: f32 = widths.iter().sum();
    let gaps = (hints.len() - 1) as f32;
    let gap = ((area.width() - 24.0 - used) / gaps).min(26.0);
    let left = area.center().x - (used + gap * gaps) / 2.0;
    let mut left = pos2(left, area.bottom() - HINTS_HEIGHT / 2.0);
    for (hint, width) in hints.iter().zip(widths) {
        hint.draw(painter, left, FAINT);
        left.x += width + gap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput};

    const SCREEN: Vec2 = vec2(240.0, 160.0);

    fn range() -> Range {
        Range::widest(SCREEN, 2.0)
    }

    #[test]
    fn the_range_stays_in_the_screen() {
        let mut range = range();
        let screen = Rect::from_min_size(Pos2::ZERO, SCREEN).expand(0.01);
        for (shift, scale) in [
            (vec2(0.0, 5.0), 1.0),
            (vec2(500.0, 500.0), 1.0),
            (Vec2::ZERO, 0.5),
            (vec2(-500.0, -500.0), 1.0),
            (Vec2::ZERO, 100.0),
            (vec2(7.0, 7.0), 0.001),
            (vec2(500.0, 0.0), 1.3),
        ] {
            range.shift(shift);
            range.scale(scale);
            assert!(screen.contains_rect(range.area), "{:?}", range.area);
            assert!((range.area.aspect_ratio() - 2.0).abs() < 0.01);
        }
        range.scale(100.0);
        assert_eq!(range.area.size(), vec2(240.0, 120.0));
        range.scale(0.001);
        assert_eq!(range.area.size(), vec2(60.0, 30.0));
    }

    #[test]
    fn pulling_a_corner_keeps_the_opposite_one() {
        for side in CORNERS {
            let mut range = range();
            range.scale(0.5);
            let fixed = range.corner(-side);
            let is_kept = |range: &Range| (range.corner(-side) - fixed).length() < 0.01;
            range.pull(side, range.corner(side) + side * 10.0);
            assert!(is_kept(&range) && range.area.width() > 120.0, "{side:?}");
            // 反対側まで引いても、裏返らない。
            range.pull(side, fixed - side * 50.0);
            assert!(is_kept(&range), "{side:?}");
            assert_eq!(range.area.width().round(), 60.0);
            // 画面の外までは広がらない。
            range.pull(side, fixed + side * 500.0);
            assert!(is_kept(&range), "{side:?}");
            let screen = Rect::from_min_size(Pos2::ZERO, SCREEN).expand(0.01);
            assert!(screen.contains_rect(range.area), "{side:?}");
        }
    }

    /// ゲームボーイの画面から選び始める。
    fn trim() -> Trim {
        let pixels: Vec<u8> = (0..160 * 144 * 4)
            .map(|index| (index % 251) as u8)
            .collect();
        let frame = Frame::square(160, 144, &pixels);
        let shelf = crate::shelf::Shelf::default();
        shelf.trim(std::path::Path::new("a.gb"), frame).unwrap()
    }

    #[test]
    fn held_buttons_move_the_range_at_a_constant_speed() {
        let mut trim = trim();
        trim.range.scale(0.3);
        let context = Context::default();
        let mut updates = 0;
        // 棚と同じ、ゆっくりした間隔で更新する。
        let interval = crate::SHELF_INTERVAL.as_secs_f64();
        let mut hold = |trim: &mut Trim, buttons: &[Button], count: i32| {
            for _ in 0..count {
                let raw = RawInput {
                    time: Some(f64::from(updates) * interval),
                    ..Default::default()
                };
                updates += 1;
                let down = Buttons::from_iter(buttons.iter().copied());
                let _ = context.run(raw, |context| {
                    trim.show(context, Some(down), None);
                });
            }
        };
        hold(&mut trim, &[], 1);
        // 動き始めるまで待ってから、測る。
        hold(&mut trim, &[Button::Right], 12);
        let before = trim.range();
        hold(&mut trim, &[Button::Right], 10);
        let moved = trim.range().left() - before.left();
        let expected = SPEED * 10.0 * interval as f32;
        assert!((moved - expected).abs() < 0.1, "{moved} {expected}");
    }

    #[test]
    fn the_range_can_be_chosen_with_the_mouse() {
        let mut trim = trim();
        let context = Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(820.0, 740.0));
        let places = Places::new(screen, vec2(160.0, 144.0));
        let scale = places.picture.width() / 160.0;
        let update = |trim: &mut Trim, position: Pos2, pressed: Option<bool>| {
            let mut events = vec![Event::PointerMoved(position)];
            events.extend(pressed.map(|pressed| Event::PointerButton {
                pos: position,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }));
            let raw = RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let mut change = None;
            let _ = context.run(raw, |context| {
                change = trim.show(context, Some(Buttons::default()), None);
            });
            change
        };
        let drag = |trim: &mut Trim, from: Pos2, by: Vec2| {
            update(trim, from, None);
            update(trim, from, Some(true));
            for step in 1..=4 {
                update(trim, from + by * step as f32 / 4.0, None);
            }
            update(trim, from + by, Some(false));
        };
        let on_screen = |point: Pos2| places.picture.min + point.to_vec2() * scale;

        let before = trim.range();
        // 右下の角を、左上へ引く。
        drag(&mut trim, on_screen(before.max), vec2(-80.0, -80.0) * scale);
        let small = trim.range();
        assert!((small.min - before.min).length() < 0.1);
        assert!(
            (small.width() - (before.width() - 72.0)).abs() < 10.0,
            "{small:?}"
        );
        // まん中をつかんで動かす。
        let by = vec2(20.0, 10.0);
        drag(&mut trim, on_screen(small.center()), by * scale);
        let moved = trim.range();
        assert!((moved.min - small.min - by).length() < 0.1, "{moved:?}");
        assert!((moved.width() - small.width()).abs() < 0.01);

        for (place, change) in [(places.done, Change::Done), (places.cancel, Change::Cancel)] {
            assert_eq!(update(&mut trim, place.center(), Some(true)), None);
            assert_eq!(update(&mut trim, place.center(), Some(false)), Some(change));
        }
    }

    #[test]
    fn everything_fits_in_the_smallest_window() {
        let area = Rect::from_min_size(Pos2::ZERO, crate::MIN_SIZE.into());
        for size in [vec2(315.0, 160.0), vec2(160.0, 144.0)] {
            let places = Places::new(area, size);
            let all = [places.picture, places.preview, places.done, places.cancel];
            for (index, place) in all.iter().enumerate() {
                assert!(area.contains_rect(*place));
                assert!(
                    all[..index]
                        .iter()
                        .all(|other| !other.shrink(0.1).intersects(*place))
                );
            }
            // ゲームボーイのカセットが入る。
            assert!(places.preview.height() >= 165.0);
            assert!(places.picture.width() > 200.0);
        }
    }
}
