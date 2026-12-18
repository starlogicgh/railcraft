use crate::geometry::{Connector, PieceGeometry, Pose};
use glam::DVec2;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PieceId(pub u64);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LayerId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BlockId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ShapeId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AreaId(pub u64);

/// A part of the layout: a station, a shadow station, a junction. Turnouts
/// are grouped by area, and their names start with its code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Area {
    pub id: AreaId,
    pub name: String,
    /// Short code used in turnout names, e.g. "SS1" for Shadow station 1.
    pub code: String,
}

/// An sRGB colour, stored in files as "#rrggbb".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color(pub [u8; 3]);

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self([r, g, b])
    }

    pub fn hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0[0], self.0[1], self.0[2])
    }

    pub fn from_hex(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches('#');
        if s.len() != 6 {
            return None;
        }
        let c = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
        Some(Self([c(0)?, c(2)?, c(4)?]))
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.hex())
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Color::from_hex(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid colour '{s}'")))
    }
}

/// Colours handed out to new blocks and layers in turn.
pub const PALETTE: [Color; 10] = [
    Color::rgb(66, 133, 244),
    Color::rgb(219, 68, 55),
    Color::rgb(244, 180, 0),
    Color::rgb(15, 157, 88),
    Color::rgb(171, 71, 188),
    Color::rgb(0, 172, 193),
    Color::rgb(255, 112, 67),
    Color::rgb(158, 157, 36),
    Color::rgb(92, 107, 192),
    Color::rgb(240, 98, 146),
];

/// What a layer holds and where it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerKind {
    /// Drawn below the track: benchwork, baseboards, walls.
    Below,
    /// Track pieces.
    Track,
    /// Drawn above the track: scenery, buildings, labels.
    Above,
}

impl LayerKind {
    pub fn holds_track(self) -> bool {
        self == LayerKind::Track
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    pub kind: LayerKind,
    pub color: Color,
    pub visible: bool,
    /// Locked layers are drawn but cannot be selected or edited.
    pub locked: bool,
    /// Holds generated benchwork instead of drawings: made and removed with
    /// the benchwork, can't be drawn on or deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated: Option<crate::benchwork::BenchLayer>,
}

/// A named group of track pieces the controller treats as one section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub id: BlockId,
    pub name: String,
    pub color: Color,
    /// The part of the layout it belongs to: a station, the line…
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<AreaId>,
    /// The feedback contact that reports the block occupied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<FeedbackContact>,
}

/// A feedback contact on the command station's bus: s88 module and the
/// contact on it, both counted from 1 (module 2, contact 5 is the 21st
/// contact with 16-contact modules).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
pub struct FeedbackContact {
    pub module: u16,
    pub contact: u16,
}

impl std::fmt::Display for FeedbackContact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "s88 {}/{}", self.module, self.contact)
    }
}

/// How the PC reaches a command station over the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NetTransport {
    /// A TCP connection (port 15731 for Märklin CAN): notices a lost
    /// connection at once.
    #[default]
    Tcp,
    /// UDP datagrams (sent to port 15731, received on 15730).
    Udp,
}

/// The command station the layout runs on, kept with the layout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct StationSettings {
    /// Host name or IP address, optionally with ":port".
    pub host: String,
    #[serde(default)]
    pub transport: NetTransport,
}

impl Default for StationSettings {
    fn default() -> Self {
        Self {
            host: "modellbahn".into(),
            transport: NetTransport::Tcp,
        }
    }
}

/// A track piece placed on the layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacedPiece {
    pub id: PieceId,
    /// Catalog article this piece came from, e.g. "marklin-c/24188".
    pub article: String,
    pub geometry: PieceGeometry,
    pub pose: Pose,
    #[serde(default)]
    pub layer: LayerId,
    #[serde(default)]
    pub block: Option<BlockId>,
    /// Hard-set height of the rail top in mm. `None`: calculated from the
    /// surrounding track (see [`crate::heights`]).
    #[serde(default)]
    pub height: Option<f64>,
    /// What carries the piece: the generated benchwork, or nothing yet
    /// (a bridge or viaduct).
    #[serde(default, skip_serializing_if = "TrackSupport::is_default")]
    pub support: TrackSupport,
    /// How a turnout or slip is switched: decoder address(es) and outputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch: Option<crate::switches::SwitchControl>,
    /// A logical name, for turnouts and slips: "SS1-3".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The part of the layout it belongs to (turnouts and slips).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<AreaId>,
}

