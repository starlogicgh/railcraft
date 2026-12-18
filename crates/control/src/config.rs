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
    /// Logical name, e.g. "SS1-3".
    pub name: Option<String>,
    /// The area it belongs to: (name, code).
    pub area: Option<(String, String)>,
}

impl SwitchConfig {
    /// How the log and messages call it: its name, else "#<piece id>".
    pub fn display(&self) -> String {
        self.name.clone().unwrap_or_else(|| format!("#{}", self.piece))
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ControlConfig {
    pub switches: BTreeMap<u64, SwitchConfig>,
    pub blocks: crate::blocks::BlockGraph,
    /// The block each feedback contact (module, contact) reports.
    pub feedback: BTreeMap<(u16, u16), u64>,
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
                            name: p.label.clone(),
                            area: p
                                .area
                                .and_then(|a| layout.area(a))
                                .map(|a| (a.name.clone(), a.code.clone())),
                        },
                    )
                })
            })
            .collect();
        let feedback = layout
            .blocks
            .iter()
            .filter_map(|b| b.feedback.map(|f| ((f.module, f.contact), b.id.0)))
            .collect();
        Self {
            switches,
            blocks: crate::blocks::BlockGraph::new(layout),
            feedback,
        }
    }
}
