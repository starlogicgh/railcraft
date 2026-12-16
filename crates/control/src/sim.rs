//! The simulator: a pretend command station with pretend trains. Placed
//! trains run along the real track at their speed, follow the turnouts as
//! they were switched, and occupy blocks as they go, as if every block had
//! one occupancy section. Running off the end of the track or through a
//! turnout set the wrong way switches the power off, like a derailment.

use crate::Placement;
use crate::blocks::BlockGraph;
use crate::locos::model_speed;
use railcraft_core::switches::{self, AccessoryProtocol, Port};
use railcraft_core::track::Passage;
use railcraft_core::{Layout, PieceId};
use railcraft_protocols::{Command, Direction, LocoAddress, ProtocolError, Station, StationEvent};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How far from the block end a placed train's front stands, mm.
pub const HEAD_MARGIN: f64 = 40.0;

#[derive(Debug, Clone)]
struct SimTrain {
    key: String,
    name: String,
    loco: LocoAddress,
    length: f64,
    max_kmh: Option<f64>,
    /// The track it covers, tail first, in the direction it runs.
    segs: Vec<Passage>,
    /// How far the front is into the last passage.
    head: f64,
    /// The loco direction that moves it towards the front of `segs`.
    orientation: Direction,
}

/// Outputs to fire for each position of a switch.
type Outputs = Vec<Vec<(AccessoryProtocol, u16, Port)>>;

#[derive(Debug, Default)]
pub struct SimWorld {
    graph: BlockGraph,
    outputs: BTreeMap<u64, Outputs>,
    positions_routes: HashMap<u64, Vec<Vec<usize>>>,
    ports: HashMap<(AccessoryProtocol, u16), Port>,
    /// Where each turnout really stands.
    positions: HashMap<u64, usize>,
    power: bool,
    locos: HashMap<LocoAddress, (u16, Direction)>,
    trains: Vec<SimTrain>,
    occupied: BTreeSet<u64>,
    outbox: Vec<StationEvent>,
    last: Option<Instant>,
}

pub type SharedSim = Arc<Mutex<SimWorld>>;

impl SimWorld {
    /// A world for a layout, the turnouts standing where the controller
    /// last knew them (the main route where it didn't).
    pub fn new(layout: &Layout, known: &BTreeMap<u64, usize>) -> Self {
        let mut w = Self::default();
        w.reconfigure(layout);
        for (&piece, outputs) in &w.outputs.clone() {
            let p = known
                .get(&piece)
                .copied()
                .filter(|&p| p < outputs.len())
                .unwrap_or(0);
            for &(proto, address, port) in &outputs[p] {
                w.ports.insert((proto, address), port);
            }
            w.positions.insert(piece, p);
        }
        w
    }

    pub fn shared(self) -> SharedSim {
        Arc::new(Mutex::new(self))
    }

    /// The layout changed: new track and switch settings.
    pub fn reconfigure(&mut self, layout: &Layout) {
        self.graph = BlockGraph::new(layout);
        self.outputs.clear();
        self.positions_routes.clear();
        for p in &layout.pieces {
            let positions = switches::positions(&p.geometry);
            if positions.is_empty() {
                continue;
            }
            self.positions_routes
                .insert(p.id.0, positions.iter().map(|x| x.routes.clone()).collect());
            if let Some(c) = &p.switch {
                let outs = (0..positions.len())
                    .map(|i| {
                        switches::outputs(c, &positions, i)
                            .into_iter()
                            .map(|(a, port)| (c.protocol, a, port))
                            .collect()
                    })
                    .collect();
                self.outputs.insert(p.id.0, outs);
            }
            self.positions.entry(p.id.0).or_insert(0);
        }
    }