/// What carries a piece of track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackSupport {
    /// Roadbed, trackbed and risers from the generated benchwork.
    #[default]
    Benchwork,
    /// No roadbed, trackbed or risers: the track spans a gap, for a
    /// bridge or viaduct.
    None,
}

impl TrackSupport {
    pub fn is_default(&self) -> bool {
        *self == Self::Benchwork
    }
}

impl PlacedPiece {
    /// The connectors of this piece in layout coordinates.
    pub fn world_connectors(&self) -> Vec<Connector> {
        self.geometry
            .connectors()
            .into_iter()
            .map(|c| self.pose.transform(c))
            .collect()
    }

    /// Centre lines of every route through this piece, in layout coordinates.
    pub fn world_paths(&self, max_step: f64) -> Vec<Vec<DVec2>> {
        self.geometry
            .paths()
            .iter()
            .map(|p| {
                p.points(max_step)
                    .into_iter()
                    .map(|q| self.pose.transform_point(q))
                    .collect()
            })
            .collect()
    }

    /// Shortest distance from `point` to any route of this piece.
    pub fn distance_to(&self, point: DVec2) -> f64 {
        self.world_paths(5.0)
            .iter()
            .flat_map(|pts| pts.windows(2).map(|w| distance_to_segment(point, w[0], w[1])))
            .fold(f64::INFINITY, f64::min)
    }

    /// Total length of track in this piece (all routes of a turnout count
    /// once each; for planning purposes the main route is usually enough).
    pub fn main_length(&self) -> f64 {
        self.geometry
            .paths()
            .first()
            .map(|p| p.segments.iter().map(|s| s.length()).sum())
            .unwrap_or(0.0)
    }
}

pub fn distance_to_segment(p: DVec2, a: DVec2, b: DVec2) -> f64 {
    let ab = b - a;
    let t = if ab.length_squared() > 0.0 {
        ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance(a + ab * t)
}

/// Geometry of a drawing on a non-track layer. Coordinates in mm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ShapeKind {
    Rect {
        min: DVec2,
        max: DVec2,
    },
    Polygon {
        points: Vec<DVec2>,
    },
    Polyline {
        points: Vec<DVec2>,
    },
    /// `size` is the text height in mm.
    Text {
        pos: DVec2,
        text: String,
        size: f64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    pub id: ShapeId,
    pub layer: LayerId,
    pub kind: ShapeKind,
    pub stroke: Color,
    pub fill: Option<Color>,
    /// Line width in mm.
    pub stroke_width: f64,
}

impl Shape {
    /// The outline as points (closed shapes do not repeat the first point).
    pub fn outline(&self) -> Vec<DVec2> {
        match &self.kind {
            ShapeKind::Rect { min, max } => {
                vec![*min, DVec2::new(max.x, min.y), *max, DVec2::new(min.x, max.y)]
            }
            ShapeKind::Polygon { points } | ShapeKind::Polyline { points } => points.clone(),
            ShapeKind::Text { pos, text, size } => {
                let w = text.chars().count() as f64 * size * 0.6;
                vec![
                    *pos,
                    *pos + DVec2::new(w, 0.0),
                    *pos + DVec2::new(w, *size),
                    *pos + DVec2::new(0.0, *size),
                ]
            }
        }
    }

    pub fn is_closed(&self) -> bool {
        !matches!(self.kind, ShapeKind::Polyline { .. })
    }

    /// Whether `p` is on the shape: inside a closed shape, or within
    /// `tolerance` of its outline.
    pub fn hit(&self, p: DVec2, tolerance: f64) -> bool {
        let pts = self.outline();
        if pts.is_empty() {
            return false;
        }
        let n = pts.len();
        let edges = if self.is_closed() { n } else { n - 1 };
        let near = (0..edges).any(|i| distance_to_segment(p, pts[i], pts[(i + 1) % n]) <= tolerance);
        near || (self.is_closed() && point_in_polygon(p, &pts))
    }

    pub fn translate(&mut self, d: DVec2) {
        match &mut self.kind {
            ShapeKind::Rect { min, max } => {
                *min += d;
                *max += d;
            }
            ShapeKind::Polygon { points } | ShapeKind::Polyline { points } => {
                points.iter_mut().for_each(|p| *p += d)
            }
            ShapeKind::Text { pos, .. } => *pos += d,
        }
    }
}

pub fn point_in_polygon(p: DVec2, poly: &[DVec2]) -> bool {
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    inside
}

/// Limits for the height checks.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HeightRules {
    /// Steepest allowed grade, percent.
    pub max_grade_percent: f64,
    /// Least vertical distance between tracks that cross, rail top to rail top, mm.
    pub min_clearance: f64,
}

