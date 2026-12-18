//! Märklin CAN frames as the CS2 network protocol carries them: 13 bytes,
//! a 4-byte id (priority, command, response bit, hash), the data length
//! and 8 data bytes (Märklin, "CS2 CAN-Protokoll 2.0").

use crate::{AccessoryProtocol, Direction, LocoAddress, LocoProtocol, Port};

pub const FRAME_LEN: usize = 13;

/// Command numbers.
pub mod cmd {
    /// System: stop, go, halt, overload (sub-command in data byte 4).
    pub const SYSTEM: u8 = 0x00;
    pub const LOCO_SPEED: u8 = 0x04;
    pub const LOCO_DIRECTION: u8 = 0x05;
    pub const LOCO_FUNCTION: u8 = 0x06;
    pub const ACCESSORY: u8 = 0x0B;
    pub const S88_EVENT: u8 = 0x11;
    pub const PING: u8 = 0x18;
}

/// System sub-commands.
pub mod sys {
    /// Track power off.
    pub const STOP: u8 = 0x00;
    /// Track power on.
    pub const GO: u8 = 0x01;
    /// The booster or Gleisbox switched off because of a short circuit.
    pub const OVERLOAD: u8 = 0x0A;
}

/// RailCraft's own id on the bus, made into the frame hash.
pub const PC_UID: u32 = 0x5243_4D31;

/// The hash of a UID: the two halves XOR-ed, with bits 7–9 set to 0b110
/// so the frame can't be taken for a CS1 frame.
pub fn hash(uid: u32) -> u16 {
    let h = ((uid >> 16) ^ (uid & 0xFFFF)) as u16;
    ((h << 3) & 0xFF00) | 0x0300 | (h & 0x007F)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub command: u8,
    pub response: bool,
    pub hash: u16,
    pub len: u8,
    pub data: [u8; 8],
}

impl Frame {
    pub fn new(command: u8, data: &[u8]) -> Self {
        let mut d = [0; 8];
        d[..data.len()].copy_from_slice(data);
        Self {
            command,
            response: false,
            hash: hash(PC_UID),
            len: data.len() as u8,
            data: d,
        }
    }

    /// The same frame as an answer (response bit set).
    pub fn answer(mut self, uid: u32) -> Self {
        self.response = true;
        self.hash = hash(uid);
        self
    }

    pub fn encode(&self) -> [u8; FRAME_LEN] {
        let id = (u32::from(self.command) << 17) | (u32::from(self.response) << 16) | u32::from(self.hash);
        let mut b = [0; FRAME_LEN];
        b[..4].copy_from_slice(&id.to_be_bytes());
        b[4] = self.len;
        b[5..].copy_from_slice(&self.data);
        b
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        if b.len() < FRAME_LEN || b[4] > 8 {
            return None;
        }
        let id = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        let mut data = [0; 8];
        data.copy_from_slice(&b[5..FRAME_LEN]);
        Some(Self {
            command: ((id >> 17) & 0xFF) as u8,
            response: id & 0x1_0000 != 0,
            hash: (id & 0xFFFF) as u16,
            len: b[4],
            data,
        })
    }

    /// The first four data bytes as a UID.
    pub fn uid(&self) -> u32 {
        u32::from_be_bytes([self.data[0], self.data[1], self.data[2], self.data[3]])
    }

    pub fn word(&self, at: usize) -> u16 {
        u16::from_be_bytes([self.data[at], self.data[at + 1]])
    }

    // --- Building frames ---

    pub fn system(uid: u32, sub: u8) -> Self {
        let u = uid.to_be_bytes();
        Self::new(cmd::SYSTEM, &[u[0], u[1], u[2], u[3], sub])
    }

    pub fn ping() -> Self {
        Self::new(cmd::PING, &[])
    }

    pub fn ping_answer(uid: u32, version: (u8, u8), device: u16) -> Self {
        let u = uid.to_be_bytes();
        let d = device.to_be_bytes();
        Self::new(
            cmd::PING,
            &[u[0], u[1], u[2], u[3], version.0, version.1, d[0], d[1]],
        )
        .answer(uid)
    }

    pub fn loco_speed(uid: u32, speed: u16) -> Self {
        let u = uid.to_be_bytes();
        let s = speed.to_be_bytes();
        Self::new(cmd::LOCO_SPEED, &[u[0], u[1], u[2], u[3], s[0], s[1]])
    }

    pub fn loco_direction(uid: u32, direction: Direction) -> Self {
        let u = uid.to_be_bytes();
        let d = match direction {
            Direction::Forward => 1,
            Direction::Reverse => 2,
        };
        Self::new(cmd::LOCO_DIRECTION, &[u[0], u[1], u[2], u[3], d])
    }

    pub fn loco_function(uid: u32, function: u8, on: bool) -> Self {
        let u = uid.to_be_bytes();
        Self::new(
            cmd::LOCO_FUNCTION,
            &[u[0], u[1], u[2], u[3], function, u8::from(on)],
        )
    }

    /// Fire (`on`) or release one output of an accessory decoder.
    pub fn accessory(uid: u32, port: Port, on: bool) -> Self {
        let u = uid.to_be_bytes();
        // 0 is red/round/diverging, 1 green/straight.
        let position = match port {
            Port::Red => 0,
            Port::Green => 1,
        };
        Self::new(cmd::ACCESSORY, &[u[0], u[1], u[2], u[3], position, u8::from(on)])
    }

