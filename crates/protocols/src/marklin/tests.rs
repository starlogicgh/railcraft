use super::*;
use crate::{AccessoryProtocol, LocoProtocol, Port, StationLink};
use std::sync::mpsc;

const LOCO: LocoAddress = LocoAddress {
    protocol: LocoProtocol::Mfx,
    address: 5,
};

fn wait_until(what: &str, f: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(3);
    while !f() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn commands(fake: &FakeGleisbox, command: u8) -> Vec<Frame> {
    fake.received()
        .into_iter()
        .filter(|f| f.command == command && !f.response)
        .collect()
}

fn drive(transport: NetTransport) {
    let fake = FakeGleisbox::start(transport).unwrap();
    let mut station = MarklinCan::new(fake.settings()).with_listen_port(0);
    station.connect().unwrap();
    assert!(station.name().starts_with("Märklin CAN (127.0.0.1:"));

    station.send(&Command::Power(true)).unwrap();
    wait_until("power", || fake.power() == Some(true));
    // The station's answer is reported once.
    let mut events = Vec::new();
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        events.extend(station.poll(Duration::from_millis(20)).unwrap());
    }
    assert_eq!(events, [StationEvent::Power(true)]);
    assert_eq!(station.members().len(), 2, "the ping was answered");
    assert_eq!(station.members()[0].kind, "Gleisbox");

    // A speed in a new direction sends the direction first.
    station
        .send(&Command::LocoSpeed {
            loco: LOCO,
            speed: 400,
            direction: Direction::Reverse,
        })
        .unwrap();
    station
        .send(&Command::Accessory {
            protocol: AccessoryProtocol::Mm,
            address: 12,
            port: Port::Red,
            duration_ms: 200,
        })
        .unwrap();
    wait_until("accessory", || !commands(&fake, cmd::ACCESSORY).is_empty());
    assert_eq!(
        commands(&fake, cmd::LOCO_DIRECTION),
        [Frame::loco_direction(0x4005, Direction::Reverse)]
    );
    assert_eq!(commands(&fake, cmd::LOCO_SPEED), [Frame::loco_speed(0x4005, 400)]);
    assert_eq!(
        commands(&fake, cmd::ACCESSORY),
        [Frame::accessory(0x300B, Port::Red, true)]
    );

    // Echoes of our own commands aren't reported; a change on the
    // Mobile Station and an s88 contact are.
    fake.report(Frame::loco_speed(0x4005, 250).answer(fake::MS2_UID));
    fake.report_contact(2, 5, true);
    let mut events = Vec::new();
    let until = Instant::now() + Duration::from_secs(3);
    while events.len() < 2 && Instant::now() < until {
        events.extend(station.poll(Duration::from_millis(20)).unwrap());
    }
    assert_eq!(
        events,
        [
            StationEvent::LocoSpeed {
                loco: LOCO,
                speed: 250
            },
            StationEvent::Feedback {
                module: 2,
                contact: 5,
                occupied: true
            },
        ]
    );
}

#[test]
fn drives_over_tcp() {
    drive(NetTransport::Tcp);
}

#[test]
fn drives_over_udp() {
    drive(NetTransport::Udp);
}

#[test]
fn probe_lists_the_bus() {
    for t in [NetTransport::Tcp, NetTransport::Udp] {
        let fake = FakeGleisbox::start(t).unwrap();
        let members = probe(&fake.settings(), 0, Duration::from_millis(300)).unwrap();
        let kinds: Vec<&str> = members.iter().map(|m| m.kind.as_str()).collect();
        assert_eq!(kinds, ["Gleisbox", "Mobile Station 2"], "{t:?}");
        assert_eq!(members[0].version, "1.39");
    }
}

#[test]
fn nothing_answering_is_an_error_with_the_reason() {
    // A port nothing listens on.
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let settings = StationSettings {
        host: free.to_string(),
        transport: NetTransport::Tcp,
    };
    let e = MarklinCan::new(settings).connect().unwrap_err();
    assert!(e.to_string().contains("can't connect"), "{e}");

    let settings = StationSettings {
        host: free.to_string(),
        transport: NetTransport::Udp,
    };
    let e = MarklinCan::new(settings)
        .with_listen_port(0)
        .connect()
        .unwrap_err();
    assert!(e.to_string().contains("no answer"), "{e}");

    let e = resolve(" ").unwrap_err();
    assert!(e.to_string().contains("no command station address"), "{e}");
}

#[test]
fn a_link_reports_a_lost_connection() {
    let fake = FakeGleisbox::start(NetTransport::Tcp).unwrap();
    let (tx, rx) = mpsc::channel();
    let _link = StationLink::start(Box::new(MarklinCan::new(fake.settings())), move |e| {
        tx.send(e).ok();
    });
    let first = rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(matches!(first, StationEvent::Connected { .. }), "{first:?}");
    drop(fake);
    loop {
        match rx.recv_timeout(Duration::from_secs(3)).unwrap() {
            StationEvent::Disconnected { .. } => break,
            _ => continue,
        }
    }
}
