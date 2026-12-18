// No console window next to the app on Windows (debug builds keep it, for logs).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod canvas;
mod operate;
mod panels;
mod selection;
mod trains_panel;
mod turnouts_panel;
mod view3d;

pub use railcraft_ui::{icons, theme};

use canvas::{CanvasEvent, CanvasState, ColorMode, Tool};
use eframe::egui::{self, Margin, RichText};
use icons::Icon;
use railcraft_control::{Operation, SharedOperation, StationChoice};
use railcraft_core::{LayerId, glam::DVec2, snap::free_connectors};
use railcraft_core::{PieceGeometry, Pose};
use railcraft_document::{
    BoardChanges, ConnectionPlan, Document, EndRef, ModuleChanges, ShapeStyle, SharedDocument,
};
use railcraft_mcp::{DEFAULT_PORT, RailCraftServer, serve_http};
use selection::{Selection, first_open_end};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("RailCraft")
            .with_icon(std::sync::Arc::new(
                eframe::icon_data::from_png_bytes(include_bytes!("../../../packaging/icons/railcraft.png"))
                    .expect("the app icon is a valid PNG"),
            ))
            .with_inner_size([1440.0, 900.0]),
        ..Default::default()
    };
    eframe::run_native(
        "RailCraft",
        options,
        Box::new(|cc| Ok(Box::new(RailCraftApp::new(cc)))),
    )
}

#[derive(Debug, Clone)]
enum McpStatus {
    Starting,
    Running(SocketAddr),
    Failed(String),
    Disabled,
}

/// File actions run after the frame, outside the document lock, because
/// the file dialog blocks and agents must not wait on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileAction {
    Open,
    Save,
    SaveAs,
    ExportModel,
}

/// Designing the layout, or driving trains on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Design,
    Operate,
}

/// What the central area shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Plan,
    ThreeD,
}

/// The panels of the right-hand dock. They come in two tab groups:
/// Properties and Heights on top, Layers, Blocks and Parts below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Properties,
    Heights,
    Benchwork,
    Layers,
    Blocks,
    Turnouts,
    Parts,
}

impl Pane {
    pub const TOP: [Pane; 3] = [Pane::Properties, Pane::Heights, Pane::Benchwork];
    pub const BOTTOM: [Pane; 4] = [Pane::Layers, Pane::Blocks, Pane::Turnouts, Pane::Parts];

    pub fn title(self) -> &'static str {
        match self {
            Pane::Properties => "Properties",
            Pane::Heights => "Heights",
            Pane::Benchwork => "Benchwork",
            Pane::Layers => "Layers",
            Pane::Blocks => "Blocks",
            Pane::Turnouts => "Areas",
            Pane::Parts => "Parts",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Pane::Properties => Icon::Properties,
            Pane::Heights => Icon::Heights,
            Pane::Benchwork => Icon::Bench,
            Pane::Layers => Icon::Layers,
            Pane::Blocks => Icon::Blocks,
            Pane::Turnouts => Icon::Turnout,
            Pane::Parts => Icon::Parts,
        }
    }

    pub fn on_top(self) -> bool {
        Self::TOP.contains(&self)
    }
}

/// Which panels are open.
pub struct Dock {
    pub top: Option<Pane>,
    pub bottom: Option<Pane>,
    pub library: bool,
    /// Tab hides every panel, for the most canvas.
    pub hidden: bool,
}

impl Dock {
    fn is_open(&self, pane: Pane) -> bool {
        self.top == Some(pane) || self.bottom == Some(pane)
    }

    /// Open a panel in its group, or close it if it is showing.
    fn toggle(&mut self, pane: Pane) {
        self.hidden = false;
        let slot = if pane.on_top() {
            &mut self.top
        } else {
            &mut self.bottom
        };
        *slot = if *slot == Some(pane) { None } else { Some(pane) };
    }

    fn show(&mut self, pane: Pane) {
        self.hidden = false;
        if pane.on_top() {
            self.top = Some(pane);
        } else {
            self.bottom = Some(pane);
        }
    }
}

/// A layer or block whose name is being edited in its list.
pub enum Renaming {
    Layer(u64, String),
    Block(u64, String),
}

/// Which plan is cached: the two ends and the document revision.
type PlanKey = (EndRef, EndRef, u64);

struct RailCraftApp {
    /// Shared with the MCP server: agent edits appear here live.
    doc: SharedDocument,
    /// Index into the document's track systems shown in the library.
    current_system: usize,
    library_filter: String,
    canvas: CanvasState,
    sel: Selection,
    dock: Dock,
    /// Layer new track pieces go on (None: the first track layer).
    active_track: Option<u64>,
    /// Layer new shapes go on (None: the first drawing layer).
    active_drawing: Option<u64>,
    /// Layer highlighted in the Layers panel (target of its buttons).
    layer_sel: Option<u64>,
    renaming: Option<Renaming>,
    /// The planned connection between the two selected ends, kept until
    /// the ends or the document change: (from, to, revision) and the plan.
    plan: Option<(PlanKey, Result<ConnectionPlan, String>)>,
    view_mode: ViewMode,
    view3d: view3d::View3d,
    /// The GPU, for the 3D view (none when running without wgpu).
    render_state: Option<eframe::egui_wgpu::RenderState>,
    /// Size of the canvas last frame, for Fit.
    canvas_size: Option<egui::Vec2>,
    mcp: Arc<Mutex<McpStatus>>,
    mode: Mode,
    /// Operating the layout; shared with the MCP server.
    op: SharedOperation,
    /// The command station picked in the Operate panel.
    station: StationChoice,
    /// Finding or testing a network command station, in the background.
    station_check: operate::SharedCheck,
    /// Finding a loco to drive in the Operate panel.
    loco_filter: String,
    /// The loco in the cab: name, collection id or address.
    cab: Option<String>,
    /// Waiting for a block to be clicked on the plan.
    pick: Option<operate::Pick>,
    place_form: operate::PlaceForm,
    /// Document revision the operation was last told about.
    op_revision: u64,
    /// The last layout load the view was fitted to (see `Document::loaded`).
    fitted_load: Option<u64>,
    /// Last error or notice, shown in the status bar.
    message: Option<String>,
    pending: Option<FileAction>,
}

