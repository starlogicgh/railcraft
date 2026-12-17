//! Operate mode, right side: the trains. The selected train's controls at
//! the top (speed, direction, functions, send to, take off), then every
//! train on the layout with its state, then the collection to pick from.
//! Every control calls the shared [`railcraft_control::Operation`].

use crate::operate::{Pick, loco_key, section, train_cab_key, weak};
use crate::{RailCraftApp, theme};
use eframe::egui::{self, RichText};
use railcraft_control::{BlockGraph, Direction, LocoView, OperationView, Spot, TrainState};

/// How a block end is called in the place form: "east end → Loop".
fn end_label(graph: &BlockGraph, block: u64, i: usize) -> String {
    let Some(b) = graph.blocks.get(&block) else {
        return String::new();
    };
    let n = b.end_points.len().max(1) as f64;
    let (cx, cy) = b
        .end_points
        .iter()
        .fold((0.0, 0.0), |(x, y), p| (x + p[0] / n, y + p[1] / n));
    let side = b.end_points.get(i).map_or("", |p| {
        let (dx, dy) = (p[0] - cx, p[1] - cy);
        if dx.abs() >= dy.abs() {
            if dx >= 0.0 { "east" } else { "west" }
        } else if dy >= 0.0 {
            "north"
        } else {
            "south"
        }
    });
    let mut next: Vec<String> = b
        .ends
        .get(i)
        .map(|e| graph.links_from(*e).map(|l| graph.name(l.to)).collect())
        .unwrap_or_default();
    next.sort();
    next.dedup();
    let to = if next.is_empty() {
        "end of track".to_owned()
    } else {
        next.join(" / ")
    };
    format!("{side} end → {to}")
}

fn arrow(d: Direction) -> &'static str {
    match d {
        Direction::Forward => "▶",
        Direction::Reverse => "◀",
    }
}

/// The train's state in a word or two, and its colour.
fn status(t: &TrainState) -> (String, egui::Color32) {
    if t.waiting.is_some() {
        ("waits".into(), theme::warn())
    } else if t.speed > 0 {
        (
            format!("{} {:.0} %", arrow(t.direction), t.speed as f64 / 10.0),
            theme::ok(),
        )
    } else {
        ("stands".into(), theme::text_weak())
    }
}

