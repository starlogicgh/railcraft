//! RailCraft Trains: the train library.
//!
//! Keeps a collection (one SQLite file) of locomotives, cars, sets,
//! buildings and accessories. Agents work on the same collection through
//! the built-in MCP server (port 7421).

mod editor;
mod fields;

use eframe::egui::{self, Margin, RichText, Sense};
use egui_extras::{Column, TableBuilder};
use fields::{money, weak};
use railcraft_mcp::{TRAINS_PORT, TrainsServer, serve_http};
use railcraft_roster::{
    ItemFilter, ItemKind, ItemSummary, Library, PhotoOwner, RosterError, SetSummary, SharedLibrary, Status,
};
use railcraft_ui::theme;
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("RailCraft Trains")
            .with_inner_size([1280.0, 820.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "RailCraft Trains",
        options,
        Box::new(|cc| Ok(Box::new(TrainsApp::new(cc)))),
    )
}

#[derive(Debug, Clone)]
enum McpStatus {
    Starting,
    Running(SocketAddr),
    Failed(String),
    Disabled,
}

/// Dialogs run after the frame, outside the library lock: agents must not
/// wait on a file dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pending {
    NewCollection,
    OpenCollection,
    AddPhotos(Selected),
    PhotoFiles(Selected, Vec<PathBuf>),
}

/// What the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shelf {
    All,
    Kind(ItemKind),
    Sets,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selected {
    Item(String),
    Set(String),
}

pub struct TrainsApp {
    lib: SharedLibrary,
    mcp: Arc<Mutex<McpStatus>>,
    shelf: Shelf,
    search: String,
    status: Option<Status>,
    selected: Option<Selected>,
    items: Vec<ItemSummary>,
    sets: Vec<SetSummary>,
    /// (revision, filter) the lists were read at.
    listed: Option<(u64, String)>,
    pub(crate) editor: editor::EditorState,
    /// Picture bytes by photo id, for showing them.
    photos: HashMap<String, (String, egui::load::Bytes)>,
    message: Option<(String, bool)>,
    pending: Option<Pending>,
    confirm_delete: Option<Selected>,
}

