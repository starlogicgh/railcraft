//! What the controller needs to know about the layout, taken from the
//! design: which pieces switch, their positions and decoder settings.

use railcraft_core::Layout;
use railcraft_core::switches::{self, SwitchControl, SwitchPosition};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct SwitchConfig {
    pub piece: u64,
    /// The catalog article, e.g. "marklin-c/24611".
    pub article: String,
    pub positions: Vec<SwitchPosition>,
    /// Not set up yet when `None`: the switch can't be set.
    pub control: Option<SwitchControl>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ControlConfig {
    pub switches: BTreeMap<u64, SwitchConfig>,
}

impl ControlConfig {
    pub fn from_layout(layout: &Layout) -> Self {
        let switches = layout
            .pieces
            .iter()
            .filter_map(|p| {
                let positions = switches::positions(&p.geometry);
                (!positions.is_empty()).then(|| {
                    (
                        p.id.0,
                        SwitchConfig {
                            piece: p.id.0,
                            article: p.article.clone(),
                            positions,
                            control: p.switch.clone(),
                        },
                    )
                })
            })
            .collect();
        Self { switches }
    }
}
