use cartbox_core_api::Core;
use eframe::egui::emath::GuiRounding;
use eframe::egui::epaint::RectShape;
use eframe::egui::{
    Color32, ColorImage, Context, Painter, Pos2, Rect, Shadow, TextureHandle, TextureOptions, Vec2,
    vec2,
};

use crate::casing;
use crate::scenery::{blurred, draw_backdrop, enlarged};
use crate::widgets::WHOLE;

/// 本体のガラスの中での、画面の角の丸み。
const CORNER: u8 = 3;
/// 背景の光が、1フレームで新しい画面の色に近づく割合。画面が点滅しても、背景まで点滅させない。
const GLOW_SPEED: f32 = 0.15;
/// 止めている間の、画面の明るさと、背景に重ねる黒の濃さ。
const PAUSED_LIGHT: f32 = 160.0;
const PAUSED_SHADE: f32 = 110.0;

/// ゲームの画面の表示用の画像。
#[derive(Default)]
pub struct Screens {
    screen: Option<Screen>,
    /// 画面をぼかした画像。本体を出さないときに、まわりを光らせる。
    glow: Option<(ColorImage, TextureHandle)>,
}

struct Screen {
    image: ColorImage,
    /// 画面に出すときの大きさ。ドットの数とは、違うことがある。
    size: Vec2,
    texture: TextureHandle,
    /// ドットが整数倍にならない大きさで出している。
    is_smoothed: bool,
}

/// 画面の出し方。
pub struct Scene {
    /// 背景か本体を描く範囲。
    pub area: Rect,
    /// 遊んでいる間に、画面を置く範囲。
    pub playing: Rect,
    /// 止めている間に、画面を置く範囲と、そこへ近づいた割合。
    pub paused: (Rect, f32),
    /// まわりの本体の色。画面だけを出すときは `None`。
    pub casing: Option<Color32>,
    /// 本体に書いた文字の濃さ。
    pub engraving: f32,
    /// 電源が入っている。
    pub is_on: bool,
    /// 描いたあとで、全体を縮める割合。縮めなければ1。
    pub scale: f32,
}

/// 描いた画面の場所。
pub struct Shown {
    pub screen: Rect,
    /// 本体の、文字を出す所のまん中。本体が無ければ `None`。
    pub caption: Option<Pos2>,
}

/// 画面とガラスの場所。
struct Layout {
    screen: Rect,
    glass: Rect,
}

impl Screens {
    /// 何も映っていない画面。
    pub fn blank(context: &Context) -> Self {
        const SIZE: [usize; 2] = [240, 160];
        let image = ColorImage::filled(SIZE, Color32::BLACK);
        Self {
            screen: Some(Screen {
                size: vec2(SIZE[0] as f32, SIZE[1] as f32),
                texture: context.load_texture("blank", image.clone(), TextureOptions::NEAREST),
                image,
                is_smoothed: false,
            }),
            ..Self::default()
        }
    }

    pub fn update(&mut self, context: &Context, core: &dyn Core) {
        let frame = core.frame();
        let image = ColorImage::from_rgba_unmultiplied([frame.width, frame.height], frame.pixels);
        self.update_glow(context, &image);
        let size = Vec2::from(frame.shown_size);
        match &mut self.screen {
            Some(screen) => {
                let (shown, options) = displayed(&image, screen.is_smoothed);
                screen.texture.set(shown, options);
                (screen.image, screen.size) = (image, size);
            }
            None => {
                let (shown, options) = displayed(&image, false);
                self.screen = Some(Screen {
                    image,
                    size,
                    texture: context.load_texture("screen", shown, options),
                    is_smoothed: false,
                });
            }
        }
    }

    fn update_glow(&mut self, context: &Context, screen: &ColorImage) {
        let target = blurred(screen);
        let options = TextureOptions::LINEAR;
        match &mut self.glow {
            Some((image, texture)) => {
                for (color, target) in image.pixels.iter_mut().zip(target.pixels) {
                    *color = color.lerp_to_gamma(target, GLOW_SPEED);
                }
                texture.set(image.clone(), options);
            }
            None => {
                let texture = context.load_texture("glow", target.clone(), options);
                self.glow = Some((target, texture));
            }
        }
    }

    /// 画面の大きさ。まだ映っていなければ `None`。
    pub fn shape(&self) -> Option<Vec2> {
        self.screen.as_ref().map(|screen| screen.size)
    }

