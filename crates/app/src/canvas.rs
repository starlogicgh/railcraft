//! The 2D plan canvas: draws the layers and turns mouse input into events.

use crate::selection::Selection;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Sense, Stroke, Vec2};
use railcraft_control::{BlockState, SwitchState, TrainState};
use railcraft_core::{
    BenchLayer, BenchPart, BenchPartKind, Benchwork, Color, HeightConflict, Layer, LayerKind, Layout,
    PieceGeometry, PieceId, PlacedPiece, Pose, Shape, ShapeKind, glam::DVec2, snap::free_connectors,
};
use railcraft_document::{BoardChanges, Document, EndRef, ShapeGeometry};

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
    Module,
    Board,
}

impl Tool {
    pub const ALL: [Tool; 7] = [
        Tool::Select,
        Tool::Rect,
        Tool::Polygon,
        Tool::Polyline,
        Tool::Text,
        Tool::Module,
        Tool::Board,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select (V)",
            Tool::Rect => "Rectangle (R)",
            Tool::Polygon => "Polygon (P)",
            Tool::Polyline => "Line (L)",
            Tool::Text => "Text (T)",
            Tool::Module => "Benchwork module (M)",
            Tool::Board => "Board (B)",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Tool::Select => "Click to select, Shift/Cmd-click to add, Shift-drag for a box, drag to pan",
            Tool::Rect => "Drag to draw a rectangle on the active drawing layer",
            Tool::Polygon => "Click the corners, double-click or Enter to finish, Esc to cancel",
            Tool::Polyline => "Click the points, double-click or Enter to finish, Esc to cancel",
            Tool::Text => "Click to place a label, then edit its text in the inspector",
            Tool::Module => {
                "Drag to draw a benchwork module; it snaps to 10 mm and to the edges of other modules"
            }
            Tool::Board => {
                "In a module built by hand: click where it starts and where it ends (a leg: one click; \
                 sheets: the corners, double-click to finish). Snaps to boards and 1 mm; Shift: 15° steps"
            }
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
    /// A drawn module or one of its legs being dragged.
    module_drag: Option<ModuleDrag>,
    /// What the board tool draws, and a length typed for it (0: where the
    /// pointer is).
    pub board_kind: BenchPartKind,
    pub board_length: f64,
    /// A board built by hand, or one of its ends, being dragged.
    board_drag: Option<BoardDrag>,
}

#[derive(Debug, Clone)]
struct BoardDrag {
    module: u64,
    board: u64,
    /// Which end (0 or 1), or `None`: the whole board.
    end: Option<usize>,
    from: DVec2,
    a: DVec2,
    b: DVec2,
    /// The first point of a sheet's outline (what snaps when it moves).
    anchor: DVec2,
    /// How far it has moved (whole board) or where the end is now.
    now: DVec2,
}

/// What part of a drawn module is being dragged.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Grab {
    Body,
    Left,
    Right,
    Bottom,
    Top,
    Leg(usize),
}

#[derive(Debug, Clone, Copy)]
struct ModuleDrag {
    id: u64,
    grab: Grab,
    /// Where the drag started (world).
    from: DVec2,
    min: DVec2,
    max: DVec2,
    /// The leg's centre when it started.
    leg: DVec2,
    /// Where it is now (snapped).
    now: (DVec2, DVec2, DVec2),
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
            module_drag: None,
            board_kind: BenchPartKind::Joist,
            board_length: 0.0,
            board_drag: None,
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
        let had = !self.draft.is_empty()
            || self.drag_from.is_some()
            || self.module_drag.is_some()
            || self.board_drag.is_some();
        self.draft.clear();
        self.drag_from = None;
        self.module_drag = None;
        self.board_drag = None;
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
    /// A benchwork module drawn with the module tool.
    AddModule {
        min: DVec2,
        max: DVec2,
    },
    SelectModule {
        id: u64,
        leg: Option<usize>,
    },
    /// A board of the benchwork (index into its parts).
    SelectPart(usize),
    /// A drawn module moved or resized.
    UpdateModule {
        id: u64,
        min: DVec2,
        max: DVec2,
    },
    MoveLeg {
        id: u64,
        leg: usize,
        at: DVec2,
    },
    /// A board drawn with the board tool: timber from `a` to `b`, or a
    /// sheet with `outline`. The app finds the module it is in.
    AddBoard {
        kind: BenchPartKind,
        a: DVec2,
        b: DVec2,
        outline: Vec<DVec2>,
    },
    /// A board built by hand moved, or one of its ends.
    UpdateBoard {
        module: u64,
        board: u64,
        changes: Box<BoardChanges>,
    },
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

