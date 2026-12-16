//! The 3D model of a layout: generated benchwork and track, built from the
//! drawing, and its export to glTF (.glb) and OBJ for other programs.
//!
//! The scene is in millimetres with Z up, like the layout. Exports convert
//! to each format's convention (see [`export`]).

pub mod export;

use geo::{LineString, Polygon, TriangulateEarcut};
use railcraft_core::glam::{DVec2, DVec3};
use railcraft_core::{
    BenchLayer, BenchPart, BenchPartKind, Benchwork, HeightReport, Layout, PieceGeometry, PlacedPiece,
};
use serde::{Deserialize, Serialize};

/// What a part of the model is; also what can be chosen for export.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ModelGroup {
    /// Beams, joists and legs.
    Frame,
    /// Table top.
    Top,
    Risers,
    Roadbed,
    /// Cork underlay.
    Trackbed,
    /// Track: ballast bed, sleepers and rails.
    Track,
}

impl ModelGroup {
    pub const ALL: [ModelGroup; 6] = [
        Self::Frame,
        Self::Top,
        Self::Risers,
        Self::Roadbed,
        Self::Trackbed,
        Self::Track,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Frame => "Frame",
            Self::Top => "Table top",
            Self::Risers => "Risers",
            Self::Roadbed => "Roadbed",
            Self::Trackbed => "Trackbed",
            Self::Track => "Track",
        }
    }

    /// The generated layer it comes from (none for track).
    pub fn bench_layer(self) -> Option<BenchLayer> {
        Some(match self {
            Self::Frame => BenchLayer::Frame,
            Self::Top => BenchLayer::Top,
            Self::Risers => BenchLayer::Risers,
            Self::Roadbed => BenchLayer::Roadbed,
            Self::Trackbed => BenchLayer::Trackbed,
            Self::Track => return None,
        })
    }

    fn of(kind: BenchPartKind) -> Self {
        match kind.layer() {
            BenchLayer::Frame => Self::Frame,
            BenchLayer::Top => Self::Top,
            BenchLayer::Risers => Self::Risers,
            BenchLayer::Roadbed => Self::Roadbed,
            BenchLayer::Trackbed => Self::Trackbed,
        }
    }
}

/// Triangles, three vertices each, with flat normals. Millimetres, Z up.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
}

impl Mesh {
    pub fn triangle_count(&self) -> usize {
        self.positions.len() / 3
    }

    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }

    /// A triangle, counter-clockwise seen from the side it faces.
    fn tri(&mut self, a: DVec3, b: DVec3, c: DVec3) {
        let n = (b - a).cross(c - a);
        if n.length_squared() < 1e-12 {
            return;
        }
        let n = n.normalize();
        for p in [a, b, c] {
            self.positions.push(p.as_vec3().to_array());
            self.normals.push(n.as_vec3().to_array());
        }
    }

    /// A triangle facing away from `inside`.
    fn tri_out(&mut self, a: DVec3, b: DVec3, c: DVec3, inside: DVec3) {
        let n = (b - a).cross(c - a);
        if n.dot((a + b + c) / 3.0 - inside) < 0.0 {
            self.tri(a, c, b);
        } else {
            self.tri(a, b, c);
        }
    }

    fn quad_out(&mut self, a: DVec3, b: DVec3, c: DVec3, d: DVec3, inside: DVec3) {
        self.tri_out(a, b, c, inside);
        self.tri_out(a, c, d, inside);
    }
}

/// One named, single-coloured part of the model.
#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    pub name: String,
    pub group: ModelGroup,
    /// sRGB.
    pub color: [u8; 3],
    pub metallic: bool,
    pub mesh: Mesh,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene {
    pub objects: Vec<Object>,
}

impl Scene {
    pub fn triangle_count(&self) -> usize {
        self.objects.iter().map(|o| o.mesh.triangle_count()).sum()
    }

    /// Smallest and largest corner, mm.
    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let mut it = self.objects.iter().flat_map(|o| &o.mesh.positions);
        let first = *it.next()?;
        Some(it.fold((first, first), |(lo, hi), p| {
            (
                [lo[0].min(p[0]), lo[1].min(p[1]), lo[2].min(p[2])],
                [hi[0].max(p[0]), hi[1].max(p[1]), hi[2].max(p[2])],
            )
        }))
    }
}

