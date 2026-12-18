use super::*;
use crate::{ControlConfig, Request};
use railcraft_core::geometry::Segment;
use railcraft_core::switches::{DEFAULT_SWITCH_TIME_MS, SwitchControl};
use railcraft_core::{Layout, PieceGeometry, PieceId, Pose};
use railcraft_protocols::LocoProtocol;

const T: Duration = Duration::ZERO;

// Piece ids in the test layout.
const STRAIGHT: u64 = 4;
const TURNOUT: u64 = 5;
const THREE_WAY: u64 = 6;
const BARE: u64 = 7;

/// A layout with a straight, a turnout at address 12, a three-way turnout
/// at 5 and 6, and a turnout without a decoder.
fn layout() -> Layout {
    let mut l = Layout::new("Test");
    let turnout = |turns: &[f64]| PieceGeometry::Turnout {
        routes: turns
            .iter()
            .map(|&a| {
                if a == 0.0 {
                    vec![Segment::Straight { length: 188.3 }]
                } else {
                    vec![Segment::Arc {
                        radius: 437.5,
                        angle: a,
                    }]
                }
            })
            .collect(),
    };
    let ids = [
        l.add_piece(
            "t/straight",
            PieceGeometry::Straight { length: 188.3 },
            Pose::IDENTITY,
        ),
        l.add_piece("t/turnout", turnout(&[0.0, -0.4]), Pose::IDENTITY),
        l.add_piece("t/three-way", turnout(&[0.0, 0.4, -0.4]), Pose::IDENTITY),
        l.add_piece("t/turnout", turnout(&[0.0, 0.4]), Pose::IDENTITY),
    ];
    assert_eq!(ids.map(|i| i.0), [STRAIGHT, TURNOUT, THREE_WAY, BARE]);
    let control = |addresses: &[u16]| SwitchControl {
        protocol: AccessoryProtocol::Mm,
        addresses: addresses.to_vec(),
        inverted: false,
        switch_time_ms: DEFAULT_SWITCH_TIME_MS,
    };
    l.piece_mut(PieceId(TURNOUT)).unwrap().switch = Some(control(&[12]));
    l.piece_mut(PieceId(THREE_WAY)).unwrap().switch = Some(control(&[5, 6]));
    l
}

fn controller() -> Controller {
    Controller::new(ControlConfig::from_layout(&layout()), &OperatingState::default())
}

/// Connected, track power on, commands so far taken.
fn running() -> Controller {
    let mut c = controller();
    c.on_station(StationEvent::Connected { name: "Sim".into() }, T);
    c.on_station(StationEvent::Power(true), T);
    c.take_commands();
    c
}

const V200: LocoAddress = LocoAddress {
    protocol: LocoProtocol::Mm,
    address: 21,
};

fn done(address: u16, port: Port) -> StationEvent {
    StationEvent::AccessoryDone {
        protocol: AccessoryProtocol::Mm,
        address,
        port,
    }
}

fn switch(c: &Controller, piece: u64) -> crate::SwitchState {
    c.snapshot()
        .switches
        .into_iter()
        .find(|s| s.piece == piece)
        .unwrap()
}

#[test]
fn nothing_moves_without_a_station_or_power() {
    let mut c = controller();
    let drive = Request::Throttle {
        loco: V200,
        speed: 300,
        direction: Direction::Forward,
    };
    assert_eq!(c.handle(drive.clone(), T), Err(Refusal::NotConnected));
    c.on_station(StationEvent::Connected { name: "Sim".into() }, T);
    assert_eq!(c.handle(drive.clone(), T), Err(Refusal::PowerOff));
    assert_eq!(
        c.handle(
            Request::SetSwitch {
                piece: TURNOUT,
                position: 1
            },
            T
        ),
        Err(Refusal::PowerOff)
    );
    assert!(c.take_commands().is_empty());
    assert!(c.snapshot().log.iter().any(|e| e.kind == LogKind::Refused));
}

#[test]
fn emergency_stop_always_wins() {
    let mut c = controller();
    // Even without a station.
    assert!(c.handle(Request::EmergencyStop, T).is_ok());
    assert_eq!(c.take_commands(), [Command::EmergencyStop]);

    let mut c = running();
    c.handle(
        Request::Throttle {
            loco: V200,
            speed: 300,
            direction: Direction::Forward,
        },
        T,
    )
    .unwrap();
    c.handle(
        Request::SetSwitch {
            piece: TURNOUT,
            position: 1,
        },
        T,
    )
    .unwrap();
    c.handle(Request::EmergencyStop, T).unwrap();
    let s = c.snapshot();
    assert_eq!(s.power, Power::Off);
    assert_eq!(s.locos[0].speed, 0);
    // The turnout may have stopped halfway.
    assert_eq!(switch(&c, TURNOUT).position, None);
    assert_eq!(switch(&c, TURNOUT).moving_to, None);
    assert_eq!(s.log.last().unwrap().kind, LogKind::Alarm);
}

