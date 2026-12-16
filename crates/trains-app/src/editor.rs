//! The editor on the right: one item or set. Changes collect in a draft
//! and are written with Save, so typing doesn't write on every key.
//! Pictures, decoders and maintenance entries are added and removed at
//! once.

use crate::fields::{self, form, money, row, weak};
use crate::{Pending, Selected, TrainsApp};
use eframe::egui::{self, Id, RichText};
use railcraft_roster::{
    Collection, Current, CvValue, DecoderInput, DecoderPurpose, DecoderView, DrivingFields, Function,
    FunctionBehaviour, FunctionRole, ItemFields, ItemFilter, ItemInput, ItemKind, ItemSummary, ItemView,
    Library, MemberInput, NEM_EPOCHS, PhotoInfo, Protocol, SetFields, SetInput, SetKind, SetView, Status,
};
use railcraft_ui::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    General,
    Model,
    Digital,
    Driving,
    Collection,
    Photos,
}

/// What can be changed before Save.
#[derive(Debug, Clone, PartialEq, Default)]
struct ItemDraft {
    name: String,
    kind: Option<ItemKind>,
    fields: ItemFields,
    epochs: Vec<String>,
    tags: String,
    driving: DrivingFields,
    decoders: Vec<DecoderView>,
}

impl ItemDraft {
    fn of(v: &ItemView) -> Self {
        Self {
            name: v.name.clone(),
            kind: Some(v.kind),
            fields: v.fields.clone(),
            epochs: v.epochs.clone(),
            tags: v.tags.join(", "),
            driving: v.driving.clone().unwrap_or_default(),
            decoders: v.decoders.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
struct SetDraft {
    name: String,
    fields: SetFields,
    members: Vec<MemberInput>,
}

impl SetDraft {
    fn of(v: &SetView) -> Self {
        Self {
            name: v.name.clone(),
            fields: v.fields.clone(),
            members: v
                .members
                .iter()
                .map(|m| MemberInput {
                    item: m.item.clone(),
                    reversed: m.reversed,
                })
                .collect(),
        }
    }
}

#[derive(Default)]
pub struct EditorState {
    pub tab: Tab,
    pub focus_name: bool,
    /// What is loaded, at which revision.
    loaded: Option<(Selected, u64)>,
    item: Option<ItemView>,
    item_base: ItemDraft,
    item_draft: ItemDraft,
    set: Option<SetView>,
    set_base: SetDraft,
    set_draft: SetDraft,
    /// Rolling stock to pick set members from.
    stock: Vec<ItemSummary>,
    new_maintenance: (Option<String>, Option<String>, Option<String>),
    /// Something changed elsewhere while there are unsaved changes here.
    changed_elsewhere: bool,
}

impl EditorState {
    fn dirty(&self) -> bool {
        match &self.loaded {
            Some((Selected::Item(_), _)) => self.item_base != self.item_draft,
            Some((Selected::Set(_), _)) => self.set_base != self.set_draft,
            None => false,
        }
    }

    /// Read what is selected again when the selection or the collection
    /// changed. Unsaved changes stay: decoders added or removed meanwhile
    /// are merged in, and a change to the same fields elsewhere is flagged.
    fn load(&mut self, c: &Collection, selected: &Selected) {
        let revision = c.revision();
        let same = self.loaded.as_ref().is_some_and(|(sel, _)| sel == selected);
        if same && self.loaded.as_ref().is_some_and(|(_, rev)| *rev == revision) {
            return;
        }
        let keep = same && self.dirty();
        if !same {
            self.changed_elsewhere = false;
        }
        match selected {
            Selected::Item(id) => {
                let Ok(v) = c.item(id) else { return };
                let fresh = ItemDraft::of(&v);
                if keep {
                    let ids = |l: &[DecoderView]| l.iter().map(|d| d.id.clone()).collect::<Vec<_>>();
                    let (old, new) = (ids(&self.item_base.decoders), ids(&fresh.decoders));
                    for list in [&mut self.item_base.decoders, &mut self.item_draft.decoders] {
                        list.retain(|d| new.contains(&d.id));
                        list.extend(fresh.decoders.iter().filter(|d| !old.contains(&d.id)).cloned());
                    }
                    if self.item_base != fresh {
                        self.changed_elsewhere = true;
                    }
                } else {
                    if self.item.as_ref().is_none_or(|old| old.id != v.id) && self.tab == Tab::Driving {
                        self.tab = Tab::General;
                    }
                    self.item_draft = fresh.clone();
                }
                self.item_base = fresh;
                self.item = Some(v);
            }
            Selected::Set(id) => {
                let Ok(v) = c.set(id) else { return };
                let fresh = SetDraft::of(&v);
                if keep {
                    if self.set_base != fresh {
                        self.changed_elsewhere = true;
                    }
                } else {
                    self.set_draft = fresh.clone();
                }
                self.set_base = fresh;
                self.set = Some(v);
                let filter = ItemFilter {
                    rolling_stock: true,
                    ..Default::default()
                };
                self.stock = c.list_items(&filter).unwrap_or_default();
            }
        }
        self.loaded = Some((selected.clone(), revision));
    }

    fn revert(&mut self) {
        self.item_draft = self.item_base.clone();
        self.set_draft = self.set_base.clone();
        self.changed_elsewhere = false;
    }
}

/// Field ids that change with the item, so number fields don't keep text
/// typed for another one.
fn salt(owner: &str, field: &str) -> Id {
    Id::unique(("field", owner, field))
}

impl TrainsApp {
    pub(crate) fn editor(&mut self, ui: &mut egui::Ui, lib: &mut Library) {
        let Some(selected) = self.selected.clone() else {
            return;
        };
        let mut ed = std::mem::take(&mut self.editor);
        if let Ok(c) = lib.collection() {
            ed.load(c, &selected);
        }
        match &selected {
            Selected::Item(_) => self.item_editor(ui, lib, &mut ed),
            Selected::Set(_) => self.set_editor(ui, lib, &mut ed),
        }
        self.editor = ed;
    }

    /// Save, Revert, and a note when unsaved.
    fn save_bar(&mut self, ui: &mut egui::Ui, ed: &mut EditorState, lib: &mut Library) {
        let dirty = ed.dirty();
        ui.horizontal(|ui| {
            let save = ui.add_enabled(dirty, egui::Button::new(RichText::new("Save").strong()));
            let enter = dirty && ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.command);
            if save.clicked() || enter {
                self.save(ed, lib);
            }
            if ui.add_enabled(dirty, egui::Button::new("Revert")).clicked() {
                ed.revert();
            }
            if ed.changed_elsewhere {
                ui.label(
                    RichText::new("Changed elsewhere too; Save overwrites, Revert reloads.")
                        .color(theme::warn()),
                );
            } else if dirty {
                ui.label(weak("Unsaved changes  ⌘↩"));
            }
        });
    }

    fn save(&mut self, ed: &mut EditorState, lib: &mut Library) {
        let Ok(c) = lib.collection_mut() else { return };
        let result = match ed.loaded.clone() {
            Some((Selected::Item(id), _)) => save_item(c, &id, &ed.item_base, &ed.item_draft),
            Some((Selected::Set(id), _)) => {
                let d = &ed.set_draft;
                let input = SetInput {
                    name: Some(d.name.clone()),
                    fields: d.fields.clone(),
                    members: Some(d.members.clone()),
                    clear: d.fields.unset(),
                };
                c.update_set(&id, &input).map(|_| ())
            }
            None => Ok(()),
        };
        if self.report(result).is_some() {
            ed.loaded = None;
            self.message = None;
        }
    }

    // --- Items ------------------------------------------------------------------

    fn item_editor(&mut self, ui: &mut egui::Ui, lib: &mut Library, ed: &mut EditorState) {
        let Some(view) = ed.item.clone() else { return };
        let id = view.id.clone();

        // Header: the main picture, the name, the kind.
        ui.horizontal(|ui| {
            if let Some(p) = view.photos.first().and_then(|p| self.photo(lib, &p.id)) {
                ui.add(
                    egui::Image::from_bytes(p.0, p.1)
                        .fit_to_exact_size(egui::vec2(120.0, 72.0))
                        .maintain_aspect_ratio(true)
                        .corner_radius(4.0),
                );
            }
            ui.vertical(|ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut ed.item_draft.name)
                        .font(egui::TextStyle::Heading)
                        .desired_width(f32::INFINITY),
                );
                if std::mem::take(&mut ed.focus_name) {
                    r.request_focus();
                    ui.memory_mut(|m| m.request_focus(r.id));
                }
                let sets: Vec<&str> = view.sets.iter().map(|s| s.name.as_str()).collect();
                let mut line = ed.item_draft.kind.map_or("", |k| k.label()).to_owned();
                if !sets.is_empty() {
                    line.push_str(&format!(" · in {}", sets.join(", ")));
                }
                ui.label(weak(line));
            });
        });
        ui.add_space(4.0);
        self.save_bar(ui, ed, lib);
        ui.separator();

