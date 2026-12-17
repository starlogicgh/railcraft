//! The locos the controller can drive, taken from the train collection.

use railcraft_protocols::{LocoAddress, LocoProtocol};
use railcraft_roster::{Collection, DecoderPurpose, ItemFilter};
use schemars::JsonSchema;
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LocoFunction {
    /// F-number.
    pub number: u8,
    /// For people, e.g. "Horn".
    pub label: String,
    /// What it does: headlights, horn, telex_front…
    pub role: String,
}

/// A loco or powered unit that can be driven.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Loco {
    /// Item id in the collection; null for a loco driven by address only.
    pub id: Option<String>,
    pub name: String,
    /// The address it is driven on.
    pub address: LocoAddress,
    /// Other addresses its decoder answers to (e.g. DCC as well as Motorola).
    pub other_addresses: Vec<LocoAddress>,
    pub functions: Vec<LocoFunction>,
    /// Scale top speed, km/h, when known.
    pub max_speed_kmh: Option<f64>,
    /// Length over buffers, mm, when known.
    pub length_mm: Option<f64>,
}

/// A set from the collection (a train of vehicles) that can be put on the
/// layout and driven by its loco.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TrainSet {
    pub id: String,
    pub name: String,
    /// Collection id of the loco that drives it.
    pub loco: String,
    pub length_mm: f64,
    pub max_speed_kmh: Option<f64>,
}

/// Length assumed for a loco whose length isn't in the collection, mm.
pub const DEFAULT_LOCO_LENGTH: f64 = 200.0;

impl Loco {
    /// A loco known only by its address.
    pub fn by_address(address: LocoAddress) -> Self {
        Self {
            id: None,
            name: address.to_string(),
            address,
            other_addresses: Vec::new(),
            functions: Vec::new(),
            max_speed_kmh: None,
            length_mm: None,
        }
    }

    /// The function with this role ("horn", "headlights"…) or label.
    pub fn function(&self, role_or_label: &str) -> Option<u8> {
        let want = role_or_label.trim().to_lowercase().replace(' ', "_");
        self.functions
            .iter()
            .find(|f| f.role == want)
            .or_else(|| {
                self.functions
                    .iter()
                    .find(|f| f.label.to_lowercase().replace(' ', "_") == want)
            })
            .map(|f| f.number)
    }
}

/// Model scale (H0).
pub const SCALE: f64 = 87.0;
/// Top speed assumed for a loco whose top speed isn't in the collection, km/h.
pub const DEFAULT_MAX_KMH: f64 = 120.0;

/// How fast a model runs at a speed (0..=1000), in mm/s: the speed is a
/// share of the loco's scale top speed.
pub fn model_speed(speed: u16, max_kmh: Option<f64>) -> f64 {
    let kmh = max_kmh.unwrap_or(DEFAULT_MAX_KMH) * speed as f64 / railcraft_protocols::MAX_SPEED as f64;
    kmh / 3.6 * 1000.0 / SCALE
}