    // --- Drawn modules: grab, drag and drop -------------------------------------------
    let drawn = drawn_modules(doc);
    let module_rects: Vec<(DVec2, DVec2)> = doc
        .benchwork()
        .modules
        .iter()
        .map(|m| (m.min, m.max))
        .chain(drawn.iter().map(|d| (d.min, d.max)))
        .collect();
    let grab_px = 7.0 / view.scale as f64;
    let snap_tol = 10.0 / view.scale as f64;
    let leg_reach = layout.benchwork.leg_size / 2.0 + grab_px;
    // Shown benchwork layers, topmost first.
    let bench_layers: Vec<BenchLayer> = if state.show_benchwork {
        layout
            .draw_order()
            .into_iter()
            .rev()
            .filter(|l| l.visible)
            .filter_map(|l| l.generated)
            .collect()
    } else {
        Vec::new()
    };
    let frame_shown = bench_layers.contains(&BenchLayer::Frame);
    let pointer_now = response
        .hover_pos()
        .or(response.interact_pointer_pos())
        .map(|p| view.to_world(rect, p));
    // --- Boards built by hand: what they snap to, and dragging them -----------------
    let corners: Vec<(u64, DVec2)> = bench_parts_by_board(doc)
        .flat_map(|(b, p)| p.outline.iter().map(move |&q| (b, q)))
        .chain(
            layout
                .modules
                .iter()
                .flat_map(|m| m.boards.iter().flat_map(|b| [(b.id, b.a), (b.id, b.b)])),
        )
        .collect();
    let edges: Vec<(u64, DVec2, DVec2)> = bench_parts_by_board(doc)
        .flat_map(|(b, p)| {
            let n = p.outline.len();
            (0..n).map(move |i| (b, p.outline[i], p.outline[(i + 1) % n]))
        })
        .collect();
    let snap_to = |w: DVec2, skip: Option<u64>| snap_board(w, &corners, &edges, skip, snap_tol);
    if state.tool == Tool::Select
        && state.show_benchwork
        && response.drag_started_by(egui::PointerButton::Primary)
        && !modifiers.shift
        && let (Some(module), Some(board)) = (sel.module, sel.board)
        && let Some(b) = layout
            .module(module)
            .and_then(|m| m.boards.iter().find(|x| x.id == board))
        && let Some(w) = response.interact_pointer_pos().map(|p| view.to_world(rect, p))
    {
        let s = &layout.benchwork;
        let reach = grab_px + b.width(s) / 2.0;
        let end = if b.kind.is_sheet() {
            None
        } else if b.a.distance(w) <= reach {
            Some(0)
        } else if b.b.distance(w) <= reach {
            Some(1)
        } else {
            None
        };
        if end.is_some() || on_outline(&b.footprint(s), w, grab_px) {
            state.board_drag = Some(BoardDrag {
                module,
                board,
                end,
                from: w,
                a: b.a,
                b: b.b,
                anchor: b.outline.first().copied().unwrap_or(b.a),
                now: match end {
                    Some(0) => b.a,
                    Some(_) => b.b,
                    None => DVec2::ZERO,
                },
            });
        }
    }
    if let Some(drag) = &mut state.board_drag
        && let Some(w) = pointer_now
    {
        let d = w - drag.from;
        drag.now = match drag.end {
            Some(0) => snap_to(drag.a + d, Some(drag.board)),
            Some(_) => snap_to(drag.b + d, Some(drag.board)),
            None => {
                let moved = drag.anchor + d;
                snap_to(moved, Some(drag.board)) - drag.anchor
            }
        };
    }
    if response.drag_stopped()
        && let Some(drag) = state.board_drag.take()
    {
        let changes = match drag.end {
            Some(0) if drag.now != drag.a => Some(BoardChanges {
                x1: Some(drag.now.x),
                y1: Some(drag.now.y),
                ..Default::default()
            }),
            Some(1) if drag.now != drag.b => Some(BoardChanges {
                x2: Some(drag.now.x),
                y2: Some(drag.now.y),
                ..Default::default()
            }),
            None if drag.now != DVec2::ZERO => Some(BoardChanges {
                dx: Some(drag.now.x),
                dy: Some(drag.now.y),
                ..Default::default()
            }),
            _ => None,
        };
        if let Some(changes) = changes {
            events.push(CanvasEvent::UpdateBoard {
                module: drag.module,
                board: drag.board,
                changes: Box::new(changes),
            });
        }
    }

