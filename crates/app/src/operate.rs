//! Operate mode: the control panel for driving the layout. Every control
//! calls the shared [`railcraft_control::Operation`], the same one the MCP
//! server's operating tools use.

use crate::{RailCraftApp, theme};
use eframe::egui::{self, Color32, RichText, vec2};
use railcraft_control::{
    Direction, LocoView, LogKind, OperationView, Power, Refusal, Request, StationChoice,
};
use railcraft_document::Document;

fn weak(text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme::text_weak())
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).strong().size(13.0));
    ui.add_space(4.0);
}

/// A wide button in a solid colour, with white text.
fn solid(ui: &mut egui::Ui, text: &str, fill: Color32, height: f32) -> egui::Response {
    ui.add_sized(
        vec2(ui.available_width(), height),
        egui::Button::new(RichText::new(text).strong().size(14.0).color(Color32::WHITE)).fill(fill),
    )
}

impl RailCraftApp {
    /// Show what an operating request did: nothing on success, the
    /// refusal in the status bar.
    fn op_report(&mut self, result: Result<String, Refusal>) {
        match result {
            Ok(_) => self.message = None,
            Err(e) => self.message = Some(e.to_string()),
        }
    }

    pub(crate) fn emergency_stop(&mut self) {
        if self.op.is_running() {
            let r = self.op.request(Request::EmergencyStop);
            self.op_report(r);
        }
    }

