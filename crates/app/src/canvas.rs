//! The 2D plan canvas: draws the layers and turns mouse input into events.

use crate::selection::Selection;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Sense, Stroke, Vec2};
use railcraft_control::{BlockState, SwitchState, TrainState};
use railcraft_core::{
    BenchLayer, BenchPart, BenchPartKind, Benchwork, Color, HeightConflict, Layer, LayerKind, Layout,
    PieceGeometry, PieceId, PlacedPiece, Pose, Shape, ShapeKind, glam::DVec2, snap::free_connectors,
};
use railcraft_document::{Document, EndRef, ShapeGeometry};

/// The plan's colours follow the theme.
fn pal() -> &'static crate::theme::Palette {
    crate::theme::palette()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Rect,
    Polygon,
    Polyline,
    Text,
}

impl Tool {
    pub const ALL: [Tool; 5] = [
        Tool::Select,
        Tool::Rect,
        Tool::Polygon,
        Tool::Polyline,
        Tool::Text,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select (V)",
            Tool::Rect => "Rectangle (R)",
            Tool::Polygon => "Polygon (P)",
            Tool::Polyline => "Line (L)",
            Tool::Text => "Text (T)",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Tool::Select => "Click to select, Shift/Cmd-click to add, Shift-drag for a box, drag to pan",
            Tool::Rect => "Drag to draw a rectangle on the active drawing layer",
            Tool::Polygon => "Click the corners, double-click or Enter to finish, Esc to cancel",
            Tool::Polyline => "Click the points, double-click or Enter to finish, Esc to cancel",
            Tool::Text => "Click to place a label, then edit its text in the inspector",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    Layer,
    Block,
    Height,
}

impl ColorMode {
    pub const ALL: [ColorMode; 3] = [ColorMode::Layer, ColorMode::Block, ColorMode::Height];

    pub fn label(self) -> &'static str {
        match self {
            ColorMode::Layer => "Layer",
            ColorMode::Block => "Block",
            ColorMode::Height => "Height",
        }
    }
}

/// Maps layout millimetres (y up) to screen points (y down).
pub struct View {
    /// Layout point shown at the canvas centre, in mm.
    pub center: DVec2,
    /// Screen points per millimetre.
    pub scale: f32,
}

impl Default for View {
    fn default() -> Self {
        Self {
            center: DVec2::ZERO,
            scale: 0.5,
        }
    }
}

impl View {
    fn to_screen(&self, rect: egui::Rect, p: DVec2) -> Pos2 {
        rect.center()
            + Vec2::new(
                (p.x - self.center.x) as f32 * self.scale,
                -(p.y - self.center.y) as f32 * self.scale,
            )
    }

    fn to_world(&self, rect: egui::Rect, p: Pos2) -> DVec2 {
        let d = p - rect.center();
        DVec2::new(
            self.center.x + (d.x / self.scale) as f64,
            self.center.y - (d.y / self.scale) as f64,
        )
    }
}

pub struct CanvasState {
    pub view: View,
    pub tool: Tool,
    pub color_mode: ColorMode,
    /// Points of a polygon or line being drawn.
    draft: Vec<DVec2>,
    /// Where a rectangle or selection box drag started (world).
    drag_from: Option<DVec2>,
    box_select: bool,
    /// Show the rail height at every joint, whatever the colour mode.
    pub show_heights: bool,
    /// Show each piece's article number, whatever the colour mode.
    pub show_articles: bool,
    /// Draw the generated benchwork under the track.
    pub show_benchwork: bool,
    /// Pointer position in layout mm, for the status bar.
    pub hover: Option<DVec2>,
    /// Piece under the pointer.
    pub hover_piece: Option<u64>,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            view: View::default(),
            tool: Tool::Select,
            color_mode: ColorMode::Layer,
            draft: Vec::new(),
            drag_from: None,
            box_select: false,
            show_heights: false,
            show_articles: false,
            show_benchwork: true,
            hover: None,
            hover_piece: None,
        }
    }
}

impl CanvasState {
    pub fn set_tool(&mut self, tool: Tool) {
        self.tool = tool;
        self.draft.clear();
        self.drag_from = None;
    }

    /// Cancel a drawing in progress. Returns whether there was one.
    pub fn cancel_draft(&mut self) -> bool {
        let had = !self.draft.is_empty() || self.drag_from.is_some();
        self.draft.clear();
        self.drag_from = None;
        had
    }
}

/// What the user did on the canvas; the app applies it to the document.
pub enum CanvasEvent {
    /// `at` is where the piece was clicked (world mm).
    SelectPiece {
        id: u64,
        at: DVec2,
        additive: bool,
    },
    /// An open end was clicked; with `additive` (Shift) it becomes the
    /// second end of a connection.
    SelectEnd {
        end: EndRef,
        additive: bool,
    },
    SelectShape {
        id: u64,
        additive: bool,
    },
    SelectBox {
        pieces: Vec<u64>,
        shapes: Vec<u64>,
        additive: bool,
    },
    ClearSelection,
    AddShape(ShapeGeometry),
    /// Operating: a turnout or slip was clicked; set it to its next position.
    ToggleSwitch(u64),
    /// Operating: a block was clicked at `at` (world mm).
    Block {
        block: u64,
        at: DVec2,
    },
}

/// What operating adds to the plan.
pub struct Operating<'a> {
    pub switches: &'a [SwitchState],
    pub blocks: &'a [BlockState],
    pub trains: &'a [TrainState],
    /// Picking a block (to place or send a train): blocks react to the pointer.
    pub picking: bool,
}

