//! The controller core: plain logic, the time passed in.

use crate::config::ControlConfig;
use crate::snapshot::{FeedbackState, LocoState, LogEntry, LogKind, Power, Snapshot, SwitchState};
use railcraft_core::switches::{self, AccessoryProtocol, Port};
use railcraft_fileformat::OperatingState;
use railcraft_protocols::{Command, Direction, LocoAddress, MAX_SPEED, StationEvent};
use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

mod trains;
use trains::Train;
pub use trains::{DEFAULT_SEND_SPEED, Placement, Spot};

/// How many log entries are kept.
const LOG_SIZE: usize = 500;
/// A feedback contact must report free this long before its block counts
/// as free: wheels on dirty rails make contacts flicker.
pub const FREE_AFTER: Duration = Duration::from_millis(800);
/// Highest function number (DCC F0–F68).
const MAX_FUNCTION: u8 = 68;

/// What a person, an agent or automation asks the controller to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Stop everything: track power off. Always accepted.
    EmergencyStop,
    Power(bool),
    /// Set a turnout or slip to a position (index into its positions).
    SetSwitch {
        piece: u64,
        position: usize,
    },
    /// Drive a loco by hand: speed 0..=1000.
    Throttle {
        loco: LocoAddress,
        speed: u16,
        direction: Direction,
    },
    Function {
        loco: LocoAddress,
        function: u8,
        on: bool,
    },
    /// Put a train on the layout.
    PlaceTrain(Placement),
    /// Take a train off the layout (it must stand still).
    RemoveTrain {
        key: String,
    },
    /// Send a placed train to a block; speed 0..=1000 (default: as it
    /// runs, or 50 %).
    SendTrain {
        key: String,
        destination: u64,
        speed: Option<u16>,
    },
}

/// Why a request was refused, worded so a person or an agent knows what
/// to do about it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("no command station is connected")]
    NotConnected,
    #[error("track power is off; switch it on first")]
    PowerOff,
    #[error("piece {0} is not a turnout or slip")]
    NotASwitch(u64),
    #[error("piece {0} has no decoder address; set it up in the designer (set_switch_control)")]
    NoDecoder(u64),
    #[error("piece {piece} has no position {position}; it has {available}")]
    UnknownPosition {
        piece: u64,
        position: String,
        available: String,
    },
    #[error("turnout {name} is locked by {by}")]
    Locked { piece: u64, name: String, by: String },
    #[error("{0}")]
    Invalid(String),
    #[error("the controller did not answer in time")]
    NoAnswer,
    #[error("not operating; start operating first (start_operating, or Operate → Connect)")]
    NotOperating,
    #[error("{0}")]
    UnknownLoco(String),
}

