//! The read-only picture of the layout the controller publishes after
//! every change.

use railcraft_protocols::{Direction, LocoAddress};
use schemars::JsonSchema;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Power {
    /// Not known yet (no command station, or it hasn't said).
    #[default]
    Unknown,
    On,
    Off,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SwitchState {
    /// Piece id in the layout.
    pub piece: u64,
    pub article: String,
    /// Position names, position 0 first.
    pub positions: Vec<String>,
    /// Where it stands, as far as RailCraft knows; null when unknown
    /// (never switched from RailCraft, or switching was interrupted).
    pub position: Option<String>,
    /// `position` as an index into `positions`.
    pub position_index: Option<usize>,
    /// The position it is switching to right now.
    pub moving_to: Option<String>,
    pub moving_to_index: Option<usize>,
    /// Who holds it (a train's route); it can't be switched until released.
    pub locked_by: Option<String>,
    /// False when no decoder address is set: it can't be switched.
    pub has_decoder: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LocoState {
    pub loco: LocoAddress,
    /// 0 (stopped) to 1000 (top speed).
    pub speed: u16,
    pub direction: Direction,
    /// Functions that are on.
    pub functions_on: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FeedbackState {
    pub module: u16,
    pub contact: u16,
    pub occupied: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LogKind {
    Info,
    /// A request that was refused.
    Refused,
    /// Something went wrong: connection lost, a command failed.
    Warning,
    /// Emergency stop, short circuit.
    Alarm,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LogEntry {
    /// Increasing number; ask for entries after the last one you saw.
    pub seq: u64,
    /// Milliseconds since the controller started.
    pub at_ms: u64,
    pub kind: LogKind,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, JsonSchema)]
pub struct Snapshot {
    /// Goes up with every change.
    pub revision: u64,
    /// The command station, when connected.
    pub station: Option<String>,
    pub power: Power,
    pub switches: Vec<SwitchState>,
    pub locos: Vec<LocoState>,
    /// Contacts that have reported, occupied or not.
    pub feedback: Vec<FeedbackState>,
    /// The most recent log entries, oldest first.
    pub log: Vec<LogEntry>,
}

impl Snapshot {
    pub fn log_since(&self, seq: u64) -> Vec<LogEntry> {
        self.log.iter().filter(|e| e.seq > seq).cloned().collect()
    }
}
