//! Operating a layout: the controller for the layout that is open, shared
//! by the designer's Operate mode and its MCP server. Everything a person
//! or an agent does while operating goes through here.

use crate::blocks::BlockGraph;
use crate::locos::{self, DEFAULT_LOCO_LENGTH, Loco, LocoFunction, TrainSet};
use crate::sim::{SharedSim, SimWorld, TrackSimulator};
use crate::snapshot::{BlockState, FeedbackState, LogEntry, Power, Snapshot, SwitchState, TrainState};
use crate::{ControlConfig, ControllerHandle, Placement, Refusal, Request, Spot};
use railcraft_core::track::End;
use railcraft_core::{Layout, PieceId};
use railcraft_fileformat::{OperatingFile, OperatingState};
use railcraft_protocols::{Direction, LocoAddress, MAX_SPEED, MarklinCan, Station};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Which command station to drive the layout with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StationChoice {
    /// A pretend command station with pretend trains that run on the
    /// layout: to try things without hardware.
    #[default]
    Simulator,
    /// Märklin CAN over the network (a Central Station, or a Gleisbox
    /// through a gateway such as the SRSEII), at the address set for the
    /// layout (`set_command_station`; "modellbahn" over TCP when not set).
    MarklinCan,
}

impl StationChoice {
    pub const ALL: [Self; 2] = [Self::Simulator, Self::MarklinCan];

    pub fn label(self) -> &'static str {
        match self {
            Self::Simulator => "Simulator",
            Self::MarklinCan => "Märklin CAN (network)",
        }
    }

    fn open(self, sim: &SharedSim, layout: &Layout) -> Box<dyn Station> {
        match self {
            Self::Simulator => Box::new(TrackSimulator::new(sim.clone())),
            Self::MarklinCan => Box::new(MarklinCan::new(layout.station.clone().unwrap_or_default())),
        }
    }
}

/// Called after every change, e.g. to repaint the window.
pub type Notify = Arc<dyn Fn() + Send + Sync>;

pub type SharedOperation = Arc<Operation>;

#[derive(Default)]
struct Inner {
    handle: Option<Arc<ControllerHandle>>,
    station: Option<StationChoice>,
    locos: Vec<Loco>,
    sets: Vec<TrainSet>,
    locos_error: Option<String>,
    /// The simulated world, when operating with the simulator.
    sim: Option<SharedSim>,
    blocks: BlockGraph,
}

pub struct Operation {
    inner: Mutex<Inner>,
    /// The train collection locos come from.
    collection: Option<PathBuf>,
    notify: Notify,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FunctionView {
    pub number: u8,
    pub label: String,
    pub role: String,
    pub on: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LocoView {
    /// Item id in the collection; null for a loco driven by address only.
    pub id: Option<String>,
    pub name: String,
    pub address: LocoAddress,
    pub other_addresses: Vec<LocoAddress>,
    /// 0–100.
    pub speed_percent: f64,
    pub direction: Direction,
    /// Known functions (from the collection) and any other that is on.
    pub functions: Vec<FunctionView>,
    pub max_speed_kmh: Option<f64>,
    /// Length over buffers, mm, when known.
    pub length_mm: Option<f64>,
}

/// Everything about operating, for the window and for agents.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct OperationView {
    /// False until operating is started.
    pub operating: bool,
    /// The command station chosen.
    pub station: Option<StationChoice>,
    /// The command station's name once connected.
    pub connected_to: Option<String>,
    pub power: Power,
    /// Turnouts and slips, where they stand.
    pub switches: Vec<SwitchState>,
    /// Locos from the train collection (and any driven by address).
    pub locos: Vec<LocoView>,
    pub feedback: Vec<FeedbackState>,
    /// Trains on the layout: where they are, where they go, what they wait for.
    pub trains: Vec<TrainState>,
    /// Blocks: occupied, reserved, by which train.
    pub blocks: Vec<BlockState>,
    /// Sets from the train collection that can be put on the layout.
    pub sets: Vec<TrainSet>,
    /// Log entries after `log_since`, oldest first.
    pub log: Vec<LogEntry>,
    /// The train collection locos come from.
    pub collection: Option<String>,
    /// Why locos couldn't be read from the collection.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collection_error: Option<String>,
}

impl Operation {
    pub fn new(collection: Option<PathBuf>, notify: Notify) -> Self {
        let op = Self {
            inner: Mutex::new(Inner::default()),
            collection,
            notify,
        };
        op.reload_locos();
        op
    }

