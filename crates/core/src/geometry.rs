use glam::DVec2;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// A position (millimetres) plus a heading (radians, counter-clockwise from +X).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pose {
    pub pos: DVec2,
    pub heading: f64,
}

impl Pose {
    pub const IDENTITY: Pose = Pose {
        pos: DVec2::ZERO,
        heading: 0.0,
    };

    pub fn new(x: f64, y: f64, heading: f64) -> Self {
        Self {
            pos: DVec2::new(x, y),
            heading,
        }
    }

    /// Transform a pose given in this pose's local frame into the parent frame.
    pub fn transform(&self, local: Pose) -> Pose {
        Pose {
            pos: self.pos + DVec2::from_angle(self.heading).rotate(local.pos),
            heading: normalize_angle(self.heading + local.heading),
        }
    }

    /// Transform a point given in this pose's local frame into the parent frame.
    pub fn transform_point(&self, p: DVec2) -> DVec2 {
        self.pos + DVec2::from_angle(self.heading).rotate(p)
    }

    /// The same position, facing the other way.
    pub fn reversed(&self) -> Pose {
        Pose {
            pos: self.pos,
            heading: normalize_angle(self.heading + PI),
        }
    }
}

/// Normalize an angle to the range (-PI, PI].
pub fn normalize_angle(a: f64) -> f64 {
    let mut a = a % (2.0 * PI);
    if a <= -PI {
        a += 2.0 * PI;
    } else if a > PI {
        a -= 2.0 * PI;
    }
    a
}

/// A track end. The heading points *outward*, away from the piece.
pub type Connector = Pose;

/// One section of a track path, followed in the direction of travel.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Segment {
    Straight {
        length: f64,
    },
    /// A circular arc. Positive `angle` (radians) turns left, negative turns right.
    Arc {
        radius: f64,
        angle: f64,
    },
}

impl Segment {
    /// Point at distance fraction `t` (0..=1), starting at the origin heading +X.
    fn point_at(&self, t: f64) -> DVec2 {
        match *self {
            Segment::Straight { length } => DVec2::new(length * t, 0.0),
            Segment::Arc { radius, angle } => {
                let a = angle * t;
                DVec2::new(radius * a.abs().sin(), radius * (1.0 - a.cos()) * angle.signum())
            }
        }
    }

    /// End pose (heading = direction of travel), starting at the origin heading +X.
    pub fn end(&self) -> Pose {
        match *self {
            Segment::Straight { length } => Pose::new(length, 0.0, 0.0),
            Segment::Arc { angle, .. } => {
                let p = self.point_at(1.0);
                Pose::new(p.x, p.y, angle)
            }
        }
    }

    pub fn length(&self) -> f64 {
        match *self {
            Segment::Straight { length } => length,
            Segment::Arc { radius, angle } => radius * angle.abs(),
        }
    }
}

/// A route through a piece: a start pose (heading = direction of travel)
/// followed by segments.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackPath {
    pub start: Pose,
    pub segments: Vec<Segment>,
}

impl TrackPath {
    pub fn new(start: Pose, segments: Vec<Segment>) -> Self {
        Self { start, segments }
    }

    /// End pose, heading = direction of travel.
    pub fn end(&self) -> Pose {
        self.segments
            .iter()
            .fold(self.start, |pose, s| pose.transform(s.end()))
    }

    /// Points along the centre line, no more than `max_step` mm apart.
    pub fn points(&self, max_step: f64) -> Vec<DVec2> {
        let mut pose = self.start;
        let mut points = vec![pose.pos];
        for seg in &self.segments {
            let steps = match seg {
                Segment::Straight { .. } => 1,
                Segment::Arc { .. } => ((seg.length() / max_step).ceil() as usize).max(2),
            };
            for i in 1..=steps {
                points.push(pose.transform_point(seg.point_at(i as f64 / steps as f64)));
            }
            pose = pose.transform(seg.end());
        }
        points
    }
}

/// Which slip routes a crossing has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slips {
    #[default]
    None,
    /// Single slip (EKW): one curved route.
    Single,
    /// Double slip (DKW): two curved routes.
    Double,
}

/// The shape of a single track piece in its local frame.
///
/// Connector 0 is always at the origin, facing -X (the piece runs along +X).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PieceGeometry {
    Straight {
        length: f64,
    },
    /// A circular arc. Positive `angle` (radians) turns left, negative turns right.
    Curve {
        radius: f64,
        angle: f64,
    },
    /// A turnout: every route starts at the origin heading +X.
    /// Route 0 is the main (usually straight) route. Also covers
    /// curved, three-way and Y turnouts.
    Turnout {
        routes: Vec<Vec<Segment>>,
    },
    /// Two straight legs crossing at their midpoints. Leg A runs along +X
    /// from the origin; leg B is rotated by `angle` (positive = left).
    Crossing {
        length_a: f64,
        length_b: f64,
        angle: f64,
        #[serde(default)]
        slips: Slips,
    },
}