#[test]
fn a_turnout_is_known_once_the_station_has_switched_it() {
    let mut c = running();
    assert_eq!(switch(&c, TURNOUT).position, None);
    c.handle(
        Request::SetSwitch {
            piece: TURNOUT,
            position: 1,
        },
        T,
    )
    .unwrap();
    assert_eq!(
        c.take_commands(),
        [Command::Accessory {
            protocol: AccessoryProtocol::Mm,
            address: 12,
            port: Port::Red,
            duration_ms: 200,
        }]
    );
    assert_eq!(switch(&c, TURNOUT).moving_to.as_deref(), Some("diverging"));
    assert!(!c.take_state_changed());
    c.on_station(done(12, Port::Red), T);
    assert_eq!(switch(&c, TURNOUT).position.as_deref(), Some("diverging"));
    assert!(c.take_state_changed());
    assert_eq!(c.operating_state().switches.get(&TURNOUT), Some(&1));
}

#[test]
fn a_three_way_turnout_waits_for_both_drives() {
    let mut c = running();
    c.handle(
        Request::SetSwitch {
            piece: THREE_WAY,
            position: 0,
        },
        T,
    )
    .unwrap();
    assert_eq!(c.take_commands().len(), 2);
    c.on_station(done(5, Port::Green), T);
    assert_eq!(switch(&c, THREE_WAY).position, None);
    c.on_station(done(6, Port::Green), T);
    assert_eq!(switch(&c, THREE_WAY).position.as_deref(), Some("straight"));
}

#[test]
fn refusals_say_what_to_do() {
    let mut c = running();
    assert_eq!(
        c.handle(
            Request::SetSwitch {
                piece: STRAIGHT,
                position: 0
            },
            T
        ),
        Err(Refusal::NotASwitch(STRAIGHT))
    );
    assert_eq!(
        c.handle(
            Request::SetSwitch {
                piece: BARE,
                position: 1
            },
            T
        ),
        Err(Refusal::NoDecoder(BARE))
    );
    let r = c
        .handle(
            Request::SetSwitch {
                piece: THREE_WAY,
                position: 3,
            },
            T,
        )
        .unwrap_err();
    assert_eq!(
        r.to_string(),
        "piece 6 has no position 3; it has 0 (straight), 1 (left), 2 (right)"
    );
    let bad = Request::Throttle {
        loco: LocoAddress {
            protocol: LocoProtocol::Mm,
            address: 300,
        },
        speed: 0,
        direction: Direction::Forward,
    };
    assert!(c.handle(bad, T).unwrap_err().to_string().contains("1–255"));
    assert!(c.take_commands().is_empty());
}

#[test]
fn a_locked_turnout_cannot_be_switched() {
    let mut c = running();
    c.lock_switch(TURNOUT, "route of V 200").unwrap();
    assert_eq!(
        c.handle(
            Request::SetSwitch {
                piece: TURNOUT,
                position: 0
            },
            T
        ),
        Err(Refusal::Locked {
            piece: TURNOUT,
            name: format!("#{TURNOUT}"),
            by: "route of V 200".into()
        })
    );
    assert!(c.lock_switch(TURNOUT, "route of ICE").is_err());
    c.unlock_switch(TURNOUT);
    assert!(
        c.handle(
            Request::SetSwitch {
                piece: TURNOUT,
                position: 0
            },
            T
        )
        .is_ok()
    );
}

#[test]
fn positions_are_restored_and_survive_layout_changes() {
    let mut saved = OperatingState::default();
    saved.switches.insert(TURNOUT, 1);
    saved.switches.insert(THREE_WAY, 7); // No such position any more: forgotten.
    let mut layout = layout();
    let mut c = Controller::new(ControlConfig::from_layout(&layout), &saved);
    assert_eq!(switch(&c, TURNOUT).position.as_deref(), Some("diverging"));
    assert_eq!(switch(&c, THREE_WAY).position, None);

    layout.piece_mut(PieceId(BARE)).unwrap().switch = layout.piece(PieceId(TURNOUT)).unwrap().switch.clone();
    c.reconfigure(ControlConfig::from_layout(&layout));
    assert!(switch(&c, BARE).has_decoder);
    assert_eq!(switch(&c, TURNOUT).position.as_deref(), Some("diverging"));
}

#[test]
fn the_handheld_is_followed() {
    let mut c = running();
    c.on_station(
        StationEvent::LocoSpeed {
            loco: V200,
            speed: 400,
        },
        T,
    );
    c.on_station(
        StationEvent::LocoFunction {
            loco: V200,
            function: 0,
            on: true,
        },
        T,
    );
    let l = &c.snapshot().locos[0];
    assert_eq!((l.speed, l.functions_on.as_slice()), (400, &[0u8][..]));
    c.on_station(StationEvent::Power(false), T);
    assert_eq!(c.snapshot().locos[0].speed, 0);
    // Connection lost: power unknown, requests refused.
    c.on_station(
        StationEvent::Disconnected {
            reason: "gone".into(),
        },
        T,
    );
    assert_eq!(c.snapshot().power, Power::Unknown);
    assert_eq!(c.handle(Request::Power(true), T), Err(Refusal::NotConnected));
}

