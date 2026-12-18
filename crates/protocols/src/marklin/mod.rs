//! Märklin CAN over the network: the CS2 protocol a Central Station 2/3
//! speaks, and gateways such as can2lan on an SRSEII Gleisbox. Commands
//! are CAN frames, 13 bytes each, over TCP (port 15731) or UDP (sent to
//! 15731, received on 15730). Loco speed, direction and functions, track
//! power and s88 feedback are reported by the station, also when they are
//! changed on a Mobile Station.

mod fake;
pub mod frame;

pub use fake::FakeGleisbox;
pub use frame::Frame;

use crate::{Command, Direction, LocoAddress, MAX_SPEED, ProtocolError, Station, StationEvent};
use frame::{cmd, sys};
use railcraft_core::{NetTransport, StationSettings};
use schemars::JsonSchema;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

/// Where the station listens.
pub const PORT: u16 = 15731;
/// Where the station sends UDP frames.
pub const UDP_LISTEN_PORT: u16 = 15730;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// How long a UDP station has to answer the first ping.
const UDP_ANSWER: Duration = Duration::from_secs(2);

/// A device on the station's CAN bus, as it answers a ping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct BusMember {
    /// The device's unique id, e.g. "0x47430001".
    pub uid: String,
    /// What kind of device it is, from its device id.
    pub kind: String,
    pub device_id: u16,
    /// Software version, "major.minor".
    pub version: String,
}

impl BusMember {
    fn from_ping(f: &Frame) -> Option<Self> {
        (f.command == cmd::PING && f.response && f.len >= 8).then(|| {
            let device = f.word(6);
            Self {
                uid: format!("0x{:08X}", f.uid()),
                kind: frame::device_name(device),
                device_id: device,
                version: format!("{}.{}", f.data[4], f.data[5]),
            }
        })
    }
}

enum Conn {
    Tcp(TcpStream),
    Udp(UdpSocket, SocketAddr),
}

/// The Märklin CAN driver.
pub struct MarklinCan {
    settings: StationSettings,
    listen_port: u16,
    conn: Option<Conn>,
    /// Bytes of a TCP frame not complete yet.
    partial: Vec<u8>,
    /// Frames read but not handled yet.
    pending: Vec<Frame>,
    /// What was last sent or heard per loco, so the station's echo of a
    /// command isn't reported as a change made elsewhere.
    speeds: HashMap<LocoAddress, u16>,
    directions: HashMap<LocoAddress, Direction>,
    functions: HashMap<(LocoAddress, u8), bool>,
    power: Option<bool>,
    members: BTreeMap<String, BusMember>,
}

impl MarklinCan {
    pub fn new(settings: StationSettings) -> Self {
        Self {
            settings,
            listen_port: UDP_LISTEN_PORT,
            conn: None,
            partial: Vec::new(),
            pending: Vec::new(),
            speeds: HashMap::new(),
            directions: HashMap::new(),
            functions: HashMap::new(),
            power: None,
            members: BTreeMap::new(),
        }
    }

    /// Receive UDP on another port than 15730 (0: any free port), for tests.
    pub fn with_listen_port(mut self, port: u16) -> Self {
        self.listen_port = port;
        self
    }

    /// Devices that answered a ping so far.
    pub fn members(&self) -> Vec<BusMember> {
        self.members.values().cloned().collect()
    }

    /// Ask every device on the bus to answer.
    pub fn ping(&mut self) -> Result<(), ProtocolError> {
        self.write(&Frame::ping())
    }

    fn address(&self) -> Result<SocketAddr, ProtocolError> {
        resolve(&self.settings.host)
    }

    fn write(&mut self, f: &Frame) -> Result<(), ProtocolError> {
        let bytes = f.encode();
        match &mut self.conn {
            Some(Conn::Tcp(s)) => s.write_all(&bytes)?,
            Some(Conn::Udp(s, to)) => {
                s.send_to(&bytes, *to)?;
            }
            None => return Err(ProtocolError::NotConnected),
        }
        Ok(())
    }

    /// Read what arrives within `wait` into `pending`.
    fn read(&mut self, wait: Duration) -> Result<(), ProtocolError> {
        let wait = wait.max(Duration::from_millis(1));
        let mut buf = [0u8; 1300];
        match &mut self.conn {
            Some(Conn::Tcp(s)) => {
                s.set_read_timeout(Some(wait))?;
                match s.read(&mut buf) {
                    Ok(0) => {
                        return Err(ProtocolError::Io(
                            "the command station closed the connection".into(),
                        ));
                    }
                    Ok(n) => self.partial.extend_from_slice(&buf[..n]),
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                    Err(e) => return Err(e.into()),
                }
                let whole = self.partial.len() / frame::FRAME_LEN * frame::FRAME_LEN;
                let bytes: Vec<u8> = self.partial.drain(..whole).collect();
                self.pending
                    .extend(bytes.chunks(frame::FRAME_LEN).filter_map(Frame::decode));
            }
            Some(Conn::Udp(s, from)) => {
                s.set_read_timeout(Some(wait))?;
                let expect = from.ip();
                loop {
                    match s.recv_from(&mut buf) {
                        Ok((n, src)) => {
                            if same_host(src.ip(), expect) {
                                self.pending
                                    .extend(buf[..n].chunks(frame::FRAME_LEN).filter_map(Frame::decode));
                            }
                        }
                        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
                        Err(e) => return Err(e.into()),
                    }
                    // Take what else is waiting without waiting again.
                    s.set_read_timeout(Some(Duration::from_millis(1)))?;
                }
            }
            None => return Err(ProtocolError::NotConnected),
        }
        Ok(())
    }