    if state.tool == Tool::Select
        && state.show_benchwork
        && state.board_drag.is_none()
        && sel.board.is_none()
        && response.drag_started_by(egui::PointerButton::Primary)
        && !modifiers.shift
        && let Some(id) = sel.module
        && let Some(d) = drawn.iter().find(|d| d.id == id)
        && let Some(w) = response.interact_pointer_pos().map(|p| view.to_world(rect, p))
    {
        let (min, max) = (d.min, d.max);
        let near = |a: f64, b: f64| (a - b).abs() <= grab_px;
        let along_y = w.y >= min.y - grab_px && w.y <= max.y + grab_px;
        let along_x = w.x >= min.x - grab_px && w.x <= max.x + grab_px;
        let grab = if let Some(i) = d
            .legs
            .iter()
            .position(|l| frame_shown && l.distance(w) <= leg_reach)
        {
            Some(Grab::Leg(i))
        } else if along_y && near(w.x, min.x) {
            Some(Grab::Left)
        } else if along_y && near(w.x, max.x) {
            Some(Grab::Right)
        } else if along_x && near(w.y, min.y) {
            Some(Grab::Bottom)
        } else if along_x && near(w.y, max.y) {
            Some(Grab::Top)
        } else if w.cmpge(min).all() && w.cmple(max).all() {
            Some(Grab::Body)
        } else {
            None
        };
        if let Some(grab) = grab {
            let leg = match grab {
                Grab::Leg(i) => d.legs[i],
                _ => DVec2::ZERO,
            };
            state.module_drag = Some(ModuleDrag {
                id,
                grab,
                from: w,
                min,
                max,
                leg,
                now: (min, max, leg),
            });
        }
    }
    if let Some(drag) = &mut state.module_drag
        && let Some(w) = pointer_now
    {
        let others: Vec<&(DVec2, DVec2)> = module_rects
            .iter()
            .filter(|r| !(r.0 == drag.min && r.1 == drag.max))
            .collect();
        let xs: Vec<f64> = others.iter().flat_map(|r| [r.0.x, r.1.x]).collect();
        let ys: Vec<f64> = others.iter().flat_map(|r| [r.0.y, r.1.y]).collect();
        let d = w - drag.from;
        let (mut min, mut max, mut leg) = (drag.min, drag.max, drag.leg);
        let smallest = 100.0;
        match drag.grab {
            Grab::Body => {
                let ox = snap_move(min.x + d.x, max.x + d.x, &xs, snap_tol);
                let oy = snap_move(min.y + d.y, max.y + d.y, &ys, snap_tol);
                min += d + DVec2::new(ox, oy);
                max += d + DVec2::new(ox, oy);
            }
            Grab::Left => min.x = snap_axis(min.x + d.x, &xs, snap_tol).min(max.x - smallest),
            Grab::Right => max.x = snap_axis(max.x + d.x, &xs, snap_tol).max(min.x + smallest),
            Grab::Bottom => min.y = snap_axis(min.y + d.y, &ys, snap_tol).min(max.y - smallest),
            Grab::Top => max.y = snap_axis(max.y + d.y, &ys, snap_tol).max(min.y + smallest),
            Grab::Leg(_) => leg = ((leg + d) / 10.0).round() * 10.0,
        }
        drag.now = (min, max, leg);
    }
    if response.drag_stopped()
        && let Some(drag) = state.module_drag.take()
    {
        let (min, max, leg) = drag.now;
        match drag.grab {
            Grab::Leg(i) if leg != drag.leg => events.push(CanvasEvent::MoveLeg {
                id: drag.id,
                leg: i,
                at: leg,
            }),
            Grab::Leg(_) => {}
            _ if (min, max) != (drag.min, drag.max) => events.push(CanvasEvent::UpdateModule {
                id: drag.id,
                min,
                max,
            }),
            _ => {}
        }
    }
    // The board on the topmost shown benchwork layer at a point; legs
    // over beams.
    let bench = doc.benchwork();
    let near_part = 4.0 / view.scale as f64;
    let part_at = |w: DVec2| -> Option<usize> {
        let near = near_part;
        for &layer in &bench_layers {
            let mut hits: Vec<usize> = (0..bench.parts.len())
                .filter(|&i| {
                    bench.parts[i].kind.layer() == layer && on_outline(&bench.parts[i].outline, w, near)
                })
                .collect();
            hits.sort_by_key(|&i| bench.parts[i].kind != BenchPartKind::Leg);
            if let Some(&i) = hits.first() {
                return Some(i);
            }
        }
        None
    };
    // A drawn module at a point, only when none of its boards are shown:
    // otherwise a click between joists would look like picking the top.
    let module_at = |w: DVec2| -> Option<(u64, Option<usize>)> {
        if !state.show_benchwork || !bench_layers.is_empty() {
            return None;
        }
        drawn
            .iter()
            .filter(|d| w.cmpge(d.min).all() && w.cmple(d.max).all())
            .min_by(|a, b| {
                let area = |d: &DrawnModule| (d.max - d.min).x * (d.max - d.min).y;
                area(a).total_cmp(&area(b))
            })
            .map(|d| (d.id, None))
    };

