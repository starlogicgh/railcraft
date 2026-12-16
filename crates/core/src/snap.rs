use crate::geometry::{Connector, PieceGeometry, Pose, normalize_angle};
use crate::layout::{Layout, PieceId};
use glam::DVec2;
use std::f64::consts::PI;

/// Distance (mm) below which two connectors count as joined.
pub const JOIN_TOLERANCE: f64 = 0.5;

/// Compute the pose for a piece so that its local connector `local`
/// joins `target` (an outward-facing connector on the layout).
pub fn pose_for_connection(local: Connector, target: Connector) -> Pose {
    // The joined connectors face each other.
    let heading = normalize_angle(target.heading + PI - local.heading);
    let pos = target.pos - DVec2::from_angle(heading).rotate(local.pos);
    Pose { pos, heading }
}

/// Connectors on the layout that no other piece is attached to.
pub fn free_connectors(layout: &Layout) -> Vec<(PieceId, usize, Connector)> {
    let all: Vec<(PieceId, usize, Connector)> = layout
        .pieces
        .iter()
        .flat_map(|p| {
            p.world_connectors()
                .into_iter()
                .enumerate()
                .map(move |(i, c)| (p.id, i, c))
        })
        .collect();

    all.iter()
        .filter(|(id, _, c)| {
            !all.iter()
                .any(|(other, _, o)| other != id && o.pos.distance(c.pos) < JOIN_TOLERANCE)
        })
        .copied()
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapCandidate {
    /// Where the dragged piece should be placed.
    pub pose: Pose,
    pub target_piece: PieceId,
    pub target_connector: usize,
    pub distance: f64,
}

/// Find the best snap for a piece being dragged at `pose`.
///
/// Every connector of the dragged piece is checked against every free
/// connector on the layout; the closest pair within `radius` wins.
pub fn find_snap(
    layout: &Layout,
    geometry: &PieceGeometry,
    pose: Pose,
    radius: f64,
    ignore: Option<PieceId>,
) -> Option<SnapCandidate> {
    let free = free_connectors(layout);
    let mut best: Option<SnapCandidate> = None;

    for local in geometry.connectors() {
        let world = pose.transform(local);
        for &(piece, idx, target) in &free {
            if Some(piece) == ignore {
                continue;
            }
            let distance = world.pos.distance(target.pos);
            if distance <= radius && best.is_none_or(|b| distance < b.distance) {
                best = Some(SnapCandidate {
                    pose: pose_for_connection(local, target),
                    target_piece: piece,
                    target_connector: idx,
                    distance,
                });
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straights_join_end_to_end() {
        let mut layout = Layout::new("test");
        let straight = PieceGeometry::Straight { length: 100.0 };
        layout.add_piece("s", straight.clone(), Pose::IDENTITY);

        let snap = find_snap(&layout, &straight, Pose::new(103.0, 2.0, 0.1), 10.0, None).unwrap();
        assert!(snap.pose.pos.distance(DVec2::new(100.0, 0.0)) < 1e-9);
        assert!(snap.pose.heading.abs() < 1e-9);
    }

    #[test]
    fn twelve_30_degree_curves_close_a_circle() {
        let mut layout = Layout::new("circle");
        let curve = PieceGeometry::Curve {
            radius: 360.0,
            angle: PI / 6.0,
        };
        let mut pose = Pose::IDENTITY;
        for _ in 0..12 {
            let id = layout.add_piece("c", curve.clone(), pose);
            let end = layout.piece(id).unwrap().world_connectors()[1];
            pose = pose_for_connection(curve.connectors()[0], end);
        }
        // The next piece would sit exactly where the first one started.
        assert!(pose.pos.length() < 1e-6, "circle did not close: {:?}", pose);
        assert!(free_connectors(&layout).is_empty());
    }
}