#[derive(Debug, Clone, PartialEq)]
struct Moving {
    target: usize,
    /// Outputs still to be confirmed by the station.
    waiting: Vec<(AccessoryProtocol, u16, Port)>,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Switch {
    position: Option<usize>,
    moving: Option<Moving>,
    locked_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Loco {
    speed: u16,
    direction: Direction,
    functions: BTreeMap<u8, bool>,
}

pub struct Controller {
    config: ControlConfig,
    station: Option<String>,
    power: Power,
    switches: BTreeMap<u64, Switch>,
    locos: BTreeMap<LocoAddress, Loco>,
    feedback: BTreeMap<(u16, u16), bool>,
    /// Blocks whose contact reported free, and when they count as free.
    freeing: BTreeMap<u64, Duration>,
    log: VecDeque<LogEntry>,
    next_seq: u64,
    revision: u64,
    /// Loco names for the log (from the train collection).
    names: BTreeMap<LocoAddress, String>,
    outbox: Vec<Command>,
    state_changed: bool,
    trains: BTreeMap<String, Train>,
    /// Blocks held by a train (in them, or reserved ahead), by train key.
    reservations: BTreeMap<u64, String>,
    /// What the track reports per block.
    occupancy: BTreeMap<u64, bool>,
    /// Turnouts to release at a time, once a train has passed them.
    releases: Vec<(Duration, Vec<u64>)>,
    last_tick: Duration,
}

impl Controller {
    /// A controller for a layout, with the turnout positions saved last time.
    pub fn new(config: ControlConfig, saved: &OperatingState) -> Self {
        let switches = config
            .switches
            .iter()
            .map(|(&piece, c)| {
                let position = saved
                    .switches
                    .get(&piece)
                    .copied()
                    .filter(|&p| p < c.positions.len());
                (
                    piece,
                    Switch {
                        position,
                        ..Switch::default()
                    },
                )
            })
            .collect();
        let mut c = Self {
            config,
            station: None,
            power: Power::Unknown,
            switches,
            locos: BTreeMap::new(),
            feedback: BTreeMap::new(),
            freeing: BTreeMap::new(),
            log: VecDeque::new(),
            next_seq: 1,
            revision: 1,
            names: BTreeMap::new(),
            outbox: Vec::new(),
            state_changed: false,
            trains: BTreeMap::new(),
            reservations: BTreeMap::new(),
            occupancy: BTreeMap::new(),
            releases: Vec::new(),
            last_tick: Duration::ZERO,
        };
        for t in &saved.trains {
            c.restore_train(t);
        }
        c.log.clear();
        c.state_changed = false;
        c
    }

    /// The heartbeat: trains are followed and driven safely.
    pub fn tick(&mut self, now: Duration) {
        let due: Vec<u64> = self
            .freeing
            .iter()
            .filter(|(_, t)| **t <= now)
            .map(|(b, _)| *b)
            .collect();
        for block in due {
            self.freeing.remove(&block);
            self.occupancy(block, false, now);
            self.changed();
        }
        self.tick_trains(now);
    }

    /// The layout changed in the designer: take the new switch settings,
    /// keeping what is known about switches that are still there.
    pub fn reconfigure(&mut self, config: ControlConfig) {
        if config == self.config {
            return;
        }
        let mut old = std::mem::take(&mut self.switches);
        self.switches = config
            .switches
            .iter()
            .map(|(&piece, c)| {
                let mut s = old.remove(&piece).unwrap_or_default();
                if s.position.is_some_and(|p| p >= c.positions.len()) {
                    s.position = None;
                }
                (piece, s)
            })
            .collect();
        self.config = config;
        self.state_changed = true;
        self.changed();
    }

    // --- Requests ----------------------------------------------------------------

    /// Handle a request; `Ok` carries a short description of what was done.
    /// Refusals are logged too.
    pub fn handle(&mut self, request: Request, now: Duration) -> Result<String, Refusal> {
        let r = self.decide(request, now);
        if let Err(refusal) = &r {
            self.log(now, LogKind::Refused, format!("Refused: {refusal}"));
        }
        r
    }

    fn decide(&mut self, request: Request, now: Duration) -> Result<String, Refusal> {
        match request {
            Request::EmergencyStop => {
                self.emergency_stop(now, "Emergency stop");
                Ok("Emergency stop: track power is off and all trains stand still.".into())
            }
            Request::Power(on) => {
                self.check_connected()?;
                self.outbox.push(Command::Power(on));
                if !on {
                    self.stop_all(now);
                    self.stop_trains(now);
                }
                // Switching on is logged when the station confirms it.
                let text = format!("Track power {}.", if on { "on" } else { "off" });
                if !on {
                    self.log(now, LogKind::Info, text.clone());
                }
                Ok(text)
            }
            Request::SetSwitch { piece, position } => self.set_switch(piece, position, now),
            Request::Throttle {
                loco,
                speed,
                direction,
            } => {
                self.check_running()?;
                check_loco(loco)?;
                if speed > MAX_SPEED {
                    return Err(Refusal::Invalid(format!("speed is 0–{MAX_SPEED}, not {speed}")));
                }
                // A train on the layout is driven safely.
                if let Some(key) = self.train_by_loco(loco) {
                    return self.drive_train(&key, speed, direction, now);
                }
                self.loco_changed(loco, Some(speed), Some(direction), "", now);
                self.outbox.push(Command::LocoSpeed {
                    loco,
                    speed,
                    direction,
                });
                Ok(format!("{loco}: speed {speed}, {direction:?}.").to_lowercase())
            }
            Request::PlaceTrain(p) => {
                self.check_connected()?;
                self.place_train(p, now)
            }
            Request::RemoveTrain { key } => self.remove_train(&key, now),
            Request::SendTrain {
                key,
                destination,
                speed,
            } => {
                self.check_running()?;
                if !self.trains.contains_key(&key) {
                    return Err(Refusal::Invalid(format!(
                        "{key} is not on the layout; place it on a block first"
                    )));
                }
                self.send_train(&key, destination, speed, now)
            }
            Request::Function { loco, function, on } => {
                self.check_running()?;
                check_loco(loco)?;
                if function > MAX_FUNCTION {
                    return Err(Refusal::Invalid(format!(
                        "functions are F0–F{MAX_FUNCTION}, not F{function}"
                    )));
                }
                self.function_changed(loco, function, on, "", now);
                self.outbox.push(Command::LocoFunction { loco, function, on });
                Ok(format!("{loco}: F{function} {}.", if on { "on" } else { "off" }))
            }
        }
    }

    fn check_connected(&self) -> Result<(), Refusal> {
        if self.station.is_none() {
            return Err(Refusal::NotConnected);
        }
        Ok(())
    }

    /// Connected and track power on.
    fn check_running(&self) -> Result<(), Refusal> {
        self.check_connected()?;
        if self.power != Power::On {
            return Err(Refusal::PowerOff);
        }
        Ok(())
    }

    fn set_switch(&mut self, piece: u64, position: usize, now: Duration) -> Result<String, Refusal> {
        let config = self
            .config
            .switches
            .get(&piece)
            .ok_or(Refusal::NotASwitch(piece))?;
        let Some(name) = config.positions.get(position).map(|p| p.name.clone()) else {
            return Err(Refusal::UnknownPosition {
                piece,
                position: position.to_string(),
                available: config
                    .positions
                    .iter()
                    .enumerate()
                    .map(|(i, p)| format!("{i} ({})", p.name))
                    .collect::<Vec<_>>()
                    .join(", "),
            });
        };
        let control = config.control.clone().ok_or(Refusal::NoDecoder(piece))?;
        let outputs = switches::outputs(&control, &config.positions, position);
        let state = self.switches.entry(piece).or_default();
        if let Some(by) = state.locked_by.clone() {
            return Err(Refusal::Locked {
                piece,
                name: self.switch_name(piece),
                by: self.train_name(&by),
            });
        }
        let _ = outputs;
        self.check_running()?;
        self.switch_to(piece, position);
        let text = format!("Switching {} to {name}.", self.switch_name(piece));
        self.log(now, LogKind::Info, text.clone());
        Ok(text)
    }

    /// Names to use for locos in the log.
    pub fn set_names(&mut self, names: BTreeMap<LocoAddress, String>) {
        self.names = names;
    }

    fn name(&self, loco: LocoAddress) -> String {
        self.names.get(&loco).cloned().unwrap_or_else(|| loco.to_string())
    }

    /// Apply a new speed and/or direction and log what it means: starting,
    /// stopping, turning round. Speed changes while running aren't logged.
    fn loco_changed(
        &mut self,
        loco: LocoAddress,
        speed: Option<u16>,
        direction: Option<Direction>,
        source: &str,
        now: Duration,
    ) {
        let old = self.locos.get(&loco).cloned().unwrap_or_default();
        let l = self.locos.entry(loco).or_default();
        if let Some(s) = speed {
            l.speed = s;
        }
        if let Some(d) = direction {
            l.direction = d;
        }
        let new = l.clone();
        self.changed();
        let name = self.name(loco);
        let way = |d: Direction| match d {
            Direction::Forward => "forward",
            Direction::Reverse => "reverse",
        };
        let percent = |s: u16| (s as f64 / MAX_SPEED as f64 * 100.0).round();
        let text = if old.speed == 0 && new.speed > 0 {
            format!(
                "{name} starts {} at {:.0} %{source}.",
                way(new.direction),
                percent(new.speed)
            )
        } else if old.speed > 0 && new.speed == 0 {
            format!("{name} stops{source}.")
        } else if old.direction != new.direction {
            format!("{name} turns to {}{source}.", way(new.direction))
        } else {
            return;
        };
        self.log(now, LogKind::Info, text);
    }

    fn function_changed(&mut self, loco: LocoAddress, function: u8, on: bool, source: &str, now: Duration) {
        let l = self.locos.entry(loco).or_default();
        let was = l.functions.insert(function, on).unwrap_or(false);
        self.changed();
        if was != on {
            let name = self.name(loco);
            self.log(
                now,
                LogKind::Info,
                format!("{name}: F{function} {}{source}.", if on { "on" } else { "off" }),
            );
        }
    }

    /// Send the commands that put a switch in a position (no checks).
    fn switch_to(&mut self, piece: u64, position: usize) {
        let Some(config) = self.config.switches.get(&piece) else {
            return;
        };
        let Some(control) = config.control.clone() else {
            return;
        };
        let outputs = switches::outputs(&control, &config.positions, position);
        let state = self.switches.entry(piece).or_default();
        state.moving = Some(Moving {
            target: position,
            waiting: outputs
                .iter()
                .map(|&(address, port)| (control.protocol, address, port))
                .collect(),
        });
        for (address, port) in outputs {
            self.outbox.push(Command::Accessory {
                protocol: control.protocol,
                address,
                port,
                duration_ms: control.switch_time_ms,
            });
        }
        self.changed();
    }

    /// How messages call a turnout: its name, else "#<piece id>".
    pub(crate) fn switch_name(&self, piece: u64) -> String {
        self.config
            .switches
            .get(&piece)
            .map_or_else(|| format!("#{piece}"), |c| c.display())
    }

    /// Hold a switch for `owner` (a train's route): nobody can switch it
    /// until it is released.
    pub fn lock_switch(&mut self, piece: u64, owner: &str) -> Result<(), Refusal> {
        let name = self.switch_name(piece);
        let s = self.switches.get_mut(&piece).ok_or(Refusal::NotASwitch(piece))?;
        match &s.locked_by {
            Some(by) if by != owner => Err(Refusal::Locked {
                piece,
                name,
                by: by.clone(),
            }),
            _ => {
                s.locked_by = Some(owner.to_owned());
                self.changed();
                Ok(())
            }
        }
    }

    pub fn unlock_switch(&mut self, piece: u64) {
        if let Some(s) = self.switches.get_mut(&piece)
            && s.locked_by.take().is_some()
        {
            self.changed();
        }
    }

    fn emergency_stop(&mut self, now: Duration, reason: &str) {
        self.outbox.push(Command::EmergencyStop);
        self.stop_all(now);
        self.stop_trains(now);
        self.log(now, LogKind::Alarm, format!("{reason}: track power off."));
    }

    /// Power is (going) off: no loco moves, switching is interrupted.
    fn stop_all(&mut self, _now: Duration) {
        self.power = Power::Off;
        for l in self.locos.values_mut() {
            l.speed = 0;
        }
        self.interrupt_switching();
        self.changed();
    }

    /// Switches that were moving may have stopped halfway: unknown.
    fn interrupt_switching(&mut self) {
        for s in self.switches.values_mut() {
            if s.moving.take().is_some() {
                s.position = None;
                self.state_changed = true;
            }
        }
    }

    // --- Events from the command station -----------------------------------------

    pub fn on_station(&mut self, event: StationEvent, now: Duration) {
        match event {
            StationEvent::Connected { name } => {
                self.log(now, LogKind::Info, format!("Connected to {name}."));
                self.station = Some(name);
                self.power = Power::Unknown;
            }
            StationEvent::Disconnected { reason } => {
                if self.station.take().is_some() || self.power != Power::Unknown {
                    self.log(
                        now,
                        LogKind::Warning,
                        format!("Command station not connected: {reason}."),
                    );
                }
                self.power = Power::Unknown;
                self.interrupt_switching();
            }
            StationEvent::Power(on) => {
                let new = if on { Power::On } else { Power::Off };
                if new != self.power {
                    if !on {
                        // Off from the handheld or a short circuit.
                        for l in self.locos.values_mut() {
                            l.speed = 0;
                        }
                        self.interrupt_switching();
                        self.stop_trains(now);
                    }
                    self.power = new;
                    self.log(
                        now,
                        LogKind::Info,
                        format!("Track power is {}.", if on { "on" } else { "off" }),
                    );
                }
            }
            StationEvent::LocoSpeed { loco, speed } => {
                self.loco_changed(loco, Some(speed.min(MAX_SPEED)), None, " on the handheld", now);
            }
            StationEvent::LocoDirection { loco, direction } => {
                // Märklin decoders stop when the direction changes.
                self.loco_changed(loco, Some(0), Some(direction), " on the handheld", now);
            }
            StationEvent::LocoFunction { loco, function, on } => {
                self.function_changed(loco, function, on, " on the handheld", now);
            }
            StationEvent::Feedback {
                module,
                contact,
                occupied,
            } => {
                self.feedback.insert((module, contact), occupied);
                if let Some(&block) = self.config.feedback.get(&(module, contact)) {
                    if occupied {
                        // Still occupied after a flicker: nothing changed.
                        let flicker = self.freeing.remove(&block).is_some();
                        if !flicker && self.occupancy.get(&block) != Some(&true) {
                            self.occupancy(block, true, now);
                        }
                    } else if self.occupancy.get(&block) == Some(&true) {
                        self.freeing.insert(block, now + FREE_AFTER);
                    }
                }
            }
            StationEvent::AccessoryDone {
                protocol,
                address,
                port,
            } => self.accessory_done((protocol, address, port), now),
            StationEvent::Occupancy { block, occupied } => self.occupancy(block, occupied, now),
            StationEvent::Failed { command, error } => {
                self.log(now, LogKind::Warning, format!("{command} failed: {error}"));
            }
        }
        self.changed();
    }

    fn accessory_done(&mut self, output: (AccessoryProtocol, u16, Port), now: Duration) {
        let mut finished = Vec::new();
        for (&piece, s) in &mut self.switches {
            if let Some(m) = &mut s.moving
                && let Some(i) = m.waiting.iter().position(|w| *w == output)
            {
                m.waiting.remove(i);
                if m.waiting.is_empty() {
                    s.position = Some(m.target);
                    s.moving = None;
                    finished.push((piece, s.position));
                }
            }
        }
        for (piece, position) in finished {
            self.state_changed = true;
            let name = position
                .and_then(|p| self.config.switches.get(&piece)?.positions.get(p))
                .map_or("?", |p| p.name.as_str())
                .to_owned();
            let who = self.switch_name(piece);
            self.log(now, LogKind::Info, format!("{who} is {name}."));
        }
    }

    // --- Output --------------------------------------------------------------------

    /// Commands for the command station, in the order they were decided.
    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.outbox)
    }