/// How a piece's track looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackLook {
    pub gauge: f64,
    /// Width of the sleepers or moulded bed.
    pub bed_width: f64,
    /// Has a moulded ballast bed.
    pub ballasted: bool,
    /// Lies on cork of this thickness (0: none).
    pub underlay: f64,
}

/// What to build the model from.
pub struct ModelInput<'a> {
    pub layout: &'a Layout,
    pub heights: &'a HeightReport,
    pub benchwork: &'a Benchwork,
    pub track: &'a dyn Fn(&PlacedPiece) -> TrackLook,
}

/// Build the model: `groups` chooses what goes in (empty: everything);
/// with `visible_only`, things on hidden layers are left out.
pub fn build(input: &ModelInput, groups: &[ModelGroup], visible_only: bool) -> Scene {
    let layout = input.layout;
    let wanted = |g: ModelGroup| {
        let chosen = groups.is_empty() || groups.contains(&g);
        let shown = !visible_only
            || g.bench_layer()
                .is_none_or(|l| layout.bench_layer(l).is_some_and(|l| l.visible));
        chosen && shown
    };
    let settings = &layout.benchwork;
    let z0 = if settings.enabled {
        settings.top_height
    } else {
        0.0
    };
    let mut scene = Scene::default();

    let mut counts: std::collections::HashMap<(usize, BenchPartKind), usize> = Default::default();
    for part in &input.benchwork.parts {
        let group = ModelGroup::of(part.kind);
        if !wanted(group) {
            continue;
        }
        let mut mesh = Mesh::default();
        board(&mut mesh, part);
        if mesh.is_empty() {
            continue;
        }
        let n = counts.entry((part.module, part.kind)).or_default();
        *n += 1;
        let module = input
            .benchwork
            .modules
            .get(part.module)
            .map_or("", |m| m.name.as_str());
        scene.objects.push(Object {
            name: format!("{module} {} {n}", part.kind.name()),
            group,
            color: wood(part.kind),
            metallic: false,
            mesh,
        });
    }

    if wanted(ModelGroup::Track) {
        for piece in &layout.pieces {
            if visible_only && !layout.is_visible(piece.layer) {
                continue;
            }
            let look = (input.track)(piece);
            let base = z0 + look.underlay;
            let parts = track_piece(piece, input.heights, &look, base);
            let article = piece
                .article
                .split_once('/')
                .map_or(piece.article.as_str(), |(_, a)| a);
            for (what, color, metallic, mesh) in parts {
                if !mesh.is_empty() {
                    scene.objects.push(Object {
                        name: format!("Piece {} {article} {what}", piece.id.0),
                        group: ModelGroup::Track,
                        color,
                        metallic,
                        mesh,
                    });
                }
            }
        }
    }
    scene
}

fn wood(kind: BenchPartKind) -> [u8; 3] {
    match kind {
        BenchPartKind::Top => [206, 182, 142],
        BenchPartKind::Roadbed => [218, 194, 152],
        BenchPartKind::Trackbed => [168, 118, 78],
        BenchPartKind::Leg => [176, 138, 92],
        _ => [194, 158, 108],
    }
}

/// Make a ring counter-clockwise (or clockwise for a hole), together with
/// its heights.
fn oriented(ring: &[DVec2], tops: &[f64], ccw: bool) -> (Vec<DVec2>, Vec<f64>) {
    let area: f64 = (0..ring.len())
        .map(|i| ring[i].perp_dot(ring[(i + 1) % ring.len()]))
        .sum();
    let (mut r, mut t) = (ring.to_vec(), tops.to_vec());
    if (area > 0.0) != ccw {
        r.reverse();
        t.reverse();
    }
    (r, t)
}