        let kind = ed.item_draft.kind.unwrap_or(view.kind);
        let mut tabs = vec![(Tab::General, "General"), (Tab::Model, "Model")];
        // Buildings and accessories get the tab once they have a decoder.
        if kind.is_digital() || !view.decoders.is_empty() {
            tabs.push((Tab::Digital, "Digital"));
        }
        if kind.is_powered() {
            tabs.push((Tab::Driving, "Driving"));
        }
        tabs.push((Tab::Collection, "Collection"));
        tabs.push((Tab::Photos, "Pictures"));
        if !tabs.iter().any(|(t, _)| *t == ed.tab) {
            ed.tab = Tab::General;
        }
        ui.horizontal(|ui| {
            for (t, label) in tabs {
                ui.selectable_value(&mut ed.tab, t, label);
            }
        });
        ui.add_space(4.0);

        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let d = &mut ed.item_draft;
            let f = &mut d.fields;
            match ed.tab {
                Tab::General => form(ui, "general", |ui| {
                    row(ui, "Kind", "", |ui| {
                        fields::choice(
                            ui,
                            salt(&id, "kind"),
                            &mut d.kind,
                            ItemKind::ALL,
                            ItemKind::label,
                            150.0,
                        );
                    });
                    row(
                        ui,
                        "Category",
                        "Free text: steam, diesel, electric, EMU, coach, freight car, station, home signal…",
                        |ui| {
                            let suggestions: &[&str] = match kind {
                                ItemKind::Locomotive => &["steam", "diesel", "electric", "shunter"],
                                ItemKind::PoweredUnit => &["EMU", "DMU", "railcar", "railbus"],
                                ItemKind::Car => &[
                                    "coach",
                                    "sleeper",
                                    "dining car",
                                    "baggage car",
                                    "freight car",
                                    "tank car",
                                    "work train",
                                ],
                                ItemKind::Building => &[
                                    "station",
                                    "house",
                                    "industry",
                                    "engine shed",
                                    "bridge",
                                    "platform",
                                ],
                                ItemKind::Signal => &[
                                    "home signal",
                                    "distant signal",
                                    "block signal",
                                    "shunting signal",
                                    "semaphore",
                                    "light signal",
                                ],
                                ItemKind::Accessory => &[
                                    "catenary",
                                    "lighting",
                                    "figures",
                                    "vehicles",
                                    "scenery",
                                    "level crossing",
                                ],
                                ItemKind::Decoder => &[
                                    "loco decoder",
                                    "sound decoder",
                                    "function decoder",
                                    "switch decoder",
                                    "signal decoder",
                                    "feedback module",
                                ],
                                ItemKind::Other => &[],
                            };
                            fields::suggest(ui, salt(&id, "category"), &mut f.category, suggestions);
                        },
                    );
                    if kind.is_rolling_stock() {
                        row(ui, "Operator", "The railway company, e.g. DB, NS, SBB", |ui| {
                            fields::text(ui, &mut f.operator)
                        });
                        row(ui, "Country", "", |ui| fields::text(ui, &mut f.country));
                        row(ui, "Class", "e.g. BR 218, 1700, Re 460", |ui| {
                            fields::text(ui, &mut f.class)
                        });
                        row(
                            ui,
                            "Number",
                            "The road number on the model, e.g. 218 434-1",
                            |ui| fields::text(ui, &mut f.road_number),
                        );
                        row(ui, "Livery", "", |ui| fields::text(ui, &mut f.livery));
                        if kind.is_powered() {
                            row(ui, "Top speed", "Of the prototype", |ui| {
                                fields::number(ui, salt(&id, "pmax"), &mut f.prototype_max_speed_kmh, "km/h")
                            });
                        }
                        row(ui, "Epochs", "NEM epochs; a model can fit several", |ui| {
                            epochs(ui, &mut d.epochs)
                        });
                    }
                    row(
                        ui,
                        "Tags",
                        "Comma separated, e.g. Christmas train, my club",
                        |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut d.tags).desired_width(fields::FIELD_WIDTH),
                            );
                        },
                    );
                    row(ui, "Notes", "", |ui| fields::multiline(ui, &mut f.notes));
                }),
                Tab::Model => form(ui, "model", |ui| {
                    row(ui, "Manufacturer", "", |ui| {
                        fields::suggest(
                            ui,
                            salt(&id, "maker"),
                            &mut f.manufacturer,
                            &[
                                "Märklin",
                                "Trix",
                                "Roco",
                                "Fleischmann",
                                "Piko",
                                "Brawa",
                                "LGB",
                                "Minitrix",
                                "Faller",
                                "Viessmann",
                                "Busch",
                                "Noch",
                                "Preiser",
                                "Kibri",
                                "Vollmer",
                                "ESU",
                                "Zimo",
                                "Lenz",
                                "Uhlenbrock",
                                "Littfinski",
                                "Tams",
                            ],
                        )
                    });
                    row(ui, "Article", "The manufacturer's article number", |ui| {
                        fields::text(ui, &mut f.article_number)
                    });
                    row(ui, "Scale", "", |ui| {
                        fields::suggest(
                            ui,
                            salt(&id, "scale"),
                            &mut f.scale,
                            &["H0", "N", "TT", "Z", "0", "1", "G", "H0m", "H0e"],
                        )
                    });
                    if kind.is_rolling_stock() {
                        row(ui, "Current", "Märklin H0 is AC 3-rail", |ui| {
                            fields::choice(
                                ui,
                                salt(&id, "current"),
                                &mut f.current,
                                Current::ALL,
                                Current::label,
                                150.0,
                            )
                        });
                        row(ui, "Gauge", "e.g. standard, metre", |ui| {
                            fields::text(ui, &mut f.gauge)
                        });
                    }
                    row(ui, "Made in", "Production year", |ui| {
                        fields::integer(ui, salt(&id, "year"), &mut f.production_year, "")
                    });
                    row(ui, "Serial", "", |ui| fields::text(ui, &mut f.serial));
                    if kind.is_rolling_stock() {
                        row(
                            ui,
                            "Length",
                            "Over buffers; sets and the controller add these up",
                            |ui| fields::number(ui, salt(&id, "len"), &mut f.length_mm, "mm"),
                        );
                        row(ui, "Weight", "", |ui| {
                            fields::number(ui, salt(&id, "w"), &mut f.weight_g, "g")
                        });
                        row(ui, "Axles", "", |ui| {
                            fields::integer(ui, salt(&id, "axles"), &mut f.axles, "")
                        });
                        row(ui, "Min. radius", "The smallest curve it runs through", |ui| {
                            fields::number(ui, salt(&id, "rmin"), &mut f.min_radius_mm, "mm")
                        });
                        row(ui, "Couplers", "e.g. NEM 362 close coupler, Telex", |ui| {
                            fields::text(ui, &mut f.couplers)
                        });
                        row(
                            ui,
                            "Detectable",
                            "Seen by occupancy detection (current draw or a metal axle)",
                            |ui| fields::yes_no(ui, salt(&id, "det"), &mut f.detectable),
                        );
                        row(ui, "Sound", "", |ui| {
                            fields::yes_no(ui, salt(&id, "sound"), &mut f.has_sound)
                        });
                    }
                    row(
                        ui,
                        "Lights",
                        "e.g. LED, 3-light head/2 red tail, interior",
                        |ui| fields::text(ui, &mut f.lights),
                    );
                }),
                Tab::Digital => {
                    self.decoders(ui, lib, &id, &mut ed.item_draft.decoders);
                }
                Tab::Driving => driving(ui, &id, &mut d.driving, &view),
                Tab::Collection => {
                    form(ui, "collection", |ui| {
                        row(ui, "Status", "", |ui| {
                            fields::choice(
                                ui,
                                salt(&id, "status"),
                                &mut f.status,
                                Status::ALL,
                                Status::label,
                                150.0,
                            )
                        });
                        row(ui, "Bought", "YYYY-MM-DD", |ui| {
                            fields::text_with_hint(ui, &mut f.purchase_date, "YYYY-MM-DD")
                        });
                        row(ui, "Shop", "", |ui| fields::text(ui, &mut f.shop));
                        row(ui, "Price", "What was paid", |ui| {
                            fields::number(ui, salt(&id, "price"), &mut f.price, "")
                        });
                        row(ui, "Value", "What it is worth now (estimated)", |ui| {
                            fields::number(ui, salt(&id, "value"), &mut f.estimated_value, "")
                        });
                        row(ui, "Currency", "Three letters: EUR, USD, GBP, CHF…", |ui| {
                            fields::suggest(
                                ui,
                                salt(&id, "cur"),
                                &mut f.currency,
                                &["EUR", "USD", "GBP", "CHF"],
                            )
                        });
                        row(ui, "Condition", "", |ui| {
                            fields::suggest(
                                ui,
                                salt(&id, "cond"),
                                &mut f.condition,
                                &["new", "mint", "very good", "good", "used", "defective"],
                            )
                        });
                        row(ui, "Original box", "", |ui| {
                            fields::yes_no(ui, salt(&id, "box"), &mut f.original_box)
                        });
                        row(ui, "Stored at", "Where it is kept", |ui| {
                            fields::text(ui, &mut f.storage)
                        });
                    });
                    ui.add_space(10.0);
                    self.maintenance(ui, lib, &view, &mut ed.new_maintenance);
                }
                Tab::Photos => self.pictures(ui, lib, Selected::Item(id.clone()), &view.photos),
            }
        });
    }

    fn decoders(&mut self, ui: &mut egui::Ui, lib: &mut Library, item: &str, decoders: &mut [DecoderView]) {
        if decoders.is_empty() {
            ui.label(weak("No decoder: an analog model, or one still to be fitted."));
        }
        let mut delete = None;
        for (i, dec) in decoders.iter_mut().enumerate() {
            let did = dec.id.clone();
            egui::CollapsingHeader::new(RichText::new(decoder_title(dec)).strong())
                .id_salt(("decoder", &did))
                .default_open(true)
                .show(ui, |ui| {
                    let f = &mut dec.fields;
                    form(ui, &format!("dec{did}"), |ui| {
                        row(ui, "Purpose", "", |ui| {
                            fields::choice(
                                ui,
                                salt(&did, "purpose"),
                                &mut f.purpose,
                                DecoderPurpose::ALL,
                                DecoderPurpose::label,
                                150.0,
                            )
                        });
                        row(ui, "Protocols", "What the decoder understands", |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.set_max_width(fields::FIELD_WIDTH + 40.0);
                                for &p in Protocol::ALL {
                                    let mut on = dec.protocols.contains(&p);
                                    if ui.toggle_value(&mut on, p.label()).changed() {
                                        if on {
                                            dec.protocols.push(p);
                                        } else {
                                            dec.protocols.retain(|&q| q != p);
                                        }
                                    }
                                }
                            });
                        });
                        row(
                            ui,
                            "DCC address",
                            "Locos: 1–127 short, up to 10239 long. Accessories: 1–2048",
                            |ui| fields::integer(ui, salt(&did, "dcc"), &mut f.dcc_address, ""),
                        );
                        if f.dcc_address.is_some_and(|a| a <= 127) {
                            row(ui, "Long address", "Use the long form for 1–127 too", |ui| {
                                fields::yes_no(ui, salt(&did, "long"), &mut f.dcc_long_address)
                            });
                        }
                        row(
                            ui,
                            "MM address",
                            "Märklin Motorola: locos 1–255, accessories 1–320",
                            |ui| fields::integer(ui, salt(&did, "mm"), &mut f.mm_address, ""),
                        );
                        row(
                            ui,
                            "mfx UID",
                            "8 hex digits, as the Central Station shows it",
                            |ui| fields::text(ui, &mut f.mfx_uid),
                        );
                        row(ui, "SX address", "Selectrix, 0–111", |ui| {
                            fields::integer(ui, salt(&did, "sx"), &mut f.sx_address, "")
                        });
                        row(ui, "Speed steps", "14, 28 or 128", |ui| {
                            fields::integer(ui, salt(&did, "steps"), &mut f.speed_steps, "")
                        });
                        row(ui, "RailCom", "", |ui| {
                            fields::yes_no(ui, salt(&did, "railcom"), &mut f.railcom)
                        });
                        row(ui, "Consist address", "CV19", |ui| {
                            fields::integer(ui, salt(&did, "cv19"), &mut f.consist_address, "")
                        });
                        row(ui, "Decoder make", "", |ui| fields::text(ui, &mut f.manufacturer));
                        row(ui, "Model", "e.g. LokSound 5, mLD3", |ui| {
                            fields::text(ui, &mut f.model)
                        });
                        row(ui, "Firmware", "", |ui| fields::text(ui, &mut f.firmware));
                        row(ui, "Interface", "", |ui| {
                            fields::suggest(
                                ui,
                                salt(&did, "iface"),
                                &mut f.interface,
                                &[
                                    "hard-wired",
                                    "NEM 651",
                                    "NEM 652",
                                    "21MTC",
                                    "PluX16",
                                    "PluX22",
                                    "Next18",
                                    "mtc14",
                                ],
                            )
                        });
                        row(ui, "Notes", "", |ui| fields::multiline(ui, &mut f.notes));
                    });
                    // An address someone else uses.
                    if let Ok(c) = lib.collection() {
                        for a in [f.dcc_address, f.mm_address, f.sx_address].into_iter().flatten() {
                            let users = c.address_users(a, Some(item)).unwrap_or_default();
                            if !users.is_empty() {
                                let names: Vec<&str> = users.iter().map(|u| u.name.as_str()).collect();
                                ui.label(
                                    RichText::new(format!(
                                        "Address {a} is also used by {}",
                                        names.join(", ")
                                    ))
                                    .color(theme::warn()),
                                );
                            }
                        }
                    }
                    ui.add_space(6.0);
                    functions(ui, &did, &mut dec.functions);
                    ui.add_space(6.0);
                    cvs(ui, &did, &mut dec.cvs);
                    ui.add_space(4.0);
                    if ui.small_button("Remove this decoder").clicked() {
                        delete = Some(i);
                    }
                });
        }
        if let Some(i) = delete {
            let r = lib
                .collection_mut()
                .and_then(|c| c.delete_decoder(&decoders[i].id));
            self.report(r);
        }
        ui.add_space(6.0);
        if ui.button("Add decoder").clicked() {
            let input = DecoderInput::default();
            let r = lib.collection_mut().and_then(|c| c.add_decoder(item, &input));
            self.report(r);
        }
    }

    fn maintenance(
        &mut self,
        ui: &mut egui::Ui,
        lib: &mut Library,
        view: &ItemView,
        new: &mut (Option<String>, Option<String>, Option<String>),
    ) {
        ui.label(RichText::new("Maintenance").strong());
        let mut delete = None;
        egui::Grid::new("maintenance")
            .num_columns(4)
            .spacing([10.0, 4.0])
            .show(ui, |ui| {
                for m in &view.maintenance {
                    ui.label(&m.date);
                    ui.label(m.kind.as_deref().unwrap_or(""));
                    ui.label(weak(m.note.as_deref().unwrap_or("")));
                    if ui.small_button("✕").on_hover_text("Delete this entry").clicked() {
                        delete = Some(m.id.clone());
                    }
                    ui.end_row();
                }
            });
        if let Some(mid) = delete {
            let r = lib.collection_mut().and_then(|c| c.delete_maintenance(&mid));
            self.report(r);
        }
        ui.horizontal(|ui| {
            let today = new.0.get_or_insert_with(today);
            ui.add(egui::TextEdit::singleline(today).desired_width(84.0));
            let mut kind = new.1.clone();
            fields::suggest(
                ui,
                Id::unique(("mkind", &view.id)),
                &mut kind,
                &[
                    "service",
                    "wheel cleaning",
                    "lubrication",
                    "decoder fitted",
                    "repair",
                    "new traction tyres",
                ],
            );
            new.1 = kind;
        });
        ui.horizontal(|ui| {
            let mut note = new.2.clone().unwrap_or_default();
            ui.add(
                egui::TextEdit::singleline(&mut note)
                    .hint_text("Note")
                    .desired_width(fields::FIELD_WIDTH),
            );
            new.2 = (!note.is_empty()).then_some(note);
            if ui.button("Add entry").clicked() {
                let date = new.0.clone().unwrap_or_else(today);
                let r = lib
                    .collection_mut()
                    .and_then(|c| c.add_maintenance(&view.id, &date, new.1.as_deref(), new.2.as_deref()));
                if self.report(r).is_some() {
                    *new = Default::default();
                }
            }
        });
    }

    fn pictures(&mut self, ui: &mut egui::Ui, lib: &mut Library, owner: Selected, photos: &[PhotoInfo]) {
        ui.horizontal(|ui| {
            if ui.button("Add pictures…").clicked() {
                self.pending = Some(Pending::AddPhotos(owner.clone()));
            }
            ui.label(weak(
                "or drop them on the window. Agents can add pictures from the web.",
            ));
        });
        ui.add_space(6.0);
        let mut action: Option<(String, Option<String>, bool, bool)> = None;
        for (n, p) in photos.iter().enumerate() {
            if let Some(img) = self.photo(lib, &p.id) {
                let width = ui.available_width().min(420.0);
                ui.add(
                    egui::Image::from_bytes(img.0, img.1)
                        .max_width(width)
                        .max_height(280.0)
                        .corner_radius(4.0),
                );
            }
            ui.horizontal(|ui| {
                let id = Id::unique(("caption", &p.id));
                let mut caption = ui
                    .data(|d| d.get_temp::<String>(id))
                    .unwrap_or_else(|| p.caption.clone().unwrap_or_default());
                let r = ui.add(
                    egui::TextEdit::singleline(&mut caption)
                        .hint_text("Caption")
                        .desired_width(220.0),
                );
                if r.lost_focus() && caption != p.caption.clone().unwrap_or_default() {
                    action = Some((p.id.clone(), Some(caption.clone()), false, false));
                }
                if r.has_focus() {
                    ui.data_mut(|d| d.insert_temp(id, caption));
                } else {
                    ui.data_mut(|d| d.remove::<String>(id));
                }
                if n == 0 {
                    ui.label(weak("main"));
                } else if ui.small_button("Make main").clicked() {
                    action = Some((p.id.clone(), None, true, false));
                }
                if ui.small_button("Delete").clicked() {
                    action = Some((p.id.clone(), None, false, true));
                }
            });
            let mut info = format!("{} · {} kB", p.mime, p.bytes / 1024);
            if let Some(s) = &p.source {
                info.push_str(&format!(" · {s}"));
            }
            ui.label(weak(info).size(11.0));
            ui.add_space(8.0);
        }
        if let Some((pid, caption, main, delete)) = action {
            let r = lib.collection_mut().and_then(|c| {
                if delete {
                    c.delete_photo(&pid)
                } else {
                    c.update_photo(&pid, caption.as_deref(), main)
                }
            });
            self.report(r);
        }
    }

    // --- Sets -------------------------------------------------------------------

    fn set_editor(&mut self, ui: &mut egui::Ui, lib: &mut Library, ed: &mut EditorState) {
        let Some(view) = ed.set.clone() else { return };
        let id = view.id.clone();
        ui.horizontal(|ui| {
            if let Some(p) = view.photos.first().and_then(|p| self.photo(lib, &p.id)) {
                ui.add(egui::Image::from_bytes(p.0, p.1).fit_to_exact_size(egui::vec2(120.0, 72.0)));
            }
            ui.vertical(|ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut ed.set_draft.name)
                        .font(egui::TextStyle::Heading)
                        .desired_width(f32::INFINITY),
                );
                if std::mem::take(&mut ed.focus_name) {
                    r.request_focus();
                }
                let mut facts = vec![format!("{} vehicles", view.members.len())];
                if view.length_mm > 0.0 {
                    let unknown = if view.unknown_lengths > 0 {
                        format!(" (+{} unknown)", view.unknown_lengths)
                    } else {
                        String::new()
                    };
                    facts.push(format!("{:.0} mm{unknown}", view.length_mm));
                }
                if view.weight_g > 0.0 {
                    facts.push(format!("{:.0} g", view.weight_g));
                }
                if let Some(v) = view.max_speed_kmh {
                    facts.push(format!("top {v:.0} km/h"));
                }
                ui.label(weak(facts.join(" · ")));
            });
        });
        ui.add_space(4.0);
        self.save_bar(ui, ed, lib);
        ui.separator();
        if !view.undetectable.is_empty() {
            ui.label(
                RichText::new(format!("Not detectable: {}", view.undetectable.join(", ")))
                    .color(theme::warn()),
            )
            .on_hover_text(
                "Occupancy detection can't see these; put a detectable vehicle at the end of the train.",
            );
        }
        if view.members.iter().any(|m| m.kind.is_powered()) && view.powered == 0 {
            ui.label(RichText::new("No locomotive or powered unit").color(theme::warn()));
        }

        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.label(RichText::new("Vehicles, front to back").strong());
            let d = &mut ed.set_draft;
            let names: std::collections::HashMap<&str, &ItemSummary> =
                ed.stock.iter().map(|s| (s.id.as_str(), s)).collect();
            let mut action: Option<(usize, i32)> = None;
            egui::Grid::new("members")
                .num_columns(4)
                .spacing([6.0, 4.0])
                .striped(true)
                .show(ui, |ui| {
                    let n = d.members.len();
                    for (i, m) in d.members.iter_mut().enumerate() {
                        ui.label(weak(format!("{}", i + 1)));
                        let s = names.get(m.item.as_str());
                        let label = s.map_or(m.item.clone(), |s| s.name.clone());
                        ui.label(label);
                        ui.toggle_value(&mut m.reversed, "⇄")
                            .on_hover_text("Runs reversed (facing backwards)");
                        ui.horizontal(|ui| {
                            if ui.add_enabled(i > 0, egui::Button::new("↑").small()).clicked() {
                                action = Some((i, -1));
                            }
                            if ui
                                .add_enabled(i + 1 < n, egui::Button::new("↓").small())
                                .clicked()
                            {
                                action = Some((i, 1));
                            }
                            if ui
                                .small_button("✕")
                                .on_hover_text("Take out of the set")
                                .clicked()
                            {
                                action = Some((i, 0));
                            }
                        });
                        ui.end_row();
                    }
                });
            match action {
                Some((i, 0)) => {
                    d.members.remove(i);
                }
                Some((i, dir)) => {
                    let j = (i as i32 + dir) as usize;
                    d.members.swap(i, j);
                }
                None => {}
            }
            ui.add_space(4.0);
            egui::ComboBox::from_id_salt(("add_member", &id))
                .selected_text("Add a vehicle…")
                .width(fields::FIELD_WIDTH)
                .height(400.0)
                .show_ui(ui, |ui| {
                    for s in &ed.stock {
                        let mut text = s.name.clone();
                        if let Some(c) = &s.class {
                            text.push_str(&format!("  ({c})"));
                        }
                        if ui.selectable_label(false, text).clicked() {
                            d.members.push(MemberInput {
                                item: s.id.clone(),
                                reversed: false,
                            });
                        }
                    }
                });
            ui.add_space(10.0);
            let f = &mut d.fields;
            form(ui, "set", |ui| {
                row(
                    ui,
                    "Kind",
                    "A boxed set is bought as one article; a formation is put together",
                    |ui| {
                        fields::choice(
                            ui,
                            salt(&id, "kind"),
                            &mut f.kind,
                            SetKind::ALL,
                            SetKind::label,
                            150.0,
                        )
                    },
                );
                row(ui, "Manufacturer", "", |ui| fields::text(ui, &mut f.manufacturer));
                row(ui, "Article", "", |ui| fields::text(ui, &mut f.article_number));
                row(ui, "Bought", "YYYY-MM-DD", |ui| {
                    fields::text_with_hint(ui, &mut f.purchase_date, "YYYY-MM-DD")
                });
                row(ui, "Shop", "", |ui| fields::text(ui, &mut f.shop));
                row(ui, "Price", "For a boxed set: what the whole set cost", |ui| {
                    fields::number(ui, salt(&id, "price"), &mut f.price, "")
                });
                row(ui, "Value", "", |ui| {
                    fields::number(ui, salt(&id, "value"), &mut f.estimated_value, "")
                });
                row(ui, "Currency", "", |ui| {
                    fields::suggest(
                        ui,
                        salt(&id, "cur"),
                        &mut f.currency,
                        &["EUR", "USD", "GBP", "CHF"],
                    )
                });
                row(ui, "Condition", "", |ui| fields::text(ui, &mut f.condition));
                row(ui, "Original box", "", |ui| {
                    fields::yes_no(ui, salt(&id, "box"), &mut f.original_box)
                });
                row(ui, "Stored at", "", |ui| fields::text(ui, &mut f.storage));
                row(ui, "Notes", "", |ui| fields::multiline(ui, &mut f.notes));
            });
            if let (Some(p), Some(cur)) = (f.price, &f.currency) {
                ui.label(weak(format!("Paid {}", money(p, cur))));
            }
            ui.add_space(10.0);
            ui.label(RichText::new("Pictures").strong());
            self.pictures(ui, lib, Selected::Set(id.clone()), &view.photos);
        });
    }
}

