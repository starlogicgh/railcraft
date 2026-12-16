//! How a turnout or slip is switched: its positions (from the geometry)
//! and the accessory decoder outputs that set each position.
//!
//! The positions come from the track itself: a two-way turnout has two, a
//! three-way turnout three, a slip two (straight through, or the slip
//! routes). The control settings (stored with the piece in the layout) say
//! which decoder address and output sets each one.

use crate::geometry::{PieceGeometry, Slips};
use serde::{Deserialize, Serialize};

/// The digital format of the accessory decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccessoryProtocol {
    /// Märklin Motorola: addresses 1–320 (k83, built-in decoders of C track).
    #[default]
    Mm,
    /// DCC accessory: addresses 1–2048.
    Dcc,
}

impl AccessoryProtocol {
    pub const ALL: [Self; 2] = [Self::Mm, Self::Dcc];

    pub fn max_address(self) -> u16 {
        match self {
            Self::Mm => 320,
            Self::Dcc => 2048,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mm => "Motorola",
            Self::Dcc => "DCC",
        }
    }
}

/// One of the two outputs of an accessory address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Port {
    /// Straight (DCC "closed"), the green button.
    Green,
    /// Diverging (DCC "thrown"), the red button.
    Red,
}

impl Port {
    pub fn other(self) -> Self {
        match self {
            Self::Green => Self::Red,
            Self::Red => Self::Green,
        }
    }
}

/// What switches a turnout or slip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SwitchControl {
    #[serde(default)]
    pub protocol: AccessoryProtocol,
    /// The decoder address of each drive: one for a turnout or slip, two
    /// for a three-way turnout (left drive first).
    pub addresses: Vec<u16>,
    /// Swap green and red, for a drive mounted the other way round.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inverted: bool,
    /// How long the coil is powered, ms.
    #[serde(default = "default_switch_time")]
    pub switch_time_ms: u32,
}

pub const DEFAULT_SWITCH_TIME_MS: u32 = 200;

fn default_switch_time() -> u32 {
    DEFAULT_SWITCH_TIME_MS
}

/// A position a switch can be in, and which routes through the piece it opens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SwitchPosition {
    /// straight, diverging, left or right.
    pub name: String,
    /// Indices into the piece's routes (`PieceGeometry::paths`).
    pub routes: Vec<usize>,
}

/// The positions of a switch piece, position 0 first (the main route).
/// Empty for track that doesn't switch.
pub fn positions(geometry: &PieceGeometry) -> Vec<SwitchPosition> {
    let pos = |name: &str, routes: Vec<usize>| SwitchPosition {
        name: name.to_owned(),
        routes,
    };
    match geometry {
        PieceGeometry::Turnout { .. } => {
            let paths = geometry.paths();
            let names: Vec<&str> = paths
                .iter()
                .map(|p| {
                    let turn = p.end().heading - p.start.heading;
                    if turn.abs() < 1e-3 {
                        "straight"
                    } else if turn > 0.0 {
                        "left"
                    } else {
                        "right"
                    }
                })
                .collect();
            let y = names.len() == 2 && names.contains(&"left") && names.contains(&"right");
            if names.len() == 2 && !y {
                // A plain or curved turnout: the main route and the diverging one.
                vec![pos("straight", vec![0]), pos("diverging", vec![1])]
            } else {
                names.iter().enumerate().map(|(i, n)| pos(n, vec![i])).collect()
            }
        }
        PieceGeometry::Crossing { slips, .. } => match slips {
            Slips::None => Vec::new(),
            Slips::Single => vec![pos("straight", vec![0, 1]), pos("diverging", vec![2])],
            Slips::Double => vec![pos("straight", vec![0, 1]), pos("diverging", vec![2, 3])],
        },
        _ => Vec::new(),
    }
}

/// How many decoder addresses a switch with `positions` positions needs.
pub fn addresses_needed(positions: usize) -> usize {
    if positions > 2 { 2 } else { 1 }
}

/// The outputs to fire, in order, to put a switch in `position`.
pub fn outputs(control: &SwitchControl, positions: &[SwitchPosition], position: usize) -> Vec<(u16, Port)> {
    let flip = |p: Port| if control.inverted { p.other() } else { p };
    let a = |i: usize| control.addresses.get(i).copied().unwrap_or(0);
    if positions.len() > 2 {
        // Three-way: two drives. Straight sets both green; left fires the
        // first drive red, right the second.
        match positions.get(position).map(|p| p.name.as_str()) {
            Some("left") => vec![(a(0), flip(Port::Red))],
            Some("right") => vec![(a(1), flip(Port::Red))],
            _ => vec![(a(0), flip(Port::Green)), (a(1), flip(Port::Green))],
        }
    } else {
        vec![(a(0), flip(if position == 0 { Port::Green } else { Port::Red }))]
    }
}