impl PieceGeometry {
    /// All routes through the piece, in the local frame.
    pub fn paths(&self) -> Vec<TrackPath> {
        match self {
            PieceGeometry::Straight { length } => vec![TrackPath::new(
                Pose::IDENTITY,
                vec![Segment::Straight { length: *length }],
            )],
            PieceGeometry::Curve { radius, angle } => vec![TrackPath::new(
                Pose::IDENTITY,
                vec![Segment::Arc {
                    radius: *radius,
                    angle: *angle,
                }],
            )],
            PieceGeometry::Turnout { routes } => routes
                .iter()
                .map(|r| TrackPath::new(Pose::IDENTITY, r.clone()))
                .collect(),
            PieceGeometry::Crossing {
                length_a,
                length_b,
                angle,
                slips,
            } => {
                let center = DVec2::new(length_a / 2.0, 0.0);
                let b_dir = DVec2::from_angle(*angle);
                let b_start = Pose {
                    pos: center - b_dir * (length_b / 2.0),
                    heading: *angle,
                };
                let a = TrackPath::new(Pose::IDENTITY, vec![Segment::Straight { length: *length_a }]);
                let b = TrackPath::new(b_start, vec![Segment::Straight { length: *length_b }]);
                let mut paths = vec![a.clone(), b.clone()];
                // Slip routes: arcs from one leg's start to the other leg's end.
                if *slips != Slips::None {
                    paths.push(slip_arc(a.start, b.end()));
                }
                if *slips == Slips::Double {
                    paths.push(slip_arc(b.start, a.end()));
                }
                paths
            }
        }
    }

    /// The connectors of this piece in its local frame, connector 0 first.
    pub fn connectors(&self) -> Vec<Connector> {
        let mut out: Vec<Connector> = Vec::new();
        let mut push = |c: Connector| {
            if !out.iter().any(|o| o.pos.distance(c.pos) < 1e-6) {
                out.push(c);
            }
        };
        let paths = self.paths();
        // Track ends of the main routes first (starts before ends), so the
        // order is stable: origin, then route ends.
        for p in &paths {
            push(p.start.reversed());
            push(p.end());
        }
        out
    }

    /// Whether the piece has a movable switch (turnouts and slips).
    pub fn is_switch(&self) -> bool {
        match self {
            PieceGeometry::Turnout { .. } => true,
            PieceGeometry::Crossing { slips, .. } => *slips != Slips::None,
            _ => false,
        }
    }
}

/// The arc from `from` (direction of travel) to the point `to.pos`.
/// For symmetric crossings this also arrives with `to.heading`.
fn slip_arc(from: Pose, to: Pose) -> TrackPath {
    let local = to.pos - from.pos;
    let local = DVec2::from_angle(-from.heading).rotate(local);
    // Arc through the origin tangent to +X and through `local`:
    // radius = |p|^2 / (2 y), turning angle = 2 * atan2(y, x).
    let radius = local.length_squared() / (2.0 * local.y.abs());
    let angle = 2.0 * local.y.atan2(local.x);
    TrackPath::new(from, vec![Segment::Arc { radius, angle }])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: DVec2, b: DVec2) -> bool {
        a.distance(b) < 1e-9
    }

    #[test]
    fn straight_connectors() {
        let c = PieceGeometry::Straight { length: 180.0 }.connectors();
        assert_eq!(c.len(), 2);
        assert!(approx(c[0].pos, DVec2::ZERO));
        assert!(approx(c[1].pos, DVec2::new(180.0, 0.0)));
        assert!((c[0].heading - PI).abs() < 1e-9);
    }

    #[test]
    fn left_and_right_curves_mirror() {
        let left = PieceGeometry::Curve {
            radius: 360.0,
            angle: PI / 6.0,
        }
        .connectors()[1];
        let right = PieceGeometry::Curve {
            radius: 360.0,
            angle: -PI / 6.0,
        }
        .connectors()[1];
        assert!(approx(left.pos, DVec2::new(right.pos.x, -right.pos.y)));
        assert!((left.heading + right.heading).abs() < 1e-9);
        assert!((left.pos.x - 180.0).abs() < 1e-9); // 360 * sin(30°)
    }

    #[test]
    fn turnout_has_three_connectors() {
        let deg = PI / 180.0;
        let t = PieceGeometry::Turnout {
            routes: vec![
                vec![Segment::Straight { length: 188.3 }],
                vec![Segment::Arc {
                    radius: 437.5,
                    angle: 24.3 * deg,
                }],
            ],
        };
        let c = t.connectors();
        assert_eq!(c.len(), 3);
        assert!(approx(c[0].pos, DVec2::ZERO));
        assert!((c[2].heading - 24.3 * deg).abs() < 1e-9);
    }

    #[test]
    fn path_with_lead_and_arc() {
        let p = TrackPath::new(
            Pose::IDENTITY,
            vec![
                Segment::Straight { length: 100.0 },
                Segment::Arc {
                    radius: 100.0,
                    angle: PI / 2.0,
                },
            ],
        );
        let end = p.end();
        assert!(approx(end.pos, DVec2::new(200.0, 100.0)));
        assert!((end.heading - PI / 2.0).abs() < 1e-9);
        assert!(approx(*p.points(5.0).last().unwrap(), end.pos));
    }

    #[test]
    fn double_slip_connectors_and_arcs() {
        let deg = PI / 180.0;
        let g = PieceGeometry::Crossing {
            length_a: 188.3,
            length_b: 188.3,
            angle: 24.3 * deg,
            slips: Slips::Double,
        };
        assert_eq!(g.connectors().len(), 4);
        let paths = g.paths();
        assert_eq!(paths.len(), 4);
        // Slip arcs end on the other leg's end with that leg's heading.
        let slip = &paths[2];
        assert!(slip.end().pos.distance(paths[1].end().pos) < 1e-9);
        assert!((slip.end().heading - 24.3 * deg).abs() < 1e-9);
        let back = &paths[3];
        assert!(back.end().pos.distance(paths[0].end().pos) < 1e-9);
        assert!(back.end().heading.abs() < 1e-9);
    }
}
