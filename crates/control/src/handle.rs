//! Running the controller on its own thread.

use crate::{ControlConfig, Controller, Refusal, Request, Snapshot};
use railcraft_fileformat::OperatingState;
use railcraft_protocols::{LocoAddress, Station, StationEvent, StationLink};
use std::collections::BTreeMap;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long a request may wait for the controller's answer.
const ANSWER: Duration = Duration::from_secs(2);
/// Changes to the operating state are saved this long after the last one
/// (short: the window may be closed at any moment).
const SAVE_AFTER: Duration = Duration::from_millis(100);
/// The controller's heartbeat (for timed work: braking, estimates).
const TICK: Duration = Duration::from_millis(50);

enum Message {
    Request(Request, Sender<Result<String, Refusal>>),
    Station(StationEvent),
    Reconfigure(ControlConfig),
    Names(BTreeMap<LocoAddress, String>),
    Stop,
}

/// The controller running on its own thread, connected to a command
/// station. Cheap to share: clone the `Arc` it lives in. Dropping it saves
/// the operating state, closes the connection and stops the thread.
pub struct ControllerHandle {
    tx: Sender<Message>,
    snapshot: Arc<RwLock<Arc<Snapshot>>>,
    thread: Option<JoinHandle<()>>,
}

impl ControllerHandle {
    /// Start a controller for a layout. `save` is called (on the controller
    /// thread) with the operating state to store; `notify` after every
    /// change, e.g. to repaint the UI.
    pub fn start(
        config: ControlConfig,
        saved: &OperatingState,
        station: Box<dyn Station>,
        mut save: impl FnMut(OperatingState) + Send + 'static,
        notify: impl Fn() + Send + 'static,
    ) -> Self {
        let mut controller = Controller::new(config, saved);
        let snapshot = Arc::new(RwLock::new(Arc::new(controller.snapshot())));
        let (tx, rx) = mpsc::channel();
        let shared = snapshot.clone();
        let events = tx.clone();
        let thread = std::thread::Builder::new()
            .name("railcraft-controller".into())
            .spawn(move || {
                let link = StationLink::start(station, move |e| {
                    events.send(Message::Station(e)).ok();
                });
                let start = Instant::now();
                let mut save_at: Option<Instant> = None;
                let mut published = controller.revision();
                loop {
                    let message = rx.recv_timeout(TICK);
                    let now = start.elapsed();
                    let mut answer = None;
                    let stop = match message {
                        Ok(Message::Request(r, reply)) => {
                            answer = Some((reply, controller.handle(r, now)));
                            false
                        }
                        Ok(Message::Station(e)) => {
                            controller.on_station(e, now);
                            false
                        }
                        Ok(Message::Reconfigure(c)) => {
                            controller.reconfigure(c);
                            false
                        }
                        Ok(Message::Names(n)) => {
                            controller.set_names(n);
                            false
                        }
                        Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => true,
                        Err(RecvTimeoutError::Timeout) => false,
                    };
                    controller.tick(start.elapsed());
                    for c in controller.take_commands() {
                        link.send(c);
                    }
                    if controller.take_state_changed() {
                        save_at = Some(Instant::now() + SAVE_AFTER);
                    }
                    if save_at.is_some_and(|t| stop || Instant::now() >= t) {
                        save_at = None;
                        save(controller.operating_state());
                    }
                    if controller.revision() != published {
                        published = controller.revision();
                        *shared.write().expect("snapshot") = Arc::new(controller.snapshot());
                        notify();
                    }
                    // Answer once the snapshot shows the change.
                    if let Some((reply, result)) = answer {
                        reply.send(result).ok();
                    }
                    if stop {
                        return;
                    }
                }
            })
            .expect("start the controller thread");
        Self {
            tx,
            snapshot,
            thread: Some(thread),
        }
    }

    /// Ask the controller to do something and wait for its answer.
    pub fn request(&self, request: Request) -> Result<String, Refusal> {
        let (reply, answer) = mpsc::channel();
        self.tx
            .send(Message::Request(request, reply))
            .map_err(|_| Refusal::NoAnswer)?;
        answer.recv_timeout(ANSWER).map_err(|_| Refusal::NoAnswer)?
    }

    /// The latest picture of the layout; never blocks on the controller.
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snapshot.read().expect("snapshot").clone()
    }

    /// Loco names to use in the log.
    pub fn set_names(&self, names: BTreeMap<LocoAddress, String>) {
        self.tx.send(Message::Names(names)).ok();
    }

    /// The layout changed in the designer.
    pub fn reconfigure(&self, config: ControlConfig) {
        self.tx.send(Message::Reconfigure(config)).ok();
    }
}

impl Drop for ControllerHandle {
    fn drop(&mut self) {
        self.tx.send(Message::Stop).ok();
        if let Some(t) = self.thread.take() {
            t.join().ok();
        }
    }
}
