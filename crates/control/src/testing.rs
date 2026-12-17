//! A test layout: a loop of Märklin C track with a two-track station,
//! like the one drawn in the designer.

use railcraft_catalog::{TrackSystem, builtin_systems};
use railcraft_core::snap::attach_piece;
use railcraft_core::switches::{AccessoryProtocol, DEFAULT_SWITCH_TIME_MS, SwitchControl};
use railcraft_core::{Color, Layout, PieceId, Pose};

/// Station track length: 2 × 171.7 + 3 × 188.3 mm.
pub const STATION_LENGTH: f64 = 908.3;

pub struct StationLoop {
    pub layout: Layout,
    /// The west turnout (right, address 1) and east turnout (left, address 2).
    pub west: u64,
    pub east: u64,
    pub track1: u64,
    pub track2: u64,
    pub loop_block: u64,
}

impl StationLoop {
    pub fn new() -> Self {
        let systems = builtin_systems();
        let c: &TrackSystem = systems.iter().find(|s| s.id == "marklin-c").unwrap();
        let mut l = Layout::new("Station loop");
        let geo = |a: &str| c.piece(a).unwrap().geometry.clone();
        let add = |l: &mut Layout, a: &str, by: usize, at: (PieceId, usize)| {
            attach_piece(l, format!("marklin-c/{a}"), geo(a), by, at).unwrap()
        };
        let west = l.add_piece("marklin-c/24612", geo("24612"), Pose::IDENTITY);
        let mut main = vec![add(&mut l, "24172", 0, (west, 1))];
        for a in ["24188", "24188", "24188", "24172"] {
            let last = *main.last().unwrap();
            main.push(add(&mut l, a, 0, (last, 1)));
        }
        let east = add(&mut l, "24611", 1, (*main.last().unwrap(), 1));
        let mut passing = vec![add(&mut l, "24224", 0, (west, 2))];
        for a in ["24188", "24188", "24188", "24224"] {
            let last = *passing.last().unwrap();
            passing.push(add(&mut l, a, 0, (last, 1)));
        }
        let mut ring = vec![add(&mut l, "24230", 0, (east, 0))];
        let more = ["24230"; 5]
            .into_iter()
            .chain(["24077"])
            .chain(["24188"; 6])
            .chain(["24077"])
            .chain(["24230"; 6]);
        for a in more {
            let last = *ring.last().unwrap();
            ring.push(add(&mut l, a, 0, (last, 1)));
        }
        let block = |l: &mut Layout, name: &str, pieces: &[PieceId]| {
            let b = l.add_block(name, Color([200, 80, 80]));
            for &p in pieces {
                l.piece_mut(p).unwrap().block = Some(b);
            }
            b.0
        };
        let track1 = block(&mut l, "Station track 1", &main);
        let track2 = block(&mut l, "Station track 2", &passing);
        let loop_block = block(&mut l, "Loop", &ring);
        for (t, a) in [(west, 1), (east, 2)] {
            l.piece_mut(t).unwrap().switch = Some(SwitchControl {
                protocol: AccessoryProtocol::Mm,
                addresses: vec![a],
                inverted: false,
                switch_time_ms: DEFAULT_SWITCH_TIME_MS,
            });
        }
        Self {
            layout: l,
            west: west.0,
            east: east.0,
            track1,
            track2,
            loop_block,
        }
    }
}