impl Default for HeightRules {
    fn default() -> Self {
        Self {
            max_grade_percent: 3.0,
            min_clearance: 80.0,
        }
    }
}

/// The track plan with its layers, blocks and drawings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub name: String,
    pub pieces: Vec<PlacedPiece>,
    /// Bottom to top within each kind; see [`Layout::draw_order`].
    #[serde(default)]
    pub layers: Vec<Layer>,
    #[serde(default)]
    pub blocks: Vec<Block>,
    /// Parts of the layout turnouts are grouped by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub areas: Vec<Area>,
    #[serde(default)]
    pub shapes: Vec<Shape>,
    #[serde(default)]
    pub height_rules: HeightRules,
    /// How to build the benchwork (generated from the track; not stored).
    #[serde(default)]
    pub benchwork: crate::benchwork::BenchworkSettings,
    /// Benchwork modules drawn by hand.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<crate::benchwork::BenchModule>,
    /// The network command station (Märklin CAN) the layout runs on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station: Option<StationSettings>,
    next_id: u64,
}

impl Layout {
    /// A new layout with a benchwork, a track and a scenery layer.
    pub fn new(name: impl Into<String>) -> Self {
        let mut layout = Self {
            name: name.into(),
            ..Default::default()
        };
        layout.add_layer("Base drawings", LayerKind::Below, Color::rgb(139, 107, 74));
        layout.add_layer("Track", LayerKind::Track, Color::rgb(120, 130, 142));
        layout.add_layer("Scenery", LayerKind::Above, Color::rgb(90, 143, 78));
        layout
    }

    /// Draw a benchwork module; returns its id.
    pub fn add_module(&mut self, name: impl Into<String>, min: DVec2, max: DVec2) -> u64 {
        let id = self.next();
        self.modules.push(crate::benchwork::BenchModule {
            id,
            name: name.into(),
            min: min.min(max),
            max: min.max(max),
            top_height: None,
            style: None,
            legs: None,
            by_hand: false,
            boards: Vec::new(),
        });
        id
    }

    /// Add a board to a module built by hand; returns its id, or `None`
    /// if there is no such module.
    pub fn add_board(&mut self, module: u64, mut board: crate::benchwork::HandBoard) -> Option<u64> {
        self.module(module)?;
        let id = self.next();
        board.id = id;
        self.module_mut(module)?.boards.push(board);
        Some(id)
    }

    pub fn module(&self, id: u64) -> Option<&crate::benchwork::BenchModule> {
        self.modules.iter().find(|m| m.id == id)
    }

    pub fn module_mut(&mut self, id: u64) -> Option<&mut crate::benchwork::BenchModule> {
        self.modules.iter_mut().find(|m| m.id == id)
    }