impl TrainsApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let lib = Library::new().shared();
        let mut app = Self {
            lib: lib.clone(),
            mcp: Arc::new(Mutex::new(McpStatus::Starting)),
            shelf: Shelf::All,
            search: String::new(),
            status: None,
            selected: None,
            items: Vec::new(),
            sets: Vec::new(),
            listed: None,
            editor: editor::EditorState::default(),
            photos: HashMap::new(),
            message: None,
            pending: None,
            confirm_delete: None,
        };
        // A file given on the command line, else the last one used.
        let start = std::env::args()
            .nth(1)
            .map(PathBuf::from)
            .or_else(last_collection);
        if let Some(path) = start.filter(|p| p.is_file()) {
            let r = app.lock().open(&path);
            app.report(r);
        }
        start_mcp_server(lib, cc.egui_ctx.clone(), app.mcp.clone());
        app
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Library> {
        self.lib.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn report<T>(&mut self, result: Result<T, RosterError>) -> Option<T> {
        match result {
            Ok(v) => Some(v),
            Err(e) => {
                self.message = Some((e.to_string(), true));
                None
            }
        }
    }

    pub(crate) fn note(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), false));
    }

    /// The bytes of a photo for an image widget, read once.
    pub(crate) fn photo(&mut self, lib: &Library, id: &str) -> Option<(String, egui::load::Bytes)> {
        if let Some(p) = self.photos.get(id) {
            return Some(p.clone());
        }
        let (mime, data) = lib.collection().ok()?.photo_data(id).ok()?;
        let ext = mime.rsplit('/').next().unwrap_or("png");
        let entry = (
            format!("bytes://photo/{id}.{ext}"),
            egui::load::Bytes::Shared(Arc::from(data.into_boxed_slice())),
        );
        self.photos.insert(id.to_owned(), entry.clone());
        Some(entry)
    }

    fn filter(&self) -> ItemFilter {
        ItemFilter {
            kind: match self.shelf {
                Shelf::Kind(k) => Some(k),
                _ => None,
            },
            status: self.status,
            text: (!self.search.trim().is_empty()).then(|| self.search.clone()),
            ..Default::default()
        }
    }

    /// Re-read the lists when the collection or the filter changed.
    fn refresh(&mut self, lib: &Library) {
        let Ok(c) = lib.collection() else {
            self.items.clear();
            self.sets.clear();
            self.listed = None;
            return;
        };
        let filter = self.filter();
        let key = (c.revision(), format!("{filter:?}{:?}", self.shelf));
        if self.listed.as_ref() == Some(&key) {
            return;
        }
        match c.list_items(&filter) {
            Ok(items) => self.items = items,
            Err(e) => self.message = Some((e.to_string(), true)),
        }
        let words: Vec<String> = self.search.split_whitespace().map(str::to_lowercase).collect();
        match c.list_sets() {
            Ok(sets) => {
                self.sets = sets
                    .into_iter()
                    .filter(|s| words.iter().all(|w| s.name.to_lowercase().contains(w)))
                    .collect()
            }
            Err(e) => self.message = Some((e.to_string(), true)),
        }
        self.listed = Some(key);
        // Something deleted elsewhere is no longer selected.
        let gone = match &self.selected {
            Some(Selected::Item(id)) => c.item(id).is_err(),
            Some(Selected::Set(id)) => c.set(id).is_err(),
            None => false,
        };
        if gone {
            self.selected = None;
        }
    }

    // --- Bars -------------------------------------------------------------------

    fn menu_bar(&mut self, ui: &mut egui::Ui, lib: &mut Library) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("New collection…").clicked() {
                    self.pending = Some(Pending::NewCollection);
                }
                if ui.button("Open collection…").clicked() {
                    self.pending = Some(Pending::OpenCollection);
                }
                ui.separator();
                if ui
                    .add_enabled(lib.is_open(), egui::Button::new("Close"))
                    .clicked()
                {
                    lib.close();
                    self.selected = None;
                    self.listed = None;
                }
            });
            ui.add_enabled_ui(lib.is_open(), |ui| {
                ui.menu_button("Add", |ui| {
                    for &kind in ItemKind::ALL {
                        if ui.button(kind.label()).clicked() {
                            self.new_item(lib, kind);
                        }
                    }
                    ui.separator();
                    if ui.button("Train set").clicked() {
                        self.new_set(lib);
                    }
                });
                ui.menu_button("Edit", |ui| {
                    let has = self.selected.is_some();
                    if ui
                        .add_enabled(
                            matches!(self.selected, Some(Selected::Item(_))),
                            egui::Button::new("Duplicate"),
                        )
                        .clicked()
                        && let Some(Selected::Item(id)) = self.selected.clone()
                    {
                        let r = lib.collection_mut().and_then(|c| c.duplicate_item(&id, None));
                        if let Some(copy) = self.report(r) {
                            self.selected = Some(Selected::Item(copy.id));
                        }
                    }
                    if ui.add_enabled(has, egui::Button::new("Delete…")).clicked() {
                        self.confirm_delete = self.selected.clone();
                    }
                });
            });
            ui.menu_button("View", |ui| {
                ui.menu_button("Theme", theme::menu);
            });
        });
    }

    fn options_bar(&mut self, ui: &mut egui::Ui, lib: &Library) {
        ui.horizontal_centered(|ui| {
            let shelves = [
                (Shelf::All, "Everything"),
                (Shelf::Kind(ItemKind::Locomotive), "Locomotives"),
                (Shelf::Kind(ItemKind::PoweredUnit), "Powered units"),
                (Shelf::Kind(ItemKind::Car), "Cars"),
                (Shelf::Sets, "Sets"),
                (Shelf::Kind(ItemKind::Building), "Buildings"),
                (Shelf::Kind(ItemKind::Signal), "Signals"),
                (Shelf::Kind(ItemKind::Accessory), "Accessories"),
                (Shelf::Kind(ItemKind::Decoder), "Decoders"),
                (Shelf::Kind(ItemKind::Other), "Other"),
            ];
            let counts = lib.collection().and_then(|c| c.info()).ok();
            for (shelf, label) in shelves {
                let n = match (shelf, &counts) {
                    (_, None) => 0,
                    (Shelf::All, Some(i)) => i.items,
                    (Shelf::Sets, Some(i)) => i.sets,
                    (Shelf::Kind(k), Some(i)) => {
                        i.by_kind.iter().find(|c| c.kind == k).map_or(0, |c| c.count)
                    }
                };
                if n == 0 && !matches!(shelf, Shelf::All | Shelf::Sets) && self.shelf != shelf {
                    continue;
                }
                let text = if n > 0 {
                    format!("{label} {n}")
                } else {
                    label.to_owned()
                };
                ui.selectable_value(&mut self.shelf, shelf, text);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Search name, operator, class, number, article…")
                        .desired_width(260.0),
                );
                if self.shelf != Shelf::Sets {
                    egui::ComboBox::from_id_salt("status_filter")
                        .selected_text(self.status.map_or("Any status", Status::label))
                        .width(100.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.status, None, "Any status");
                            for &s in Status::ALL {
                                ui.selectable_value(&mut self.status, Some(s), s.label());
                            }
                        });
                }
            });
        });
    }

    fn status_bar(&self, ui: &mut egui::Ui, lib: &Library) {
        ui.horizontal_centered(|ui| {
            let small = |s: String| RichText::new(s).color(theme::text_weak()).size(11.5);
            match lib.collection().and_then(|c| c.info()) {
                Ok(info) => {
                    ui.label(small(info.name.clone())).on_hover_text(&info.path);
                    ui.separator();
                    ui.label(small(format!("{} items · {} sets", info.items, info.sets)));
                    for v in &info.value {
                        ui.separator();
                        let text = if (v.estimated - v.paid).abs() < 0.005 {
                            format!("worth {}", money(v.estimated, &v.currency))
                        } else {
                            format!(
                                "paid {} · worth {}",
                                money(v.paid, &v.currency),
                                money(v.estimated, &v.currency)
                            )
                        };
                        ui.label(small(text)).on_hover_text(format!(
                            "{} owned items and sets with a price or value (estimated value, else the price)",
                            v.counted
                        ));
                    }
                }
                Err(_) => {
                    ui.label(small("No collection open".into()));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let status = self.mcp.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let (dot, text, tip) = match status {
                    McpStatus::Starting => (theme::text_weak(), "MCP starting".to_owned(), String::new()),
                    McpStatus::Running(a) => (
                        theme::ok(),
                        format!("MCP :{}", a.port()),
                        format!("Agents connect to http://{a}/mcp"),
                    ),
                    McpStatus::Failed(e) => (theme::error(), "MCP off".to_owned(), e),
                    McpStatus::Disabled => (
                        theme::text_weak(),
                        "MCP off".to_owned(),
                        "RAILCRAFT_TRAINS_MCP_PORT=off".into(),
                    ),
                };
                let r = ui.label(small(text));
                if !tip.is_empty() {
                    r.on_hover_text(tip);
                }
                ui.label(RichText::new("●").color(dot).size(10.0));
                if let Some((m, error)) = &self.message {
                    ui.separator();
                    ui.label(
                        RichText::new(m)
                            .color(if *error { theme::error() } else { theme::text() })
                            .size(11.5),
                    );
                }
            });
        });
    }

    // --- The list ---------------------------------------------------------------

    fn welcome(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.3);
            ui.label(RichText::new("RailCraft Trains").size(20.0).strong());
            ui.add_space(6.0);
            ui.label(weak(
                "Your locomotives, cars, train sets, buildings and accessories, in one collection file.",
            ));
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 290.0).max(0.0) / 2.0);
                if ui.button("New collection…").clicked() {
                    self.pending = Some(Pending::NewCollection);
                }
                if ui.button("Open collection…").clicked() {
                    self.pending = Some(Pending::OpenCollection);
                }
            });
        });
    }

    fn list(&mut self, ui: &mut egui::Ui, lib: &mut Library) {
        if self.shelf == Shelf::Sets {
            return self.set_list(ui, lib);
        }
        if self.items.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                let filtered = !self.search.trim().is_empty() || self.status.is_some();
                ui.label(weak(if filtered {
                    "Nothing matches."
                } else {
                    "Nothing here yet. Add something with the Add menu, or ask an agent to."
                }));
                if !filtered && let Shelf::Kind(k) = self.shelf {
                    ui.add_space(6.0);
                    if ui.button(format!("Add {}", k.label().to_lowercase())).clicked() {
                        self.new_item(lib, k);
                    }
                }
            });
            return;
        }
        let items = self.items.clone();
        let mut clicked = None;
        TableBuilder::new(ui)
            .striped(true)
            .sense(Sense::click())
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(52.0))
            .column(Column::initial(200.0).at_least(120.0).clip(true))
            .column(Column::initial(90.0).clip(true))
            .column(Column::initial(150.0).clip(true))
            .column(Column::initial(110.0).clip(true))
            .column(Column::initial(70.0).clip(true))
            .column(Column::initial(90.0).clip(true))
            .column(Column::remainder().at_least(80.0).clip(true))
            .header(20.0, |mut h| {
                for title in [
                    "",
                    "Name",
                    "Kind",
                    "Prototype",
                    "Article",
                    "Epoch",
                    "Address",
                    "Value",
                ] {
                    h.col(|ui| {
                        ui.label(weak(title));
                    });
                }
            })
            .body(|body| {
                body.rows(38.0, items.len(), |mut row| {
                    let s = &items[row.index()];
                    row.set_selected(self.selected == Some(Selected::Item(s.id.clone())));
                    row.col(|ui| {
                        if let Some(p) = s.photo.as_deref().and_then(|p| self.photo(lib, p)) {
                            ui.add(
                                egui::Image::from_bytes(p.0, p.1)
                                    .fit_to_exact_size(egui::vec2(48.0, 32.0))
                                    .maintain_aspect_ratio(true),
                            );
                        }
                    });
                    row.col(|ui| {
                        ui.label(RichText::new(&s.name).color(theme::text()));
                    });
                    row.col(|ui| {
                        let kind = s.category.clone().unwrap_or_else(|| s.kind.label().to_owned());
                        ui.label(weak(kind));
                    });
                    row.col(|ui| {
                        let proto: Vec<&str> = [
                            s.operator.as_deref(),
                            s.class.as_deref(),
                            s.road_number.as_deref(),
                        ]
                        .into_iter()
                        .flatten()
                        .collect();
                        ui.label(proto.join(" "));
                    });
                    row.col(|ui| {
                        let a: Vec<&str> = [s.manufacturer.as_deref(), s.article_number.as_deref()]
                            .into_iter()
                            .flatten()
                            .collect();
                        ui.label(weak(a.join(" ")));
                    });
                    row.col(|ui| {
                        ui.label(s.epochs.join(", "));
                    });
                    row.col(|ui| {
                        ui.label(weak(s.addresses.join(", ")));
                    });
                    row.col(|ui| {
                        if let Some(v) = s.value {
                            ui.label(weak(money(v, s.currency.as_deref().unwrap_or(""))));
                        }
                    });
                    if row.response().clicked() {
                        clicked = Some(s.id.clone());
                    }
                });
            });
        if let Some(id) = clicked {
            self.selected = Some(Selected::Item(id));
        }
    }

    fn set_list(&mut self, ui: &mut egui::Ui, lib: &mut Library) {
        if self.sets.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                ui.label(weak(
                    "No train sets yet. A set is a boxed set you bought, or a formation you put together.",
                ));
                ui.add_space(6.0);
                if ui.button("New set").clicked() {
                    self.new_set(lib);
                }
            });
            return;
        }
        let sets = self.sets.clone();
        let mut clicked = None;
        TableBuilder::new(ui)
            .striped(true)
            .sense(Sense::click())
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(52.0))
            .column(Column::initial(260.0).clip(true))
            .column(Column::initial(110.0))
            .column(Column::initial(90.0))
            .column(Column::remainder())
            .header(20.0, |mut h| {
                for title in ["", "Name", "Kind", "Vehicles", "Length"] {
                    h.col(|ui| {
                        ui.label(weak(title));
                    });
                }
            })
            .body(|body| {
                body.rows(38.0, sets.len(), |mut row| {
                    let s = &sets[row.index()];
                    row.set_selected(self.selected == Some(Selected::Set(s.id.clone())));
                    row.col(|ui| {
                        if let Some(p) = s.photo.as_deref().and_then(|p| self.photo(lib, p)) {
                            ui.add(
                                egui::Image::from_bytes(p.0, p.1).fit_to_exact_size(egui::vec2(48.0, 32.0)),
                            );
                        }
                    });
                    row.col(|ui| {
                        ui.label(&s.name);
                    });
                    row.col(|ui| {
                        ui.label(weak(s.kind.map_or("", |k| k.label())));
                    });
                    row.col(|ui| {
                        ui.label(s.vehicles.to_string());
                    });
                    row.col(|ui| {
                        if s.length_mm > 0.0 {
                            ui.label(weak(format!("{:.0} mm", s.length_mm)));
                        }
                    });
                    if row.response().clicked() {
                        clicked = Some(s.id.clone());
                    }
                });
            });
        if let Some(id) = clicked {
            self.selected = Some(Selected::Set(id));
        }
    }

    // --- Actions ----------------------------------------------------------------

    /// Add an item with a free "New …" name and select it.
    fn new_item(&mut self, lib: &mut Library, kind: ItemKind) {
        let Ok(c) = lib.collection_mut() else { return };
        let base = format!("New {}", kind.label().to_lowercase());
        let mut name = base.clone();
        for n in 2.. {
            if c.find_item(&name).is_err() {
                break;
            }
            name = format!("{base} {n}");
        }
        let input = railcraft_roster::ItemInput {
            name: Some(name),
            kind: Some(kind),
            ..Default::default()
        };
        let r = c.add_item(&input, None);
        if let Some(item) = self.report(r) {
            if self.shelf != Shelf::All {
                self.shelf = Shelf::Kind(kind);
            }
            self.selected = Some(Selected::Item(item.id));
            self.editor.focus_name = true;
        }
    }

    fn new_set(&mut self, lib: &mut Library) {
        let Ok(c) = lib.collection_mut() else { return };
        let mut name = "New set".to_owned();
        for n in 2.. {
            if c.find_set(&name).is_err() {
                break;
            }
            name = format!("New set {n}");
        }
        let input = railcraft_roster::SetInput {
            name: Some(name),
            ..Default::default()
        };
        let r = c.add_set(&input);
        if let Some(set) = self.report(r) {
            self.shelf = Shelf::Sets;
            self.selected = Some(Selected::Set(set.id));
            self.editor.focus_name = true;
        }
    }

    fn delete_dialog(&mut self, ctx: &egui::Context, lib: &mut Library) {
        let Some(target) = self.confirm_delete.clone() else {
            return;
        };
        let Ok(c) = lib.collection_mut() else {
            self.confirm_delete = None;
            return;
        };
        let (name, what) = match &target {
            Selected::Item(id) => (c.item(id).map(|i| i.name).unwrap_or_default(), "item"),
            Selected::Set(id) => (c.set(id).map(|s| s.name).unwrap_or_default(), "set"),
        };
        let mut open = true;
        let mut decided = None;
        egui::Window::new(format!("Delete {what}"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(format!("Delete \"{name}\"?"));
                ui.label(weak(match target {
                    Selected::Item(_) => {
                        "Its decoders, photos and history go too; it leaves its sets. This can't be undone."
                    }
                    Selected::Set(_) => "Its vehicles stay in the collection. This can't be undone.",
                }));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("Delete").color(theme::error())).clicked() {
                        decided = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        decided = Some(false);
                    }
                });
            });
        if decided == Some(true) {
            let r = match &target {
                Selected::Item(id) => c.delete_items(std::slice::from_ref(id)),
                Selected::Set(id) => c.delete_sets(std::slice::from_ref(id)),
            };
            if self.report(r).is_some() {
                self.selected = None;
                self.note(format!("Deleted \"{name}\"."));
            }
        }
        if decided.is_some() || !open {
            self.confirm_delete = None;
        }
    }

    fn run_pending(&mut self, pending: Pending) {
        let filter =
            |d: rfd::FileDialog| d.add_filter("RailCraft collection", &[railcraft_roster::EXTENSION]);
        match pending {
            Pending::NewCollection => {
                let Some(mut path) = filter(rfd::FileDialog::new())
                    .set_file_name("My trains.sqlite")
                    .save_file()
                else {
                    return;
                };
                if path.extension().is_none() {
                    path.set_extension(railcraft_roster::EXTENSION);
                }
                if path.exists() {
                    // The dialog asked about replacing it; a collection is never overwritten in place.
                    self.message = Some((
                        format!("{} already exists; choose a new name", path.display()),
                        true,
                    ));
                    return;
                }
                let name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("My trains")
                    .to_owned();
                let r = self.lock().create(&path, &name);
                if self.report(r).is_some() {
                    self.opened(&path);
                }
            }
            Pending::OpenCollection => {
                let Some(path) = filter(rfd::FileDialog::new()).pick_file() else {
                    return;
                };
                let r = self.lock().open(&path);
                if self.report(r).is_some() {
                    self.opened(&path);
                }
            }
            Pending::AddPhotos(owner) => {
                let Some(paths) = rfd::FileDialog::new()
                    .add_filter("Pictures", &["jpg", "jpeg", "png", "webp", "gif"])
                    .pick_files()
                else {
                    return;
                };
                self.run_pending(Pending::PhotoFiles(owner, paths));
            }
            Pending::PhotoFiles(owner, paths) => {
                let mut added = 0;
                for path in paths {
                    let data = match std::fs::read(&path) {
                        Ok(d) => d,
                        Err(e) => {
                            self.message = Some((format!("{}: {e}", path.display()), true));
                            continue;
                        }
                    };
                    let source = path.file_name().map(|n| n.to_string_lossy().into_owned());
                    let r = {
                        let mut lib = self.lock();
                        lib.collection_mut().and_then(|c| {
                            let o = match &owner {
                                Selected::Item(id) => PhotoOwner::Item(id),
                                Selected::Set(id) => PhotoOwner::Set(id),
                            };
                            c.add_photo(o, &data, None, source.as_deref())
                        })
                    };
                    if self.report(r).is_some() {
                        added += 1;
                    }
                }
                if added > 0 {
                    self.note(format!("Added {added} picture(s)."));
                }
            }
        }
    }

    fn opened(&mut self, path: &Path) {
        self.selected = None;
        self.listed = None;
        self.photos.clear();
        self.message = None;
        remember_collection(path);
    }
}