    pub(crate) fn operate_panel(&mut self, ui: &mut egui::Ui, doc: &Document) {
        let view = self.op.view(0);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::NONE.inner_margin(10).show(ui, |ui| {
                    self.station_section(ui, doc, &view);
                    if view.operating {
                        self.power_section(ui, &view);
                        self.running_section(ui, &view);
                        self.drive_section(ui, &view);
                        self.switches_section(ui, &view);
                        log_section(ui, &view);
                    }
                });
            });
    }

    fn station_section(&mut self, ui: &mut egui::Ui, doc: &Document, view: &OperationView) {
        section(ui, "Command station");
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!view.operating, |ui| {
                egui::ComboBox::from_id_salt("station")
                    .selected_text(self.station.label())
                    .width(140.0)
                    .show_ui(ui, |ui| {
                        for s in StationChoice::ALL {
                            ui.selectable_value(&mut self.station, s, s.label());
                        }
                        ui.add_enabled(false, egui::Button::new("Märklin CAN (coming)"));
                    });
            });
            if view.operating {
                if ui.button("Disconnect").clicked() {
                    self.op.stop();
                }
            } else if ui.button("Connect").clicked() {
                self.op.start(doc.layout(), doc.path(), self.station);
                self.message = None;
            }
        });
        let status = match (&view.connected_to, view.operating) {
            (Some(name), _) => RichText::new(format!("Connected to {name}")).color(theme::ok()),
            (None, true) => RichText::new("Connecting…").color(theme::warn()),
            (None, false) => weak("Not operating. Connect to drive trains."),
        };
        ui.label(status);
        if doc.path().is_none() && view.operating {
            ui.label(weak("Save the layout to remember turnout positions."));
        }
    }

    fn power_section(&mut self, ui: &mut egui::Ui, view: &OperationView) {
        section(ui, "Track power");
        let on = view.power == Power::On;
        let (text, fill) = match view.power {
            Power::On => ("Power is ON · click to switch off", theme::ok()),
            Power::Off => ("Power is OFF · click to switch on", theme::text_weak()),
            Power::Unknown => ("Power unknown · click to switch on", theme::text_weak()),
        };
        if solid(ui, text, fill, 30.0).clicked() {
            let r = self.op.request(Request::Power(!on));
            self.op_report(r);
        }
        ui.add_space(6.0);
        if solid(ui, "STOP  (Space)", theme::error(), 44.0)
            .on_hover_text("Emergency stop: the track is switched off at once")
            .clicked()
        {
            self.emergency_stop();
        }
    }

    /// Trains that are moving: click one to take it into the cab.
    fn running_section(&mut self, ui: &mut egui::Ui, view: &OperationView) {
        section(ui, "Running");
        let running: Vec<&LocoView> = view.locos.iter().filter(|l| l.speed_percent > 0.0).collect();
        if running.is_empty() {
            ui.label(weak("No trains running."));
            return;
        }
        egui::Grid::new("running")
            .num_columns(4)
            .spacing([8.0, 4.0])
            .show(ui, |ui| {
                for loco in running {
                    let key = loco_key(loco);
                    let selected = self.cab.as_deref() == Some(key.as_str());
                    if ui
                        .selectable_label(selected, RichText::new(&loco.name).strong())
                        .on_hover_text("Drive it in the cab")
                        .clicked()
                    {
                        self.cab = Some(key.clone());
                    }
                    let arrow = match loco.direction {
                        Direction::Forward => "▶",
                        Direction::Reverse => "◀",
                    };
                    ui.label(format!("{arrow} {:.0} %", loco.speed_percent));
                    ui.label(weak("not placed"))
                        .on_hover_text("Which block it is in, once trains can be placed on the layout");
                    if ui.small_button("Stop").clicked() {
                        let r = self.op.drive(&key, 0.0, None);
                        self.op_report(r);
                    }
                    ui.end_row();
                }
            });
    }

    /// Find a loco by name or address, then drive it in the cab.
    fn drive_section(&mut self, ui: &mut egui::Ui, view: &OperationView) {
        section(ui, "Drive");
        if let Some(e) = &view.collection_error {
            ui.label(RichText::new(format!("Train collection: {e}")).color(theme::warn()));
        } else if view.collection.is_none() {
            ui.label(weak("No train collection: open one in RailCraft Trains."));
        }
        let edit = ui.add(
            egui::TextEdit::singleline(&mut self.loco_filter)
                .hint_text("Find a loco: name or address (MM 21)")
                .desired_width(f32::INFINITY),
        );
        let filter = self.loco_filter.trim().to_lowercase();
        if !filter.is_empty() {
            let matches: Vec<&LocoView> = view
                .locos
                .iter()
                .filter(|l| {
                    l.name.to_lowercase().contains(&filter)
                        || std::iter::once(&l.address).chain(&l.other_addresses).any(|a| {
                            a.to_string()
                                .to_lowercase()
                                .replace(' ', "")
                                .contains(&filter.replace(' ', ""))
                        })
                })
                .take(8)
                .collect();
            let mut picked = None;
            for loco in &matches {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(false, RichText::new(&loco.name).strong())
                        .clicked()
                    {
                        picked = Some(loco_key(loco));
                    }
                    ui.label(weak(loco.address.to_string()));
                });
            }
            // An address that isn't in the collection can be driven too.
            let address = railcraft_control::parse_address(&self.loco_filter);
            if let Some(a) = address
                && !matches
                    .iter()
                    .any(|l| l.address == a || l.other_addresses.contains(&a))
                && ui
                    .selectable_label(false, format!("Drive {a} (not in the collection)"))
                    .clicked()
            {
                picked = Some(a.to_string());
            }
            if matches.is_empty() && address.is_none() {
                ui.label(weak("No loco found."));
            }
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if enter && picked.is_none() {
                picked = matches
                    .first()
                    .map(|l| loco_key(l))
                    .or(address.map(|a| a.to_string()));
            }
            if picked.is_some() {
                self.cab = picked;
                self.loco_filter.clear();
            }
        }
        ui.add_space(6.0);
        let Some(key) = self.cab.clone() else {
            ui.label(weak("Pick a loco to drive it here."));
            return;
        };
        match self.op.loco_view(&key) {
            Ok(loco) => self.cab_ui(ui, &loco, &key),
            Err(e) => {
                ui.label(RichText::new(e.to_string()).color(theme::warn()));
                self.cab = None;
            }
        }
    }

    /// The throttle for the loco in the cab.
    fn cab_ui(&mut self, ui: &mut egui::Ui, loco: &LocoView, key: &str) {
        egui::Frame::group(ui.style()).inner_margin(8).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(&loco.name).strong().size(14.0));
                ui.label(weak(loco.address.to_string()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("✕")
                        .on_hover_text("Close the cab (the loco keeps running)")
                        .clicked()
                    {
                        self.cab = None;
                    }
                });
            });
            ui.horizontal(|ui| {
                let arrow = match loco.direction {
                    Direction::Forward => "▶",
                    Direction::Reverse => "◀",
                };
                if ui
                    .button(RichText::new(arrow).size(14.0))
                    .on_hover_text("Change direction (the loco stops first)")
                    .clicked()
                {
                    let r = self.op.drive(key, 0.0, Some(loco.direction.reversed()));
                    self.op_report(r);
                }
                let mut speed = loco.speed_percent;
                let slider = ui.add(
                    egui::Slider::new(&mut speed, 0.0..=100.0)
                        .suffix(" %")
                        .fixed_decimals(0)
                        .step_by(1.0),
                );
                if slider.changed() {
                    let r = self.op.drive(key, speed, None);
                    self.op_report(r);
                }
                if ui.button("Stop").clicked() {
                    let r = self.op.drive(key, 0.0, None);
                    self.op_report(r);
                }
            });
            // Functions described in the collection, else F0–F8.
            let described: Vec<(u8, String, bool)> = if loco.functions.is_empty() {
                (0..=8).map(|n| (n, format!("F{n}"), false)).collect()
            } else {
                loco.functions
                    .iter()
                    .map(|f| {
                        let name = if !f.label.is_empty() {
                            f.label.clone()
                        } else if f.role != "other" {
                            f.role.replace('_', " ")
                        } else {
                            format!("F{}", f.number)
                        };
                        (f.number, name, f.on)
                    })
                    .collect()
            };
            ui.horizontal_wrapped(|ui| {
                for (number, name, on) in described {
                    if ui
                        .selectable_label(on, name)
                        .on_hover_text(format!("F{number}"))
                        .clicked()
                    {
                        let r = self.op.set_function(key, &number.to_string(), !on);
                        self.op_report(r);
                    }
                }
            });
        });
    }

    fn switches_section(&mut self, ui: &mut egui::Ui, view: &OperationView) {
        section(ui, "Turnouts");
        if view.switches.is_empty() {
            ui.label(weak("The layout has no turnouts or slips."));
        }
        egui::Grid::new("switches")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                for s in &view.switches {
                    let article = s.article.rsplit('/').next().unwrap_or(&s.article);
                    ui.label(format!("#{} · {article}", s.piece)).on_hover_text(
                        match (&s.position, &s.moving_to) {
                            (_, Some(m)) => format!("Switching to {m}"),
                            (Some(p), None) => format!("Set to {p}"),
                            (None, None) => "Position unknown: set it once".into(),
                        },
                    );
                    ui.horizontal(|ui| {
                        if !s.has_decoder {
                            ui.label(weak("no decoder address"));
                            return;
                        }
                        for (i, name) in s.positions.iter().enumerate() {
                            let current = s.position_index == Some(i);
                            let moving = s.moving_to_index == Some(i);
                            let text = if moving {
                                RichText::new(name).color(theme::warn())
                            } else {
                                RichText::new(name)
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
                            ui.label(weak(format!("locked: {by}")));
                        }
                    });
                    ui.end_row();
                }
            });
        ui.label(weak("Or click a turnout on the plan."));
    }
}

fn log_section(ui: &mut egui::Ui, view: &OperationView) {
    section(ui, "Log");
    for e in view.log.iter().rev().take(12) {
        let color = match e.kind {
            LogKind::Info => theme::text_weak(),
            LogKind::Refused | LogKind::Warning => theme::warn(),
            LogKind::Alarm => theme::error(),
        };
        let secs = e.at_ms / 1000;
        ui.label(
            RichText::new(format!("{:02}:{:02}  {}", secs / 60, secs % 60, e.text))
                .color(color)
                .size(11.5),
        );
    }
}

/// How the cab refers to a loco: its collection id, else its address.
fn loco_key(loco: &LocoView) -> String {
    loco.id.clone().unwrap_or_else(|| loco.address.to_string())
}