    /// Turn a frame into what the controller needs to hear, if anything.
    fn event(&mut self, f: &Frame) -> Option<StationEvent> {
        if let Some(m) = BusMember::from_ping(f) {
            self.members.insert(m.uid.clone(), m);
            return None;
        }
        match f.command {
            cmd::SYSTEM if f.len >= 5 => {
                let on = match f.data[4] {
                    sys::GO => true,
                    sys::STOP | sys::OVERLOAD => false,
                    _ => return None,
                };
                (self.power.replace(on) != Some(on)).then_some(StationEvent::Power(on))
            }
            cmd::LOCO_SPEED if f.len >= 6 => {
                let loco = frame::loco_from_uid(f.uid())?;
                let speed = f.word(4).min(MAX_SPEED);
                (self.speeds.insert(loco, speed) != Some(speed))
                    .then_some(StationEvent::LocoSpeed { loco, speed })
            }
            cmd::LOCO_DIRECTION if f.len >= 5 => {
                let loco = frame::loco_from_uid(f.uid())?;
                let direction = match f.data[4] {
                    1 => Direction::Forward,
                    2 => Direction::Reverse,
                    _ => return None,
                };
                if self.directions.insert(loco, direction) == Some(direction) {
                    return None;
                }
                // Changing direction stops the loco.
                self.speeds.insert(loco, 0);
                Some(StationEvent::LocoDirection { loco, direction })
            }
            cmd::LOCO_FUNCTION if f.len >= 6 => {
                let loco = frame::loco_from_uid(f.uid())?;
                let (function, on) = (f.data[4], f.data[5] != 0);
                (self.functions.insert((loco, function), on) != Some(on))
                    .then_some(StationEvent::LocoFunction { loco, function, on })
            }
            cmd::S88_EVENT if f.len >= 6 => {
                let (module, contact) = frame::module_contact(f.word(2));
                Some(StationEvent::Feedback {
                    module,
                    contact,
                    occupied: f.data[5] != 0,
                })
            }
            _ => None,
        }
    }

    fn take_events(&mut self) -> Vec<StationEvent> {
        let frames = std::mem::take(&mut self.pending);
        frames.iter().filter_map(|f| self.event(f)).collect()
    }
}

fn same_host(a: IpAddr, b: IpAddr) -> bool {
    a == b || (a.is_loopback() && b.is_loopback())
}

/// "host" or "host:port" (port 15731 when left out).
pub fn resolve(host: &str) -> Result<SocketAddr, ProtocolError> {
    let host = host.trim();
    if host.is_empty() {
        return Err(ProtocolError::Io("no command station address set".into()));
    }
    let target = match host.rsplit_once(':') {
        Some((_, p)) if p.parse::<u16>().is_ok() => host.to_owned(),
        _ => format!("{host}:{PORT}"),
    };
    target
        .to_socket_addrs()
        .map_err(|e| ProtocolError::Io(format!("can't find {host} on the network: {e}")))?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(|| ProtocolError::Io(format!("can't find {host} on the network")))
}

impl Station for MarklinCan {
    fn name(&self) -> String {
        format!("Märklin CAN ({})", self.settings.host.trim())
    }

    fn connect(&mut self) -> Result<(), ProtocolError> {
        self.conn = None;
        self.partial.clear();
        self.pending.clear();
        self.power = None;
        let to = self.address()?;
        let host = self.settings.host.trim().to_owned();
        match self.settings.transport {
            NetTransport::Tcp => {
                let s = TcpStream::connect_timeout(&to, CONNECT_TIMEOUT).map_err(|e| {
                    ProtocolError::Io(format!("can't connect to {host} (TCP {}): {e}", to.port()))
                })?;
                s.set_nodelay(true).ok();
                self.conn = Some(Conn::Tcp(s));
                self.ping()?;
            }
            NetTransport::Udp => {
                let s = UdpSocket::bind(("0.0.0.0", self.listen_port)).map_err(|e| {
                    ProtocolError::Io(format!(
                        "can't receive on UDP port {} (is another program using it?): {e}",
                        self.listen_port
                    ))
                })?;
                self.conn = Some(Conn::Udp(s, to));
                // UDP has no connection: the station must answer a ping.
                self.ping()?;
                let until = Instant::now() + UDP_ANSWER;
                while self.pending.is_empty() && Instant::now() < until {
                    self.read(Duration::from_millis(100))?;
                }
                if self.pending.is_empty() {
                    self.conn = None;
                    return Err(ProtocolError::Io(format!(
                        "no answer from {host} on UDP port {}",
                        to.port()
                    )));
                }
            }
        }
        Ok(())
    }