impl eframe::App for TrainsApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        theme::sync(&ctx);
        let shared = self.lib.clone();
        let mut lib = shared.lock().unwrap_or_else(|e| e.into_inner());
        // Changes by other programs (the designer, a second window).
        if let Ok(c) = lib.collection_mut() {
            c.poll();
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        self.refresh(&lib);

        // Pictures dropped on the window go to what is selected.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if !dropped.is_empty() {
            match &self.selected {
                Some(sel) => self.pending = Some(Pending::PhotoFiles(sel.clone(), dropped)),
                None => self.note("Select an item or set first, then drop pictures on the window."),
            }
        }

        let line = egui::Stroke::new(1.0, theme::line());
        egui::Panel::top("menubar")
            .frame(theme::bar(theme::chrome(), Margin::symmetric(8, 3)).stroke(line))
            .show_separator_line(false)
            .show(ui, |ui| self.menu_bar(ui, &mut lib));
        if lib.is_open() {
            egui::Panel::top("options")
                .exact_size(32.0)
                .frame(theme::bar(theme::panel(), Margin::symmetric(8, 0)))
                .show(ui, |ui| self.options_bar(ui, &lib));
        }
        egui::Panel::bottom("status")
            .exact_size(22.0)
            .frame(theme::bar(theme::chrome(), Margin::symmetric(8, 0)))
            .show(ui, |ui| self.status_bar(ui, &lib));
        if lib.is_open() && self.selected.is_some() {
            egui::Panel::right("editor")
                .default_size(470.0)
                .size_range(380.0..=760.0)
                .frame(theme::bar(theme::panel(), Margin::same(10)))
                .show(ui, |ui| self.editor(ui, &mut lib));
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(theme::canvas())
                    .inner_margin(Margin::same(6)),
            )
            .show(ui, |ui| {
                if lib.is_open() {
                    self.list(ui, &mut lib);
                } else {
                    self.welcome(ui);
                }
            });
        self.delete_dialog(&ctx, &mut lib);
        drop(lib);
        if let Some(p) = self.pending.take() {
            self.run_pending(p);
        }
    }
}

