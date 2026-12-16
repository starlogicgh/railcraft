//! Track heights: pieces with a hard-set height pin the track there; every
//! other piece gets its height from the track around it.
//!
//! The track is a graph: each connector is a node, joined connectors are the
//! same node, and every route through a piece is an edge as long as the route.
//! Pinned pieces fix their nodes. Every free node takes the length-weighted
//! average of its neighbours, which gives an even ramp between two pinned
//! pieces and a level run beyond the last pinned piece on a side. Track with
//! no pinned piece at all stays at height 0.

use crate::layout::{Layout, PieceId, distance_to_segment};
use crate::snap::JOIN_TOLERANCE;
use glam::DVec2;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub enum HeightConflict {
    /// A route through the piece is steeper than the maximum grade.
    TooSteep { piece: PieceId, grade_percent: f64 },
    /// Two pieces with hard-set heights are joined at different heights.
    Step { a: PieceId, b: PieceId, difference: f64 },
    /// Two tracks cross with less vertical clearance than the minimum.
    Clearance {
        a: PieceId,
        b: PieceId,
        at: DVec2,
        separation: f64,
    },
}

impl HeightConflict {
    pub fn pieces(&self) -> Vec<PieceId> {
        match *self {
            HeightConflict::TooSteep { piece, .. } => vec![piece],
            HeightConflict::Step { a, b, .. } | HeightConflict::Clearance { a, b, .. } => vec![a, b],
        }
    }

