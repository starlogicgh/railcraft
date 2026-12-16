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

/// The shape of a single track piece in its local frame.
///
/// Every piece starts at the origin, running along +X.
/// Turnouts and crossings will be added as combinations of these.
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
}

impl PieceGeometry {
    /// The connectors of this piece in its local frame.
    pub fn connectors(&self) -> Vec<Connector> {
        let start = Pose::new(0.0, 0.0, PI);
        let end = match *self {
            PieceGeometry::Straight { length } => Pose::new(length, 0.0, 0.0),
            PieceGeometry::Curve { radius, angle } => Pose::new(
                radius * angle.abs().sin(),
                radius * (1.0 - angle.cos()) * angle.signum(),
                angle,
            ),
        };
        vec![start, end]
    }

    /// Points along the track centre line in the local frame, for drawing.
    pub fn centerline(&self, max_segment_len: f64) -> Vec<DVec2> {
        match *self {
            PieceGeometry::Straight { length } => vec![DVec2::ZERO, DVec2::new(length, 0.0)],
            PieceGeometry::Curve { radius, angle } => {
                let arc_len = radius * angle.abs();
                let steps = ((arc_len / max_segment_len).ceil() as usize).max(2);
                (0..=steps)
                    .map(|i| {
                        let a = angle * i as f64 / steps as f64;
                        DVec2::new(radius * a.abs().sin(), radius * (1.0 - a.cos()) * angle.signum())
                    })
                    .collect()
            }
        }
    }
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
}