impl RailCraftApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        let doc = Document::new().shared();
        let mcp = Arc::new(Mutex::new(McpStatus::Starting));
        let repaint = cc.egui_ctx.clone();
        let op = Operation::new(
            railcraft_roster::last_collection(),
            Arc::new(move || repaint.request_repaint()),
        )
        .shared();
        start_mcp_server(doc.clone(), op.clone(), cc.egui_ctx.clone(), mcp.clone());
        Self {
            doc,
            current_system: 0,
            library_filter: String::new(),
            canvas: CanvasState::default(),
            sel: Selection::default(),
            dock: Dock {
                top: Some(Pane::Properties),
                bottom: Some(Pane::Layers),
                library: true,
                hidden: false,
            },
            active_track: None,
            active_drawing: None,
            layer_sel: None,
            renaming: None,
            canvas_size: None,
            plan: None,
            view_mode: ViewMode::Plan,
            view3d: view3d::View3d::default(),
            render_state: cc.wgpu_render_state.clone(),
            mcp,
            mode: Mode::Design,
            op,
            station: StationChoice::default(),
            station_check: Default::default(),
            loco_filter: String::new(),
            cab: None,
            pick: None,
            place_form: Default::default(),
            op_revision: 0,
            fitted_load: None,
            message: None,
            pending: None,
        }
    }

    /// Show the result of an operation: clear the message or show the error.
    fn report<T>(&mut self, result: Result<T, railcraft_document::OpError>) -> Option<T> {
        match result {
            Ok(v) => {
                self.message = None;
                Some(v)
            }
            Err(e) => {
                self.message = Some(e.to_string());
                None
            }
        }
    }

    /// Where the next piece from the library goes: the selected end, else
    /// an open end of the selected piece, else the last open end.
    fn attach_target(&self, doc: &Document) -> Option<EndRef> {
        if let Some(end) = self.sel.end {
            return Some(end);
        }
        if let Some(piece) = self.sel.single_piece()
            && let Some(end) = first_open_end(doc, piece, None)
        {
            return Some(end);
        }
        free_connectors(doc.layout())
            .last()
            .map(|&(id, connector, _)| EndRef {
                piece: id.0,
                connector,
            })
    }

    /// Add a catalog piece at the attach target and select its far end,
    /// so clicking more pieces keeps extending the track.
    fn append_piece(&mut self, doc: &mut Document, article: &str) {
        let system = doc.systems()[self.current_system].id.clone();
        let target = self.attach_target(doc);
        let result = doc.add_piece(&system, article, target, None, None, self.active_track);
        if let Some(piece) = self.report(result) {
            self.sel = match first_open_end(doc, piece.id, None) {
                Some(end) => Selection::at_end(end),
                None => Selection::piece(piece.id),
            };
        }
    }

    /// Delete the selection, then select the end it freed, so pressing
    /// Delete again keeps removing track piece by piece.
    fn delete_selected(&mut self, doc: &mut Document) {
        if let (Some(module), Some(board)) = (self.sel.module, self.sel.board) {
            let result = doc.delete_board(module, board);
            if self.report(result).is_some() {
                self.sel.clear();
            }
            return;
        }
        if let Some(id) = self.sel.module {
            match self.sel.leg {
                Some(leg) => {
                    let result = doc.remove_leg(id, leg);
                    if self.report(result).is_some() {
                        self.sel.leg = None;
                    }
                }
                None => {
                    let result = doc.delete_module(id);
                    if self.report(result).is_some() {
                        self.sel.clear();
                    }
                }
            }
            return;
        }
        let pieces: Vec<u64> = self.sel.pieces.iter().copied().collect();
        let shapes: Vec<u64> = self.sel.shapes.iter().copied().collect();
        let mut next = None;
        if !pieces.is_empty() {
            let result = doc.delete_pieces(&pieces);
            match self.report(result) {
                Some(r) => next = r.freed_ends.first().copied(),
                None => return,
            }
        }
        if !shapes.is_empty() {
            let result = doc.delete_shapes(&shapes);
            if self.report(result).is_none() {
                return;
            }
        }
        self.sel = next.map(Selection::at_end).unwrap_or_default();
    }

    fn flip_selected(&mut self, doc: &mut Document) {
        if let Some(id) = self.sel.single_piece() {
            let result = doc.flip_piece(id);
            self.report(result);
            self.sel.end = first_open_end(doc, id, None);
        }
    }

    fn block_from_selection(&mut self, doc: &mut Document) {
        let pieces: Vec<u64> = self.sel.pieces.iter().copied().collect();
        if pieces.is_empty() {
            return;
        }
        let result = doc.create_block(None, &pieces, None);
        if self.report(result).is_some() {
            if self.canvas.color_mode == ColorMode::Layer {
                self.canvas.color_mode = ColorMode::Block;
            }
            self.dock.show(Pane::Blocks);
        }
    }

    /// The plan for joining the two selected ends, worked out once per
    /// pair of ends and document revision.
    fn connection_plan(&mut self, doc: &Document) -> Option<&Result<ConnectionPlan, String>> {
        let (Some(from), Some(to)) = (self.sel.end, self.sel.other_end) else {
            self.plan = None;
            return None;
        };
        let key = (from, to, doc.revision());
        if self.plan.as_ref().is_none_or(|(k, _)| *k != key) {
            let plan = doc.plan_connection(from, to, None).map_err(|e| e.to_string());
            self.plan = Some((key, plan));
        }
        self.plan.as_ref().map(|(_, p)| p)
    }

    /// Lay the planned connection and select the new pieces, so Delete
    /// takes them out again.
    fn connect_selected_ends(&mut self, doc: &mut Document) {
        let (Some(from), Some(to)) = (self.sel.end, self.sel.other_end) else {
            return;
        };
        let result = doc.connect_ends(from, to, None);
        if let Some(r) = self.report(result) {
            self.sel = Selection {
                pieces: r.pieces.iter().map(|p| p.id).collect(),
                ..Default::default()
            };
            if !r.joined {
                self.message = Some(format!(
                    "Laid {} pieces; a {:.1} mm gap remains",
                    r.pieces.len(),
                    r.gap_mm
                ));
            }
        }
    }

    /// The planned pieces with their geometry, for the canvas preview.
    fn plan_preview(&self, doc: &Document) -> Vec<(PieceGeometry, Pose)> {
        let Some((_, Ok(plan))) = &self.plan else {
            return Vec::new();
        };
        if self.sel.other_end.is_none() {
            return Vec::new();
        }
        plan.pieces
            .iter()
            .filter_map(|p| {
                let sys = doc.systems().iter().find(|s| s.id == p.system)?;
                let geometry = sys.piece(&p.article)?.geometry.clone();
                Some((geometry, Pose::new(p.x, p.y, p.rotation_deg.to_radians())))
            })
            .collect()
    }

    fn select_all(&mut self, doc: &Document) {
        let l = doc.layout();
        self.sel = Selection {
            pieces: l
                .pieces
                .iter()
                .filter(|p| l.is_editable(p.layer))
                .map(|p| p.id.0)
                .collect(),
            shapes: l
                .shapes
                .iter()
                .filter(|s| l.is_editable(s.layer))
                .map(|s| s.id.0)
                .collect(),
            ..Default::default()
        };
    }

    fn new_layout(&mut self, doc: &mut Document) {
        doc.new_layout("Untitled");
        self.sel.clear();
        self.canvas.view = canvas::View::default();
    }

    /// What was clicked on the plan makes its layer the current one in the
    /// Layers pane (and, for track and drawings, where new items go).
    fn follow_selection_layer(&mut self, doc: &Document) {
        let l = doc.layout();
        let layer = if let Some(p) = self.sel.part {
            l.bench_layer(p.kind.layer()).map(|x| x.id)
        } else if let Some(&id) = self.sel.pieces.iter().next() {
            l.piece(railcraft_core::PieceId(id)).map(|p| p.layer)
        } else if let Some(&id) = self.sel.shapes.iter().next() {
            l.shape(railcraft_core::ShapeId(id)).map(|s| s.layer)
        } else if self.sel.module.is_some() {
            l.bench_layer(railcraft_core::BenchLayer::Frame).map(|x| x.id)
        } else {
            None
        };
        let Some(id) = layer else {
            return;
        };
        self.layer_sel = Some(id.0);
        if let Some(layer) = l.layer(id)
            && layer.generated.is_none()
        {
            if layer.kind.holds_track() {
                self.active_track = Some(id.0);
            } else {
                self.active_drawing = Some(id.0);
            }
        }
    }

    /// Select a board built by hand (and show it in Properties).
    fn select_board(&mut self, doc: &Document, module: u64, board: u64) {
        let part = doc
            .benchwork()
            .parts
            .iter()
            .enumerate()
            .find(|(_, p)| p.board == Some(board))
            .map(|(index, p)| selection::PartRef {
                index,
                kind: p.kind,
                at: selection::centre(&p.outline),
            });
        self.sel = Selection {
            module: Some(module),
            board: Some(board),
            part,
            ..Default::default()
        };
        self.canvas.show_benchwork = true;
        self.dock.show(Pane::Properties);
    }

    fn apply_canvas_event(&mut self, doc: &mut Document, event: CanvasEvent) {
        match event {
            CanvasEvent::SelectPiece { id, at, additive } => {
                if additive {
                    self.sel.toggle_piece(id);
                } else {
                    // Selecting a piece also picks its open end nearest the
                    // click, so the next library piece goes on that side.
                    self.sel = Selection::piece(id);
                    self.sel.end = nearest_open_end(doc, id, at);
                }
            }
            CanvasEvent::SelectEnd { end, additive } => match self.sel.end {
                // Shift-click a second end: the two ends to connect.
                Some(first) if additive && first != end => self.sel.other_end = Some(end),
                _ => self.sel = Selection::at_end(end),
            },
            CanvasEvent::SelectShape { id, additive } => {
                if additive {
                    self.sel.toggle_shape(id);
                } else {
                    self.sel = Selection {
                        shapes: [id].into(),
                        ..Default::default()
                    };
                }
            }
            CanvasEvent::SelectBox {
                pieces,
                shapes,
                additive,
            } => {
                if !additive {
                    self.sel.clear();
                }
                self.sel.pieces.extend(pieces);
                self.sel.shapes.extend(shapes);
                self.sel.end = None;
            }
            CanvasEvent::ClearSelection => self.sel.clear(),
            CanvasEvent::AddModule { min, max } => {
                let enabled = doc.layout().benchwork.enabled;
                let result = doc.create_module(None, min.x, min.y, max.x, max.y);
                if let Some(m) = self.report(result) {
                    self.sel = Selection::module(m.id.expect("drawn"), None);
                    self.canvas.show_benchwork = true;
                    self.dock.show(Pane::Properties);
                    if !enabled {
                        self.message =
                            Some("The benchwork is switched on: the module is built under the track.".into());
                    }
                }
            }
            CanvasEvent::SelectPart(index) => {
                let bench = doc.benchwork();
                let Some(part) = bench.parts.get(index) else {
                    return;
                };
                let drawn = bench.modules.get(part.module).and_then(|m| m.drawn);
                // A leg of a drawn module is also that leg, to move or remove.
                let leg = (part.kind == railcraft_core::BenchPartKind::Leg)
                    .then(|| {
                        bench
                            .parts
                            .iter()
                            .enumerate()
                            .filter(|(_, p)| {
                                p.kind == railcraft_core::BenchPartKind::Leg && p.module == part.module
                            })
                            .position(|(i, _)| i == index)
                    })
                    .flatten();
                // In a module built by hand a leg is a board like any other.
                let by_hand = bench.modules.get(part.module).is_some_and(|m| m.by_hand);
                self.sel = Selection {
                    module: drawn,
                    leg: if by_hand { None } else { drawn.and(leg) },
                    part: Some(selection::PartRef {
                        index,
                        kind: part.kind,
                        at: selection::centre(&part.outline),
                    }),
                    board: part.board,
                    ..Default::default()
                };
                self.dock.show(Pane::Properties);
            }
            CanvasEvent::AddBoard { kind, a, b, outline } => {
                let at = if outline.is_empty() {
                    (a + b) / 2.0
                } else {
                    outline.iter().copied().sum::<railcraft_core::glam::DVec2>() / outline.len() as f64
                };
                let inside = |m: &&railcraft_core::BenchModule| {
                    let (min, max) = m.rect();
                    at.cmpge(min).all() && at.cmple(max).all()
                };
                let modules: Vec<&railcraft_core::BenchModule> =
                    doc.layout().modules.iter().filter(inside).collect();
                let Some(module) = modules.iter().find(|m| m.by_hand).map(|m| m.id) else {
                    self.message = Some(match modules.first() {
                        Some(m) => format!(
                            "{} is generated: select it and click Build by hand, then draw its boards.",
                            m.name
                        ),
                        None => "Boards go in a module built by hand: draw a module (M), then Build by hand in its Properties.".into(),
                    });
                    return;
                };
                let changes = if outline.is_empty() {
                    BoardChanges {
                        x1: Some(a.x),
                        y1: Some(a.y),
                        x2: Some(b.x),
                        y2: Some(b.y),
                        ..Default::default()
                    }
                } else {
                    BoardChanges {
                        outline: Some(outline.iter().map(|p| [p.x, p.y]).collect()),
                        ..Default::default()
                    }
                };
                let result = doc.add_board(module, kind, &changes);
                if let Some(board) = self.report(result) {
                    self.select_board(doc, module, board.id);
                }
            }
            CanvasEvent::UpdateBoard {
                module,
                board,
                changes,
            } => {
                let result = doc.update_board(module, board, &changes);
                self.report(result);
            }
            CanvasEvent::SelectModule { id, leg } => {
                self.sel = Selection::module(id, leg);
                self.dock.show(Pane::Properties);
            }
            CanvasEvent::UpdateModule { id, min, max } => {
                let result = doc.update_module(
                    id,
                    &ModuleChanges {
                        x1: Some(min.x),
                        y1: Some(min.y),
                        x2: Some(max.x),
                        y2: Some(max.y),
                        ..Default::default()
                    },
                );
                self.report(result);
            }
            CanvasEvent::MoveLeg { id, leg, at } => {
                let result = doc.move_leg(id, leg, at.x, at.y);
                if self.report(result).is_some() {
                    self.sel = Selection::module(id, Some(leg));
                }
            }
            CanvasEvent::Block { block, at } => self.block_clicked(block, at),
            CanvasEvent::ToggleSwitch(piece) => {
                let r = self.op.toggle_switch(piece);
                match r {
                    Ok(_) => self.message = None,
                    Err(e) => self.message = Some(e.to_string()),
                }
            }
            CanvasEvent::AddShape(geometry) => {
                let current = self
                    .layer_sel
                    .and_then(|id| doc.layout().layer(railcraft_core::LayerId(id)));
                let generated = current.filter(|l| l.generated.is_some()).map(|l| l.name.clone());
                let result = doc.add_shape(self.active_drawing, &geometry, &ShapeStyle::default());
                if let Some(shape) = self.report(result) {
                    if let Some(name) = generated {
                        let to = doc
                            .layout()
                            .layer(railcraft_core::LayerId(shape.layer))
                            .map_or("another layer".into(), |l| l.name.clone());
                        self.message = Some(format!(
                            "{name} is made from the track and can't hold drawings, so this one went on {to}. \
                             To draw boards, use the Board tool (B) in a module built by hand."
                        ));
                    }
                    self.sel = Selection {
                        shapes: [shape.id].into(),
                        ..Default::default()
                    };
                    // A label needs its text typed; go back to selecting.
                    if self.canvas.tool == Tool::Text {
                        self.canvas.set_tool(Tool::Select);
                        self.dock.show(Pane::Properties);
                    }
                }
            }
        }
    }

    fn keyboard(&mut self, ui: &egui::Ui, doc: &mut Document) {
        if ui.ctx().memory(|m| m.focused().is_some()) {
            return;
        }
        // Space is the emergency stop while operating, in either mode.
        if self.op.is_running() && ui.input(|i| i.key_pressed(egui::Key::Space)) {
            self.emergency_stop();
        }
        if self.mode == Mode::Operate {
            // Esc cancels picking a block first, then leaves Operate.
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) && self.pick.take().is_none() {
                self.set_mode(Mode::Design);
            }
            return;
        }
        let keys = ui.input(|i| {
            let plain = |k| i.key_pressed(k) && i.modifiers.is_none();
            let cmd = |k| i.key_pressed(k) && i.modifiers.command;
            [
                i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace),
                i.key_pressed(egui::Key::Escape),
                plain(egui::Key::F),
                cmd(egui::Key::S),
                cmd(egui::Key::O),
                cmd(egui::Key::A),
                plain(egui::Key::B),
                plain(egui::Key::H),
                plain(egui::Key::N),
                plain(egui::Key::C) || i.key_pressed(egui::Key::Enter),
                plain(egui::Key::Tab),
                plain(egui::Key::V),
                plain(egui::Key::R),
                plain(egui::Key::P),
                plain(egui::Key::L),
                plain(egui::Key::T),
                plain(egui::Key::Num3),
                plain(egui::Key::M),
                plain(egui::Key::B),
            ]
        });
        let [
            delete,
            escape,
            flip,
            save,
            open,
            all,
            block,
            heights,
            articles,
            connect,
            tab,
            v,
            r,
            p,
            l,
            t,
            three_d,
            m,
            b,
        ] = keys;
        if three_d {
            self.toggle_3d();
        }
        if delete {
            self.delete_selected(doc);
        }
        if connect {
            self.connect_selected_ends(doc);
        }
        if escape && !self.canvas.cancel_draft() {
            if self.sel.other_end.is_some() {
                self.sel.other_end = None;
            } else if self.canvas.tool != Tool::Select {
                self.canvas.set_tool(Tool::Select);
            } else {
                self.sel.clear();
            }
        }
        if flip {
            self.flip_selected(doc);
        }
        if save {
            self.pending = Some(FileAction::Save);
        }
        if open {
            self.pending = Some(FileAction::Open);
        }
        if all {
            self.select_all(doc);
        }
        if block {
            self.block_from_selection(doc);
        }
        if heights {
            self.canvas.show_heights = !self.canvas.show_heights;
        }
        if articles {
            self.canvas.show_articles = !self.canvas.show_articles;
        }
        if tab {
            self.dock.hidden = !self.dock.hidden;
        }
        for (pressed, tool) in [
            (v, Tool::Select),
            (r, Tool::Rect),
            (p, Tool::Polygon),
            (l, Tool::Polyline),
            (t, Tool::Text),
            (m, Tool::Module),
            (b, Tool::Board),
        ] {
            if pressed {
                self.canvas.set_tool(tool);
            }
        }
    }

    // --- Bars ---------------------------------------------------------------------------

    /// Menus on the left, the file name in the middle, agent access on the right.
    fn menu_bar(&mut self, ui: &mut egui::Ui, doc: &mut Document) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("New").clicked() {
                    self.new_layout(doc);
                }
                if ui.button("Open…            ⌘O").clicked() {
                    self.pending = Some(FileAction::Open);
                }
                ui.separator();
                if ui.button("Save              ⌘S").clicked() {
                    self.pending = Some(FileAction::Save);
                }
                if ui.button("Save as…").clicked() {
                    self.pending = Some(FileAction::SaveAs);
                }
                ui.separator();
                if ui.button("Export 3D model…").clicked() {
                    self.pending = Some(FileAction::ExportModel);
                }
            });
            ui.menu_button("Edit", |ui| {
                let has_sel = !self.sel.is_empty();
                if ui
                    .add_enabled(has_sel, egui::Button::new("Delete            Del"))
                    .clicked()
                {
                    self.delete_selected(doc);
                }
                let single = self.sel.single_piece().is_some();
                if ui
                    .add_enabled(single, egui::Button::new("Flip piece        F"))
                    .clicked()
                {
                    self.flip_selected(doc);
                }
                let pieces = !self.sel.pieces.is_empty();
                if ui
                    .add_enabled(pieces, egui::Button::new("Make block        B"))
                    .clicked()
                {
                    self.block_from_selection(doc);
                }
                ui.separator();
                if ui.button("Select all       ⌘A").clicked() {
                    self.select_all(doc);
                }
                if ui
                    .add_enabled(has_sel, egui::Button::new("Deselect          Esc"))
                    .clicked()
                {
                    self.sel.clear();
                }
            });
            ui.menu_button("View", |ui| {
                ui.radio_value(&mut self.view_mode, ViewMode::Plan, "Plan                3");
                ui.radio_value(&mut self.view_mode, ViewMode::ThreeD, "3D model         3");
                ui.separator();
                for mode in ColorMode::ALL {
                    ui.radio_value(
                        &mut self.canvas.color_mode,
                        mode,
                        format!("Colour by {}", mode.label()),
                    );
                }
                ui.separator();
                ui.checkbox(&mut self.canvas.show_heights, "Height labels        H");
                ui.checkbox(&mut self.canvas.show_articles, "Article numbers      N");
                ui.checkbox(&mut self.canvas.show_benchwork, "Benchwork");
                ui.separator();
                ui.checkbox(&mut self.dock.library, "Library");
                for pane in Pane::TOP.into_iter().chain(Pane::BOTTOM) {
                    let mut open = self.dock.is_open(pane);
                    if ui.checkbox(&mut open, pane.title()).changed() {
                        self.dock.toggle(pane);
                    }
                }
                let mut hidden = self.dock.hidden;
                if ui.checkbox(&mut hidden, "Hide panels          Tab").changed() {
                    self.dock.hidden = hidden;
                }
                ui.separator();
                if ui.button("Fit layout").clicked() {
                    self.fit_view(ui, doc);
                }
                if ui.button("Reset view").clicked() {
                    self.canvas.view = canvas::View::default();
                }
                ui.separator();
                ui.menu_button("Theme", theme::menu);
            });

            let file = doc
                .path()
                .and_then(|p| p.file_name())
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_else(|| doc.layout().name.clone());
            let dirty = if doc.has_unsaved_changes() { "  •" } else { "" };
            let title = format!("{file}{dirty}");
            let rect = ui.max_rect();
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                title,
                egui::FontId::proportional(12.5),
                theme::text(),
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.agent_chip(ui)
            });
        });
    }

    fn agent_chip(&self, ui: &mut egui::Ui) {
        let status = self.mcp.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let (color, text, tip) = match &status {
            McpStatus::Starting => (
                theme::warn(),
                "Agent".to_owned(),
                "Starting the MCP server…".to_owned(),
            ),
            McpStatus::Running(addr) => (
                theme::ok(),
                format!("Agent :{}", addr.port()),
                format!(
                    "Agents can edit this layout over MCP at http://{addr}/mcp\n\
                     claude mcp add --transport http railcraft http://{addr}/mcp"
                ),
            ),
            McpStatus::Failed(e) => (
                theme::error(),
                "Agent".to_owned(),
                format!("Agent access failed: {e}"),
            ),
            McpStatus::Disabled => (
                theme::text_weak(),
                "Agent off".to_owned(),
                "RAILCRAFT_MCP_PORT=off".to_owned(),
            ),
        };
        ui.label(RichText::new(text).color(theme::text_weak()))
            .on_hover_text(tip);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 3.5, color);
    }

    /// Context options, like PhotoCraft's options bar: what the current tool
    /// and selection allow on the left, view options on the right.
    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        if mode == Mode::Operate {
            self.sel.clear();
            self.canvas.set_tool(Tool::Select);
            self.view_mode = ViewMode::Plan;
        }
    }

    fn options_bar(&mut self, ui: &mut egui::Ui, doc: &mut Document) {
        ui.horizontal_centered(|ui| {
            let mut mode = self.mode;
            ui.selectable_value(&mut mode, Mode::Design, RichText::new("Design").strong())
                .on_hover_text("Draw and edit the layout");
            ui.selectable_value(&mut mode, Mode::Operate, RichText::new("Operate").strong())
                .on_hover_text("Drive trains and switch turnouts (Esc: back to Design)");
            if mode != self.mode {
                self.set_mode(mode);
            }
            ui.separator();
            if self.mode == Mode::Operate {
                let hint = if self.op.is_running() {
                    "Click a turnout to switch it · Space: emergency stop · Esc: back to Design"
                } else {
                    "Connect to a command station in the panel on the right"
                };
                ui.label(RichText::new(hint).color(theme::text_weak()));
                return;
            }
            ui.selectable_value(&mut self.view_mode, ViewMode::Plan, "Plan")
                .on_hover_text("The track plan (3)");
            ui.selectable_value(&mut self.view_mode, ViewMode::ThreeD, "3D")
                .on_hover_text("Look around the model (3)");
            ui.separator();
            if self.view_mode == ViewMode::ThreeD {
                self.options_3d(ui);
                return;
            }
            match self.canvas.tool {
                Tool::Select if self.sel.other_end.is_some() => {
                    let plan = self.connection_plan(doc).cloned();
                    let ok = matches!(plan, Some(Ok(_)));
                    if icons::labeled(
                        ui,
                        Icon::Plus,
                        "Connect",
                        ok,
                        "Lay the planned track between the two ends (Enter or C)",
                    )
                    .clicked()
                    {
                        self.connect_selected_ends(doc);
                    }
                    ui.separator();
                    match plan {
                        Some(Ok(p)) => {
                            let gap = if p.gap_mm < 0.05 {
                                "closes exactly".to_owned()
                            } else {
                                format!("{:.1} mm play", p.gap_mm)
                            };
                            ui.label(format!("{} pieces · {gap}", p.pieces.len()));
                            ui.label(
                                RichText::new("Enter to accept · Esc to cancel").color(theme::text_weak()),
                            );
                        }
                        Some(Err(e)) => {
                            ui.label(RichText::new(e).color(theme::warn()));
                        }
                        None => {}
                    }
                }
                Tool::Select => {
                    let has_sel = !self.sel.is_empty();
                    let single = self.sel.single_piece().is_some();
                    let pieces = !self.sel.pieces.is_empty();
                    if icons::labeled(
                        ui,
                        Icon::Flip,
                        "Flip",
                        single,
                        "Lay the piece the other way round (F)",
                    )
                    .clicked()
                    {
                        self.flip_selected(doc);
                    }
                    if icons::labeled(
                        ui,
                        Icon::Trash,
                        "Delete",
                        has_sel,
                        "Delete; the freed end is selected so you can keep deleting (Del)",
                    )
                    .clicked()
                    {
                        self.delete_selected(doc);
                    }
                    if icons::labeled(
                        ui,
                        Icon::Blocks,
                        "Make block",
                        pieces,
                        "Make a block of the selected pieces (B)",
                    )
                    .clicked()
                    {
                        self.block_from_selection(doc);
                    }
                    ui.separator();
                    let count = self.sel.pieces.len() + self.sel.shapes.len();
                    let what = match (count, self.sel.end) {
                        (0, _) => "Nothing selected".to_owned(),
                        (1, Some(end)) => format!(
                            "Piece {} · end {} selected · Shift-click another open end to connect them",
                            end.piece, end.connector
                        ),
                        (1, None) => "1 item selected".to_owned(),
                        (n, _) => format!("{n} items selected"),
                    };
                    ui.label(RichText::new(what).color(theme::text_weak()));
                }
                Tool::Board => {
                    use railcraft_core::BenchPartKind as K;
                    ui.label(RichText::new(Tool::Board.label()).strong());
                    let kind = &mut self.canvas.board_kind;
                    let before = *kind;
                    egui::ComboBox::from_id_salt("board_kind")
                        .selected_text(kind.name())
                        .width(90.0)
                        .show_ui(ui, |ui| {
                            for k in [
                                K::SideBeam,
                                K::EndBeam,
                                K::Joist,
                                K::Leg,
                                K::Riser,
                                K::Top,
                                K::Roadbed,
                            ] {
                                ui.selectable_value(kind, k, k.name());
                            }
                        });
                    if *kind != before {
                        self.canvas.cancel_draft();
                    }
                    if !self.canvas.board_kind.is_sheet() && self.canvas.board_kind != K::Leg {
                        ui.label(RichText::new("length").color(theme::text_weak()));
                        ui.add(
                            egui::DragValue::new(&mut self.canvas.board_length)
                                .suffix(" mm")
                                .speed(1.0)
                                .range(0.0..=5000.0)
                                .custom_formatter(|v, _| {
                                    if v == 0.0 {
                                        "free".into()
                                    } else {
                                        format!("{v:.0} mm")
                                    }
                                }),
                        )
                        .on_hover_text("Type a length to draw boards exactly that long; 0: to the pointer");
                    }
                    ui.label(RichText::new(Tool::Board.hint()).color(theme::text_weak()));
                }
                tool => {
                    ui.label(RichText::new(tool.label()).strong());
                    ui.label(RichText::new(tool.hint()).color(theme::text_weak()));
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.toggle_value(&mut self.canvas.show_benchwork, "Benchwork")
                    .on_hover_text("Show the generated benchwork under the track (Benchwork panel)");
                ui.toggle_value(&mut self.canvas.show_heights, "Heights")
                    .on_hover_text("Show the rail height at every joint (H)");
                ui.toggle_value(&mut self.canvas.show_articles, "Articles")
                    .on_hover_text("Show each piece's article number (N)");
                ui.label(RichText::new("Show").color(theme::text_weak()));
                ui.separator();
                for mode in ColorMode::ALL.into_iter().rev() {
                    ui.selectable_value(&mut self.canvas.color_mode, mode, mode.label());
                }
                ui.label(RichText::new("Colour").color(theme::text_weak()));
            });
        });
    }

    /// The vertical tool strip at the far left.
    fn tool_strip(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for tool in Tool::ALL {
                let icon = match tool {
                    Tool::Select => Icon::Select,
                    Tool::Rect => Icon::Rect,
                    Tool::Polygon => Icon::Polygon,
                    Tool::Polyline => Icon::Line,
                    Tool::Text => Icon::Text,
                    Tool::Module => Icon::Module,
                    Tool::Board => Icon::Board,
                };
                if icons::button(ui, icon, self.canvas.tool == tool, 30.0, tool.label()).clicked() {
                    self.canvas.set_tool(tool);
                }
            }
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            if icons::button(ui, Icon::Library, self.dock.library, 30.0, "Track library").clicked() {
                self.dock.library = !self.dock.library;
            }
        });
    }

    /// The icon rail at the far right: one button per panel.
    fn panel_rail(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, group) in [&Pane::TOP[..], &Pane::BOTTOM[..]].into_iter().enumerate() {
                if i > 0 {
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);
                }
                for &pane in group {
                    let open = !self.dock.hidden && self.dock.is_open(pane);
                    if icons::button(ui, pane.icon(), open, 28.0, pane.title()).clicked() {
                        if self.dock.hidden {
                            self.dock.show(pane);
                        } else {
                            self.dock.toggle(pane);
                        }
                    }
                }
            }
        });
    }

    fn fit_view(&mut self, ui: &egui::Ui, doc: &Document) {
        let l = doc.layout();
        let points: Vec<DVec2> = l
            .pieces
            .iter()
            .flat_map(|p| p.world_paths(50.0).into_iter().flatten())
            .chain(l.shapes.iter().flat_map(|s| s.outline()))
            .collect();
        if points.is_empty() {
            self.canvas.view = canvas::View::default();
            return;
        }
        let min = points.iter().fold(DVec2::splat(f64::MAX), |a, &b| a.min(b));
        let max = points.iter().fold(DVec2::splat(f64::MIN), |a, &b| a.max(b));
        let size = (max - min).max(DVec2::splat(100.0));
        let avail = self.canvas_size.unwrap_or_else(|| ui.ctx().content_rect().size());
        let scale = (avail.x as f64 / size.x).min(avail.y as f64 / size.y) * 0.9;
        self.canvas.view = canvas::View {
            center: (min + max) / 2.0,
            scale: (scale as f32).clamp(0.02, 20.0),
        };
    }

    fn status_bar(&self, ui: &mut egui::Ui, doc: &Document) {
        ui.horizontal_centered(|ui| {
            let weak = |s: String| RichText::new(s).color(theme::text_weak()).size(11.5);
            ui.label(weak(format!("{:.0}%", self.canvas.view.scale * 100.0)))
                .on_hover_text("Zoom: screen points per 100 mm");
            ui.separator();
            match self.canvas.hover {
                Some(p) => ui.label(weak(format!("x {:>7.1}   y {:>7.1} mm", p.x, p.y))),
                None => ui.label(weak("x –   y –".into())),
            };
            if let Some(id) = self.canvas.hover_piece
                && let Ok(p) = doc.piece_view(id)
            {
                ui.separator();
                let z: Vec<String> = p.connectors.iter().map(|c| format!("{:.0}", c.z)).collect();
                ui.label(weak(format!(
                    "#{} {} · z {} mm · {:.1}%",
                    p.id,
                    p.article,
                    z.join("/"),
                    p.grade_percent
                )));
            }
            ui.separator();
            let l = doc.layout();
            ui.label(weak(format!(
                "{} pieces · {} open ends · {} blocks",
                l.pieces.len(),
                free_connectors(l).len(),
                l.blocks.len()
            )));
            let conflicts = doc.heights().conflicts.len();
            if conflicts > 0 {
                ui.separator();
                ui.label(
                    RichText::new(format!("{conflicts} height conflicts"))
                        .color(theme::error())
                        .size(11.5),
                );
            }
            if let Some(msg) = &self.message {
                ui.separator();
                ui.label(RichText::new(msg).color(theme::warn()).size(11.5));
            }
        });
    }

    fn run_file_action(&mut self, action: FileAction) {
        let dialog = || rfd::FileDialog::new().add_filter("RailCraft layout", &["railcraft"]);
        let current_path = self.lock().path().map(PathBuf::from);
        if action == FileAction::ExportModel {
            let name = current_path
                .as_deref()
                .and_then(|p| p.file_stem())
                .and_then(|s| s.to_str())
                .unwrap_or("layout")
                .to_owned();
            let mut d = rfd::FileDialog::new()
                .add_filter("glTF binary (Blender, viewers)", &["glb"])
                .add_filter("OBJ (most CAD programs)", &["obj"])
                .set_file_name(format!("{name}.glb"));
            if let Some(dir) = current_path.as_deref().and_then(|p| p.parent()) {
                d = d.set_directory(dir);
            }
            let Some(path) = d.save_file() else {
                return;
            };
            let (groups, visible_only) = (self.view3d.groups.clone(), self.view3d.visible_only);
            let result = self.lock().export_model(&path, None, &groups, visible_only);
            if let Some(r) = self.report(result) {
                self.message = Some(format!(
                    "Exported {} objects ({} triangles) to {}",
                    r.objects,
                    r.triangles,
                    r.files.join(" and ")
                ));
            }
            return;
        }
        let result = match action {
            FileAction::Open => match dialog().pick_file() {
                Some(path) => self.lock().open(&path).map(|_| ()),
                None => return,
            },
            FileAction::ExportModel => return,
            FileAction::Save if current_path.is_some() => self.lock().save(None).map(|_| ()),
            FileAction::Save | FileAction::SaveAs => {
                let mut d = dialog().set_file_name("layout.railcraft");
                if let Some(dir) = current_path.as_deref().and_then(|p| p.parent()) {
                    d = d.set_directory(dir);
                }
                match d.save_file() {
                    Some(path) => self.lock().save(Some(&path)).map(|_| ()),
                    None => return,
                }
            }
        };
        self.report(result);
        if matches!(action, FileAction::Open) {
            self.sel.clear();
        }
    }

    fn toggle_3d(&mut self) {
        self.view_mode = match self.view_mode {
            ViewMode::Plan => ViewMode::ThreeD,
            ViewMode::ThreeD => ViewMode::Plan,
        };
    }

    /// Options for the 3D view: what to show (and export), fit, export.
    fn options_3d(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Show").color(theme::text_weak()));
        for group in railcraft_document::ModelGroup::ALL {
            let mut on = self.view3d.groups.contains(&group);
            if ui.toggle_value(&mut on, group.name()).changed() {
                if on {
                    self.view3d.groups.push(group);
                    self.view3d.groups.sort();
                } else {
                    self.view3d.groups.retain(|g| *g != group);
                }
            }
        }
        ui.separator();
        let mut hidden = !self.view3d.visible_only;
        if ui
            .checkbox(&mut hidden, "Hidden layers too")
            .on_hover_text("Also show (and export) what is on hidden layers")
            .changed()
        {
            self.view3d.visible_only = !hidden;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button("Export…")
                .on_hover_text("Save what is shown as a 3D file: glTF (.glb) or OBJ")
                .clicked()
            {
                self.pending = Some(FileAction::ExportModel);
            }
            if ui
                .button("Fit")
                .on_hover_text("Look at the whole model (double-click)")
                .clicked()
            {
                self.view3d.fit();
            }
        });
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Document> {
        self.doc.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The open end of `piece` nearest to `at`.
fn nearest_open_end(doc: &Document, piece: u64, at: DVec2) -> Option<EndRef> {
    free_connectors(doc.layout())
        .into_iter()
        .filter(|(id, _, _)| id.0 == piece)
        .min_by(|a, b| a.2.pos.distance(at).total_cmp(&b.2.pos.distance(at)))
        .map(|(_, connector, _)| EndRef { piece, connector })
}

impl eframe::App for RailCraftApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        theme::sync(ui.ctx());
        let shared = self.doc.clone();
        let mut doc = shared.lock().unwrap_or_else(|e| e.into_inner());

        // An agent may have deleted what is selected, or a layer.
        self.sel.retain_existing(&doc);
        let layer_exists = |id: Option<u64>| id.filter(|&l| doc.layout().layer(LayerId(l)).is_some());
        self.active_track = layer_exists(self.active_track);
        self.active_drawing = layer_exists(self.active_drawing);
        self.layer_sel = layer_exists(self.layer_sel);

        self.keyboard(ui, &mut doc);

        // A layout just opened (here, by an agent, or at start): show all of it.
        // Wait for the first frame that measured the canvas.
        if self.fitted_load != Some(doc.loaded()) && self.canvas_size.is_some() {
            self.fitted_load = Some(doc.loaded());
            self.fit_view(ui, &doc);
        }

        // Operating follows edits made here (turnout settings).
        if doc.revision() != self.op_revision {
            self.op_revision = doc.revision();
            self.op.reconfigure(doc.layout());
        }
        let operating = self.mode == Mode::Operate;

        let line = egui::Stroke::new(1.0, theme::line());
        egui::Panel::top("menubar")
            .frame(theme::bar(theme::chrome(), Margin::symmetric(8, 3)).stroke(line))
            .show_separator_line(false)
            .show(ui, |ui| self.menu_bar(ui, &mut doc));
        egui::Panel::top("options")
            .exact_size(32.0)
            .frame(theme::bar(theme::panel(), Margin::symmetric(8, 0)))
            .show(ui, |ui| self.options_bar(ui, &mut doc));
        egui::Panel::bottom("status")
            .exact_size(22.0)
            .frame(theme::bar(theme::chrome(), Margin::symmetric(8, 0)))
            .show(ui, |ui| self.status_bar(ui, &doc));
        if operating {
            egui::Panel::left("operate")
                .default_size(340.0)
                .size_range(280.0..=520.0)
                .frame(theme::bar(theme::panel(), Margin::ZERO))
                .show(ui, |ui| self.operate_panel(ui, &mut doc));
            egui::Panel::right("trains")
                .default_size(320.0)
                .size_range(260.0..=520.0)
                .frame(theme::bar(theme::panel(), Margin::ZERO))
                .show(ui, |ui| self.trains_panel(ui));
            egui::Panel::bottom("turnouts")
                .default_size(170.0)
                .size_range(90.0..=420.0)
                .frame(theme::bar(theme::panel(), Margin::ZERO))
                .show(ui, |ui| self.turnouts_panel(ui));
        } else {
            egui::Panel::left("tools")
                .exact_size(40.0)
                .resizable(false)
                .frame(theme::bar(theme::chrome(), Margin::symmetric(0, 6)))
                .show(ui, |ui| self.tool_strip(ui));
            egui::Panel::right("rail")
                .exact_size(38.0)
                .resizable(false)
                .frame(theme::bar(theme::chrome(), Margin::symmetric(0, 6)))
                .show(ui, |ui| self.panel_rail(ui));
        }

        if !operating && self.dock.library && !self.dock.hidden {
            egui::Panel::left("library")
                .default_size(250.0)
                .size_range(180.0..=420.0)
                .frame(theme::bar(theme::panel(), Margin::ZERO))
                .show(ui, |ui| self.library(ui, &mut doc));
        }
        let dock_open = !self.dock.hidden && (self.dock.top.is_some() || self.dock.bottom.is_some());
        if dock_open && !operating {
            egui::Panel::right("dock")
                .default_size(290.0)
                .size_range(220.0..=480.0)
                .frame(theme::bar(theme::panel(), Margin::ZERO))
                .show(ui, |ui| self.dock(ui, &mut doc));
        }

        let gauge = doc.systems()[self.current_system].gauge;
        self.connection_plan(&doc);
        let preview = self.plan_preview(&doc);
        let events = egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(theme::canvas()))
            .show(ui, |ui| {
                if self.view_mode == ViewMode::ThreeD {
                    match &self.render_state {
                        Some(rs) => self.view3d.show(ui, &doc, rs),
                        None => {
                            ui.centered_and_justified(|ui| ui.label("The 3D view needs a GPU (wgpu)."));
                        }
                    }
                    return Vec::new();
                }
                self.canvas_size = Some(ui.available_size());
                let snapshot = self.op.snapshot().unwrap_or_default();
                let overlay = canvas::Operating {
                    switches: &snapshot.switches,
                    blocks: &snapshot.blocks,
                    trains: &snapshot.trains,
                    picking: self.pick.is_some(),
                };
                let overlay = operating.then_some(&overlay);
                canvas::show(ui, &mut self.canvas, &doc, &self.sel, gauge, &preview, overlay)
            })
            .inner;
        for event in events {
            self.apply_canvas_event(&mut doc, event);
            self.follow_selection_layer(&doc);
        }

        drop(doc);
        if let Some(action) = self.pending.take() {
            self.run_file_action(action);
        }
    }
}

