//! Operate mode, along the bottom: the turnouts, one card per area
//! (station, shadow station…), side by side like a control desk.

use crate::operate::weak;
use crate::{RailCraftApp, theme};
use eframe::egui::{self, RichText};
use railcraft_control::{Request, SwitchState};
use std::collections::BTreeMap;

impl RailCraftApp {
    pub(crate) fn turnouts_panel(&mut self, ui: &mut egui::Ui) {
        let snapshot = self.op.snapshot().unwrap_or_default();
        egui::Frame::NONE.inner_margin(8).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Turnouts").strong().size(13.0));
                ui.label(weak(
                    "Click a position to set it, or a turnout on the plan. Name and group them in the designer (Areas).",
                ));
            });
            if snapshot.switches.is_empty() {
                ui.label(weak("The layout has no turnouts or slips."));
                return;
            }
            // By area; turnouts outside an area last.
            let mut groups: BTreeMap<(bool, String), Vec<&SwitchState>> = BTreeMap::new();
            for s in &snapshot.switches {
                let key = match &s.area {
                    Some(a) => (false, a.clone()),
                    None => (true, "Not in an area".to_owned()),
                };
                groups.entry(key).or_default().push(s);
            }
            egui::ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    for ((_, area), mut list) in groups {
                        list.sort_by_key(|s| {
                            let n = s.name.clone().unwrap_or_else(|| format!("#{}", s.piece));
                            (s.name.is_none(), n.len(), n)
                        });
                        egui::Frame::group(ui.style()).inner_margin(6).show(ui, |ui| {
                            ui.set_min_width(190.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(format!("{area} · {}", list.len())).strong());
                                egui::ScrollArea::vertical()
                                    .id_salt(("turnout_area", area.as_str()))
                                    .auto_shrink([true, true])
                                    .show(ui, |ui| {
                                        for s in list {
                                            self.turnout_row(ui, s);
                                        }
                                    });
                            });
                        });
                    }
                });
            });
        });
    }

    fn turnout_row(&mut self, ui: &mut egui::Ui, s: &SwitchState) {
        ui.horizontal(|ui| {
            let name = s.name.clone().unwrap_or_else(|| format!("#{}", s.piece));
            let article = s.article.rsplit('/').next().unwrap_or(&s.article);
            ui.add_sized(
                [64.0, 18.0],
                egui::Label::new(RichText::new(&name).strong()).truncate(),
            )
            .on_hover_text(format!(
                "#{} · {article}\n{}",
                s.piece,
                match (&s.position, &s.moving_to) {
                    (_, Some(m)) => format!("Switching to {m}"),
                    (Some(p), None) => format!("Set to {p}"),
                    (None, None) => "Position unknown: set it once".into(),
                }
            ));
            if !s.has_decoder {
                ui.label(weak("no decoder address"));
                return;
            }
            for (i, pos) in s.positions.iter().enumerate() {
                let current = s.position_index == Some(i);
                let moving = s.moving_to_index == Some(i);
                let text = if moving {
                    RichText::new(pos).color(theme::warn())
                } else {
                    RichText::new(pos)
                };
                if ui.selectable_label(current, text).clicked() {
                    let r = self.op.request(Request::SetSwitch {
                        piece: s.piece,
                        position: i,
                    });
                    self.op_report(r);
                }
            }
            if let Some(by) = &s.locked_by {
                ui.label(RichText::new("🔒").color(theme::accent()))
                    .on_hover_text(format!("Held by {by}"));
            }
        });
    }
}
