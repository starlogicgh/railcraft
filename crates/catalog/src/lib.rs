//! Track systems (Märklin C, Roco geoLine, Peco, …) and their pieces.
//!
//! Real manufacturer systems will be loaded from data files, built from
//! published dimensions. For now there is one generic demo system.

use railcraft_core::PieceGeometry;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogPiece {
    /// Article number, unique within the system.
    pub article: String,
    pub name: String,
    pub geometry: PieceGeometry,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackSystem {
    pub id: String,
    pub name: String,
    /// Track gauge in millimetres (H0 = 16.5).
    pub gauge: f64,
    pub pieces: Vec<CatalogPiece>,
}

impl TrackSystem {
    pub fn piece(&self, article: &str) -> Option<&CatalogPiece> {
        self.pieces.iter().find(|p| p.article == article)
    }

    /// The key stored in a layout file: "<system>/<article>".
    pub fn qualified(&self, piece: &CatalogPiece) -> String {
        format!("{}/{}", self.id, piece.article)
    }
}

/// A generic H0 sectional track system for development and tests.
pub fn generic_h0() -> TrackSystem {
    let deg = std::f64::consts::PI / 180.0;
    let straight = |article: &str, length: f64| CatalogPiece {
        article: article.into(),
        name: format!("Straight {length} mm"),
        geometry: PieceGeometry::Straight { length },
    };
    let curve = |article: &str, radius: f64, angle: f64| CatalogPiece {
        article: article.into(),
        name: format!("Curve R{radius} {angle}°"),
        geometry: PieceGeometry::Curve {
            radius,
            angle: angle * deg,
        },
    };
    TrackSystem {
        id: "generic-h0".into(),
        name: "Generic H0".into(),
        gauge: 16.5,
        pieces: vec![
            straight("G1", 180.0),
            straight("G2", 90.0),
            straight("G4", 45.0),
            curve("R1-30", 360.0, 30.0),
            curve("R1-15", 360.0, 15.0),
            curve("R2-30", 437.5, 30.0),
        ],
    }
}
