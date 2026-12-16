//! Train control.
//!
//! One [`Controller`] owns everything that changes while trains run: track
//! power, where the turnouts stand, the locos' speeds, feedback, and later
//! reservations and jobs. People (the UI), agents (MCP) and automation never
//! change that state themselves: they send it a [`Request`], and get back
//! either an answer or a [`Refusal`] that says why. Because only the
//! controller decides, interlocking is checked in exactly one place.
//!
//! The [`Controller`] itself is plain logic with the time passed in, so
//! whole scenarios can be tested without threads. A [`ControllerHandle`]
//! runs it on its own thread next to the command station link, and
//! publishes a read-only [`Snapshot`] after every change for the UI and
//! agents to read.

mod blocks;
mod config;
mod controller;
mod handle;
mod locos;
mod operation;
mod sim;
mod snapshot;
#[cfg(test)]
mod testing;

pub use blocks::{BlockGraph, BlockInfo, Link};
pub use config::{ControlConfig, SwitchConfig};
pub use controller::{Controller, DEFAULT_SEND_SPEED, Placement, Refusal, Request, Spot};
pub use handle::ControllerHandle;
pub use locos::{
    DEFAULT_LOCO_LENGTH, Loco, LocoFunction, TrainSet, locos_from_collection, model_speed, parse_address,
    sets_from_collection,
};
pub use operation::{
    FunctionView, LocoView, Notify, Operation, OperationView, SharedOperation, StationChoice,
};
pub use railcraft_fileformat::OperatingState;
pub use railcraft_protocols::{Direction, LocoAddress, LocoProtocol, MAX_SPEED};
pub use sim::{SharedSim, SimWorld, TrackSimulator};
pub use snapshot::{
    BlockState, FeedbackState, LocoState, LogEntry, LogKind, Power, Snapshot, SwitchState, TrainState,
};
