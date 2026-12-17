//! Small vector icons, drawn with the painter so they stay crisp at any
//! scale and don't depend on which glyphs a font happens to have.

use crate::theme;
use eframe::egui::{self, Color32, Pos2, Rect, Response, Sense, Shape, Stroke, Vec2, pos2, vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Select,
    Rect,
    Polygon,
    Line,
    Text,
    Library,
    Properties,
    Heights,
    Layers,
    Blocks,
    Turnout,
    Parts,
    Bench,
    Module,
    Board,
    Close,
    Eye,
    EyeOff,
    Lock,
    Unlock,
    Plus,
    Up,
    Down,
    Trash,
    Flip,
}

/// Paint `icon` into `rect`, designed on a 16×16 grid.
pub fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width().min(rect.height()) / 16.0;
    let o = rect.center() - vec2(8.0, 8.0) * s;
    let p = |x: f32, y: f32| -> Pos2 { o + vec2(x, y) * s };
    let stroke = Stroke::new(1.4 * s.max(1.0), color);
    let line = |pts: &[(f32, f32)]| Shape::line(pts.iter().map(|&(x, y)| p(x, y)).collect(), stroke);
    let closed = |pts: &[(f32, f32)]| Shape::closed_line(pts.iter().map(|&(x, y)| p(x, y)).collect(), stroke);
    let mut shapes = Vec::new();
    match icon {
        Icon::Select => {
            let pts = [
                (4.0, 2.0),
                (4.0, 13.5),
                (7.0, 10.8),
                (9.3, 15.0),
                (11.0, 14.2),
                (8.8, 10.0),
                (12.6, 9.8),
            ];
            shapes.push(Shape::convex_polygon(
                pts.iter().map(|&(x, y)| p(x, y)).collect(),
                color.gamma_multiply(0.25),
                stroke,
            ));
        }
        Icon::Rect => shapes.push(closed(&[(2.5, 4.0), (13.5, 4.0), (13.5, 12.0), (2.5, 12.0)])),
        Icon::Board => {
            // A plank at an angle, with its grain.
            shapes.push(closed(&[(2.0, 11.0), (11.0, 2.0), (14.0, 5.0), (5.0, 14.0)]));
            shapes.push(line(&[(5.0, 10.0), (10.0, 5.0)]));
        }
        Icon::Module => {
            // A board seen from above, with a leg in each corner.
            shapes.push(closed(&[(1.5, 3.5), (14.5, 3.5), (14.5, 12.5), (1.5, 12.5)]));
            for (x, y) in [(3.5, 5.5), (12.5, 5.5), (3.5, 10.5), (12.5, 10.5)] {
                shapes.push(Shape::rect_filled(
                    Rect::from_center_size(p(x, y), vec2(2.2, 2.2) * s),
                    0.0,
                    color,
                ));
            }
        }
        Icon::Polygon => shapes.push(closed(&[
            (8.0, 2.5),
            (13.8, 6.6),
            (11.6, 13.5),
            (4.4, 13.5),
            (2.2, 6.6),
        ])),
        Icon::Line => shapes.push(line(&[(2.0, 12.5), (6.0, 5.0), (10.0, 11.0), (14.0, 3.5)])),
        Icon::Text => {
            shapes.push(line(&[(3.0, 3.0), (13.0, 3.0)]));
            shapes.push(line(&[(8.0, 3.0), (8.0, 13.5)]));
            shapes.push(line(&[(6.0, 13.5), (10.0, 13.5)]));
        }
        Icon::Library => {
            // A piece of track: two rails on three sleepers.
            for y in [3.5, 8.0, 12.5] {
                shapes.push(line(&[(3.5, y), (12.5, y)]));
            }
            shapes.push(line(&[(6.0, 1.5), (6.0, 14.5)]));
            shapes.push(line(&[(10.0, 1.5), (10.0, 14.5)]));
        }
        Icon::Properties => {
            for (y, knob) in [(4.0, 10.5), (8.0, 5.0), (12.0, 9.0)] {
                shapes.push(line(&[(2.0, y), (14.0, y)]));
                shapes.push(Shape::circle_filled(p(knob, y), 1.9 * s, color));
            }
        }
        Icon::Heights => {
            shapes.push(line(&[(1.5, 13.0), (5.0, 13.0), (10.5, 5.0), (14.5, 5.0)]));
            shapes.push(line(&[(1.5, 14.8), (14.5, 14.8)]));
            shapes.push(line(&[(12.5, 1.5), (12.5, 4.0)]));
        }
        Icon::Layers => {
            shapes.push(closed(&[(8.0, 2.0), (14.5, 5.5), (8.0, 9.0), (1.5, 5.5)]));
            shapes.push(line(&[(1.5, 8.5), (8.0, 12.0), (14.5, 8.5)]));
            shapes.push(line(&[(1.5, 11.5), (8.0, 15.0), (14.5, 11.5)]));
        }
        Icon::Blocks => {
            // Track divided into sections.
            shapes.push(line(&[(1.5, 8.0), (14.5, 8.0)]));
            for x in [1.5, 6.0, 10.5, 14.5] {
                shapes.push(line(&[(x, 5.0), (x, 11.0)]));
            }
            shapes.push(Shape::rect_filled(
                Rect::from_min_max(p(6.0, 6.5), p(10.5, 9.5)),
                0.0,
                color.gamma_multiply(0.5),
            ));
        }
        Icon::Turnout => {
            // A straight track and a branch leaving it.
            shapes.push(line(&[(1.5, 12.0), (14.5, 12.0)]));
            shapes.push(line(&[(1.5, 12.0), (6.5, 11.2), (10.5, 8.6), (14.5, 4.5)]));
        }
        Icon::Parts => {
            for y in [4.0, 8.0, 12.0] {
                shapes.push(Shape::circle_filled(p(3.0, y), 1.2 * s, color));
                shapes.push(line(&[(6.0, y), (14.0, y)]));
            }
        }
        Icon::Bench => {
            shapes.push(closed(&[(1.5, 4.0), (14.5, 4.0), (14.5, 6.5), (1.5, 6.5)]));
            shapes.push(line(&[(3.5, 6.5), (3.5, 14.5)]));
            shapes.push(line(&[(12.5, 6.5), (12.5, 14.5)]));
            shapes.push(line(&[(3.5, 10.5), (12.5, 10.5)]));
        }
        Icon::Close => {
            shapes.push(line(&[(4.0, 4.0), (12.0, 12.0)]));
            shapes.push(line(&[(12.0, 4.0), (4.0, 12.0)]));
        }
        Icon::Eye | Icon::EyeOff => {
            let lens: Vec<(f32, f32)> = (0..=16)
                .map(|i| {
                    let t = i as f32 / 16.0 * std::f32::consts::TAU;
                    (8.0 + 6.5 * t.cos(), 8.0 + 3.8 * t.sin())
                })
                .collect();
            shapes.push(closed(&lens));
            if icon == Icon::Eye {
                shapes.push(Shape::circle_filled(p(8.0, 8.0), 2.0 * s, color));
            } else {
                shapes.push(line(&[(2.5, 13.5), (13.5, 2.5)]));
            }
        }
        Icon::Lock | Icon::Unlock => {
            shapes.push(Shape::rect_filled(
                Rect::from_min_max(p(3.5, 7.5), p(12.5, 14.0)),
                1.5 * s,
                color,
            ));
            let lift = if icon == Icon::Unlock { -2.0 } else { 0.0 };
            let arc: Vec<(f32, f32)> = (0..=10)
                .map(|i| {
                    let t = std::f32::consts::PI * i as f32 / 10.0;
                    (8.0 - 3.0 * t.cos(), 5.0 + lift - 3.0 * t.sin())
                })
                .collect();
            let mut shackle = vec![(5.0, 7.5)];
            shackle.extend(arc);
            shackle.push((11.0, if icon == Icon::Unlock { 5.0 } else { 7.5 }));
            shapes.push(line(&shackle));
        }
        Icon::Plus => {
            shapes.push(line(&[(8.0, 3.0), (8.0, 13.0)]));
            shapes.push(line(&[(3.0, 8.0), (13.0, 8.0)]));
        }
        Icon::Up => shapes.push(line(&[(3.5, 10.5), (8.0, 5.5), (12.5, 10.5)])),
        Icon::Down => shapes.push(line(&[(3.5, 5.5), (8.0, 10.5), (12.5, 5.5)])),
        Icon::Trash => {
            shapes.push(line(&[(2.5, 4.0), (13.5, 4.0)]));
            shapes.push(line(&[(6.0, 4.0), (6.5, 2.0), (9.5, 2.0), (10.0, 4.0)]));
            shapes.push(closed(&[(4.0, 4.0), (12.0, 4.0), (11.2, 14.5), (4.8, 14.5)]));
        }
        Icon::Flip => {
            shapes.push(line(&[(8.0, 1.5), (8.0, 14.5)]));
            shapes.push(closed(&[(6.0, 3.5), (6.0, 12.5), (1.5, 12.5)]));
            shapes.push(Shape::convex_polygon(
                vec![p(10.0, 3.5), p(14.5, 12.5), p(10.0, 12.5)],
                color.gamma_multiply(0.4),
                stroke,
            ));
        }
    }
    painter.extend(shapes);
}