    /// A feedback contact changed (as an s88 module reports it).
    pub fn s88_event(device: u16, contact: u16, occupied: bool) -> Self {
        let d = device.to_be_bytes();
        let c = contact.to_be_bytes();
        Self::new(
            cmd::S88_EVENT,
            &[
                d[0],
                d[1],
                c[0],
                c[1],
                u8::from(!occupied),
                u8::from(occupied),
                0,
                0,
            ],
        )
        .answer(0)
    }
}

/// The UID the Märklin bus knows a loco by.
pub fn loco_uid(loco: LocoAddress) -> Option<u32> {
    let base = match loco.protocol {
        LocoProtocol::Mm => 0x0000,
        LocoProtocol::Mfx => 0x4000,
        LocoProtocol::Dcc => 0xC000,
    };
    (loco.address >= 1 && loco.address <= loco.protocol.max_address()).then(|| base + loco.address)
}

/// The loco a UID stands for, if it is one.
pub fn loco_from_uid(uid: u32) -> Option<LocoAddress> {
    let (protocol, address) = match uid {
        0x0001..=0x03FF => (LocoProtocol::Mm, uid),
        0x4001..=0x7FFF => (LocoProtocol::Mfx, uid - 0x4000),
        0xC001..=0xFFFF => (LocoProtocol::Dcc, uid - 0xC000),
        _ => return None,
    };
    Some(LocoAddress { protocol, address })
}

/// The UID of an accessory decoder address (counted from 1).
pub fn accessory_uid(protocol: AccessoryProtocol, address: u16) -> Option<u32> {
    let (base, max) = match protocol {
        AccessoryProtocol::Mm => (0x3000, 320),
        AccessoryProtocol::Dcc => (0x3800, 2048),
    };
    (address >= 1 && address <= max).then(|| base + u32::from(address) - 1)
}

/// What kind of device answers a ping with this device id.
pub fn device_name(device: u16) -> String {
    match device {
        0x0000 => "Track format processor (Central Station or booster)".into(),
        0x0010 => "Gleisbox".into(),
        0x0020 => "Connect 6021".into(),
        0x0030..=0x0034 => "Mobile Station 2".into(),
        0x0040 => "Link S88".into(),
        0xFFE0 => "Wireless device".into(),
        0xFFFF => "Central Station (or PC software)".into(),
        other => format!("Device 0x{other:04X}"),
    }
}

/// s88 contacts are numbered on from module to module, 16 per module.
pub const CONTACTS_PER_MODULE: u16 = 16;

/// (module, contact) of a contact number counted from 1.
pub fn module_contact(number: u16) -> (u16, u16) {
    let n = number.max(1) - 1;
    (n / CONTACTS_PER_MODULE + 1, n % CONTACTS_PER_MODULE + 1)
}

/// The contact number of (module, contact).
pub fn contact_number(module: u16, contact: u16) -> u16 {
    (module.max(1) - 1) * CONTACTS_PER_MODULE + contact
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let f = Frame::loco_speed(0x4005, 500);
        let b = f.encode();
        assert_eq!(b.len(), 13);
        assert_eq!(b[1] >> 1, cmd::LOCO_SPEED);
        assert_eq!(b[4], 6);
        assert_eq!(Frame::decode(&b), Some(f));
    }

    #[test]
    fn a_system_stop_is_laid_out_as_published() {
        // Command 0x00, no response bit, our hash, DLC 5, UID 0, sub 0.
        let b = Frame::system(0, sys::STOP).encode();
        let h = hash(PC_UID).to_be_bytes();
        assert_eq!(b, [0, 0, h[0], h[1], 5, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn the_hash_has_the_cs2_marker_bits() {
        for uid in [0, PC_UID, 0x4711, 0xFFFF_FFFF] {
            assert_eq!(hash(uid) & 0x0380, 0x0300, "{uid:x}");
        }
    }

    #[test]
    fn loco_uids_by_protocol() {
        let mm = LocoAddress {
            protocol: LocoProtocol::Mm,
            address: 21,
        };
        let dcc = LocoAddress {
            protocol: LocoProtocol::Dcc,
            address: 3,
        };
        let mfx = LocoAddress {
            protocol: LocoProtocol::Mfx,
            address: 5,
        };
        assert_eq!(loco_uid(mm), Some(21));
        assert_eq!(loco_uid(dcc), Some(0xC003));
        assert_eq!(loco_uid(mfx), Some(0x4005));
        for l in [mm, dcc, mfx] {
            assert_eq!(loco_from_uid(loco_uid(l).unwrap()), Some(l));
        }
        assert_eq!(loco_from_uid(0x3000), None);
    }

    #[test]
    fn accessory_uids_count_from_zero() {
        assert_eq!(accessory_uid(AccessoryProtocol::Mm, 1), Some(0x3000));
        assert_eq!(accessory_uid(AccessoryProtocol::Dcc, 12), Some(0x380B));
        assert_eq!(accessory_uid(AccessoryProtocol::Mm, 0), None);
    }

    #[test]
    fn s88_numbering() {
        assert_eq!(module_contact(1), (1, 1));
        assert_eq!(module_contact(16), (1, 16));
        assert_eq!(module_contact(21), (2, 5));
        assert_eq!(contact_number(2, 5), 21);
    }
}