fn c32(c: Color) -> Color32 {
    Color32::from_rgb(c.0[0], c.0[1], c.0[2])
}

fn dim(c: Color32) -> Color32 {
    c.lerp_to_gamma(pal().canvas, 0.55)
}

/// Blue (low) through green and yellow to red (high).
fn height_color(t: f32) -> Color32 {
    const STOPS: [(f32, [u8; 3]); 5] = [
        (0.0, [60, 110, 220]),
        (0.25, [40, 180, 200]),
        (0.5, [70, 190, 90]),
        (0.75, [230, 200, 50]),
        (1.0, [230, 80, 60]),
    ];
    let t = t.clamp(0.0, 1.0);
    let i = STOPS
        .iter()
        .rposition(|s| s.0 <= t)
        .unwrap_or(0)
        .min(STOPS.len() - 2);
    let (a, b) = (STOPS[i], STOPS[i + 1]);
    let f = (t - a.0) / (b.0 - a.0);
    let mix = |k: usize| (a.1[k] as f32 + (b.1[k] as f32 - a.1[k] as f32) * f) as u8;
    Color32::from_rgb(mix(0), mix(1), mix(2))
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut CanvasState,
    doc: &Document,
    sel: &Selection,
    gauge: f64,
    preview: &[(PieceGeometry, Pose)],
    operating: Option<&Operating>,
) -> Vec<CanvasEvent> {
    let operate = operating.map(|o| o.switches);
    let layout = doc.layout();
    let report = doc.heights();
    let mut events = Vec::new();
    let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
    let rect = response.rect;
    let view = &mut state.view;
    let modifiers = ui.input(|i| i.modifiers);
    let additive = modifiers.shift || modifiers.command;

    // --- Pan and zoom -------------------------------------------------------------
    let pan_button = response.dragged_by(egui::PointerButton::Middle)
        || response.dragged_by(egui::PointerButton::Secondary);
    let primary_pans =
        state.tool == Tool::Select && !state.box_select && response.dragged_by(egui::PointerButton::Primary);
    if pan_button || primary_pans {
        let d = response.drag_delta();
        view.center.x -= (d.x / view.scale) as f64;
        view.center.y += (d.y / view.scale) as f64;
    }
    if let Some(cursor) = response.hover_pos() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        let factor = ui.input(|i| i.zoom_delta()) * (scroll * 0.002).exp();
        if factor != 1.0 {
            let before = view.to_world(rect, cursor);
            view.scale = (view.scale * factor).clamp(0.02, 20.0);
            let after = view.to_world(rect, cursor);
            view.center += before - after;
        }
    }

    // --- Picking --------------------------------------------------------------------
    let bed_width = gauge * 2.4;
    let tolerance = (bed_width / 2.0).max(6.0 / view.scale as f64);
    let editable = |p: &PlacedPiece| layout.is_editable(p.layer);
    let pointer_world = response.hover_pos().map(|p| view.to_world(rect, p));
    let open_ends: Vec<(PieceId, usize, railcraft_core::Connector)> = free_connectors(layout)
        .into_iter()
        .filter(|(id, _, _)| layout.piece(*id).is_some_and(editable))
        .collect();
    let end_at = |w: DVec2| {
        let r = (12.0 / view.scale as f64).max(gauge);
        open_ends
            .iter()
            .filter(|(_, _, c)| c.pos.distance(w) <= r)
            .min_by(|a, b| a.2.pos.distance(w).total_cmp(&b.2.pos.distance(w)))
            .map(|&(id, connector, _)| EndRef {
                piece: id.0,
                connector,
            })
    };
    let is_switch = |id: PieceId| operate.is_some_and(|o| o.iter().any(|s| s.piece == id.0));
    let in_block = |id: PieceId| layout.piece(id).and_then(|p| p.block);
    let has_train = |id: PieceId| {
        in_block(id)
            .is_some_and(|b| operating.is_some_and(|o| o.trains.iter().any(|t| t.blocks.contains(&b.0))))
    };
    let picking = operating.is_some_and(|o| o.picking);
    let hovered_piece = match (state.tool, operate) {
        // Operating: turnouts react to the pointer, and blocks with a
        // train in them (or any block while picking one).
        (_, Some(_)) => pointer_world
            .and_then(|w| layout.hit_test_where(w, tolerance, |p| layout.is_visible(p.layer)))
            .filter(|&id| {
                if picking {
                    in_block(id).is_some()
                } else {
                    is_switch(id) || has_train(id)
                }
            }),
        (Tool::Select, None) => pointer_world.and_then(|w| layout.hit_test_where(w, tolerance, editable)),
        _ => None,
    };
    if hovered_piece.is_some() && operate.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let hovered_end = match state.tool {
        Tool::Select => pointer_world.and_then(end_at),
        _ => None,
    };

    // --- Tools ----------------------------------------------------------------------
    let world_at = |p: Pos2| view.to_world(rect, p);
    match state.tool {
        _ if operate.is_some() => {
            if response.clicked()
                && let Some(id) = hovered_piece
            {
                match (in_block(id), pointer_world) {
                    (Some(b), Some(at)) if picking || !is_switch(id) => {
                        events.push(CanvasEvent::Block { block: b.0, at });
                    }
                    _ => events.push(CanvasEvent::ToggleSwitch(id.0)),
                }
            }
        }
        Tool::Select => {
            if response.drag_started_by(egui::PointerButton::Primary) && modifiers.shift {
                state.box_select = true;
                state.drag_from = response.interact_pointer_pos().map(world_at);
            }
            if state.box_select && response.drag_stopped() {
                if let (Some(a), Some(b)) = (
                    state.drag_from,
                    pointer_world.or(response.interact_pointer_pos().map(world_at)),
                ) {
                    let (min, max) = (a.min(b), a.max(b));
                    let inside = |p: DVec2| p.x >= min.x && p.x <= max.x && p.y >= min.y && p.y <= max.y;
                    let pieces = layout
                        .pieces
                        .iter()
                        .filter(|p| editable(p) && p.world_paths(10.0).iter().flatten().any(|&q| inside(q)))
                        .map(|p| p.id.0)
                        .collect();
                    let shapes = layout
                        .shapes
                        .iter()
                        .filter(|s| layout.is_editable(s.layer) && s.outline().iter().any(|&q| inside(q)))
                        .map(|s| s.id.0)
                        .collect();
                    events.push(CanvasEvent::SelectBox {
                        pieces,
                        shapes,
                        additive: true,
                    });
                }
                state.box_select = false;
                state.drag_from = None;
            }
            if response.clicked()
                && let Some(w) = response.interact_pointer_pos().map(world_at)
            {
                if let Some(end) = end_at(w) {
                    events.push(CanvasEvent::SelectEnd { end, additive });
                } else if let Some(id) = layout.hit_test_where(w, tolerance, editable) {
                    events.push(CanvasEvent::SelectPiece {
                        id: id.0,
                        at: w,
                        additive,
                    });
                } else if let Some(id) = layout.hit_test_shape(w, 4.0 / view.scale as f64) {
                    events.push(CanvasEvent::SelectShape { id: id.0, additive });
                } else if !additive {
                    events.push(CanvasEvent::ClearSelection);
                }
            }
        }
        Tool::Rect => {
            if response.drag_started_by(egui::PointerButton::Primary) {
                state.drag_from = response.interact_pointer_pos().map(world_at);
            }
            if response.drag_stopped()
                && let (Some(a), Some(b)) = (state.drag_from.take(), pointer_world)
                && a.distance(b) > 1.0
            {
                events.push(CanvasEvent::AddShape(ShapeGeometry::Rect {
                    x1: a.x,
                    y1: a.y,
                    x2: b.x,
                    y2: b.y,
                }));
            }
        }
        Tool::Polygon | Tool::Polyline => {
            let needed = if state.tool == Tool::Polygon { 3 } else { 2 };
            if response.clicked()
                && let Some(w) = response.interact_pointer_pos().map(world_at)
            {
                state.draft.push(w);
            }
            let finish = response.double_clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter));
            if finish {
                // A double-click also registered as a click: drop the repeated point.
                state.draft.dedup_by(|a, b| a.distance(*b) < 1.0);
                if state.draft.len() >= needed {
                    let points = state.draft.iter().map(|p| [p.x, p.y]).collect();
                    events.push(CanvasEvent::AddShape(if state.tool == Tool::Polygon {
                        ShapeGeometry::Polygon { points }
                    } else {
                        ShapeGeometry::Polyline { points }
                    }));
                }
                state.draft.clear();
            }
        }
        Tool::Text => {
            if response.clicked()
                && let Some(w) = response.interact_pointer_pos().map(world_at)
            {
                events.push(CanvasEvent::AddShape(ShapeGeometry::Text {
                    x: w.x,
                    y: w.y,
                    text: "Label".into(),
                    size: Some(40.0),
                }));
            }
        }
    }

    // --- Drawing ----------------------------------------------------------------------
    let view = &state.view;
    painter.rect_filled(rect, 0.0, pal().canvas);
    draw_grid(&painter, rect, view);

    let to_screen = |pts: &[DVec2]| {
        pts.iter()
            .map(|&p| view.to_screen(rect, p))
            .collect::<Vec<Pos2>>()
    };
    let (lo, hi) = report.range();
    let conflicted: Vec<PieceId> = report.conflicts.iter().flat_map(|c| c.pieces()).collect();

    for layer in layout.draw_order() {
        if !layer.visible {
            continue;
        }
        match layer.kind {
            LayerKind::Track => {
                let pieces: Vec<&PlacedPiece> =
                    layout.pieces.iter().filter(|p| p.layer == layer.id).collect();
                draw_track(
                    &painter,
                    rect,
                    view,
                    layout,
                    &pieces,
                    gauge,
                    |p| {
                        let base = match state.color_mode {
                            ColorMode::Layer => c32(layer.color),
                            ColorMode::Block => p
                                .block
                                .and_then(|b| layout.block(b))
                                .map_or(pal().no_block, |b| c32(b.color)),
                            ColorMode::Height => {
                                let t = if hi > lo {
                                    ((report.piece_height(p.id) - lo) / (hi - lo)) as f32
                                } else {
                                    0.5
                                };
                                height_color(t)
                            }
                        };
                        if layer.locked { dim(base) } else { base }
                    },
                    |p| {
                        if sel.pieces.contains(&p.id.0) {
                            Some(pal().selected)
                        } else if conflicted.contains(&p.id) {
                            Some(pal().conflict)
                        } else if Some(p.id) == hovered_piece {
                            Some(pal().hover)
                        } else {
                            None
                        }
                    },
                );
            }
            LayerKind::Below | LayerKind::Above => {
                if let Some(kind) = layer.generated
                    && state.show_benchwork
                {
                    draw_bench_layer(&painter, rect, view, doc.benchwork(), kind, c32(layer.color));
                }
                for shape in layout.shapes.iter().filter(|s| s.layer == layer.id) {
                    draw_shape(&painter, rect, view, shape, layer.locked);
                    if sel.shapes.contains(&shape.id.0) {
                        let outline = to_screen(&shape.outline());
                        painter.add(egui::Shape::closed_line(
                            outline,
                            Stroke::new(2.0, pal().selected),
                        ));
                    }
                }
            }
        }
    }

    if state.show_benchwork {
        draw_bench_marks(
            &painter,
            rect,
            view,
            doc.benchwork(),
            layout.bench_layer(BenchLayer::Frame),
        );
    }

    if let Some(o) = operating {
        draw_blocks(
            &painter,
            rect,
            view,
            layout,
            o,
            bed_width,
            hovered_piece.and_then(in_block),
        );
        draw_switch_states(&painter, rect, view, layout, o.switches, bed_width);
        draw_block_names(&painter, rect, view, layout, o, bed_width);
        draw_trains(&painter, rect, view, layout, o.trains, bed_width);
    }

    // Overlays: block names, heights, conflicts, open and selected ends.
    if state.color_mode == ColorMode::Block && operating.is_none() {
        for block in &layout.blocks {
            let pts: Vec<DVec2> = layout
                .block_pieces(block.id)
                .filter(|p| layout.is_visible(p.layer))
                .filter_map(|p| {
                    let main = p.world_paths(20.0).into_iter().next()?;
                    main.get(main.len() / 2).copied()
                })
                .collect();
            if pts.is_empty() {
                continue;
            }
            let c = pts.iter().fold(DVec2::ZERO, |a, &b| a + b) / pts.len() as f64;
            painter.text(
                view.to_screen(rect, c) + Vec2::new(0.0, -(bed_width as f32 * view.scale).max(6.0)),
                Align2::CENTER_BOTTOM,
                &block.name,
                FontId::proportional(13.0),
                c32(block.color).lerp_to_gamma(Color32::WHITE, 0.4),
            );
        }
    }
    if state.show_articles && view.scale >= 0.2 {
        draw_article_labels(&painter, rect, view, layout);
    }
    if state.show_heights && view.scale >= 0.2 {
        draw_height_labels(&painter, rect, view, layout, report);
    }
    for c in &report.conflicts {
        if let HeightConflict::Clearance { at, .. } = c {
            let p = view.to_screen(rect, *at);
            painter.circle_stroke(p, 9.0, Stroke::new(2.5, pal().conflict));
        }
    }
    // Planned connection, not laid yet.
    let bed_px = (bed_width as f32 * view.scale).max(3.0);
    for (geometry, pose) in preview {
        for path in geometry.paths() {
            let pts: Vec<Pos2> = path
                .points(5.0)
                .iter()
                .map(|&p| view.to_screen(rect, pose.transform_point(p)))
                .collect();
            painter.add(egui::Shape::line(
                pts.clone(),
                Stroke::new(bed_px, pal().selected.gamma_multiply(0.28)),
            ));
            painter.extend(egui::Shape::dashed_line(
                &pts,
                Stroke::new(1.5, pal().selected),
                6.0,
                4.0,
            ));
        }
        for c in geometry.connectors() {
            let c = pose.transform(c);
            let across = DVec2::from_angle(c.heading).perp() * (bed_width / 2.0);
            painter.line_segment(
                [
                    view.to_screen(rect, c.pos - across),
                    view.to_screen(rect, c.pos + across),
                ],
                Stroke::new(1.5, pal().selected),
            );
        }
    }
    for &(id, connector, c) in &open_ends {
        let p = view.to_screen(rect, c.pos);
        let end = EndRef {
            piece: id.0,
            connector,
        };
        if sel.end == Some(end) || sel.other_end == Some(end) {
            let dir = DVec2::from_angle(c.heading);
            let tip = view.to_screen(rect, c.pos + dir * (30.0 / view.scale as f64).min(60.0));
            painter.arrow(p, tip - p, Stroke::new(2.5, pal().selected));
            painter.circle_stroke(p, 7.0, Stroke::new(2.5, pal().selected));
        } else if hovered_end == Some(end) {
            painter.circle_stroke(p, 7.0, Stroke::new(2.0, pal().open_end));
        }
        painter.circle_filled(p, 4.0, pal().open_end);
    }

    // Tool previews.
    if let (Some(a), Some(b)) = (state.drag_from, pointer_world)
        && (state.tool == Tool::Rect || state.box_select)
    {
        let r = egui::Rect::from_two_pos(view.to_screen(rect, a), view.to_screen(rect, b));
        painter.rect_stroke(r, 0.0, Stroke::new(1.5, pal().selected), egui::StrokeKind::Middle);
    }
    if !state.draft.is_empty() {
        let mut pts = to_screen(&state.draft);
        if let Some(p) = response.hover_pos() {
            pts.push(p);
        }
        painter.add(egui::Shape::line(pts, Stroke::new(1.5, pal().selected)));
    }

    if state.tool != Tool::Select && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    state.hover = pointer_world;
    state.hover_piece = hovered_piece.map(|p| p.0);
    events
}

