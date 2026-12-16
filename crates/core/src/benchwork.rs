//! Benchwork generated from the track plan.
//!
//! The benchwork is derived, not drawn: it follows the track and its heights
//! whenever they change. It is built from flat boards (a footprint outline
//! with a bottom and top height), which is all that a 2D plan, a 3D view or
//! a CAD export needs.
//!
//! - The layout is split into rectangular *modules* no larger than a set
//!   size, with joints moved off turnouts where possible.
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
}

#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub name: String,
    pub min: DVec2,
    pub max: DVec2,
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
            let material = material(p.kind, settings);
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
            material: material(BenchPartKind::Trackbed, settings),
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
            *totals.entry(material(p.kind, settings)).or_default() += run;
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

fn material(kind: BenchPartKind, s: &BenchworkSettings) -> String {
    match kind {
        BenchPartKind::Top | BenchPartKind::Roadbed => format!("{} mm plywood", fmt_mm(s.sheet_thickness)),
        BenchPartKind::Leg => format!("{0} × {0} timber", fmt_mm(s.leg_size)),
        BenchPartKind::Trackbed => format!("{} mm cork", fmt_mm(s.trackbed_thickness)),
        _ => format!(
            "{} × {} timber",
            fmt_mm(s.timber_thickness),
            fmt_mm(s.timber_depth)
        ),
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
    if lines.is_empty() {
        return out;
    }
    let footprint = union_all(lines.iter().map(|l| strip(l, l.half_bed + s.margin)));
    let Some(bounds) = footprint.bounding_rect() else {
        return out;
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
    let xs = joints(lo.x, hi.x, max_x, &lines, true);
    let ys = joints(lo.y, hi.y, max_y, &lines, false);

    // Cells with track in them become modules, trimmed on their open sides.
    let (nx, ny) = (xs.len() - 1, ys.len() - 1);
    let mut cells: Vec<Option<(DVec2, DVec2)>> = vec![None; nx * ny];
    for j in 0..ny {
        for i in 0..nx {
            let (a, b) = (DVec2::new(xs[i], ys[j]), DVec2::new(xs[i + 1], ys[j + 1]));
            let clip = footprint.intersection(&rect_poly(a, b));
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
            out.modules.push(Module {
                name: format!("M{}", out.modules.len() + 1),
                min,
                max,
            });
        }
    }

    let z0 = s.top_height;
    let t = s.sheet_thickness;
    let frame_top = match s.style {
        BenchStyle::Table => z0 - t,
        BenchStyle::OpenGrid => z0 - s.grid_drop,
    };
    let mut legs: Vec<DVec2> = Vec::new();
    // Frame members risers can stand on (open grid), as centre lines.
    let mut supports: Vec<(DVec2, DVec2)> = Vec::new();
    for (m, module) in out.modules.iter().enumerate() {
        frame(&mut out.parts, &mut legs, &mut supports, m, module, s, frame_top);
        if s.style == BenchStyle::Table {
            let size = module.max - module.min;
            out.parts.push(BenchPart {
                kind: BenchPartKind::Top,
                module: m,
                outline: rect_outline(module.min, module.max),
                holes: Vec::new(),
                z_bottom: z0 - t,
                z_top: z0,
                length: size.x.max(size.y),
                width: size.x.min(size.y),
                thickness: t,
                pieces: Vec::new(),
                outline_top: Vec::new(),
                holes_top: Vec::new(),
            });
        }
    }

    // Roadbed: on a table only for raised track, on a grid for all of it.
    let raised = |l: &Line| l.points.iter().any(|&(_, h)| h.abs() > 0.5);
    let carried: Vec<&Line> = lines
        .iter()
        .filter(|l| l.supported && (s.style == BenchStyle::OpenGrid || raised(l)))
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
        for (m, module) in out.modules.iter().enumerate() {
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

    // Risers.
    let mut risers = match s.style {
        BenchStyle::OpenGrid => grid_risers(&carried, &supports, s),
        BenchStyle::Table => table_risers(&carried, s),
    };
    let base = match s.style {
        BenchStyle::OpenGrid => frame_top,
        BenchStyle::Table => z0,
    };
    for r in &mut risers {
        let top = z0 + r.height - t;
        let height = top - base;
        if height < s.min_riser {
            let message = if s.style == BenchStyle::OpenGrid {
                format!(
                    "a riser here would be only {height:.0} mm: lower the grid (grid drop) or raise the track"
                )
            } else {
                format!(
                    "the track here is {:.0} mm below the table top: use an open grid",
                    -r.height
                )
            };
            if s.style == BenchStyle::OpenGrid || r.height < -0.5 {
                out.warnings.push(BenchWarning {
                    message,
                    at: r.at,
                    pieces: r.pieces.clone(),
                });
            }
            continue;
        }
        let module = out
            .modules
            .iter()
            .position(|m| r.at.cmpge(m.min).all() && r.at.cmple(m.max).all())
            .unwrap_or(0);
        out.parts.push(BenchPart {
            kind: BenchPartKind::Riser,
            module,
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
        });
    }

    // Roadbed with nothing under it.
    let riser_points: Vec<DVec2> = risers.iter().map(|r| r.at).collect();
    for p in out.parts.iter().filter(|p| p.kind == BenchPartKind::Roadbed) {
        let poly = Polygon::new(
            LineString::from(p.outline.iter().map(|v| (v.x, v.y)).collect::<Vec<_>>()),
            Vec::new(),
        );
        let held = riser_points
            .iter()
            .filter(|v| poly.contains(&Point::new(v.x, v.y)))
            .count();
        let on_table = s.style == BenchStyle::Table && p.z_bottom - z0 < s.min_riser;
        let name = &out.modules[p.module].name;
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
    out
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
    frame_top: f64,
) {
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

    // Legs in the corners and along the long sides.
    let ls = s.leg_size;
    let (u0, u1) = (fw + ls / 2.0, length - fw - ls / 2.0);
    let n = (((u1 - u0) / s.leg_spacing).ceil().max(1.0)) as usize;
    for k in 0..=n {
        let u = u0 + (u1 - u0) * k as f64 / n as f64;
        for v in [fw + ls / 2.0, width - fw - ls / 2.0] {
            let c = to_world(u, v);
            if legs.iter().any(|l| l.distance(c) < 2.0 * fw + ls + 10.0) {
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
