//! RailCraft's built-in MCP server.
//!
//! Every tool is a thin wrapper over an operation on
//! [`railcraft_document::Document`], the same operations the GUI uses, so an
//! agent can do what a human can. The server runs inside the desktop app over
//! Streamable HTTP (agent and human share the live layout), or headless over
//! stdio.

use railcraft_document::{
    AreaView, BenchworkChanges, BenchworkView, BlockChanges, BlockView, BoardChanges, BoardView,
    ConnectResult, ConnectionPlan, DeleteResult, Document, EndRef, HeightRulesView, LayerChanges,
    LayerKindView, LayerView, LayoutView, ModelExport, ModelFormat, ModelGroup, ModuleChanges, ModuleView,
    NetTransport, OpError, PartLine, PieceInfo, PieceView, Placement, ShapeGeometry, ShapeStyle, ShapeView,
    SharedDocument, StationSettings, SwitchChanges, SystemInfo, TrackSupport,
};
use railcraft_protocols::marklin::{self, BusMember, FoundStation};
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

pub use railcraft_control;
use railcraft_control::{
    Direction as Travel, Operation, OperationView, Refusal, Request, SharedOperation, Spot, StationChoice,
};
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
Turnouts and slips get their accessory decoder address(es) with set_switch_control; \
get_layout shows each switch piece's positions (straight, diverging, left, right) and settings. \
Areas (stations, shadow stations, junctions) group turnouts: group_switches works them out \
from the track, name_switches gives turnouts names like \"SS1-3\" (area code and number, left \
to right); create_area, update_area and update_switch set them by hand. set_switch accepts \
a turnout's name. \
The human user sees every change live in the RailCraft window.

Operating (driving trains): start_operating connects to a command station: the simulator, or \
marklin_can for the real layout (a Märklin Central Station or a Gleisbox with a CAN gateway such \
as the SRSEII; set_command_station sets its address, test_command_station lists the devices on \
its bus, find_command_stations looks on the network). A block's s88 contact (update_block \
feedback) makes real occupancy show on it. get_operation \
shows power, turnouts, locos (from the train collection, with their functions) \
and a log; pass log_since to get only new entries. set_power switches track power; nothing \
moves while it is off. drive sets a loco's speed in percent (by name, collection id or address \
like \"MM 21\"); set_function by number or role (horn, headlights); set_switch sets a turnout \
by position name. Requests go through the same safety checks as the window and are refused \
with a reason (power off, turnout locked). emergency_stop always works and switches the track off.

Trains on the layout: place_train puts a loco or a set from the collection on a block (the \
simulator then runs it along the track). A placed train is tracked from block to block and \
protected: driving it reserves the block ahead and stops it before a block that is occupied, \
reserved or whose turnouts aren't set, and it drives on by itself once the way is clear (its \
`waiting` in get_operation's trains says why it stands). send_train gives it a destination \
block: the route is found, turnouts are set and locked, and it stops there; it only runs the \
way it faces, so turn it round first (drive with the other direction) when needed.";

/// Called after every change, e.g. to make the GUI redraw.
pub type OnChange = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct RailCraftServer {
    doc: SharedDocument,
    op: SharedOperation,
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

/// A turnout by name or by piece id.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SwitchRef {
    Id(u64),
    Name(String),
}