/// Write an item's draft: its fields, driving settings and decoders.
fn save_item(c: &mut Collection, id: &str, base: &ItemDraft, d: &ItemDraft) -> railcraft_roster::Result<()> {
    let tags: Vec<String> = d
        .tags
        .split(',')
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
        .collect();
    let input = ItemInput {
        name: Some(d.name.clone()),
        kind: d.kind,
        fields: d.fields.clone(),
        epochs: Some(d.epochs.clone()),
        tags: Some(tags),
        clear: d.fields.unset(),
    };
    c.update_item(id, &input)?;
    if d.driving != base.driving {
        c.update_driving(id, &d.driving, &d.driving.unset())?;
    }
    for dec in &d.decoders {
        if base.decoders.iter().any(|b| b == dec) {
            continue;
        }
        let input = DecoderInput {
            fields: dec.fields.clone(),
            protocols: Some(dec.protocols.clone()),
            functions: Some(dec.functions.clone()),
            cvs: Some(dec.cvs.clone()),
            clear: dec.fields.unset(),
        };
        c.update_decoder(&dec.id, &input)?;
    }
    Ok(())
}

fn decoder_title(d: &DecoderView) -> String {
    let f = &d.fields;
    let mut parts = vec![f.purpose.map_or("Decoder", |p| p.label()).to_owned()];
    if let Some(a) = f.dcc_address {
        parts.push(format!("DCC {a}"));
    }
    if let Some(a) = f.mm_address {
        parts.push(format!("MM {a}"));
    }
    if f.mfx_uid.is_some() {
        parts.push("mfx".into());
    }
    if let Some(a) = f.sx_address {
        parts.push(format!("SX {a}"));
    }
    parts.join(" · ")
}