/// Article number of every piece, at the middle of its main route, on the
/// right of the track (heights go on the left).
fn draw_article_labels(painter: &egui::Painter, rect: egui::Rect, view: &View, layout: &Layout) {
    let font = FontId::monospace(10.5);
    for p in layout.pieces.iter().filter(|p| layout.is_visible(p.layer)) {
        let Some(main) = p.world_paths(10.0).into_iter().next() else {
            continue;
        };
        if main.len() < 2 {
            continue;
        }
        let i = main.len() / 2;
        let (a, b) = (main[i - 1], main[i.min(main.len() - 1)]);
        let mid = (a + b) / 2.0;
        let right = -(b - a).normalize_or_zero().perp();
        let article = p.article.split_once('/').map_or(p.article.as_str(), |(_, a)| a);
        let galley = painter.layout_no_wrap(article.to_owned(), font.clone(), Color32::from_gray(235));
        let anchor = view.to_screen(rect, mid) + Vec2::new(right.x as f32, -right.y as f32) * 16.0;
        let r = egui::Rect::from_center_size(anchor, galley.size() + Vec2::new(6.0, 2.0));
        painter.rect_filled(r, 3.0, Color32::from_rgba_unmultiplied(18, 19, 22, 215));
        painter.galley(r.min + Vec2::new(3.0, 1.0), galley, Color32::from_gray(235));
    }
}