impl SwitchRef {
    fn text(&self) -> String {
        match self {
            Self::Id(id) => id.to_string(),
            Self::Name(n) => n.clone(),
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateAreaParams {
    /// E.g. "Shadow station 1", "Main station".
    pub name: String,
    /// Short code turnout names start with, e.g. "SS1" (default: made from the name).
    pub code: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateAreaParams {
    /// Area id from get_layout.
    pub area: u64,
    pub name: Option<String>,
    pub code: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AreaParams {
    /// Area id from get_layout.
    pub area: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateSwitchParams {
    /// Piece id of the turnout or slip.
    pub piece: u64,
    #[serde(flatten)]
    pub changes: SwitchChanges,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GroupSwitchesParams {
    /// Also move turnouts that are already in an area (default: only those without one).
    #[serde(default)]
    pub replace: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct NameSwitchesParams {
    /// Also rename turnouts that already have a name (default: only unnamed ones).
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AreaList {
    pub areas: Vec<AreaView>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SwitchName {
    pub piece: u64,
    pub name: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SwitchNames {
    /// The turnouts that got a (new) name.
    pub named: Vec<SwitchName>,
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
pub struct SetSwitchParams {
    /// Piece id of a turnout or slip, from get_layout.
    pub piece: u64,
    /// Decoder address(es): one for a turnout or slip, two for a three-way
    /// turnout (left drive first). Empty to remove the settings.
    pub addresses: Vec<u16>,
    /// mm (Märklin Motorola, 1–320; the default) or dcc (1–2048).
    #[serde(default)]
    pub protocol: railcraft_document::AccessoryProtocol,
    /// Swap green (straight) and red (diverging), for a drive mounted the other way round.
    #[serde(default)]
    pub inverted: bool,
    /// How long the coil is powered, ms (default 200).
    pub switch_time_ms: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StartOperatingParams {
    /// simulator (default): a pretend command station with pretend trains.
    /// marklin_can: the real layout, through the command station set with
    /// set_command_station.
    pub station: Option<StationChoice>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommandStationParams {
    /// Host name or IP address, optionally with ":port" (default port 15731).
    /// An SRSEII Gleisbox is usually "modellbahn".
    pub host: Option<String>,
    /// tcp (default) or udp.
    pub transport: Option<NetTransport>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StationTest {
    pub host: String,
    pub transport: NetTransport,
    /// The devices on the command station's bus that answered.
    pub members: Vec<BusMember>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FoundStations {
    /// Märklin command stations found; use one with set_command_station.
    pub stations: Vec<FoundStation>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetOperationParams {
    /// Only log entries after this seq (from an earlier call).
    pub log_since: Option<u64>,
    /// Read the locos from the train collection again.
    #[serde(default)]
    pub reload_locos: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PowerParams {
    pub on: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetSwitchStateParams {
    /// The turnout or slip: its name ("SS1-3") or piece id.
    pub piece: SwitchRef,
    /// Position name (straight, diverging, left, right) or index.
    pub position: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DriveParams {
    /// Loco name (or a unique part), collection id, or address like "MM 21".
    pub loco: String,
    /// 0 (stop) to 100.
    pub speed_percent: f64,
    /// forward or reverse; leave out to keep the direction.
    pub direction: Option<Travel>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlaceTrainParams {
    /// A set from the collection (name or id; get_operation's sets) or a loco
    /// (name, collection id or address like "MM 21"). A set's length is its vehicles'.
    pub train: String,
    /// Block name or id (get_operation's blocks).
    pub block: String,
    /// The neighbouring block the train faces (drives towards when going
    /// forward). Default: the block's first end.
    pub facing: Option<String>,
    /// Where in the block, seen the way it faces: start (its tail at the
    /// back), middle, or end (its front near the end it faces; the default).
    #[serde(default)]
    pub at: Spot,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TrainParams {
    /// Train name (or a unique part), set or loco id, or its loco.
    pub train: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SendTrainParams {
    /// Train name (or a unique part), set or loco id, or its loco.
    pub train: String,
    /// Destination block name or id.
    pub destination: String,
    /// 1–100 % of top speed. Default: the speed it runs at, or 50 %.
    pub speed_percent: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FunctionParams {
    /// Loco name (or a unique part), collection id, or address like "MM 21".
    pub loco: String,
    /// Number ("F0", "3") or role (headlights, horn, telex_front…).
    pub function: String,
    pub on: bool,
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
    /// A server with its own operation, without a train collection.
    pub fn new(doc: SharedDocument, on_change: Option<OnChange>) -> Self {
        let notify = on_change.clone();
        let op = Operation::new(
            None,
            Arc::new(move || {
                if let Some(n) = &notify {
                    n();
                }
            }),
        )
        .shared();
        Self::with_operation(doc, op, on_change)
    }

    /// A server that shares the operation with the window.
    pub fn with_operation(doc: SharedDocument, op: SharedOperation, on_change: Option<OnChange>) -> Self {
        Self { doc, op, on_change }
    }

    fn operate(&self, f: impl FnOnce(&Operation) -> Result<String, Refusal>) -> Result<String, String> {
        f(&self.op).map_err(|e| e.to_string())
    }

    /// Run `f` on the document. `changes` marks operations that edit it.
    fn with_doc<T>(
        &self,
        changes: bool,
        f: impl FnOnce(&mut Document) -> Result<T, OpError>,
    ) -> Result<T, String> {
        let result = {
            let mut doc = self.doc.lock().map_err(|_| "document lock poisoned".to_owned())?;
            let result = f(&mut doc).map_err(|e| e.to_string());
            if changes && result.is_ok() {
                // Operating follows the layout (turnout settings).
                self.op.reconfigure(doc.layout());
            }
            result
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

    // --- Areas and turnout names ---

    #[tool(
        description = "Create an area: a part of the layout like a station, shadow station or junction. Turnouts are grouped by area and their names start with its code."
    )]
    async fn create_area(&self, Parameters(p): Parameters<CreateAreaParams>) -> ToolResult<AreaView> {
        self.edit(|d| d.create_area(&p.name, p.code.as_deref()))
    }

    #[tool(
        description = "Rename an area or change its code. Turnout names stay; run name_switches with overwrite to follow a new code."
    )]
    async fn update_area(&self, Parameters(p): Parameters<UpdateAreaParams>) -> ToolResult<AreaView> {
        self.edit(|d| d.update_area(p.area, p.name.as_deref(), p.code.as_deref()))
    }

    #[tool(
        description = "Delete an area. Its turnouts stay, outside any area.",
        annotations(destructive_hint = true)
    )]
    async fn delete_area(&self, Parameters(p): Parameters<AreaParams>) -> Result<String, String> {
        self.done(|d| d.delete_area(p.area), format!("Deleted area {}.", p.area))
    }

    #[tool(
        description = "Name a turnout or slip (a unique logical name like \"SS1-3\"; \"\" removes it) and/or put it in an area (area id; 0 takes it out)."
    )]
    async fn update_switch(&self, Parameters(p): Parameters<UpdateSwitchParams>) -> ToolResult<PieceView> {
        self.edit(|d| d.update_switch(p.piece, &p.changes))
    }

    #[tool(
        description = "Group turnouts into areas worked out from the track: turnouts joined by track outside blocks form a station throat; throats sharing two or more blocks are one station, named after what its tracks' names have in common (\"Shadow 1 track 1/2\" gives \"Shadow 1\"). Returns the areas that got turnouts; rename them with update_area."
    )]
    async fn group_switches(&self, Parameters(p): Parameters<GroupSwitchesParams>) -> ToolResult<AreaList> {
        self.edit(|d| {
            Ok(AreaList {
                areas: d.group_switches(p.replace),
            })
        })
    }

    #[tool(
        description = "Name turnouts by area code and number, left to right on the plan (\"SS1-1\", \"SS1-2\"; \"W1\" outside an area)."
    )]
    async fn name_switches(&self, Parameters(p): Parameters<NameSwitchesParams>) -> ToolResult<SwitchNames> {
        self.edit(|d| {
            Ok(SwitchNames {
                named: d
                    .name_switches(p.overwrite)
                    .into_iter()
                    .map(|(piece, name)| SwitchName { piece, name })
                    .collect(),
            })
        })
    }

    // --- Blocks ---

    #[tool(description = "Create a block (a track section for train control) from pieces.")]
    async fn create_block(&self, Parameters(p): Parameters<CreateBlockParams>) -> ToolResult<BlockView> {
        self.edit(|d| d.create_block(p.name.as_deref(), &p.pieces, p.color.as_deref()))
    }

    #[tool(
        description = "Rename a block, change its colour, put it in an area (a station, the line…; area 0 takes it out), or set the s88 feedback contact that reports it occupied (feedback: {module, contact}, from 1; module 0 removes it)."
    )]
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

    #[tool(
        description = "Set how a turnout or slip is switched: its accessory decoder address(es) (one, or two for a three-way turnout), protocol (mm or dcc), inverted, switching time. get_layout shows each switch piece's positions and settings. Empty addresses remove the settings."
    )]
    async fn set_switch_control(&self, Parameters(p): Parameters<SetSwitchParams>) -> Result<String, String> {
        let control = (!p.addresses.is_empty()).then(|| railcraft_document::SwitchControl {
            protocol: p.protocol,
            addresses: p.addresses.clone(),
            inverted: p.inverted,
            switch_time_ms: p
                .switch_time_ms
                .unwrap_or(railcraft_document::DEFAULT_SWITCH_TIME_MS),
        });
        let message = match &control {
            Some(c) => format!(
                "Piece {} is switched by {} address {:?}.",
                p.piece,
                c.protocol.label(),
                c.addresses
            ),
            None => format!("Removed the switch settings of piece {}.", p.piece),
        };
        self.done(|d| d.set_switch_control(p.piece, control), message)
    }

    // --- Operating ---

    #[tool(
        description = "Start operating the open layout with a command station (station: simulator, or marklin_can for the real layout at the address from set_command_station). Turnout positions saved with the layout are restored. Track power starts off: switch it on with set_power."
    )]
    async fn start_operating(
        &self,
        Parameters(p): Parameters<StartOperatingParams>,
    ) -> Result<String, String> {
        let doc = self.doc.lock().map_err(|_| "document lock poisoned".to_owned())?;
        Ok(self
            .op
            .start(doc.layout(), doc.path(), p.station.unwrap_or_default()))
    }

    #[tool(
        description = "Set the network address of the layout's Märklin command station (a Central Station, or a Gleisbox with an SRSEII or other CAN gateway), kept with the layout. Leave both out to read it. Then start_operating with station marklin_can."
    )]
    async fn set_command_station(
        &self,
        Parameters(p): Parameters<CommandStationParams>,
    ) -> ToolResult<StationSettings> {
        if p.host.is_none() && p.transport.is_none() {
            return self.with_doc(false, |d| Ok(d.command_station())).map(Json);
        }
        self.edit(|d| Ok(d.set_command_station(p.host.as_deref(), p.transport)))
    }

    #[tool(
        description = "Connect to a Märklin command station and list the devices on its bus (Gleisbox, Mobile Station 2, Link S88…) without changing anything. host and transport default to the layout's command station.",
        annotations(read_only_hint = true)
    )]
    async fn test_command_station(
        &self,
        Parameters(p): Parameters<CommandStationParams>,
    ) -> ToolResult<StationTest> {
        let mut settings = self.with_doc(false, |d| Ok(d.command_station()))?;
        if let Some(h) = p.host {
            settings.host = h;
        }
        if let Some(t) = p.transport {
            settings.transport = t;
        }
        let s = settings.clone();
        let members = tokio::task::spawn_blocking(move || {
            marklin::probe(
                &s,
                marklin::UDP_LISTEN_PORT,
                std::time::Duration::from_millis(1500),
            )
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
        if members.is_empty() {
            return Err(format!(
                "connected to {}, but no Märklin device answered; is the Gleisbox switched on?",
                settings.host
            ));
        }
        Ok(Json(StationTest {
            host: settings.host,
            transport: settings.transport,
            members,
        }))
    }

    #[tool(
        description = "Look for Märklin command stations on the network (a ping broadcast, and the SRSEII's usual name modellbahn).",
        annotations(read_only_hint = true)
    )]
    async fn find_command_stations(&self) -> ToolResult<FoundStations> {
        let stations = tokio::task::spawn_blocking(|| {
            marklin::discover(marklin::UDP_LISTEN_PORT, std::time::Duration::from_millis(1500))
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
        Ok(Json(FoundStations { stations }))
    }

    #[tool(description = "Stop operating: track power off, command station disconnected.")]
    async fn stop_operating(&self) -> Result<String, String> {
        Ok(self.op.stop())
    }

    #[tool(
        description = "Operating state: command station, track power, turnouts (positions, where they stand, locked), locos (from the train collection: address, speed %, direction, functions with roles) and the log. log_since gives only log entries after that seq.",
        annotations(read_only_hint = true)
    )]
    async fn get_operation(
        &self,
        Parameters(p): Parameters<GetOperationParams>,
    ) -> ToolResult<OperationView> {
        if p.reload_locos {
            self.op.reload_locos();
        }
        Ok(Json(self.op.view(p.log_since.unwrap_or(0))))
    }

    #[tool(description = "Switch track power on or off. Off stops every loco.")]
    async fn set_power(&self, Parameters(p): Parameters<PowerParams>) -> Result<String, String> {
        self.operate(|op| op.request(Request::Power(p.on)))
    }

    #[tool(
        description = "Emergency stop: the track is switched off at once and every train stands still. Always accepted."
    )]
    async fn emergency_stop(&self) -> Result<String, String> {
        if !self.op.is_running() {
            return Ok("Not operating: nothing is running.".into());
        }
        self.operate(|op| op.request(Request::EmergencyStop))
    }

    #[tool(
        description = "Set a turnout or slip (piece id from get_operation's switches) to a position by name (straight, diverging, left, right) or index. Refused when locked, without a decoder address, or with power off."
    )]
    async fn set_switch(&self, Parameters(p): Parameters<SetSwitchStateParams>) -> Result<String, String> {
        self.operate(|op| op.set_switch(&p.piece.text(), &p.position))
    }

