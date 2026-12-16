use crate::geometry::{Connector, PieceGeometry, Pose};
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

    pub fn remove_piece(&mut self, id: PieceId) -> Option<PlacedPiece> {
        let idx = self.pieces.iter().position(|p| p.id == id)?;
        Some(self.pieces.remove(idx))
    }
}