    /// True once after the operating state (what's saved) changed.
    pub fn take_state_changed(&mut self) -> bool {
        std::mem::take(&mut self.state_changed)
    }

    pub fn operating_state(&self) -> OperatingState {
        OperatingState {
            switches: self
                .switches
                .iter()
                .filter_map(|(&piece, s)| Some((piece, s.position?)))
                .collect(),
            trains: self.saved_trains(),
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            revision: self.revision,
            station: self.station.clone(),
            power: self.power,
            switches: self
                .config
                .switches
                .values()
                .map(|c| {
                    let s = self.switches.get(&c.piece).cloned().unwrap_or_default();
                    let name = |i: usize| c.positions.get(i).map(|p| p.name.clone());
                    SwitchState {
                        piece: c.piece,
                        name: c.name.clone(),
                        area: c.area.as_ref().map(|a| a.0.clone()),
                        article: c.article.clone(),
                        positions: c.positions.iter().map(|p| p.name.clone()).collect(),
                        position: s.position.and_then(name),
                        position_index: s.position,
                        moving_to: s.moving.as_ref().and_then(|m| name(m.target)),
                        moving_to_index: s.moving.map(|m| m.target),
                        locked_by: s.locked_by,
                        has_decoder: c.control.is_some(),
                    }
                })
                .collect(),
            locos: self
                .locos
                .iter()
                .map(|(&loco, l)| LocoState {
                    loco,
                    speed: l.speed,
                    direction: l.direction,
                    functions_on: l
                        .functions
                        .iter()
                        .filter(|(_, on)| **on)
                        .map(|(f, _)| *f)
                        .collect(),
                })
                .collect(),
            feedback: self
                .feedback
                .iter()
                .map(|(&(module, contact), &occupied)| FeedbackState {
                    module,
                    contact,
                    occupied,
                })
                .collect(),
            log: self.log.iter().cloned().collect(),
            trains: self.train_states(),
            blocks: self.block_states(),
        }
    }

    fn changed(&mut self) {
        self.revision += 1;
    }

    fn log(&mut self, now: Duration, kind: LogKind, text: String) {
        self.log.push_back(LogEntry {
            seq: self.next_seq,
            at_ms: now.as_millis() as u64,
            kind,
            text,
        });
        self.next_seq += 1;
        while self.log.len() > LOG_SIZE {
            self.log.pop_front();
        }
        self.changed();
    }
}

fn check_loco(loco: LocoAddress) -> Result<(), Refusal> {
    let max = loco.protocol.max_address();
    if loco.address == 0 || loco.address > max {
        return Err(Refusal::Invalid(format!(
            "{:?} loco addresses are 1–{max}, not {}",
            loco.protocol, loco.address
        )));
    }
    Ok(())
}

#[cfg(test)]
mod scenarios;
#[cfg(test)]
mod tests;
