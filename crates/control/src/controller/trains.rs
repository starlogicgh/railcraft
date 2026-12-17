//! Trains on the layout: placing them, following them from block to block,
//! reserving the way ahead, stopping before a block that isn't free and
//! driving on when it is, and running to a destination.

use super::{Controller, Refusal};
use crate::blocks::Link;
use crate::locos::model_speed;
use crate::sim::HEAD_MARGIN;
use crate::snapshot::{BlockState, LogKind, TrainState};
use railcraft_core::track::End;
use railcraft_fileformat::SavedTrain;
use railcraft_protocols::{Command, Direction, LocoAddress};
use std::collections::VecDeque;
use std::time::Duration;

/// How far ahead (in time) a stop is made: the 50 ms heartbeat, the way
/// to the command station and the threads on the way, with room to spare.
const LOOKAHEAD: f64 = 0.15;
/// Where a train stops: this far before the end of its block, mm. Its
/// position is estimated from speed and time, so this is the safety room
/// before the turnouts or the next train beyond the block end.
pub const STOP_MARGIN: f64 = 60.0;
/// Speed a train is sent at when it stands still and gets a destination.
pub const DEFAULT_SEND_SPEED: u16 = 500;

/// What is needed to put a train on the layout.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub key: String,
    pub name: String,
    pub loco: LocoAddress,
    pub length: f64,
    pub max_kmh: Option<f64>,
    pub block: u64,
    /// The end of the block it faces (driving forward runs towards it).
    pub toward: End,
    /// How far its front stands from that end, mm (see [`Spot::gap`]).
    pub gap: f64,
}

/// Where in a block a train is put, seen the way it faces.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Spot {
    /// At the beginning: its tail at the end it runs away from.
    Start,
    /// In the middle of the block.
    Middle,
    /// At the end: its front at the end it faces.
    #[default]
    End,
}

impl Spot {
    pub const ALL: [Spot; 3] = [Spot::Start, Spot::Middle, Spot::End];