/// A square icon button. `selected` draws it as pressed (an active tool or
/// an open panel).
pub fn button(ui: &mut egui::Ui, icon: Icon, selected: bool, size: f32, tooltip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let response = response.on_hover_text(tooltip);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if selected {
            painter.rect_filled(rect, 4.0, theme::active_bg());
        } else if response.hovered() {
            painter.rect_filled(rect, 4.0, theme::hover_bg());
        }
        let color = if selected {
            theme::accent()
        } else if response.hovered() {
            crate::theme::strong()
        } else {
            theme::text()
        };
        let inner = Rect::from_center_size(rect.center(), Vec2::splat((size * 0.58).round()));
        paint(painter, inner, icon, color);
    }
    response
}

/// A small icon button for list rows (eye, lock, and the like).
pub fn small(ui: &mut egui::Ui, icon: Icon, color: Color32, tooltip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
    let response = response.on_hover_text(tooltip);
    if response.hovered() {
        ui.painter().rect_filled(rect, 3.0, theme::hover_bg());
    }
    let inner = Rect::from_center_size(rect.center(), vec2(13.0, 13.0));
    paint(ui.painter(), inner, icon, color);
    response
}

/// An icon followed by a label, as a compact flat button.
pub fn labeled(ui: &mut egui::Ui, icon: Icon, label: &str, enabled: bool, tooltip: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        egui::FontId::proportional(12.5),
        Color32::PLACEHOLDER,
    );
    let size = vec2(16.0 + 6.0 + galley.size().x + 14.0, 22.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let response = response.on_hover_text(tooltip);
    let color = if !enabled {
        theme::text_weak().gamma_multiply(0.6)
    } else if response.hovered() {
        crate::theme::strong()
    } else {
        theme::text()
    };
    if enabled && response.hovered() {
        ui.painter().rect_filled(rect, 4.0, theme::hover_bg());
    }
    let icon_rect = Rect::from_min_size(pos2(rect.left() + 7.0, rect.center().y - 7.0), vec2(14.0, 14.0));
    paint(ui.painter(), icon_rect, icon, color);
    ui.painter().galley(
        pos2(icon_rect.right() + 6.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    response
}
