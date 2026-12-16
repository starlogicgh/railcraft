//! The thread that owns the connection to the command station.

use crate::{Command, CommandQueue, Station, StationEvent};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Longest time a poll may wait, so new commands go out quickly.
const POLL: Duration = Duration::from_millis(5);
/// How long to wait before connecting again after a failure.
const RETRY: Duration = Duration::from_secs(2);

enum Message {
    Command(Command),
    Stop,
}

/// A command station running on its own thread. Commands go through a
/// [`CommandQueue`]; everything the station reports goes to `sink`.
/// Dropping the link closes the connection.
pub struct StationLink {
    tx: Sender<Message>,
    thread: Option<JoinHandle<()>>,
}

impl StationLink {
    pub fn start(mut station: Box<dyn Station>, mut sink: impl FnMut(StationEvent) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("railcraft-station".into())
            .spawn(move || run(&mut *station, &rx, &mut sink))
            .expect("start the command station thread");
        Self {
            tx,
            thread: Some(thread),
        }
    }

    pub fn send(&self, command: Command) {
        self.tx.send(Message::Command(command)).ok();
    }
}

impl Drop for StationLink {
    fn drop(&mut self) {
        self.tx.send(Message::Stop).ok();
        if let Some(t) = self.thread.take() {
            t.join().ok();
        }
    }
}

fn run(station: &mut dyn Station, rx: &Receiver<Message>, sink: &mut dyn FnMut(StationEvent)) {
    let start = Instant::now();
    let mut queue = CommandQueue::new();
    let mut connected = false;
    let mut retry_at = Duration::ZERO;
    loop {
        // Take every waiting command; while idle, wait for one briefly.
        let now = start.elapsed();
        let wait = if connected {
            Duration::ZERO
        } else {
            retry_at.saturating_sub(now).min(POLL * 20)
        };
        match rx.recv_timeout(wait) {
            Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => {
                return flush(station, &mut queue, connected);
            }
            Ok(Message::Command(c)) => queue.push(c),
            Err(RecvTimeoutError::Timeout) => {}
        }
        loop {
            match rx.try_recv() {
                Ok(Message::Command(c)) => queue.push(c),
                Ok(Message::Stop) => return flush(station, &mut queue, connected),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return flush(station, &mut queue, connected),
            }
        }

        if !connected {
            if start.elapsed() < retry_at {
                continue;
            }
            match station.connect() {
                Ok(()) => {
                    connected = true;
                    sink(StationEvent::Connected { name: station.name() });
                }
                Err(e) => {
                    retry_at = start.elapsed() + RETRY;
                    sink(StationEvent::Disconnected {
                        reason: e.to_string(),
                    });
                    // Nothing waiting may go out late, when the station
                    // comes back: the controller sends again.
                    queue = CommandQueue::new();
                    continue;
                }
            }
        }

        let now = start.elapsed();
        while let Some(command) = queue.next(now) {
            match station.send(&command) {
                Ok(()) => {
                    if let Command::AccessoryOff {
                        protocol,
                        address,
                        port,
                    } = command
                    {
                        sink(StationEvent::AccessoryDone {
                            protocol,
                            address,
                            port,
                        });
                    }
                }
                Err(crate::ProtocolError::Refused(error)) => sink(StationEvent::Failed {
                    command: format!("{command:?}"),
                    error,
                }),
                Err(e) => {
                    connected = false;
                    retry_at = start.elapsed() + RETRY;
                    queue = CommandQueue::new();
                    sink(StationEvent::Disconnected {
                        reason: e.to_string(),
                    });
                    break;
                }
            }
        }
        if !connected {
            continue;
        }

        let wait = queue.next_due(start.elapsed()).unwrap_or(POLL).min(POLL);
        match station.poll(wait) {
            Ok(events) => events.into_iter().for_each(&mut *sink),
            Err(e) => {
                connected = false;
                retry_at = start.elapsed() + RETRY;
                queue = CommandQueue::new();
                sink(StationEvent::Disconnected {
                    reason: e.to_string(),
                });
            }
        }
    }
}

/// Closing: send the stop and power commands still waiting, so an
/// emergency stop sent just before closing still arrives.
fn flush(station: &mut dyn Station, queue: &mut CommandQueue, connected: bool) {
    if !connected {
        return;
    }
    while let Some(c) = queue.next(Duration::ZERO) {
        if matches!(c, Command::EmergencyStop | Command::Power(_)) {
            station.send(&c).ok();
        }
    }
}