/// Rail height at every joint, as small tags. Hard-set pieces show their
/// height in the accent colour.
fn draw_height_labels(
    painter: &egui::Painter,
    rect: egui::Rect,
    view: &View,
    layout: &Layout,
    report: &railcraft_core::HeightReport,
) {
    let mut labelled: Vec<DVec2> = Vec::new();
    let font = FontId::monospace(10.5);
    for p in layout.pieces.iter().filter(|p| layout.is_visible(p.layer)) {
        let Some(z) = report.connector_heights.get(&p.id) else {
            continue;
        };
        for (c, h) in p.world_connectors().iter().zip(z) {
            if labelled.iter().any(|q| q.distance(c.pos) < 1.0) {
                continue;
            }
            labelled.push(c.pos);
            let color = if p.height.is_some() {
                crate::theme::accent()
            } else {
                Color32::from_gray(225)
            };
            let galley = painter.layout_no_wrap(format!("{h:.0}"), font.clone(), color);
            // Put the tag beside the track, on the left of its heading.
            let side = DVec2::from_angle(c.heading).perp();
            let anchor = view.to_screen(rect, c.pos) + Vec2::new(side.x as f32, -side.y as f32) * 14.0;
            let r = egui::Rect::from_center_size(anchor, galley.size() + Vec2::new(6.0, 2.0));
            painter.rect_filled(r, 3.0, Color32::from_rgba_unmultiplied(18, 19, 22, 215));
            painter.galley(r.min + Vec2::new(3.0, 1.0), galley, color);
        }
    }
}