    pub fn label(self) -> &'static str {
        match self {
            Spot::Start => "Beginning",
            Spot::Middle => "Middle",
            Spot::End => "End",
        }
    }

    /// How far the train's front stands from the end it faces, for a train
    /// of `train` mm in a block of `block` mm.
    pub fn gap(self, block: f64, train: f64) -> f64 {
        let room = (block - train).max(0.0);
        let gap = match self {
            Spot::End => HEAD_MARGIN,
            Spot::Middle => room / 2.0,
            Spot::Start => room - HEAD_MARGIN,
        };
        gap.clamp(0.0, room)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Train {
    pub key: String,
    pub name: String,
    pub loco: LocoAddress,
    pub length: f64,
    pub max_kmh: Option<f64>,
    /// Blocks it is in, front first.
    pub blocks: VecDeque<u64>,
    /// The end of the front block it runs towards.
    pub toward: End,
    /// The loco direction that runs towards `toward`.
    pub direction: Direction,
    /// How far the front is into the front block, mm (estimated).
    pub dist: f64,
    /// The length of the way through the front block, mm.
    pub through: f64,
    /// The speed asked for.
    pub wanted: u16,
    /// The block ahead, reserved, and the way into it.
    pub next: Option<Link>,
    /// Links still to take to the destination.
    pub route: VecDeque<Link>,
    pub destination: Option<u64>,
    pub waiting: Option<String>,
    /// Turnouts it holds, by the block it leaves when it passes them.
    pub locks: Vec<(u64, Vec<u64>)>,
}

impl Controller {
    pub(super) fn train_by_loco(&self, loco: LocoAddress) -> Option<String> {
        self.trains
            .values()
            .find(|t| t.loco == loco)
            .map(|t| t.key.clone())
    }

    fn block_name(&self, block: u64) -> String {
        self.config.blocks.name(block)
    }

    pub(super) fn train_name(&self, key: &str) -> String {
        self.trains
            .get(key)
            .map_or_else(|| key.to_owned(), |t| t.name.clone())
    }

    /// Put a train on the layout, its front at the end of `block` it faces.
    pub(super) fn place_train(&mut self, p: Placement, now: Duration) -> Result<String, Refusal> {
        let blocks = &self.config.blocks;
        let info = blocks
            .blocks
            .get(&p.block)
            .ok_or_else(|| Refusal::Invalid(format!("there is no block {}", p.block)))?;
        if !info.ends.contains(&p.toward) {
            return Err(Refusal::Invalid(format!(
                "that is not an end of block {}",
                info.name
            )));
        }
        let length = blocks.length(p.block);
        if p.length + HEAD_MARGIN > length {
            return Err(Refusal::Invalid(format!(
                "{} ({:.0} mm) doesn't fit in {} ({:.0} mm)",
                p.name, p.length, info.name, length
            )));
        }
        if let Some(other) = self.trains.values().find(|t| t.loco == p.loco && t.key != p.key) {
            return Err(Refusal::Invalid(format!(
                "{} is already on the layout in {}",
                other.name,
                self.block_name(other.blocks[0])
            )));
        }
        if let Some(by) = self.reservations.get(&p.block).filter(|k| **k != p.key) {
            return Err(Refusal::Invalid(format!(
                "{} is taken by {}",
                info.name,
                self.train_name(by)
            )));
        }
        let name = info.name.clone();
        self.remove_train_inner(&p.key);
        let through = length;
        let gap = p.gap.clamp(0.0, (through - p.length).max(0.0));
        self.reservations.insert(p.block, p.key.clone());
        let train = Train {
            key: p.key.clone(),
            name: p.name.clone(),
            loco: p.loco,
            length: p.length,
            max_kmh: p.max_kmh,
            blocks: [p.block].into(),
            toward: p.toward,
            direction: Direction::Forward,
            dist: through - gap,
            through,
            wanted: 0,
            next: None,
            route: VecDeque::new(),
            destination: None,
            waiting: None,
            locks: Vec::new(),
        };
        self.trains.insert(p.key, train);
        self.state_changed = true;
        self.changed();
        let text = format!("{} is placed in {name}.", p.name);
        self.log(now, LogKind::Info, text.clone());
        Ok(text)
    }

    pub(super) fn restore_train(&mut self, saved: &SavedTrain) {
        let Some(loco) = crate::locos::parse_address(&saved.loco) else {
            return;
        };
        let toward = (railcraft_core::PieceId(saved.toward.0), saved.toward.1);
        let p = Placement {
            key: saved.key.clone(),
            name: saved.name.clone(),
            loco,
            length: saved.length_mm,
            max_kmh: saved.max_kmh,
            block: saved.block,
            toward,
            gap: saved.gap_mm.unwrap_or(HEAD_MARGIN),
        };
        if self.place_train(p, Duration::ZERO).is_ok()
            && let Some(t) = self.trains.get_mut(&saved.key)
        {
            t.direction = if saved.reversed {
                Direction::Reverse
            } else {
                Direction::Forward
            };
        }
    }

    /// Take a train off the layout, in any state: a moving train is
    /// stopped first, a destination is cancelled, and its blocks and
    /// turnouts are released.
    pub(super) fn remove_train(&mut self, key: &str, now: Duration) -> Result<String, Refusal> {
        let t = self
            .trains
            .get(key)
            .ok_or_else(|| Refusal::Invalid(format!("{key} is not on the layout")))?;
        let (name, loco, direction) = (t.name.clone(), t.loco, t.direction);
        let moving = self.locos.get(&loco).is_some_and(|l| l.speed > 0);
        if moving {
            let direction = self.locos.get(&loco).map_or(direction, |l| l.direction);
            self.set_speed(loco, 0, direction);
        }
        self.remove_train_inner(key);
        let text = if moving {
            format!("{name} is stopped and taken off the layout.")
        } else {
            format!("{name} is taken off the layout.")
        };
        self.log(now, LogKind::Info, text.clone());
        Ok(text)
    }

    fn remove_train_inner(&mut self, key: &str) {
        if let Some(t) = self.trains.remove(key) {
            self.reservations.retain(|_, k| k != key);
            for (_, pieces) in t.locks {
                for p in pieces {
                    self.unlock_switch(p);
                }
            }
            self.state_changed = true;
            self.changed();
        }
    }

    pub(super) fn saved_trains(&self) -> Vec<SavedTrain> {
        self.trains
            .values()
            .map(|t| SavedTrain {
                key: t.key.clone(),
                name: t.name.clone(),
                loco: t.loco.to_string(),
                length_mm: t.length,
                max_kmh: t.max_kmh,
                block: t.blocks[0],
                toward: (t.toward.0.0, t.toward.1),
                reversed: t.direction == Direction::Reverse,
                gap_mm: Some(((t.through - t.dist).max(0.0) * 10.0).round() / 10.0),
            })
            .collect()
    }

    // --- Driving -----------------------------------------------------------------------

    /// A speed for a placed train, by hand. Returns what happens.
    pub(super) fn drive_train(
        &mut self,
        key: &str,
        speed: u16,
        direction: Direction,
        now: Duration,
    ) -> Result<String, Refusal> {
        let t = &self.trains[key];
        let moving = self.locos.get(&t.loco).is_some_and(|l| l.speed > 0);
        let current_direction = self.locos.get(&t.loco).map_or(t.direction, |l| l.direction);
        if direction != current_direction && moving {
            return Err(Refusal::Invalid(format!(
                "{} is moving; stop it before changing direction",
                t.name
            )));
        }
        if t.destination.is_some() {
            let name = t.name.clone();
            self.cancel_destination(key, now, &format!("{name} is driven by hand again"));
        }
        if direction != self.trains[key].direction {
            self.turn_round(key, direction);
        }
        // Set the loco's direction (and speed 0) so the decoder knows it.
        if direction != current_direction {
            let loco = self.trains[key].loco;
            self.loco_changed(loco, Some(0), Some(direction), "", now);
            self.outbox.push(Command::LocoSpeed {
                loco,
                speed: 0,
                direction,
            });
        }
        let t = self.trains.get_mut(key).expect("checked");
        t.wanted = speed;
        if speed == 0 {
            t.waiting = None;
            self.release_ahead(key);
        }
        self.run_train(key, now);
        let t = &self.trains[key];
        Ok(match &t.waiting {
            Some(why) => format!("{} waits: {why}. It drives on when that is clear.", t.name),
            None => format!(
                "{}: {:.0} %.",
                t.name,
                speed as f64 / railcraft_protocols::MAX_SPEED as f64 * 100.0
            ),
        })
    }

    /// The train runs the other way: its last block becomes its front.
    fn turn_round(&mut self, key: &str, direction: Direction) {
        self.release_ahead(key);
        let graph = self.config.blocks.clone();
        let t = self.trains.get_mut(key).expect("train");
        t.direction = direction;
        let old_head_dist = t.dist;
        t.blocks = t.blocks.iter().rev().copied().collect();
        let head = t.blocks[0];
        let toward = if t.blocks.len() == 1 {
            graph.opposite(head, t.toward)
        } else {
            graph
                .end_toward(head, t.blocks[1])
                .and_then(|e| graph.opposite(head, e))
        };
        if let Some(toward) = toward {
            t.toward = toward;
        }
        t.through = graph
            .opposite(head, t.toward)
            .and_then(|e| graph.traverse(head, e))
            .map_or(t.through, |(_, l)| l);
        t.dist = if t.blocks.len() == 1 {
            (t.through - old_head_dist + t.length).clamp(0.0, (t.through - HEAD_MARGIN).max(0.0))
        } else {
            t.length.min(t.through - HEAD_MARGIN).max(0.0)
        };
        self.state_changed = true;
    }

    /// Send a placed train to a block. It goes the way it faces.
    pub(super) fn send_train(
        &mut self,
        key: &str,
        destination: u64,
        speed: Option<u16>,
        now: Duration,
    ) -> Result<String, Refusal> {
        let dest_name = self
            .config
            .blocks
            .blocks
            .get(&destination)
            .map(|b| b.name.clone())
            .ok_or_else(|| Refusal::Invalid(format!("there is no block {destination}")))?;
        let t = &self.trains[key];
        if t.blocks[0] == destination {
            return Err(Refusal::Invalid(format!("{} is already in {dest_name}", t.name)));
        }
        let from = t.next.as_ref().map_or(t.toward, |l| l.exit);
        let route = self.config.blocks.find_route(from, destination).ok_or_else(|| {
            Refusal::Invalid(format!(
                "{} can't get to {dest_name} the way it faces; turn it round or pick another block",
                t.name
            ))
        })?;
        let name = t.name.clone();
        let speed = speed.unwrap_or(if t.wanted > 0 {
            t.wanted
        } else {
            DEFAULT_SEND_SPEED
        });
        // A reserved way ahead that isn't on the route is given up.
        if t.next.as_ref().is_some_and(|n| *n != route[0]) {
            self.release_ahead(key);
        }
        let via: Vec<String> = route.iter().map(|l| self.block_name(l.to)).collect();
        let t = self.trains.get_mut(key).expect("train");
        t.route = route.into();
        if t.next.as_ref() == t.route.front() {
            t.route.pop_front();
        }
        t.destination = Some(destination);
        t.wanted = speed;
        t.waiting = None;
        let text = format!("{name} goes to {dest_name} via {}.", via.join(", "));
        self.log(now, LogKind::Info, text.clone());
        self.run_train(key, now);
        Ok(text)
    }

    fn cancel_destination(&mut self, key: &str, now: Duration, why: &str) {
        let t = self.trains.get_mut(key).expect("train");
        if t.destination.take().is_some() {
            t.route.clear();
            self.log(
                now,
                LogKind::Info,
                format!("{why}; its destination is cancelled."),
            );
        }
    }

    /// Every heartbeat: estimate where trains are and drive them safely.
    pub(super) fn tick_trains(&mut self, now: Duration) {
        let dt = now.saturating_sub(self.last_tick).as_secs_f64();
        self.last_tick = now;
        let keys: Vec<String> = self.trains.keys().cloned().collect();
        for key in &keys {
            let t = &self.trains[key];
            let speed = self.locos.get(&t.loco).map_or(0, |l| l.speed);
            let v = model_speed(speed, t.max_kmh);
            self.trains.get_mut(key).expect("train").dist += v * dt;
            if v * dt > 0.0 {
                // Its place on the plan moved.
                self.changed();
            }
        }
        // Turnouts behind trains are released after they have passed.
        let due: Vec<u64> = self
            .releases
            .iter()
            .filter(|(at, _)| *at <= now)
            .flat_map(|(_, p)| p.clone())
            .collect();
        self.releases.retain(|(at, _)| *at > now);
        for p in due {
            self.unlock_switch(p);
        }
        if self.power == crate::Power::On {
            for key in &keys {
                self.run_train(key, now);
            }
        }
    }

    /// Decide a train's speed now: run when the way ahead is reserved and
    /// set, stop before the end of its block when it isn't.
    pub(super) fn run_train(&mut self, key: &str, now: Duration) {
        let t = &self.trains[key];
        if t.wanted == 0 || self.power != crate::Power::On {
            return;
        }
        let commanded = self.locos.get(&t.loco).map_or(0, |l| l.speed);
        let v = model_speed(t.wanted.max(commanded), t.max_kmh);
        let at_end = t.dist + v * LOOKAHEAD >= t.through - STOP_MARGIN;
        let arrived = t.destination == Some(t.blocks[0]);
        let ahead = if arrived {
            Err(String::new())
        } else {
            self.claim_ahead(key)
        };
        let t = &self.trains[key];
        let (loco, wanted, direction, name) = (t.loco, t.wanted, t.direction, t.name.clone());
        match ahead {
            Ok(()) => {
                if commanded != wanted {
                    self.set_speed(loco, wanted, direction);
                }
                if self.trains.get_mut(key).expect("train").waiting.take().is_some() {
                    self.log(now, LogKind::Info, format!("{name} drives on."));
                }
            }
            Err(why) if at_end => {
                if commanded != 0 {
                    self.set_speed(loco, 0, direction);
                }
                if arrived {
                    let dest = self.block_name(self.trains[key].blocks[0]);
                    let t = self.trains.get_mut(key).expect("train");
                    t.destination = None;
                    t.wanted = 0;
                    t.waiting = None;
                    self.log(now, LogKind::Info, format!("{name} has arrived in {dest}."));
                } else if self.trains[key].waiting.as_deref() != Some(why.as_str()) {
                    self.trains.get_mut(key).expect("train").waiting = Some(why.clone());
                    self.log(now, LogKind::Warning, format!("{name} waits: {why}."));
                }
            }
            Err(_) => {
                // Still room in this block: keep going.
                if commanded != wanted {
                    self.set_speed(loco, wanted, direction);
                }
            }
        }
        self.changed();
    }

    fn set_speed(&mut self, loco: LocoAddress, speed: u16, direction: Direction) {
        let l = self.locos.entry(loco).or_default();
        l.speed = speed;
        l.direction = direction;
        self.outbox.push(Command::LocoSpeed {
            loco,
            speed,
            direction,
        });
    }

    /// The way ahead: the next link of the route, or for a train driven by
    /// hand the link the turnouts are set for.
    fn way_ahead(&self, t: &Train) -> Result<Link, String> {
        if let Some(l) = t.route.front() {
            return Ok(l.clone());
        }
        let links: Vec<&Link> = self.config.blocks.links_from(t.toward).collect();
        if links.is_empty() {
            return Err(format!("the track ends after {}", self.block_name(t.blocks[0])));
        }
        let set = |&(piece, pos): &(u64, usize)| {
            self.switches
                .get(&piece)
                .is_some_and(|s| s.moving.is_none() && s.position == Some(pos))
        };
        if let Some(l) = links.iter().find(|l| l.switches.iter().all(set)) {
            return Ok((*l).clone());
        }
        // Say which turnout is in the way.
        for l in &links {
            for &(piece, _) in &l.switches {
                match self.switches.get(&piece) {
                    Some(s) if s.moving.is_some() => {
                        return Err(format!("turnout {} is switching", self.switch_name(piece)));
                    }
                    Some(s) if s.position.is_none() => {
                        return Err(format!("turnout {} hasn't been set yet", self.switch_name(piece)));
                    }
                    _ => {}
                }
            }
        }
        Err("the turnouts ahead aren't set for a way on".into())
    }

    /// Make sure the block ahead is reserved for the train and the
    /// turnouts on the way are set and locked. `Err` says what is in the way.
    fn claim_ahead(&mut self, key: &str) -> Result<(), String> {
        let t = &self.trains[key];
        if let Some(link) = t.next.clone() {
            return self.turnouts_ready(&link);
        }
        let link = self.way_ahead(t)?;
        let to = link.to;
        if let Some(by) = self.reservations.get(&to).filter(|k| *k != key) {
            let what = if self.trains.get(by).is_some_and(|o| o.blocks.contains(&to)) {
                "occupied"
            } else {
                "reserved"
            };
            return Err(format!(
                "{} is {what} by {}",
                self.block_name(to),
                self.train_name(by)
            ));
        }
        if self.occupancy.get(&to) == Some(&true) {
            return Err(format!("{} is occupied", self.block_name(to)));
        }
        for &(piece, _) in &link.switches {
            if let Some(by) = self.switches.get(&piece).and_then(|s| s.locked_by.clone())
                && by != key
            {
                return Err(format!(
                    "turnout {} is held by {}",
                    self.switch_name(piece),
                    self.train_name(&by)
                ));
            }
        }
        // Take it.
        self.reservations.insert(to, key.to_owned());
        let pieces: Vec<u64> = link.switches.iter().map(|s| s.0).collect();
        for &p in &pieces {
            self.switches.entry(p).or_default().locked_by = Some(key.to_owned());
        }
        let from = link.from;
        let t = self.trains.get_mut(key).expect("train");
        t.locks.push((from, pieces));
        if t.route.front() == Some(&link) {
            t.route.pop_front();
        }
        t.next = Some(link.clone());
        // Set the turnouts the route needs.
        for &(piece, pos) in &link.switches {
            let s = &self.switches[&piece];
            if s.position != Some(pos) && s.moving.as_ref().is_none_or(|m| m.target != pos) {
                self.switch_to(piece, pos);
            }
        }
        self.turnouts_ready(&link)
    }

    fn turnouts_ready(&self, link: &Link) -> Result<(), String> {
        for &(piece, pos) in &link.switches {
            let s = self.switches.get(&piece);
            if s.is_none_or(|s| s.moving.is_some() || s.position != Some(pos)) {
                return Err(format!("turnout {} is being set", self.switch_name(piece)));
            }
        }
        Ok(())
    }

    /// Give up the block ahead (not yet entered) and its turnouts.
    fn release_ahead(&mut self, key: &str) {
        let Some(t) = self.trains.get_mut(key) else {
            return;
        };
        let Some(link) = t.next.take() else {
            return;
        };
        let pieces: Vec<u64> = link.switches.iter().map(|s| s.0).collect();
        t.locks.retain(|(from, p)| !(*from == link.from && *p == pieces));
        if self.reservations.get(&link.to).is_some_and(|k| k == key) {
            self.reservations.remove(&link.to);
        }
        for p in pieces {
            self.unlock_switch(p);
        }
    }

    // --- Following trains --------------------------------------------------------------

    pub(super) fn occupancy(&mut self, block: u64, occupied: bool, now: Duration) {
        self.occupancy.insert(block, occupied);
        if occupied {
            if self.trains.values().any(|t| t.blocks.contains(&block)) {
                return;
            }
            let entering = self
                .trains
                .values()
                .find(|t| t.next.as_ref().is_some_and(|l| l.to == block))
                .map(|t| t.key.clone());
            match entering {
                Some(key) => self.enter(&key, block),
                None => {
                    let name = self.block_name(block);
                    self.emergency_stop(
                        now,
                        &format!("Something is in {name}, but no train is expected there"),
                    );
                }
            }
        } else if let Some(key) = self
            .trains
            .values()
            .find(|t| t.blocks.contains(&block))
            .map(|t| t.key.clone())
        {
            self.leave(&key, block, now);
        }
    }

    fn enter(&mut self, key: &str, block: u64) {
        let graph = &self.config.blocks;
        let t = self.trains.get_mut(key).expect("train");
        let Some(link) = t.next.take() else {
            return;
        };
        let (toward, through) = graph
            .traverse(block, link.entry)
            .unwrap_or((t.toward, graph.length(block)));
        t.blocks.push_front(block);
        t.toward = toward;
        t.through = through;
        t.dist = 0.0;
        self.state_changed = true;
        self.changed();
    }

    fn leave(&mut self, key: &str, block: u64, now: Duration) {
        let t = self.trains.get_mut(key).expect("train");
        t.blocks.retain(|&b| b != block);
        let speed = self.locos.get(&t.loco).map_or(0, |l| l.speed);
        let v = model_speed(speed, t.max_kmh).max(20.0);
        // The turnouts after this block are released once the tail is past them.
        let (passed, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut t.locks)
            .into_iter()
            .partition(|(from, _)| *from == block);
        t.locks = kept;
        let lost = t.blocks.is_empty();
        let name = t.name.clone();
        for (_, pieces) in passed {
            let gap = 400.0;
            self.releases
                .push((now + Duration::from_secs_f64(gap / v + 1.0), pieces));
        }
        if self.reservations.get(&block).is_some_and(|k| k == key) {
            self.reservations.remove(&block);
        }
        self.state_changed = true;
        self.changed();
        if lost {
            self.emergency_stop(now, &format!("Lost track of {name}"));
        }
    }

    /// Power went off: nothing runs on by itself when it comes back.
    pub(super) fn stop_trains(&mut self, now: Duration) {
        let keys: Vec<String> = self.trains.keys().cloned().collect();
        for key in keys {
            let name = self.trains[&key].name.clone();
            self.cancel_destination(&key, now, &format!("{name} stopped"));
            let t = self.trains.get_mut(&key).expect("train");
            t.wanted = 0;
            t.waiting = None;
        }
    }

    pub(super) fn train_states(&self) -> Vec<TrainState> {
        self.trains
            .values()
            .map(|t| {
                let l = self.locos.get(&t.loco);
                TrainState {
                    key: t.key.clone(),
                    name: t.name.clone(),
                    loco: t.loco,
                    length_mm: t.length,
                    block: t.blocks[0],
                    block_name: self.block_name(t.blocks[0]),
                    blocks: t.blocks.iter().copied().collect(),
                    next_block: t.next.as_ref().map(|l| self.block_name(l.to)),
                    speed: l.map_or(0, |l| l.speed),
                    wanted_speed: t.wanted,
                    direction: l.map_or(t.direction, |l| l.direction),
                    destination: t.destination.map(|d| self.block_name(d)),
                    route: t
                        .next
                        .iter()
                        .chain(&t.route)
                        .map(|l| self.block_name(l.to))
                        .collect(),
                    waiting: t.waiting.clone(),
                    facing: self
                        .config
                        .blocks
                        .blocks
                        .get(&t.blocks[0])
                        .and_then(|b| {
                            let i = b.ends.iter().position(|e| *e == t.toward)?;
                            b.end_points.get(i).copied()
                        })
                        .unwrap_or_default(),
                    body: self.train_body(t),
                }
            })
            .collect()
    }

    /// The track a train covers, from its estimated front back, following
    /// the turnouts as they are set.
    fn train_body(&self, t: &Train) -> Vec<[f64; 2]> {
        let pick = |options: &[railcraft_core::track::Passage]| {
            let first = options.first()?;
            let config = self.config.switches.get(&first.piece.0)?;
            let pos = self.switches.get(&first.piece.0)?.position?;
            let open = &config.positions.get(pos)?.routes;
            options.iter().find(|p| open.contains(&p.route)).copied()
        };
        self.config
            .blocks
            .trace(t.toward, t.through - t.dist, t.length, pick)
            .into_iter()
            .map(|[x, y]| [(x * 10.0).round() / 10.0, (y * 10.0).round() / 10.0])
            .collect()
    }

    pub(super) fn block_states(&self) -> Vec<BlockState> {
        let graph = &self.config.blocks;
        graph
            .blocks
            .values()
            .map(|b| {
                let by = self.reservations.get(&b.id);
                BlockState {
                    id: b.id,
                    name: b.name.clone(),
                    length_mm: graph.length(b.id),
                    occupied: self.occupancy.get(&b.id) == Some(&true),
                    train: by.map(|k| self.train_name(k)),
                    reserved: by
                        .is_some_and(|k| !self.trains.get(k).is_some_and(|t| t.blocks.contains(&b.id))),
                    area: b.area.clone(),
                }
            })
            .collect()
    }
}