impl RailCraftApp {
    pub(crate) fn trains_panel(&mut self, ui: &mut egui::Ui) {
        // No log needed here.
        let view = self.op.view(u64::MAX);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::NONE.inner_margin(10).show(ui, |ui| {
                    ui.label(RichText::new("Trains").strong().size(15.0));
                    if !view.operating {
                        ui.label(weak("Connect to a command station to drive trains."));
                        return;
                    }
                    self.pick_banner(ui);
                    self.selected_train(ui, &view);
                    self.trains_on_layout(ui, &view);
                    self.collection_list(ui, &view);
                });
            });
    }

    /// The controls of the train (or loco) that is selected.
    fn selected_train(&mut self, ui: &mut egui::Ui, view: &OperationView) {
        ui.add_space(6.0);
        let Some(key) = self.cab.clone() else {
            ui.label(weak(
                "Select a train below, or click one on the plan, to drive it.",
            ));
            return;
        };
        let loco = match self.op.loco_view(&key) {
            Ok(l) => l,
            Err(e) => {
                ui.label(RichText::new(e.to_string()).color(theme::warn()));
                self.cab = None;
                return;
            }
        };
        let train = view
            .trains
            .iter()
            .find(|t| t.loco == loco.address || loco.other_addresses.contains(&t.loco))
            .cloned();
        egui::Frame::group(ui.style()).inner_margin(8).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let name = train.as_ref().map_or(&loco.name, |t| &t.name);
                ui.label(RichText::new(name).strong().size(14.0));
                ui.label(weak(loco.address.to_string()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("✕")
                        .on_hover_text("Deselect (the train keeps running)")
                        .clicked()
                    {
                        self.cab = None;
                    }
                });
            });
            match &train {
                Some(t) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!("In {}", t.block_name));
                        if let Some(d) = &t.destination {
                            ui.label(RichText::new(format!("→ {d}")).color(theme::accent()));
                        }
                    });
                    if let Some(w) = &t.waiting {
                        ui.label(
                            RichText::new(format!("Waits: {w}. It drives on by itself when that is clear."))
                                .color(theme::warn()),
                        );
                    }
                }
                None => {
                    ui.label(weak("Not on the layout: it isn't tracked or protected."));
                }
            }
            ui.add_space(4.0);
            self.throttle(ui, &loco, &key, train.as_ref());
            self.functions(ui, &loco, &key);
            ui.add_space(4.0);
            match &train {
                Some(t) => self.train_actions(ui, t, view),
                None => self.place_actions(ui, &loco, view),
            }
        });
    }

    /// Direction, speed and stop. For a train on the layout the slider is
    /// the speed it is asked to run at, also while it waits.
    fn throttle(&mut self, ui: &mut egui::Ui, loco: &LocoView, key: &str, train: Option<&TrainState>) {
        ui.horizontal(|ui| {
            if ui
                .button(RichText::new(arrow(loco.direction)).size(14.0))
                .on_hover_text("Change direction (only while it stands)")
                .clicked()
            {
                let r = self.op.drive(key, 0.0, Some(loco.direction.reversed()));
                self.op_report(r);
            }
            let mut speed = train.map_or(loco.speed_percent, |t| t.wanted_speed as f64 / 10.0);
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
            if ui
                .button("Stop")
                .on_hover_text("Stop it (and forget its destination)")
                .clicked()
            {
                let r = self.op.drive(key, 0.0, None);
                self.op_report(r);
            }
        });
        if let Some(t) = train
            && t.waiting.is_some()
        {
            ui.label(weak(format!(
                "Now {:.0} %: it stands until the way is clear. Stop cancels.",
                t.speed as f64 / 10.0
            )));
        }
    }

    /// Function buttons: those described in the collection, else F0–F8.
    fn functions(&mut self, ui: &mut egui::Ui, loco: &LocoView, key: &str) {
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
    }

    /// Send a train somewhere, move it, or take it off the layout.
    fn train_actions(&mut self, ui: &mut egui::Ui, t: &TrainState, view: &OperationView) {
        self.send_and_remove(ui, t, view);
        egui::CollapsingHeader::new("Move to another place")
            .id_salt(("move", t.key.as_str()))
            .show(ui, |ui| {
                if t.speed > 0 {
                    ui.label(weak("Stop it first."));
                    return;
                }
                self.place_form_ui(ui, &[(t.key.clone(), t.name.clone(), t.length_mm)], view, "Move");
            });
    }

    fn send_and_remove(&mut self, ui: &mut egui::Ui, t: &TrainState, view: &OperationView) {
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("send_to")
                .selected_text("Send to…")
                .width(120.0)
                .show_ui(ui, |ui| {
                    for b in view.blocks.iter().filter(|b| b.id != t.block) {
                        if ui.selectable_label(false, &b.name).clicked() {
                            let r = self.op.send_train(&t.key, &b.id.to_string(), None);
                            self.op_report(r);
                        }
                    }
                });
            if ui
                .button("Pick on plan")
                .on_hover_text("Send it to a block you click on the plan")
                .clicked()
            {
                self.pick = Some(Pick::Send {
                    train: t.key.clone(),
                    name: t.name.clone(),
                });
            }
            if ui
                .button(RichText::new("Take off").color(theme::error()))
                .on_hover_text("Take it off the layout: it is stopped first, its destination cancelled and its blocks freed")
                .clicked()
            {
                let r = self.op.remove_train(&t.key);
                self.op_report(r);
            }
        });
    }

    /// Put the loco, or a set it pulls, on the layout.
    fn place_actions(&mut self, ui: &mut egui::Ui, loco: &LocoView, view: &OperationView) {
        if view.blocks.is_empty() {
            ui.label(weak("Make blocks in the designer to put trains on the layout."));
            return;
        }
        let id = loco_key(loco);
        let mut options = vec![(id.clone(), format!("{} alone", loco.name), loco_length(loco))];
        for s in view.sets.iter().filter(|s| s.loco == id) {
            options.push((s.id.clone(), s.name.clone(), s.length_mm));
        }
        ui.label(RichText::new("Put it on the layout").strong());
        self.place_form_ui(ui, &options, view, "Place");
    }

    /// The place form: what, which block, facing which end, where in it.
    fn place_form_ui(
        &mut self,
        ui: &mut egui::Ui,
        options: &[(String, String, f64)],
        view: &OperationView,
        verb: &str,
    ) {
        let graph = self.op.block_graph();
        let form = &mut self.place_form;
        if !form
            .what
            .as_ref()
            .is_some_and(|w| options.iter().any(|o| &o.0 == w))
        {
            form.what = options.first().map(|o| o.0.clone());
        }
        if form.block.is_some_and(|b| !graph.blocks.contains_key(&b)) {
            form.block = None;
        }
        let mut pick = false;
        egui::Grid::new(("place_form", verb))
            .num_columns(2)
            .spacing([8.0, 4.0])
            .show(ui, |ui| {
                if options.len() > 1 {
                    ui.label(weak("Train"));
                    let current = options
                        .iter()
                        .find(|o| Some(&o.0) == form.what.as_ref())
                        .map_or(String::new(), |o| format!("{} · {:.0} mm", o.1, o.2));
                    egui::ComboBox::from_id_salt(("place_what", verb))
                        .selected_text(current)
                        .width(170.0)
                        .show_ui(ui, |ui| {
                            for (id, name, length) in options {
                                ui.selectable_value(
                                    &mut form.what,
                                    Some(id.clone()),
                                    format!("{name} · {length:.0} mm"),
                                );
                            }
                        });
                    ui.end_row();
                }
                ui.label(weak("Block"));
                ui.horizontal(|ui| {
                    let current = form.block.map_or("choose…".to_owned(), |b| graph.name(b));
                    egui::ComboBox::from_id_salt(("place_block", verb))
                        .selected_text(current)
                        .width(120.0)
                        .show_ui(ui, |ui| {
                            for b in &view.blocks {
                                let text = if b.train.is_some() {
                                    format!("{} (taken)", b.name)
                                } else {
                                    b.name.clone()
                                };
                                if ui.selectable_label(form.block == Some(b.id), text).clicked() {
                                    form.block = Some(b.id);
                                    form.end = 0;
                                }
                            }
                        });
                    pick = ui
                        .small_button("on plan")
                        .on_hover_text("Click the block on the plan")
                        .clicked();
                });
                ui.end_row();
                if let Some(block) = form.block {
                    let ends = graph.blocks.get(&block).map_or(0, |b| b.ends.len());
                    ui.label(weak("Facing"));
                    egui::ComboBox::from_id_salt(("place_end", verb))
                        .selected_text(end_label(&graph, block, form.end))
                        .width(170.0)
                        .show_ui(ui, |ui| {
                            for i in 0..ends {
                                ui.selectable_value(&mut form.end, i, end_label(&graph, block, i));
                            }
                        });
                    ui.end_row();
                    ui.label(weak("Where"));
                    ui.horizontal(|ui| {
                        for s in Spot::ALL {
                            ui.selectable_value(&mut form.spot, s, s.label())
                                .on_hover_text(match s {
                                    Spot::Start => "At the beginning: its tail at the end it runs away from",
                                    Spot::Middle => "In the middle of the block",
                                    Spot::End => "At the end: its front at the end it faces",
                                });
                        }
                    });
                    ui.end_row();
                }
            });
        let name = options
            .iter()
            .find(|o| Some(&o.0) == self.place_form.what.as_ref())
            .map_or(String::new(), |o| o.1.clone());
        if pick {
            self.pick = Some(Pick::PlaceBlock { name });
        }
        let form = &self.place_form;
        let ready = form.block.is_some() && form.what.is_some();
        if ui
            .add_enabled(ready, egui::Button::new(RichText::new(verb).strong()))
            .clicked()
            && let (Some(what), Some(block)) = (form.what.clone(), form.block)
        {
            let toward = graph
                .blocks
                .get(&block)
                .and_then(|b| b.ends.get(form.end))
                .copied();
            let spot = form.spot;
            let r = self.op.place_train_at(&what, block, toward, spot);
            self.op_report(r);
        }
    }

    /// Every train on the layout, and locos running that aren't on it.
    fn trains_on_layout(&mut self, ui: &mut egui::Ui, view: &OperationView) {
        section(ui, "On the layout");
        if view.trains.is_empty() {
            ui.label(weak("No trains on the layout. Select a loco below and place it."));
        }
        for t in &view.trains {
            let key = train_cab_key(t, view);
            let selected = self.cab.as_deref() == Some(key.as_str());
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(selected, RichText::new(&t.name).strong())
                    .clicked()
                {
                    self.cab = Some(key.clone());
                }
                let (text, color) = status(t);
                ui.label(RichText::new(text).color(color));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("✕")
                        .on_hover_text("Take off the layout (stopped first)")
                        .clicked()
                    {
                        let r = self.op.remove_train(&t.key);
                        self.op_report(r);
                    }
                    if (t.speed > 0 || t.wanted_speed > 0) && ui.small_button("Stop").clicked() {
                        let r = self.op.drive(&key, 0.0, None);
                        self.op_report(r);
                    }
                });
            });
            let place = match &t.destination {
                Some(d) => format!("{} → {d}", t.block_name),
                None => t.block_name.clone(),
            };
            ui.label(weak(place).size(11.5));
            if let Some(w) = &t.waiting {
                ui.label(
                    RichText::new(format!("waits: {w}"))
                        .color(theme::warn())
                        .size(11.5),
                );
            }
            ui.add_space(3.0);
        }
        let placed = |l: &LocoView| view.trains.iter().any(|t| t.loco == l.address);
        let loose: Vec<&LocoView> = view
            .locos
            .iter()
            .filter(|l| l.speed_percent > 0.0 && !placed(l))
            .collect();
        if !loose.is_empty() {
            ui.add_space(4.0);
            ui.label(RichText::new("Running, not on the layout").color(theme::warn()))
                .on_hover_text("Not tracked or protected: place them on a block");
            for l in loose {
                let key = loco_key(l);
                ui.horizontal(|ui| {
                    let selected = self.cab.as_deref() == Some(key.as_str());
                    if ui
                        .selectable_label(selected, RichText::new(&l.name).strong())
                        .clicked()
                    {
                        self.cab = Some(key.clone());
                    }
                    ui.label(format!("{} {:.0} %", arrow(l.direction), l.speed_percent));
                    if ui.small_button("Stop").clicked() {
                        let r = self.op.drive(&key, 0.0, None);
                        self.op_report(r);
                    }
                });
            }
        }
    }

    /// Locos and sets from the collection that aren't on the layout.
    fn collection_list(&mut self, ui: &mut egui::Ui, view: &OperationView) {
        section(ui, "Collection");
        if let Some(e) = &view.collection_error {
            ui.label(RichText::new(format!("Train collection: {e}")).color(theme::warn()));
        } else if view.collection.is_none() {
            ui.label(weak("No train collection: open one in RailCraft Trains."));
        }
        let edit = ui.add(
            egui::TextEdit::singleline(&mut self.loco_filter)
                .hint_text("Find: name or address (MM 21)")
                .desired_width(f32::INFINITY),
        );
        let filter = self.loco_filter.trim().to_lowercase();
        let matches_filter = |name: &str, addresses: &[String]| {
            filter.is_empty()
                || name.to_lowercase().contains(&filter)
                || addresses.iter().any(|a| {
                    a.to_lowercase()
                        .replace(' ', "")
                        .contains(&filter.replace(' ', ""))
                })
        };
        let placed = |l: &LocoView| view.trains.iter().any(|t| t.loco == l.address);
        let mut picked = None;
        let mut first = None;
        for l in view.locos.iter().filter(|l| !placed(l)) {
            let addresses: Vec<String> = std::iter::once(&l.address)
                .chain(&l.other_addresses)
                .map(|a| a.to_string())
                .collect();
            if !matches_filter(&l.name, &addresses) {
                continue;
            }
            first.get_or_insert_with(|| loco_key(l));
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(false, RichText::new(&l.name).strong())
                    .clicked()
                {
                    picked = Some(loco_key(l));
                }
                ui.label(weak(l.address.to_string()));
            });
        }
        let placed_set = |id: &str| view.trains.iter().any(|t| t.key == id);
        for s in view.sets.iter().filter(|s| !placed_set(&s.id)) {
            if !matches_filter(&s.name, &[]) {
                continue;
            }
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(false, RichText::new(&s.name).strong())
                    .on_hover_text("A set: select it, then place it from its loco's controls")
                    .clicked()
                {
                    picked = Some(s.loco.clone());
                }
                ui.label(weak(format!("set · {:.0} mm", s.length_mm)));
            });
        }
        // An address that isn't in the collection can be driven too.
        let address = railcraft_control::parse_address(&self.loco_filter);
        if let Some(a) = address
            && !view
                .locos
                .iter()
                .any(|l| l.address == a || l.other_addresses.contains(&a))
            && ui
                .selectable_label(false, format!("Drive {a} (not in the collection)"))
                .clicked()
        {
            picked = Some(a.to_string());
        }
        if first.is_none() && address.is_none() && !filter.is_empty() {
            ui.label(weak("Nothing found."));
        }
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if enter && picked.is_none() {
            picked = first.or(address.map(|a| a.to_string()));
        }
        if picked.is_some() {
            self.cab = picked;
            self.loco_filter.clear();
        }
    }
}

/// A loco's length for the place form: from the collection, else the default.
fn loco_length(loco: &LocoView) -> f64 {
    loco.length_mm.unwrap_or(railcraft_control::DEFAULT_LOCO_LENGTH)
}
