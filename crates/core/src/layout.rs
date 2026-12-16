use crate::geometry::{Connector, PieceGeometry, Pose};
use glam::DVec2;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PieceId(pub u64);

/// A track piece placed on the layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacedPiece {
    pub id: PieceId,
    /// Catalog article this piece came from, e.g. "generic-h0/G1".
    pub article: String,
    pub geometry: PieceGeometry,
    pub pose: Pose,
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
}

fn distance_to_segment(p: DVec2, a: DVec2, b: DVec2) -> f64 {
    let ab = b - a;
    let t = if ab.length_squared() > 0.0 {
        ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance(a + ab * t)
}

/// The track plan. Heights, landscape and the logical layer
/// (blocks, sensors, signals) will be added here later.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub name: String,
    pub pieces: Vec<PlacedPiece>,
    next_id: u64,
}

impl Layout {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Default::default()
        }
    }

    pub fn add_piece(&mut self, article: impl Into<String>, geometry: PieceGeometry, pose: Pose) -> PieceId {
        let id = PieceId(self.next_id);
        self.next_id += 1;
        self.pieces.push(PlacedPiece {
            id,
            article: article.into(),
            geometry,
            pose,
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
    /// Later pieces win ties, matching the drawing order.
    pub fn hit_test(&self, point: DVec2, tolerance: f64) -> Option<PieceId> {
        self.pieces
            .iter()
            .rev()
            .map(|p| (p.id, p.distance_to(point)))
            .filter(|&(_, d)| d <= tolerance)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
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
}
