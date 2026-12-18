//! Serializable views and arguments of the document API.
//!
//! These are what agents see (via MCP) and send, so every field is
//! documented: the doc comments become the JSON schema descriptions.
//! Colours are "#rrggbb" strings.

use railcraft_core::{
    BenchLayer, BenchPartKind, BenchStyle, BenchworkSettings, LayerKind, ShapeKind, TrackSupport,
    TrackbedMode, glam::DVec2,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A track end on the layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct EndRef {
    /// Piece id.
    pub piece: u64,
    /// Connector index on that piece.
    pub connector: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectorView {
    pub index: usize,
    pub x: f64,
    pub y: f64,
    /// Rail-top height at this end, mm.
    pub z: f64,
    /// Direction pointing out of the piece, degrees counter-clockwise from +x.
    pub heading_deg: f64,
    /// The connector it is joined to, or null for an open end.
    pub joined_to: Option<EndRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PieceView {
    pub id: u64,
    pub system: String,
    pub article: String,
    pub name: String,
    /// Position of the piece origin (connector 0), mm.
    pub x: f64,
    pub y: f64,
    pub rotation_deg: f64,
    /// Layer id.
    pub layer: u64,
    /// Block id, or null.
    pub block: Option<u64>,
    /// Hard-set rail-top height in mm, or null when calculated from the track around it.
    pub height_mm: Option<f64>,
    /// Steepest route through the piece, percent.
    pub grade_percent: f64,
    /// benchwork (roadbed, trackbed, risers) or none (a bridge or viaduct).
    pub support: TrackSupport,
    /// For turnouts and slips: their positions and how they are switched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch: Option<SwitchView>,
    pub connectors: Vec<ConnectorView>,
}

/// A turnout or slip: what positions it has and what switches it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SwitchView {
    /// Position names, position 0 (the main route) first: straight,
    /// diverging, left, right.
    pub positions: Vec<String>,
    /// Decoder addresses it needs: 1, or 2 for a three-way turnout.
    pub addresses_needed: usize,
    /// Decoder address(es), protocol, inverted, switching time; null when not set up yet.
    pub control: Option<crate::SwitchControl>,
    /// Logical name, e.g. "SS1-3"; null when it has none.
    pub name: Option<String>,
    /// The area (station, shadow station…) it belongs to, or null.
    pub area: Option<u64>,
}

/// A part of the layout turnouts are grouped by: a station, a shadow
/// station, a junction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AreaView {
    pub id: u64,
    pub name: String,
    /// Short code that turnout names start with, e.g. "SS1".
    pub code: String,
    /// Its turnouts and slips, left to right.
    pub switches: Vec<u64>,
    /// Its blocks (station tracks, stretches of line).
    pub blocks: Vec<u64>,
}

/// Changes to a turnout or slip; leave out what stays the same.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SwitchChanges {
    /// Logical name; "" removes it. Names are unique.
    pub name: Option<String>,
    /// Area id; 0 takes it out of its area.
    pub area: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OpenEnd {
    pub piece: u64,
    pub connector: usize,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub heading_deg: f64,
}

/// What a layer holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayerKindView {
    /// Drawings below the track: benchwork, baseboards, walls.
    Below,
    /// Track pieces.
    Track,
    /// Drawings above the track: scenery, buildings, labels.
    Above,
}

impl From<LayerKind> for LayerKindView {
    fn from(k: LayerKind) -> Self {
        match k {
            LayerKind::Below => Self::Below,
            LayerKind::Track => Self::Track,
            LayerKind::Above => Self::Above,
        }
    }
}