/// Operating: occupied blocks in red, reserved ones in amber, the block
/// under the pointer while picking in the accent colour.
fn draw_blocks(
    painter: &egui::Painter,
    rect: egui::Rect,
    view: &View,
    layout: &Layout,
    o: &Operating,
    bed_width: f64,
    hovered: Option<railcraft_core::BlockId>,
) {
    let width = (bed_width as f32 * view.scale * 0.7).max(3.0);
    for b in o.blocks {
        let id = railcraft_core::BlockId(b.id);
        let has_train = o.trains.iter().any(|t| t.blocks.contains(&b.id));
        let color = if o.picking && hovered == Some(id) {
            crate::theme::accent()
        } else if b.occupied || has_train {
            crate::theme::error()
        } else if b.reserved {
            crate::theme::warn()
        } else {
            continue;
        };
        for p in layout.block_pieces(id).filter(|p| layout.is_visible(p.layer)) {
            for pts in p.world_paths(5.0) {
                let pts: Vec<Pos2> = pts.iter().map(|&q| view.to_screen(rect, q)).collect();
                painter.add(egui::Shape::line(
                    pts,
                    Stroke::new(width, color.gamma_multiply(0.55)),
                ));
            }
        }
    }
}

/// Operating: every block's name beside the middle of its track, above it
/// on screen (train names go below), with its colour and what is in it.
fn draw_block_names(
    painter: &egui::Painter,
    rect: egui::Rect,
    view: &View,
    layout: &Layout,
    o: &Operating,
    bed_width: f64,
) {
    for b in &layout.blocks {
        // The block's track, as one cloud of points along its main routes.
        let pts: Vec<DVec2> = layout
            .block_pieces(b.id)
            .filter(|p| layout.is_visible(p.layer))
            .filter_map(|p| p.world_paths(10.0).into_iter().next())
            .flatten()
            .collect();
        if pts.len() < 2 {
            continue;
        }
        let c = pts.iter().fold(DVec2::ZERO, |a, &q| a + q) / pts.len() as f64;
        let (i, _) = pts
            .iter()
            .enumerate()
            .map(|(i, q)| (i, q.distance(c)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .expect("points");
        let (a, z) = (pts[i.saturating_sub(1)], pts[(i + 1).min(pts.len() - 1)]);
        let at = view.to_screen(rect, pts[i]);
        let along = (view.to_screen(rect, z) - view.to_screen(rect, a)).normalized();
        let mut normal = if along.is_finite() {
            Vec2::new(-along.y, along.x)
        } else {
            Vec2::new(0.0, -1.0)
        };
        if normal.y > 0.0 {
            normal = -normal; // above the track on screen
        }
        let state = o.blocks.iter().find(|s| s.id == b.id.0);
        let mut text = b.name.clone();
        if let Some(s) = state
            && s.reserved
            && let Some(t) = &s.train
        {
            text = format!("{text} · for {t}");
        }
        let galley = painter.layout_no_wrap(text, FontId::proportional(11.5), crate::theme::palette().text);
        let offset = (bed_width as f32 * view.scale * 0.5).max(4.0) + 5.0;
        let size = galley.size() + Vec2::new(14.0, 4.0);
        // Put the chip so its edge nearest the track is `offset` away.
        let reach = (normal.x.abs() * size.x + normal.y.abs() * size.y) / 2.0;
        let center = at + normal * (offset + reach);
        let r = egui::Rect::from_center_size(center, size);
        painter.rect_filled(r, 3.0, crate::theme::palette().panel.gamma_multiply(0.92));
        painter.rect_stroke(
            r,
            3.0,
            Stroke::new(1.0, crate::theme::palette().line),
            egui::StrokeKind::Inside,
        );
        // The block's colour as a stripe on the left.
        let stripe = egui::Rect::from_min_size(r.min + Vec2::new(3.0, 3.0), Vec2::new(4.0, r.height() - 6.0));
        painter.rect_filled(stripe, 1.0, c32(b.color));
        painter.galley(r.min + Vec2::new(10.0, 2.0), galley, crate::theme::palette().text);
    }
}

/// Operating: each train's name in its block, with an arrow at the end
/// it faces.
fn draw_trains(
    painter: &egui::Painter,
    rect: egui::Rect,
    view: &View,
    layout: &Layout,
    trains: &[TrainState],
    bed_width: f64,
) {
    for t in trains {
        if t.body.len() >= 2 {
            draw_train_body(painter, rect, view, t, bed_width);
            continue;
        }
        let pts: Vec<DVec2> = layout
            .block_pieces(railcraft_core::BlockId(t.block))
            .filter_map(|p| {
                let main = p.world_paths(20.0).into_iter().next()?;
                main.get(main.len() / 2).copied()
            })
            .collect();
        if pts.is_empty() {
            continue;
        }
        let c = pts.iter().fold(DVec2::ZERO, |a, &b| a + b) / pts.len() as f64;
        let at = view.to_screen(rect, c) + Vec2::new(0.0, (bed_width as f32 * view.scale).max(6.0) + 2.0);
        let text = match &t.destination {
            Some(d) => format!("{} → {d}", t.name),
            None => t.name.clone(),
        };
        let galley = painter.layout_no_wrap(text, FontId::proportional(13.0), Color32::WHITE);
        let r = Align2::CENTER_TOP
            .anchor_size(at, galley.size())
            .expand2(Vec2::new(5.0, 2.0));
        let fill = if t.waiting.is_some() {
            crate::theme::warn()
        } else {
            crate::theme::error()
        };
        painter.rect_filled(r, 4.0, fill);
        painter.galley(r.min + Vec2::new(5.0, 2.0), galley, Color32::WHITE);
        // The way it faces: a triangle at that block end, pointing out.
        let front = DVec2::new(t.facing[0], t.facing[1]);
        let tip = view.to_screen(rect, front);
        let dir = (tip - view.to_screen(rect, c)).normalized();
        if dir.is_finite() {
            let side = Vec2::new(-dir.y, dir.x);
            let s = 7.0;
            painter.add(egui::Shape::convex_polygon(
                vec![
                    tip,
                    tip - dir * s * 1.6 + side * s,
                    tip - dir * s * 1.6 - side * s,
                ],
                fill,
                Stroke::new(1.0, Color32::WHITE),
            ));
        }
    }
}

/// A train on the track: a bar as long as the train along the rails, its
/// front pointed, its name beside it.
fn draw_train_body(painter: &egui::Painter, rect: egui::Rect, view: &View, t: &TrainState, bed_width: f64) {
    let pts: Vec<Pos2> = t
        .body
        .iter()
        .map(|p| view.to_screen(rect, DVec2::new(p[0], p[1])))
        .collect();
    let width = (bed_width as f32 * view.scale * 0.8).max(6.0);
    let fill = if t.waiting.is_some() {
        crate::theme::warn()
    } else {
        Color32::from_rgb(40, 100, 215)
    };
    let outline = Color32::from_rgb(20, 24, 32);
    painter.add(egui::Shape::line(pts.clone(), Stroke::new(width + 3.0, outline)));
    painter.add(egui::Shape::line(pts.clone(), Stroke::new(width, fill)));
    // The front: a point ahead of the body, the way it faces.
    let (front, behind) = (pts[0], pts[1]);
    let dir = (front - behind).normalized();
    if dir.is_finite() {
        let side = Vec2::new(-dir.y, dir.x) * (width / 2.0 + 1.5);
        let tip = front + dir * (width * 0.9).max(6.0);
        painter.add(egui::Shape::convex_polygon(
            vec![front + side, tip, front - side],
            fill,
            Stroke::new(1.5, outline),
        ));
    }
    // Couplings between locos and cars are not known: mark the tail.
    if let Some(&tail) = pts.last() {
        painter.circle_filled(tail, width / 2.0, fill);
    }
    // The name beside the middle of the train.
    let mid = pts[pts.len() / 2];
    let a = pts[(pts.len() / 2).saturating_sub(1)];
    let b = pts[(pts.len() / 2 + 1).min(pts.len() - 1)];
    let along = (b - a).normalized();
    let mut normal = if along.is_finite() {
        Vec2::new(-along.y, along.x)
    } else {
        Vec2::new(0.0, 1.0)
    };
    if normal.y < 0.0 {
        normal = -normal; // below the track on screen
    }
    let text = match &t.destination {
        Some(d) => format!("{} → {d}", t.name),
        None => t.name.clone(),
    };
    let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), Color32::WHITE);
    let at = mid + normal * (width / 2.0 + 6.0 + galley.size().y / 2.0);
    let r = Align2::CENTER_CENTER
        .anchor_size(at, galley.size())
        .expand2(Vec2::new(4.0, 1.5));
    painter.rect_filled(r, 3.0, fill.gamma_multiply(0.9));
    painter.galley(r.min + Vec2::new(4.0, 1.5), galley, Color32::WHITE);
}