    fn next(&mut self) -> u64 {
        // Ids start at 1 so that 0 can mean "not set" in older files.
        self.next_id = self.next_id.max(1);
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Repair a layout loaded from an older or hand-edited file: make sure
    /// there is a track layer, every piece and shape is on a fitting layer,
    /// block references exist, and new ids cannot clash.
    pub fn normalize(&mut self) {
        let max_id = self
            .pieces
            .iter()
            .map(|p| p.id.0)
            .chain(self.layers.iter().map(|l| l.id.0))
            .chain(self.blocks.iter().map(|b| b.id.0))
            .chain(self.shapes.iter().map(|s| s.id.0))
            .chain(self.modules.iter().map(|m| m.id))
            .chain(self.modules.iter().flat_map(|m| m.boards.iter().map(|b| b.id)))
            .max()
            .unwrap_or(0);
        self.next_id = self.next_id.max(max_id + 1);
        self.sync_bench_layers();

        if !self.layers.iter().any(|l| l.kind.holds_track()) {
            self.add_layer("Track", LayerKind::Track, Color::rgb(120, 130, 142));
        }
        let track = self.default_track_layer();
        let track_layers: Vec<LayerId> = self
            .layers
            .iter()
            .filter(|l| l.kind.holds_track())
            .map(|l| l.id)
            .collect();
        let blocks: Vec<BlockId> = self.blocks.iter().map(|b| b.id).collect();
        for p in &mut self.pieces {
            if !track_layers.contains(&p.layer) {
                p.layer = track;
            }
            if p.block.is_some_and(|b| !blocks.contains(&b)) {
                p.block = None;
            }
        }
        let drawing_layers: Vec<LayerId> = self
            .layers
            .iter()
            .filter(|l| !l.kind.holds_track())
            .map(|l| l.id)
            .collect();
        if self.shapes.iter().any(|s| !drawing_layers.contains(&s.layer)) {
            let target = match drawing_layers.first() {
                Some(&l) => l,
                None => self.add_layer("Drawing", LayerKind::Above, Color::rgb(90, 143, 78)),
            };
            for s in &mut self.shapes {
                if !drawing_layers.contains(&s.layer) {
                    s.layer = target;
                }
            }
        }
    }

    // --- Pieces ---------------------------------------------------------------

    /// Add a piece on the first track layer.
    pub fn add_piece(&mut self, article: impl Into<String>, geometry: PieceGeometry, pose: Pose) -> PieceId {
        let layer = self.default_track_layer();
        self.add_piece_on(layer, article, geometry, pose)
    }

    pub fn add_piece_on(
        &mut self,
        layer: LayerId,
        article: impl Into<String>,
        geometry: PieceGeometry,
        pose: Pose,
    ) -> PieceId {
        let id = PieceId(self.next());
        self.pieces.push(PlacedPiece {
            id,
            article: article.into(),
            geometry,
            pose,
            layer,
            block: None,
            height: None,
            support: TrackSupport::Benchwork,
            switch: None,
            label: None,
            area: None,
        });
        id
    }

    pub fn piece(&self, id: PieceId) -> Option<&PlacedPiece> {
        self.pieces.iter().find(|p| p.id == id)
    }

    pub fn piece_mut(&mut self, id: PieceId) -> Option<&mut PlacedPiece> {
        self.pieces.iter_mut().find(|p| p.id == id)
    }

    pub fn remove_piece(&mut self, id: PieceId) -> Option<PlacedPiece> {
        let idx = self.pieces.iter().position(|p| p.id == id)?;
        Some(self.pieces.remove(idx))
    }

    /// The piece closest to `point`, if it is within `tolerance` mm.
    /// Only pieces for which `pickable` returns true are considered.
    pub fn hit_test_where(
        &self,
        point: DVec2,
        tolerance: f64,
        pickable: impl Fn(&PlacedPiece) -> bool,
    ) -> Option<PieceId> {
        self.pieces
            .iter()
            .rev()
            .filter(|p| pickable(p))
            .map(|p| (p.id, p.distance_to(point)))
            .filter(|&(_, d)| d <= tolerance)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    /// The piece closest to `point`, if it is within `tolerance` mm.
    pub fn hit_test(&self, point: DVec2, tolerance: f64) -> Option<PieceId> {
        self.hit_test_where(point, tolerance, |_| true)
    }

    // --- Layers ---------------------------------------------------------------

    pub fn add_layer(&mut self, name: impl Into<String>, kind: LayerKind, color: Color) -> LayerId {
        let id = LayerId(self.next());
        self.layers.push(Layer {
            id,
            name: name.into(),
            kind,
            color,
            visible: true,
            locked: false,
            generated: None,
        });
        id
    }

    /// The layer holding one kind of generated benchwork.
    pub fn bench_layer(&self, kind: crate::benchwork::BenchLayer) -> Option<&Layer> {
        self.layers.iter().find(|l| l.generated == Some(kind))
    }

    /// Make the generated benchwork layers match the settings: one per kind
    /// of part (no table top on an open grid), at the bottom of the layers
    /// below the track, in building order. Existing ones keep their place,
    /// visibility and lock; with benchwork off they all go.
    pub fn sync_bench_layers(&mut self) {
        use crate::benchwork::{BenchLayer, BenchStyle};
        let s = self.benchwork;
        let wanted = |k: BenchLayer| s.enabled && (k != BenchLayer::Top || s.style == BenchStyle::Table);
        self.layers.retain(|l| l.generated.is_none_or(wanted));
        for kind in BenchLayer::ALL {
            if !wanted(kind) || self.bench_layer(kind).is_some() {
                continue;
            }
            // After the generated layers that are built before it.
            let at = self
                .layers
                .iter()
                .rposition(|l| l.generated.is_some_and(|g| g < kind))
                .map_or(0, |i| i + 1);
            let id = LayerId(self.next());
            self.layers.insert(
                at,
                Layer {
                    id,
                    name: kind.name().to_owned(),
                    kind: LayerKind::Below,
                    color: kind.color(),
                    visible: true,
                    locked: false,
                    generated: Some(kind),
                },
            );
        }
    }

    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }

    pub fn layer_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }

    /// The first track layer (there is always one after [`Self::normalize`]).
    pub fn default_track_layer(&self) -> LayerId {
        self.layers
            .iter()
            .find(|l| l.kind.holds_track())
            .map(|l| l.id)
            .unwrap_or_default()
    }

    /// Layers in drawing order: everything below the track, then the track
    /// layers, then everything above; within a kind, in list order.
    pub fn draw_order(&self) -> Vec<&Layer> {
        let of = |k: LayerKind| self.layers.iter().filter(move |l| l.kind == k);
        of(LayerKind::Below)
            .chain(of(LayerKind::Track))
            .chain(of(LayerKind::Above))
            .collect()
    }

    /// Whether things on this layer are shown.
    pub fn is_visible(&self, id: LayerId) -> bool {
        self.layer(id).is_some_and(|l| l.visible)
    }

    /// Whether things on this layer can be selected and edited.
    pub fn is_editable(&self, id: LayerId) -> bool {
        self.layer(id).is_some_and(|l| l.visible && !l.locked)
    }

    // --- Blocks ---------------------------------------------------------------

    pub fn add_block(&mut self, name: impl Into<String>, color: Color) -> BlockId {
        let id = BlockId(self.next());
        self.blocks.push(Block {
            id,
            name: name.into(),
            color,
            area: None,
            feedback: None,
        });
        id
    }

    pub fn add_area(&mut self, name: impl Into<String>, code: impl Into<String>) -> AreaId {
        let id = AreaId(self.next());
        self.areas.push(Area {
            id,
            name: name.into(),
            code: code.into(),
        });
        id
    }

    pub fn area(&self, id: AreaId) -> Option<&Area> {
        self.areas.iter().find(|a| a.id == id)
    }

    pub fn area_mut(&mut self, id: AreaId) -> Option<&mut Area> {
        self.areas.iter_mut().find(|a| a.id == id)
    }

    pub fn block(&self, id: BlockId) -> Option<&Block> {
        self.blocks.iter().find(|b| b.id == id)
    }

    pub fn block_mut(&mut self, id: BlockId) -> Option<&mut Block> {
        self.blocks.iter_mut().find(|b| b.id == id)
    }

    pub fn block_pieces(&self, id: BlockId) -> impl Iterator<Item = &PlacedPiece> {
        self.pieces.iter().filter(move |p| p.block == Some(id))
    }

    /// A colour from [`PALETTE`] not yet used by a block, if there is one.
    pub fn next_block_color(&self) -> Color {
        PALETTE
            .iter()
            .copied()
            .find(|c| !self.blocks.iter().any(|b| b.color == *c))
            .unwrap_or(PALETTE[self.blocks.len() % PALETTE.len()])
    }

    // --- Shapes ---------------------------------------------------------------