/// A board: its outline extruded between its bottom and top, the top
/// following the per-point heights when it has them.
fn board(mesh: &mut Mesh, part: &BenchPart) {
    if part.outline.len() < 3 {
        return;
    }
    let sloped = part.outline_top.len() == part.outline.len();
    let flat = |r: &[DVec2]| vec![part.z_top; r.len()];
    let (outline, outline_top) = oriented(
        &part.outline,
        &if sloped {
            part.outline_top.clone()
        } else {
            flat(&part.outline)
        },
        true,
    );
    let holes: Vec<(Vec<DVec2>, Vec<f64>)> = part
        .holes
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let tops = part
                .holes_top
                .get(i)
                .filter(|t| sloped && t.len() == h.len())
                .cloned()
                .unwrap_or_else(|| flat(h));
            oriented(h, &tops, false)
        })
        .collect();
    let bottom_of = |top: f64| {
        if sloped {
            top - part.thickness
        } else {
            part.z_bottom
        }
    };

    // Top and bottom faces.
    let ring = |r: &[DVec2]| {
        let mut pts: Vec<(f64, f64)> = r.iter().map(|p| (p.x, p.y)).collect();
        pts.push(pts[0]);
        LineString::from(pts)
    };
    let polygon = Polygon::new(ring(&outline), holes.iter().map(|(h, _)| ring(h)).collect());
    let tri = polygon.earcut_triangulation();
    let tops: Vec<f64> = outline_top
        .iter()
        .chain(holes.iter().flat_map(|(_, t)| t))
        .copied()
        .collect();
    if tri.vertices.len() != tops.len() {
        return;
    }
    let at = |i: usize, z: f64| DVec3::new(tri.vertices[i][0], tri.vertices[i][1], z);
    for t in tri.triangle_indices.chunks(3) {
        let (a, b, c) = (t[0], t[1], t[2]);
        let up = (at(b, 0.0) - at(a, 0.0)).cross(at(c, 0.0) - at(a, 0.0)).z > 0.0;
        let (b, c) = if up { (b, c) } else { (c, b) };
        mesh.tri(at(a, tops[a]), at(b, tops[b]), at(c, tops[c]));
        let (ba, bb, bc) = (bottom_of(tops[a]), bottom_of(tops[b]), bottom_of(tops[c]));
        mesh.tri(at(a, ba), at(c, bc), at(b, bb));
    }

    // Sides: counter-clockwise outline and clockwise holes both face out
    // to the right of each edge.
    for (r, t) in std::iter::once((&outline, &outline_top)).chain(holes.iter().map(|(h, t)| (h, t))) {
        for i in 0..r.len() {
            let j = (i + 1) % r.len();
            let (a, b) = (r[i], r[j]);
            let a0 = DVec3::new(a.x, a.y, bottom_of(t[i]));
            let b0 = DVec3::new(b.x, b.y, bottom_of(t[j]));
            let a1 = DVec3::new(a.x, a.y, t[i]);
            let b1 = DVec3::new(b.x, b.y, t[j]);
            mesh.tri(a0, b0, b1);
            mesh.tri(a0, b1, a1);
        }
    }
}

/// A route through a piece, sampled, with the height of the track base.
fn routes(piece: &PlacedPiece, heights: &HeightReport) -> Vec<Vec<(DVec2, f64)>> {
    let local = piece.geometry.connectors();
    let hs = heights.connector_heights.get(&piece.id);
    let height_of = |pos: DVec2| {
        let i = local.iter().position(|c| c.pos.distance(pos) < 1e-6)?;
        hs.and_then(|h| h.get(i)).copied()
    };
    piece
        .geometry
        .paths()
        .iter()
        .map(|path| {
            let h0 = height_of(path.start.pos).unwrap_or(0.0);
            let h1 = height_of(path.end().pos).unwrap_or(h0);
            let pts: Vec<DVec2> = path
                .points(4.0)
                .iter()
                .map(|&p| piece.pose.transform_point(p))
                .collect();
            let total: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
            let mut run = 0.0;
            pts.iter()
                .enumerate()
                .map(|(i, &p)| {
                    if i > 0 {
                        run += p.distance(pts[i - 1]);
                    }
                    let t = if total > 0.0 { run / total } else { 0.0 };
                    (p, h0 + (h1 - h0) * t)
                })
                .collect()
        })
        .collect()
}

