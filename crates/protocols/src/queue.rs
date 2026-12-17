//! The order commands go out in. Pure logic, with the time passed in, so it
//! can be tested without threads or clocks.

use crate::{AccessoryProtocol, Command, Port};
use std::time::Duration;

/// Pending commands, sent most important first:
///
/// 1. emergency stop and power;
/// 2. loco speeds (a newer speed for the same loco replaces a waiting one,
///    so a throttle being dragged doesn't flood the bus);
/// 3. loco functions;
/// 4. accessories, one coil at a time: each is fired for its duration and
///    switched off again before the next one goes.
///
/// An emergency stop or power off drops waiting speeds, functions and
/// accessories: they must never go out after the stop.
#[derive(Debug, Default)]
pub struct CommandQueue {
    pending: Vec<(u64, Command)>,
    seq: u64,
    busy: Option<(Duration, (AccessoryProtocol, u16, Port))>,
}

impl CommandQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, command: Command) {
        match &command {
            Command::EmergencyStop | Command::Power(false) => {
                self.pending
                    .retain(|(_, c)| matches!(c, Command::AccessoryOff { .. } | Command::Power(_)));
            }
            Command::LocoSpeed { loco, .. } => {
                let loco = *loco;
                self.pending
                    .retain(|(_, c)| !matches!(c, Command::LocoSpeed { loco: l, .. } if *l == loco));
            }
            _ => {}
        }
        self.seq += 1;
        self.pending.push((self.seq, command));
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty() && self.busy.is_none()
    }

    /// The next command to send at time `now`, if any is due.
    pub fn next(&mut self, now: Duration) -> Option<Command> {
        if let Some((until, (protocol, address, port))) = self.busy
            && now >= until
        {
            self.busy = None;
            return Some(Command::AccessoryOff {
                protocol,
                address,
                port,
            });
        }
        let busy = self.busy.is_some();
        let (i, _) = self
            .pending
            .iter()
            .enumerate()
            .filter(|(_, (_, c))| !(busy && matches!(c, Command::Accessory { .. })))
            .min_by_key(|(_, (seq, c))| (c.priority(), *seq))?;
        let (_, command) = self.pending.remove(i);
        if let Command::Accessory {
            protocol,
            address,
            port,
            duration_ms,
        } = command
        {
            self.busy = Some((
                now + Duration::from_millis(duration_ms.into()),
                (protocol, address, port),
            ));
        }
        Some(command)
    }

    /// How long until something is due: zero if a command can go now,
    /// `None` if nothing is waiting.
    pub fn next_due(&self, now: Duration) -> Option<Duration> {
        let sendable = self
            .pending
            .iter()
            .any(|(_, c)| !(self.busy.is_some() && matches!(c, Command::Accessory { .. })));
        if sendable {
            return Some(Duration::ZERO);
        }
        self.busy.map(|(until, _)| until.saturating_sub(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Direction, LocoAddress, LocoProtocol};

    const MS: Duration = Duration::from_millis(1);

    fn loco(address: u32) -> LocoAddress {
        LocoAddress {
            protocol: LocoProtocol::Mm,
            address,
        }
    }

    fn speed(address: u32, speed: u16) -> Command {
        Command::LocoSpeed {
            loco: loco(address),
            speed,
            direction: Direction::Forward,
        }
    }

    fn turnout(address: u16) -> Command {
        Command::Accessory {
            protocol: AccessoryProtocol::Mm,
            address,
            port: Port::Red,
            duration_ms: 200,
        }
    }

    fn drain(q: &mut CommandQueue, now: Duration) -> Vec<Command> {
        std::iter::from_fn(|| q.next(now)).collect()
    }

    #[test]
    fn emergency_stop_jumps_the_queue_and_drops_waiting_commands() {
        let mut q = CommandQueue::new();
        q.push(turnout(5));
        q.push(speed(21, 400));
        q.push(Command::EmergencyStop);
        assert_eq!(drain(&mut q, Duration::ZERO), [Command::EmergencyStop]);
        assert!(q.is_empty());
    }

    #[test]
    fn a_newer_speed_replaces_a_waiting_one() {
        let mut q = CommandQueue::new();
        q.push(speed(21, 100));
        q.push(speed(87, 300));
        q.push(speed(21, 200));
        assert_eq!(drain(&mut q, Duration::ZERO), [speed(87, 300), speed(21, 200)]);
    }

    #[test]
    fn speeds_go_before_turnouts() {
        let mut q = CommandQueue::new();
        q.push(turnout(5));
        q.push(speed(21, 100));
        assert_eq!(q.next(Duration::ZERO), Some(speed(21, 100)));
    }

    #[test]
    fn turnouts_fire_one_at_a_time() {
        let mut q = CommandQueue::new();
        q.push(turnout(5));
        q.push(turnout(6));
        assert_eq!(drain(&mut q, Duration::ZERO), [turnout(5)]);
        assert_eq!(q.next_due(100 * MS), Some(100 * MS));
        // Locos still drive while a coil is switching.
        q.push(speed(21, 100));
        assert_eq!(drain(&mut q, 100 * MS), [speed(21, 100)]);
        let off = Command::AccessoryOff {
            protocol: AccessoryProtocol::Mm,
            address: 5,
            port: Port::Red,
        };
        assert_eq!(drain(&mut q, 200 * MS), [off, turnout(6)]);
        assert_eq!(drain(&mut q, 399 * MS), []);
        assert_eq!(drain(&mut q, 400 * MS).len(), 1);
        assert!(q.is_empty());
        assert_eq!(q.next_due(400 * MS), None);
    }

    #[test]
    fn a_coil_is_still_switched_off_after_an_emergency_stop() {
        let mut q = CommandQueue::new();
        q.push(turnout(5));
        q.next(Duration::ZERO);
        q.push(Command::EmergencyStop);
        assert_eq!(drain(&mut q, Duration::ZERO), [Command::EmergencyStop]);
        assert!(matches!(q.next(200 * MS), Some(Command::AccessoryOff { .. })));
    }
}