    pub fn add_shape(
        &mut self,
        layer: LayerId,
        kind: ShapeKind,
        stroke: Color,
        fill: Option<Color>,
        stroke_width: f64,
    ) -> ShapeId {
        let id = ShapeId(self.next());
        self.shapes.push(Shape {
            id,
            layer,
            kind,
            stroke,
            fill,
            stroke_width,
        });
        id
    }

    pub fn shape(&self, id: ShapeId) -> Option<&Shape> {
        self.shapes.iter().find(|s| s.id == id)
    }

    pub fn shape_mut(&mut self, id: ShapeId) -> Option<&mut Shape> {
        self.shapes.iter_mut().find(|s| s.id == id)
    }

    /// The topmost editable shape at `point`.
    pub fn hit_test_shape(&self, point: DVec2, tolerance: f64) -> Option<ShapeId> {
        self.draw_order()
            .into_iter()
            .rev()
            .filter(|l| !l.kind.holds_track() && l.visible && !l.locked)
            .find_map(|l| {
                self.shapes
                    .iter()
                    .rev()
                    .find(|s| s.layer == l.id && s.hit(point, tolerance))
                    .map(|s| s.id)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_test_picks_the_piece_under_the_point() {
        let mut layout = Layout::new("t");
        let a = layout.add_piece("a", PieceGeometry::Straight { length: 100.0 }, Pose::IDENTITY);
        let b = layout.add_piece(
            "b",
            PieceGeometry::Straight { length: 100.0 },
            Pose::new(100.0, 0.0, 0.0),
        );
        assert_eq!(layout.hit_test(DVec2::new(50.0, 3.0), 10.0), Some(a));
        assert_eq!(layout.hit_test(DVec2::new(160.0, -4.0), 10.0), Some(b));
        assert_eq!(layout.hit_test(DVec2::new(50.0, 30.0), 10.0), None);
    }

    #[test]
    fn new_layout_has_layers_in_draw_order() {
        let layout = Layout::new("t");
        let kinds: Vec<LayerKind> = layout.draw_order().iter().map(|l| l.kind).collect();
        assert_eq!(kinds, [LayerKind::Below, LayerKind::Track, LayerKind::Above]);
    }

    #[test]
    fn normalize_repairs_old_layouts() {
        // A version 1 file: no layers, pieces without layer or height.
        let json = r#"{"name":"old","pieces":[
            {"id":0,"article":"x","geometry":{"kind":"straight","length":10.0},
             "pose":{"pos":[0.0,0.0],"heading":0.0}}],"next_id":1}"#;
        let mut layout: Layout = serde_json::from_str(json).unwrap();
        layout.normalize();
        let track = layout.default_track_layer();
        assert_ne!(track, LayerId(0));
        assert_eq!(layout.pieces[0].layer, track);
        // New ids do not clash with the old piece id 0 or the new layer.
        let id = layout.add_piece("y", PieceGeometry::Straight { length: 1.0 }, Pose::IDENTITY);
        assert!(id.0 > track.0);
    }

    #[test]
    fn colour_hex_round_trip() {
        let c = Color::rgb(18, 171, 255);
        assert_eq!(c.hex(), "#12abff");
        assert_eq!(Color::from_hex("#12ABFF"), Some(c));
        assert_eq!(Color::from_hex("12abff"), Some(c));
        assert_eq!(Color::from_hex("#12ab"), None);
    }

    #[test]
    fn shapes_hit_inside_and_on_outline() {
        let mut layout = Layout::new("t");
        let below = layout.layers[0].id;
        let rect = layout.add_shape(
            below,
            ShapeKind::Rect {
                min: DVec2::ZERO,
                max: DVec2::new(100.0, 50.0),
            },
            Color::rgb(0, 0, 0),
            None,
            1.0,
        );
        assert_eq!(layout.hit_test_shape(DVec2::new(50.0, 25.0), 2.0), Some(rect));
        assert_eq!(layout.hit_test_shape(DVec2::new(101.0, 25.0), 2.0), Some(rect));
        assert_eq!(layout.hit_test_shape(DVec2::new(150.0, 25.0), 2.0), None);
    }
}