impl From<LayerKindView> for LayerKind {
    fn from(k: LayerKindView) -> Self {
        match k {
            LayerKindView::Below => Self::Below,
            LayerKindView::Track => Self::Track,
            LayerKindView::Above => Self::Above,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LayerView {
    pub id: u64,
    pub name: String,
    pub kind: LayerKindView,
    pub color: String,
    pub visible: bool,
    /// Locked layers cannot be edited.
    pub locked: bool,
    /// Number of pieces (track layers), shapes (other layers) or generated
    /// boards on it.
    pub items: usize,
    /// Set on the layers holding generated benchwork (frame, top, risers,
    /// roadbed, trackbed): they come and go with the benchwork and can't be
    /// drawn on or deleted, but can be hidden, locked and moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generated: Option<BenchLayer>,
}

/// Changes to a layer; leave out what stays the same.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LayerChanges {
    pub name: Option<String>,
    /// "#rrggbb".
    pub color: Option<String>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BlockView {
    pub id: u64,
    pub name: String,
    pub color: String,
    pub pieces: Vec<u64>,
    /// Track length along the main route of its pieces, mm.
    pub length_mm: f64,
    /// The area it belongs to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area: Option<u64>,
    /// The feedback contact that reports it occupied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feedback: Option<railcraft_core::FeedbackContact>,
}

/// Changes to a block; leave out what stays the same.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BlockChanges {
    pub name: Option<String>,
    /// "#rrggbb".
    pub color: Option<String>,
    /// Area id to put it in; 0 takes it out of its area.
    pub area: Option<u64>,
    /// The s88 contact that reports it occupied ({"module": 2, "contact": 5},
    /// both from 1); module 0 removes it.
    pub feedback: Option<railcraft_core::FeedbackContact>,
}

/// Shape geometry in mm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ShapeGeometry {
    /// Axis-aligned rectangle between two corners.
    Rect { x1: f64, y1: f64, x2: f64, y2: f64 },
    /// Closed polygon, at least 3 points as [x, y].
    Polygon { points: Vec<[f64; 2]> },
    /// Open line through at least 2 points as [x, y].
    Polyline { points: Vec<[f64; 2]> },
    /// Text label; (x, y) is its lower-left corner, size its height in mm (default 40).
    Text {
        x: f64,
        y: f64,
        text: String,
        size: Option<f64>,
    },
}

impl ShapeGeometry {
    pub(crate) fn from_kind(k: &ShapeKind) -> Self {
        let pts = |v: &[DVec2]| v.iter().map(|p| [p.x, p.y]).collect();
        match k {
            ShapeKind::Rect { min, max } => Self::Rect {
                x1: min.x,
                y1: min.y,
                x2: max.x,
                y2: max.y,
            },
            ShapeKind::Polygon { points } => Self::Polygon { points: pts(points) },
            ShapeKind::Polyline { points } => Self::Polyline { points: pts(points) },
            ShapeKind::Text { pos, text, size } => Self::Text {
                x: pos.x,
                y: pos.y,
                text: text.clone(),
                size: Some(*size),
            },
        }
    }

