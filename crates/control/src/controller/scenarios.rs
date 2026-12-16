//! Whole scenarios: the controller and the simulator together, in
//! simulated time.

use super::*;
use crate::ControlConfig;
use crate::TrainState;
use crate::sim::SimWorld;
use crate::testing::StationLoop;
use railcraft_core::track::End;
use railcraft_protocols::LocoProtocol;

const V200: LocoAddress = LocoAddress {
    protocol: LocoProtocol::Mm,
    address: 21,
};
const RAILBUS: LocoAddress = LocoAddress {
    protocol: LocoProtocol::Mm,
    address: 87,
};

struct Rig {
    s: StationLoop,
    c: Controller,
    w: SimWorld,
    now: Duration,
    /// Commands reach the simulator this many 50 ms steps late.
    lag: usize,
    late: std::collections::VecDeque<Vec<Command>>,
}

impl Rig {
    fn new() -> Self {
        let s = StationLoop::new();
        let mut c = Controller::new(ControlConfig::from_layout(&s.layout), &OperatingState::default());
        let w = SimWorld::new(&s.layout, &Default::default());
        c.on_station(StationEvent::Connected { name: "Sim".into() }, Duration::ZERO);
        let mut rig = Self {
            s,
            c,
            w,
            now: Duration::ZERO,
            lag: 0,
            late: Default::default(),
        };
        rig.ok(Request::Power(true));
        rig.run(0.2);
        rig
    }

    fn ok(&mut self, r: Request) -> String {
        let out = self
            .c
            .handle(r, self.now)
            .unwrap_or_else(|e| panic!("refused: {e}"));
        self.pump();
        out
    }

    /// Commands to the simulator (accessories finish at once), events back.
    fn pump(&mut self) {
        let commands = self.c.take_commands();
        self.deliver(commands);
    }

    fn deliver(&mut self, commands: Vec<Command>) {
        for cmd in commands {
            self.w.apply_for_test(&cmd);
            if let Command::Accessory {
                protocol,
                address,
                port,
                ..
            } = cmd
            {
                self.c.on_station(
                    StationEvent::AccessoryDone {
                        protocol,
                        address,
                        port,
                    },
                    self.now,
                );
            }
        }
        for e in self.w.take_events() {
            self.c.on_station(e, self.now);
        }
    }

    /// Run for a while in 50 ms steps; accessories finish at once.
    fn run(&mut self, seconds: f64) {
        for _ in 0..(seconds * 20.0).round() as usize {
            self.now += Duration::from_millis(50);
            self.c.tick(self.now);
            let commands = self.c.take_commands();
            self.late.push_back(commands);
            while self.late.len() > self.lag {
                let due = self.late.pop_front().unwrap_or_default();
                self.deliver(due);
            }
            self.w.step(Duration::from_millis(50));
            for e in self.w.take_events() {
                self.c.on_station(e, self.now);
            }
        }
    }

    /// The end of `block` leading to the east turnout.
    fn east_end(&self, block: u64) -> End {
        let g = &self.c.config.blocks;
        *g.blocks[&block]
            .ends
            .iter()
            .find(|e| g.track.joined(**e).is_some_and(|(p, _)| p.0 == self.s.east))
            .unwrap()
    }

    fn place(&mut self, key: &str, loco: LocoAddress, block: u64, toward: End) {
        let p = Placement {
            key: key.into(),
            name: key.into(),
            loco,
            length: 230.0,
            max_kmh: Some(100.0),
            block,
            toward,
            gap: crate::sim::HEAD_MARGIN,
        };
        self.ok(Request::PlaceTrain(p.clone()));
        self.w.place(&p, Direction::Forward);
        self.pump();
    }

    fn train(&self, key: &str) -> TrainState {
        self.c
            .snapshot()
            .trains
            .into_iter()
            .find(|t| t.key == key)
            .unwrap()
    }

