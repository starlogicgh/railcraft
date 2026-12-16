//! Train control: blocks, turnouts, signals, routes and automation.
//!
//! The controller reads these from the design file's logical layer,
//! so a layout can be driven as soon as it is designed.
//! Placeholder types for now.

use railcraft_core::PieceId;
use serde::{Deserialize, Serialize};

/// A digital accessory or feedback address on the command station.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Address(pub u16);

/// A section of track that holds at most one train.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub name: String,
    pub pieces: Vec<PieceId>,
    /// Occupancy sensors (S88, LocoNet, …) that report a train in this block.
    pub sensors: Vec<Address>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turnout {
    pub name: String,
    pub piece: PieceId,
    pub address: Address,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Signal {
    pub name: String,
    pub address: Address,
}
