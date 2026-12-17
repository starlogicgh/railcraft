//! Benchwork generated from the track plan.
//!
//! The benchwork is derived, not drawn: it follows the track and its heights
//! whenever they change. It is built from flat boards (a footprint outline
//! with a bottom and top height), which is all that a 2D plan, a 3D view or
//! a CAD export needs.
//!
//! - Modules drawn by hand ([`BenchModule`]) are built where they are, each
//!   with its own name, height, style and legs if set.
//! - Track outside them is split into rectangular *modules* no larger than
//!   a set size, with joints moved off turnouts where possible (unless
//!   `fill_rest` is off: then that track is flagged).
//! - Each module gets a frame (side beams, end beams, joists) and legs.
//! - A *table* gets a plywood top; track above it sits on cut-out roadbed
//!   on risers standing on the table.
//! - An *open grid* has no top: all track sits on cut-out roadbed on risers
//!   standing on the joists ("cookie-cutter"), so ramps are just risers of
//!   different heights.
//!
//! Heights: `top_height` is the height above the floor of the woodwork
//! (roadbed or table) under track at height 0. Track heights add to it; a
//! cork trackbed lies on the woodwork and lifts the track by its thickness.

use crate::geometry::PieceGeometry;
use crate::heights::HeightReport;
use crate::layout::{Layout, PieceId, PlacedPiece};
use geo::algorithm::buffer::{BufferStyle, LineCap};
use geo::{
    Area, BooleanOps, BoundingRect, Buffer, Contains, LineString, MultiPolygon, Point, Polygon, Rect, coord,
};
use glam::DVec2;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BenchStyle {
    /// Plywood top on a frame: best for mostly flat layouts.
    #[default]
    Table,
    /// Frame without a top; all track on cut-out roadbed on risers.
    OpenGrid,
}

/// How to build the benchwork. All sizes in mm.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct BenchworkSettings {
    /// Generate benchwork for this layout.
    pub enabled: bool,
    pub style: BenchStyle,
    /// Floor to the surface under track at height 0.
    pub top_height: f64,
    /// Frame edge beyond the track bed.
    pub margin: f64,
    /// Largest module, long side (keep it transportable).
    pub max_module_length: f64,
    /// Largest module, short side.
    pub max_module_width: f64,
    /// Frame timber: thickness and depth (e.g. 18 × 70).
    pub timber_thickness: f64,
    pub timber_depth: f64,
    /// Largest distance between joists (centre to centre).
    pub joist_spacing: f64,
    /// Leg timber, square.
    pub leg_size: f64,
    /// Largest distance between legs along a module side.
    pub leg_spacing: f64,
    /// Plywood for the top and the roadbed.
    pub sheet_thickness: f64,
    /// Roadbed beyond the track bed, each side (when no width is set).
    pub roadbed_margin: f64,
    /// Width of the roadbed under a single track; `None`: track bed plus
    /// `roadbed_margin` each side.
    pub roadbed_width: Option<f64>,
    /// Open grid: from the top of the frame to the top of the roadbed under
    /// track at height 0 (a riser there is this less the plywood).
    pub grid_drop: f64,
    /// Table: distance between risers under raised track.
    pub riser_spacing: f64,
    /// Shortest riser that can be fixed (shorter ones are flagged).
    pub min_riser: f64,
    /// Cork underlay under the track.
    pub trackbed: TrackbedMode,
    pub trackbed_thickness: f64,
    /// Underlay beyond the track bed, each side (when no width is set).
    pub trackbed_margin: f64,
    /// Width of the underlay under a single track; `None`: track bed plus
    /// `trackbed_margin` each side.
    pub trackbed_width: Option<f64>,
    /// Generate modules for track outside the modules drawn by hand.
    pub fill_rest: bool,
}

/// A module drawn by hand: you decide where it is and where its joints
/// are; the frame, legs, top, roadbed and risers are built on it. Sizes in
/// mm, along the axes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchModule {
    pub id: u64,
    pub name: String,
    pub min: DVec2,
    pub max: DVec2,
    /// Its own height (see `BenchworkSettings::top_height`); `None`: the
    /// layout's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_height: Option<f64>,
    /// Its own style; `None`: the layout's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<BenchStyle>,
    /// Leg centres, from `min`; `None`: spread automatically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legs: Option<Vec<DVec2>>,
    /// Built board by board: `boards` are its frame, legs, top, roadbed and
    /// risers, and none are generated (the trackbed still is).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_hand: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boards: Vec<HandBoard>,
}

/// One board of a module built by hand.
///
/// Timber (beams, joists, legs, risers) is a centre line in plan from `a`
/// to `b` with a width `w` across it. A beam or joist lies along the line
/// and is `d` deep; a leg or riser stands up, its footprint the line by `w`,
/// as high as from `bottom` to `top`. A sheet (top, roadbed) is its
/// `outline`, `d` thick.
///
/// Sizes and heights left `None` follow the module and the settings, so
/// they move when those change: see [`HandBoard::top_default`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HandBoard {
    pub id: u64,
    pub kind: BenchPartKind,
    #[serde(default)]
    pub a: DVec2,
    #[serde(default)]
    pub b: DVec2,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outline: Vec<DVec2>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holes: Vec<Vec<DVec2>>,
    /// Width across the line, in plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,
    /// Depth of a beam or joist, thickness of a sheet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub d: Option<f64>,
    /// Heights above the floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<f64>,
}

impl HandBoard {
    /// A timber board along a line, everything else following the module.
    pub fn timber(kind: BenchPartKind, a: DVec2, b: DVec2) -> Self {
        Self {
            id: 0,
            kind,
            a,
            b,
            outline: Vec::new(),
            holes: Vec::new(),
            w: None,
            d: None,
            top: None,
            bottom: None,
        }
    }

    /// A sheet (top or roadbed) with this outline.
    pub fn sheet(kind: BenchPartKind, outline: Vec<DVec2>) -> Self {
        Self {
            outline,
            ..Self::timber(kind, DVec2::ZERO, DVec2::ZERO)
        }
    }

    pub fn is_upright(&self) -> bool {
        matches!(self.kind, BenchPartKind::Leg | BenchPartKind::Riser)
    }

    /// Width across its line: set, or from the settings.
    pub fn width(&self, s: &BenchworkSettings) -> f64 {
        self.w.unwrap_or(match self.kind {
            BenchPartKind::Leg => s.leg_size,
            _ => s.timber_thickness,
        })
    }

    /// Depth (beam, joist) or thickness (sheet): set, or from the settings.
    pub fn depth(&self, s: &BenchworkSettings) -> f64 {
        self.d.unwrap_or(if self.kind.is_sheet() {
            s.sheet_thickness
        } else {
            s.timber_depth
        })
    }

    /// Its footprint in plan.
    pub fn footprint(&self, s: &BenchworkSettings) -> Vec<DVec2> {
        if self.kind.is_sheet() {
            return self.outline.clone();
        }
        let dir = (self.b - self.a).try_normalize().unwrap_or(DVec2::X);
        let h = dir.perp() * (self.width(s) / 2.0);
        vec![self.a - h, self.b - h, self.b + h, self.a + h]
    }
}

impl BenchModule {
    /// Its corners in order, whichever way it was drawn.
    pub fn rect(&self) -> (DVec2, DVec2) {
        (self.min.min(self.max), self.min.max(self.max))
    }
}

impl BenchworkSettings {
    /// Half the roadbed width under track with this half bed width.
    pub fn roadbed_half(&self, half_bed: f64) -> f64 {
        self.roadbed_width
            .map_or(half_bed + self.roadbed_margin, |w| w / 2.0)
    }

    /// Half the trackbed width under track with this half bed width.
    pub fn trackbed_half(&self, half_bed: f64) -> f64 {
        self.trackbed_width
            .map_or(half_bed + self.trackbed_margin, |w| w / 2.0)
    }
}

impl Default for BenchworkSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            style: BenchStyle::Table,
            top_height: 1000.0,
            margin: 100.0,
            max_module_length: 1200.0,
            max_module_width: 600.0,
            timber_thickness: 18.0,
            timber_depth: 70.0,
            joist_spacing: 400.0,
            leg_size: 44.0,
            leg_spacing: 1200.0,
            sheet_thickness: 12.0,
            roadbed_margin: 15.0,
            roadbed_width: None,
            grid_drop: 100.0,
            riser_spacing: 300.0,
            min_riser: 20.0,
            trackbed: TrackbedMode::Auto,
            trackbed_thickness: 3.0,
            trackbed_margin: 5.0,
            trackbed_width: None,
            fill_rest: true,
        }
    }
}

/// Whether track gets a cork (or foam) underlay strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackbedMode {
    /// Under track without its own moulded ballast bed (not under Märklin C).
    #[default]
    Auto,
    /// Under all track.
    On,
    /// None.
    Off,
}

/// The layers the generated benchwork is drawn on, bottom to top.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum BenchLayer {
    /// Beams, joists and legs.
    Frame,
    /// The plywood top of a table.
    Top,
    Risers,
    Roadbed,
    /// Cork underlay directly under the track.
    Trackbed,
}

