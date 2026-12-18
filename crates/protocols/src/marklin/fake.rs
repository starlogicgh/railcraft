//! A pretend SRSEII Gleisbox on this computer, for tests: it answers over
//! TCP or UDP the way can2lan and a Gleisbox do. It echoes commands with
//! the response bit set, answers pings for a Gleisbox and a Mobile Station 2,
//! and can be told to report things (an s88 contact, a loco driven on the
//! Mobile Station).

use super::frame::{self, FRAME_LEN, Frame, cmd, sys};
use railcraft_core::{NetTransport, StationSettings};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

pub const GLEISBOX_UID: u32 = 0x4743_0001;
pub const MS2_UID: u32 = 0x4D53_0002;
const TICK: Duration = Duration::from_millis(10);

#[derive(Default)]
struct State {
    received: Vec<Frame>,
    power: Option<bool>,
    tcp_clients: Vec<TcpStream>,
    udp_clients: Vec<SocketAddr>,
}

pub struct FakeGleisbox {
    address: SocketAddr,
    transport: NetTransport,
    state: Arc<Mutex<State>>,
    udp: Option<UdpSocket>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl FakeGleisbox {
    pub fn start(transport: NetTransport) -> std::io::Result<Self> {
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (address, udp, thread) = match transport {
            NetTransport::Tcp => {
                let l = TcpListener::bind("127.0.0.1:0")?;
                l.set_nonblocking(true)?;
                let address = l.local_addr()?;
                let (state, stop) = (state.clone(), stop.clone());
                let t = std::thread::spawn(move || run_tcp(&l, &state, &stop));
                (address, None, t)
            }
            NetTransport::Udp => {
                let s = UdpSocket::bind("127.0.0.1:0")?;
                s.set_read_timeout(Some(TICK))?;
                let address = s.local_addr()?;
                let send = s.try_clone()?;
                let (state, stop) = (state.clone(), stop.clone());
                let t = std::thread::spawn(move || run_udp(&s, &state, &stop));
                (address, Some(send), t)
            }
        };
        Ok(Self {
            address,
            transport,
            state,
            udp,
            stop,
            thread: Some(thread),
        })
    }

    /// Settings that connect to it.
    pub fn settings(&self) -> StationSettings {
        StationSettings {
            host: self.address.to_string(),
            transport: self.transport,
        }
    }

    /// Every frame received, in order.
    pub fn received(&self) -> Vec<Frame> {
        self.lock().received.clone()
    }

    /// Track power as last switched (None until switched).
    pub fn power(&self) -> Option<bool> {
        self.lock().power
    }

    /// Whether a client is connected (TCP) or has sent something (UDP).
    pub fn has_client(&self) -> bool {
        let s = self.lock();
        !s.tcp_clients.is_empty() || !s.udp_clients.is_empty()
    }

    /// Send a frame to every client, as if something on the bus sent it.
    pub fn report(&self, f: Frame) {
        let bytes = f.encode();
        let mut s = self.lock();
        s.tcp_clients.retain_mut(|c| c.write_all(&bytes).is_ok());
        if let Some(u) = &self.udp {
            for c in &s.udp_clients {
                u.send_to(&bytes, c).ok();
            }
        }
    }

    /// An s88 contact (counted from 1 over all modules) changed.
    pub fn report_contact(&self, module: u16, contact: u16, occupied: bool) {
        self.report(Frame::s88_event(
            0,
            frame::contact_number(module, contact),
            occupied,
        ));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for FakeGleisbox {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            t.join().ok();
        }
    }
}

/// What the Gleisbox answers to a frame.
fn answer(state: &Mutex<State>, f: Frame) -> Vec<Frame> {
    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
    s.received.push(f);
    if f.response {
        return Vec::new();
    }
    match f.command {
        cmd::PING => vec![
            Frame::ping_answer(GLEISBOX_UID, (1, 39), 0x0010),
            Frame::ping_answer(MS2_UID, (3, 121), 0x0032),
        ],
        _ => {
            if f.command == cmd::SYSTEM && f.len >= 5 {
                match f.data[4] {
                    sys::GO => s.power = Some(true),
                    sys::STOP => s.power = Some(false),
                    _ => {}
                }
            }
            vec![f.answer(GLEISBOX_UID)]
        }
    }
}

fn run_tcp(listener: &TcpListener, state: &Arc<Mutex<State>>, stop: &AtomicBool) {
    let mut readers: Vec<(TcpStream, Vec<u8>)> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((c, _)) => {
                c.set_nonblocking(true).ok();
                if let Ok(w) = c.try_clone() {
                    state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .tcp_clients
                        .push(w);
                }
                readers.push((c, Vec::new()));
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(_) => return,
        }
        let mut buf = [0u8; 1300];
        readers.retain_mut(|(c, partial)| {
            loop {
                match c.read(&mut buf) {
                    Ok(0) => return false,
                    Ok(n) => {
                        partial.extend_from_slice(&buf[..n]);
                        let whole = partial.len() / FRAME_LEN * FRAME_LEN;
                        let bytes: Vec<u8> = partial.drain(..whole).collect();
                        for f in bytes.chunks(FRAME_LEN).filter_map(Frame::decode) {
                            for a in answer(state, f) {
                                if c.write_all(&a.encode()).is_err() {
                                    return false;
                                }
                            }
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => return true,
                    Err(_) => return false,
                }
            }
        });
        std::thread::sleep(TICK);
    }
}

fn run_udp(socket: &UdpSocket, state: &Arc<Mutex<State>>, stop: &AtomicBool) {
    let mut buf = [0u8; 1300];
    while !stop.load(Ordering::Relaxed) {
        match socket.recv_from(&mut buf) {
            Ok((n, from)) => {
                {
                    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                    if !s.udp_clients.contains(&from) {
                        s.udp_clients.push(from);
                    }
                }
                for f in buf[..n].chunks(FRAME_LEN).filter_map(Frame::decode) {
                    for a in answer(state, f) {
                        socket.send_to(&a.encode(), from).ok();
                    }
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => return,
        }
    }
}
