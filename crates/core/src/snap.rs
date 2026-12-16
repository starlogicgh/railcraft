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

/// Add a piece with its connector `by` joined to the open track end
/// `target`. Returns `None` (and adds nothing) if `target` is not an open
/// end or the piece has no connector `by`.
pub fn attach_piece(
    layout: &mut Layout,
    article: impl Into<String>,
    geometry: PieceGeometry,
    by: usize,
    target: (PieceId, usize),
) -> Option<PieceId> {
    let local = *geometry.connectors().get(by)?;
    let (_, _, end) = free_connectors(layout)
        .into_iter()
        .find(|&(id, idx, _)| (id, idx) == target)?;
    let pose = pose_for_connection(local, end);
    Some(layout.add_piece(article, geometry, pose))
}

/// The connector of another piece joined to `connector` of `piece`, if any.
pub fn joined_to(layout: &Layout, piece: PieceId, connector: usize) -> Option<(PieceId, usize)> {
    let c = *layout.piece(piece)?.world_connectors().get(connector)?;
    layout.pieces.iter().filter(|p| p.id != piece).find_map(|p| {
        p.world_connectors()
            .iter()
            .position(|o| o.pos.distance(c.pos) < JOIN_TOLERANCE)
            .map(|i| (p.id, i))
    })
}

/// Re-attach a piece by its next connector, at the same place.
///
/// The piece stays joined where it was (at its first connector that touches
/// another piece, or at connector 0 if it is on its own), but is turned so
/// that the following connector sits there. For a curve this swaps left and
/// right; for a turnout it cycles through its ends.
pub fn flip_piece(layout: &mut Layout, id: PieceId) -> bool {
    let Some(piece) = layout.piece(id) else {
        return false;
    };
    let world = piece.world_connectors();
    let local = piece.geometry.connectors();
    let others: Vec<Connector> = layout
        .pieces
        .iter()
        .filter(|p| p.id != id)
        .flat_map(|p| p.world_connectors())
        .collect();
    let anchor = world
        .iter()
        .position(|c| others.iter().any(|o| o.pos.distance(c.pos) < JOIN_TOLERANCE))
        .unwrap_or(0);
    let next = (anchor + 1) % local.len();
    // The neighbour's connector faces the opposite way to ours.
    let pose = pose_for_connection(local[next], world[anchor].reversed());
    match layout.piece_mut(id) {
        Some(p) => {
            p.pose = pose;
            true
        }
        None => false,
    }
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

    #[test]
    fn flipping_a_curve_turns_it_the_other_way() {
        let mut layout = Layout::new("flip");
        let straight = PieceGeometry::Straight { length: 100.0 };
        let curve = PieceGeometry::Curve {
            radius: 360.0,
            angle: PI / 6.0,
        };
        layout.add_piece("s", straight, Pose::IDENTITY);
        let end = layout.pieces[0].world_connectors()[1];
        let id = layout.add_piece(
            "c",
            curve.clone(),
            pose_for_connection(curve.connectors()[0], end),
        );
        let far_end = |l: &Layout| {
            l.piece(id)
                .unwrap()
                .world_connectors()
                .into_iter()
                .find(|c| c.pos.distance(DVec2::new(100.0, 0.0)) > 1.0)
                .unwrap()
        };
        assert!(far_end(&layout).pos.y > 0.0, "starts turning left");

        assert!(flip_piece(&mut layout, id));
        assert!(far_end(&layout).pos.y < 0.0, "now turns right");
        assert_eq!(free_connectors(&layout).len(), 2, "still joined to the straight");

        flip_piece(&mut layout, id);
        assert!(far_end(&layout).pos.y > 0.0, "flipping twice restores it");
    }
}