impl BenchLayer {
    pub const ALL: [BenchLayer; 5] = [
        Self::Frame,
        Self::Top,
        Self::Risers,
        Self::Roadbed,
        Self::Trackbed,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Frame => "Frame",
            Self::Top => "Table top",
            Self::Risers => "Risers",
            Self::Roadbed => "Roadbed",
            Self::Trackbed => "Trackbed",
        }
    }

    pub fn color(self) -> crate::layout::Color {
        use crate::layout::Color;
        match self {
            Self::Frame => Color::rgb(150, 112, 72),
            Self::Top => Color::rgb(92, 76, 58),
            Self::Risers => Color::rgb(224, 138, 48),
            Self::Roadbed => Color::rgb(216, 176, 112),
            Self::Trackbed => Color::rgb(176, 120, 86),
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum BenchPartKind {
    Top,
    SideBeam,
    EndBeam,
    Joist,
    Leg,
    Roadbed,
    Riser,
    Trackbed,
}

impl BenchPartKind {
    /// The layer it is drawn on.
    pub fn layer(self) -> BenchLayer {
        match self {
            Self::SideBeam | Self::EndBeam | Self::Joist | Self::Leg => BenchLayer::Frame,
            Self::Top => BenchLayer::Top,
            Self::Riser => BenchLayer::Risers,
            Self::Roadbed => BenchLayer::Roadbed,
            Self::Trackbed => BenchLayer::Trackbed,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::SideBeam => "Side beam",
            Self::EndBeam => "End beam",
            Self::Joist => "Joist",
            Self::Leg => "Leg",
            Self::Roadbed => "Roadbed",
            Self::Riser => "Riser",
            Self::Trackbed => "Trackbed",
        }
    }

    /// Cut from plywood sheet rather than timber (cork is neither).
    pub fn is_sheet(self) -> bool {
        matches!(self, Self::Top | Self::Roadbed)
    }
}

/// One board of the benchwork: a footprint extruded between two heights.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchPart {
    pub kind: BenchPartKind,
    /// Index into [`Benchwork::modules`].
    pub module: usize,
    /// Footprint in plan, counter-clockwise, not closed.
    pub outline: Vec<DVec2>,
    /// Cut-outs (a roadbed loop has the inside of the loop as a hole).
    pub holes: Vec<Vec<DVec2>>,
    /// Heights above the floor. A sloping roadbed spans the range.
    pub z_bottom: f64,
    pub z_top: f64,
    /// As cut: length × width × thickness. For a riser the length is its
    /// height and the width runs along the joist.
    pub length: f64,
    pub width: f64,
    pub thickness: f64,
    /// Track pieces it carries (roadbed and risers).
    pub pieces: Vec<PieceId>,
    /// Height of the top surface at each outline (and hole) point, for
    /// boards that follow the track up a ramp. Empty: flat at `z_top`.
    pub outline_top: Vec<f64>,
    pub holes_top: Vec<Vec<f64>>,
    /// The board drawn by hand it is ([`HandBoard::id`]); `None`: generated.
    pub board: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub name: String,
    pub min: DVec2,
    pub max: DVec2,
    /// The hand-drawn module it is (`BenchModule::id`); `None`: generated.
    pub drawn: Option<u64>,
    pub style: BenchStyle,
    /// Floor to the surface under track at height 0, for this module.
    pub top_height: f64,
    /// Leg centres placed by hand; `None`: spread automatically.
    pub legs: Option<Vec<DVec2>>,
    /// Built board by board (see [`BenchModule::by_hand`]).
    pub by_hand: bool,
}

impl Module {
    fn contains(&self, p: DVec2) -> bool {
        p.cmpge(self.min).all() && p.cmple(self.max).all()
    }

    /// Top of the frame.
    pub fn frame_top(&self, s: &BenchworkSettings) -> f64 {
        match self.style {
            BenchStyle::Table => self.top_height - s.sheet_thickness,
            BenchStyle::OpenGrid => self.top_height - s.grid_drop,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BenchWarning {
    pub message: String,
    pub at: DVec2,
    pub pieces: Vec<PieceId>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Benchwork {
    pub modules: Vec<Module>,
    pub parts: Vec<BenchPart>,
    pub warnings: Vec<BenchWarning>,
}

/// One line of the cut list: identical parts counted together.
#[derive(Debug, Clone, PartialEq)]
pub struct CutLine {
    pub kind: BenchPartKind,
    /// "18 × 70 timber", "12 mm plywood".
    pub material: String,
    pub length: f64,
    pub width: f64,
    pub count: usize,
}

impl Benchwork {
    /// Identical parts counted together, timber first, longest first.
    pub fn cut_list(&self, settings: &BenchworkSettings) -> Vec<CutLine> {
        let mut lines: BTreeMap<(bool, String, BenchPartKind, i64, i64), usize> = BTreeMap::new();
        let mut cork: BTreeMap<i64, f64> = BTreeMap::new();
        for p in &self.parts {
            if p.kind == BenchPartKind::Trackbed {
                *cork.entry(p.width.round() as i64).or_default() += p.length;
                continue;
            }
            let material = material(p, settings);
            let key = (
                p.kind.is_sheet(),
                material,
                p.kind,
                -(p.length.round() as i64),
                -(p.width.round() as i64),
            );
            *lines.entry(key).or_default() += 1;
        }
        let mut out: Vec<CutLine> = lines
            .into_iter()
            .map(|((_, material, kind, l, w), count)| CutLine {
                kind,
                material,
                length: -l as f64,
                width: -w as f64,
                count,
            })
            .collect();
        // Cork comes in strips: one line per strip width, the total length.
        out.extend(cork.into_iter().rev().map(|(w, length)| CutLine {
            kind: BenchPartKind::Trackbed,
            material: format!("{} mm cork", fmt_mm(settings.trackbed_thickness)),
            length: length.round(),
            width: w as f64,
            count: 1,
        }));
        out
    }

    /// Running length of timber per material, mm.
    pub fn timber_totals(&self, settings: &BenchworkSettings) -> Vec<(String, f64)> {
        let mut totals: BTreeMap<String, f64> = BTreeMap::new();
        for p in self
            .parts
            .iter()
            .filter(|p| !p.kind.is_sheet() && p.kind != BenchPartKind::Trackbed)
        {
            // A riser is cut from a board as wide as the timber is deep.
            let run = if p.kind == BenchPartKind::Riser {
                p.width
            } else {
                p.length
            };
            *totals.entry(material(p, settings)).or_default() += run;
        }
        totals.into_iter().collect()
    }

    /// Plywood area, m² (bounding boxes, so a little on the generous side).
    pub fn sheet_area(&self) -> f64 {
        self.parts
            .iter()
            .filter(|p| p.kind.is_sheet())
            .map(|p| p.length * p.width / 1e6)
            .sum()
    }
}

/// What a board is cut from, from its own sizes (a board built by hand can
/// have its own section).
fn material(p: &BenchPart, s: &BenchworkSettings) -> String {
    match p.kind {
        BenchPartKind::Top | BenchPartKind::Roadbed => format!("{} mm plywood", fmt_mm(p.thickness)),
        BenchPartKind::Leg => format!("{} × {} timber", fmt_mm(p.thickness), fmt_mm(p.width)),
        BenchPartKind::Trackbed => format!("{} mm cork", fmt_mm(p.thickness)),
        // A riser is cut from a board as wide as the timber is deep.
        BenchPartKind::Riser => format!("{} × {} timber", fmt_mm(p.thickness), fmt_mm(s.timber_depth)),
        _ => format!("{} × {} timber", fmt_mm(p.thickness), fmt_mm(p.width)),
    }
}

fn fmt_mm(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 {
        format!("{}", v.round())
    } else {
        format!("{v:.1}")
    }
}

/// A sampled route through a piece, with the track height at each point.
struct Line {
    piece: PieceId,
    switchwork: bool,
    half_bed: f64,
    /// Gets a cork underlay.
    underlay: bool,
    /// Carried by the benchwork (not a bridge or viaduct).
    supported: bool,
    points: Vec<(DVec2, f64)>,
}

impl Line {
    fn length(&self) -> f64 {
        self.points.windows(2).map(|w| w[0].0.distance(w[1].0)).sum()
    }
}

/// Level track: under 0.5 mm rise and flatter than 0.1 %. A short piece on
/// a grade rises less than 0.5 mm but belongs with the graded track.
fn is_level(lo: f64, hi: f64, length: f64) -> bool {
    hi - lo < 0.5 && hi - lo <= length.max(1.0) * 0.001
}

/// What the generator needs to know about a piece's track system.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackInfo {
    /// Width of the track bed (sleepers or moulded ballast), mm.
    pub bed_width: f64,
    /// Has its own moulded ballast bed (needs no underlay).
    pub ballasted: bool,
}

fn sample_lines(
    layout: &Layout,
    report: &HeightReport,
    info: &dyn Fn(&PlacedPiece) -> TrackInfo,
    mode: TrackbedMode,
) -> Vec<Line> {
    let mut lines = Vec::new();
    for piece in &layout.pieces {
        let local = piece.geometry.connectors();
        let heights = report.connector_heights.get(&piece.id);
        let height_of = |pos: DVec2| {
            let i = local.iter().position(|c| c.pos.distance(pos) < 1e-6)?;
            heights.and_then(|h| h.get(i)).copied()
        };
        let track = info(piece);
        let underlay = match mode {
            TrackbedMode::On => true,
            TrackbedMode::Off => false,
            TrackbedMode::Auto => !track.ballasted,
        };
        let switchwork = matches!(
            piece.geometry,
            PieceGeometry::Turnout { .. } | PieceGeometry::Crossing { .. }
        );
        for path in piece.geometry.paths() {
            let h0 = height_of(path.start.pos).unwrap_or(0.0);
            let h1 = height_of(path.end().pos).unwrap_or(h0);
            let pts: Vec<DVec2> = path
                .points(10.0)
                .iter()
                .map(|&p| piece.pose.transform_point(p))
                .collect();
            let total: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
            let mut run = 0.0;
            let mut points = Vec::with_capacity(pts.len());
            for (i, &p) in pts.iter().enumerate() {
                if i > 0 {
                    run += p.distance(pts[i - 1]);
                }
                let t = if total > 0.0 { run / total } else { 0.0 };
                points.push((p, h0 + (h1 - h0) * t));
            }
            lines.push(Line {
                piece: piece.id,
                switchwork,
                half_bed: track.bed_width / 2.0,
                underlay,
                supported: piece.support == crate::layout::TrackSupport::Benchwork,
                points,
            });
        }
    }
    lines
}

fn to_ls(points: &[(DVec2, f64)]) -> LineString<f64> {
    LineString::from(points.iter().map(|(p, _)| (p.x, p.y)).collect::<Vec<_>>())
}

/// The area along a route, `half` each side of the centre line.
/// The ends reach 0.5 mm further so that strips of joined pieces overlap:
/// strips that only touch leave a zero-width slit when merged.
fn strip(line: &Line, half: f64) -> MultiPolygon<f64> {
    const OVERLAP: f64 = 0.5;
    let mut points = line.points.clone();
    let n = points.len();
    if n >= 2 {
        let start = (points[0].0 - points[1].0).normalize_or_zero();
        let end = (points[n - 1].0 - points[n - 2].0).normalize_or_zero();
        points[0].0 += start * OVERLAP;
        points[n - 1].0 += end * OVERLAP;
    }
    to_ls(&points).buffer_with_style(BufferStyle::new(half).line_cap(LineCap::Butt))
}

fn union_all(polys: impl IntoIterator<Item = MultiPolygon<f64>>) -> MultiPolygon<f64> {
    let polys: Vec<MultiPolygon<f64>> = polys.into_iter().collect();
    geo::unary_union(polys.iter())
}

fn rect_poly(min: DVec2, max: DVec2) -> Polygon<f64> {
    Rect::new(coord! {x: min.x, y: min.y}, coord! {x: max.x, y: max.y}).to_polygon()
}

/// A polygon ring as points, without the closing point, repeated points or
/// hairpins (an edge going out and straight back, left by merging).
fn ring(ls: &LineString<f64>) -> Vec<DVec2> {
    let mut pts: Vec<DVec2> = ls.coords().map(|c| DVec2::new(c.x, c.y)).collect();
    if pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    }
    clean_ring(&mut pts);
    pts
}

fn clean_ring(pts: &mut Vec<DVec2>) {
    let mut i = 0;
    let mut stable = 0;
    while pts.len() > 3 && stable < pts.len() {
        let n = pts.len();
        let (a, p, c) = (pts[(i + n - 1) % n], pts[i % n], pts[(i + 1) % n]);
        let (d1, d2) = (p - a, c - p);
        let repeated = d1.length() < 1e-6;
        let hairpin = d1.length() > 0.0 && d2.length() > 0.0 && d1.normalize().dot(d2.normalize()) < -0.999;
        if repeated || hairpin {
            pts.remove(i % n);
            stable = 0;
            i = i.saturating_sub(1);
        } else {
            stable += 1;
            i = (i + 1) % pts.len();
        }
    }
}

/// Build the benchwork for a layout. `info` tells about a piece's track
/// system: its bed width and whether it has its own ballast bed.
pub fn generate(
    layout: &Layout,
    report: &HeightReport,
    s: &BenchworkSettings,
    info: &dyn Fn(&PlacedPiece) -> TrackInfo,
) -> Benchwork {
    let lines = sample_lines(layout, report, info, s.trackbed);
    let mut out = Benchwork::default();
    // The modules drawn by hand first.
    for d in &layout.modules {
        let (min, max) = d.rect();
        out.modules.push(Module {
            name: d.name.clone(),
            min,
            max,
            drawn: Some(d.id),
            style: d.style.unwrap_or(s.style),
            top_height: d.top_height.unwrap_or(s.top_height),
            legs: d.legs.as_ref().map(|l| l.iter().map(|p| min + *p).collect()),
            by_hand: d.by_hand,
        });
    }
    if lines.is_empty() && out.modules.is_empty() {
        return out;
    }
    // Then modules for the track outside them.
    let footprint = union_all(lines.iter().map(|l| strip(l, l.half_bed + s.margin)));
    if (s.fill_rest || out.modules.is_empty()) && !lines.is_empty() {
        let drawn: Vec<(DVec2, DVec2)> = out.modules.iter().map(|m| (m.min, m.max)).collect();
        let rest = if drawn.is_empty() {
            footprint.clone()
        } else {
            footprint.difference(&union_all(
                drawn
                    .iter()
                    .map(|&(a, b)| MultiPolygon::new(vec![rect_poly(a, b)])),
            ))
        };
        let mut n = 0;
        for (min, max) in grid_modules(&rest, &lines, s) {
            let Some((min, max)) = avoid(min, max, &drawn) else {
                continue;
            };
            if rest.intersection(&rect_poly(min, max)).unsigned_area() < 100.0 {
                continue;
            }
            let name = loop {
                n += 1;
                let name = format!("M{n}");
                if !out.modules.iter().any(|m| m.name == name) {
                    break name;
                }
            };
            out.modules.push(Module {
                name,
                min,
                max,
                drawn: None,
                style: s.style,
                top_height: s.top_height,
                legs: None,
                by_hand: false,
            });
        }
    }
    let module_at = |p: DVec2| out.modules.iter().position(|m| m.contains(p));

    let z0 = s.top_height;
    let t = s.sheet_thickness;
    let mut legs: Vec<DVec2> = Vec::new();
    // Frame members risers can stand on (open grid), as centre lines.
    let mut supports: Vec<(DVec2, DVec2)> = Vec::new();
    let mut parts = Vec::new();
    for (m, module) in out.modules.iter().enumerate() {
        if module.by_hand {
            let boards = module
                .drawn
                .and_then(|id| layout.module(id))
                .map_or(&[][..], |d| &d.boards[..]);
            let own = hand_parts(m, module, boards, &lines, s, &mut out.warnings);
            // Its legs count for the neighbours' (no doubled legs at a joint).
            legs.extend(
                own.iter()
                    .filter(|p| p.kind == BenchPartKind::Leg)
                    .map(|p| p.outline.iter().copied().sum::<DVec2>() / p.outline.len() as f64),
            );
            parts.extend(own);
            continue;
        }
        let mut own = Vec::new();
        frame(&mut parts, &mut legs, &mut own, m, module, s);
        if module.style == BenchStyle::OpenGrid {
            supports.extend(own);
        }
        if module.style == BenchStyle::Table {
            let size = module.max - module.min;
            let top = module.top_height;
            parts.push(BenchPart {
                kind: BenchPartKind::Top,
                module: m,
                outline: rect_outline(module.min, module.max),
                holes: Vec::new(),
                z_bottom: top - t,
                z_top: top,
                length: size.x.max(size.y),
                width: size.x.min(size.y),
                thickness: t,
                pieces: Vec::new(),
                outline_top: Vec::new(),
                holes_top: Vec::new(),
                board: None,
            });
        }
    }
    out.parts = parts;

    // Roadbed: on a table only for track off the table top, on a grid for
    // all of it.
    let off_table = |l: &Line, top: f64| l.points.iter().any(|&(_, h)| (z0 + h - top).abs() > 0.5);
    for (m, module) in out.modules.iter().enumerate() {
        if module.by_hand {
            continue;
        }
        let carried: Vec<&Line> = lines
            .iter()
            .filter(|l| {
                l.supported && (module.style == BenchStyle::OpenGrid || off_table(l, module.top_height))
            })
            .collect();
        // Level track at one height makes one board; graded track another.
        let mut piece_lines: BTreeMap<PieceId, Vec<&Line>> = BTreeMap::new();
        for l in &carried {
            piece_lines.entry(l.piece).or_default().push(l);
        }
        let mut groups: BTreeMap<Option<i64>, Vec<&Line>> = BTreeMap::new();
        for ls in piece_lines.values() {
            let (mut lo, mut hi) = (f64::MAX, f64::MIN);
            for &(_, h) in ls.iter().flat_map(|l| &l.points) {
                lo = lo.min(h);
                hi = hi.max(h);
            }
            let length: f64 = ls.iter().map(|l| l.length()).sum();
            let key = is_level(lo, hi, length).then(|| lo.round() as i64);
            groups.entry(key).or_default().extend(ls.iter().copied());
        }
        for group in groups.values() {
            let area = union_all(group.iter().map(|l| strip(l, s.roadbed_half(l.half_bed))));
            let clipped = area.intersection(&rect_poly(module.min, module.max));
            for poly in clipped {
                if poly.unsigned_area() < 100.0 {
                    continue;
                }
                let (mut lo, mut hi) = (f64::MAX, f64::MIN);
                let mut pieces = Vec::new();
                for l in group {
                    for &(p, h) in &l.points {
                        if poly.contains(&Point::new(p.x, p.y)) {
                            lo = lo.min(h);
                            hi = hi.max(h);
                            if !pieces.contains(&l.piece) {
                                pieces.push(l.piece);
                            }
                        }
                    }
                }
                if pieces.is_empty() {
                    continue;
                }
                let r = poly.bounding_rect().expect("non-empty polygon");
                let (w, h) = (r.width(), r.height());
                out.parts.push(BenchPart {
                    kind: BenchPartKind::Roadbed,
                    module: m,
                    outline: ring(poly.exterior()),
                    holes: poly.interiors().iter().map(ring).collect(),
                    z_bottom: z0 + lo - t,
                    z_top: z0 + hi,
                    length: w.max(h),
                    width: w.min(h),
                    thickness: t,
                    pieces,
                    outline_top: Vec::new(),
                    holes_top: Vec::new(),
                    board: None,
                });
            }
        }
    }

    // Trackbed: cork strips under the track, level ones per height.
    let mut cork_groups: BTreeMap<Option<i64>, Vec<&Line>> = BTreeMap::new();
    for l in lines.iter().filter(|l| l.underlay && l.supported) {
        let (lo, hi) = l
            .points
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), &(_, h)| (a.min(h), b.max(h)));
        cork_groups
            .entry(is_level(lo, hi, l.length()).then(|| lo.round() as i64))
            .or_default()
            .push(l);
    }
    let tb = s.trackbed_thickness;
    for group in cork_groups.values() {
        let area = union_all(group.iter().map(|l| strip(l, s.trackbed_half(l.half_bed))));
        for (m, module) in out.modules.iter().enumerate() {
            for poly in area.intersection(&rect_poly(module.min, module.max)) {
                if poly.unsigned_area() < 100.0 {
                    continue;
                }
                let (mut lo, mut hi, mut length, mut width) = (f64::MAX, f64::MIN, 0.0, 0.0_f64);
                let mut pieces = Vec::new();
                for l in group {
                    for w in l.points.windows(2) {
                        let mid = w[0].0.lerp(w[1].0, 0.5);
                        if poly.contains(&Point::new(mid.x, mid.y)) {
                            length += w[0].0.distance(w[1].0);
                            lo = lo.min(w[0].1.min(w[1].1));
                            hi = hi.max(w[0].1.max(w[1].1));
                            width = width.max(2.0 * s.trackbed_half(l.half_bed));
                            if !pieces.contains(&l.piece) {
                                pieces.push(l.piece);
                            }
                        }
                    }
                }
                if pieces.is_empty() {
                    continue;
                }
                out.parts.push(BenchPart {
                    kind: BenchPartKind::Trackbed,
                    module: m,
                    outline: ring(poly.exterior()),
                    holes: poly.interiors().iter().map(ring).collect(),
                    z_bottom: z0 + lo,
                    z_top: z0 + hi + tb,
                    length,
                    width,
                    thickness: tb,
                    pieces,
                    outline_top: Vec::new(),
                    holes_top: Vec::new(),
                    board: None,
                });
            }
        }
    }

    // Roadbed and trackbed follow the track's height point by point.
    let carried_by =
        |p: &BenchPart| -> Vec<&Line> { lines.iter().filter(|l| p.pieces.contains(&l.piece)).collect() };
    let mut sloped = Vec::new();
    for (i, p) in out.parts.iter().enumerate() {
        let lift = match p.kind {
            BenchPartKind::Roadbed => 0.0,
            BenchPartKind::Trackbed => tb,
            _ => continue,
        };
        if !p.outline_top.is_empty() {
            continue; // its height was set by hand
        }
        if p.z_top - lift - (p.z_bottom + p.thickness) < 0.5 && p.kind == BenchPartKind::Roadbed {
            continue; // level
        }
        let near = carried_by(p);
        let top = |v: &DVec2| z0 + height_near(&near, *v) + lift;
        sloped.push((
            i,
            p.outline.iter().map(top).collect::<Vec<_>>(),
            p.holes
                .iter()
                .map(|h| h.iter().map(top).collect())
                .collect::<Vec<Vec<f64>>>(),
        ));
    }
    for (i, outline, holes) in sloped {
        out.parts[i].outline_top = outline;
        out.parts[i].holes_top = holes;
    }

    // Risers: on a grid where the track crosses the frame, on a table
    // along track off the table top.
    let supported: Vec<&Line> = lines.iter().filter(|l| l.supported).collect();
    let on_table_off_top: Vec<&Line> = supported
        .iter()
        .copied()
        .filter(|l| {
            l.points.iter().any(|&(p, h)| {
                module_at(p).is_some_and(|m| {
                    let m = &out.modules[m];
                    m.style == BenchStyle::Table && (z0 + h - m.top_height).abs() > 0.5
                })
            })
        })
        .collect();
    let risers: Vec<Riser> = grid_risers(&supported, &supports, s)
        .into_iter()
        .filter(|r| {
            module_at(r.at)
                .is_some_and(|m| out.modules[m].style == BenchStyle::OpenGrid && !out.modules[m].by_hand)
        })
        .chain(table_risers(&on_table_off_top, s).into_iter().filter(|r| {
            module_at(r.at)
                .is_some_and(|m| out.modules[m].style == BenchStyle::Table && !out.modules[m].by_hand)
        }))
        .collect();
    let mut riser_parts = Vec::new();
    for r in &risers {
        let m = module_at(r.at).expect("filtered");
        let module = &out.modules[m];
        let grid = module.style == BenchStyle::OpenGrid;
        let base = if grid {
            module.frame_top(s)
        } else {
            module.top_height
        };
        let top = z0 + r.height - t;
        let height = top - base;
        if height < s.min_riser {
            let above_table = z0 + r.height - module.top_height;
            let message = if grid {
                format!(
                    "a riser here would be only {height:.0} mm: lower the grid (grid drop) or raise the track"
                )
            } else {
                format!(
                    "the track here is {:.0} mm below the table top of {}: use an open grid or lower the module",
                    -above_table, module.name
                )
            };
            if grid || above_table < -0.5 {
                out.warnings.push(BenchWarning {
                    message,
                    at: r.at,
                    pieces: r.pieces.clone(),
                });
            }
            continue;
        }
        riser_parts.push(BenchPart {
            kind: BenchPartKind::Riser,
            module: m,
            outline: r.outline.clone(),
            holes: Vec::new(),
            z_bottom: base,
            z_top: top,
            length: height,
            width: r.width,
            thickness: s.timber_thickness,
            pieces: r.pieces.clone(),
            outline_top: Vec::new(),
            holes_top: Vec::new(),
            board: None,
        });
    }
    out.parts.extend(riser_parts);

    // Roadbed with nothing under it (risers generated or built by hand).
    let riser_points: Vec<DVec2> = out
        .parts
        .iter()
        .filter(|p| p.kind == BenchPartKind::Riser)
        .map(|p| p.outline.iter().copied().sum::<DVec2>() / p.outline.len() as f64)
        .collect();
    for p in out.parts.iter().filter(|p| p.kind == BenchPartKind::Roadbed) {
        let poly = Polygon::new(
            LineString::from(p.outline.iter().map(|v| (v.x, v.y)).collect::<Vec<_>>()),
            Vec::new(),
        );
        let held = riser_points
            .iter()
            .filter(|v| poly.contains(&Point::new(v.x, v.y)))
            .count();
        let module = &out.modules[p.module];
        let on_table = module.style == BenchStyle::Table && p.z_bottom - module.top_height < s.min_riser;
        let name = &module.name;
        let problem = match held {
            0 => Some(format!(
                "a roadbed board in {name} has no riser under it: add a joist or move the track"
            )),
            1 if p.length > 250.0 => Some(format!(
                "a {:.0} mm roadbed board in {name} rests on one riser: add a joist under it",
                p.length
            )),
            _ => None,
        };
        if let Some(message) = problem.filter(|_| !on_table) {
            let c = p.outline.iter().copied().sum::<DVec2>() / p.outline.len() as f64;
            out.warnings.push(BenchWarning {
                message,
                at: c,
                pieces: p.pieces.clone(),
            });
        }
    }

    // Turnouts cut by a module joint.
    let mut flagged: Vec<PieceId> = Vec::new();
    for l in lines.iter().filter(|l| l.switchwork) {
        let mut seen: Vec<usize> = Vec::new();
        for &(p, _) in &l.points {
            if let Some(m) = out
                .modules
                .iter()
                .position(|m| p.cmpgt(m.min).all() && p.cmplt(m.max).all())
                && !seen.contains(&m)
            {
                seen.push(m);
            }
        }
        if seen.len() > 1 && !flagged.contains(&l.piece) {
            flagged.push(l.piece);
            out.warnings.push(BenchWarning {
                message: format!(
                    "piece {} (turnout or crossing) lies across a module joint",
                    l.piece.0
                ),
                at: l.points[l.points.len() / 2].0,
                pieces: vec![l.piece],
            });
        }
    }

    // Modules drawn on top of each other.
    let drawn: Vec<&Module> = out.modules.iter().filter(|m| m.drawn.is_some()).collect();
    for (i, a) in drawn.iter().enumerate() {
        for b in &drawn[i + 1..] {
            let (lo, hi) = (a.min.max(b.min), a.max.min(b.max));
            if hi.x - lo.x > 1.0 && hi.y - lo.y > 1.0 {
                out.warnings.push(BenchWarning {
                    message: format!("modules {} and {} overlap", a.name, b.name),
                    at: (lo + hi) / 2.0,
                    pieces: Vec::new(),
                });
            }
        }
    }
    // Legs placed by hand outside their module.
    for m in &out.modules {
        for &leg in m.legs.iter().flatten() {
            if !m.contains(leg) {
                out.warnings.push(BenchWarning {
                    message: format!("a leg of {} is outside the module", m.name),
                    at: leg,
                    pieces: Vec::new(),
                });
            }
        }
    }
    // Track in a module built by hand with no top or roadbed under it.
    let mut bare: Vec<PieceId> = Vec::new();
    for l in lines.iter().filter(|l| l.supported) {
        let uncarried = l.points.iter().find(|&&(p, h)| {
            let Some(m) = module_at(p) else {
                return false;
            };
            out.modules[m].by_hand
                && !out.parts.iter().any(|q| {
                    q.module == m
                        && match q.kind {
                            BenchPartKind::Top => {
                                (z0 + h - q.z_top).abs() <= 0.5 && inside(&q.outline, &q.holes, p)
                            }
                            BenchPartKind::Roadbed => inside(&q.outline, &q.holes, p),
                            _ => false,
                        }
                })
        });
        if let Some(&(p, _)) = uncarried
            && !bare.contains(&l.piece)
        {
            bare.push(l.piece);
            let name = &out.modules[module_at(p).expect("found")].name;
            out.warnings.push(BenchWarning {
                message: format!(
                    "piece {} in {name} has nothing under it: draw a top or roadbed there",
                    l.piece.0
                ),
                at: p,
                pieces: vec![l.piece],
            });
        }
    }
    // Track with no module under it (when the rest isn't filled in).
    let mut off: Vec<PieceId> = Vec::new();
    for l in lines.iter().filter(|l| l.supported) {
        if let Some(&(p, _)) = l.points.iter().find(|(p, _)| module_at(*p).is_none())
            && !off.contains(&l.piece)
        {
            off.push(l.piece);
            out.warnings.push(BenchWarning {
                message: format!(
                    "piece {} is off the benchwork: draw a module under it, or fill the rest automatically",
                    l.piece.0
                ),
                at: p,
                pieces: vec![l.piece],
            });
        }
    }
    out
}

/// The boards of a module built by hand as parts, sizes and heights left
/// open filled in from the module and the settings.
fn hand_parts(
    m: usize,
    module: &Module,
    boards: &[HandBoard],
    lines: &[Line],
    s: &BenchworkSettings,
    warnings: &mut Vec<BenchWarning>,
) -> Vec<BenchPart> {
    let z0 = s.top_height;
    let frame_top = module.frame_top(s);
    let mut parts = Vec::new();
    let mut warn = |message: String, at: DVec2| {
        warnings.push(BenchWarning {
            message,
            at,
            pieces: Vec::new(),
        })
    };
    for board in boards {
        let outline = board.footprint(s);
        if board.kind == BenchPartKind::Trackbed || outline.len() < 3 {
            continue;
        }
        let centre = outline.iter().copied().sum::<DVec2>() / outline.len() as f64;
        let kind = board.kind.name().to_lowercase();
        if outline
            .iter()
            .any(|p| p.cmplt(module.min - 1.0).any() || p.cmpgt(module.max + 1.0).any())
        {
            warn(
                format!("a {kind} of {} is outside the module", module.name),
                centre,
            );
        }
        let (w, d) = (board.width(s), board.depth(s));
        let span = board.a.distance(board.b);
        let mut part = BenchPart {
            kind: board.kind,
            module: m,
            outline: outline.clone(),
            holes: board.holes.clone(),
            z_bottom: 0.0,
            z_top: 0.0,
            length: span,
            width: d,
            thickness: w,
            pieces: Vec::new(),
            outline_top: Vec::new(),
            holes_top: Vec::new(),
            board: Some(board.id),
        };
        match board.kind {
            BenchPartKind::Top | BenchPartKind::Roadbed => {
                let (lo, hi) = outline
                    .iter()
                    .fold((DVec2::MAX, DVec2::MIN), |(a, b), &p| (a.min(p), b.max(p)));
                let size = hi - lo;
                part.length = size.x.max(size.y);
                part.width = size.x.min(size.y);
                part.thickness = d;
                // The track it carries.
                let (mut tlo, mut thi) = (f64::MAX, f64::MIN);
                for l in lines.iter().filter(|l| l.supported) {
                    for &(p, h) in &l.points {
                        if inside(&outline, &board.holes, p) {
                            tlo = tlo.min(h);
                            thi = thi.max(h);
                            if !part.pieces.contains(&l.piece) {
                                part.pieces.push(l.piece);
                            }
                        }
                    }
                }
                let top = match (board.top, board.kind) {
                    (Some(t), _) => Some(t),
                    (None, BenchPartKind::Top) => Some(module.top_height),
                    (None, _) if part.pieces.is_empty() => {
                        warn(
                            format!(
                                "a roadbed board in {} carries no track: set its height",
                                module.name
                            ),
                            centre,
                        );
                        Some(module.top_height)
                    }
                    (None, _) => None,
                };
                match top {
                    Some(t) => {
                        part.z_top = t;
                        part.z_bottom = board.bottom.unwrap_or(t - d);
                        if board.kind == BenchPartKind::Roadbed {
                            // Flat where it was put: not following the track.
                            part.outline_top = vec![t; outline.len()];
                            part.holes_top = board.holes.iter().map(|h| vec![t; h.len()]).collect();
                        }
                    }
                    None => {
                        part.z_bottom = z0 + tlo - d;
                        part.z_top = z0 + thi;
                    }
                }
            }
            BenchPartKind::Leg | BenchPartKind::Riser => {
                let base = if board.kind == BenchPartKind::Leg {
                    0.0
                } else if module.style == BenchStyle::OpenGrid {
                    frame_top
                } else {
                    module.top_height
                };
                part.z_bottom = board.bottom.unwrap_or(base);
                part.z_top = match board.top {
                    Some(t) => t,
                    None if board.kind == BenchPartKind::Leg => frame_top,
                    None => {
                        // Up to the roadbed under the track above it.
                        let near: Vec<&Line> = lines
                            .iter()
                            .filter(|l| l.supported && distance_to(l, centre) <= span / 2.0 + 30.0)
                            .collect();
                        part.pieces = near.iter().map(|l| l.piece).collect();
                        part.pieces.dedup();
                        if near.is_empty() {
                            warn(
                                format!("a riser in {} has no track above it: set its height", module.name),
                                centre,
                            );
                            part.z_bottom + s.min_riser.max(20.0)
                        } else {
                            z0 + height_at(&near, centre) - s.sheet_thickness
                        }
                    }
                };
                part.length = part.z_top - part.z_bottom;
                part.width = span;
                if part.length < 1.0 {
                    warn(format!("a {kind} in {} has no height", module.name), centre);
                    continue;
                }
            }
            _ => {
                // Beam or joist lying in the frame.
                part.z_top = board.top.unwrap_or(frame_top);
                part.z_bottom = board.bottom.unwrap_or(part.z_top - d);
            }
        }
        parts.push(part);
    }
    parts
}

/// Boards to build module `m` by hand from: a copy of what was generated
/// for it, so nothing changes until you change something. Sizes that are
/// the settings' and heights that follow the module or the track are left
/// open, so they keep following.
pub fn boards_from(bench: &Benchwork, m: usize, s: &BenchworkSettings) -> Vec<HandBoard> {
    let differs = |v: f64, default: f64| ((v - default).abs() > 0.01).then_some(v);
    bench
        .parts
        .iter()
        .filter(|p| p.module == m && p.kind != BenchPartKind::Trackbed)
        .map(|p| {
            if p.kind.is_sheet() {
                return HandBoard {
                    holes: p.holes.clone(),
                    d: differs(p.thickness, s.sheet_thickness),
                    ..HandBoard::sheet(p.kind, p.outline.clone())
                };
            }
            // A rectangle: its centre line runs between the middles of the
            // short sides.
            let o = &p.outline;
            let mid = |i: usize, j: usize| (o[i] + o[j]) / 2.0;
            let (a, b, w) = if o[0].distance(o[1]) >= o[1].distance(o[2]) {
                (mid(0, 3), mid(1, 2), o[1].distance(o[2]))
            } else {
                (mid(0, 1), mid(3, 2), o[0].distance(o[1]))
            };
            let mut board = HandBoard::timber(p.kind, a, b);
            board.w = differs(w, board.width(s));
            if !board.is_upright() {
                board.d = differs(p.z_top - p.z_bottom, s.timber_depth);
            }
            board
        })
        .collect()
}

/// Whether `p` lies inside an outline and not in one of its holes.
fn inside(outline: &[DVec2], holes: &[Vec<DVec2>], p: DVec2) -> bool {
    let ls = |r: &[DVec2]| LineString::from(r.iter().map(|v| (v.x, v.y)).collect::<Vec<_>>());
    Polygon::new(ls(outline), holes.iter().map(|h| ls(h)).collect()).contains(&Point::new(p.x, p.y))
}

/// How far `at` is from a stretch of track.
fn distance_to(l: &Line, at: DVec2) -> f64 {
    l.points
        .windows(2)
        .map(|w| {
            let (a, b) = (w[0].0, w[1].0);
            let ab = b - a;
            let t = ((at - a).dot(ab) / ab.length_squared().max(1e-9)).clamp(0.0, 1.0);
            (a + ab * t).distance(at)
        })
        .fold(f64::MAX, f64::min)
}

/// Track height at `at`, along the nearest stretch of track.
fn height_at(lines: &[&Line], at: DVec2) -> f64 {
    let mut best = (f64::MAX, 0.0);
    for l in lines {
        for w in l.points.windows(2) {
            let ((a, ha), (b, hb)) = (w[0], w[1]);
            let ab = b - a;
            let t = ((at - a).dot(ab) / ab.length_squared().max(1e-9)).clamp(0.0, 1.0);
            let d = (a + ab * t).distance(at);
            if d < best.0 {
                best = (d, ha + (hb - ha) * t);
            }
        }
    }
    if best.0 == f64::MAX {
        height_near(lines, at)
    } else {
        best.1
    }
}

/// Modules for the track footprint `area`: as few as fit within the
/// largest module size, joints off turnouts, trimmed to the track on their
/// open sides.
fn grid_modules(area: &MultiPolygon<f64>, lines: &[Line], s: &BenchworkSettings) -> Vec<(DVec2, DVec2)> {
    let Some(bounds) = area.bounding_rect() else {
        return Vec::new();
    };
    let (lo, hi) = (
        DVec2::new(bounds.min().x, bounds.min().y),
        DVec2::new(bounds.max().x, bounds.max().y),
    );
    let size = hi - lo;
    let (max_x, max_y) = if size.x >= size.y {
        (s.max_module_length, s.max_module_width)
    } else {
        (s.max_module_width, s.max_module_length)
    };
    let xs = joints(lo.x, hi.x, max_x, lines, true);
    let ys = joints(lo.y, hi.y, max_y, lines, false);
    let (nx, ny) = (xs.len() - 1, ys.len() - 1);
    let mut cells: Vec<Option<(DVec2, DVec2)>> = vec![None; nx * ny];
    for j in 0..ny {
        for i in 0..nx {
            let (a, b) = (DVec2::new(xs[i], ys[j]), DVec2::new(xs[i + 1], ys[j + 1]));
            let clip = area.intersection(&rect_poly(a, b));
            if clip.unsigned_area() < 100.0 {
                continue;
            }
            if let Some(r) = clip.bounding_rect() {
                cells[j * nx + i] =
                    Some((DVec2::new(r.min().x, r.min().y), DVec2::new(r.max().x, r.max().y)));
            }
        }
    }
    let kept = |i: isize, j: isize| {
        i >= 0
            && j >= 0
            && (i as usize) < nx
            && (j as usize) < ny
            && cells[j as usize * nx + i as usize].is_some()
    };
    let floor10 = |v: f64| (v / 10.0).floor() * 10.0;
    let ceil10 = |v: f64| (v / 10.0).ceil() * 10.0;
    let mut out = Vec::new();
    for j in 0..ny {
        for i in 0..nx {
            let Some((cmin, cmax)) = cells[j * nx + i] else {
                continue;
            };
            let (ii, jj) = (i as isize, j as isize);
            let mut min = DVec2::new(xs[i], ys[j]);
            let mut max = DVec2::new(xs[i + 1], ys[j + 1]);
            if !kept(ii - 1, jj) {
                min.x = min.x.max(floor10(cmin.x));
            }
            if !kept(ii + 1, jj) {
                max.x = max.x.min(ceil10(cmax.x));
            }
            if !kept(ii, jj - 1) {
                min.y = min.y.max(floor10(cmin.y));
            }
            if !kept(ii, jj + 1) {
                max.y = max.y.min(ceil10(cmax.y));
            }
            out.push((min, max));
        }
    }
    out
}

/// A generated module cut back so it doesn't overlap the drawn ones:
/// each overlap is cut off on the side that keeps the most. `None` when
/// nothing is left.
fn avoid(mut min: DVec2, mut max: DVec2, drawn: &[(DVec2, DVec2)]) -> Option<(DVec2, DVec2)> {
    for &(a, b) in drawn {
        let (lo, hi) = (min.max(a), max.min(b));
        if hi.x - lo.x <= 1.0 || hi.y - lo.y <= 1.0 {
            continue;
        }
        // Keep the part left of, right of, below or above the drawn module.
        let options = [
            (min, DVec2::new(a.x, max.y)),
            (DVec2::new(b.x, min.y), max),
            (min, DVec2::new(max.x, a.y)),
            (DVec2::new(min.x, b.y), max),
        ];
        let best = options
            .into_iter()
            .filter(|(p, q)| q.x - p.x > 1.0 && q.y - p.y > 1.0)
            .max_by(|x, y| ((x.1 - x.0).x * (x.1 - x.0).y).total_cmp(&((y.1 - y.0).x * (y.1 - y.0).y)))?;
        (min, max) = best;
    }
    Some((min, max))
}

/// Track height at the sample nearest to `at`.
fn height_near(lines: &[&Line], at: DVec2) -> f64 {
    lines
        .iter()
        .flat_map(|l| &l.points)
        .min_by(|a, b| a.0.distance_squared(at).total_cmp(&b.0.distance_squared(at)))
        .map_or(0.0, |&(_, h)| h)
}

fn rect_outline(min: DVec2, max: DVec2) -> Vec<DVec2> {
    vec![min, DVec2::new(max.x, min.y), max, DVec2::new(min.x, max.y)]
}

/// Module boundaries along one axis: as few modules as fit, joints moved
/// within the slack to cross track square on and to miss turnouts.
fn joints(lo: f64, hi: f64, max: f64, lines: &[Line], along_x: bool) -> Vec<f64> {
    let span = hi - lo;
    let n = ((span / max) - 1e-9).ceil().max(1.0) as usize;
    let even = span / n as f64;
    let slack = ((max - even) / 2.0).max(0.0);
    let coord = |p: DVec2| if along_x { p.x } else { p.y };
    let cost = |c: f64| {
        let mut cost = 0.0;
        for l in lines {
            for w in l.points.windows(2) {
                let (a, b) = (w[0].0, w[1].0);
                if (coord(a) - c) * (coord(b) - c) <= 0.0 && a != b {
                    let d = (b - a).normalize();
                    cost += if l.switchwork { 10.0 } else { 1.0 - coord(d).abs() };
                }
            }
        }
        cost
    };
    let mut out = vec![lo];
    for i in 1..n {
        let base = lo + even * i as f64;
        let steps = (slack / 10.0).floor() as i64;
        let best = (-steps..=steps)
            .map(|k| base + k as f64 * 10.0)
            .min_by(|a, b| {
                let ca = cost(*a) + 0.0005 * (a - base).abs();
                let cb = cost(*b) + 0.0005 * (b - base).abs();
                ca.total_cmp(&cb)
            })
            .unwrap_or(base);
        out.push(best.round());
    }
    out.push(hi);
    out
}

/// Frame and legs of one module.
fn frame(
    parts: &mut Vec<BenchPart>,
    legs: &mut Vec<DVec2>,
    supports: &mut Vec<(DVec2, DVec2)>,
    m: usize,
    module: &Module,
    s: &BenchworkSettings,
) {
    let frame_top = module.frame_top(s);
    let size = module.max - module.min;
    let along_x = size.x >= size.y;
    let (length, width) = (size.x.max(size.y), size.x.min(size.y));
    let fw = s.timber_thickness;
    // (u, v) = (along, across) the module, from its min corner.
    let to_world = |u: f64, v: f64| {
        if along_x {
            module.min + DVec2::new(u, v)
        } else {
            module.min + DVec2::new(v, u)
        }
    };
    let board = |kind, u0: f64, u1: f64, v0: f64, v1: f64, cut: f64| BenchPart {
        kind,
        module: m,
        outline: {
            let (a, b) = (to_world(u0, v0), to_world(u1, v1));
            rect_outline(a.min(b), a.max(b))
        },
        holes: Vec::new(),
        z_bottom: frame_top - s.timber_depth,
        z_top: frame_top,
        length: cut,
        width: s.timber_depth,
        thickness: fw,
        pieces: Vec::new(),
        outline_top: Vec::new(),
        holes_top: Vec::new(),
        board: None,
    };
    parts.push(board(BenchPartKind::SideBeam, 0.0, length, 0.0, fw, length));
    parts.push(board(
        BenchPartKind::SideBeam,
        0.0,
        length,
        width - fw,
        width,
        length,
    ));
    let inner = width - 2.0 * fw;
    parts.push(board(BenchPartKind::EndBeam, 0.0, fw, fw, width - fw, inner));
    parts.push(board(
        BenchPartKind::EndBeam,
        length - fw,
        length,
        fw,
        width - fw,
        inner,
    ));
    let gaps = ((length - fw) / s.joist_spacing).ceil().max(1.0) as usize;
    let pitch = (length - fw) / gaps as f64;
    let mut lines = vec![fw / 2.0, length - fw / 2.0];
    for k in 1..gaps {
        let u = fw / 2.0 + pitch * k as f64;
        parts.push(board(
            BenchPartKind::Joist,
            u - fw / 2.0,
            u + fw / 2.0,
            fw,
            width - fw,
            inner,
        ));
        lines.push(u);
    }
    // Joists and end beams, and the side beams: everything risers can stand on.
    for u in lines {
        supports.push((to_world(u, fw), to_world(u, width - fw)));
    }
    for v in [fw / 2.0, width - fw / 2.0] {
        supports.push((to_world(0.0, v), to_world(length, v)));
    }

    // Legs in the corners and along the long sides, or where placed by
    // hand. Automatic legs next to a neighbour's are left out.
    let ls = s.leg_size;
    let spots: Vec<(DVec2, bool)> = match &module.legs {
        Some(placed) => placed.iter().map(|&c| (c, true)).collect(),
        None => {
            let (u0, u1) = (fw + ls / 2.0, length - fw - ls / 2.0);
            let n = (((u1 - u0) / s.leg_spacing).ceil().max(1.0)) as usize;
            (0..=n)
                .flat_map(|k| {
                    let u = u0 + (u1 - u0) * k as f64 / n as f64;
                    [fw + ls / 2.0, width - fw - ls / 2.0].map(|v| (to_world(u, v), false))
                })
                .collect()
        }
    };
    {
        for (c, by_hand) in spots {
            if !by_hand && legs.iter().any(|l| l.distance(c) < 2.0 * fw + ls + 10.0) {
                continue;
            }
            legs.push(c);
            let h = DVec2::splat(ls / 2.0);
            parts.push(BenchPart {
                kind: BenchPartKind::Leg,
                module: m,
                outline: rect_outline(c - h, c + h),
                holes: Vec::new(),
                z_bottom: 0.0,
                z_top: frame_top,
                length: frame_top,
                width: ls,
                thickness: ls,
                pieces: Vec::new(),
                outline_top: Vec::new(),
                holes_top: Vec::new(),
                board: None,
            });
        }
    }
}

struct Riser {
    at: DVec2,
    /// Track height it carries.
    height: f64,
    width: f64,
    outline: Vec<DVec2>,
    pieces: Vec<PieceId>,
}

/// Risers where the track crosses joists and end beams; tracks side by
/// side at one height share a riser.
fn grid_risers(lines: &[&Line], supports: &[(DVec2, DVec2)], s: &BenchworkSettings) -> Vec<Riser> {
    let mut out = Vec::new();
    for &(a, b) in supports {
        let len = a.distance(b);
        if len < 1.0 {
            continue;
        }
        let d = (b - a) / len;
        let n = d.perp();
        // (distance along the support, height, half width, piece)
        let mut hits: Vec<(f64, f64, f64, PieceId)> = Vec::new();
        for l in lines {
            for w in l.points.windows(2) {
                let ((p, hp), (q, hq)) = (w[0], w[1]);
                let (sp, sq) = ((p - a).dot(n), (q - a).dot(n));
                if sp * sq > 0.0 || sp == sq {
                    continue;
                }
                let t = sp / (sp - sq);
                let along = (p.lerp(q, t) - a).dot(d);
                if !(0.0..=len).contains(&along) {
                    continue;
                }
                if !hits.iter().any(|h| (h.0 - along).abs() < 1.0 && h.3 == l.piece) {
                    hits.push((along, hp + (hq - hp) * t, s.roadbed_half(l.half_bed), l.piece));
                }
            }
        }
        hits.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut i = 0;
        while i < hits.len() {
            let (mut lo, mut hi) = (hits[i].0 - hits[i].2, hits[i].0 + hits[i].2);
            let height = hits[i].1;
            let mut pieces = vec![hits[i].3];
            let mut j = i + 1;
            // Tracks side by side at one height share a riser.
            while j < hits.len() && (hits[j].1 - height).abs() < 1.0 && hits[j].0 - hits[j].2 <= hi + 30.0 {
                hi = hi.max(hits[j].0 + hits[j].2);
                lo = lo.min(hits[j].0 - hits[j].2);
                if !pieces.contains(&hits[j].3) {
                    pieces.push(hits[j].3);
                }
                j += 1;
            }
            let (lo, hi) = (lo.max(0.0), hi.min(len));
            let h = n * (s.timber_thickness / 2.0);
            let (from, to) = (a + d * lo, a + d * hi);
            out.push(Riser {
                at: a + d * ((lo + hi) / 2.0),
                height,
                width: hi - lo,
                outline: vec![from - h, to - h, to + h, from + h],
                pieces,
            });
            i = j;
        }
    }
    out
}

/// Risers along raised track standing on a table, square to the track.
fn table_risers(lines: &[&Line], s: &BenchworkSettings) -> Vec<Riser> {
    let mut out: Vec<Riser> = Vec::new();
    for l in lines {
        let mut next = s.riser_spacing / 2.0;
        let mut run = 0.0;
        for w in l.points.windows(2) {
            let ((a, ha), (b, hb)) = (w[0], w[1]);
            let len = a.distance(b);
            while len > 0.0 && run + len >= next {
                let t = (next - run) / len;
                let at = a.lerp(b, t);
                let height = ha + (hb - ha) * t;
                next += s.riser_spacing;
                // Close to an existing riser (another route of a turnout,
                // the same spot from the next piece): one is enough.
                if out.iter().any(|r| r.at.distance(at) < s.riser_spacing / 3.0) {
                    continue;
                }
                let dir = (b - a) / len;
                let across = dir.perp() * s.roadbed_half(l.half_bed);
                let along = dir * (s.timber_thickness / 2.0);
                out.push(Riser {
                    at,
                    height,
                    width: 2.0 * s.roadbed_half(l.half_bed),
                    outline: vec![
                        at - across - along,
                        at - across + along,
                        at + across + along,
                        at + across - along,
                    ],
                    pieces: vec![l.piece],
                });
            }
            run += len;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Pose;
    use crate::heights;

    fn straight(length: f64) -> PieceGeometry {
        PieceGeometry::Straight { length }
    }

    fn line_of(n: usize) -> Layout {
        let mut layout = Layout::new("test");
        for i in 0..n {
            layout.add_piece("c/24188", straight(188.3), Pose::new(i as f64 * 188.3, 0.0, 0.0));
        }
        layout
    }

    fn build(layout: &Layout, s: &BenchworkSettings) -> Benchwork {
        generate(layout, &heights::solve(layout), s, &|_| TrackInfo {
            bed_width: 40.0,
            ballasted: false,
        })
    }

    /// 10 straights along x (0 to 1883 mm), on two drawn modules split at
    /// x = 1000.
    fn on_two_drawn_modules() -> Layout {
        let mut layout = line_of(10);
        layout.add_module("Left", DVec2::new(-100.0, -150.0), DVec2::new(1000.0, 150.0));
        layout.add_module("Right", DVec2::new(2000.0, 150.0), DVec2::new(1000.0, -150.0));
        layout
    }

    /// Turn drawn module `i` into one built by hand from what was generated.
    fn by_hand(layout: &mut Layout, i: usize, s: &BenchworkSettings) {
        let boards = boards_from(&build(layout, s), i, s);
        let m = &mut layout.modules[i];
        m.by_hand = true;
        m.boards = boards;
    }

    fn part_list(b: &Benchwork, s: &BenchworkSettings) -> Vec<String> {
        b.cut_list(s)
            .iter()
            .map(|c| {
                format!(
                    "{} {} {:.0}x{:.0} {}",
                    c.count,
                    c.material,
                    c.length,
                    c.width,
                    c.kind.name()
                )
            })
            .collect()
    }

    #[test]
    fn a_module_built_by_hand_starts_as_it_was_generated() {
        // Right is lowered so it has a top, frame, legs, roadbed and risers.
        let mut layout = on_two_drawn_modules();
        let s = BenchworkSettings::default();
        layout.modules[1].top_height = Some(s.top_height - 100.0);
        let before = build(&layout, &s);
        by_hand(&mut layout, 0, &s);
        by_hand(&mut layout, 1, &s);
        let kinds: Vec<BenchPartKind> = layout.modules[1].boards.iter().map(|b| b.kind).collect();
        for k in [
            BenchPartKind::Top,
            BenchPartKind::SideBeam,
            BenchPartKind::Joist,
            BenchPartKind::Leg,
            BenchPartKind::Roadbed,
            BenchPartKind::Riser,
        ] {
            assert!(kinds.contains(&k), "{k:?} copied");
        }
        assert!(
            !kinds.contains(&BenchPartKind::Trackbed),
            "the cork stays generated"
        );
        let after = build(&layout, &s);
        assert_eq!(part_list(&after, &s), part_list(&before, &s));
        assert_eq!(after.warnings, before.warnings);
        // Same boards at the same heights (in another order).
        let sorted = |b: &Benchwork| {
            let mut parts = b.parts.clone();
            let key = |p: &BenchPart| {
                let c = p.outline.iter().copied().sum::<DVec2>() / p.outline.len() as f64;
                (p.kind, (c.x * 10.0).round() as i64, (c.y * 10.0).round() as i64)
            };
            parts.sort_by_key(key);
            parts
        };
        assert_eq!(after.parts.len(), before.parts.len());
        for (a, b) in sorted(&after).iter().zip(&sorted(&before)) {
            assert!(
                (a.z_top - b.z_top).abs() < 0.5,
                "{:?} {} {}",
                a.kind,
                a.z_top,
                b.z_top
            );
            assert!((a.z_bottom - b.z_bottom).abs() < 0.5, "{:?}", a.kind);
        }
        // Sizes that are the settings' stay open, so they keep following.
        let beam = layout.modules[0]
            .boards
            .iter()
            .find(|b| b.kind == BenchPartKind::SideBeam)
            .unwrap();
        assert_eq!((beam.w, beam.d, beam.top), (None, None, None));
    }

    #[test]
    fn hand_board_heights_follow_the_module_until_set() {
        let mut layout = on_two_drawn_modules();
        let s = BenchworkSettings::default();
        by_hand(&mut layout, 0, &s);
        let joist = |b: &Benchwork| {
            b.parts
                .iter()
                .find(|p| p.kind == BenchPartKind::Joist && p.module == 0)
                .unwrap()
                .clone()
        };
        let frame_top = s.top_height - s.sheet_thickness;
        assert!((joist(&build(&layout, &s)).z_top - frame_top).abs() < 0.5);
        // Lower the module: the joist goes with it.
        layout.modules[0].top_height = Some(s.top_height - 30.0);
        assert!((joist(&build(&layout, &s)).z_top - (frame_top - 30.0)).abs() < 0.5);
        // Set by hand: it stays, and its own section shows in the cut list.
        let i = layout.modules[0]
            .boards
            .iter()
            .position(|b| b.kind == BenchPartKind::Joist)
            .unwrap();
        layout.modules[0].boards[i].top = Some(900.0);
        layout.modules[0].boards[i].d = Some(45.0);
        layout.modules[0].boards[i].w = Some(22.0);
        let b = build(&layout, &s);
        let j = joist(&b);
        assert_eq!(
            (j.z_top, j.z_bottom, j.thickness, j.width),
            (900.0, 855.0, 22.0, 45.0)
        );
        assert!(
            b.cut_list(&s).iter().any(|c| c.material == "22 × 45 timber"),
            "{:?}",
            part_list(&b, &s)
        );
    }

    #[test]
    fn a_hand_built_module_flags_what_it_does_not_carry() {
        let mut layout = on_two_drawn_modules();
        let s = BenchworkSettings::default();
        layout.modules[1].top_height = Some(s.top_height - 100.0);
        by_hand(&mut layout, 1, &s);
        // Take its roadbed away: the track has nothing under it.
        layout.modules[1]
            .boards
            .retain(|b| b.kind != BenchPartKind::Roadbed);
        let b = build(&layout, &s);
        assert!(
            b.warnings
                .iter()
                .any(|w| w.message.contains("in Right has nothing under it")),
            "{:?}",
            b.warnings
        );
        // A riser out in the open, and a board off the module.
        let m = &mut layout.modules[1];
        m.boards.push(HandBoard::timber(
            BenchPartKind::Riser,
            DVec2::new(1500.0, 100.0),
            DVec2::new(1560.0, 100.0),
        ));
        m.boards.push(HandBoard::timber(
            BenchPartKind::Joist,
            DVec2::new(1800.0, -150.0),
            DVec2::new(1800.0, 400.0),
        ));
        let b = build(&layout, &s);
        let has = |text: &str| b.warnings.iter().any(|w| w.message.contains(text));
        assert!(has("a riser in Right has no track above it"), "{:?}", b.warnings);
        assert!(has("a joist of Right is outside the module"), "{:?}", b.warnings);
        // A riser under the track follows it up.
        let m = &mut layout.modules[1];
        m.boards.push(HandBoard::timber(
            BenchPartKind::Riser,
            DVec2::new(1400.0, -35.0),
            DVec2::new(1400.0, 35.0),
        ));
        let b = build(&layout, &s);
        let r = b.parts.iter().rfind(|p| p.kind == BenchPartKind::Riser).unwrap();
        assert!(
            (r.z_top - (s.top_height - s.sheet_thickness)).abs() < 0.5,
            "{}",
            r.z_top
        );
        assert!((r.z_bottom - (s.top_height - 100.0)).abs() < 0.5);
    }

    fn count_in(b: &Benchwork, kind: BenchPartKind, module: usize) -> usize {
        b.parts
            .iter()
            .filter(|p| p.kind == kind && p.module == module)
            .count()
    }

    #[test]
    fn drawn_modules_are_built_where_they_are_drawn() {
        let layout = on_two_drawn_modules();
        let b = build(&layout, &BenchworkSettings::default());
        let names: Vec<(&str, bool)> = b
            .modules
            .iter()
            .map(|m| (m.name.as_str(), m.drawn.is_some()))
            .collect();
        assert_eq!(
            names,
            [("Left", true), ("Right", true)],
            "nothing left to generate"
        );
        // Drawn either way round, the rectangle is the same.
        assert_eq!(
            (b.modules[1].min, b.modules[1].max),
            (DVec2::new(1000.0, -150.0), DVec2::new(2000.0, 150.0))
        );
        for m in 0..2 {
            assert_eq!(count_in(&b, BenchPartKind::Top, m), 1);
            assert_eq!(count_in(&b, BenchPartKind::SideBeam, m), 2);
        }
        // 1100 mm long: four legs at the corners, sides under 1200 mm apart.
        assert_eq!(count_in(&b, BenchPartKind::Leg, 0), 4);
        assert!(b.warnings.is_empty(), "{:?}", b.warnings);
    }

    #[test]
    fn track_outside_the_drawn_modules_is_filled_in_or_flagged() {
        let mut layout = line_of(10);
        layout.add_module("Left", DVec2::new(-100.0, -150.0), DVec2::new(1000.0, 150.0));
        let b = build(&layout, &BenchworkSettings::default());
        assert_eq!(b.modules[0].name, "Left");
        let generated: Vec<&Module> = b.modules.iter().filter(|m| m.drawn.is_none()).collect();
        assert!(!generated.is_empty());
        for m in &generated {
            assert!(m.min.x >= 1000.0 - 0.5, "doesn't overlap Left: {m:?}");
        }
        assert!(b.warnings.is_empty(), "{:?}", b.warnings);

        let s = BenchworkSettings {
            fill_rest: false,
            ..Default::default()
        };
        let b = build(&layout, &s);
        assert_eq!(b.modules.len(), 1);
        let off: Vec<&BenchWarning> = b
            .warnings
            .iter()
            .filter(|w| w.message.contains("off the benchwork"))
            .collect();
        // Pieces from x = 941.5 on (the one across the edge, and the five after it).
        assert_eq!(off.len(), 5, "{:?}", b.warnings);
    }

    #[test]
    fn a_lowered_module_carries_its_track_on_risers() {
        let mut layout = on_two_drawn_modules();
        let right = layout.modules[1].id;
        let s = BenchworkSettings::default();
        layout.module_mut(right).unwrap().top_height = Some(s.top_height - 100.0);
        let b = build(&layout, &s);
        assert_eq!(count_in(&b, BenchPartKind::Roadbed, 0), 0, "on the table top");
        assert!(count_in(&b, BenchPartKind::Roadbed, 1) >= 1);
        let risers: Vec<&BenchPart> = b
            .parts
            .iter()
            .filter(|p| p.kind == BenchPartKind::Riser)
            .collect();
        assert!(!risers.is_empty());
        for r in &risers {
            assert_eq!(r.module, 1);
            // From the lowered top up to under the roadbed.
            assert!(
                (r.length - (100.0 - s.sheet_thickness)).abs() < 0.5,
                "{}",
                r.length
            );
            assert!((r.z_bottom - (s.top_height - 100.0)).abs() < 0.5);
        }
        let top = b
            .parts
            .iter()
            .find(|p| p.kind == BenchPartKind::Top && p.module == 1)
            .unwrap();
        assert!((top.z_top - (s.top_height - 100.0)).abs() < 0.5);
        let leg = b
            .parts
            .iter()
            .find(|p| p.kind == BenchPartKind::Leg && p.module == 1)
            .unwrap();
        assert!((leg.z_top - (s.top_height - 100.0 - s.sheet_thickness)).abs() < 0.5);
        assert!(b.warnings.is_empty(), "{:?}", b.warnings);

        // Raised instead: the track would be below its top.
        layout.module_mut(right).unwrap().top_height = Some(s.top_height + 50.0);
        let b = build(&layout, &s);
        assert!(
            b.warnings
                .iter()
                .any(|w| w.message.contains("below the table top of Right")),
            "{:?}",
            b.warnings
        );
    }

    #[test]
    fn a_module_can_be_an_open_grid_on_a_table_layout() {
        let mut layout = on_two_drawn_modules();
        let right = layout.modules[1].id;
        layout.module_mut(right).unwrap().style = Some(BenchStyle::OpenGrid);
        let b = build(&layout, &BenchworkSettings::default());
        assert_eq!(count_in(&b, BenchPartKind::Top, 0), 1);
        assert_eq!(count_in(&b, BenchPartKind::Top, 1), 0);
        assert!(
            count_in(&b, BenchPartKind::Roadbed, 1) >= 1,
            "all track on roadbed"
        );
        assert_eq!(count_in(&b, BenchPartKind::Roadbed, 0), 0);
        assert!(count_in(&b, BenchPartKind::Riser, 1) >= 3, "on its joists");
        assert_eq!(count_in(&b, BenchPartKind::Riser, 0), 0);
        assert!(b.warnings.is_empty(), "{:?}", b.warnings);
    }

    #[test]
    fn legs_go_where_they_are_placed() {
        let mut layout = on_two_drawn_modules();
        let left = layout.modules[0].id;
        // From the module's corner: two at the left end, one in the middle
        // of the far side (against a wall, say), and one outside by mistake.
        let spots = [
            DVec2::new(50.0, 50.0),
            DVec2::new(50.0, 250.0),
            DVec2::new(800.0, 250.0),
            DVec2::new(1300.0, 50.0),
        ];
        layout.module_mut(left).unwrap().legs = Some(spots.to_vec());
        let b = build(&layout, &BenchworkSettings::default());
        let legs: Vec<DVec2> = b
            .parts
            .iter()
            .filter(|p| p.kind == BenchPartKind::Leg && p.module == 0)
            .map(|p| p.outline.iter().copied().sum::<DVec2>() / 4.0)
            .collect();
        let expected: Vec<DVec2> = spots.iter().map(|p| DVec2::new(-100.0, -150.0) + *p).collect();
        assert_eq!(legs.len(), 4);
        for (a, e) in legs.iter().zip(&expected) {
            assert!(a.distance(*e) < 0.01, "{a} vs {e}");
        }
        let outside: Vec<&BenchWarning> = b
            .warnings
            .iter()
            .filter(|w| w.message.contains("outside"))
            .collect();
        assert_eq!(outside.len(), 1, "{:?}", b.warnings);
    }

    #[test]
    fn overlapping_drawn_modules_are_flagged() {
        let mut layout = on_two_drawn_modules();
        layout.add_module("Extra", DVec2::new(900.0, -150.0), DVec2::new(1100.0, 150.0));
        let b = build(&layout, &BenchworkSettings::default());
        let overlaps: Vec<&str> = b
            .warnings
            .iter()
            .filter(|w| w.message.contains("overlap"))
            .map(|w| w.message.as_str())
            .collect();
        assert_eq!(
            overlaps,
            [
                "modules Left and Extra overlap",
                "modules Right and Extra overlap"
            ]
        );
    }

    #[test]
    fn a_long_line_is_split_into_modules() {
        // 10 × 188.3 = 1883 mm of track, + margins: two modules of ≤ 1200.
        let layout = line_of(10);
        let s = BenchworkSettings::default();
        let b = build(&layout, &s);
        assert_eq!(b.modules.len(), 2, "{:?}", b.modules);
        for m in &b.modules {
            let size = m.max - m.min;
            assert!(size.x <= s.max_module_length + 0.5 && size.y <= s.max_module_width + 0.5);
            // Trimmed to the track: 40 mm bed + 2 × 100 mm margin, rounded out.
            assert!(size.y <= 260.0, "{size}");
        }
        let count = |k| b.parts.iter().filter(|p| p.kind == k).count();
        assert_eq!(count(BenchPartKind::Top), 2);
        assert_eq!(count(BenchPartKind::SideBeam), 4);
        assert!(count(BenchPartKind::Leg) >= 6, "legs shared at the joint");
        assert_eq!(count(BenchPartKind::Roadbed), 0, "flat track sits on the table");
        assert!(b.warnings.is_empty(), "{:?}", b.warnings);
    }

    #[test]
    fn a_short_piece_on_a_grade_shares_the_graded_roadbed() {
        // 180, 180, 16, 180, 180 mm climbing 20 mm: the 16 mm piece rises
        // under 0.5 mm but is not level track.
        let mut layout = Layout::new("test");
        let mut x = 0.0;
        for length in [180.0, 180.0, 16.0, 180.0, 180.0] {
            layout.add_piece("m/x", straight(length), Pose::new(x, 0.0, 0.0));
            x += length;
        }
        let short = layout.pieces[2].id;
        let (first, last) = (layout.pieces[0].id, layout.pieces[4].id);
        layout.piece_mut(first).unwrap().height = Some(0.0);
        layout.piece_mut(last).unwrap().height = Some(20.0);
        let s = BenchworkSettings {
            style: BenchStyle::OpenGrid,
            ..Default::default()
        };
        let b = build(&layout, &s);
        let boards: Vec<&BenchPart> = b
            .parts
            .iter()
            .filter(|p| p.kind == BenchPartKind::Roadbed && p.pieces.contains(&short))
            .collect();
        assert!(!boards.is_empty());
        for p in boards {
            assert!(p.pieces.len() > 1, "the short piece got a board of its own");
        }
    }

    #[test]
    fn open_grid_carries_track_on_risers() {
        let mut layout = line_of(6);
        // Climb to 40 mm at the far end.
        let (first, last) = (layout.pieces[0].id, layout.pieces.last().unwrap().id);
        layout.piece_mut(first).unwrap().height = Some(0.0);
        layout.piece_mut(last).unwrap().height = Some(40.0);
        let s = BenchworkSettings {
            style: BenchStyle::OpenGrid,
            ..Default::default()
        };
        let b = build(&layout, &s);
        let risers: Vec<&BenchPart> = b
            .parts
            .iter()
            .filter(|p| p.kind == BenchPartKind::Riser)
            .collect();
        assert!(risers.len() >= 3, "{}", risers.len());
        // Risers grow with the track.
        let first = risers
            .iter()
            .min_by(|a, b| a.outline[0].x.total_cmp(&b.outline[0].x))
            .unwrap();
        let last = risers
            .iter()
            .max_by(|a, b| a.outline[0].x.total_cmp(&b.outline[0].x))
            .unwrap();
        assert!(
            last.length > first.length + 20.0,
            "{} vs {}",
            first.length,
            last.length
        );
        assert!(b.parts.iter().any(|p| p.kind == BenchPartKind::Roadbed));
        assert!(b.warnings.is_empty(), "{:?}", b.warnings);
        // The cut list counts identical joists together.
        let cuts = b.cut_list(&s);
        assert!(cuts.iter().any(|c| c.kind == BenchPartKind::Joist && c.count > 1));
    }

    #[test]
    fn table_flags_track_below_the_top() {
        let mut layout = line_of(3);
        let first = layout.pieces[0].id;
        layout.piece_mut(first).unwrap().height = Some(-30.0);
        let b = build(&layout, &BenchworkSettings::default());
        assert!(
            b.warnings.iter().any(|w| w.message.contains("below the table")),
            "{:?}",
            b.warnings
        );
    }
}

#[cfg(test)]
mod layer_tests {
    use super::*;
    use crate::geometry::Pose;
    use crate::heights;

    #[test]
    fn trackbed_follows_the_track_and_the_mode() {
        let mut layout = Layout::new("t");
        for i in 0..4 {
            layout.add_piece(
                "k/2200",
                PieceGeometry::Straight { length: 180.0 },
                Pose::new(i as f64 * 180.0, 0.0, 0.0),
            );
        }
        let report = heights::solve(&layout);
        let s = BenchworkSettings::default();
        let k = |_: &PlacedPiece| TrackInfo {
            bed_width: 30.0,
            ballasted: false,
        };
        let c = |_: &PlacedPiece| TrackInfo {
            bed_width: 40.0,
            ballasted: true,
        };
        let cork = |b: &Benchwork| {
            b.cut_list(&s)
                .into_iter()
                .find(|l| l.kind == BenchPartKind::Trackbed)
        };
        let line = cork(&generate(&layout, &report, &s, &k)).expect("cork under K track");
        assert!((line.length - 720.0).abs() < 1.0, "{line:?}");
        assert!((line.width - 40.0).abs() < 0.5);
        assert!(
            cork(&generate(&layout, &report, &s, &c)).is_none(),
            "none under C track"
        );
        let on = BenchworkSettings {
            trackbed: TrackbedMode::On,
            ..s
        };
        assert!(cork(&generate(&layout, &report, &on, &c)).is_some());
    }

    #[test]
    fn bench_layers_follow_the_settings() {
        let mut layout = Layout::new("t");
        let below = layout.layers[0].id;
        layout.benchwork.enabled = true;
        layout.sync_bench_layers();
        let names: Vec<&str> = layout.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(
            &names[..6],
            [
                "Frame",
                "Table top",
                "Risers",
                "Roadbed",
                "Trackbed",
                "Base drawings"
            ]
        );

        // Hidden stays hidden; an open grid has no top.
        let risers = layout.bench_layer(BenchLayer::Risers).unwrap().id;
        layout.layer_mut(risers).unwrap().visible = false;
        layout.benchwork.style = BenchStyle::OpenGrid;
        layout.sync_bench_layers();
        assert!(layout.bench_layer(BenchLayer::Top).is_none());
        assert!(!layout.layer(risers).unwrap().visible);

        // Back to a table: the top comes back in its place.
        layout.benchwork.style = BenchStyle::Table;
        layout.sync_bench_layers();
        assert_eq!(layout.layers[1].generated, Some(BenchLayer::Top));

        layout.benchwork.enabled = false;
        layout.sync_bench_layers();
        assert!(layout.layers.iter().all(|l| l.generated.is_none()));
        assert_eq!(layout.layers[0].id, below);
    }
}

#[cfg(test)]
mod outline_tests {
    use super::*;
    use crate::geometry::Pose;
    use crate::heights;

    fn hairpins(outline: &[DVec2]) -> usize {
        let n = outline.len();
        (0..n)
            .filter(|&i| {
                let (a, p, c) = (outline[(i + n - 1) % n], outline[i], outline[(i + 1) % n]);
                (p - a).normalize().dot((c - p).normalize()) < -0.99
            })
            .count()
    }

    #[test]
    fn merged_outlines_have_no_hairpins() {
        // A curve of four pieces: the strips meet at an angle.
        let mut layout = Layout::new("t");
        let curve = PieceGeometry::Curve {
            radius: 360.0,
            angle: 30f64.to_radians(),
        };
        let mut pose = Pose::new(0.0, 0.0, 0.0);
        for _ in 0..4 {
            layout.add_piece("c/24130", curve.clone(), pose);
            let out = curve.connectors()[1];
            pose = pose.transform(out);
            pose.heading = crate::geometry::normalize_angle(pose.heading + std::f64::consts::PI);
        }
        let s = BenchworkSettings {
            style: BenchStyle::OpenGrid,
            trackbed: TrackbedMode::On,
            ..Default::default()
        };
        let b = generate(&layout, &heights::solve(&layout), &s, &|_| TrackInfo {
            bed_width: 40.0,
            ballasted: false,
        });
        let boards: Vec<&BenchPart> = b
            .parts
            .iter()
            .filter(|p| matches!(p.kind, BenchPartKind::Roadbed | BenchPartKind::Trackbed))
            .collect();
        assert!(!boards.is_empty());
        for p in boards {
            assert_eq!(hairpins(&p.outline), 0, "{:?}", p.kind);
        }
    }

    #[test]
    fn clean_ring_removes_a_hairpin() {
        let mut pts = vec![
            DVec2::new(0.0, 0.0),
            DVec2::new(10.0, 0.0),
            DVec2::new(10.0, 5.0),
            DVec2::new(10.0, 0.0),
            DVec2::new(20.0, 0.0),
            DVec2::new(20.0, 10.0),
            DVec2::new(0.0, 10.0),
        ];
        clean_ring(&mut pts);
        assert_eq!(hairpins(&pts), 0);
        assert!(!pts.contains(&DVec2::new(10.0, 5.0)));
    }
}