    pub(crate) fn to_kind(&self) -> Result<ShapeKind, String> {
        let pts = |v: &[[f64; 2]]| v.iter().map(|p| DVec2::new(p[0], p[1])).collect::<Vec<_>>();
        Ok(match self {
            Self::Rect { x1, y1, x2, y2 } => ShapeKind::Rect {
                min: DVec2::new(x1.min(*x2), y1.min(*y2)),
                max: DVec2::new(x1.max(*x2), y1.max(*y2)),
            },
            Self::Polygon { points } if points.len() >= 3 => ShapeKind::Polygon { points: pts(points) },
            Self::Polygon { .. } => return Err("a polygon needs at least 3 points".into()),
            Self::Polyline { points } if points.len() >= 2 => ShapeKind::Polyline { points: pts(points) },
            Self::Polyline { .. } => return Err("a polyline needs at least 2 points".into()),
            Self::Text { x, y, text, size } => ShapeKind::Text {
                pos: DVec2::new(*x, *y),
                text: text.clone(),
                size: size.unwrap_or(40.0).max(1.0),
            },
        })
    }
}

/// Shape colours and line width; leave out what stays the same (or the default).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ShapeStyle {
    /// Line colour "#rrggbb" (default: the layer's colour).
    pub stroke: Option<String>,
    /// Fill colour "#rrggbb", or "none" for no fill.
    pub fill: Option<String>,
    /// Line width in mm (default 3).
    pub stroke_width: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ShapeView {
    pub id: u64,
    pub layer: u64,
    pub geometry: ShapeGeometry,
    pub stroke: String,
    pub fill: Option<String>,
    pub stroke_width: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HeightRulesView {
    /// Steepest allowed grade, percent.
    pub max_grade_percent: f64,
    /// Least vertical distance between crossing tracks, mm.
    pub min_clearance_mm: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConflictView {
    /// too_steep, step or clearance.
    pub kind: String,
    pub pieces: Vec<u64>,
    pub message: String,
    /// Where tracks cross (clearance conflicts only).
    pub x: Option<f64>,
    pub y: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LayoutView {
    pub name: String,
    /// File the layout was last saved to or opened from.
    pub path: Option<String>,
    pub unsaved_changes: bool,
    /// In drawing order: below-track layers, track layers, above-track layers.
    pub layers: Vec<LayerView>,
    pub blocks: Vec<BlockView>,
    /// Stations, shadow stations, junctions: turnouts are grouped by them.
    pub areas: Vec<AreaView>,
    pub pieces: Vec<PieceView>,
    pub open_ends: Vec<OpenEnd>,
    pub shapes: Vec<ShapeView>,
    pub height_rules: HeightRulesView,
    /// Height problems: steep grades, steps between hard-set heights, too little clearance.
    pub conflicts: Vec<ConflictView>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SystemInfo {
    pub id: String,
    pub name: String,
    pub manufacturer: String,
    pub gauge_mm: f64,
    pub piece_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PieceInfo {
    pub article: String,
    pub name: String,
    /// straight, curve, turnout or crossing.
    pub category: String,
    /// Shape in words, e.g. "curve R437.5 mm 30° left".
    pub shape: String,
    pub connector_count: usize,
    /// Remarks on the data, e.g. inferred dimensions.
    pub note: Option<String>,
}

/// Where to put a piece that is not attached to an open end.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Placement {
    /// Position of the joining connector, mm.
    pub x: f64,
    pub y: f64,
    /// Direction the piece runs from there, degrees counter-clockwise from +x.
    #[serde(default)]
    pub rotation_deg: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DeleteResult {
    pub deleted: Vec<u64>,
    /// Ends of remaining pieces that were joined to deleted ones and are
    /// now open, nearest first. Useful to continue building from there.
    pub freed_ends: Vec<EndRef>,
}

/// One line of the parts list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PartLine {
    pub system: String,
    pub article: String,
    pub name: String,
    pub count: usize,
}

/// One piece of a planned connection, in laying order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlannedPiece {
    pub system: String,
    pub article: String,
    pub name: String,
    /// Which of its connectors joins the previous piece (1 lays a curve
    /// turning right).
    pub attach_by: usize,
    /// Where it will be placed (pose of connector 0's piece origin), mm.
    pub x: f64,
    pub y: f64,
    pub rotation_deg: f64,
}

/// A way to join two open ends with catalog pieces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectionPlan {
    pub from: EndRef,
    pub to: EndRef,
    pub system: String,
    pub pieces: Vec<PlannedPiece>,
    /// Remaining distance between the last piece and the target end, mm.
    pub gap_mm: f64,
    /// Remaining heading mismatch at the target end, degrees.
    pub heading_error_deg: f64,
}

/// The pieces laid by connect_ends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectResult {
    pub pieces: Vec<PieceView>,
    pub gap_mm: f64,
    /// Whether the last piece is joined to the target end.
    pub joined: bool,
}

/// Changes to the benchwork settings; fields left out stay as they are.
/// Sizes in mm.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BenchworkChanges {
    /// Generate benchwork for this layout.
    pub enabled: Option<bool>,
    /// table (plywood top) or open_grid (cut-out roadbed on risers).
    pub style: Option<BenchStyle>,
    /// Floor to the surface under track at height 0.
    pub top_height: Option<f64>,
    /// Frame edge beyond the track bed.
    pub margin: Option<f64>,
    /// Largest module, long side.
    pub max_module_length: Option<f64>,
    /// Largest module, short side.
    pub max_module_width: Option<f64>,
    pub timber_thickness: Option<f64>,
    pub timber_depth: Option<f64>,
    pub joist_spacing: Option<f64>,
    pub leg_size: Option<f64>,
    pub leg_spacing: Option<f64>,
    /// Plywood for the top and the roadbed.
    pub sheet_thickness: Option<f64>,
    /// Roadbed beyond the track bed, each side; used when roadbed_width is automatic.
    pub roadbed_margin: Option<f64>,
    /// Roadbed width under a single track, mm; 0 = automatic (track bed plus roadbed_margin).
    pub roadbed_width: Option<f64>,
    /// Open grid: from the top of the frame to the top of the roadbed under
    /// track at height 0; risers there are this less the plywood.
    pub grid_drop: Option<f64>,
    /// Table: distance between risers under raised track.
    pub riser_spacing: Option<f64>,
    /// Shortest riser that can be fixed.
    pub min_riser: Option<f64>,
    /// Cork underlay: auto (not under track with its own ballast bed, like
    /// Märklin C), on or off.
    pub trackbed: Option<TrackbedMode>,
    pub trackbed_thickness: Option<f64>,
    /// Underlay beyond the track bed, each side; used when trackbed_width is automatic.
    pub trackbed_margin: Option<f64>,
    /// Underlay width under a single track, mm; 0 = automatic (track bed plus trackbed_margin).
    pub trackbed_width: Option<f64>,
    /// Generate modules for track outside the modules drawn by hand (off:
    /// that track is flagged instead).
    pub fill_rest: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModuleView {
    /// The id of a module drawn by hand; none for a generated one (turn
    /// those into drawn ones with modules_from_generated to edit them).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    pub name: String,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    /// Floor to the surface under track at height 0, mm.
    pub top_height: f64,
    pub style: BenchStyle,
    /// Its own height and style rather than the layout's.
    pub own_height: bool,
    pub own_style: bool,
    /// Where its legs stand, [x, y] in layout mm, in order (a leg's index
    /// is its place here).
    pub legs: Vec<[f64; 2]>,
    /// Legs placed by hand rather than spread automatically.
    pub legs_by_hand: bool,
    /// Built board by board (build_by_hand): `boards` are its frame, legs,
    /// top, roadbed and risers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_hand: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boards: Vec<BoardView>,
}

/// A board of a module built by hand, with its sizes and heights as built.
/// Timber (beams, joists, legs, risers) is a centre line in plan from
/// (x1, y1) to (x2, y2) with a width across it; a sheet (top, roadbed) is
/// its outline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoardView {
    pub id: u64,
    pub kind: BenchPartKind,
    /// The generated layer it is drawn on.
    pub layer: BenchLayer,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    /// Along its centre line, mm, and its direction, radians
    /// counter-clockwise from +x (timber).
    pub length: f64,
    pub angle: f64,
    /// Sheets: the outline; timber: its footprint. Layout mm.
    pub outline: Vec<[f64; 2]>,
    /// Width across the line, and depth of a beam or joist (thickness of a
    /// sheet), mm.
    pub width: f64,
    pub depth: f64,
    /// Heights above the floor as built, mm.
    pub z_bottom: f64,
    pub z_top: f64,
    /// Which of width, depth, top and bottom were set rather than following
    /// the module and the settings.
    pub set: Vec<BoardField>,
}

/// A size or height of a board that can follow the module and the
/// settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BoardField {
    Width,
    Depth,
    Top,
    Bottom,
}