/// Check control settings against the switch they're for.
pub fn check(control: &SwitchControl, positions: usize) -> Result<(), String> {
    if positions == 0 {
        return Err("this piece doesn't switch".into());
    }
    let need = addresses_needed(positions);
    if control.addresses.len() != need {
        return Err(if need == 1 {
            "give one decoder address".into()
        } else {
            "a three-way turnout has two drives: give two decoder addresses".into()
        });
    }
    let max = control.protocol.max_address();
    for &a in &control.addresses {
        if a == 0 || a > max {
            return Err(format!(
                "{} accessory addresses are 1–{max}, not {a}",
                control.protocol.label()
            ));
        }
    }
    if !(20..=5000).contains(&control.switch_time_ms) {
        return Err(format!(
            "switching time is 20–5000 ms, not {}",
            control.switch_time_ms
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Segment;

    fn turnout(turns: &[f64]) -> PieceGeometry {
        PieceGeometry::Turnout {
            routes: turns
                .iter()
                .map(|&a| {
                    if a == 0.0 {
                        vec![Segment::Straight { length: 188.3 }]
                    } else {
                        vec![Segment::Arc {
                            radius: 437.5,
                            angle: a,
                        }]
                    }
                })
                .collect(),
        }
    }

    fn control(addresses: &[u16]) -> SwitchControl {
        SwitchControl {
            protocol: AccessoryProtocol::Mm,
            addresses: addresses.to_vec(),
            inverted: false,
            switch_time_ms: DEFAULT_SWITCH_TIME_MS,
        }
    }

    #[test]
    fn a_turnout_has_straight_and_diverging() {
        let p = positions(&turnout(&[0.0, -0.4]));
        let names: Vec<&str> = p.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["straight", "diverging"]);
        let c = control(&[12]);
        assert_eq!(outputs(&c, &p, 0), [(12, Port::Green)]);
        assert_eq!(outputs(&c, &p, 1), [(12, Port::Red)]);
        let inverted = SwitchControl { inverted: true, ..c };
        assert_eq!(outputs(&inverted, &p, 1), [(12, Port::Green)]);
    }

    #[test]
    fn a_three_way_turnout_uses_two_drives() {
        let p = positions(&turnout(&[0.0, 0.4, -0.4]));
        let names: Vec<&str> = p.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["straight", "left", "right"]);
        assert!(check(&control(&[5]), 3).is_err());
        let c = control(&[5, 6]);
        check(&c, 3).unwrap();
        assert_eq!(outputs(&c, &p, 0), [(5, Port::Green), (6, Port::Green)]);
        assert_eq!(outputs(&c, &p, 1), [(5, Port::Red)]);
        assert_eq!(outputs(&c, &p, 2), [(6, Port::Red)]);
    }

    #[test]
    fn a_curved_turnout_has_a_main_and_a_diverging_route() {
        let names: Vec<String> = positions(&turnout(&[0.2, 0.4]))
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["straight", "diverging"]);
    }

    #[test]
    fn a_y_turnout_goes_left_or_right() {
        let names: Vec<String> = positions(&turnout(&[0.3, -0.3]))
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["left", "right"]);
    }

    #[test]
    fn slips_switch_between_straight_and_slip_routes() {
        let slip = |slips| PieceGeometry::Crossing {
            length_a: 188.3,
            length_b: 188.3,
            angle: 0.4,
            slips,
        };
        assert!(positions(&slip(Slips::None)).is_empty());
        assert_eq!(positions(&slip(Slips::Double))[1].routes, [2, 3]);
        assert_eq!(positions(&slip(Slips::Single))[1].routes, [2]);
    }

    #[test]
    fn addresses_are_checked() {
        assert!(check(&control(&[0]), 2).is_err());
        assert!(check(&control(&[321]), 2).is_err());
        check(&control(&[320]), 2).unwrap();
        let dcc = SwitchControl {
            protocol: AccessoryProtocol::Dcc,
            ..control(&[2048])
        };
        check(&dcc, 2).unwrap();
        assert!(check(&control(&[1]), 0).is_err());
    }
}