/// Sweep a convex profile (across, up) along a route, closing both ends.
fn sweep(mesh: &mut Mesh, route: &[(DVec2, f64)], base: f64, profile: &[(f64, f64)]) {
    let n = route.len();
    if n < 2 || profile.len() < 3 {
        return;
    }
    let tangent = |i: usize| {
        let (a, b) = (route[i.saturating_sub(1)].0, route[(i + 1).min(n - 1)].0);
        (b - a).normalize_or_zero()
    };
    let centre = profile.iter().fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.1));
    let centre = (centre.0 / profile.len() as f64, centre.1 / profile.len() as f64);
    let station = |i: usize| -> (Vec<DVec3>, DVec3) {
        let (p, h) = route[i];
        let side = tangent(i).perp();
        let at = |(u, w): (f64, f64)| {
            let q = p + side * u;
            DVec3::new(q.x, q.y, base + h + w)
        };
        (profile.iter().map(|&q| at(q)).collect(), at(centre))
    };
    let mut prev = station(0);
    // Start cap.
    for k in 1..profile.len() - 1 {
        let inside = prev.1 + tangent(0).extend(0.0);
        mesh.tri_out(prev.0[0], prev.0[k], prev.0[k + 1], inside);
    }
    for i in 1..n {
        let next = station(i);
        let inside = (prev.1 + next.1) / 2.0;
        for k in 0..profile.len() {
            let l = (k + 1) % profile.len();
            mesh.quad_out(prev.0[k], prev.0[l], next.0[l], next.0[k], inside);
        }
        prev = next;
    }
    for k in 1..profile.len() - 1 {
        let inside = prev.1 - tangent(n - 1).extend(0.0);
        mesh.tri_out(prev.0[0], prev.0[k], prev.0[k + 1], inside);
    }
}

