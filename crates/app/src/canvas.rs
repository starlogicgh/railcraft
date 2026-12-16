//! The 2D track plan canvas.

use eframe::egui::{self, Color32, Pos2, Sense, Stroke, Vec2};
use railcraft_core::{Layout, snap::free_connectors};

/// Maps layout millimetres (y up) to screen points (y down).
pub struct View {
    /// Layout point shown at the canvas centre, in mm.
    pub center: [f64; 2],
    /// Screen points per millimetre.
    pub scale: f32,
}

impl Default for View {
    fn default() -> Self {
        Self {
            center: [0.0, 0.0],
            scale: 0.5,
        }
    }
}

impl View {
    fn to_screen(&self, rect: egui::Rect, x: f64, y: f64) -> Pos2 {
        rect.center()
            + Vec2::new(
                (x - self.center[0]) as f32 * self.scale,
                -(y - self.center[1]) as f32 * self.scale,
            )
    }

    fn to_world(&self, rect: egui::Rect, p: Pos2) -> [f64; 2] {
        let d = p - rect.center();
        [
            self.center[0] + (d.x / self.scale) as f64,
            self.center[1] - (d.y / self.scale) as f64,
        ]
    }
}

pub fn show(ui: &mut egui::Ui, view: &mut View, layout: &Layout) {
    let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
    let rect = response.rect;

    // Pan.
    if response.dragged() {
        let d = response.drag_delta();
        view.center[0] -= (d.x / view.scale) as f64;
        view.center[1] += (d.y / view.scale) as f64;
    }

    // Zoom around the cursor.
    if let Some(cursor) = response.hover_pos() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        let factor = ui.input(|i| i.zoom_delta()) * (scroll * 0.002).exp();
        if factor != 1.0 {
            let before = view.to_world(rect, cursor);
            view.scale = (view.scale * factor).clamp(0.02, 20.0);
            let after = view.to_world(rect, cursor);
            view.center[0] += before[0] - after[0];
            view.center[1] += before[1] - after[1];
        }
    }

    painter.rect_filled(rect, 0.0, Color32::from_rgb(28, 32, 36));
    draw_grid(&painter, rect, view);

    let track = Stroke::new((16.5 * view.scale).max(1.5), Color32::from_rgb(170, 175, 180));
    for piece in &layout.pieces {
        let points: Vec<Pos2> = piece
            .geometry
            .centerline(10.0)
            .into_iter()
            .map(|p| {
                let w = piece.pose.transform_point(p);
                view.to_screen(rect, w.x, w.y)
            })
            .collect();
        painter.add(egui::Shape::line(points, track));
    }

    // Open track ends.
    for (_, _, c) in free_connectors(layout) {
        painter.circle_filled(
            view.to_screen(rect, c.pos.x, c.pos.y),
            4.0,
            Color32::from_rgb(230, 160, 40),
        );
    }
}

fn draw_grid(painter: &egui::Painter, rect: egui::Rect, view: &View) {
    // 100 mm grid, thinned out when zoomed far out.
    let mut step = 100.0;
    while step * (view.scale as f64) < 12.0 {
        step *= 10.0;
    }
    let min = view.to_world(rect, rect.left_bottom());
    let max = view.to_world(rect, rect.right_top());
    let stroke = Stroke::new(1.0, Color32::from_rgb(40, 45, 50));

    let mut x = (min[0] / step).floor() * step;
    while x <= max[0] {
        painter.line_segment(
            [view.to_screen(rect, x, min[1]), view.to_screen(rect, x, max[1])],
            stroke,
        );
        x += step;
    }
    let mut y = (min[1] / step).floor() * step;
    while y <= max[1] {
        painter.line_segment(
            [view.to_screen(rect, min[0], y), view.to_screen(rect, max[0], y)],
            stroke,
        );
        y += step;
    }
}