    // --- Pan and zoom -------------------------------------------------------------
    let pan_button = response.dragged_by(egui::PointerButton::Middle)
        || response.dragged_by(egui::PointerButton::Secondary);
    let primary_pans = state.tool == Tool::Select
        && !state.box_select
        && state.module_drag.is_none()
        && state.board_drag.is_none()
        && response.dragged_by(egui::PointerButton::Primary);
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
                } else if let Some(i) = part_at(w) {
                    events.push(CanvasEvent::SelectPart(i));
                } else if let Some((id, leg)) = module_at(w) {
                    events.push(CanvasEvent::SelectModule { id, leg });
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
        Tool::Board => {
            let kind = state.board_kind;
            if kind.is_sheet() {
                if response.clicked()
                    && let Some(w) = response.interact_pointer_pos().map(world_at)
                {
                    state.draft.push(snap_to(w, None));
                }
                if response.double_clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    state.draft.dedup_by(|a, b| a.distance(*b) < 1.0);
                    if state.draft.len() >= 3 {
                        events.push(CanvasEvent::AddBoard {
                            kind,
                            a: DVec2::ZERO,
                            b: DVec2::ZERO,
                            outline: std::mem::take(&mut state.draft),
                        });
                    }
                    state.draft.clear();
                }
            } else if response.clicked()
                && let Some(w) = response.interact_pointer_pos().map(world_at)
            {
                let w = snap_to(w, None);
                if kind == BenchPartKind::Leg {
                    // One click: a leg of the set size, centred there.
                    let h = DVec2::new(layout.benchwork.leg_size / 2.0, 0.0);
                    events.push(CanvasEvent::AddBoard {
                        kind,
                        a: w - h,
                        b: w + h,
                        outline: Vec::new(),
                    });
                } else if let Some(&a) = state.draft.first() {
                    let b = board_end(a, w, modifiers.shift, state.board_length);
                    if a.distance(b) >= 1.0 {
                        events.push(CanvasEvent::AddBoard {
                            kind,
                            a,
                            b,
                            outline: Vec::new(),
                        });
                    }
                    state.draft.clear();
                } else {
                    state.draft.push(w);
                }
            }
        }
        Tool::Module => {
            let xs: Vec<f64> = module_rects.iter().flat_map(|r| [r.0.x, r.1.x]).collect();
            let ys: Vec<f64> = module_rects.iter().flat_map(|r| [r.0.y, r.1.y]).collect();
            let snap = |w: DVec2| DVec2::new(snap_axis(w.x, &xs, snap_tol), snap_axis(w.y, &ys, snap_tol));
            if response.drag_started_by(egui::PointerButton::Primary) {
                state.drag_from = response.interact_pointer_pos().map(world_at).map(snap);
            }
            if response.drag_stopped()
                && let (Some(a), Some(b)) = (state.drag_from.take(), pointer_world.map(snap))
                && (b - a).abs().min_element() >= 100.0
            {
                events.push(CanvasEvent::AddModule {
                    min: a.min(b),
                    max: a.max(b),
                });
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

    // The selected board.
    if state.show_benchwork
        && let Some(p) = sel.part.and_then(|p| bench.parts.get(p.index))
    {
        let outline: Vec<Pos2> = p.outline.iter().map(|&q| view.to_screen(rect, q)).collect();
        painter.add(egui::Shape::closed_line(
            outline,
            Stroke::new(2.5, pal().selected),
        ));
    }
    // The selected board's ends, a board being dragged or drawn.
    if state.show_benchwork {
        let s = &layout.benchwork;
        let selected = sel
            .module
            .zip(sel.board)
            .and_then(|(m, b)| layout.module(m).and_then(|m| m.boards.iter().find(|x| x.id == b)));
        if let Some(b) = selected {
            let mut shown = b.clone();
            if let Some(g) = state.board_drag.as_ref().filter(|g| g.board == b.id) {
                match g.end {
                    Some(0) => shown.a = g.now,
                    Some(_) => shown.b = g.now,
                    None => {
                        shown.a += g.now;
                        shown.b += g.now;
                        for p in &mut shown.outline {
                            *p += g.now;
                        }
                    }
                }
                let outline: Vec<Pos2> = shown
                    .footprint(s)
                    .iter()
                    .map(|&q| view.to_screen(rect, q))
                    .collect();
                painter.add(egui::Shape::closed_line(
                    outline,
                    Stroke::new(2.0, pal().selected),
                ));
                if !shown.kind.is_sheet() {
                    length_label(&painter, rect, view, shown.a, shown.b);
                }
            }
            if !shown.kind.is_sheet() {
                for p in [shown.a, shown.b] {
                    let c = view.to_screen(rect, p);
                    painter.rect_filled(
                        egui::Rect::from_center_size(c, Vec2::splat(7.0)),
                        1.0,
                        pal().selected,
                    );
                }
            }
        }
        if state.tool == Tool::Board
            && !state.board_kind.is_sheet()
            && let (Some(&a), Some(w)) = (state.draft.first(), pointer_world)
        {
            let b = board_end(a, snap_to(w, None), modifiers.shift, state.board_length);
            let mut preview = railcraft_core::HandBoard::timber(state.board_kind, a, b);
            preview.w = None;
            if a.distance(b) >= 1.0 {
                let outline: Vec<Pos2> = preview
                    .footprint(s)
                    .iter()
                    .map(|&q| view.to_screen(rect, q))
                    .collect();
                painter.add(egui::Shape::closed_line(
                    outline,
                    Stroke::new(1.5, pal().selected),
                ));
                length_label(&painter, rect, view, a, b);
            }
        }
    }

    // The selected drawn module, a module being drawn or dragged.
    if state.show_benchwork {
        let drag = state.module_drag;
        // With a board picked only that board is highlighted; the module
        // shows its outline again while it is being dragged.
        let dragging = |id: u64| drag.is_some_and(|g| g.id == id);
        for d in drawn
            .iter()
            .filter(|d| sel.module == Some(d.id) && (sel.part.is_none() || dragging(d.id)))
        {
            let (min, max, legs) = match drag.filter(|g| g.id == d.id) {
                Some(g) => {
                    let mut legs = d.legs.clone();
                    if let Grab::Leg(i) = g.grab {
                        legs[i] = g.now.2;
                    }
                    (g.now.0, g.now.1, legs)
                }
                None => (d.min, d.max, d.legs.clone()),
            };
            draw_module_outline(&painter, rect, view, min, max, true, false);
            let ls = (layout.benchwork.leg_size as f32 * view.scale).max(6.0);
            for (i, l) in legs.iter().enumerate() {
                let c = view.to_screen(rect, *l);
                let r = egui::Rect::from_center_size(c, Vec2::splat(ls + 4.0));
                if sel.leg == Some(i) {
                    painter.rect_filled(r, 1.0, pal().selected);
                } else {
                    painter.rect_stroke(r, 1.0, Stroke::new(1.5, pal().selected), egui::StrokeKind::Middle);
                }
            }
            if drag.is_some_and(|g| g.id == d.id) {
                size_label(&painter, rect, view, min, max);
            }
        }
        if state.tool == Tool::Module
            && let (Some(a), Some(b)) = (state.drag_from, pointer_world)
        {
            let xs: Vec<f64> = module_rects.iter().flat_map(|r| [r.0.x, r.1.x]).collect();
            let ys: Vec<f64> = module_rects.iter().flat_map(|r| [r.0.y, r.1.y]).collect();
            let b = DVec2::new(snap_axis(b.x, &xs, snap_tol), snap_axis(b.y, &ys, snap_tol));
            draw_module_outline(&painter, rect, view, a.min(b), a.max(b), false, true);
            size_label(&painter, rect, view, a.min(b), a.max(b));
        }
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
    if !state.draft.is_empty() && !(state.tool == Tool::Board && !state.board_kind.is_sheet()) {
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

/// A module drawn by hand, as built: its rectangle and where its legs stand.
struct DrawnModule {
    id: u64,
    min: DVec2,
    max: DVec2,
    legs: Vec<DVec2>,
}

fn drawn_modules(doc: &Document) -> Vec<DrawnModule> {
    let bench = doc.benchwork();
    doc.layout()
        .modules
        .iter()
        .map(|d| {
            let (min, max) = d.rect();
            let legs = match bench.modules.iter().position(|m| m.drawn == Some(d.id)) {
                Some(m) => bench
                    .parts
                    .iter()
                    .filter(|p| p.kind == BenchPartKind::Leg && p.module == m)
                    .map(|p| p.outline.iter().copied().sum::<DVec2>() / p.outline.len() as f64)
                    .collect(),
                None => d.legs.iter().flatten().map(|l| min + *l).collect(),
            };
            DrawnModule {
                id: d.id,
                min,
                max,
                legs,
            }
        })
        .collect()
}

/// Whether `p` is inside an outline, or within `near` of its edge (so thin
/// boards can be hit zoomed out).
fn on_outline(outline: &[DVec2], p: DVec2, near: f64) -> bool {
    let n = outline.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (outline[i], outline[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
        let ab = b - a;
        let t = ((p - a).dot(ab) / ab.length_squared().max(1e-9)).clamp(0.0, 1.0);
        if (a + ab * t).distance(p) <= near {
            return true;
        }
    }
    inside
}

/// The built parts of boards drawn by hand, with their board ids.
fn bench_parts_by_board(doc: &Document) -> impl Iterator<Item = (u64, &BenchPart)> {
    doc.benchwork()
        .parts
        .iter()
        .filter_map(|p| p.board.map(|b| (b, p)))
}

/// A point snapped to the nearest board corner or end within `tol`, else
/// onto the nearest board edge, else to whole millimetres. `skip`: the
/// board being moved.
fn snap_board(
    w: DVec2,
    corners: &[(u64, DVec2)],
    edges: &[(u64, DVec2, DVec2)],
    skip: Option<u64>,
    tol: f64,
) -> DVec2 {
    let near = |a: &f64, b: &f64| a.total_cmp(b);
    if let Some(c) = corners
        .iter()
        .filter(|(b, _)| Some(*b) != skip)
        .map(|&(_, c)| (c.distance(w), c))
        .filter(|(d, _)| *d <= tol)
        .min_by(|a, b| near(&a.0, &b.0))
    {
        return c.1;
    }
    if let Some(e) = edges
        .iter()
        .filter(|(b, ..)| Some(*b) != skip)
        .map(|&(_, a, b)| {
            let ab = b - a;
            let t = ((w - a).dot(ab) / ab.length_squared().max(1e-9)).clamp(0.0, 1.0);
            let p = a + ab * t;
            (p.distance(w), p)
        })
        .filter(|(d, _)| *d <= tol)
        .min_by(|a, b| near(&a.0, &b.0))
    {
        return e.1;
    }
    w.round()
}

/// Where a board drawn from `a` towards `w` ends: in 15° steps with Shift,
/// and as long as typed (when not 0).
fn board_end(a: DVec2, w: DVec2, steps: bool, length: f64) -> DVec2 {
    let d = w - a;
    let mut angle = d.y.atan2(d.x);
    if steps {
        let step = 15f64.to_radians();
        angle = (angle / step).round() * step;
    }
    let len = if length > 0.0 {
        length
    } else if steps {
        d.length().round()
    } else {
        return w;
    };
    a + DVec2::from_angle(angle) * len
}

/// "464 mm" next to a board being drawn or dragged.
fn length_label(painter: &egui::Painter, rect: egui::Rect, view: &View, a: DVec2, b: DVec2) {
    let at = view.to_screen(rect, (a + b) / 2.0) + Vec2::new(0.0, -12.0);
    let galley = painter.layout_no_wrap(
        format!("{:.0} mm", a.distance(b)),
        FontId::proportional(12.0),
        Color32::WHITE,
    );
    let r = Align2::CENTER_BOTTOM
        .anchor_size(at, galley.size())
        .expand2(Vec2::new(5.0, 2.0));
    painter.rect_filled(r, 3.0, pal().selected);
    painter.galley(r.min + Vec2::new(5.0, 2.0), galley, Color32::WHITE);
}

/// A coordinate snapped to the nearest edge within `tol`, else to 10 mm.
fn snap_axis(v: f64, edges: &[f64], tol: f64) -> f64 {
    edges
        .iter()
        .copied()
        .filter(|e| (e - v).abs() <= tol)
        .min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()))
        .unwrap_or_else(|| (v / 10.0).round() * 10.0)
}

/// How far to shift a span (lo..hi) being moved so one of its sides lands
/// on a nearby edge, else so `lo` lands on 10 mm.
fn snap_move(lo: f64, hi: f64, edges: &[f64], tol: f64) -> f64 {
    edges
        .iter()
        .flat_map(|&e| [e - lo, e - hi])
        .filter(|o| o.abs() <= tol)
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
        .unwrap_or_else(|| (lo / 10.0).round() * 10.0 - lo)
}

fn draw_module_outline(
    painter: &egui::Painter,
    rect: egui::Rect,
    view: &View,
    min: DVec2,
    max: DVec2,
    handles: bool,
    fill: bool,
) {
    let color = pal().selected;
    let (a, b) = (
        view.to_screen(rect, DVec2::new(min.x, max.y)),
        view.to_screen(rect, DVec2::new(max.x, min.y)),
    );
    let r = egui::Rect::from_two_pos(a, b);
    // A selected module is only outlined, so it isn't mistaken for its
    // table top; one being drawn is filled lightly.
    if fill {
        painter.rect_filled(r, 0.0, color.gamma_multiply(0.08));
    }
    let width = if fill { 2.0 } else { 1.5 };
    painter.add(egui::Shape::dashed_line(
        &[
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
            r.left_top(),
        ],
        Stroke::new(width, color),
        8.0,
        4.0,
    ));
    if handles {
        for c in [
            r.left_center(),
            r.right_center(),
            r.center_top(),
            r.center_bottom(),
        ] {
            painter.rect_filled(egui::Rect::from_center_size(c, Vec2::splat(8.0)), 1.0, color);
        }
    }
}

/// "1200 × 600 mm" above a module being drawn or dragged.
fn size_label(painter: &egui::Painter, rect: egui::Rect, view: &View, min: DVec2, max: DVec2) {
    let size = max - min;
    let at = view.to_screen(rect, DVec2::new((min.x + max.x) / 2.0, max.y)) - Vec2::new(0.0, 8.0);
    let galley = painter.layout_no_wrap(
        format!("{:.0} × {:.0} mm", size.x, size.y),
        FontId::proportional(12.0),
        Color32::WHITE,
    );
    let r = Align2::CENTER_BOTTOM
        .anchor_size(at, galley.size())
        .expand2(Vec2::new(5.0, 2.0));
    painter.rect_filled(r, 3.0, pal().selected);
    painter.galley(r.min + Vec2::new(5.0, 2.0), galley, Color32::WHITE);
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

#[cfg(test)]
mod module_snap_tests {
    use super::*;

    #[test]
    fn edges_snap_to_nearby_module_edges_else_to_10_mm() {
        let edges = [1000.0, 1650.0];
        assert_eq!(
            snap_axis(1004.0, &edges, 8.0),
            1000.0,
            "onto the neighbour's edge"
        );
        assert_eq!(snap_axis(1014.0, &edges, 8.0), 1010.0, "out of reach: 10 mm grid");
        assert_eq!(snap_axis(-96.0, &[], 8.0), -100.0);
    }

    #[test]
    fn thin_boards_are_hit_inside_or_near_their_edge() {
        // An 18 mm wide beam along x.
        let beam = [
            DVec2::new(0.0, 0.0),
            DVec2::new(1000.0, 0.0),
            DVec2::new(1000.0, 18.0),
            DVec2::new(0.0, 18.0),
        ];
        assert!(on_outline(&beam, DVec2::new(500.0, 9.0), 0.0), "inside");
        assert!(
            on_outline(&beam, DVec2::new(500.0, 25.0), 8.0),
            "near enough zoomed out"
        );
        assert!(!on_outline(&beam, DVec2::new(500.0, 40.0), 8.0));
        assert!(!on_outline(&beam, DVec2::new(1100.0, 9.0), 8.0));
    }

    #[test]
    fn board_points_snap_to_corners_then_edges_then_millimetres() {
        let corners = [(1, DVec2::new(100.0, 0.0)), (2, DVec2::new(500.0, 500.0))];
        let edges = [(1, DVec2::new(0.0, 0.0), DVec2::new(0.0, 1000.0))];
        assert_eq!(
            snap_board(DVec2::new(103.0, 2.0), &corners, &edges, None, 8.0),
            DVec2::new(100.0, 0.0)
        );
        // The board being moved doesn't snap to itself.
        assert_eq!(
            snap_board(DVec2::new(103.0, 2.0), &corners, &edges, Some(1), 8.0),
            DVec2::new(103.0, 2.0)
        );
        assert_eq!(
            snap_board(DVec2::new(5.0, 400.0), &corners, &edges, None, 8.0),
            DVec2::new(0.0, 400.0)
        );
        assert_eq!(
            snap_board(DVec2::new(250.4, 250.6), &corners, &edges, None, 8.0),
            DVec2::new(250.0, 251.0)
        );
    }

    #[test]
    fn a_typed_length_and_shift_steps_set_where_a_board_ends() {
        let a = DVec2::ZERO;
        assert_eq!(
            board_end(a, DVec2::new(300.0, 7.0), false, 0.0),
            DVec2::new(300.0, 7.0)
        );
        let b = board_end(a, DVec2::new(300.0, 7.0), true, 0.0);
        assert!((b - DVec2::new(300.0, 0.0)).length() < 0.2, "{b}");
        let b = board_end(a, DVec2::new(10.0, 10.5), true, 464.0);
        let expect = DVec2::from_angle(45f64.to_radians()) * 464.0;
        assert!((b - expect).length() < 1e-9, "{b}");
    }

    #[test]
    fn a_moved_module_lands_against_its_neighbour() {
        // A module 0..500 dragged to 497..997: its right side is near
        // the neighbour's left edge at 1000, so it shifts 3 mm.
        assert_eq!(snap_move(497.0, 997.0, &[1000.0], 8.0), 3.0);
        // Its left side near 1000 instead.
        assert_eq!(snap_move(1005.0, 1505.0, &[1000.0], 8.0), -5.0);
        // Nothing near: its left side on 10 mm.
        assert_eq!(snap_move(123.0, 623.0, &[1000.0], 8.0), -3.0);
    }
}
