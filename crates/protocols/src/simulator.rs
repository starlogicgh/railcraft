//! A command station without hardware, for development, tests and trying
//! RailCraft without a layout.

use crate::{AccessoryProtocol, Port};
use crate::{Command, Direction, LocoAddress, ProtocolError, Station, StationEvent};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What the simulated station has been told, and events waiting to be
/// reported (as if from a handheld or feedback module).
#[derive(Debug, Default)]
pub struct SimState {
    pub power: bool,
    pub locos: HashMap<LocoAddress, (u16, Direction)>,
    pub functions: HashMap<(LocoAddress, u8), bool>,
    /// The last output fired on each accessory address.
    pub accessories: HashMap<(AccessoryProtocol, u16), Port>,
    /// Every command received, in order.
    pub received: Vec<Command>,
    /// Events the station will report on its next poll.
    pub outbox: Vec<StationEvent>,
    /// Make the next `send` fail as if the connection dropped.
    pub fail_next: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Simulator {
    state: Arc<Mutex<SimState>>,
}

impl Simulator {
    pub fn new() -> Self {
        Self::default()
    }

    /// The simulated station's state, to inspect it or inject events.
    pub fn state(&self) -> Arc<Mutex<SimState>> {
        self.state.clone()
    }
}

impl Station for Simulator {
    fn name(&self) -> String {
        "Simulator".into()
    }

    fn connect(&mut self) -> Result<(), ProtocolError> {
        Ok(())
    }

    fn send(&mut self, command: &Command) -> Result<(), ProtocolError> {
        let mut s = self.state.lock().expect("simulator state");
        if std::mem::take(&mut s.fail_next) {
            return Err(ProtocolError::Io("simulated connection loss".into()));
        }
        s.received.push(command.clone());
        match *command {
            Command::EmergencyStop | Command::Power(false) => {
                s.power = false;
                s.outbox.push(StationEvent::Power(false));
            }
            Command::Power(true) => {
                s.power = true;
                s.outbox.push(StationEvent::Power(true));
            }
            Command::LocoSpeed {
                loco,
                speed,
                direction,
            } => {
                s.locos.insert(loco, (speed, direction));
            }
            Command::LocoFunction { loco, function, on } => {
                s.functions.insert((loco, function), on);
            }
            Command::Accessory {
                protocol,
                address,
                port,
                ..
            } => {
                s.accessories.insert((protocol, address), port);
            }
            Command::AccessoryOff { .. } => {}
        }
        Ok(())
    }

    fn poll(&mut self, wait: Duration) -> Result<Vec<StationEvent>, ProtocolError> {
        let events = std::mem::take(&mut self.state.lock().expect("simulator state").outbox);
        if events.is_empty() {
            std::thread::sleep(wait);
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LocoProtocol, StationLink};
    use std::sync::mpsc;

    #[test]
    fn a_link_sends_commands_and_reports_events() {
        let sim = Simulator::new();
        let state = sim.state();
        let (tx, rx) = mpsc::channel();
        let link = StationLink::start(Box::new(sim), move |e| {
            tx.send(e).ok();
        });
        let wait = |pred: &dyn Fn(&StationEvent) -> bool| loop {
            let e = rx.recv_timeout(Duration::from_secs(2)).expect("event");
            if pred(&e) {
                return e;
            }
        };
        wait(&|e| matches!(e, StationEvent::Connected { .. }));

        link.send(Command::Power(true));
        wait(&|e| *e == StationEvent::Power(true));
        let loco = LocoAddress {
            protocol: LocoProtocol::Mm,
            address: 21,
        };
        link.send(Command::LocoSpeed {
            loco,
            speed: 300,
            direction: Direction::Forward,
        });
        link.send(Command::Accessory {
            protocol: AccessoryProtocol::Mm,
            address: 12,
            port: Port::Red,
            duration_ms: 50,
        });
        wait(&|e| matches!(e, StationEvent::AccessoryDone { address: 12, .. }));
        {
            let s = state.lock().unwrap();
            assert_eq!(s.locos[&loco], (300, Direction::Forward));
            assert_eq!(s.accessories[&(AccessoryProtocol::Mm, 12)], Port::Red);
        }

        // A loco driven on the handheld is reported.
        state
            .lock()
            .unwrap()
            .outbox
            .push(StationEvent::LocoSpeed { loco, speed: 0 });
        wait(&|e| matches!(e, StationEvent::LocoSpeed { speed: 0, .. }));

        // A dropped connection is reported, and the link connects again.
        state.lock().unwrap().fail_next = true;
        link.send(Command::Power(false));
        wait(&|e| matches!(e, StationEvent::Disconnected { .. }));
    }
}
