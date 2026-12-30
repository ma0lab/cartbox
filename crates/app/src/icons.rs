//! 文字の代わりに出す、線で描いた絵。

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Gamepad,
    Folder,
    /// ノートパソコン。
    Computer,
    Clock,
    Play,
    Power,
    Sound,
    Screen,
    Cartridge,
    Settings,
    /// 経線と緯線のある球。
    Globe,
    /// 点と線を並べたもの。
    Log,
    /// 受け皿に入れる矢印。
    Add,
    Back,
    Search,
    /// 小さな四角を並べたもの。
    Cards,
    /// 横の棒を並べたもの。
    Rows,
    /// 下向きの三角。
    Down,
    Close,
}

impl Icon {
    /// `center` をまん中に、`radius` くらいの大きさで描く。
    pub fn draw(self, painter: &Painter, center: Pos2, radius: f32, color: Color32) {
        let stroke = Stroke::new((radius * 0.17).max(1.4), color);
        let at = |[x, y]: [f32; 2]| center + vec2(x, y) * radius;
        let line = |points: &[[f32; 2]]| {
            painter.line(points.iter().copied().map(at).collect(), stroke);
        };
        let fill = |points: &[[f32; 2]]| {
            let points = points.iter().copied().map(at).collect();
            painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
        };
        match self {
            Self::Gamepad => {
                let body = Rect::from_center_size(center, vec2(2.3, 1.45) * radius);
                painter.rect_stroke(body, radius * 0.68, stroke, StrokeKind::Middle);
                line(&[[-0.85, 0.0], [-0.25, 0.0]]);
                line(&[[-0.55, -0.3], [-0.55, 0.3]]);
                for button in [[0.4, 0.17], [0.72, -0.17]] {
                    painter.circle_filled(at(button), radius * 0.15, color);
                }
            }
            Self::Folder => {
                let outline = [
                    [-1.0, -0.7],
                    [-0.25, -0.7],
                    [0.0, -0.4],
                    [1.0, -0.4],
                    [1.0, 0.75],
                    [-1.0, 0.75],
                ];
                painter.add(Shape::closed_line(outline.map(at).to_vec(), stroke));
            }
            Self::Computer => {
                let screen = Rect::from_center_size(at([0.0, -0.18]), vec2(2.18, 1.36) * radius);
                painter.rect_stroke(screen, radius * 0.18, stroke, StrokeKind::Middle);
                line(&[[-1.45, 0.82], [1.45, 0.82]]);
            }
            Self::Clock => {
                painter.circle_stroke(center, radius, stroke);
                line(&[[0.0, -0.55], [0.0, 0.0], [0.42, 0.25]]);
            }
            Self::Play => fill(&[[-0.6, -0.85], [0.9, 0.0], [-0.6, 0.85]]),
            Self::Power => {
                // 上が開いた輪と、そこから下りる線。
                const OPENING: f32 = 1.24;
                let from = (OPENING - std::f32::consts::PI) / 2.0;
                let step = (std::f32::consts::TAU - OPENING) / 24.0;
                let ring = (0..=24).map(|index| {
                    let direction = Vec2::angled(from + step * index as f32);
                    center + direction * 0.85 * radius
                });
                painter.line(ring.collect(), stroke);
                line(&[[0.0, -1.05], [0.0, -0.15]]);
            }
            Self::Screen => {
                // 画面と、その台。
                let body = Rect::from_center_size(at([0.0, -0.2]), vec2(2.2, 1.45) * radius);
                painter.rect_stroke(body, radius * 0.25, stroke, StrokeKind::Middle);
                line(&[[-0.5, 1.0], [0.5, 1.0]]);
            }
            Self::Cartridge => {
                let body = Rect::from_center_size(center, vec2(1.7, 2.1) * radius);
                painter.rect_stroke(body, radius * 0.25, stroke, StrokeKind::Middle);
                let label = Rect::from_center_size(at([0.0, -0.25]), vec2(0.8, 0.6) * radius);
                painter.rect_stroke(label, 0.0, stroke, StrokeKind::Middle);
            }
            Self::Settings => {
                // 2本のつまみ。
                for (y, knob) in [(-0.55, 0.4), (0.55, -0.4)] {
                    line(&[[-1.0, y], [knob - 0.32, y]]);
                    line(&[[knob + 0.32, y], [1.0, y]]);
                    painter.circle_stroke(at([knob, y]), radius * 0.32, stroke);
                }
            }
            Self::Globe => {
                painter.circle_stroke(center, radius, stroke);
                line(&[[-1.0, 0.0], [1.0, 0.0]]);
                for width in [-0.45, 0.45] {
                    let points = (0..=16).map(|index| {
                        let angle = std::f32::consts::PI * index as f32 / 16.0;
                        at([width * angle.sin(), -angle.cos()])
                    });
                    painter.line(points.collect(), stroke);
                }
            }
            Self::Log => {
                for y in [-0.7, 0.0, 0.7] {
                    line(&[[-0.4, y], [1.0, y]]);
                    painter.circle_filled(at([-0.95, y]), radius * 0.13, color);
                }
            }
            Self::Add => {
                line(&[[0.0, -1.0], [0.0, 0.3]]);
                line(&[[-0.45, -0.15], [0.0, 0.3], [0.45, -0.15]]);
                line(&[[-0.95, 0.3], [-0.95, 0.85], [0.95, 0.85], [0.95, 0.3]]);
            }
            Self::Back => {
                line(&[[0.95, 0.0], [-0.9, 0.0]]);
                line(&[[-0.25, -0.65], [-0.9, 0.0], [-0.25, 0.65]]);
            }
            Self::Search => {
                painter.circle_stroke(at([-0.2, -0.2]), radius * 0.68, stroke);
                line(&[[0.3, 0.3], [0.95, 0.95]]);
            }
            Self::Cards => {
                for (x, y) in [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)] {
                    let area = Rect::from_center_size(at([x, y]), Vec2::splat(0.8 * radius));
                    painter.rect_filled(area, 0.2 * radius, color);
                }
            }
            Self::Rows => {
                for y in [-0.68, 0.0, 0.68] {
                    let area = Rect::from_center_size(at([0.0, y]), vec2(1.9, 0.42) * radius);
                    painter.rect_filled(area, 0.2 * radius, color);
                }
            }
            Self::Down => fill(&[[-0.9, -0.45], [0.9, -0.45], [0.0, 0.55]]),
            Self::Close => {
                line(&[[-0.7, -0.7], [0.7, 0.7]]);
                line(&[[0.7, -0.7], [-0.7, 0.7]]);
            }
            Self::Sound => {
                // へこみのある形は塗れないので、2つに分ける。
                fill(&[[-1.0, -0.35], [-0.5, -0.35], [-0.5, 0.35], [-1.0, 0.35]]);
                fill(&[[-0.55, -0.35], [0.0, -0.85], [0.0, 0.85], [-0.55, 0.35]]);
                for reach in [0.45, 0.85] {
                    let wave = [-6, -4, -2, 0, 2, 4, 6].map(|step| {
                        let angle = step as f32 * 0.13;
                        [reach * angle.cos(), 1.15 * reach * angle.sin()]
                    });
                    line(&wave);
                }
            }
        }
    }
}
