mod canvas;

use eframe::egui;
use railcraft_catalog::{TrackSystem, generic_h0};
use railcraft_core::{Layout, Pose, pose_for_connection, snap::free_connectors};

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
    system: TrackSystem,
    layout: Layout,
    view: canvas::View,
}

impl Default for RailCraftApp {
    fn default() -> Self {
        Self {
            system: generic_h0(),
            layout: Layout::new("Untitled"),
            view: canvas::View::default(),
        }
    }
}

impl RailCraftApp {
    /// Attach a catalog piece to the most recently added free track end,
    /// or place it at the origin on an empty layout.
    fn append_piece(&mut self, article: &str) {
        let Some(piece) = self.system.piece(article).cloned() else {
            return;
        };
        let pose = match free_connectors(&self.layout).last() {
            Some(&(_, _, target)) => pose_for_connection(piece.geometry.connectors()[0], target),
            None => Pose::IDENTITY,
        };
        let key = self.system.qualified(&piece);
        self.layout.add_piece(key, piece.geometry, pose);
    }
}

impl eframe::App for RailCraftApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong("RailCraft");
                ui.separator();
                if ui.button("New").clicked() {
                    self.layout = Layout::new("Untitled");
                }
                if ui.button("Remove last").clicked()
                    && let Some(last) = self.layout.pieces.last().map(|p| p.id)
                {
                    self.layout.remove_piece(last);
                }
                if ui.button("Reset view").clicked() {
                    self.view = canvas::View::default();
                }
            });
        });

        egui::Panel::left("palette").default_size(220.0).show(ui, |ui| {
            ui.heading(&self.system.name);
            ui.label("Click a piece to attach it to the open track end.");
            ui.separator();
            let mut clicked = None;
            for piece in &self.system.pieces {
                if ui.button(format!("{}  {}", piece.article, piece.name)).clicked() {
                    clicked = Some(piece.article.clone());
                }
            }
            if let Some(article) = clicked {
                self.append_piece(&article);
            }
        });

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.label(format!(
                "{} pieces · {} open ends · drag to pan, scroll to zoom",
                self.layout.pieces.len(),
                free_connectors(&self.layout).len()
            ));
        });

        egui::CentralPanel::default().show(ui, |ui| {
            canvas::show(ui, &mut self.view, &self.layout);
        });
    }
}