    fn send(&mut self, command: &Command) -> Result<(), ProtocolError> {
        let loco = |l: LocoAddress| {
            frame::loco_uid(l)
                .ok_or_else(|| ProtocolError::Refused(format!("{l} is not a valid loco address")))
        };
        let accessory = |p, a| {
            frame::accessory_uid(p, a)
                .ok_or_else(|| ProtocolError::Refused(format!("{a} is not a valid accessory address")))
        };
        match *command {
            Command::EmergencyStop | Command::Power(false) => self.write(&Frame::system(0, sys::STOP)),
            Command::Power(true) => self.write(&Frame::system(0, sys::GO)),
            Command::LocoSpeed {
                loco: l,
                speed,
                direction,
            } => {
                let uid = loco(l)?;
                if self.directions.get(&l) != Some(&direction) {
                    self.write(&Frame::loco_direction(uid, direction))?;
                    self.directions.insert(l, direction);
                    self.speeds.insert(l, 0);
                }
                let speed = speed.min(MAX_SPEED);
                self.write(&Frame::loco_speed(uid, speed))?;
                self.speeds.insert(l, speed);
                Ok(())
            }
            Command::LocoFunction {
                loco: l,
                function,
                on,
            } => {
                let uid = loco(l)?;
                self.write(&Frame::loco_function(uid, function, on))?;
                self.functions.insert((l, function), on);
                Ok(())
            }
            Command::Accessory {
                protocol,
                address,
                port,
                ..
            } => self.write(&Frame::accessory(accessory(protocol, address)?, port, true)),
            Command::AccessoryOff {
                protocol,
                address,
                port,
            } => self.write(&Frame::accessory(accessory(protocol, address)?, port, false)),
        }
    }

    fn poll(&mut self, wait: Duration) -> Result<Vec<StationEvent>, ProtocolError> {
        if self.pending.is_empty() {
            self.read(wait)?;
        }
        Ok(self.take_events())
    }
}

/// Connect to a command station, ask every device on its bus to answer,
/// and list them. Changes nothing on the layout.
pub fn probe(
    settings: &StationSettings,
    listen_port: u16,
    wait: Duration,
) -> Result<Vec<BusMember>, ProtocolError> {
    let mut station = MarklinCan::new(settings.clone()).with_listen_port(listen_port);
    station.connect()?;
    let until = Instant::now() + wait;
    while Instant::now() < until {
        station.read(until.saturating_duration_since(Instant::now()))?;
        station.take_events();
    }
    Ok(station.members())
}

/// A command station found on the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FoundStation {
    /// What to connect to: an IP address or host name.
    pub host: String,
    pub transport: NetTransport,
    pub members: Vec<BusMember>,
}

/// Look for Märklin command stations: a ping broadcast over UDP, and the
/// SRSEII's usual name "modellbahn" over TCP.
pub fn discover(listen_port: u16, wait: Duration) -> Result<Vec<FoundStation>, ProtocolError> {
    let by_name = std::thread::spawn(move || {
        let settings = StationSettings::default();
        let ip = resolve(&settings.host).ok()?.ip();
        let members = probe(&settings, 0, wait).ok()?;
        Some((ip, settings.host, members))
    });

    let mut found: BTreeMap<IpAddr, Vec<BusMember>> = BTreeMap::new();
    let broadcast = (|| -> std::io::Result<()> {
        let s = UdpSocket::bind(("0.0.0.0", listen_port))?;
        s.set_broadcast(true)?;
        s.send_to(&Frame::ping().encode(), ("255.255.255.255", PORT))?;
        let until = Instant::now() + wait;
        let mut buf = [0u8; 1300];
        while let Some(left) = until
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
        {
            s.set_read_timeout(Some(left))?;
            match s.recv_from(&mut buf) {
                Ok((n, src)) => {
                    let members = found.entry(src.ip()).or_default();
                    for m in buf[..n]
                        .chunks(frame::FRAME_LEN)
                        .filter_map(Frame::decode)
                        .filter_map(|f| BusMember::from_ping(&f))
                    {
                        if !members.contains(&m) {
                            members.push(m);
                        }
                    }
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    })();

    let mut stations: Vec<FoundStation> = found
        .into_iter()
        .filter(|(_, m)| !m.is_empty())
        .map(|(ip, members)| FoundStation {
            host: ip.to_string(),
            transport: NetTransport::Udp,
            members,
        })
        .collect();
    if let Ok(Some((ip, host, members))) = by_name.join() {
        stations.retain(|s| s.host != ip.to_string());
        stations.insert(
            0,
            FoundStation {
                host,
                transport: NetTransport::Tcp,
                members,
            },
        );
    }
    if stations.is_empty()
        && let Err(e) = broadcast
    {
        return Err(e.into());
    }
    Ok(stations)
}

#[cfg(test)]
mod tests;