    /// Put a train on the track: its front `HEAD_MARGIN` from the block end
    /// `toward`, the rest behind it.
    pub fn place(&mut self, p: &Placement, orientation: Direction) {
        let (length, toward, gap) = (p.length, p.toward, p.gap.max(0.0));
        self.remove(&p.key);
        // Walk back from the front.
        let mut back = Vec::new();
        let mut covered = 0.0;
        let mut at = toward;
        while covered < gap + length + 50.0 {
            let options = self.graph.track.passages_from(at.0, at.1);
            let Some(pass) = self.pick(&options).or(options.first().copied()) else {
                break;
            };
            covered += pass.length;
            // Running forward, the train goes the other way through it.
            back.push(Passage {
                from: pass.to,
                to: pass.from,
                ..pass
            });
            let Some(next) = self.graph.track.joined((at.0, pass.to)) else {
                break;
            };
            at = next;
        }
        // The front is `gap` back from the block end: drop what lies ahead of it.
        let mut ahead = 0.0;
        let mut head = 0.0;
        while let Some(first) = back.first() {
            if ahead + first.length >= gap || back.len() == 1 {
                head = (first.length - (gap - ahead)).max(0.0);
                break;
            }
            ahead += first.length;
            back.remove(0);
        }
        back.reverse();
        self.trains.push(SimTrain {
            key: p.key.clone(),
            name: p.name.clone(),
            loco: p.loco,
            length,
            max_kmh: p.max_kmh,
            segs: back,
            head,
            orientation,
        });
        self.update_occupancy();
    }

    pub fn remove(&mut self, key: &str) {
        self.trains.retain(|t| t.key != key);
        self.update_occupancy();
    }

    /// The passage through a switch that its position opens, or for plain
    /// track the only one.
    fn pick(&self, options: &[Passage]) -> Option<Passage> {
        let first = options.first()?;
        match self.positions_routes.get(&first.piece.0) {
            Some(routes) => {
                let pos = self.positions.get(&first.piece.0).copied().unwrap_or(0);
                let open = routes.get(pos)?;
                options.iter().find(|p| open.contains(&p.route)).copied()
            }
            None => Some(*first),
        }
    }

    #[cfg(test)]
    pub(crate) fn apply_for_test(&mut self, command: &Command) {
        self.apply(command);
    }

    fn apply(&mut self, command: &Command) {
        match *command {
            Command::EmergencyStop | Command::Power(false) => {
                self.power = false;
                self.outbox.push(StationEvent::Power(false));
            }
            Command::Power(true) => {
                self.power = true;
                self.outbox.push(StationEvent::Power(true));
            }
            Command::LocoSpeed {
                loco,
                speed,
                direction,
            } => {
                self.locos.insert(loco, (speed, direction));
            }
            Command::Accessory {
                protocol,
                address,
                port,
                ..
            } => {
                if self.power {
                    self.ports.insert((protocol, address), port);
                    for (&piece, outs) in &self.outputs {
                        if let Some(i) = outs.iter().position(|o| {
                            o.iter()
                                .all(|&(p, a, port)| self.ports.get(&(p, a)) == Some(&port))
                        }) {
                            self.positions.insert(piece, i);
                        }
                    }
                }
            }
            Command::LocoFunction { .. } | Command::AccessoryOff { .. } => {}
        }
    }

    /// Move the trains on by `dt`.
    pub fn step(&mut self, dt: Duration) {
        if self.power {
            for i in 0..self.trains.len() {
                let t = &self.trains[i];
                let (speed, direction) = self.locos.get(&t.loco).copied().unwrap_or((0, t.orientation));
                if direction != t.orientation {
                    flip(&mut self.trains[i], direction);
                }
                if speed == 0 {
                    continue;
                }
                let d = model_speed(speed, self.trains[i].max_kmh) * dt.as_secs_f64();
                if let Err(why) = self.advance(i, d) {
                    let name = self.trains[i].name.clone();
                    self.power = false;
                    self.outbox.push(StationEvent::Failed {
                        command: "simulation".into(),
                        error: format!("{name} {why}; the power is switched off"),
                    });
                    self.outbox.push(StationEvent::Power(false));
                    break;
                }
            }
        }
        self.update_occupancy();
    }

    fn advance(&mut self, i: usize, d: f64) -> Result<(), String> {
        self.trains[i].head += d;
        loop {
            let t = &self.trains[i];
            let Some(last) = t.segs.last().copied() else {
                return Ok(());
            };
            if t.head <= last.length {
                break;
            }
            let Some(next) = self.graph.track.joined((last.piece, last.to)) else {
                self.trains[i].head = last.length;
                return Err(format!("ran off the end of the track at piece {}", last.piece.0));
            };
            let options = self.graph.track.passages_from(next.0, next.1);
            let Some(pass) = self.pick(&options) else {
                self.trains[i].head = last.length;
                return Err(format!("ran through turnout #{} set the wrong way", next.0.0));
            };
            let t = &mut self.trains[i];
            t.head -= last.length;
            t.segs.push(pass);
        }
        // Forget track the train has left.
        let t = &mut self.trains[i];
        let mut behind: f64 = t.head + t.segs[..t.segs.len() - 1].iter().map(|p| p.length).sum::<f64>();
        while t.segs.len() > 1 && behind - t.segs[0].length >= t.length + 1.0 {
            behind -= t.segs[0].length;
            t.segs.remove(0);
        }
        Ok(())
    }

