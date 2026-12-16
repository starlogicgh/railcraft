mod canvas;

use eframe::egui;
use railcraft_catalog::{Category, TrackSystem, builtin_systems};
use railcraft_core::{Layout, PieceId, attach_piece, flip_piece, snap::free_connectors};

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("RailCraft")
            .with_inner_size([1280.0, 800.0]),
        ..Default::default()
    };
    eframe::run_native(
        "RailCraft",
        options,
        Box::new(|_cc| Ok(Box::new(RailCraftApp::default()))),
    )
}

struct RailCraftApp {
    systems: Vec<TrackSystem>,
    /// Index into `systems` shown in the palette.
    current_system: usize,
    layout: Layout,
    view: canvas::View,
    selected: Option<PieceId>,
}

impl Default for RailCraftApp {
    fn default() -> Self {
        Self {
            systems: builtin_systems(),
            current_system: 0,
            layout: Layout::new("Untitled"),
            view: canvas::View::default(),
            selected: None,
        }
    }
}

impl RailCraftApp {
    fn system(&self) -> &TrackSystem {
        &self.systems[self.current_system]
    }

    /// Attach a catalog piece to the selected piece's open end, or to the
    /// most recently added open end if the selection has none.
    fn append_piece(&mut self, article: &str) {
        let Some(piece) = self.system().piece(article).cloned() else {
            return;
        };
        let selected_is_open = self
            .selected
            .is_some_and(|sel| free_connectors(&self.layout).iter().any(|(id, _, _)| *id == sel));
        let target = self.selected.filter(|_| selected_is_open).map(|id| (id, None));
        let key = self.system().qualified(&piece);
        self.selected = Some(attach_piece(&mut self.layout, key, piece.geometry, target));
    }

    fn flip_selected(&mut self) {
        if let Some(id) = self.selected {
            flip_piece(&mut self.layout, id);
        }
    }

    fn delete_selected(&mut self) {
        if let Some(id) = self.selected.take() {
            self.layout.remove_piece(id);
        }
    }

    /// "Märklin C 24611 · Turnout left" for a layout article key.
    fn describe(&self, key: &str) -> String {
        let (system_id, article) = key.split_once('/').unwrap_or(("", key));
        match self.systems.iter().find(|s| s.id == system_id) {
            Some(sys) => match sys.piece(article) {
                Some(p) => format!("{} {} · {}", sys.name, p.article, p.name),
                None => format!("{} {}", sys.name, article),
            },
            None => key.to_owned(),
        }
    }

    fn palette(&mut self, ui: &mut egui::Ui) {
        let mut current = self.current_system;
        egui::ComboBox::from_id_salt("track_system")
            .selected_text(&self.system().name)
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for (i, sys) in self.systems.iter().enumerate() {
                    ui.selectable_value(&mut current, i, &sys.name);
                }
            });
        self.current_system = current;

        ui.label("Click a piece to attach it to the selected piece, or to the last open track end.");
        ui.separator();

        let mut clicked = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            let system = &self.systems[self.current_system];
            for category in Category::ALL {
                let pieces: Vec<_> = system.pieces.iter().filter(|p| p.category == category).collect();
                if pieces.is_empty() {
                    continue;
                }
                egui::CollapsingHeader::new(category.label())
                    .id_salt((system.id.as_str(), category.label()))
                    .default_open(true)
                    .show(ui, |ui| {
                        for piece in pieces {
                            let button = egui::Button::new(format!("{}  {}", piece.article, piece.name))
                                .min_size(egui::vec2(ui.available_width(), 0.0));
                            let mut response = ui.add(button);
                            if let Some(note) = &piece.note {
                                response = response.on_hover_text(note);
                            }
                            if response.clicked() {
                                clicked = Some(piece.article.clone());
                            }
                        }
                    });
            }
        });
        if let Some(article) = clicked {
            self.append_piece(&article);
        }
    }
}

impl eframe::App for RailCraftApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Keyboard: Delete/Backspace removes the selection, F flips it,
        // Escape clears it.
        let no_text_focus = ui.ctx().memory(|m| m.focused().is_none());
        if no_text_focus {
            let (delete, escape, flip) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace),
                    i.key_pressed(egui::Key::Escape),
                    i.key_pressed(egui::Key::F),
                )
            });
            if flip {
                self.flip_selected();
            }
            if delete {
                self.delete_selected();
            }
            if escape {
                self.selected = None;
            }
        }

        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong("RailCraft");
                ui.separator();
                if ui.button("New").clicked() {
                    self.layout = Layout::new("Untitled");
                    self.selected = None;
                }
                if ui
                    .add_enabled(self.selected.is_some(), egui::Button::new("Delete"))
                    .on_hover_text("Delete the selected piece (Del)")
                    .clicked()
                {
                    self.delete_selected();
                }
                if ui
                    .add_enabled(self.selected.is_some(), egui::Button::new("Flip"))
                    .on_hover_text("Lay the selected piece the other way round (F)")
                    .clicked()
                {
                    self.flip_selected();
                }
                if ui.button("Reset view").clicked() {
                    self.view = canvas::View::default();
                }
            });
        });

        egui::Panel::left("palette")
            .default_size(260.0)
            .show(ui, |ui| self.palette(ui));

        egui::Panel::bottom("status").show(ui, |ui| {
            let selection = self
                .selected
                .and_then(|id| self.layout.piece(id))
                .map(|p| {
                    format!(
                        "Selected: {} · F to flip, Del to delete, Esc to deselect",
                        self.describe(&p.article)
                    )
                })
                .unwrap_or_else(|| "Click a piece to select it".to_owned());
            ui.label(format!(
                "{} pieces · {} open ends · {selection} · drag to pan, scroll to zoom",
                self.layout.pieces.len(),
                free_connectors(&self.layout).len()
            ));
        });

        let gauge = self.system().gauge;
        egui::CentralPanel::default().show(ui, |ui| {
            canvas::show(ui, &mut self.view, &self.layout, &mut self.selected, gauge);
        });
    }
}