/// Changes to a board built by hand; leave out what stays the same.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoardChanges {
    /// Another kind of the same family (timber stays timber).
    pub kind: Option<BenchPartKind>,
    /// Timber: the ends of its centre line, layout mm.
    pub x1: Option<f64>,
    pub y1: Option<f64>,
    pub x2: Option<f64>,
    pub y2: Option<f64>,
    /// Timber: length along its line, mm (the second end moves), and
    /// direction, radians counter-clockwise from +x (turning about the
    /// first end).
    pub length: Option<f64>,
    pub angle: Option<f64>,
    /// Sheets: the outline, layout mm, at least three points.
    pub outline: Option<Vec<[f64; 2]>>,
    /// Move the whole board by this much, mm.
    pub dx: Option<f64>,
    pub dy: Option<f64>,
    /// Sizes and heights, mm.
    pub width: Option<f64>,
    pub depth: Option<f64>,
    pub top: Option<f64>,
    pub bottom: Option<f64>,
    /// Let these follow the module and the settings again.
    #[serde(default)]
    pub follow: Vec<BoardField>,
}

/// Changes to a module drawn by hand; leave out what stays the same.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModuleChanges {
    pub name: Option<String>,
    /// Its corners, mm; give any of them to move an edge.
    pub x1: Option<f64>,
    pub y1: Option<f64>,
    pub x2: Option<f64>,
    pub y2: Option<f64>,
    /// Its own height (floor to the surface under track at height 0), mm;
    /// 0: the layout's.
    pub top_height: Option<f64>,
    /// table, open_grid, or layout (the layout's style).
    pub style: Option<ModuleStyle>,
    /// true: spread the legs automatically again.
    pub auto_legs: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModuleStyle {
    Table,
    OpenGrid,
    /// The layout's style.
    Layout,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BenchPartView {
    pub kind: BenchPartKind,
    /// The generated layer it is drawn on.
    pub layer: BenchLayer,
    /// Module name, e.g. "M1".
    pub module: String,
    /// Footprint in plan, mm.
    pub outline: Vec<[f64; 2]>,
    /// Heights above the floor, mm.
    pub z_bottom: f64,
    pub z_top: f64,
    /// As cut, mm. For a riser the length is its height.
    pub length: f64,
    pub width: f64,
    pub thickness: f64,
    /// Track pieces it carries.
    pub pieces: Vec<u64>,
    /// The board built by hand it is (in its module's boards); none when
    /// generated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub board: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BenchWarningView {
    pub message: String,
    pub x: f64,
    pub y: f64,
    pub pieces: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CutLineView {
    /// side_beam, end_beam, joist, leg, top, roadbed or riser.
    pub kind: BenchPartKind,
    pub part: String,
    pub material: String,
    pub length_mm: f64,
    pub width_mm: f64,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimberTotal {
    pub material: String,
    pub metres: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BenchworkView {
    pub settings: BenchworkSettings,
    pub modules: Vec<ModuleView>,
    /// Every board (only when asked for: it can be long).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<BenchPartView>>,
    pub part_count: usize,
    /// Problems to fix: risers too short, unsupported roadbed, turnouts
    /// across module joints.
    pub warnings: Vec<BenchWarningView>,
    pub cut_list: Vec<CutLineView>,
    pub timber: Vec<TimberTotal>,
    /// Plywood needed (bounding boxes), m².
    pub plywood_m2: f64,
}

/// A written 3D model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelExport {
    /// The files written (an OBJ comes with its .mtl).
    pub files: Vec<String>,
    pub format: railcraft_model::export::ModelFormat,
    /// What is in it.
    pub groups: Vec<railcraft_model::ModelGroup>,
    pub objects: usize,
    pub triangles: usize,
    /// Size of the model: x, y (plan) and height, mm.
    pub size_mm: [f64; 3],
}
