//! Serializable views and arguments of the document API.
//!
//! These are what agents see (via MCP) and send, so every field is
//! documented: the doc comments become the JSON schema descriptions.
//! Colours are "#rrggbb" strings.

use railcraft_core::{LayerKind, ShapeKind, glam::DVec2};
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
    pub connectors: Vec<ConnectorView>,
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
    /// Number of pieces (track layers) or shapes (other layers) on it.
    pub items: usize,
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
}

/// Changes to a block; leave out what stays the same.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BlockChanges {
    pub name: Option<String>,
    /// "#rrggbb".
    pub color: Option<String>,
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