#[test]
fn the_controller_runs_on_its_own_thread_with_a_simulator() {
    use crate::ControllerHandle;
    use railcraft_protocols::Simulator;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    let sim = Simulator::new();
    let station = sim.state();
    let saved = Arc::new(Mutex::new(None));
    let saved_in = saved.clone();
    let handle = ControllerHandle::start(
        ControlConfig::from_layout(&layout()),
        &OperatingState::default(),
        Box::new(sim),
        move |s| *saved_in.lock().unwrap() = Some(s),
        || {},
    );
    let wait = |what: &str, ok: &dyn Fn(&crate::Snapshot) -> bool| {
        let until = Instant::now() + Duration::from_secs(3);
        while !ok(&handle.snapshot()) {
            assert!(Instant::now() < until, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait("connection", &|s| s.station.is_some());
    handle.request(Request::Power(true)).unwrap();
    wait("power", &|s| s.power == Power::On);
    handle
        .request(Request::SetSwitch {
            piece: TURNOUT,
            position: 1,
        })
        .unwrap();
    wait("turnout", &|s| {
        s.switches
            .iter()
            .any(|w| w.piece == TURNOUT && w.position.as_deref() == Some("diverging"))
    });
    assert_eq!(
        station.lock().unwrap().accessories[&(AccessoryProtocol::Mm, 12)],
        Port::Red
    );
    handle.request(Request::EmergencyStop).unwrap();
    wait("stop", &|s| s.power == Power::Off);
    drop(handle);
    assert_eq!(
        saved.lock().unwrap().as_ref().unwrap().switches.get(&TURNOUT),
        Some(&1)
    );
}

#[test]
fn what_locos_do_is_logged_by_name() {
    let mut c = running();
    c.set_names([(V200, "V 200".to_owned())].into());
    let drive = |c: &mut Controller, speed, direction| {
        c.handle(
            Request::Throttle {
                loco: V200,
                speed,
                direction,
            },
            T,
        )
        .unwrap();
    };
    drive(&mut c, 350, Direction::Forward);
    drive(&mut c, 400, Direction::Forward); // Not logged: still running.
    drive(&mut c, 0, Direction::Forward);
    drive(&mut c, 0, Direction::Reverse);
    c.handle(
        Request::Function {
            loco: V200,
            function: 0,
            on: true,
        },
        T,
    )
    .unwrap();
    c.on_station(
        StationEvent::LocoSpeed {
            loco: V200,
            speed: 200,
        },
        T,
    );
    let texts: Vec<String> = c.snapshot().log.into_iter().map(|e| e.text).collect();
    let tail = &texts[texts.len() - 5..];
    assert_eq!(
        tail,
        [
            "V 200 starts forward at 35 %.",
            "V 200 stops.",
            "V 200 turns to reverse.",
            "V 200: F0 on.",
            "V 200 starts reverse at 20 % on the handheld.",
        ]
    );
}

#[test]
fn feedback_contacts_report_their_block_and_a_flicker_does_not_free_it() {
    use railcraft_core::FeedbackContact;
    let mut s = crate::testing::StationLoop::new();
    let track2 = s.track2;
    s.layout
        .block_mut(railcraft_core::BlockId(track2))
        .unwrap()
        .feedback = Some(FeedbackContact {
        module: 1,
        contact: 3,
    });
    let mut c = Controller::new(ControlConfig::from_layout(&s.layout), &OperatingState::default());
    c.on_station(StationEvent::Connected { name: "CAN".into() }, T);
    c.on_station(StationEvent::Power(true), T);
    let occupied = |c: &Controller| {
        c.snapshot()
            .blocks
            .iter()
            .find(|b| b.id == track2)
            .unwrap()
            .occupied
    };
    let contact = |occupied| StationEvent::Feedback {
        module: 1,
        contact: 3,
        occupied,
    };

    // A contact no block uses changes nothing but the feedback list.
    c.on_station(
        StationEvent::Feedback {
            module: 4,
            contact: 1,
            occupied: true,
        },
        T,
    );
    assert_eq!(c.snapshot().power, crate::Power::On);

    // Something where no train is expected stops everything.
    c.on_station(contact(true), T);
    assert!(occupied(&c));
    assert_eq!(c.snapshot().power, crate::Power::Off, "emergency stop");
    let log: Vec<String> = c.snapshot().log.iter().map(|e| e.text.clone()).collect();
    assert!(log.iter().any(|l| l.contains("Station track 2")), "{log:?}");

    // Free for a moment, then occupied again: it stays occupied.
    let ms = Duration::from_millis;
    c.on_station(contact(false), ms(1000));
    c.tick(ms(1500));
    c.on_station(contact(true), ms(1600));
    c.tick(ms(3000));
    assert!(occupied(&c));

    // Free for longer than FREE_AFTER: free.
    c.on_station(contact(false), ms(4000));
    c.tick(ms(4500));
    assert!(occupied(&c), "not yet");
    c.tick(ms(4000) + FREE_AFTER);
    assert!(!occupied(&c));
}