// --- The last collection, reopened at start --------------------------------------------

fn settings_file() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(PathBuf::from(home).join(".railcraft-trains"))
}

fn last_collection() -> Option<PathBuf> {
    let text = std::fs::read_to_string(settings_file()?).ok()?;
    Some(PathBuf::from(text.trim()))
}

fn remember_collection(path: &Path) {
    if let Some(f) = settings_file() {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        std::fs::write(f, path.display().to_string()).ok();
    }
}

// --- MCP --------------------------------------------------------------------------------

fn start_mcp_server(lib: SharedLibrary, ctx: egui::Context, status: Arc<Mutex<McpStatus>>) {
    let set = {
        let status = status.clone();
        let ctx = ctx.clone();
        move |s: McpStatus| {
            *status.lock().unwrap_or_else(|e| e.into_inner()) = s;
            ctx.request_repaint();
        }
    };
    let port = match std::env::var("RAILCRAFT_TRAINS_MCP_PORT") {
        Ok(v) if v.eq_ignore_ascii_case("off") => return set(McpStatus::Disabled),
        Ok(v) => match v.parse() {
            Ok(p) => p,
            Err(_) => return set(McpStatus::Failed(format!("bad RAILCRAFT_TRAINS_MCP_PORT '{v}'"))),
        },
        Err(_) => TRAINS_PORT,
    };
    let spawned = std::thread::Builder::new()
        .name("mcp-server".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(e) => return set(McpStatus::Failed(e.to_string())),
            };
            let repaint = ctx.clone();
            let server = TrainsServer::new(lib, Some(Arc::new(move || repaint.request_repaint())));
            let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
            let ready = {
                let set = set.clone();
                move |a| set(McpStatus::Running(a))
            };
            if let Err(e) = runtime.block_on(serve_http(server, addr, ready)) {
                set(McpStatus::Failed(e.to_string()));
            }
        });
    if let Err(e) = spawned {
        *status.lock().unwrap_or_else(|e| e.into_inner()) = McpStatus::Failed(e.to_string());
    }
}