    fn log(&self) -> String {
        self.c
            .snapshot()
            .log
            .iter()
            .map(|e| e.text.clone())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn drive(loco: LocoAddress, speed: u16) -> Request {
    Request::Throttle {
        loco,
        speed,
        direction: Direction::Forward,
    }
}

#[test]
fn a_train_driven_by_hand_follows_the_turnouts_and_is_tracked() {
    let mut r = Rig::new();
    let (t1, east) = (r.s.track1, r.east_end(r.s.track1));
    r.place("V 200", V200, t1, east);
    // The east turnout was never set: it waits at the end of the block.
    let out = r.ok(drive(V200, 500));
    assert!(out.contains("hasn't been set"), "{out}");
    r.run(1.0);
    assert_eq!(r.train("V 200").speed, 0);
    // Set it, and it drives on into the loop.
    r.ok(Request::SetSwitch {
        piece: r.s.east,
        position: 0,
    });
    r.run(3.0);
    let t = r.train("V 200");
    assert_eq!(t.block, r.s.loop_block, "{t:?}\n{}", r.log());
    assert!(t.speed > 0);
    assert!(r.log().contains("V 200 drives on."), "{}", r.log());
    // The turnout it passed is free again; the one ahead isn't set, so it
    // stops at the end of the loop.
    r.run(25.0);
    let t = r.train("V 200");
    assert_eq!((t.block, t.speed), (r.s.loop_block, 0), "{}", r.log());
    assert!(t.waiting.unwrap().contains(&format!("#{}", r.s.west)));
    assert!(r.w.power(), "no derailment");
}

#[test]
fn a_train_waits_for_an_occupied_block_and_drives_on_when_it_is_free() {
    let mut r = Rig::new();
    let (t1, lp) = (r.s.track1, r.s.loop_block);
    r.ok(Request::SetSwitch {
        piece: r.s.east,
        position: 0,
    });
    r.run(0.5);
    let loop_end = r.c.config.blocks.end_toward(lp, t1).unwrap();
    r.place("railbus", RAILBUS, lp, loop_end);
    let east = r.east_end(t1);
    r.place("V 200", V200, t1, east);
    let out = r.ok(drive(V200, 500));
    assert!(out.contains("Loop is occupied by railbus"), "{out}");
    r.run(2.0);
    assert_eq!(r.train("V 200").speed, 0);
    // The railbus is taken away: the loop is free and V 200 goes.
    r.ok(Request::RemoveTrain {
        key: "railbus".into(),
    });
    r.w.remove("railbus");
    r.pump();
    r.run(3.0);
    assert_eq!(r.train("V 200").block, lp, "{}", r.log());
    assert!(r.log().contains("V 200 waits: Loop is occupied by railbus."));
}

#[test]
fn a_train_sent_to_a_destination_sets_the_route_and_stops_there() {
    let mut r = Rig::new();
    let (t1, t2) = (r.s.track1, r.s.track2);
    let east = r.east_end(t1);
    r.place("V 200", V200, t1, east);
    let out = r.ok(Request::SendTrain {
        key: "V 200".into(),
        destination: t2,
        speed: Some(800),
    });
    assert!(out.contains("via Loop, Station track 2"), "{out}");
    r.run(60.0);
    let t = r.train("V 200");
    assert_eq!((t.block, t.speed, t.destination), (t2, 0, None), "{}", r.log());
    assert!(r.log().contains("V 200 has arrived in Station track 2."));
    assert!(r.w.power(), "no derailment:\n{}", r.log());
    // The west turnout was set for station track 2 on the way.
    let west =
        r.c.snapshot()
            .switches
            .into_iter()
            .find(|s| s.piece == r.s.west)
            .unwrap();
    assert_eq!(west.position.as_deref(), Some("diverging"));
    // Its front stopped inside the block.
    let (piece, _) = r.w.front("V 200").unwrap();
    assert_eq!(r.c.config.blocks.block_of.get(&piece.0), Some(&t2));
}

#[test]
fn a_sent_train_waits_for_its_destination_to_be_free() {
    let mut r = Rig::new();
    let (t1, t2) = (r.s.track1, r.s.track2);
    let east2 = r.east_end(t2);
    r.place("railbus", RAILBUS, t2, east2);
    let east = r.east_end(t1);
    r.place("V 200", V200, t1, east);
    r.ok(Request::SendTrain {
        key: "V 200".into(),
        destination: t2,
        speed: Some(800),
    });
    r.run(40.0);
    let t = r.train("V 200");
    assert_eq!((t.block, t.speed), (r.s.loop_block, 0), "{}", r.log());
    assert_eq!(
        t.waiting.as_deref(),
        Some("Station track 2 is occupied by railbus")
    );
    // Hand-switching a turnout the waiting train holds is refused? It holds
    // none yet; but the railbus can't be removed while... it stands, so it can.
    r.ok(Request::RemoveTrain {
        key: "railbus".into(),
    });
    r.w.remove("railbus");
    r.pump();
    r.run(20.0);
    let t = r.train("V 200");
    assert_eq!((t.block, t.destination), (t2, None), "{}", r.log());
}

#[test]
fn turnouts_under_a_route_cannot_be_switched_by_hand() {
    let mut r = Rig::new();
    let (t1, t2) = (r.s.track1, r.s.track2);
    let east = r.east_end(t1);
    r.place("V 200", V200, t1, east);
    r.ok(Request::SendTrain {
        key: "V 200".into(),
        destination: t2,
        speed: Some(500),
    });
    r.run(0.5);
    let refused =
        r.c.handle(
            Request::SetSwitch {
                piece: r.s.east,
                position: 1,
            },
            r.now,
        )
        .unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!("turnout #{} is locked by V 200", r.s.east)
    );
}

#[test]
fn trains_are_saved_and_restored() {
    let mut r = Rig::new();
    let east = r.east_end(r.s.track1);
    r.place("V 200", V200, r.s.track1, east);
    let state = r.c.operating_state();
    assert_eq!(state.trains.len(), 1);
    assert_eq!(state.trains[0].loco, "MM 21");
    let c = Controller::new(ControlConfig::from_layout(&r.s.layout), &state);
    let t = &c.snapshot().trains[0];
    assert_eq!((t.name.as_str(), t.block), ("V 200", r.s.track1));
}

#[test]
fn a_train_sent_the_other_way_round_stops_inside_its_destination() {
    // As tried live: facing west, round the loop the other way, into
    // station track 2 through the east turnout; the west turnout beyond
    // stays straight, so overrunning the block derails it.
    let mut r = Rig::new();
    // Commands reach the track 100 ms late, as through threads and a bus.
    r.lag = 2;
    let (t1, t2) = (r.s.track1, r.s.track2);
    let east = r.east_end(t1);
    let west = r.c.config.blocks.opposite(t1, east).unwrap();
    let p = Placement {
        key: "v200".into(),
        name: "V 200".into(),
        loco: V200,
        length: 200.0,
        max_kmh: None,
        block: t1,
        toward: west,
        gap: crate::sim::HEAD_MARGIN,
    };
    r.ok(Request::PlaceTrain(p.clone()));
    r.w.place(&p, Direction::Forward);
    r.pump();
    r.ok(Request::SendTrain {
        key: "v200".into(),
        destination: t2,
        speed: Some(800),
    });
    r.run(40.0);
    let t = r.train("v200");
    assert!(r.w.power(), "derailed:\n{}", r.log());
    assert_eq!((t.block, t.destination), (t2, None), "{}", r.log());
}

#[test]
fn a_waiting_or_moving_train_can_be_taken_off() {
    let mut r = Rig::new();
    let (t1, t2) = (r.s.track1, r.s.track2);
    let east2 = r.east_end(t2);
    r.place("railbus", RAILBUS, t2, east2);
    let east = r.east_end(t1);
    r.place("V 200", V200, t1, east);
    r.ok(Request::SendTrain {
        key: "V 200".into(),
        destination: t2,
        speed: Some(800),
    });
    r.run(40.0);
    assert!(r.train("V 200").waiting.is_some(), "{}", r.log());
    // Waiting in the loop: taken off, the loop and its turnouts are free.
    r.ok(Request::RemoveTrain { key: "V 200".into() });
    r.w.remove("V 200");
    r.pump();
    let snap = r.c.snapshot();
    assert!(snap.trains.iter().all(|t| t.key != "V 200"));
    let lp = snap.blocks.iter().find(|b| b.id == r.s.loop_block).unwrap();
    assert_eq!(lp.train, None);
    assert!(snap.switches.iter().all(|s| s.locked_by.is_none()));

    // Moving: stopped, then taken off.
    r.ok(Request::SetSwitch {
        piece: r.s.east,
        position: 1,
    });
    r.run(0.5);
    r.ok(drive(RAILBUS, 500));
    r.run(0.5);
    assert!(
        r.train("railbus").speed > 0,
        "{:?}\n{}",
        r.train("railbus"),
        r.log()
    );
    let out = r.ok(Request::RemoveTrain {
        key: "railbus".into(),
    });
    assert!(out.contains("stopped and taken off"), "{out}");
    let l =
        r.c.snapshot()
            .locos
            .into_iter()
            .find(|l| l.loco == RAILBUS)
            .unwrap();
    assert_eq!(l.speed, 0);
}

#[test]
fn a_train_can_be_placed_at_the_beginning_middle_or_end_of_a_block() {
    let block = crate::testing::STATION_LENGTH;
    for (spot, front_x) in [(Spot::Start, 360.0), (Spot::Middle, 736.6), (Spot::End, 924.9)] {
        let mut r = Rig::new();
        let (t1, east) = (r.s.track1, r.east_end(r.s.track1));
        let p = Placement {
            key: "v200".into(),
            name: "V 200".into(),
            loco: V200,
            length: 230.0,
            max_kmh: None,
            block: t1,
            toward: east,
            gap: spot.gap(block, 230.0),
        };
        r.ok(Request::PlaceTrain(p.clone()));
        r.w.place(&p, Direction::Forward);
        r.pump();
        // The front is on the piece that starts at `front_x` (pieces run west to east).
        let (piece, _) = r.w.front("v200").unwrap();
        let x = r.s.layout.piece(piece).unwrap().pose.pos.x;
        assert!((x - front_x).abs() < 0.5, "{spot:?}: front on the piece at x {x}");
        assert_eq!(
            r.w.occupied().iter().copied().collect::<Vec<_>>(),
            [t1],
            "{spot:?}"
        );
        // Saved where it stands.
        // Drawn on the track: as long as the train, its front where it stands.
        let body = r.c.snapshot().trains[0].body.clone();
        let along: f64 = body
            .windows(2)
            .map(|w| ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt())
            .sum();
        assert!((along - 230.0).abs() < 1.0, "{spot:?}: body {along} mm");
        let track_end = 1096.6; // the east end of station track 1
        assert!(
            (track_end - body[0][0] - p.gap).abs() < 1.0,
            "{spot:?}: front at {:?}",
            body[0]
        );
        assert!(
            body.iter().all(|q| q[1].abs() < 0.1),
            "{spot:?}: on track 1 (y 0)"
        );
        let gap = r.c.operating_state().trains[0].gap_mm.unwrap();
        assert!((gap - p.gap).abs() < 0.2, "{spot:?}: {gap} vs {}", p.gap);
    }
    assert_eq!(Spot::Middle.gap(block, 230.0), (block - 230.0) / 2.0);
}

#[test]
fn a_reversed_train_restored_after_a_restart_still_goes_the_right_way() {
    // As seen live: a train turned round by hand, the app closed and
    // opened again, then sent somewhere.
    let mut r = Rig::new();
    let (t1, t2) = (r.s.track1, r.s.track2);
    let east = r.east_end(t1);
    r.place("V 200", V200, t1, east);
    // Turned round: reverse now runs west, round the loop the other way.
    r.ok(Request::Throttle {
        loco: V200,
        speed: 0,
        direction: Direction::Reverse,
    });
    r.run(0.5);
    let state = r.c.operating_state();
    assert!(state.trains[0].reversed);

    // Restart: controller and simulator both from the saved state, as
    // `Operation::start` does.
    let saved = &state.trains[0];
    let mut c = Controller::new(ControlConfig::from_layout(&r.s.layout), &state);
    let mut w = SimWorld::new(&r.s.layout, &Default::default());
    let p = Placement {
        key: saved.key.clone(),
        name: saved.name.clone(),
        loco: V200,
        length: saved.length_mm,
        max_kmh: saved.max_kmh,
        block: saved.block,
        toward: (railcraft_core::PieceId(saved.toward.0), saved.toward.1),
        gap: saved.gap_mm.unwrap(),
    };
    w.place(&p, Direction::Reverse);
    c.on_station(StationEvent::Connected { name: "Sim".into() }, r.now);
    std::mem::swap(&mut r.c, &mut c);
    std::mem::swap(&mut r.w, &mut w);
    r.ok(Request::Power(true));
    r.run(0.2);
    r.ok(Request::SendTrain {
        key: saved.key.clone(),
        destination: t2,
        speed: Some(600),
    });
    r.run(40.0);
    let t = r.train(&saved.key);
    assert!(r.w.power(), "stopped:\n{}", r.log());
    assert_eq!((t.block, t.destination), (t2, None), "{}", r.log());
}
