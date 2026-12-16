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

mod config;
mod controller;
mod handle;
mod locos;
mod operation;
mod snapshot;

pub use config::{ControlConfig, SwitchConfig};
pub use controller::{Controller, Refusal, Request};
pub use handle::ControllerHandle;
pub use locos::{Loco, LocoFunction, locos_from_collection, parse_address};
pub use operation::{
    FunctionView, LocoView, Notify, Operation, OperationView, SharedOperation, StationChoice,
};
pub use railcraft_fileformat::OperatingState;
pub use railcraft_protocols::{Direction, LocoAddress, LocoProtocol, MAX_SPEED};
pub use snapshot::{FeedbackState, LocoState, LogEntry, LogKind, Power, Snapshot, SwitchState};