    /// まわりと画面を描く。
    pub fn draw(&mut self, painter: &Painter, scene: &Scene) -> Shown {
        let density = painter.pixels_per_point();
        let has_casing = scene.casing.is_some();
        let playing = self.layout(scene.playing, density, has_casing);
        if let Some(screen) = &mut self.screen {
            screen.fit(playing.screen.size() * density * scene.scale);
        }

        let (paused_area, amount) = scene.paused;
        // 動かさなくても入るなら、そのままにする。
        let stays = has_casing && casing::fits(playing.glass, paused_area);
        let (mut place, mut glass) = (playing.screen, playing.glass);
        if amount > 0.0 && !stays {
            let paused = self.layout(paused_area, density, has_casing);
            glass = glass.lerp_towards(&paused.glass, amount);
            place = place.lerp_towards(&paused.screen, amount);
        }

        let light = 255.0 + (PAUSED_LIGHT - 255.0) * amount;
        let light = Color32::from_gray(light as u8);
        if let Some(color) = scene.casing {
            casing::draw_body(painter, scene.area, playing.glass, color);
            let engraving = scene.engraving;
            casing::draw_glass(painter, glass, place, color, engraving, scene.is_on);
        } else {
            let glow = self.glow.as_ref().map(|(_, texture)| (texture, WHOLE));
            draw_backdrop(painter, scene.area, glow);
            let shade = Color32::from_black_alpha((PAUSED_SHADE * amount) as u8);
            painter.rect_filled(scene.area, 0.0, shade);
            let shadow = Shadow {
                offset: [0, 0],
                blur: 40,
                spread: 0,
                color: Color32::from_black_alpha(170),
            };
            painter.add(shadow.as_shape(place, 0));
        }
        let corner = if has_casing { CORNER } else { 0 };
        if let Some(screen) = &self.screen {
            let shape = RectShape::filled(place, corner, light);
            painter.add(shape.with_texture(screen.texture.id(), WHOLE));
        }
        if has_casing {
            casing::draw_reflection(painter, glass);
        }
        Shown {
            screen: place,
            caption: has_casing.then(|| casing::caption(glass, place)),
        }
    }

    /// `area` に入る一番大きい大きさで置く。
    /// 本体があるときは、ドットがそろう整数倍にする。画面だけのときは、すき間を作らないことを優先する。
    fn layout(&self, area: Rect, density: f32, has_casing: bool) -> Layout {
        let shape = self.shape().unwrap_or(Vec2::splat(1.0));
        let (scale, glass, center);
        if has_casing {
            scale = integer_scale(shape, casing::room(area), density);
            (glass, center) = casing::place(area, shape * scale);
        } else {
            scale = (area.size() / shape).min_elem();
            (glass, center) = (area, area.center());
        }
        let size = shape * scale;
        let corner = (center - size / 2.0).round_to_pixels(density);
        Layout {
            screen: Rect::from_min_size(corner, size),
            glass,
        }
    }
}

impl Screen {
    /// ディスプレイの `shown` ドットの大きさで出す。
    /// 整数倍にならないときは、ドットの幅がばらつかないように、少しだけなめらかにする。
    fn fit(&mut self, shown: Vec2) {
        let is_uneven = self.is_uneven(shown);
        if self.is_smoothed != is_uneven {
            self.is_smoothed = is_uneven;
            let (image, options) = displayed(&self.image, is_uneven);
            self.texture.set(image, options);
        }
    }

    /// ディスプレイの `shown` ドットの大きさで出すと、1ドットの幅か高さが整数倍にならないか。
    fn is_uneven(&self, shown: Vec2) -> bool {
        let [width, height] = self.image.size;
        let times = shown / vec2(width as f32, height as f32);
        [times.x, times.y]
            .iter()
            .any(|times| (times - times.round()).abs() > 0.01)
    }
}

/// 表示に使う画像と、その広げ方。
fn displayed(image: &ColorImage, is_uneven: bool) -> (ColorImage, TextureOptions) {
    if is_uneven {
        (enlarged(image), TextureOptions::LINEAR)
    } else {
        (image.clone(), TextureOptions::NEAREST)
    }
}

/// `shape` の画面が収まる、一番大きい倍率。ディスプレイの実際のドットで整数倍にする。
fn integer_scale(shape: Vec2, area: Vec2, pixels_per_point: f32) -> f32 {
    let fit = (area / shape).min_elem() * pixels_per_point;
    fit.floor().max(1.0) / pixels_per_point
}

/// 画面だけを出すときに、すき間ができないウィンドウの大きさ。ドットがそろう整数倍にする。
/// `area` に一番近い大きさにし、`largest` より大きくしない。
pub fn window_size(shape: Vec2, area: Vec2, largest: Vec2, pixels_per_point: f32) -> Vec2 {
    let fit = |area: Vec2| (area / shape).min_elem() * pixels_per_point;
    let dots = fit(area).round().min(fit(largest).floor()).max(1.0);
    shape * dots / pixels_per_point
}