    fn update_occupancy(&mut self) {
        let mut now = BTreeSet::new();
        for t in &self.trains {
            let mut left = t.length;
            for (k, p) in t.segs.iter().rev().enumerate() {
                if let Some(&b) = self.graph.block_of.get(&p.piece.0) {
                    now.insert(b);
                }
                left -= if k == 0 { t.head } else { p.length };
                if left <= 0.0 {
                    break;
                }
            }
        }
        for &b in now.difference(&self.occupied) {
            self.outbox.push(StationEvent::Occupancy {
                block: b,
                occupied: true,
            });
        }
        for &b in self.occupied.difference(&now) {
            self.outbox.push(StationEvent::Occupancy {
                block: b,
                occupied: false,
            });
        }
        self.occupied = now;
    }

    /// Where a train's front is: the piece and how far along its route.
    pub fn front(&self, key: &str) -> Option<(PieceId, f64)> {
        let t = self.trains.iter().find(|t| t.key == key)?;
        Some((t.segs.last()?.piece, t.head))
    }

    pub fn occupied(&self) -> &BTreeSet<u64> {
        &self.occupied
    }

    pub fn power(&self) -> bool {
        self.power
    }

    pub fn take_events(&mut self) -> Vec<StationEvent> {
        std::mem::take(&mut self.outbox)
    }
}

/// Turn a train round: its tail becomes its front.
fn flip(t: &mut SimTrain, direction: Direction) {
    t.orientation = direction;
    if t.segs.is_empty() {
        return;
    }
    let total: f64 = t.segs.iter().map(|p| p.length).sum();
    let head_at = total - t.segs.last().map_or(0.0, |p| p.length) + t.head;
    let tail_at = (head_at - t.length).max(0.0);
    let mut segs: Vec<Passage> = t
        .segs
        .iter()
        .rev()
        .map(|p| Passage {
            from: p.to,
            to: p.from,
            ..*p
        })
        .collect();
    // The old tail, measured from the old front end.
    let mut pos = total - tail_at;
    let mut keep = segs.len();
    for (k, p) in segs.iter().enumerate() {
        if pos <= p.length {
            keep = k + 1;
            break;
        }
        pos -= p.length;
    }
    segs.truncate(keep);
    t.head = pos.min(segs.last().map_or(0.0, |p| p.length));
    t.segs = segs;
}

/// The simulator as a command station.
pub struct TrackSimulator {
    world: SharedSim,
}

impl TrackSimulator {
    pub fn new(world: SharedSim) -> Self {
        Self { world }
    }
}

impl Station for TrackSimulator {
    fn name(&self) -> String {
        "Simulator".into()
    }

    fn connect(&mut self) -> Result<(), ProtocolError> {
        Ok(())
    }

    fn send(&mut self, command: &Command) -> Result<(), ProtocolError> {
        self.world.lock().expect("simulator").apply(command);
        Ok(())
    }