/// Operating: the route each turnout is set to, in green; amber while it
/// is switching; an amber ring when its position is unknown, a grey one
/// when it has no decoder address.
fn draw_switch_states(
    painter: &egui::Painter,
    rect: egui::Rect,
    view: &View,
    layout: &Layout,
    switches: &[SwitchState],
    bed_width: f64,
) {
    let width = (bed_width as f32 * view.scale * 0.45).max(2.5);
    for s in switches {
        let Some(piece) = layout.piece(PieceId(s.piece)) else {
            continue;
        };
        if !layout.is_visible(piece.layer) {
            continue;
        }
        let positions = railcraft_core::switches::positions(&piece.geometry);
        let paths = piece.world_paths(5.0);
        let shown = s.moving_to_index.or(s.position_index);
        let color = if s.moving_to_index.is_some() {
            crate::theme::warn()
        } else {
            crate::theme::ok()
        };
        if let Some(position) = shown.and_then(|i| positions.get(i)) {
            for &route in &position.routes {
                if let Some(pts) = paths.get(route) {
                    let pts: Vec<Pos2> = pts.iter().map(|&p| view.to_screen(rect, p)).collect();
                    painter.add(egui::Shape::line(pts, Stroke::new(width, color)));
                }
            }
        }
        if s.position_index.is_none() && s.moving_to_index.is_none() || !s.has_decoder {
            let c = if s.has_decoder {
                crate::theme::warn()
            } else {
                crate::theme::text_weak()
            };
            let at = view.to_screen(rect, piece.pose.pos);
            painter.circle_stroke(at, (width * 1.6).max(6.0), Stroke::new(2.0, c));
        }
        if s.locked_by.is_some() {
            let at = view.to_screen(rect, piece.pose.pos);
            painter.circle_filled(at, 3.0, crate::theme::accent());
        }
    }
}