/// `shape` の画面。
#[cfg(test)]
pub fn screens(context: &Context, shape: Vec2) -> Screens {
    let size = [shape.x as usize, shape.y as usize];
    let image = ColorImage::filled(size, Color32::RED);
    let texture = context.load_texture("a", image.clone(), TextureOptions::NEAREST);
    Screens {
        screen: Some(Screen {
            image,
            size: shape,
            texture,
            is_smoothed: false,
        }),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: Vec2 = vec2(160.0, 144.0);
    const GBA: Vec2 = vec2(240.0, 160.0);

    #[test]
    fn screens_are_scaled_by_whole_pixels() {
        assert_eq!(integer_scale(GB, vec2(640.0, 576.0), 1.0), 4.0);
        assert_eq!(integer_scale(GB, vec2(639.0, 576.0), 1.0), 3.0);
        // 2倍のディスプレイでは、0.5倍刻みになる。
        assert_eq!(integer_scale(GB, vec2(560.0, 576.0), 2.0), 3.5);
        assert_eq!(integer_scale(GB, vec2(10.0, 10.0), 1.0), 1.0);
    }

    #[test]
    fn the_window_takes_the_shape_of_the_game() {
        let (area, large) = (crate::SIZE.into(), vec2(1440.0, 900.0));
        assert_eq!(window_size(GBA, area, large, 2.0), vec2(840.0, 560.0));
        assert_eq!(window_size(GB, area, large, 2.0), vec2(800.0, 720.0));
        // ディスプレイからはみ出さない。
        assert_eq!(window_size(GB, large, large, 2.0), vec2(960.0, 864.0));
    }

    #[test]
    fn screens_fill_the_area_without_the_casing() {
        let context = Context::default();
        let _ = context.run(Default::default(), |context| {
            for (shape, area) in [
                (GBA, [1440.0, 900.0]),
                (GB, [1440.0, 900.0]),
                (GBA, [840.0, 560.0]),
            ] {
                let area = Rect::from_min_size(Pos2::ZERO, area.into());
                let layout = screens(context, shape).layout(area, 2.0, false);
                let size = layout.screen.size();
                assert!(
                    (size.x - area.width()).abs() < 0.1 || (size.y - area.height()).abs() < 0.1
                );
                assert!((size.x / size.y - shape.x / shape.y).abs() < 0.001);
            }
        });
    }

    #[test]
    fn screens_stay_large_beside_the_menu() {
        let context = Context::default();
        let _ = context.run(Default::default(), |context| {
            // メニューの本体と、差さったカセットを除いた広さ。
            let area = Rect::from_min_size(Pos2::ZERO, vec2(820.0, 640.0));
            for (shape, scale) in [(GB, 4.0), (GBA, 3.0)] {
                let layout = screens(context, shape).layout(area, 2.0, true);
                assert_eq!(layout.screen.size(), shape * scale);
            }
        });
    }

    #[test]
    fn the_shape_does_not_depend_on_the_number_of_dots() {
        let context = Context::default();
        const SHAPE: Vec2 = vec2(320.0, 240.0);
        let mut screens = screens(&context, SHAPE);
        for (width, height, uneven) in [(320, 240, false), (640, 240, true), (640, 480, true)] {
            let screen = screens.screen.as_mut().unwrap();
            screen.image = ColorImage::filled([width, height], Color32::RED);
            assert_eq!(screen.is_uneven(3.0 * SHAPE), uneven, "{width}x{height}");
            assert!(!screen.is_uneven(2.0 * SHAPE));
            assert_eq!(screens.shape(), Some(SHAPE));
        }
    }

    #[test]
    fn dots_are_smoothed_only_when_they_are_uneven() {
        let context = Context::default();
        let mut screens = screens(&context, GBA);
        let _ = context.run(Default::default(), |context| {
            let painter = context.layer_painter(eframe::egui::LayerId::background());
            for (width, height, casing, is_uneven) in [
                (820.0, 740.0, None, true),
                (820.0, 740.0, Some(Color32::RED), false),
                (960.0, 640.0, None, false),
            ] {
                let area = Rect::from_min_size(Pos2::ZERO, vec2(width, height));
                let scene = Scene {
                    area,
                    playing: area,
                    paused: (area, 0.0),
                    casing,
                    engraving: 1.0,
                    is_on: true,
                    scale: 1.0,
                };
                let shown = screens.draw(&painter, &scene);
                assert_eq!(
                    screens.screen.as_ref().unwrap().is_smoothed,
                    is_uneven,
                    "{width}"
                );
                assert!(area.contains_rect(shown.screen));
                assert_eq!(shown.caption.is_some(), casing.is_some());
                // 広げた画像を使っても、画面の形は変わらない。
                assert_eq!(screens.shape(), Some(GBA));
            }
        });
    }
}
