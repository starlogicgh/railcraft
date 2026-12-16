//! The track as a network: which connectors are joined, and which routes
//! run through each piece from one connector to another. Trains (real or
//! simulated) and the controller's block graph follow it.

use crate::layout::{Layout, PieceId};
use crate::snap::JOIN_TOLERANCE;
use std::collections::HashMap;

/// A connector of a piece: (piece, connector index).
pub type End = (PieceId, usize);

/// One route through a piece, in one direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Passage {
    pub piece: PieceId,
    /// Index into the piece's routes (`PieceGeometry::paths`).
    pub route: usize,
    /// The connector it enters by.
    pub from: usize,
    /// The connector it leaves by.
    pub to: usize,
    pub length: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrackGraph {
    joins: HashMap<End, End>,
    /// Per piece: (route, connector at its start, connector at its end, length).
    routes: HashMap<PieceId, Vec<(usize, usize, usize, f64)>>,
}

impl TrackGraph {
    pub fn new(layout: &Layout) -> Self {
        let mut routes = HashMap::new();
        // Every connector in layout coordinates, to find the joins.
        let mut ends: Vec<(End, crate::glam::DVec2)> = Vec::new();
        for p in &layout.pieces {
            let connectors = p.geometry.connectors();
            let index = |pos: crate::glam::DVec2| {
                connectors
                    .iter()
                    .position(|c| c.pos.distance(pos) < 1e-6)
                    .expect("route ends are connectors")
            };
            let list = p
                .geometry
                .paths()
                .iter()
                .enumerate()
                .map(|(i, path)| {
                    let length = path.segments.iter().map(|s| s.length()).sum();
                    (i, index(path.start.pos), index(path.end().pos), length)
                })
                .collect();
            routes.insert(p.id, list);
            for (i, c) in p.world_connectors().iter().enumerate() {
                ends.push(((p.id, i), c.pos));
            }
        }
        // Join connectors of different pieces that touch (sorted on x so
        // only near neighbours are compared).
        ends.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
        let mut joins = HashMap::new();
        for i in 0..ends.len() {
            for j in i + 1..ends.len() {
                if ends[j].1.x - ends[i].1.x > JOIN_TOLERANCE {
                    break;
                }
                let (a, b) = (ends[i], ends[j]);
                if a.0.0 != b.0.0 && a.1.distance(b.1) < JOIN_TOLERANCE {
                    joins.insert(a.0, b.0);
                    joins.insert(b.0, a.0);
                }
            }
        }
        Self { joins, routes }
    }

    /// The connector joined to `end`, if any.
    pub fn joined(&self, end: End) -> Option<End> {
        self.joins.get(&end).copied()
    }

    /// The routes through `piece` that enter by connector `from`.
    pub fn passages_from(&self, piece: PieceId, from: usize) -> Vec<Passage> {
        let Some(routes) = self.routes.get(&piece) else {
            return Vec::new();
        };
        routes
            .iter()
            .filter_map(|&(route, a, b, length)| {
                let to = if a == from {
                    b
                } else if b == from {
                    a
                } else {
                    return None;
                };
                Some(Passage {
                    piece,
                    route,
                    from,
                    to,
                    length,
                })
            })
            .collect()
    }

    /// Every connector of `piece`.
    pub fn connectors(&self, piece: PieceId) -> Vec<usize> {
        let mut out: Vec<usize> = self
            .routes
            .get(&piece)
            .into_iter()
            .flatten()
            .flat_map(|&(_, a, b, _)| [a, b])
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{PieceGeometry, Segment};
    use crate::snap::attach_piece;

    #[test]
    fn a_turnout_joins_two_tracks() {
        let mut l = Layout::new("t");
        let t = l.add_piece(
            "t",
            PieceGeometry::Turnout {
                routes: vec![
                    vec![Segment::Straight { length: 188.3 }],
                    vec![Segment::Arc {
                        radius: 437.5,
                        angle: 0.4,
                    }],
                ],
            },
            crate::Pose::IDENTITY,
        );
        let s = attach_piece(&mut l, "s", PieceGeometry::Straight { length: 100.0 }, 0, (t, 1)).unwrap();
        let g = TrackGraph::new(&l);
        assert_eq!(g.joined((t, 1)), Some((s, 0)));
        assert_eq!(g.joined((t, 2)), None);
        // From the points end both routes; from the straight end only one.
        assert_eq!(g.passages_from(t, 0).len(), 2);
        let back = g.passages_from(t, 1);
        assert_eq!((back.len(), back[0].to, back[0].route), (1, 0, 0));
        assert_eq!(g.connectors(t), [0, 1, 2]);
    }
}