/// Run the MCP server on a background thread for the life of the app.
/// `RAILCRAFT_MCP_PORT` picks the port (default 7420); "off" disables it.
fn start_mcp_server(
    doc: SharedDocument,
    op: SharedOperation,
    ctx: egui::Context,
    status: Arc<Mutex<McpStatus>>,
) {
    let set = {
        let status = status.clone();
        let ctx = ctx.clone();
        move |s: McpStatus| {
            *status.lock().unwrap_or_else(|e| e.into_inner()) = s;
            ctx.request_repaint();
        }
    };
    let port = match std::env::var("RAILCRAFT_MCP_PORT") {
        Ok(v) if v.eq_ignore_ascii_case("off") => return set(McpStatus::Disabled),
        Ok(v) => match v.parse() {
            Ok(p) => p,
            Err(_) => return set(McpStatus::Failed(format!("bad RAILCRAFT_MCP_PORT '{v}'"))),
        },
        Err(_) => DEFAULT_PORT,
    };
    let spawned = std::thread::Builder::new()
        .name("mcp-server".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(e) => return set(McpStatus::Failed(e.to_string())),
            };
            let repaint = ctx.clone();
            let server =
                RailCraftServer::with_operation(doc, op, Some(Arc::new(move || repaint.request_repaint())));
            let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
            let ready = {
                let set = set.clone();
                move |a| set(McpStatus::Running(a))
            };
            if let Err(e) = runtime.block_on(serve_http(server, addr, ready)) {
                set(McpStatus::Failed(e.to_string()));
            }
        });
    if let Err(e) = spawned {
        *status.lock().unwrap_or_else(|e| e.into_inner()) = McpStatus::Failed(e.to_string());
    }
}
