use crate::{AccessoryProtocol, Port};
use serde::{Deserialize, Serialize};

/// Speeds are protocol-neutral: 0 (stop) to `MAX_SPEED` (the decoder's top
/// speed). Drivers convert to the decoder's speed steps.
pub const MAX_SPEED: u16 = 1000;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LocoProtocol {
    /// Märklin Motorola, addresses 1–255.
    Mm,
    /// DCC, addresses 1–10239.
    Dcc,
    /// Märklin mfx, by the address the station gave the decoder (SID).
    Mfx,
}

impl LocoProtocol {
    pub fn max_address(self) -> u32 {
        match self {
            Self::Mm => 255,
            Self::Dcc => 10239,
            Self::Mfx => 16383,
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
pub struct LocoAddress {
    pub protocol: LocoProtocol,
    pub address: u32,
}

impl std::fmt::Display for LocoAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let p = match self.protocol {
            LocoProtocol::Mm => "MM",
            LocoProtocol::Dcc => "DCC",
            LocoProtocol::Mfx => "mfx",
        };
        write!(f, "{p} {}", self.address)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    #[default]
    Forward,
    Reverse,
}

impl Direction {
    pub fn reversed(self) -> Self {
        match self {
            Self::Forward => Self::Reverse,
            Self::Reverse => Self::Forward,
        }
    }
}

/// What the controller asks a command station to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Switch the track off at once (Märklin "Stop").
    EmergencyStop,
    /// Track power on or off.
    Power(bool),
    LocoSpeed {
        loco: LocoAddress,
        /// 0..=MAX_SPEED.
        speed: u16,
        direction: Direction,
    },
    LocoFunction {
        loco: LocoAddress,
        function: u8,
        on: bool,
    },
    /// Fire one output of an accessory decoder for `duration_ms`, then
    /// switch it off. Accessories are fired one at a time.
    Accessory {
        protocol: AccessoryProtocol,
        address: u16,
        port: Port,
        duration_ms: u32,
    },
    /// Switch an accessory output off (sent by the queue after `Accessory`).
    AccessoryOff {
        protocol: AccessoryProtocol,
        address: u16,
        port: Port,
    },
}

impl Command {
    /// Lower is sent first.
    pub(crate) fn priority(&self) -> u8 {
        match self {
            Self::EmergencyStop | Self::Power(_) => 0,
            Self::AccessoryOff { .. } => 1,
            Self::LocoSpeed { .. } => 2,
            Self::LocoFunction { .. } => 3,
            Self::Accessory { .. } => 4,
        }
    }
}

/// What the controller hears from a command station.
#[derive(Debug, Clone, PartialEq)]
pub enum StationEvent {
    Connected {
        name: String,
    },
    /// The connection is gone; nothing sent will arrive.
    Disconnected {
        reason: String,
    },
    /// Track power changed (also by a handheld or a short circuit).
    Power(bool),
    /// A loco was driven elsewhere, e.g. on the Mobile Station.
    LocoSpeed {
        loco: LocoAddress,
        speed: u16,
    },
    LocoDirection {
        loco: LocoAddress,
        direction: Direction,
    },
    LocoFunction {
        loco: LocoAddress,
        function: u8,
        on: bool,
    },
    /// A feedback contact changed: `module` and `contact` as numbered on
    /// the bus (e.g. s88 module 2, contact 5).
    Feedback {
        module: u16,
        contact: u16,
        occupied: bool,
    },
    /// A block is occupied or free (from a simulator, which knows blocks;
    /// real feedback comes as `Feedback` and is mapped to blocks).
    Occupancy {
        block: u64,
        occupied: bool,
    },
    /// An accessory output was fired and switched off again.
    AccessoryDone {
        protocol: AccessoryProtocol,
        address: u16,
        port: Port,
    },
    /// The station could not carry out a command.
    Failed {
        command: String,
        error: String,
    },
}
