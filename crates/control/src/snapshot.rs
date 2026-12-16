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
    /// Logical name, e.g. "SS1-3"; null when it has none.
    pub name: Option<String>,
    /// The area it belongs to (station, shadow station…), or null.
    pub area: Option<String>,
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

/// A train on the layout.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TrainState {
    /// Collection item or set id, or the address for a loco not in the collection.
    pub key: String,
    pub name: String,
    pub loco: LocoAddress,
    pub length_mm: f64,
    /// The block its front is in.
    pub block: u64,
    pub block_name: String,
    /// Every block it is in, front first.
    pub blocks: Vec<u64>,
    /// The block it runs into next, once reserved.
    pub next_block: Option<String>,
    /// 0 (stopped) to 1000.
    pub speed: u16,
    /// The speed asked for (by hand or by its destination).
    pub wanted_speed: u16,
    pub direction: Direction,
    /// Where it is going, when it has a destination.
    pub destination: Option<String>,
    /// The blocks still to go through to the destination.
    pub route: Vec<String>,
    /// Why it stands still although it should run.
    pub waiting: Option<String>,
    /// Where on the layout the end it faces is, mm: the way it runs.
    pub facing: [f64; 2],
    /// Where it stands on the plan: a line along the track from its front
    /// to its tail, mm (its length as the collection gives it).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub body: Vec<[f64; 2]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct BlockState {
    pub id: u64,
    pub name: String,
    pub length_mm: f64,
    /// Reported occupied by the track.
    pub occupied: bool,
    /// The train in it or that has reserved it.
    pub train: Option<String>,
    /// Reserved for a train that hasn't arrived yet.
    pub reserved: bool,
    /// The area it belongs to (station, line…).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area: Option<String>,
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
    pub trains: Vec<TrainState>,
    pub blocks: Vec<BlockState>,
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