fn epochs(ui: &mut egui::Ui, epochs: &mut Vec<String>) {
    ui.horizontal_wrapped(|ui| {
        ui.set_max_width(fields::FIELD_WIDTH + 40.0);
        ui.spacing_mut().item_spacing.x = 3.0;
        // The main epochs; the sub-periods from the menu.
        for &e in ["I", "II", "III", "IV", "V", "VI"].iter() {
            let mut on = epochs.iter().any(|x| x == e);
            if ui.toggle_value(&mut on, e).changed() {
                if on {
                    epochs.push(e.to_owned());
                } else {
                    epochs.retain(|x| x != e);
                }
            }
        }
        for e in epochs.clone() {
            if !["I", "II", "III", "IV", "V", "VI"].contains(&e.as_str()) {
                let mut on = true;
                if ui.toggle_value(&mut on, &e).changed() && !on {
                    epochs.retain(|x| *x != e);
                }
            }
        }
        ui.menu_button("…", |ui| {
            for &e in NEM_EPOCHS {
                if e.len() > 1 && e.chars().last().is_some_and(|c| c.is_lowercase()) {
                    let on = epochs.iter().any(|x| x == e);
                    if ui.selectable_label(on, e).clicked() {
                        if on {
                            epochs.retain(|x| x != e);
                        } else {
                            epochs.push(e.to_owned());
                        }
                    }
                }
            }
        })
        .response
        .on_hover_text("Sub-periods: IIIa, IVb, Vd…");
    });
    epochs.sort_by_key(|e| NEM_EPOCHS.iter().position(|x| x == e).unwrap_or(usize::MAX));
    epochs.dedup();
}

