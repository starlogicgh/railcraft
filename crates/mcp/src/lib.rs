//! RailCraft's built-in MCP server.
//!
//! Every tool is a thin wrapper over an operation on
//! [`railcraft_document::Document`], the same operations the GUI uses, so an
//! agent can do what a human can. The server runs inside the desktop app over
//! Streamable HTTP (agent and human share the live layout), or headless over
//! stdio.

use railcraft_document::{
    BenchworkChanges, BenchworkView, BlockChanges, BlockView, BoardChanges, BoardView, ConnectResult,
    ConnectionPlan, DeleteResult, Document, EndRef, HeightRulesView, LayerChanges, LayerKindView, LayerView,
    LayoutView, ModelExport, ModelFormat, ModelGroup, ModuleChanges, ModuleView, OpError, PartLine,
    PieceInfo, PieceView, Placement, ShapeGeometry, ShapeStyle, ShapeView, SharedDocument, SystemInfo,
    TrackSupport,
};
use rmcp::{
    Json, ServerHandler, ServiceExt,
    handler::server::wrapper::Parameters,
    model::{Implementation, ServerCapabilities, ServerConfig},
    schemars::{self, JsonSchema},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

pub use railcraft_document;
pub use railcraft_roster;

pub mod trains;
pub use trains::{TRAINS_PORT, TrainsServer};

/// Default port for the server inside the desktop app.
pub const DEFAULT_PORT: u16 = 7420;

const INSTRUCTIONS: &str = "\
RailCraft is a model railroad layout designer (and later train controller). \
Coordinates are millimetres with y up; angles are degrees counter-clockwise from +x; \
colours are \"#rrggbb\". \
Build track by joining pieces at their connectors: list_track_systems, then list_pieces \
to choose articles, then add_piece. The first piece needs no placement; every later \
piece is attached to an open end (get_layout lists them under open_ends) or given a \
position. Curves turn left as added, except that a curve joined to a curve keeps bending \
the same way; use flip_piece (or attach_by) to turn the other way. \
To join two open ends, plan_connection finds the cleanest run of straights and curves \
(fewest pieces, no tiny fillers) and connect_ends lays it. \
For turnouts, connector 0 is the points and connectors 1.. are the route ends. \
Layers: track pieces go on track layers; drawings (add_shape) go on below-track layers \
(benchwork, walls) or above-track layers (scenery, labels). Locked layers refuse edits. \
Blocks group track pieces into sections for train control. \
Heights: set_piece_heights hard-sets a piece's rail-top height; all other pieces get theirs \
from the track around them (even ramps between hard-set pieces, level beyond them). \
get_layout lists height conflicts (too steep, steps, too little clearance) to fix. \
Benchwork is generated from the track and its heights and follows every change: switch it on \
with set_benchwork (style table or open_grid, sizes in mm; roadbed_width and trackbed_width \
for a single track, grid_drop from frame top to roadbed top), then get_benchwork gives the \
modules, a cut list, timber and plywood totals, and warnings to fix (risers too short, \
roadbed without support, turnouts across module joints). Pieces set to support none with \
set_track_support get no roadbed, trackbed or risers (bridges, viaducts). It is drawn on its own generated \
layers (frame, table top, risers, roadbed, trackbed = cork underlay): hide, lock or move them \
with update_layer and move_layer, but they can't be drawn on or deleted. \
Modules can also be drawn by hand (create_module: a rectangle; you decide where the joints \
are), each with its own name, height, style (table or open grid) and legs (add_leg, \
move_leg, remove_leg). Track outside the drawn modules is filled in with generated modules, \
or flagged when set_benchwork fill_rest is false. modules_from_generated turns the generated \
modules into drawn ones to start from. \
A drawn module can be built board by board (build_by_hand): its boards start as a copy of \
what was generated, then add_board, update_board and delete_board place every beam, joist, \
leg, riser, top and roadbed exactly (x, y and heights in mm; sizes and heights left out \
follow the module, follow puts them back). generate_again throws its boards away. \
The human user sees every change live in the RailCraft window.";

/// Called after every change, e.g. to make the GUI redraw.
pub type OnChange = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct RailCraftServer {
    doc: SharedDocument,
    on_change: Option<OnChange>,
}

// --- Tool parameters ------------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListPiecesParams {
    /// Track system id from list_track_systems, e.g. "marklin-c".
    pub system: String,
    /// Optional filter: straight, curve, turnout or crossing.
    pub category: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddPieceParams {
    /// Track system id, e.g. "marklin-c".
    pub system: String,
    /// Article number from list_pieces, e.g. "24611".
    pub article: String,
    /// Open end to join the new piece to (from get_layout's open_ends).
    /// Leave out to use `position`, or for the first piece of an empty layout.
    pub attach_to: Option<EndRef>,
    /// Which connector of the new piece joins `attach_to`. Default 0, except
    /// that a curve joined to a curve defaults to bending the same way.
    /// Joining a curve by connector 1 makes it turn the other way; joining a
    /// turnout by connector 1 or 2 enters it from the frog end.
    pub attach_by: Option<usize>,
    /// Free placement instead of attaching: where connector `attach_by` goes
    /// and which way the piece runs from there.
    pub position: Option<Placement>,
    /// Track layer id (default: the first track layer).
    pub layer: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PieceParams {
    /// Piece id from get_layout.
    pub piece: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PiecesParams {
    /// Piece ids from get_layout.
    pub pieces: Vec<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HeightParams {
    /// Piece ids from get_layout.
    pub pieces: Vec<u64>,
    /// Rail-top height in mm to hard-set, or null to let RailCraft calculate
    /// it from the surrounding track again.
    pub height_mm: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HeightRulesParams {
    /// Steepest allowed grade, percent (default 3).
    pub max_grade_percent: Option<f64>,
    /// Least vertical distance between crossing tracks, mm (default 80).
    pub min_clearance_mm: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateLayerParams {
    pub name: String,
    /// track for track pieces; below for benchwork/walls; above for scenery/labels.
    pub kind: LayerKindView,
    /// "#rrggbb" (default: picked from a palette).
    pub color: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateLayerParams {
    /// Layer id from get_layout.
    pub layer: u64,
    #[serde(flatten)]
    pub changes: LayerChanges,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteLayerParams {
    /// Layer id from get_layout.
    pub layer: u64,
    /// Layer to move the contents to, if the layer is not empty.
    pub move_to: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Drawn later, on top of the layers of its kind.
    Up,
    /// Drawn earlier, below the layers of its kind.
    Down,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MoveLayerParams {
    /// Layer id from get_layout.
    pub layer: u64,
    pub direction: Direction,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MoveToLayerParams {
    /// Piece ids from get_layout.
    pub pieces: Vec<u64>,
    /// Track layer id.
    pub layer: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateBlockParams {
    /// Block name (default "Block N").
    pub name: Option<String>,
    /// Pieces in the block; they leave any block they were in.
    pub pieces: Vec<u64>,
    /// "#rrggbb" (default: an unused palette colour).
    pub color: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateBlockParams {
    /// Block id from get_layout.
    pub block: u64,
    #[serde(flatten)]
    pub changes: BlockChanges,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BlockParams {
    /// Block id from get_layout.
    pub block: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetSupportParams {
    /// Piece ids from get_layout.
    pub pieces: Vec<u64>,
    /// benchwork: carried by roadbed, trackbed and risers (the default).
    /// none: no benchwork under these pieces; the track spans a gap, for a bridge or viaduct.
    pub support: TrackSupport,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetBlockParams {
    /// Piece ids from get_layout.
    pub pieces: Vec<u64>,
    /// Block id, or null to take the pieces out of their block.
    pub block: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddShapeParams {
    /// Below- or above-track layer id. Default: for text the first
    /// above-track layer, for other shapes the first below-track layer that
    /// is not generated benchwork.
    pub layer: Option<u64>,
    pub geometry: ShapeGeometry,
    #[serde(flatten)]
    pub style: ShapeStyle,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateShapeParams {
    /// Shape id from get_layout.
    pub shape: u64,
    /// New geometry, if it changes.
    pub geometry: Option<ShapeGeometry>,
    /// Move to another below- or above-track layer.
    pub layer: Option<u64>,
    #[serde(flatten)]
    pub style: ShapeStyle,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShapesParams {
    /// Shape ids from get_layout.
    pub shapes: Vec<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExportModelParams {
    /// File to write, e.g. "/Users/me/layout.glb". An OBJ gets an .mtl next to it.
    pub path: String,
    /// glb (glTF 2.0 binary, metres, Y up) or obj (millimetres, Y up).
    /// Default: from the path's extension.
    pub format: Option<ModelFormat>,
    /// What to include: frame, top, risers, roadbed, trackbed, track.
    /// Default: everything.
    #[serde(default)]
    pub groups: Vec<ModelGroup>,
    /// Leave out what is on hidden layers (default true).
    pub visible_only: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateModuleParams {
    /// Its name (unique); default "Module n".
    pub name: Option<String>,
    /// Two opposite corners, mm.
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateModuleParams {
    /// Module id from get_benchwork (drawn modules only).
    pub module: u64,
    #[serde(flatten)]
    pub changes: ModuleChanges,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ModuleParams {
    /// Module id from get_benchwork (drawn modules only).
    pub module: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddLegParams {
    /// Module id from get_benchwork (drawn modules only).
    pub module: u64,
    /// Where the leg stands, layout mm.
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MoveLegParams {
    /// Module id from get_benchwork (drawn modules only).
    pub module: u64,
    /// The leg's index in the module's legs (get_benchwork).
    pub leg: usize,
    /// Where it goes, layout mm.
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemoveLegParams {
    /// Module id from get_benchwork (drawn modules only).
    pub module: u64,
    /// The leg's index in the module's legs (get_benchwork).
    pub leg: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddBoardParams {
    /// Module id from get_benchwork (a module built by hand).
    pub module: u64,
    /// side_beam, end_beam, joist, leg or riser (timber: give x1, y1 and
    /// x2, y2 or length and angle), or top or roadbed (sheets: give outline).
    pub kind: railcraft_document::BenchPartKind,
    #[serde(flatten)]
    pub board: BoardChanges,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateBoardParams {
    /// Module id from get_benchwork (a module built by hand).
    pub module: u64,
    /// Board id from the module's boards in get_benchwork.
    pub board: u64,
    #[serde(flatten)]
    pub changes: BoardChanges,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BoardParams {
    /// Module id from get_benchwork (a module built by hand).
    pub module: u64,
    /// Board id from the module's boards in get_benchwork.
    pub board: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ModuleList {
    pub modules: Vec<ModuleView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetBenchworkParams {
    /// Also list every board with its outline and heights (long).
    #[serde(default)]
    pub include_parts: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConnectParams {
    /// Open end to start from (from get_layout's open_ends).
    pub from: EndRef,
    /// Open end to reach.
    pub to: EndRef,
    /// Track system to fill with (default: the system of the `from` piece).
    pub system: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct NewLayoutParams {
    /// Name of the new layout.
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SaveParams {
    /// File to save to (.railcraft). Leave out to save to the current file.
    pub path: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OpenParams {
    /// File to open (.railcraft).
    pub path: String,
}

// --- Tool results -------------------------------------------------------------------

#[derive(Debug, Serialize, JsonSchema)]
pub struct SystemList {
    pub systems: Vec<SystemInfo>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PieceList {
    pub pieces: Vec<PieceInfo>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Parts {
    pub parts: Vec<PartLine>,
    pub total_pieces: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PiecesResult {
    pub pieces: Vec<PieceView>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Saved {
    pub path: String,
}

type ToolResult<T> = Result<Json<T>, String>;

// --- Tools ------------------------------------------------------------------------

#[tool_router]
impl RailCraftServer {
    pub fn new(doc: SharedDocument, on_change: Option<OnChange>) -> Self {
        Self { doc, on_change }
    }

    /// Run `f` on the document. `changes` marks operations that edit it.
    fn with_doc<T>(
        &self,
        changes: bool,
        f: impl FnOnce(&mut Document) -> Result<T, OpError>,
    ) -> Result<T, String> {
        let result = {
            let mut doc = self.doc.lock().map_err(|_| "document lock poisoned".to_owned())?;
            f(&mut doc).map_err(|e| e.to_string())
        };
        if changes
            && result.is_ok()
            && let Some(cb) = &self.on_change
        {
            cb();
        }
        result
    }

    fn edit<T>(&self, f: impl FnOnce(&mut Document) -> Result<T, OpError>) -> ToolResult<T> {
        self.with_doc(true, f).map(Json)
    }

    fn done(
        &self,
        f: impl FnOnce(&mut Document) -> Result<(), OpError>,
        message: String,
    ) -> Result<String, String> {
        self.with_doc(true, f).map(|()| message)
    }

    // --- Catalog and reading ---

    #[tool(
        description = "List the track systems (e.g. Märklin C, Märklin K) with their ids.",
        annotations(read_only_hint = true)
    )]
    async fn list_track_systems(&self) -> ToolResult<SystemList> {
        self.with_doc(false, |d| {
            Ok(SystemList {
                systems: d.list_track_systems(),
            })
        })
        .map(Json)
    }

    #[tool(
        description = "List the pieces of a track system: article numbers, names, shapes and connector counts.",
        annotations(read_only_hint = true)
    )]
    async fn list_pieces(&self, Parameters(p): Parameters<ListPiecesParams>) -> ToolResult<PieceList> {
        self.with_doc(false, |d| {
            Ok(PieceList {
                pieces: d.list_pieces(&p.system, p.category.as_deref())?,
            })
        })
        .map(Json)
    }

    #[tool(
        description = "Get the whole layout: layers, blocks, pieces (position, layer, block, heights, grade, connectors and what each is joined to), open ends, shapes, height rules and height conflicts.",
        annotations(read_only_hint = true)
    )]
    async fn get_layout(&self) -> ToolResult<LayoutView> {
        self.with_doc(false, |d| Ok(d.layout_view())).map(Json)
    }

    #[tool(
        description = "Parts list: how many of each track article the layout uses.",
        annotations(read_only_hint = true)
    )]
    async fn parts_list(&self) -> ToolResult<Parts> {
        self.with_doc(false, |d| {
            let parts = d.parts_list();
            let total_pieces = parts.iter().map(|p| p.count).sum();
            Ok(Parts { parts, total_pieces })
        })
        .map(Json)
    }

    // --- Track ---

    #[tool(
        description = "Add a track piece: join it to an open end (attach_to), or place it freely (position). The first piece of an empty layout needs neither. Returns the new piece."
    )]
    async fn add_piece(&self, Parameters(p): Parameters<AddPieceParams>) -> ToolResult<PieceView> {
        self.edit(|d| {
            d.add_piece(
                &p.system,
                &p.article,
                p.attach_to,
                p.attach_by,
                p.position,
                p.layer,
            )
        })
    }

    #[tool(
        description = "Delete track pieces. Returns the ends of remaining pieces that became open (to continue building from there).",
        annotations(destructive_hint = true)
    )]
    async fn delete_pieces(&self, Parameters(p): Parameters<PiecesParams>) -> ToolResult<DeleteResult> {
        self.edit(|d| d.delete_pieces(&p.pieces))
    }

    #[tool(
        description = "Lay a piece the other way round where it is: swaps a curve between left and right, cycles a turnout through its ends."
    )]
    async fn flip_piece(&self, Parameters(p): Parameters<PieceParams>) -> ToolResult<PieceView> {
        self.edit(|d| d.flip_piece(p.piece))
    }

    #[tool(
        description = "Hard-set the rail-top height (mm) of pieces, or clear it (null) so it is calculated from the surrounding track. Other pieces adjust: even ramps between hard-set pieces, level beyond them. Returns the pieces with their new heights and grades."
    )]
    async fn set_piece_heights(&self, Parameters(p): Parameters<HeightParams>) -> ToolResult<PiecesResult> {
        self.edit(|d| {
            d.set_piece_heights(&p.pieces, p.height_mm)
                .map(|pieces| PiecesResult { pieces })
        })
    }

    #[tool(
        description = "Set the limits for the height checks: maximum grade and minimum clearance between crossing tracks."
    )]
    async fn set_height_rules(
        &self,
        Parameters(p): Parameters<HeightRulesParams>,
    ) -> ToolResult<HeightRulesView> {
        self.edit(|d| Ok(d.set_height_rules(p.max_grade_percent, p.min_clearance_mm)))
    }

    #[tool(
        description = "Write the layout as a 3D model for other programs (Blender, CAD): glTF binary (.glb) or OBJ. Built from the drawing: generated benchwork (frame, table top, risers, roadbed, cork trackbed) and track (bed, sleepers, rails) at their heights. Choose groups to include; hidden layers are left out unless visible_only is false.",
        annotations(read_only_hint = true)
    )]
    async fn export_model(&self, Parameters(p): Parameters<ExportModelParams>) -> ToolResult<ModelExport> {
        self.with_doc(false, |d| {
            d.export_model(
                std::path::Path::new(&p.path),
                p.format,
                &p.groups,
                p.visible_only.unwrap_or(true),
            )
        })
        .map(Json)
    }

    #[tool(
        description = "The benchwork generated from the track: modules, cut list, timber and plywood totals, warnings; with include_parts every board (outline, heights above the floor, cut size).",
        annotations(read_only_hint = true)
    )]
    async fn get_benchwork(
        &self,
        Parameters(p): Parameters<GetBenchworkParams>,
    ) -> ToolResult<BenchworkView> {
        self.with_doc(false, |d| Ok(d.benchwork_view(p.include_parts)))
            .map(Json)
    }

    #[tool(
        description = "Switch the generated benchwork on or off and change how it is built: style (table or open_grid), top height above the floor, module size, timber, spacing and plywood sizes (mm). Fields left out stay as they are."
    )]
    async fn set_benchwork(&self, Parameters(p): Parameters<BenchworkChanges>) -> ToolResult<BenchworkView> {
        self.edit(|d| d.set_benchwork(p))
    }

    #[tool(
        description = "Draw a benchwork module by hand: a rectangle between two corners (mm). It is built with a frame, legs, top or roadbed and risers like a generated one; you decide where the joints are. Switches the benchwork on."
    )]
    async fn create_module(&self, Parameters(p): Parameters<CreateModuleParams>) -> ToolResult<ModuleView> {
        self.edit(|d| d.create_module(p.name.as_deref(), p.x1, p.y1, p.x2, p.y2))
    }

    #[tool(
        description = "Change a drawn module: name, corners (mm), its own height (0: the layout's), style (table, open_grid or layout), or auto_legs true to spread its legs automatically again. Legs placed by hand keep their place on the floor when an edge moves."
    )]
    async fn update_module(&self, Parameters(p): Parameters<UpdateModuleParams>) -> ToolResult<ModuleView> {
        self.edit(|d| d.update_module(p.module, &p.changes))
    }

    #[tool(
        description = "Remove a drawn module. The track on it stays; it is filled in with generated modules or flagged again.",
        annotations(destructive_hint = true)
    )]
    async fn delete_module(&self, Parameters(p): Parameters<ModuleParams>) -> Result<String, String> {
        self.done(
            |d| d.delete_module(p.module),
            format!("Deleted module {}.", p.module),
        )
    }

    #[tool(
        description = "Turn the generated modules into drawn ones, to adjust them by hand (move joints, heights, styles, legs). Returns the new drawn modules."
    )]
    async fn modules_from_generated(&self) -> ToolResult<ModuleList> {
        self.edit(|d| d.modules_from_generated().map(|modules| ModuleList { modules }))
    }

    #[tool(
        description = "Add a leg to a drawn module at (x, y), layout mm. From then on its legs are placed by hand (update_module auto_legs puts them back)."
    )]
    async fn add_leg(&self, Parameters(p): Parameters<AddLegParams>) -> ToolResult<ModuleView> {
        self.edit(|d| d.add_leg(p.module, p.x, p.y))
    }

    #[tool(
        description = "Move a leg of a drawn module (its index in get_benchwork) to (x, y), layout mm, e.g. away from a radiator. Its legs are placed by hand from then on."
    )]
    async fn move_leg(&self, Parameters(p): Parameters<MoveLegParams>) -> ToolResult<ModuleView> {
        self.edit(|d| d.move_leg(p.module, p.leg, p.x, p.y))
    }

    #[tool(
        description = "Leave out a leg of a drawn module (its index in get_benchwork), e.g. where it rests on a wall batten. Its legs are placed by hand from then on."
    )]
    async fn remove_leg(&self, Parameters(p): Parameters<RemoveLegParams>) -> ToolResult<ModuleView> {
        self.edit(|d| d.remove_leg(p.module, p.leg))
    }

    #[tool(
        description = "Build a drawn module board by board. Its boards start as a copy of what was generated for it (same cut list), listed in get_benchwork with ids; change them with add_board, update_board and delete_board. Only the trackbed stays generated."
    )]
    async fn build_by_hand(&self, Parameters(p): Parameters<ModuleParams>) -> ToolResult<ModuleView> {
        self.edit(|d| d.build_by_hand(p.module))
    }

    #[tool(
        description = "Go back to a generated frame for a module built by hand. Its hand-made boards are thrown away."
    )]
    async fn generate_again(&self, Parameters(p): Parameters<ModuleParams>) -> ToolResult<ModuleView> {
        self.edit(|d| d.generate_again(p.module))
    }

    #[tool(
        description = "Add a board to a module built by hand. Timber (side_beam, end_beam, joist, leg, riser) is a centre line from x1, y1 to x2, y2 (or a length in mm and an angle in radians) with a width across it; beams and joists lie along it, legs and risers stand up. A sheet (top, roadbed) is an outline. width, depth, top and bottom (heights above the floor, mm) left out follow the module and the settings: a beam sits in the frame, a leg goes from the floor to the frame, a riser up to the roadbed under the track, roadbed follows the track."
    )]
    async fn add_board(&self, Parameters(p): Parameters<AddBoardParams>) -> ToolResult<BoardView> {
        self.edit(|d| d.add_board(p.module, p.kind, &p.board))
    }

    #[tool(
        description = "Change a board of a module built by hand: its ends (x1, y1, x2, y2), length or angle (radians), outline (sheets), dx/dy to move it, width, depth, top and bottom in mm. follow: [\"top\", ...] lets those follow the module and the settings again."
    )]
    async fn update_board(&self, Parameters(p): Parameters<UpdateBoardParams>) -> ToolResult<BoardView> {
        self.edit(|d| d.update_board(p.module, p.board, &p.changes))
    }

    #[tool(description = "Delete a board of a module built by hand.")]
    async fn delete_board(&self, Parameters(p): Parameters<BoardParams>) -> ToolResult<ModuleView> {
        self.edit(|d| d.delete_board(p.module, p.board))
    }

    #[tool(
        description = "Find the cleanest way to join two open ends with straights and curves (fewest pieces, few direction changes, no tiny fillers). Changes nothing: returns the pieces with their positions and the remaining gap, or explains why the ends can't be joined.",
        annotations(read_only_hint = true)
    )]
    async fn plan_connection(&self, Parameters(p): Parameters<ConnectParams>) -> ToolResult<ConnectionPlan> {
        self.with_doc(false, |d| d.plan_connection(p.from, p.to, p.system.as_deref()))
            .map(Json)
    }

    #[tool(
        description = "Join two open ends with the pieces plan_connection finds, and return the pieces laid."
    )]
    async fn connect_ends(&self, Parameters(p): Parameters<ConnectParams>) -> ToolResult<ConnectResult> {
        self.edit(|d| d.connect_ends(p.from, p.to, p.system.as_deref()))
    }

    // --- Layers ---

    #[tool(
        description = "Create a layer: a track layer, or a drawing layer below the track (benchwork) or above it (scenery)."
    )]
    async fn create_layer(&self, Parameters(p): Parameters<CreateLayerParams>) -> ToolResult<LayerView> {
        self.edit(|d| d.create_layer(&p.name, p.kind, p.color.as_deref()))
    }

    #[tool(description = "Rename a layer, change its colour, show or hide it, lock or unlock it.")]
    async fn update_layer(&self, Parameters(p): Parameters<UpdateLayerParams>) -> ToolResult<LayerView> {
        self.edit(|d| d.update_layer(p.layer, &p.changes))
    }

    #[tool(
        description = "Delete a layer. If it holds pieces or shapes, move_to names the layer that receives them.",
        annotations(destructive_hint = true)
    )]
    async fn delete_layer(&self, Parameters(p): Parameters<DeleteLayerParams>) -> Result<String, String> {
        self.done(
            |d| d.delete_layer(p.layer, p.move_to),
            format!("Deleted layer {}.", p.layer),
        )
    }

    #[tool(description = "Move a layer up or down in drawing order among layers of its kind.")]
    async fn move_layer(&self, Parameters(p): Parameters<MoveLayerParams>) -> Result<String, String> {
        let up = matches!(p.direction, Direction::Up);
        self.done(|d| d.move_layer(p.layer, up), format!("Moved layer {}.", p.layer))
    }

    #[tool(description = "Move track pieces to another track layer.")]
    async fn move_pieces_to_layer(
        &self,
        Parameters(p): Parameters<MoveToLayerParams>,
    ) -> Result<String, String> {
        let n = p.pieces.len();
        self.done(
            |d| d.move_pieces_to_layer(&p.pieces, p.layer),
            format!("Moved {n} piece(s) to layer {}.", p.layer),
        )
    }

    // --- Blocks ---

    #[tool(description = "Create a block (a track section for train control) from pieces.")]
    async fn create_block(&self, Parameters(p): Parameters<CreateBlockParams>) -> ToolResult<BlockView> {
        self.edit(|d| d.create_block(p.name.as_deref(), &p.pieces, p.color.as_deref()))
    }

    #[tool(description = "Rename a block or change its colour.")]
    async fn update_block(&self, Parameters(p): Parameters<UpdateBlockParams>) -> ToolResult<BlockView> {
        self.edit(|d| d.update_block(p.block, &p.changes))
    }

    #[tool(
        description = "Delete a block. Its pieces stay on the layout, outside any block.",
        annotations(destructive_hint = true)
    )]
    async fn delete_block(&self, Parameters(p): Parameters<BlockParams>) -> Result<String, String> {
        self.done(|d| d.delete_block(p.block), format!("Deleted block {}.", p.block))
    }

    #[tool(description = "Put pieces into a block, or take them out of their block (block = null).")]
    async fn set_pieces_block(&self, Parameters(p): Parameters<SetBlockParams>) -> Result<String, String> {
        let n = p.pieces.len();
        self.done(
            |d| d.set_pieces_block(&p.pieces, p.block),
            format!("Updated the block of {n} piece(s)."),
        )
    }

    #[tool(
        description = "Set what carries pieces: 'benchwork' (roadbed, trackbed and risers from the generated benchwork) or 'none' (no benchwork under them: the track spans a gap, for a bridge or viaduct). Heights are kept."
    )]
    async fn set_track_support(&self, Parameters(p): Parameters<SetSupportParams>) -> Result<String, String> {
        let n = p.pieces.len();
        self.done(
            |d| d.set_track_support(&p.pieces, p.support),
            format!("Set the support of {n} piece(s) to {:?}.", p.support).to_lowercase(),
        )
    }

    // --- Shapes ---

    #[tool(
        description = "Draw a shape (rect, polygon, polyline or text) on a below-track layer (base drawings, walls) or an above-track layer (scenery, labels); not on the generated benchwork layers."
    )]
    async fn add_shape(&self, Parameters(p): Parameters<AddShapeParams>) -> ToolResult<ShapeView> {
        self.edit(|d| d.add_shape(p.layer, &p.geometry, &p.style))
    }

    #[tool(description = "Change a shape's geometry, colours, line width or layer.")]
    async fn update_shape(&self, Parameters(p): Parameters<UpdateShapeParams>) -> ToolResult<ShapeView> {
        self.edit(|d| d.update_shape(p.shape, p.geometry.as_ref(), &p.style, p.layer))
    }

    #[tool(description = "Delete shapes.", annotations(destructive_hint = true))]
    async fn delete_shapes(&self, Parameters(p): Parameters<ShapesParams>) -> Result<String, String> {
        let n = p.shapes.len();
        self.done(|d| d.delete_shapes(&p.shapes), format!("Deleted {n} shape(s)."))
    }

    // --- Layout and files ---

    #[tool(
        description = "Start a new, empty layout. Unsaved changes to the current layout are lost.",
        annotations(destructive_hint = true)
    )]
    async fn new_layout(&self, Parameters(p): Parameters<NewLayoutParams>) -> Result<String, String> {
        self.done(
            |d| {
                d.new_layout(&p.name);
                Ok(())
            },
            format!("Started new layout '{}'.", p.name),
        )
    }

    #[tool(description = "Save the layout to a .railcraft file.")]
    async fn save_layout(&self, Parameters(p): Parameters<SaveParams>) -> ToolResult<Saved> {
        self.edit(|d| {
            d.save(p.path.as_deref().map(Path::new))
                .map(|path| Saved { path })
        })
    }

    #[tool(
        description = "Open a .railcraft file, replacing the current layout. Unsaved changes are lost.",
        annotations(destructive_hint = true)
    )]
    async fn open_layout(&self, Parameters(p): Parameters<OpenParams>) -> ToolResult<LayoutView> {
        self.edit(|d| d.open(Path::new(&p.path)))
    }
}

#[tool_handler]
impl ServerHandler for RailCraftServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(
                Implementation::new("railcraft", env!("CARGO_PKG_VERSION")).with_title("RailCraft"),
            )
            .with_instructions(INSTRUCTIONS)
    }
}

// --- Transports ---------------------------------------------------------------------

/// Serve over stdio until the client disconnects (headless use).
pub async fn serve_stdio<S>(server: S) -> Result<(), Box<dyn std::error::Error + Send + Sync>>
where
    S: ServerHandler,
{
    let running = server.serve(rmcp::transport::stdio()).await?;
    running.waiting().await?;
    Ok(())
}

/// Serve Streamable HTTP at `http://<addr>/mcp` until the process ends.
/// Binds first and returns the bound address through `ready`, so callers
/// can report the real port (useful with port 0).
pub async fn serve_http<S>(server: S, addr: SocketAddr, ready: impl FnOnce(SocketAddr)) -> std::io::Result<()>
where
    S: ServerHandler + Clone + Send + Sync + 'static,
{
    let service = StreamableHttpService::new(
        move || Ok(server.clone()),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default(),
    );
    let router = axum::Router::new().nest_service("/mcp", service);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    ready(listener.local_addr()?);
    axum::serve(listener, router).await
}