/// Ballast bed, sleepers and rails of one piece.
fn track_piece(
    piece: &PlacedPiece,
    heights: &HeightReport,
    look: &TrackLook,
    base: f64,
) -> Vec<(&'static str, [u8; 3], bool, Mesh)> {
    let g = look.gauge;
    let bed_h = if look.ballasted { 0.45 * g } else { 0.0 };
    let (sleeper_len, sleeper_w, sleeper_h) = (1.75 * g, 0.16 * g, 0.1 * g);
    let spacing = 0.55 * g;
    let (rail_w, rail_h) = (0.07 * g, 0.15 * g);
    let sleeper_z = if look.ballasted {
        bed_h - 0.6 * sleeper_h
    } else {
        0.0
    };
    let rail_z = sleeper_z + sleeper_h;

    let (mut bed, mut sleepers, mut rails) = (Mesh::default(), Mesh::default(), Mesh::default());
    let switchwork = matches!(
        piece.geometry,
        PieceGeometry::Turnout { .. } | PieceGeometry::Crossing { .. }
    );
    for (r, route) in routes(piece, heights).iter().enumerate() {
        if look.ballasted && (r == 0 || switchwork) {
            let (w, top) = (look.bed_width / 2.0, look.bed_width * 0.36);
            sweep(
                &mut bed,
                route,
                base,
                &[(-w, 0.0), (w, 0.0), (top, bed_h), (-top, bed_h)],
            );
        }
        // Sleepers at even spacing along the route.
        let mut next = spacing / 2.0;
        let mut run = 0.0;
        for w in route.windows(2) {
            let ((a, ha), (b, hb)) = (w[0], w[1]);
            let len = a.distance(b);
            while len > 0.0 && run + len >= next {
                let t = (next - run) / len;
                let (p, h) = (a.lerp(b, t), ha + (hb - ha) * t);
                let d = (b - a) / len * (sleeper_w / 2.0);
                let half = sleeper_len / 2.0;
                let z = base + h + sleeper_z;
                sweep(
                    &mut sleepers,
                    &[(p - d, h), (p + d, h)],
                    z - h,
                    &[(-half, 0.0), (half, 0.0), (half, sleeper_h), (-half, sleeper_h)],
                );
                next += spacing;
            }
            run += len;
        }
        for side in [-1.0, 1.0] {
            let inner = side * g / 2.0;
            let outer = side * (g / 2.0 + rail_w);
            let (u0, u1) = (inner.min(outer), inner.max(outer));
            sweep(
                &mut rails,
                route,
                base,
                &[
                    (u0, rail_z),
                    (u1, rail_z),
                    (u1, rail_z + rail_h),
                    (u0, rail_z + rail_h),
                ],
            );
        }
    }
    let sleeper_color = if look.ballasted {
        [86, 78, 70]
    } else {
        [74, 56, 44]
    };
    vec![
        ("bed", [128, 124, 118], false, bed),
        ("sleepers", sleeper_color, false, sleepers),
        ("rails", [178, 180, 186], true, rails),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use railcraft_core::{BenchworkSettings, Pose, TrackInfo, benchwork, heights};

    pub(crate) fn sample() -> (Layout, HeightReport, Benchwork) {
        let mut layout = Layout::new("t");
        for i in 0..4 {
            layout.add_piece(
                "c/24188",
                PieceGeometry::Straight { length: 188.3 },
                Pose::new(i as f64 * 188.3, 0.0, 0.0),
            );
        }
        let (first, last) = (layout.pieces[0].id, layout.pieces[3].id);
        layout.piece_mut(first).unwrap().height = Some(0.0);
        layout.piece_mut(last).unwrap().height = Some(40.0);
        layout.benchwork = BenchworkSettings {
            enabled: true,
            style: railcraft_core::BenchStyle::OpenGrid,
            ..Default::default()
        };
        layout.sync_bench_layers();
        let report = heights::solve(&layout);
        let bench = benchwork::generate(&layout, &report, &layout.benchwork, &|_| TrackInfo {
            bed_width: 40.0,
            ballasted: true,
        });
        (layout, report, bench)
    }

    pub(crate) fn look(_: &PlacedPiece) -> TrackLook {
        TrackLook {
            gauge: 16.5,
            bed_width: 40.0,
            ballasted: true,
            underlay: 0.0,
        }
    }

    #[test]
    fn builds_benchwork_and_track() {
        let (layout, report, bench) = sample();
        let input = ModelInput {
            layout: &layout,
            heights: &report,
            benchwork: &bench,
            track: &look,
        };
        let scene = build(&input, &[], true);
        for g in [
            ModelGroup::Frame,
            ModelGroup::Roadbed,
            ModelGroup::Risers,
            ModelGroup::Track,
        ] {
            assert!(scene.objects.iter().any(|o| o.group == g), "{g:?}");
        }
        let (lo, hi) = scene.bounds().unwrap();
        assert!(lo[2].abs() < 0.01, "legs stand on the floor");
        assert!(
            hi[2] > 1040.0 && hi[2] < 1060.0,
            "rails at 1000 + 40 mm + track: {}",
            hi[2]
        );

        // Only the track; and hidden layers stay out.
        let track = build(&input, &[ModelGroup::Track], true);
        assert!(track.objects.iter().all(|o| o.group == ModelGroup::Track));
        let mut hidden = layout.clone();
        let frame = hidden.bench_layer(BenchLayer::Frame).unwrap().id;
        hidden.layer_mut(frame).unwrap().visible = false;
        let input = ModelInput {
            layout: &hidden,
            ..input
        };
        assert!(
            build(&input, &[], true)
                .objects
                .iter()
                .all(|o| o.group != ModelGroup::Frame)
        );
        assert!(
            build(&input, &[], false)
                .objects
                .iter()
                .any(|o| o.group == ModelGroup::Frame)
        );
    }

    #[test]
    fn boards_are_closed_and_face_out() {
        let (layout, report, bench) = sample();
        let input = ModelInput {
            layout: &layout,
            heights: &report,
            benchwork: &bench,
            track: &look,
        };
        // A closed surface with outward normals encloses a positive volume.
        for o in build(&input, &[ModelGroup::Frame, ModelGroup::Roadbed], true).objects {
            let p = &o.mesh.positions;
            let volume: f64 = p
                .chunks(3)
                .map(|t| {
                    let [a, b, c] =
                        [t[0], t[1], t[2]].map(|v| DVec3::new(v[0] as f64, v[1] as f64, v[2] as f64));
                    a.dot(b.cross(c)) / 6.0
                })
                .sum();
            assert!(volume > 0.0, "{} has volume {volume}", o.name);
        }
    }
}
