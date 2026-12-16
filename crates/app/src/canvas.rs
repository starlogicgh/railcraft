//! The 2D track plan canvas.

use eframe::egui::{self, Color32, Pos2, Sense, Stroke, Vec2};
use railcraft_core::{Layout, PieceId, glam::DVec2, snap::free_connectors};

const BACKGROUND: Color32 = Color32::from_rgb(28, 32, 36);
const GRID: Color32 = Color32::from_rgb(40, 45, 50);
const BED: Color32 = Color32::from_rgb(72, 78, 86);
const BED_HOVER: Color32 = Color32::from_rgb(96, 104, 114);
const BED_SELECTED: Color32 = Color32::from_rgb(45, 115, 200);
const RAIL: Color32 = Color32::from_rgb(205, 208, 212);
const JOINT: Color32 = Color32::from_rgb(18, 20, 22);
const OPEN_END: Color32 = Color32::from_rgb(230, 160, 40);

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
    fn to_screen(&self, rect: egui::Rect, p: DVec2) -> Pos2 {
        rect.center()
            + Vec2::new(
                (p.x - self.center[0]) as f32 * self.scale,
                -(p.y - self.center[1]) as f32 * self.scale,
            )
    }

    fn to_world(&self, rect: egui::Rect, p: Pos2) -> DVec2 {
        let d = p - rect.center();
        DVec2::new(
            self.center[0] + (d.x / self.scale) as f64,
            self.center[1] - (d.y / self.scale) as f64,
        )
    }
}

pub fn show(ui: &mut egui::Ui, view: &mut View, layout: &Layout, selected: &mut Option<PieceId>, gauge: f64) {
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
            view.center[0] += before.x - after.x;
            view.center[1] += before.y - after.y;
        }
    }

    // Picking: within half a track bed, or a few screen points when zoomed out.
    let bed_width = gauge * 2.4;
    let tolerance = (bed_width / 2.0).max(6.0 / view.scale as f64);
    let hovered = response
        .hover_pos()
        .and_then(|p| layout.hit_test(view.to_world(rect, p), tolerance));
    if response.clicked() {
        *selected = response
            .interact_pointer_pos()
            .and_then(|p| layout.hit_test(view.to_world(rect, p), tolerance));
    }

    painter.rect_filled(rect, 0.0, BACKGROUND);
    draw_grid(&painter, rect, view);

    let to_screen = |pts: &[DVec2]| {
        pts.iter()
            .map(|&p| view.to_screen(rect, p))
            .collect::<Vec<Pos2>>()
    };
    let bed_px = (bed_width as f32 * view.scale).max(3.0);
    let show_rails = gauge as f32 * view.scale >= 4.0;

    for piece in &layout.pieces {
        let color = if Some(piece.id) == *selected {
            BED_SELECTED
        } else if Some(piece.id) == hovered {
            BED_HOVER
        } else {
            BED
        };
        let paths = piece.world_paths(5.0);
        for pts in &paths {
            painter.add(egui::Shape::line(to_screen(pts), Stroke::new(bed_px, color)));
        }
        let rail = Stroke::new((1.2 * view.scale).clamp(1.0, 3.0), RAIL);
        for pts in &paths {
            if show_rails {
                for side in [-1.0, 1.0] {
                    let offset = offset_polyline(pts, side * gauge / 2.0);
                    painter.add(egui::Shape::line(to_screen(&offset), rail));
                }
            } else {
                painter.add(egui::Shape::line(to_screen(pts), Stroke::new(1.0, RAIL)));
            }
        }
    }

    // Rail joints: a dark line across the bed at every track end,
    // so the individual pieces stay visible.
    let joint = Stroke::new(2.0, JOINT);
    for piece in &layout.pieces {
        for c in piece.world_connectors() {
            let across = DVec2::from_angle(c.heading).perp() * (bed_width / 2.0);
            painter.line_segment(
                [
                    view.to_screen(rect, c.pos - across),
                    view.to_screen(rect, c.pos + across),
                ],
                joint,
            );
        }
    }

    for (_, _, c) in free_connectors(layout) {
        painter.circle_filled(view.to_screen(rect, c.pos), 4.0, OPEN_END);
    }
}

/// Offset a polyline sideways by `d` (positive = left of the direction of travel).
fn offset_polyline(pts: &[DVec2], d: f64) -> Vec<DVec2> {
    let n = pts.len();
    (0..n)
        .map(|i| {
            let dir = (pts[(i + 1).min(n - 1)] - pts[i.saturating_sub(1)]).normalize_or_zero();
            pts[i] + dir.perp() * d
        })
        .collect()
}

fn draw_grid(painter: &egui::Painter, rect: egui::Rect, view: &View) {
    // 100 mm grid, thinned out when zoomed far out.
    let mut step = 100.0;
    while step * (view.scale as f64) < 12.0 {
        step *= 10.0;
    }
    let min = view.to_world(rect, rect.left_bottom());
    let max = view.to_world(rect, rect.right_top());
    let stroke = Stroke::new(1.0, GRID);

    let mut x = (min.x / step).floor() * step;
    while x <= max.x {
        painter.line_segment(
            [
                view.to_screen(rect, DVec2::new(x, min.y)),
                view.to_screen(rect, DVec2::new(x, max.y)),
            ],
            stroke,
        );
        x += step;
    }
    let mut y = (min.y / step).floor() * step;
    while y <= max.y {
        painter.line_segment(
            [
                view.to_screen(rect, DVec2::new(min.x, y)),
                view.to_screen(rect, DVec2::new(max.x, y)),
            ],
            stroke,
        );
        y += step;
    }
}