fn functions(ui: &mut egui::Ui, did: &str, list: &mut Vec<Function>) {
    ui.label(RichText::new("Functions").strong())
        .on_hover_text("The role tells automation what a function does, whatever its F-number");
    let mut delete = None;
    egui::Grid::new(("functions", did))
        .num_columns(5)
        .spacing([6.0, 3.0])
        .show(ui, |ui| {
            for (i, f) in list.iter_mut().enumerate() {
                ui.add(egui::DragValue::new(&mut f.number).range(0..=68).prefix("F"));
                ui.add(
                    egui::TextEdit::singleline(&mut f.label)
                        .hint_text("Label")
                        .desired_width(110.0),
                );
                egui::ComboBox::from_id_salt(("role", did, i))
                    .selected_text(f.role.label())
                    .width(110.0)
                    .height(360.0)
                    .show_ui(ui, |ui| {
                        for &r in FunctionRole::ALL {
                            ui.selectable_value(&mut f.role, r, r.label());
                        }
                    });
                egui::ComboBox::from_id_salt(("behaviour", did, i))
                    .selected_text(f.behaviour.label())
                    .width(80.0)
                    .show_ui(ui, |ui| {
                        for &b in FunctionBehaviour::ALL {
                            ui.selectable_value(&mut f.behaviour, b, b.label());
                        }
                    });
                if ui.small_button("✕").clicked() {
                    delete = Some(i);
                }
                ui.end_row();
            }
        });
    if let Some(i) = delete {
        list.remove(i);
    }
    if ui.small_button("Add function").clicked() {
        let next = (0..=68)
            .find(|n| !list.iter().any(|f| f.number == *n))
            .unwrap_or(68);
        list.push(Function {
            number: next,
            label: String::new(),
            role: if next == 0 {
                FunctionRole::Headlights
            } else {
                FunctionRole::Other
            },
            behaviour: FunctionBehaviour::Toggle,
            duration_ms: None,
            icon: None,
        });
    }
}