    #[tool(
        description = "Drive a loco by hand: speed 0–100 % of its top speed; direction forward or reverse (default: as it is). The loco by name, collection id or address (\"MM 21\", \"DCC 212\")."
    )]
    async fn drive(&self, Parameters(p): Parameters<DriveParams>) -> Result<String, String> {
        self.operate(|op| op.drive(&p.loco, p.speed_percent, p.direction))
    }

    #[tool(
        description = "Switch a loco function on or off, by number (\"F0\", \"3\") or by role from the collection (headlights, horn, telex_front…)."
    )]
    async fn set_function(&self, Parameters(p): Parameters<FunctionParams>) -> Result<String, String> {
        self.operate(|op| op.set_function(&p.loco, &p.function, p.on))
    }

    #[tool(
        description = "Put a loco or a set from the collection on a block, its front near the end it faces. It must fit, the block must be free, and operating must be started. A train already placed with that loco is moved."
    )]
    async fn place_train(&self, Parameters(p): Parameters<PlaceTrainParams>) -> Result<String, String> {
        self.operate(|op| op.place_train(&p.train, &p.block, p.facing.as_deref(), p.at))
    }

    #[tool(
        description = "Take a train off the layout, waiting or moving: it is stopped first, its destination cancelled, and its blocks and turnouts freed."
    )]
    async fn remove_train(&self, Parameters(p): Parameters<TrainParams>) -> Result<String, String> {
        self.operate(|op| op.remove_train(&p.train))
    }

    #[tool(
        description = "Send a placed train to a destination block. It runs the way it faces, sets and locks the turnouts on its route, waits where the way isn't free, and stops in the destination. Driving it by hand cancels the destination. Follow it in get_operation's trains (block, route, waiting) and log."
    )]
    async fn send_train(&self, Parameters(p): Parameters<SendTrainParams>) -> Result<String, String> {
        self.operate(|op| op.send_train(&p.train, &p.destination, p.speed_percent))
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