    pub fn shared(self) -> SharedOperation {
        Arc::new(self)
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Start operating a layout with a command station. Turnout positions
    /// saved next to `layout_path` are restored and kept up to date there.
    /// An operation already running is stopped first.
    pub fn start(&self, layout: &Layout, layout_path: Option<&Path>, station: StationChoice) -> String {
        self.stop();
        let state_path = layout_path.map(OperatingFile::path_for);
        let saved = state_path
            .as_deref()
            .and_then(|p| OperatingFile::load_or_default(p).ok())
            .map(|f| f.state)
            .unwrap_or_default();
        let save = move |state: OperatingState| {
            if let Some(p) = &state_path {
                OperatingFile::new(state).save(p).ok();
            }
        };
        let notify = self.notify.clone();
        let config = ControlConfig::from_layout(layout);
        let mut world = SimWorld::new(layout, &saved.switches);
        for t in &saved.trains {
            if let Some(loco) = locos::parse_address(&t.loco) {
                let toward = (PieceId(t.toward.0), t.toward.1);
                let orientation = if t.reversed {
                    Direction::Reverse
                } else {
                    Direction::Forward
                };
                // The blocks may have changed since it was saved: put it
                // where the controller will (it checks the same).
                let Some(block) = config
                    .blocks
                    .blocks
                    .get(&t.block)
                    .filter(|b| b.ends.contains(&toward))
                else {
                    continue;
                };
                let room = config.blocks.length(block.id) - t.length_mm;
                if room < crate::sim::HEAD_MARGIN {
                    continue;
                }
                let p = Placement {
                    key: t.key.clone(),
                    name: t.name.clone(),
                    loco,
                    length: t.length_mm,
                    max_kmh: t.max_kmh,
                    block: t.block,
                    toward,
                    gap: t.gap_mm.unwrap_or(crate::sim::HEAD_MARGIN).clamp(0.0, room),
                };
                world.place(&p, orientation);
            }
        }
        // Its occupancy reports for the trains just put back reach the
        // controller with the first poll.
        let sim = world.shared();
        let blocks = config.blocks.clone();
        let handle =
            ControllerHandle::start(config, &saved, station.open(&sim, layout), save, move || notify());
        {
            let mut inner = self.inner();
            inner.handle = Some(Arc::new(handle));
            inner.station = Some(station);
            // Only the simulator moves pretend trains.
            inner.sim = (station == StationChoice::Simulator).then_some(sim);
            inner.blocks = blocks;
        }
        self.reload_locos();
        (self.notify)();
        match station {
            StationChoice::Simulator => {
                "Operating with the simulator. Switch track power on to drive.".into()
            }
            StationChoice::MarklinCan => format!(
                "Connecting to {}. Switch track power on to drive once connected.",
                layout.station.clone().unwrap_or_default().host
            ),
        }
    }

    /// Stop operating: track power off, connection closed.
    pub fn stop(&self) -> String {
        let handle = {
            let mut inner = self.inner();
            inner.station = None;
            inner.sim = None;
            inner.handle.take()
        };
        let Some(handle) = handle else {
            return "Not operating.".into();
        };
        handle.request(Request::EmergencyStop).ok();
        drop(handle);
        (self.notify)();
        "Stopped operating; track power is off.".into()
    }

    pub fn is_running(&self) -> bool {
        self.inner().handle.is_some()
    }

    fn handle(&self) -> Result<Arc<ControllerHandle>, Refusal> {
        self.inner().handle.clone().ok_or(Refusal::NotOperating)
    }

    pub fn request(&self, request: Request) -> Result<String, Refusal> {
        self.handle()?.request(request)
    }

    pub fn snapshot(&self) -> Option<Arc<Snapshot>> {
        self.inner().handle.as_ref().map(|h| h.snapshot())
    }

    /// The layout changed in the designer.
    pub fn reconfigure(&self, layout: &Layout) {
        let mut inner = self.inner();
        if let Some(h) = inner.handle.clone() {
            let config = ControlConfig::from_layout(layout);
            if config.blocks != inner.blocks {
                inner.blocks = config.blocks.clone();
                if let Some(sim) = &inner.sim {
                    sim.lock().expect("simulator").reconfigure(layout);
                }
            }
            h.reconfigure(config);
        }
    }

    /// Read the locos from the train collection again.
    pub fn reload_locos(&self) {
        let (locos, sets, error) = match &self.collection {
            None => (Vec::new(), Vec::new(), None),
            Some(p) => match locos::locos_from_collection(p) {
                Ok(l) => {
                    let (sets, error) = match locos::sets_from_collection(p, &l) {
                        Ok(s) => (s, None),
                        Err(e) => (Vec::new(), Some(e)),
                    };
                    (l, sets, error)
                }
                Err(e) => (Vec::new(), Vec::new(), Some(e)),
            },
        };
        let mut inner = self.inner();
        if let Some(h) = inner.handle.clone() {
            h.set_names(
                locos
                    .iter()
                    .flat_map(|l| {
                        std::iter::once(l.address)
                            .chain(l.other_addresses.iter().copied())
                            .map(|a| (a, l.name.clone()))
                    })
                    .collect(),
            );
        }
        inner.locos = locos;
        inner.sets = sets;
        inner.locos_error = error;
    }

    pub fn locos(&self) -> Vec<Loco> {
        self.inner().locos.clone()
    }

    pub fn sets(&self) -> Vec<TrainSet> {
        self.inner().sets.clone()
    }

    pub fn block_graph(&self) -> BlockGraph {
        self.inner().blocks.clone()
    }

    /// A block by id or name (or a unique part of its name).
    pub fn find_block(&self, what: &str) -> Result<u64, Refusal> {
        let graph = &self.inner().blocks;
        let want = what.trim().to_lowercase();
        if let Ok(id) = want.parse::<u64>()
            && graph.blocks.contains_key(&id)
        {
            return Ok(id);
        }
        if let Some(b) = graph.blocks.values().find(|b| b.name.to_lowercase() == want) {
            return Ok(b.id);
        }
        let partial: Vec<_> = graph
            .blocks
            .values()
            .filter(|b| b.name.to_lowercase().contains(&want))
            .collect();
        let all = || {
            graph
                .blocks
                .values()
                .map(|b| format!("{} ({})", b.name, b.id))
                .collect::<Vec<_>>()
                .join(", ")
        };
        match partial.as_slice() {
            [b] => Ok(b.id),
            [] if graph.blocks.is_empty() => Err(Refusal::Invalid(
                "the layout has no blocks; make blocks in the designer first".into(),
            )),
            [] => Err(Refusal::Invalid(format!(
                "no block '{what}'; the blocks are: {}",
                all()
            ))),
            _ => Err(Refusal::Invalid(format!(
                "'{what}' could be several blocks: {}",
                all()
            ))),
        }
    }

    /// What to put on the layout: a set (by id or name) or a loco.
    fn placement_for(&self, what: &str) -> Result<(String, String, Loco, f64, Option<f64>), Refusal> {
        let want = what.trim().to_lowercase();
        let sets = self.sets();
        let set = sets
            .iter()
            .find(|s| s.id == what.trim() || s.name.to_lowercase() == want)
            .or_else(|| {
                let partial: Vec<_> = sets
                    .iter()
                    .filter(|s| s.name.to_lowercase().contains(&want))
                    .collect();
                let locos_match = self.locos().iter().any(|l| l.name.to_lowercase().contains(&want));
                (partial.len() == 1 && !locos_match).then(|| partial[0])
            });
        if let Some(s) = set {
            let loco = self.find_loco(&s.loco)?;
            return Ok((s.id.clone(), s.name.clone(), loco, s.length_mm, s.max_speed_kmh));
        }
        let loco = self.find_loco(what)?;
        let key = loco.id.clone().unwrap_or_else(|| loco.address.to_string());
        let length = loco.length_mm.unwrap_or(DEFAULT_LOCO_LENGTH);
        Ok((key, loco.name.clone(), loco.clone(), length, loco.max_speed_kmh))
    }

    /// Put a loco or a set on a block. It faces `toward`: an end of the
    /// block (None: the block's first end), and stands at `spot` in it.
    pub fn place_train_at(
        &self,
        what: &str,
        block: u64,
        toward: Option<End>,
        spot: Spot,
    ) -> Result<String, Refusal> {
        let (key, name, loco, length, max_kmh) = self.placement_for(what)?;
        let toward = match toward {
            Some(t) => t,
            None => *self
                .inner()
                .blocks
                .blocks
                .get(&block)
                .and_then(|b| b.ends.first())
                .ok_or_else(|| Refusal::Invalid(format!("block {block} has no ends")))?,
        };
        // A train already on the layout with this loco is replaced (moved).
        let existing = self.snapshot().and_then(|s| {
            s.trains
                .iter()
                .find(|t| t.loco == loco.address)
                .map(|t| t.key.clone())
        });
        if let Some(k) = existing.filter(|k| *k != key) {
            self.request(Request::RemoveTrain { key: k.clone() })?;
            if let Some(sim) = &self.inner().sim {
                sim.lock().expect("simulator").remove(&k);
            }
        }
        let block_length = self.inner().blocks.length(block);
        let placement = Placement {
            key,
            name,
            loco: loco.address,
            length,
            max_kmh,
            block,
            toward,
            gap: spot.gap(block_length, length),
        };
        let text = self.request(Request::PlaceTrain(placement.clone()))?;
        if let Some(sim) = &self.inner().sim {
            sim.lock()
                .expect("simulator")
                .place(&placement, Direction::Forward);
        }
        Ok(text)
    }

    /// Put a loco or a set on a block, facing the end that leads towards
    /// block `facing` (None: the block's first end).
    pub fn place_train(
        &self,
        what: &str,
        block: &str,
        facing: Option<&str>,
        spot: Spot,
    ) -> Result<String, Refusal> {
        let block = self.find_block(block)?;
        let toward = match facing {
            None => None,
            Some(f) => {
                let other = self.find_block(f)?;
                let graph = self.block_graph();
                Some(graph.end_toward(block, other).ok_or_else(|| {
                    Refusal::Invalid(format!(
                        "{} doesn't lead to {}",
                        graph.name(block),
                        graph.name(other)
                    ))
                })?)
            }
        };
        self.place_train_at(what, block, toward, spot)
    }

    /// A train on the layout by key, name (or a unique part) or its loco.
    pub fn find_train(&self, what: &str) -> Result<TrainState, Refusal> {
        let trains = self.snapshot().map(|s| s.trains.clone()).unwrap_or_default();
        let want = what.trim().to_lowercase();
        if let Some(t) = trains
            .iter()
            .find(|t| t.key == what.trim() || t.name.to_lowercase() == want)
        {
            return Ok(t.clone());
        }
        if let Ok(loco) = self.find_loco(what)
            && let Some(t) = trains.iter().find(|t| t.loco == loco.address)
        {
            return Ok(t.clone());
        }
        let partial: Vec<_> = trains
            .iter()
            .filter(|t| t.name.to_lowercase().contains(&want))
            .collect();
        match partial.as_slice() {
            [t] => Ok((*t).clone()),
            _ => Err(Refusal::Invalid(format!(
                "no train '{what}' on the layout; on it are: {}",
                if trains.is_empty() {
                    "(none; place one with place_train)".to_owned()
                } else {
                    trains
                        .iter()
                        .map(|t| t.name.clone())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            ))),
        }
    }

    pub fn remove_train(&self, what: &str) -> Result<String, Refusal> {
        let t = self.find_train(what)?;
        let text = self.request(Request::RemoveTrain { key: t.key.clone() })?;
        if let Some(sim) = &self.inner().sim {
            sim.lock().expect("simulator").remove(&t.key);
        }
        Ok(text)
    }

    /// Send a train to a block; speed in percent (default: as it runs, or 50 %).
    pub fn send_train(
        &self,
        what: &str,
        destination: &str,
        speed_percent: Option<f64>,
    ) -> Result<String, Refusal> {
        let t = self.find_train(what)?;
        let destination = self.find_block(destination)?;
        if let Some(p) = speed_percent
            && !(1.0..=100.0).contains(&p)
        {
            return Err(Refusal::Invalid(format!("speed is 1–100 %, not {p}")));
        }
        self.request(Request::SendTrain {
            key: t.key,
            destination,
            speed: speed_percent.map(|p| (p / 100.0 * MAX_SPEED as f64).round() as u16),
        })
    }

    /// A loco by collection id, name (or a unique part of it) or address
    /// ("MM 21", "DCC 212").
    pub fn find_loco(&self, what: &str) -> Result<Loco, Refusal> {
        let locos = self.locos();
        let want = what.trim().to_lowercase();
        if let Some(l) = locos
            .iter()
            .find(|l| l.id.as_deref() == Some(what.trim()) || l.name.to_lowercase() == want)
        {
            return Ok(l.clone());
        }
        if let Some(address) = locos::parse_address(what) {
            return Ok(locos
                .iter()
                .find(|l| l.address == address || l.other_addresses.contains(&address))
                .cloned()
                .unwrap_or_else(|| Loco::by_address(address)));
        }
        let partial: Vec<&Loco> = locos
            .iter()
            .filter(|l| l.name.to_lowercase().contains(&want))
            .collect();
        match partial.as_slice() {
            [l] => Ok((*l).clone()),
            [] => Err(Refusal::UnknownLoco(format!(
                "no loco '{what}'; the locos are: {}. Or give an address like \"MM 21\" or \"DCC 212\"",
                names(&locos)
            ))),
            many => Err(Refusal::UnknownLoco(format!(
                "'{what}' could be {}; give more of the name",
                names(&many.iter().map(|l| (*l).clone()).collect::<Vec<_>>())
            ))),
        }
    }

    /// Drive a loco: speed in percent of its top speed; `direction` None
    /// keeps the direction it has.
    pub fn drive(
        &self,
        loco: &str,
        speed_percent: f64,
        direction: Option<Direction>,
    ) -> Result<String, Refusal> {
        let loco = self.find_loco(loco)?;
        if !(0.0..=100.0).contains(&speed_percent) {
            return Err(Refusal::Invalid(format!("speed is 0–100 %, not {speed_percent}")));
        }
        let direction = direction.unwrap_or_else(|| self.direction_of(loco.address));
        let speed = (speed_percent / 100.0 * MAX_SPEED as f64).round() as u16;
        self.request(Request::Throttle {
            loco: loco.address,
            speed,
            direction,
        })?;
        Ok(format!(
            "{}: {speed_percent:.0} %, {}.",
            loco.name,
            match direction {
                Direction::Forward => "forward",
                Direction::Reverse => "reverse",
            }
        ))
    }

    fn direction_of(&self, address: LocoAddress) -> Direction {
        self.snapshot()
            .and_then(|s| s.locos.iter().find(|l| l.loco == address).map(|l| l.direction))
            .unwrap_or_default()
    }

    /// Switch a function on or off: by number ("3", "F3") or by role or
    /// label from the collection ("horn", "headlights").
    pub fn set_function(&self, loco: &str, function: &str, on: bool) -> Result<String, Refusal> {
        let loco = self.find_loco(loco)?;
        let f = function.trim();
        let number = f
            .trim_start_matches(['F', 'f'])
            .parse::<u8>()
            .ok()
            .or_else(|| loco.function(f))
            .ok_or_else(|| {
                Refusal::Invalid(format!(
                    "{} has no function '{function}'; give a number (F0–F68) or one of: {}",
                    loco.name,
                    if loco.functions.is_empty() {
                        "(none described in the collection)".to_owned()
                    } else {
                        loco.functions
                            .iter()
                            .map(|f| format!("F{} {}", f.number, f.role))
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                ))
            })?;
        self.request(Request::Function {
            loco: loco.address,
            function: number,
            on,
        })?;
        Ok(format!(
            "{}: F{number} {}.",
            loco.name,
            if on { "on" } else { "off" }
        ))
    }

    /// Set a turnout or slip (by name, "SS1-3", or piece id) by position
    /// name ("straight", "diverging", "left", "right") or index.
    pub fn set_switch(&self, switch: &str, position: &str) -> Result<String, Refusal> {
        let snapshot = self.handle()?.snapshot();
        let want = switch.trim();
        let switch = snapshot
            .switches
            .iter()
            .find(|s| s.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(want)))
            .or_else(|| {
                let id: u64 = want.trim_start_matches('#').parse().ok()?;
                snapshot.switches.iter().find(|s| s.piece == id)
            })
            .ok_or_else(|| {
                let named: Vec<&str> = snapshot
                    .switches
                    .iter()
                    .filter_map(|s| s.name.as_deref())
                    .collect();
                Refusal::Invalid(format!(
                    "no turnout '{want}'; give a name{} or a piece id",
                    if named.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", named.join(", "))
                    }
                ))
            })?;
        let piece = switch.piece;
        let p = position.trim().to_lowercase();
        let index = switch
            .positions
            .iter()
            .position(|n| *n == p)
            .or_else(|| p.parse().ok())
            .ok_or_else(|| Refusal::UnknownPosition {
                piece,
                position: format!("'{position}'"),
                available: switch.positions.join(", "),
            })?;
        self.request(Request::SetSwitch {
            piece,
            position: index,
        })
    }

    /// Set a turnout to its next position (the main route when unknown).
    pub fn toggle_switch(&self, piece: u64) -> Result<String, Refusal> {
        let snapshot = self.handle()?.snapshot();
        let switch = snapshot
            .switches
            .iter()
            .find(|s| s.piece == piece)
            .ok_or(Refusal::NotASwitch(piece))?;
        let next = match switch.moving_to_index.or(switch.position_index) {
            Some(i) => (i + 1) % switch.positions.len(),
            None => 0,
        };
        self.request(Request::SetSwitch {
            piece,
            position: next,
        })
    }

    /// One loco as the window shows it (speed, direction, functions).
    pub fn loco_view(&self, loco: &str) -> Result<LocoView, Refusal> {
        let loco = self.find_loco(loco)?;
        let snapshot = self.snapshot().map(|s| (*s).clone()).unwrap_or_default();
        Ok(loco_view(&loco, &snapshot))
    }

    pub fn view(&self, log_since: u64) -> OperationView {
        let (station, locos, locos_error) = {
            let inner = self.inner();
            (inner.station, inner.locos.clone(), inner.locos_error.clone())
        };
        let snapshot = self.snapshot().map(|s| (*s).clone()).unwrap_or_default();
        let mut views: Vec<LocoView> = locos.iter().map(|l| loco_view(l, &snapshot)).collect();
        // Locos driven by address, or from the handheld, that aren't in the collection.
        for state in &snapshot.locos {
            let known = locos
                .iter()
                .any(|l| l.address == state.loco || l.other_addresses.contains(&state.loco));
            if !known {
                views.push(loco_view(&Loco::by_address(state.loco), &snapshot));
            }
        }
        OperationView {
            operating: station.is_some(),
            station,
            connected_to: snapshot.station.clone(),
            power: snapshot.power,
            switches: snapshot.switches.clone(),
            locos: views,
            feedback: snapshot.feedback.clone(),
            trains: snapshot.trains.clone(),
            blocks: snapshot.blocks.clone(),
            sets: self.sets(),
            log: snapshot.log_since(log_since),
            collection: self.collection.as_ref().map(|p| p.display().to_string()),
            collection_error: locos_error,
        }
    }
}

fn names(locos: &[Loco]) -> String {
    if locos.is_empty() {
        return "(none in the train collection)".into();
    }
    locos
        .iter()
        .map(|l| l.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn loco_view(loco: &Loco, snapshot: &Snapshot) -> LocoView {
    let state = snapshot.locos.iter().find(|s| s.loco == loco.address);
    let on = |n: u8| state.is_some_and(|s| s.functions_on.contains(&n));
    let mut functions: Vec<FunctionView> = loco
        .functions
        .iter()
        .map(|f: &LocoFunction| FunctionView {
            number: f.number,
            label: f.label.clone(),
            role: f.role.clone(),
            on: on(f.number),
        })
        .collect();
    if let Some(s) = state {
        for &n in &s.functions_on {
            if !functions.iter().any(|f| f.number == n) {
                functions.push(FunctionView {
                    number: n,
                    label: String::new(),
                    role: "other".into(),
                    on: true,
                });
            }
        }
    }
    functions.sort_by_key(|f| f.number);
    LocoView {
        id: loco.id.clone(),
        name: loco.name.clone(),
        address: loco.address,
        other_addresses: loco.other_addresses.clone(),
        speed_percent: state.map_or(0.0, |s| {
            (s.speed as f64 / MAX_SPEED as f64 * 1000.0).round() / 10.0
        }),
        direction: state.map_or_else(Direction::default, |s| s.direction),
        functions,
        max_speed_kmh: loco.max_speed_kmh,
        length_mm: loco.length_mm,
    }
}