/// Draw pieces: selection/hover/conflict halo, bed, rails, joints.
#[allow(clippy::too_many_arguments)]
fn draw_track(
    painter: &egui::Painter,
    rect: egui::Rect,
    view: &View,
    _layout: &Layout,
    pieces: &[&PlacedPiece],
    gauge: f64,
    color: impl Fn(&PlacedPiece) -> Color32,
    halo: impl Fn(&PlacedPiece) -> Option<Color32>,
) {
    let to_screen = |pts: &[DVec2]| {
        pts.iter()
            .map(|&p| view.to_screen(rect, p))
            .collect::<Vec<Pos2>>()
    };
    let bed_width = gauge * 2.4;
    let bed_px = (bed_width as f32 * view.scale).max(3.0);
    let show_rails = gauge as f32 * view.scale >= 4.0;
    let paths: Vec<Vec<Vec<DVec2>>> = pieces.iter().map(|p| p.world_paths(5.0)).collect();

    for (piece, paths) in pieces.iter().zip(&paths) {
        if let Some(h) = halo(piece) {
            for pts in paths {
                painter.add(egui::Shape::line(to_screen(pts), Stroke::new(bed_px + 6.0, h)));
            }
        }
    }
    for (piece, paths) in pieces.iter().zip(&paths) {
        let c = color(piece);
        for pts in paths {
            painter.add(egui::Shape::line(to_screen(pts), Stroke::new(bed_px, c)));
        }
        let rail = Stroke::new((1.2 * view.scale).clamp(1.0, 3.0), pal().rail);
        for pts in paths {
            if show_rails {
                for side in [-1.0, 1.0] {
                    painter.add(egui::Shape::line(
                        to_screen(&offset_polyline(pts, side * gauge / 2.0)),
                        rail,
                    ));
                }
            } else {
                painter.add(egui::Shape::line(to_screen(pts), Stroke::new(1.0, pal().rail)));
            }
        }
    }
    // Rail joints: a dark line across the bed at every track end.
    let joint = Stroke::new(2.0, pal().joint);
    for piece in pieces {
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
}

/// One generated benchwork layer, seen from above, in its layer colour.
fn draw_bench_layer(
    painter: &egui::Painter,
    rect: egui::Rect,
    view: &View,
    bench: &Benchwork,
    layer: BenchLayer,
    color: Color32,
) {
    // Points closer than a pixel are dropped: zoomed out, tiny segments
    // with sharp turns make the stroke spike.
    let pts = |outline: &[DVec2]| {
        let mut out: Vec<Pos2> = Vec::with_capacity(outline.len());
        for &p in outline {
            let p = view.to_screen(rect, p);
            if out.last().is_none_or(|q| q.distance(p) >= 1.0) {
                out.push(p);
            }
        }
        out
    };
    // Legs over beams.
    let mut parts: Vec<&BenchPart> = bench.parts.iter().filter(|p| p.kind.layer() == layer).collect();
    parts.sort_by_key(|p| p.kind == BenchPartKind::Leg);
    for part in parts {
        let outline = pts(&part.outline);
        match part.kind {
            BenchPartKind::Top => {
                painter.add(egui::Shape::convex_polygon(
                    outline,
                    color.gamma_multiply(0.6),
                    Stroke::new(1.0, color),
                ));
            }
            BenchPartKind::SideBeam | BenchPartKind::EndBeam | BenchPartKind::Joist => {
                painter.add(egui::Shape::convex_polygon(
                    outline,
                    color.gamma_multiply(0.55),
                    Stroke::new(1.0, color),
                ));
            }
            BenchPartKind::Leg => {
                painter.add(egui::Shape::convex_polygon(
                    outline,
                    dim(color),
                    Stroke::new(1.0, color),
                ));
            }
            BenchPartKind::Riser => {
                painter.add(egui::Shape::convex_polygon(outline, color, Stroke::NONE));
            }
            BenchPartKind::Roadbed | BenchPartKind::Trackbed => {
                let width = if part.kind == BenchPartKind::Roadbed {
                    1.5
                } else {
                    1.0
                };
                let stroke = Stroke::new(width, color);
                painter.add(egui::Shape::closed_line(outline, stroke));
                for hole in &part.holes {
                    painter.add(egui::Shape::closed_line(pts(hole), stroke));
                }
            }
        }
    }
}

/// Over everything below the track: module names, which belong to the
/// frame (shown when its layer is), and warning markers, shown whatever is
/// hidden because they are problems to fix.
fn draw_bench_marks(
    painter: &egui::Painter,
    rect: egui::Rect,
    view: &View,
    bench: &Benchwork,
    frame: Option<&Layer>,
) {
    if let Some(frame) = frame.filter(|l| l.visible) {
        for m in &bench.modules {
            let at = view.to_screen(rect, DVec2::new(m.min.x, m.max.y)) + Vec2::new(6.0, 4.0);
            painter.text(
                at,
                egui::Align2::LEFT_TOP,
                &m.name,
                egui::FontId::proportional(11.0),
                c32(frame.color),
            );
        }
    }
    for w in &bench.warnings {
        let p = view.to_screen(rect, w.at);
        painter.circle(p, 8.0, pal().warn_bg, Stroke::new(1.5, crate::theme::warn()));
        painter.text(
            p,
            egui::Align2::CENTER_CENTER,
            "!",
            egui::FontId::proportional(11.0),
            crate::theme::warn(),
        );
    }
}

fn draw_shape(painter: &egui::Painter, rect: egui::Rect, view: &View, shape: &Shape, locked: bool) {
    let adjust = |c: Color32| if locked { dim(c) } else { c };
    let stroke = Stroke::new(
        (shape.stroke_width as f32 * view.scale).max(1.0),
        adjust(c32(shape.stroke)),
    );
    let pts: Vec<Pos2> = shape.outline().iter().map(|&p| view.to_screen(rect, p)).collect();
    match &shape.kind {
        ShapeKind::Text { pos, text, size } => {
            let px = *size as f32 * view.scale;
            if px >= 4.0 {
                painter.text(
                    view.to_screen(rect, *pos),
                    Align2::LEFT_BOTTOM,
                    text,
                    FontId::proportional(px),
                    adjust(c32(shape.stroke)),
                );
            }
        }
        ShapeKind::Polyline { .. } => {
            painter.add(egui::Shape::line(pts, stroke));
        }
        ShapeKind::Rect { .. } | ShapeKind::Polygon { .. } => {
            if let Some(fill) = shape.fill {
                let mut mesh = egui::Mesh::default();
                let color = adjust(c32(fill));
                for &p in &pts {
                    mesh.colored_vertex(p, color);
                }
                for [a, b, c] in triangulate(&shape.outline()) {
                    mesh.add_triangle(a as u32, b as u32, c as u32);
                }
                painter.add(egui::Shape::mesh(mesh));
            }
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
    }
}

/// Ear-clipping triangulation of a simple polygon (convex or not).
fn triangulate(poly: &[DVec2]) -> Vec<[usize; 3]> {
    let n = poly.len();
    if n < 3 {
        return Vec::new();
    }
    let area: f64 = (0..n).map(|i| poly[i].perp_dot(poly[(i + 1) % n])).sum();
    let ccw = area > 0.0;
    let mut idx: Vec<usize> = (0..n).collect();
    let mut out = Vec::new();
    let mut guard = 0;
    while idx.len() > 3 && guard < n * n {
        guard += 1;
        let m = idx.len();
        let mut clipped = false;
        for k in 0..m {
            let (ia, ib, ic) = (idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]);
            let (a, b, c) = (poly[ia], poly[ib], poly[ic]);
            let cross = (b - a).perp_dot(c - b);
            if (cross > 0.0) != ccw || cross.abs() < 1e-12 {
                continue;
            }
            let contains = idx.iter().any(|&j| {
                j != ia && j != ib && j != ic && railcraft_core::layout::point_in_polygon(poly[j], &[a, b, c])
            });
            if !contains {
                out.push([ia, ib, ic]);
                idx.remove(k);
                clipped = true;
                break;
            }
        }
        if !clipped {
            break;
        }
    }
    if idx.len() == 3 {
        out.push([idx[0], idx[1], idx[2]]);
    }
    out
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
    let stroke = Stroke::new(1.0, pal().grid);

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangulates_a_concave_polygon() {
        // An L shape: 6 corners, 4 triangles, total area 3.
        let l = [
            DVec2::new(0.0, 0.0),
            DVec2::new(2.0, 0.0),
            DVec2::new(2.0, 1.0),
            DVec2::new(1.0, 1.0),
            DVec2::new(1.0, 2.0),
            DVec2::new(0.0, 2.0),
        ];
        let tris = triangulate(&l);
        assert_eq!(tris.len(), 4);
        let area: f64 = tris
            .iter()
            .map(|t| ((l[t[1]] - l[t[0]]).perp_dot(l[t[2]] - l[t[0]]) / 2.0).abs())
            .sum();
        assert!((area - 3.0).abs() < 1e-9);
    }
}