    pub fn message(&self) -> String {
        match *self {
            HeightConflict::TooSteep { piece, grade_percent } => {
                format!("Piece {} has a {grade_percent:.1}% grade", piece.0)
            }
            HeightConflict::Step { a, b, difference } => format!(
                "Pieces {} and {} have fixed heights {difference:.1} mm apart but are joined",
                a.0, b.0
            ),
            HeightConflict::Clearance { a, b, separation, .. } => format!(
                "Pieces {} and {} cross only {separation:.1} mm apart in height",
                a.0, b.0
            ),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HeightReport {
    /// Height of every connector of every piece, in connector order.
    pub connector_heights: HashMap<PieceId, Vec<f64>>,
    /// Steepest route through each piece, percent.
    pub grades: HashMap<PieceId, f64>,
    pub conflicts: Vec<HeightConflict>,
}

impl HeightReport {
    /// Average height of a piece, for colouring.
    pub fn piece_height(&self, id: PieceId) -> f64 {
        match self.connector_heights.get(&id) {
            Some(h) if !h.is_empty() => h.iter().sum::<f64>() / h.len() as f64,
            _ => 0.0,
        }
    }

    pub fn range(&self) -> (f64, f64) {
        self.connector_heights
            .values()
            .flatten()
            .fold(None, |acc: Option<(f64, f64)>, &h| match acc {
                None => Some((h, h)),
                Some((lo, hi)) => Some((lo.min(h), hi.max(h))),
            })
            .unwrap_or((0.0, 0.0))
    }

    pub fn in_conflict(&self, id: PieceId) -> bool {
        self.conflicts.iter().any(|c| c.pieces().contains(&id))
    }
}

struct Graph {
    /// Node of each (piece index, connector index).
    node_of: Vec<Vec<usize>>,
    nodes: usize,
    /// (node a, node b, length) per route, and the piece index it belongs to.
    edges: Vec<(usize, usize, f64, usize)>,
}

fn build_graph(layout: &Layout) -> Graph {
    let mut positions: Vec<DVec2> = Vec::new();
    let mut node_of = Vec::with_capacity(layout.pieces.len());
    for piece in &layout.pieces {
        let nodes = piece
            .world_connectors()
            .iter()
            .map(|c| {
                // Joined connectors share a node.
                match positions.iter().position(|p| p.distance(c.pos) < JOIN_TOLERANCE) {
                    Some(n) => n,
                    None => {
                        positions.push(c.pos);
                        positions.len() - 1
                    }
                }
            })
            .collect::<Vec<_>>();
        node_of.push(nodes);
    }

    let mut edges = Vec::new();
    for (pi, piece) in layout.pieces.iter().enumerate() {
        let local = piece.geometry.connectors();
        let find = |pos: DVec2| local.iter().position(|c| c.pos.distance(pos) < 1e-6);
        for path in piece.geometry.paths() {
            let (Some(a), Some(b)) = (find(path.start.pos), find(path.end().pos)) else {
                continue;
            };
            let length: f64 = path.segments.iter().map(|s| s.length()).sum();
            if length > 0.0 {
                edges.push((node_of[pi][a], node_of[pi][b], length, pi));
            }
        }
    }
    Graph {
        node_of,
        nodes: positions.len(),
        edges,
    }
}

/// Solve the heights of every piece and check them against the layout's rules.
pub fn solve(layout: &Layout) -> HeightReport {
    let graph = build_graph(layout);
    let mut conflicts = Vec::new();

    // Pin nodes of pieces with a hard-set height.
    let mut pinned: Vec<Option<(f64, PieceId)>> = vec![None; graph.nodes];
    for (pi, piece) in layout.pieces.iter().enumerate() {
        let Some(h) = piece.height else { continue };
        for &n in &graph.node_of[pi] {
            match pinned[n] {
                Some((other, other_piece)) if (other - h).abs() > 0.05 => {
                    conflicts.push(HeightConflict::Step {
                        a: other_piece,
                        b: piece.id,
                        difference: (other - h).abs(),
                    });
                }
                Some(_) => {}
                None => pinned[n] = Some((h, piece.id)),
            }
        }
    }

    let heights = solve_laplace(&graph, &pinned);

    let mut report = HeightReport::default();
    for (pi, piece) in layout.pieces.iter().enumerate() {
        report
            .connector_heights
            .insert(piece.id, graph.node_of[pi].iter().map(|&n| heights[n]).collect());
    }
    for &(a, b, length, pi) in &graph.edges {
        let grade = (heights[a] - heights[b]).abs() / length * 100.0;
        let id = layout.pieces[pi].id;
        let g = report.grades.entry(id).or_insert(0.0);
        *g = g.max(grade);
    }
    let max = layout.height_rules.max_grade_percent;
    for piece in &layout.pieces {
        let g = report.grades.get(&piece.id).copied().unwrap_or(0.0);
        if g > max + 1e-6 {
            conflicts.push(HeightConflict::TooSteep {
                piece: piece.id,
                grade_percent: g,
            });
        }
    }
    conflicts.extend(clearance_conflicts(layout, &report));
    report.conflicts = conflicts;
    report
}

/// Free nodes: sum over neighbours of w * (h - h_n) = 0 with w = 1 / length.
/// Solved per connected component with conjugate gradients; components
/// without a pinned node stay at 0.
fn solve_laplace(graph: &Graph, pinned: &[Option<(f64, PieceId)>]) -> Vec<f64> {
    let n = graph.nodes;
    let mut h: Vec<f64> = pinned.iter().map(|p| p.map_or(0.0, |(v, _)| v)).collect();
    let mut adjacency: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
    for &(a, b, length, _) in &graph.edges {
        if a != b {
            adjacency[a].push((b, 1.0 / length));
            adjacency[b].push((a, 1.0 / length));
        }
    }

    // Free nodes that are connected to at least one pinned node.
    let mut anchored = vec![false; n];
    let mut stack: Vec<usize> = (0..n).filter(|&i| pinned[i].is_some()).collect();
    for &i in &stack {
        anchored[i] = true;
    }
    while let Some(i) = stack.pop() {
        for &(j, _) in &adjacency[i] {
            if !anchored[j] {
                anchored[j] = true;
                stack.push(j);
            }
        }
    }
    let free: Vec<usize> = (0..n).filter(|&i| pinned[i].is_none() && anchored[i]).collect();
    if free.is_empty() {
        return h;
    }
    let mut index = vec![usize::MAX; n];
    for (k, &i) in free.iter().enumerate() {
        index[i] = k;
    }

    // A x = b, A = weighted Laplacian restricted to free nodes.
    let apply = |x: &[f64]| -> Vec<f64> {
        free.iter()
            .map(|&i| {
                adjacency[i].iter().fold(0.0, |acc, &(j, w)| {
                    let xj = if index[j] != usize::MAX { x[index[j]] } else { 0.0 };
                    acc + w * (x[index[i]] - xj)
                })
            })
            .collect()
    };
    let b: Vec<f64> = free
        .iter()
        .map(|&i| {
            adjacency[i]
                .iter()
                .filter(|&&(j, _)| index[j] == usize::MAX)
                .map(|&(j, w)| w * h[j])
                .sum()
        })
        .collect();

    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let mut x = vec![0.0; free.len()];
    let mut r = b.clone();
    let mut p = r.clone();
    let mut rr = dot(&r, &r);
    let scale = dot(&b, &b).max(1e-12);
    for _ in 0..free.len() * 2 + 10 {
        if rr <= 1e-20 * scale {
            break;
        }
        let ap = apply(&p);
        let alpha = rr / dot(&p, &ap);
        for k in 0..x.len() {
            x[k] += alpha * p[k];
            r[k] -= alpha * ap[k];
        }
        let rr_new = dot(&r, &r);
        let beta = rr_new / rr;
        for k in 0..p.len() {
            p[k] = r[k] + beta * p[k];
        }
        rr = rr_new;
    }
    for (k, &i) in free.iter().enumerate() {
        h[i] = x[k];
    }
    h
}

/// Pairs of pieces whose routes cross in plan with too little height between them.
fn clearance_conflicts(layout: &Layout, report: &HeightReport) -> Vec<HeightConflict> {
    // Height along each route: linear from its start connector to its end.
    struct Route {
        piece: usize,
        points: Vec<DVec2>,
        /// Height at each point.
        z: Vec<f64>,
        min: DVec2,
        max: DVec2,
    }
    let mut routes = Vec::new();
    for (pi, piece) in layout.pieces.iter().enumerate() {
        let local = piece.geometry.connectors();
        let heights = &report.connector_heights[&piece.id];
        for path in piece.geometry.paths() {
            let find = |pos: DVec2| local.iter().position(|c| c.pos.distance(pos) < 1e-6);
            let (za, zb) = match (find(path.start.pos), find(path.end().pos)) {
                (Some(a), Some(b)) => (heights[a], heights[b]),
                _ => continue,
            };
            let points: Vec<DVec2> = path
                .points(10.0)
                .into_iter()
                .map(|q| piece.pose.transform_point(q))
                .collect();
            let total: f64 = points
                .windows(2)
                .map(|w| w[0].distance(w[1]))
                .sum::<f64>()
                .max(1e-9);
            let mut run = 0.0;
            let mut z = vec![za];
            for w in points.windows(2) {
                run += w[0].distance(w[1]);
                z.push(za + (zb - za) * run / total);
            }
            let min = points.iter().fold(DVec2::splat(f64::INFINITY), |m, p| m.min(*p));
            let max = points
                .iter()
                .fold(DVec2::splat(f64::NEG_INFINITY), |m, p| m.max(*p));
            routes.push(Route {
                piece: pi,
                points,
                z,
                min,
                max,
            });
        }
    }

    let joined = |a: usize, b: usize| {
        let ca = layout.pieces[a].world_connectors();
        let cb = layout.pieces[b].world_connectors();
        ca.iter()
            .any(|x| cb.iter().any(|y| x.pos.distance(y.pos) < JOIN_TOLERANCE))
    };

    let min_clearance = layout.height_rules.min_clearance;
    let mut out: Vec<HeightConflict> = Vec::new();
    for i in 0..routes.len() {
        for j in i + 1..routes.len() {
            let (ra, rb) = (&routes[i], &routes[j]);
            if ra.piece == rb.piece
                || ra.max.x < rb.min.x
                || rb.max.x < ra.min.x
                || ra.max.y < rb.min.y
                || rb.max.y < ra.min.y
                || joined(ra.piece, rb.piece)
            {
                continue;
            }
            let (a, b) = (layout.pieces[ra.piece].id, layout.pieces[rb.piece].id);
            if out
                .iter()
                .any(|c| matches!(c, HeightConflict::Clearance { a: x, b: y, .. } if (*x, *y) == (a, b)))
            {
                continue;
            }
            'search: for s in 0..ra.points.len() - 1 {
                for t in 0..rb.points.len() - 1 {
                    if let Some((u, v)) =
                        segment_intersection(ra.points[s], ra.points[s + 1], rb.points[t], rb.points[t + 1])
                    {
                        let za = ra.z[s] + (ra.z[s + 1] - ra.z[s]) * u;
                        let zb = rb.z[t] + (rb.z[t + 1] - rb.z[t]) * v;
                        let separation = (za - zb).abs();
                        if separation < min_clearance {
                            out.push(HeightConflict::Clearance {
                                a,
                                b,
                                at: ra.points[s].lerp(ra.points[s + 1], u),
                                separation,
                            });
                        }
                        break 'search;
                    }
                }
            }
        }
    }
    out
}

/// Where segments p1-p2 and q1-q2 cross, as fractions along each.
fn segment_intersection(p1: DVec2, p2: DVec2, q1: DVec2, q2: DVec2) -> Option<(f64, f64)> {
    let r = p2 - p1;
    let s = q2 - q1;
    let denom = r.perp_dot(s);
    if denom.abs() < 1e-12 {
        // Parallel: only a problem if they overlap, i.e. lie on each other.
        let overlap = distance_to_segment(q1, p1, p2) < 1e-3 || distance_to_segment(q2, p1, p2) < 1e-3;
        return overlap.then_some((0.5, 0.5));
    }
    let d = q1 - p1;
    let u = d.perp_dot(s) / denom;
    let v = d.perp_dot(r) / denom;
    ((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)).then_some((u, v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{PieceGeometry, Pose};
    use crate::snap::pose_for_connection;

    /// A straight line of `n` 100 mm pieces from the origin.
    fn line(n: usize) -> (Layout, Vec<PieceId>) {
        let mut layout = Layout::new("t");
        let g = PieceGeometry::Straight { length: 100.0 };
        let mut ids = Vec::new();
        let mut pose = Pose::IDENTITY;
        for _ in 0..n {
            let id = layout.add_piece("s", g.clone(), pose);
            let end = layout.piece(id).unwrap().world_connectors()[1];
            pose = pose_for_connection(g.connectors()[0], end);
            ids.push(id);
        }
        (layout, ids)
    }

    #[test]
    fn unpinned_track_is_level_at_zero() {
        let (layout, ids) = line(3);
        let r = solve(&layout);
        assert_eq!(r.connector_heights[&ids[1]], vec![0.0, 0.0]);
        assert!(r.conflicts.is_empty());
    }

    #[test]
    fn one_pinned_piece_lifts_its_whole_side() {
        let (mut layout, ids) = line(4);
        layout.piece_mut(ids[1]).unwrap().height = Some(50.0);
        let r = solve(&layout);
        for id in &ids {
            assert!(r.connector_heights[id].iter().all(|&h| (h - 50.0).abs() < 1e-6));
        }
    }

    #[test]
    fn ramp_between_two_pinned_pieces() {
        let (mut layout, ids) = line(6);
        layout.height_rules.max_grade_percent = 100.0;
        layout.piece_mut(ids[0]).unwrap().height = Some(0.0);
        layout.piece_mut(ids[5]).unwrap().height = Some(40.0);
        let r = solve(&layout);
        // Joints between pieces 0..5 are at x = 100..500; 0 at 100, 40 at 500.
        let h = &r.connector_heights;
        assert!((h[&ids[1]][1] - 10.0).abs() < 1e-6, "{:?}", h[&ids[1]]);
        assert!((h[&ids[3]][1] - 30.0).abs() < 1e-6);
        assert!((r.grades[&ids[2]] - 10.0).abs() < 1e-6);
        assert_eq!(r.grades[&ids[0]], 0.0);
    }

    #[test]
    fn steep_ramp_is_reported() {
        let (mut layout, ids) = line(3);
        layout.piece_mut(ids[0]).unwrap().height = Some(0.0);
        layout.piece_mut(ids[2]).unwrap().height = Some(10.0);
        let r = solve(&layout);
        // 10 mm over one 100 mm piece is 10%.
        assert!(
            r.conflicts
                .iter()
                .any(|c| matches!(c, HeightConflict::TooSteep { piece, .. } if *piece == ids[1]))
        );
    }

    #[test]
    fn joined_pinned_pieces_at_different_heights_conflict() {
        let (mut layout, ids) = line(2);
        layout.piece_mut(ids[0]).unwrap().height = Some(0.0);
        layout.piece_mut(ids[1]).unwrap().height = Some(20.0);
        let r = solve(&layout);
        assert!(
            r.conflicts
                .iter()
                .any(|c| matches!(c, HeightConflict::Step { .. }))
        );
    }

    #[test]
    fn crossing_tracks_need_clearance() {
        let mut layout = Layout::new("t");
        let g = PieceGeometry::Straight { length: 200.0 };
        let a = layout.add_piece("a", g.clone(), Pose::new(-100.0, 0.0, 0.0));
        let b = layout.add_piece("b", g, Pose::new(0.0, -100.0, std::f64::consts::FRAC_PI_2));
        let r = solve(&layout);
        assert!(
            r.conflicts
                .iter()
                .any(|c| matches!(c, HeightConflict::Clearance { .. }))
        );

        layout.piece_mut(a).unwrap().height = Some(0.0);
        layout.piece_mut(b).unwrap().height = Some(100.0);
        let r = solve(&layout);
        assert!(r.conflicts.is_empty(), "{:?}", r.conflicts);
    }
}