/// Every powered item in the collection that has a drive decoder with an
/// address. Motorola is preferred over DCC (a Märklin Gleisbox or Central
/// Station drives both).
pub fn locos_from_collection(path: &Path) -> Result<Vec<Loco>, String> {
    let c = Collection::open(path).map_err(|e| e.to_string())?;
    let items = c
        .list_items(&ItemFilter {
            rolling_stock: true,
            ..ItemFilter::default()
        })
        .map_err(|e| e.to_string())?;
    let mut locos = Vec::new();
    for summary in items {
        if !summary.kind.is_powered() {
            continue;
        }
        let item = c.item(&summary.id).map_err(|e| e.to_string())?;
        let drive = item.decoders.iter().find(|d| {
            d.fields.purpose.is_none_or(|p| p == DecoderPurpose::Drive)
                && (d.fields.mm_address.is_some() || d.fields.dcc_address.is_some())
        });
        let Some(d) = drive else { continue };
        let mut addresses = Vec::new();
        if let Some(a) = d.fields.mm_address {
            addresses.push(LocoAddress {
                protocol: LocoProtocol::Mm,
                address: a as u32,
            });
        }
        if let Some(a) = d.fields.dcc_address {
            addresses.push(LocoAddress {
                protocol: LocoProtocol::Dcc,
                address: a as u32,
            });
        }
        let address = addresses.remove(0);
        locos.push(Loco {
            id: Some(item.id.clone()),
            name: item.name.clone(),
            address,
            other_addresses: addresses,
            functions: d
                .functions
                .iter()
                .filter_map(|f| {
                    Some(LocoFunction {
                        number: u8::try_from(f.number).ok()?,
                        label: f.label.clone(),
                        role: f.role.as_str().to_owned(),
                    })
                })
                .collect(),
            max_speed_kmh: item.driving.as_ref().and_then(|d| d.max_speed_kmh),
            length_mm: summary.length_mm,
        });
    }
    locos.sort_by_key(|l| l.name.to_lowercase());
    Ok(locos)
}

/// The sets in the collection with a loco that can be driven (the first
/// powered vehicle with an address). Sets without one are left out.
pub fn sets_from_collection(path: &Path, locos: &[Loco]) -> Result<Vec<TrainSet>, String> {
    let c = Collection::open(path).map_err(|e| e.to_string())?;
    let mut sets = Vec::new();
    for summary in c.list_sets().map_err(|e| e.to_string())? {
        let set = c.set(&summary.id).map_err(|e| e.to_string())?;
        let Some(loco) = set
            .members
            .iter()
            .find_map(|m| locos.iter().find(|l| l.id.as_deref() == Some(m.item.as_str())))
        else {
            continue;
        };
        let unknown = set.unknown_lengths as f64 * DEFAULT_LOCO_LENGTH;
        sets.push(TrainSet {
            id: set.id.clone(),
            name: set.name.clone(),
            loco: loco.id.clone().unwrap_or_default(),
            length_mm: set.length_mm + unknown,
            max_speed_kmh: set.max_speed_kmh.or(loco.max_speed_kmh),
        });
    }
    sets.sort_by_key(|s| s.name.to_lowercase());
    Ok(sets)
}

/// Read "MM 21", "mm:21", "DCC 212" or "dcc212" as an address.
pub fn parse_address(s: &str) -> Option<LocoAddress> {
    let s = s.trim().to_lowercase();
    let (protocol, rest) = if let Some(r) = s.strip_prefix("dcc") {
        (LocoProtocol::Dcc, r)
    } else if let Some(r) = s.strip_prefix("mfx") {
        (LocoProtocol::Mfx, r)
    } else {
        (LocoProtocol::Mm, s.strip_prefix("mm")?)
    };
    let address = rest.trim_start_matches([' ', ':', '#']).trim().parse().ok()?;
    Some(LocoAddress { protocol, address })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_read_from_text() {
        let mm21 = LocoAddress {
            protocol: LocoProtocol::Mm,
            address: 21,
        };
        assert_eq!(parse_address("MM 21"), Some(mm21));
        assert_eq!(parse_address("mm:21"), Some(mm21));
        assert_eq!(parse_address("dcc212").unwrap().protocol, LocoProtocol::Dcc);
        assert_eq!(parse_address("V 200"), None);
    }

    #[test]
    fn functions_are_found_by_role_or_label() {
        let mut l = Loco::by_address(parse_address("mm 21").unwrap());
        l.functions = vec![
            LocoFunction {
                number: 0,
                label: "Lights".into(),
                role: "headlights".into(),
            },
            LocoFunction {
                number: 3,
                label: "Horn high".into(),
                role: "horn".into(),
            },
        ];
        assert_eq!(l.function("horn"), Some(3));
        assert_eq!(l.function("Horn high"), Some(3));
        assert_eq!(l.function("headlights"), Some(0));
        assert_eq!(l.function("smoke"), None);
    }
}