    fn poll(&mut self, wait: Duration) -> Result<Vec<StationEvent>, ProtocolError> {
        std::thread::sleep(wait);
        let mut w = self.world.lock().expect("simulator");
        let now = Instant::now();
        let dt = w.last.map_or(Duration::ZERO, |l| now - l);
        w.last = Some(now);
        w.step(dt);
        Ok(w.take_events())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{STATION_LENGTH, StationLoop};
    use railcraft_core::track::End;
    use railcraft_protocols::LocoProtocol;

    const V200: LocoAddress = LocoAddress {
        protocol: LocoProtocol::Mm,
        address: 21,
    };

    fn v200(toward: End) -> Placement {
        Placement {
            key: "v200".into(),
            name: "V 200".into(),
            loco: V200,
            length: 230.0,
            max_kmh: Some(100.0),
            block: 0,
            toward,
            gap: HEAD_MARGIN,
        }
    }

    fn world() -> (StationLoop, SimWorld) {
        let s = StationLoop::new();
        let w = SimWorld::new(&s.layout, &BTreeMap::new());
        (s, w)
    }

    /// The east end of station track 1 (towards the east turnout).
    fn east_end(s: &StationLoop, w: &SimWorld, block: u64) -> End {
        let g = &w.graph;
        *g.blocks[&block]
            .ends
            .iter()
            .find(|e| g.track.joined(**e).is_some_and(|(p, _)| p.0 == s.east))
            .unwrap()
    }

    fn run(w: &mut SimWorld, seconds: f64) {
        for _ in 0..(seconds * 20.0) as usize {
            w.step(Duration::from_millis(50));
        }
    }

    fn occupied(w: &mut SimWorld) -> Vec<(u64, bool)> {
        w.take_events()
            .into_iter()
            .filter_map(|e| match e {
                StationEvent::Occupancy { block, occupied } => Some((block, occupied)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_placed_train_occupies_its_block_and_runs_around() {
        let (s, mut w) = world();
        let toward = east_end(&s, &w, s.track1);
        w.place(&v200(toward), Direction::Forward);
        assert_eq!(occupied(&mut w), [(s.track1, true)]);
        w.apply(&Command::Power(true));
        w.apply(&Command::LocoSpeed {
            loco: V200,
            speed: 500,
            direction: Direction::Forward,
        });
        // 50 km/h is about 160 mm/s: past the east turnout into the loop.
        // 1.5 s (240 mm): the front is past the east turnout (40 + 188 mm)
        // in the loop; the tail is still in the station.
        run(&mut w, 1.5);
        assert_eq!(occupied(&mut w), [(s.loop_block, true)]);
        // 2 s: the tail has left the station too (40 + 230 mm).
        run(&mut w, 0.5);
        assert_eq!(occupied(&mut w), [(s.track1, false)]);
        assert!(w.power());
        // All the way round and back into the station: the west turnout is
        // straight, so station track 1 again.
        let lap = 2.0 * STATION_LENGTH + 2.0 * 1284.9 / 2.0 + 2.0 * std::f64::consts::PI * 437.5;
        run(&mut w, lap / model_speed(500, Some(100.0)));
        assert!(w.occupied().contains(&s.track1) || w.occupied().contains(&s.loop_block));
        assert!(w.power(), "no derailment on a closed loop");
    }

    #[test]
    fn a_wrongly_set_turnout_derails_the_train() {
        let (s, mut w) = world();
        // On station track 2, heading east; the east turnout is straight
        // (set for track 1), so it is run through from the wrong side.
        let toward = east_end(&s, &w, s.track2);
        w.place(&v200(toward), Direction::Forward);
        w.apply(&Command::Power(true));
        w.apply(&Command::LocoSpeed {
            loco: V200,
            speed: 500,
            direction: Direction::Forward,
        });
        run(&mut w, 2.0);
        assert!(!w.power());
        let failed = w.take_events().into_iter().find_map(|e| match e {
            StationEvent::Failed { error, .. } => Some(error),
            _ => None,
        });
        assert!(failed.unwrap().contains("set the wrong way"));

        // Set it for track 2 and it runs through.
        let (s, mut w) = world();
        let toward = east_end(&s, &w, s.track2);
        w.place(&v200(toward), Direction::Forward);
        w.apply(&Command::Power(true));
        w.apply(&Command::Accessory {
            protocol: AccessoryProtocol::Mm,
            address: 2,
            port: Port::Red,
            duration_ms: 200,
        });
        w.apply(&Command::LocoSpeed {
            loco: V200,
            speed: 500,
            direction: Direction::Forward,
        });
        run(&mut w, 3.0);
        assert!(w.power());
        assert!(w.occupied().contains(&s.loop_block));
    }

    #[test]
    fn reversing_runs_the_other_way() {
        let (s, mut w) = world();
        let toward = east_end(&s, &w, s.track1);
        w.place(&v200(toward), Direction::Forward);
        w.apply(&Command::Power(true));
        w.apply(&Command::LocoSpeed {
            loco: V200,
            speed: 500,
            direction: Direction::Reverse,
        });
        // Back west through the length of the station into the loop.
        run(&mut w, (STATION_LENGTH + 300.0) / model_speed(500, Some(100.0)));
        assert!(w.power());
        assert!(w.occupied().contains(&s.loop_block));
        let (piece, _) = w.front("v200").unwrap();
        assert!(w.graph.block_of.get(&piece.0) == Some(&s.loop_block) || piece.0 == s.west);
    }
}
