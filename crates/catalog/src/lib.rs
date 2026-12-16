//! Track systems (Märklin C, Märklin K, …) and their pieces.
//!
//! Systems are described in JSON data files (see `data/`), built from the
//! manufacturers' published dimensions. Angles in the data files are in
//! degrees for easy checking against catalogues; they are converted to
//! radians when loaded.

use railcraft_core::{PieceGeometry, Segment, Slips};
use serde::Deserialize;

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("invalid track system file: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("{system}: duplicate article {article}")]
    DuplicateArticle { system: String, article: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    Straight,
    Curve,
    Turnout,
    Crossing,
}

impl Category {
    pub const ALL: [Category; 4] = [Self::Straight, Self::Curve, Self::Turnout, Self::Crossing];

    pub fn label(self) -> &'static str {
        match self {
            Self::Straight => "Straights",
            Self::Curve => "Curves",
            Self::Turnout => "Turnouts",
            Self::Crossing => "Crossings & slips",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CatalogPiece {
    /// Article number, unique within the system.
    pub article: String,
    pub name: String,
    pub category: Category,
    pub geometry: PieceGeometry,
    /// Remarks on the data, e.g. which dimensions are inferred.
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackSystem {
    pub id: String,
    pub name: String,
    pub manufacturer: String,
    /// Track gauge in millimetres (H0 = 16.5).
    pub gauge: f64,
    /// Track with its own moulded ballast bed (needs no cork underlay).
    pub ballasted: bool,
    pub pieces: Vec<CatalogPiece>,
}

impl TrackSystem {
    pub fn from_json(json: &str) -> Result<Self, CatalogError> {
        let file: SystemFile = serde_json::from_str(json)?;
        let mut pieces: Vec<CatalogPiece> = Vec::with_capacity(file.pieces.len());
        for p in file.pieces {
            if pieces.iter().any(|q| q.article == p.article) {
                return Err(CatalogError::DuplicateArticle {
                    system: file.id,
                    article: p.article,
                });
            }
            let (category, geometry) = p.shape.build();
            pieces.push(CatalogPiece {
                article: p.article,
                name: p.name,
                category,
                geometry,
                note: p.note,
            });
        }
        Ok(Self {
            id: file.id,
            name: file.name,
            manufacturer: file.manufacturer,
            gauge: file.gauge,
            ballasted: file.ballasted,
            pieces,
        })
    }

    pub fn piece(&self, article: &str) -> Option<&CatalogPiece> {
        self.pieces.iter().find(|p| p.article == article)
    }

    /// The key stored in a layout file: "<system>/<article>".
    pub fn qualified(&self, piece: &CatalogPiece) -> String {
        format!("{}/{}", self.id, piece.article)
    }
}

const BUILTIN: &[&str] = &[
    include_str!("../data/marklin-c.json"),
    include_str!("../data/marklin-k.json"),
    include_str!("../data/marklin-m.json"),
    include_str!("../data/generic-h0.json"),
];

/// The track systems shipped with RailCraft.
pub fn builtin_systems() -> Vec<TrackSystem> {
    BUILTIN
        .iter()
        .map(|json| TrackSystem::from_json(json).expect("built-in track system data is valid"))
        .collect()
}

// --- Data file format -------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SystemFile {
    id: String,
    name: String,
    manufacturer: String,
    gauge: f64,
    #[serde(default)]
    ballasted: bool,
    pieces: Vec<PieceSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PieceSpec {
    article: String,
    name: String,
    shape: ShapeSpec,
    #[serde(default)]
    note: Option<String>,
}

/// Angles in degrees; positive turns left.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ShapeSpec {
    Straight {
        length: f64,
    },
    Curve {
        radius: f64,
        angle: f64,
    },
    Turnout {
        routes: Vec<Vec<SegmentSpec>>,
    },
    Crossing {
        length_a: f64,
        length_b: f64,
        angle: f64,
        #[serde(default)]
        slips: Slips,
    },
}

/// `{"straight": 188.3}` or `{"arc": [radius, angle_degrees]}`.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SegmentSpec {
    Straight(f64),
    Arc(f64, f64),
}

impl SegmentSpec {
    fn build(&self) -> Segment {
        match *self {
            SegmentSpec::Straight(length) => Segment::Straight { length },
            SegmentSpec::Arc(radius, angle) => Segment::Arc {
                radius,
                angle: angle.to_radians(),
            },
        }
    }
}

impl ShapeSpec {
    fn build(&self) -> (Category, PieceGeometry) {
        match self {
            ShapeSpec::Straight { length } => {
                (Category::Straight, PieceGeometry::Straight { length: *length })
            }
            ShapeSpec::Curve { radius, angle } => (
                Category::Curve,
                PieceGeometry::Curve {
                    radius: *radius,
                    angle: angle.to_radians(),
                },
            ),
            ShapeSpec::Turnout { routes } => (
                Category::Turnout,
                PieceGeometry::Turnout {
                    routes: routes
                        .iter()
                        .map(|r| r.iter().map(SegmentSpec::build).collect())
                        .collect(),
                },
            ),
            ShapeSpec::Crossing {
                length_a,
                length_b,
                angle,
                slips,
            } => (
                Category::Crossing,
                PieceGeometry::Crossing {
                    length_a: *length_a,
                    length_b: *length_b,
                    angle: angle.to_radians(),
                    slips: *slips,
                },
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_systems_load() {
        let systems = builtin_systems();
        assert!(systems.iter().any(|s| s.id == "generic-h0"));
        for s in &systems {
            assert!(!s.pieces.is_empty(), "{} has no pieces", s.id);
        }
    }

    #[test]
    fn turnout_data_parses() {
        let json = r#"{"id":"t","name":"T","manufacturer":"X","gauge":16.5,"pieces":[
            {"article":"W","name":"Turnout","shape":{"kind":"turnout",
             "routes":[[{"straight":100.0}],[{"straight":20.0},{"arc":[400.0,-15.0]}]]}}]}"#;
        let sys = TrackSystem::from_json(json).unwrap();
        let PieceGeometry::Turnout { routes } = &sys.pieces[0].geometry else {
            panic!("not a turnout")
        };
        assert_eq!(routes[1].len(), 2);
        assert!(matches!(routes[1][1], Segment::Arc { angle, .. } if angle < 0.0));
    }

    fn system(id: &str) -> TrackSystem {
        builtin_systems().into_iter().find(|s| s.id == id).unwrap()
    }

    fn piece(sys: &TrackSystem, article: &str) -> PieceGeometry {
        sys.piece(article).unwrap().geometry.clone()
    }

    /// Lateral offset after a turnout's diverging route plus a counter-curve.
    fn parallel_spacing(sys: &TrackSystem, turnout: &str, counter: &str) -> f64 {
        use railcraft_core::pose_for_connection;
        let t = piece(sys, turnout);
        let diverging = t.connectors()[2];
        let c = piece(sys, counter);
        // Attach the counter-curve by its far end so it bends back to straight.
        let pose = pose_for_connection(c.connectors()[1], diverging);
        let end = pose.transform(c.connectors()[0]);
        assert!(end.heading.abs() < 1e-3, "back to parallel: {}", end.heading);
        end.pos.y.abs()
    }

    #[test]
    fn marklin_c_parallel_spacing_is_77_5() {
        let c = system("marklin-c");
        // Märklin prints 24.3°, which gives 77.4 mm; the nominal spacing is 77.5.
        assert!((parallel_spacing(&c, "24611", "24224") - 77.5).abs() < 0.2);
    }

    #[test]
    fn marklin_k_parallel_spacing_is_64_6() {
        let k = system("marklin-k");
        assert!((parallel_spacing(&k, "2262", "2232") - 64.6).abs() < 0.2);
    }

    #[test]
    fn marklin_m_parallel_spacings() {
        let m = system("marklin-m");
        // Standard turnout with an R1 counter-curve: Märklin publishes 96.4 mm.
        assert!((parallel_spacing(&m, "5118", "5100") - 96.4).abs() < 0.2);
        // R2 turnout with its 24°17′ counter-curve: 77.4 mm, the R2 − R1 spacing.
        assert!((parallel_spacing(&m, "5203", "5206") - 77.4).abs() < 0.2);
    }

    #[test]
    fn marklin_m_r1_circle_closes() {
        let m = system("marklin-m");
        let total: f64 = (0..12)
            .map(|_| match piece(&m, "5100") {
                PieceGeometry::Curve { angle, .. } => angle,
                _ => panic!("5100 is a curve"),
            })
            .sum();
        assert!((total - std::f64::consts::TAU).abs() < 1e-9);
    }

    #[test]
    fn marklin_c_crossover_closes_with_24172() {
        // 24611 diverging ends meet at x = 360: two turnouts face to face
        // plus a 171.7 mm straight on the main line.
        let c = system("marklin-c");
        let end = piece(&c, "24611").connectors()[2];
        assert!(
            (2.0 * end.pos.x - 360.0).abs() < 0.5,
            "diverging end x = {}",
            end.pos.x
        );
        // Between the two sets of points the main line needs 360 - 188.3 mm.
        let PieceGeometry::Straight { length } = piece(&c, "24172") else {
            panic!("24172 is a straight")
        };
        assert!((length - (360.0 - 188.3)).abs() < 1e-9);
    }

    #[test]
    fn every_builtin_piece_has_sane_connectors() {
        for sys in builtin_systems() {
            for p in &sys.pieces {
                let n = p.geometry.connectors().len();
                let expected = match p.category {
                    Category::Straight | Category::Curve => 2,
                    Category::Crossing => 4,
                    Category::Turnout => match &p.geometry {
                        PieceGeometry::Turnout { routes } => routes.len() + 1,
                        _ => unreachable!(),
                    },
                };
                assert_eq!(n, expected, "{} {}", sys.id, p.article);
            }
        }
    }

    #[test]
    fn duplicate_articles_are_rejected() {
        let json = r#"{"id":"t","name":"T","manufacturer":"X","gauge":16.5,"pieces":[
            {"article":"A","name":"a","shape":{"kind":"straight","length":1.0}},
            {"article":"A","name":"b","shape":{"kind":"straight","length":2.0}}]}"#;
        assert!(matches!(
            TrackSystem::from_json(json),
            Err(CatalogError::DuplicateArticle { .. })
        ));
    }
}
