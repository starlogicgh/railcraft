//! Operate mode: the control panel for driving the layout. Every control
//! calls the shared [`railcraft_control::Operation`], the same one the MCP
//! server's operating tools use.

use crate::{RailCraftApp, theme};
use eframe::egui::{self, Color32, RichText, vec2};
use railcraft_control::{
    LocoView, LogKind, OperationView, Power, Refusal, Request, StationChoice, TrainState,
};
use railcraft_core::glam::DVec2;
use railcraft_document::Document;

/// What is being put on the layout, where and how.
#[derive(Default)]
pub(crate) struct PlaceForm {
    /// Loco key or set id.
    pub what: Option<String>,
    pub block: Option<u64>,
    /// Which end of the block it faces (index into the block's ends).
    pub end: usize,
    pub spot: railcraft_control::Spot,
}

/// A block to be clicked on the plan, and what for.
pub(crate) enum Pick {
    /// Choose the block for the place form; it faces the end nearest the click.
    PlaceBlock { name: String },
    /// Send a train to the clicked block.
    Send { train: String, name: String },
}

pub(crate) fn weak(text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme::text_weak())
}

pub(crate) fn section(ui: &mut egui::Ui, title: &str) {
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
    pub(crate) fn op_report(&mut self, result: Result<String, Refusal>) {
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

    /// A block was clicked on the plan: place or send what is waiting for
    /// one, else take the train in it into the cab.
    pub(crate) fn block_clicked(&mut self, block: u64, at: DVec2) {
        match self.pick.take() {
            Some(Pick::PlaceBlock { .. }) => {
                let graph = self.op.block_graph();
                let toward = graph.nearest_end(block, at.x, at.y);
                self.place_form.block = Some(block);
                self.place_form.end = graph
                    .blocks
                    .get(&block)
                    .and_then(|b| b.ends.iter().position(|e| Some(*e) == toward))
                    .unwrap_or(0);
            }
            Some(Pick::Send { train, .. }) => {
                let r = self.op.send_train(&train, &block.to_string(), None);
                self.op_report(r);
            }
            None => {
                let view = self.op.view(u64::MAX);
                if let Some(t) = view.trains.iter().find(|t| t.blocks.contains(&block)) {
                    self.cab = Some(train_cab_key(t, &view));
                }
            }
        }
    }

    pub(crate) fn operate_panel(&mut self, ui: &mut egui::Ui, doc: &Document) {
        let view = self.op.view(0);
        if !view.operating {
            self.pick = None;
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::NONE.inner_margin(10).show(ui, |ui| {
                    self.station_section(ui, doc, &view);
                    if view.operating {
                        self.power_section(ui, &view);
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

    pub(crate) fn pick_banner(&mut self, ui: &mut egui::Ui) {
        let Some(pick) = &self.pick else {
            return;
        };
        let text = match pick {
            Pick::PlaceBlock { name } => {
                format!("Click a block on the plan for {name}. It faces the end you click nearest to.")
            }
            Pick::Send { name, .. } => format!("Click a block on the plan to send {name} there."),
        };
        let mut cancel = false;
        egui::Frame::new()
            .fill(theme::accent().gamma_multiply(0.25))
            .corner_radius(4)
            .inner_margin(8)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(text).strong());
                cancel = ui.button("Cancel  (Esc)").clicked();
            });
        if cancel {
            self.pick = None;
        }
    }
}

fn log_section(ui: &mut egui::Ui, view: &OperationView) {
    section(ui, "Log");
    for e in view.log.iter().rev().take(80) {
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
pub(crate) fn loco_key(loco: &LocoView) -> String {
    loco.id.clone().unwrap_or_else(|| loco.address.to_string())
}

/// The cab key for a train: its loco as the cab knows it.
pub(crate) fn train_cab_key(t: &TrainState, view: &OperationView) -> String {
    view.locos
        .iter()
        .find(|l| l.address == t.loco || l.other_addresses.contains(&t.loco))
        .map_or_else(|| t.loco.to_string(), loco_key)
}
