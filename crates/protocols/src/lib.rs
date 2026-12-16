//! Command station drivers.
//!
//! The PC never speaks DCC directly: it talks to a command station
//! (Z21, DCC-EX, LocoNet, ECoS, Märklin CS, …), which drives the track.
//! Every driver implements [`CommandStation`]. The [`Simulator`] lets the
//! controller run without hardware.

use std::collections::HashMap;

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("not connected")]
    NotConnected,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Forward,
    Reverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnoutPosition {
    Straight,
    Diverging,
}

pub trait CommandStation {
    fn name(&self) -> &str;
    fn set_track_power(&mut self, on: bool) -> Result<(), ProtocolError>;
    /// `speed` is 0..=126 (128 speed steps; 0 = stop).
    fn set_loco_speed(&mut self, address: u16, speed: u8, direction: Direction) -> Result<(), ProtocolError>;
    fn set_loco_function(&mut self, address: u16, function: u8, on: bool) -> Result<(), ProtocolError>;
    fn set_turnout(&mut self, address: u16, position: TurnoutPosition) -> Result<(), ProtocolError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocoState {
    pub speed: u8,
    pub direction: Direction,
}

/// An in-memory command station for development and tests.
#[derive(Debug, Default)]
pub struct Simulator {
    pub power: bool,
    pub locos: HashMap<u16, LocoState>,
    pub functions: HashMap<(u16, u8), bool>,
    pub turnouts: HashMap<u16, TurnoutPosition>,
}

impl CommandStation for Simulator {
    fn name(&self) -> &str {
        "Simulator"
    }

    fn set_track_power(&mut self, on: bool) -> Result<(), ProtocolError> {
        self.power = on;
        Ok(())
    }

    fn set_loco_speed(&mut self, address: u16, speed: u8, direction: Direction) -> Result<(), ProtocolError> {
        self.locos.insert(
            address,
            LocoState {
                speed: speed.min(126),
                direction,
            },
        );
        Ok(())
    }

    fn set_loco_function(&mut self, address: u16, function: u8, on: bool) -> Result<(), ProtocolError> {
        self.functions.insert((address, function), on);
        Ok(())
    }

    fn set_turnout(&mut self, address: u16, position: TurnoutPosition) -> Result<(), ProtocolError> {
        self.turnouts.insert(address, position);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulator_records_commands() {
        let mut cs = Simulator::default();
        cs.set_track_power(true).unwrap();
        cs.set_loco_speed(3, 200, Direction::Forward).unwrap();
        cs.set_turnout(12, TurnoutPosition::Diverging).unwrap();
        assert!(cs.power);
        assert_eq!(cs.locos[&3].speed, 126);
        assert_eq!(cs.turnouts[&12], TurnoutPosition::Diverging);
    }
}
