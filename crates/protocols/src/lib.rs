//! Command stations: what the controller sends them and what it hears back.
//!
//! The PC never drives the rails itself: a command station does (a Märklin
//! Gleisbox or Central Station, a Z21, DCC-EX…). The controller puts
//! [`Command`]s in a [`StationLink`], which runs the connection on its own
//! thread, sends them in order of importance through a [`CommandQueue`],
//! and reports what happens as [`StationEvent`]s: feedback contacts, locos
//! changed on a handheld, power, finished turnouts, a lost connection.
//!
//! Each kind of command station is a [`Station`]; the [`Simulator`] is one
//! without hardware.

mod command;
mod link;
pub mod marklin;
mod queue;
mod simulator;

pub use command::{Command, Direction, LocoAddress, LocoProtocol, MAX_SPEED, StationEvent};
pub use link::StationLink;
pub use marklin::{BusMember, FoundStation, MarklinCan};
pub use queue::CommandQueue;
pub use railcraft_core::switches::{AccessoryProtocol, Port};
pub use railcraft_core::{NetTransport, StationSettings};
pub use simulator::Simulator;

use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProtocolError {
    #[error("not connected to the command station")]
    NotConnected,
    #[error("the command station refused: {0}")]
    Refused(String),
    #[error("connection error: {0}")]
    Io(String),
}

impl From<std::io::Error> for ProtocolError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

/// One kind of command station, as seen by the [`StationLink`] thread.
/// `send` must not block for long; `poll` returns what arrived since the
/// last call, waiting at most `wait`.
pub trait Station: Send {
    /// Shown in the UI, e.g. "Märklin CAN (192.168.1.40)".
    fn name(&self) -> String;
    fn connect(&mut self) -> Result<(), ProtocolError>;
    fn send(&mut self, command: &Command) -> Result<(), ProtocolError>;
    fn poll(&mut self, wait: Duration) -> Result<Vec<StationEvent>, ProtocolError>;
}
