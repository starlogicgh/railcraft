//! Operating a layout: the controller for the layout that is open, shared
//! by the designer's Operate mode and its MCP server. Everything a person
//! or an agent does while operating goes through here.

use crate::locos::{self, Loco, LocoFunction};
use crate::snapshot::{FeedbackState, LogEntry, Power, Snapshot, SwitchState};
use crate::{ControlConfig, ControllerHandle, Refusal, Request};
use railcraft_core::Layout;
use railcraft_fileformat::{OperatingFile, OperatingState};
use railcraft_protocols::{Direction, LocoAddress, MAX_SPEED, Simulator, Station};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Which command station to drive the layout with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StationChoice {
    /// A pretend command station, to try things without hardware.
    #[default]
    Simulator,
}

impl StationChoice {
    pub const ALL: [Self; 1] = [Self::Simulator];

    pub fn label(self) -> &'static str {
        match self {
            Self::Simulator => "Simulator",
        }
    }

    fn open(self) -> Box<dyn Station> {
        match self {
            Self::Simulator => Box::new(Simulator::new()),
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
    locos_error: Option<String>,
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
        let handle = ControllerHandle::start(
            ControlConfig::from_layout(layout),
            &saved,
            station.open(),
            save,
            move || notify(),
        );
        {
            let mut inner = self.inner();
            inner.handle = Some(Arc::new(handle));
            inner.station = Some(station);
        }
        self.reload_locos();
        (self.notify)();
        format!(
            "Operating with the {}. Switch track power on to drive.",
            station.label().to_lowercase()
        )
    }

    /// Stop operating: track power off, connection closed.
    pub fn stop(&self) -> String {
        let handle = {
            let mut inner = self.inner();
            inner.station = None;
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
        if let Some(h) = &self.inner().handle {
            h.reconfigure(ControlConfig::from_layout(layout));
        }
    }

    /// Read the locos from the train collection again.
    pub fn reload_locos(&self) {
        let (locos, error) = match &self.collection {
            None => (Vec::new(), None),
            Some(p) => match locos::locos_from_collection(p) {
                Ok(l) => (l, None),
                Err(e) => (Vec::new(), Some(e)),
            },
        };
        let mut inner = self.inner();
        if let Some(h) = &inner.handle {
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
        inner.locos_error = error;
    }

    pub fn locos(&self) -> Vec<Loco> {
        self.inner().locos.clone()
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

    /// Set a turnout or slip by position name ("straight", "diverging",
    /// "left", "right") or index.
    pub fn set_switch(&self, piece: u64, position: &str) -> Result<String, Refusal> {
        let snapshot = self.handle()?.snapshot();
        let switch = snapshot
            .switches
            .iter()
            .find(|s| s.piece == piece)
            .ok_or(Refusal::NotASwitch(piece))?;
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
    }
}