fn cvs(ui: &mut egui::Ui, did: &str, list: &mut Vec<CvValue>) {
    egui::CollapsingHeader::new(format!("CVs ({})", list.len()))
        .id_salt(("cvs", did))
        .show(ui, |ui| {
            let mut delete = None;
            egui::Grid::new(("cvgrid", did))
                .num_columns(4)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    for (i, cv) in list.iter_mut().enumerate() {
                        ui.add(egui::DragValue::new(&mut cv.cv).range(1..=1024).prefix("CV"));
                        ui.add(egui::DragValue::new(&mut cv.value).range(0..=255));
                        let mut note = cv.note.clone().unwrap_or_default();
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut note)
                                    .hint_text("Note")
                                    .desired_width(140.0),
                            )
                            .changed()
                        {
                            cv.note = (!note.is_empty()).then_some(note);
                        }
                        if ui.small_button("✕").clicked() {
                            delete = Some(i);
                        }
                        ui.end_row();
                    }
                });
            if let Some(i) = delete {
                list.remove(i);
            }
            if ui.small_button("Add CV").clicked() {
                list.push(CvValue {
                    cv: 1,
                    index_high: 0,
                    index_low: 0,
                    value: 0,
                    note: None,
                });
            }
        });
}

fn driving(ui: &mut egui::Ui, id: &str, d: &mut DrivingFields, view: &ItemView) {
    ui.label(weak("How the controller drives it. Speeds are scale km/h."));
    ui.add_space(4.0);
    form(ui, "driving", |ui| {
        row(ui, "Top speed", "The fastest the controller lets it go", |ui| {
            fields::number(ui, salt(id, "vmax"), &mut d.max_speed_kmh, "km/h")
        });
        row(ui, "Cruise", "Normal running on the main line", |ui| {
            fields::number(ui, salt(id, "vcruise"), &mut d.cruise_kmh, "km/h")
        });
        row(ui, "Slow", "Approaching a stop", |ui| {
            fields::number(ui, salt(id, "vslow"), &mut d.slow_kmh, "km/h")
        });
        row(ui, "Shunting", "", |ui| {
            fields::number(ui, salt(id, "vshunt"), &mut d.shunt_kmh, "km/h")
        });
        row(ui, "Creep", "The last bit before stopping exactly", |ui| {
            fields::number(ui, salt(id, "vcreep"), &mut d.creep_kmh, "km/h")
        });
        row(ui, "Acceleration", "From stop to top speed", |ui| {
            fields::number(ui, salt(id, "acc"), &mut d.acceleration_s, "s")
        });
        row(ui, "Braking", "From top speed to stop", |ui| {
            fields::number(ui, salt(id, "brk"), &mut d.braking_s, "s")
        });
        row(ui, "Brake distance", "On the model, from cruise speed", |ui| {
            fields::number(ui, salt(id, "bd"), &mut d.brake_distance_mm, "mm")
        });
        row(ui, "Can push", "May run with cars in front of it", |ui| {
            fields::yes_no(ui, salt(id, "push"), &mut d.can_push)
        });
        row(ui, "Max. cars", "", |ui| {
            fields::integer(ui, salt(id, "maxcars"), &mut d.max_cars, "")
        });
        row(ui, "Max. train weight", "", |ui| {
            fields::number(ui, salt(id, "maxw"), &mut d.max_train_weight_g, "g")
        });
        row(ui, "Forward is cab 1", "Decoder forward is the cab 1 end", |ui| {
            fields::yes_no(ui, salt(id, "fwd"), &mut d.forward_is_cab)
        });
    });
    ui.add_space(8.0);
    if view.speed_profile.is_empty() {
        ui.label(weak(
            "No speed measurements yet. The controller will measure these on the layout.",
        ));
    } else {
        ui.label(RichText::new("Measured speeds").strong());
        egui::Grid::new("profile").num_columns(3).show(ui, |ui| {
            for s in &view.speed_profile {
                ui.label(weak(s.direction.label()));
                ui.label(format!("step {}", s.step));
                ui.label(format!("{:.1} mm/s", s.speed_mm_s));
                ui.end_row();
            }
        });
    }
    if view.running_minutes > 0.0 {
        ui.label(weak(format!(
            "Ran {:.0} minutes, {:.1} m",
            view.running_minutes,
            view.running_distance_mm / 1000.0
        )));
    }
}

/// Today as YYYY-MM-DD (UTC).
fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let days = secs.div_euclid(86_400);
    // Civil from days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn today_is_a_date() {
        let t = super::today();
        assert_eq!(t.len(), 10);
        assert!(t.starts_with("20"));
    }
}
