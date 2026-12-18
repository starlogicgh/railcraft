//! Side panels: the track library and the dock (properties, heights,
//! layers, blocks, parts). Every change goes through a `Document`
//! operation, the same ones the MCP tools use.

use crate::canvas::{ColorMode, Tool};
use crate::icons::{self, Icon};
use crate::selection::Selection;
use crate::{Pane, RailCraftApp, Renaming, theme};
use eframe::egui::{self, Color32, Margin, Rect, RichText, Sense, Stroke, pos2, vec2};
use railcraft_catalog::Category;
use railcraft_core::{
    BenchLayer, BenchPartKind, BenchStyle, BenchworkSettings, Color, TrackSupport, TrackbedMode,
};
use railcraft_document::{
    AccessoryProtocol, BenchworkChanges, BlockChanges, BoardChanges, BoardField, DEFAULT_SWITCH_TIME_MS,
    Document, LayerChanges, LayerKindView, LayerView, ModuleChanges, ModuleStyle, PieceView, ShapeGeometry,
    ShapeStyle, SwitchChanges, SwitchControl, SwitchView,
};

/// A change chosen inside a row, applied after the row is drawn.
type Deferred = Box<dyn FnOnce(&mut RailCraftApp, &mut Document)>;

const ROW_HEIGHT: f32 = 26.0;

fn rgb(hex: &str) -> [u8; 3] {
    Color::from_hex(hex).map_or([128; 3], |c| c.0)
}

fn hex(c: [u8; 3]) -> String {
    Color(c).hex()
}

fn kind_label(kind: LayerKindView) -> &'static str {
    match kind {
        LayerKindView::Below => "Below track",
        LayerKindView::Track => "Track",
        LayerKindView::Above => "Above track",
    }
}

fn weak(text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme::text_weak())
}

/// A small square colour button that opens a picker.
fn color_swatch(ui: &mut egui::Ui, color: &mut [u8; 3]) -> bool {
    ui.scope(|ui| {
        ui.spacing_mut().interact_size = vec2(14.0, 14.0);
        ui.color_edit_button_srgb(color).changed()
    })
    .inner
}

/// A strip with a close button at the right, as at the top of a panel.
/// Returns whether close was clicked.
fn close_button(ui: &mut egui::Ui, strip: Rect, id: &str) -> bool {
    let rect = Rect::from_center_size(pos2(strip.right() - 16.0, strip.center().y), vec2(18.0, 18.0));
    let response = ui
        .interact(rect, ui.scope_id().with(id), Sense::click())
        .on_hover_text("Close panel");
    if response.hovered() {
        ui.painter().rect_filled(rect, 3.0, theme::hover_bg());
    }
    let color = if response.hovered() {
        theme::strong()
    } else {
        theme::text_weak()
    };
    icons::paint(ui.painter(), rect.shrink(4.0), Icon::Close, color);
    response.clicked()
}

/// A panel header strip: tabs on the left, a close button on the right.
/// Returns the tab clicked, and whether close was clicked.
fn tab_strip(ui: &mut egui::Ui, titles: &[&str], current: usize) -> (Option<usize>, bool) {
    let mut picked = None;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, theme::chrome());
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, theme::line()),
    );
    let mut x = rect.left() + 10.0;
    for (i, title) in titles.iter().enumerate() {
        let active = i == current;
        let galley = ui.painter().layout_no_wrap(
            (*title).to_owned(),
            egui::FontId::proportional(12.0),
            Color32::PLACEHOLDER,
        );
        let tab = Rect::from_min_size(
            pos2(x - 6.0, rect.top()),
            vec2(galley.size().x + 12.0, rect.height()),
        );
        let response = ui.interact(tab, ui.scope_id().with(("tab", i)), Sense::click());
        let color = if active {
            theme::text()
        } else if response.hovered() {
            theme::strong()
        } else {
            theme::text_weak()
        };
        ui.painter()
            .galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, color);
        if active {
            ui.painter().hline(
                tab.x_range().shrink(2.0),
                rect.bottom() - 1.5,
                Stroke::new(2.0, theme::accent()),
            );
        }
        if response.clicked() {
            picked = Some(i);
        }
        x = tab.right() + 8.0;
    }
    let close = close_button(ui, rect, "close");
    (picked, close)
}

/// A full-width list row. The row's own click area is registered before
/// its content, so buttons inside the row (eye, lock, swatch, name) sit on
/// top and get their clicks; clicks elsewhere on the row go to the row.
/// "2/5" (module 2, contact 5), or a contact number counted over all
/// modules with 16 contacts each ("21"); empty removes it (module 0).
fn parse_contact(text: &str) -> Option<railcraft_core::FeedbackContact> {
    let text = text.trim();
    if text.is_empty() {
        return Some(railcraft_core::FeedbackContact {
            module: 0,
            contact: 0,
        });
    }
    let (module, contact) = match text.split_once('/') {
        Some((m, c)) => (m.trim().parse().ok()?, c.trim().parse().ok()?),
        None => {
            let n: u16 = text.parse().ok()?;
            ((n.checked_sub(1)? / 16) + 1, (n - 1) % 16 + 1)
        }
    };
    (module >= 1 && contact >= 1).then_some(railcraft_core::FeedbackContact { module, contact })
}

/// A text field that commits when it loses focus (Enter or clicking
/// away): returns the new text then, if it changed. While it is being
/// edited the draft is kept, so changes from elsewhere don't overwrite it.
pub(crate) fn edit_text(
    ui: &mut egui::Ui,
    key: &str,
    current: &str,
    hint: &str,
    width: f32,
) -> Option<String> {
    let id = ui.scope_id().with(("edit_text", key));
    let mut draft: String = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| current.to_owned());
    let r = ui.add(
        egui::TextEdit::singleline(&mut draft)
            .id(id.with("field"))
            .hint_text(hint)
            .desired_width(width),
    );
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, draft.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        if draft.trim() != current {
            return Some(draft.trim().to_owned());
        }
    }
    None
}

/// Pick an area (or none): returns the area id picked, 0 for none.
pub(crate) fn area_picker(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    current: Option<u64>,
    areas: &[railcraft_document::AreaView],
    width: f32,
) -> Option<u64> {
    let text = current
        .and_then(|a| areas.iter().find(|x| x.id == a))
        .map_or("no area".to_owned(), |a| a.name.clone());
    let mut picked = None;
    egui::ComboBox::from_id_salt(id)
        .selected_text(text)
        .width(width)
        .show_ui(ui, |ui| {
            if ui.selectable_label(current.is_none(), "no area").clicked() {
                picked = Some(0);
            }
            for a in areas {
                if ui
                    .selectable_label(current == Some(a.id), format!("{} ({})", a.name, a.code))
                    .clicked()
                {
                    picked = Some(a.id);
                }
            }
        });
    picked.filter(|p| Some(*p) != current && !(*p == 0 && current.is_none()))
}

fn list_row(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    highlighted: bool,
    content: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let rect = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), ROW_HEIGHT));
    let response = ui.interact(rect, ui.scope_id().with(("row", id)), Sense::click());
    if highlighted {
        ui.painter().rect_filled(rect, 0.0, theme::active_bg());
        ui.painter().vline(
            rect.left() + 1.0,
            rect.y_range(),
            Stroke::new(2.0, theme::accent()),
        );
    } else if ui.rect_contains_pointer(rect) {
        ui.painter().rect_filled(rect, 0.0, theme::row_hover());
    }
    let inner = rect.shrink2(vec2(8.0, 0.0));
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        content,
    );
    ui.advance_cursor_after_rect(rect);
    response
}

impl RailCraftApp {
    // --- Library ---------------------------------------------------------------------

    pub(crate) fn library(&mut self, ui: &mut egui::Ui, doc: &mut Document) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let (_, close) = tab_strip(ui, &["Library"], 0);
        if close {
            self.dock.library = false;
        }

        egui::Frame::NONE.inner_margin(Margin::same(8)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let mut current = self.current_system;
            egui::ComboBox::from_id_salt("track_system")
                .selected_text(&doc.systems()[current].name)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for (i, sys) in doc.systems().iter().enumerate() {
                        ui.selectable_value(&mut current, i, &sys.name);
                    }
                });
            self.current_system = current;
            ui.add(
                egui::TextEdit::singleline(&mut self.library_filter)
                    .hint_text("Search article or name")
                    .desired_width(f32::INFINITY),
            );
            let target = match self.attach_target(doc) {
                Some(end) => format!("Joins piece {} at end {}", end.piece, end.connector),
                None if doc.layout().pieces.is_empty() => "First piece goes at the origin".to_owned(),
                None => "No open end: select one on the canvas".to_owned(),
            };
            ui.label(weak(target).size(11.0));
        });
        ui.painter().hline(
            ui.max_rect().x_range(),
            ui.cursor().top(),
            Stroke::new(1.0, theme::line()),
        );

        let filter = self.library_filter.trim().to_lowercase();
        let mut clicked = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let system = &doc.systems()[self.current_system];
                for category in Category::ALL {
                    let pieces: Vec<_> = system
                        .pieces
                        .iter()
                        .filter(|p| p.category == category)
                        .filter(|p| {
                            filter.is_empty()
                                || p.article.to_lowercase().contains(&filter)
                                || p.name.to_lowercase().contains(&filter)
                        })
                        .collect();
                    if pieces.is_empty() {
                        continue;
                    }
                    egui::Frame::NONE
                        .inner_margin(Margin {
                            left: 8,
                            right: 8,
                            top: 6,
                            bottom: 2,
                        })
                        .show(ui, |ui| {
                            ui.label(
                                weak(format!(
                                    "{}  ·  {}",
                                    category.label().to_uppercase(),
                                    pieces.len()
                                ))
                                .size(10.0),
                            );
                        });
                    for piece in pieces {
                        let mut response = list_row(ui, &piece.article, false, |ui| {
                            ui.label(
                                RichText::new(&piece.article)
                                    .monospace()
                                    .color(theme::text_weak()),
                            );
                            ui.label(&piece.name);
                        });
                        if let Some(note) = &piece.note {
                            response = response.on_hover_text(note);
                        }
                        if response.clicked() {
                            clicked = Some(piece.article.clone());
                        }
                    }
                }
            });
        if let Some(article) = clicked {
            self.append_piece(doc, &article);
        }
    }

    // --- Dock ---------------------------------------------------------------------------

    pub(crate) fn dock(&mut self, ui: &mut egui::Ui, doc: &mut Document) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let width = ui.available_width();
        let total = ui.available_height();
        let both = self.dock.top.is_some() && self.dock.bottom.is_some();
        if let Some(pane) = self.dock.top {
            let height = if both { (total * 0.48).max(160.0) } else { total };
            ui.allocate_ui(vec2(width, height), |ui| {
                ui.set_min_height(height);
                self.pane_group(ui, doc, &Pane::TOP, pane, "dock_top");
            });
        }
        if let Some(pane) = self.dock.bottom {
            if both {
                ui.painter().hline(
                    ui.max_rect().x_range(),
                    ui.cursor().top(),
                    Stroke::new(1.0, theme::line()),
                );
            }
            let height = ui.available_height();
            ui.allocate_ui(vec2(width, height), |ui| {
                self.pane_group(ui, doc, &Pane::BOTTOM, pane, "dock_bottom");
            });
        }
    }

    fn pane_group(&mut self, ui: &mut egui::Ui, doc: &mut Document, panes: &[Pane], pane: Pane, id: &str) {
        let titles: Vec<&str> = panes.iter().map(|p| p.title()).collect();
        let current = panes.iter().position(|&p| p == pane).unwrap_or(0);
        let (picked, close) = ui.push_id(id, |ui| tab_strip(ui, &titles, current)).inner;
        if let Some(i) = picked {
            self.dock.show(panes[i]);
        }
        if close {
            if pane.on_top() {
                self.dock.top = None;
            } else {
                self.dock.bottom = None;
            }
        }
        egui::ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink([false, false])
            .show(ui, |ui| match pane {
                Pane::Properties => padded(ui, |ui| self.properties(ui, doc)),
                Pane::Heights => padded(ui, |ui| self.heights(ui, doc)),
                Pane::Benchwork => padded(ui, |ui| self.benchwork(ui, doc)),
                Pane::Layers => self.layers(ui, doc),
                Pane::Blocks => self.blocks(ui, doc),
                Pane::Turnouts => self.turnouts(ui, doc),
                Pane::Parts => padded(ui, |ui| parts_list(ui, doc)),
            });
    }

    // --- Properties ------------------------------------------------------------------

    fn properties(&mut self, ui: &mut egui::Ui, doc: &mut Document) {
        if self.sel.is_empty()
            && self.sel.end.is_none()
            && let Some(id) = self.layer_sel
            && doc.layout_view().layers.iter().any(|l| l.id == id)
        {
            return self.layer_properties(ui, doc, id);
        }
        if let (Some(module), Some(board)) = (self.sel.module, self.sel.board) {
            self.board_properties(ui, doc, module, board);
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);
        } else if let Some(p) = self.sel.part {
            self.part_properties(ui, doc, p);
            if self.sel.module.is_some() {
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
            }
        }
        if let Some(id) = self.sel.module {
            return self.module_properties(ui, doc, id);
        }
        if self.sel.part.is_some() {
            return;
        }
        if let Some(id) = self.sel.single_shape() {
            return self.shape_properties(ui, doc, id);
        }
        let pieces: Vec<PieceView> = self
            .sel
            .pieces
            .iter()
            .filter_map(|&id| doc.piece_view(id).ok())
            .collect();
        if pieces.is_empty() {
            if self.sel.shapes.is_empty() {
                ui.label(weak(
                    "Nothing selected.\n\nClick a piece, or an orange open end to choose where the next \
                     library piece joins. Shift-drag selects a box.",
                ));
            } else {
                ui.label(format!("{} shapes selected", self.sel.shapes.len()));
            }
            return;
        }
        let ids: Vec<u64> = pieces.iter().map(|p| p.id).collect();

        egui::Grid::new("props")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                if let [p] = pieces.as_slice() {
                    ui.label(weak("Piece"));
                    ui.label(RichText::new(format!("{} {}", p.article, p.name)).strong());
                    ui.end_row();
                    ui.label(weak("Id"));
                    ui.label(format!("#{}", p.id));
                    ui.end_row();
                    ui.label(weak("Position"));
                    ui.label(format!("{:.1}, {:.1} mm  ·  {:.1}°", p.x, p.y, p.rotation_deg));
                    ui.end_row();
                    if let Some(end) = self.sel.end {
                        ui.label(weak("Next joins"));
                        ui.label(format!("end {}", end.connector));
                        ui.end_row();
                    }
                } else {
                    ui.label(weak("Selection"));
                    ui.label(RichText::new(format!("{} pieces", pieces.len())).strong());
                    ui.end_row();
                }

                // Layer.
                ui.label(weak("Layer"));
                let track_layers: Vec<LayerView> = doc
                    .layout_view()
                    .layers
                    .into_iter()
                    .filter(|l| l.kind == LayerKindView::Track)
                    .collect();
                let current = pieces[0].layer;
                let same = pieces.iter().all(|p| p.layer == current);
                let text = if same {
                    track_layers
                        .iter()
                        .find(|l| l.id == current)
                        .map_or("?", |l| l.name.as_str())
                } else {
                    "(mixed)"
                };
                let mut chosen = None;
                egui::ComboBox::from_id_salt("piece_layer")
                    .selected_text(text)
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for l in &track_layers {
                            if ui.selectable_label(same && l.id == current, &l.name).clicked() {
                                chosen = Some(l.id);
                            }
                        }
                    });
                if let Some(layer) = chosen {
                    let r = doc.move_pieces_to_layer(&ids, layer);
                    self.report(r);
                }
                ui.end_row();

                // Block.
                ui.label(weak("Block"));
                let blocks = doc.layout_view().blocks;
                let current = pieces[0].block;
                let same = pieces.iter().all(|p| p.block == current);
                let text = match (same, current) {
                    (false, _) => "(mixed)".to_owned(),
                    (true, None) => "(none)".to_owned(),
                    (true, Some(b)) => blocks
                        .iter()
                        .find(|x| x.id == b)
                        .map_or("?".into(), |x| x.name.clone()),
                };
                let mut chosen = None;
                egui::ComboBox::from_id_salt("piece_block")
                    .selected_text(text)
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(same && current.is_none(), "(none)").clicked() {
                            chosen = Some(None);
                        }
                        for b in &blocks {
                            if ui
                                .selectable_label(same && current == Some(b.id), &b.name)
                                .clicked()
                            {
                                chosen = Some(Some(b.id));
                            }
                        }
                    });
                if let Some(block) = chosen {
                    let r = doc.set_pieces_block(&ids, block);
                    self.report(r);
                }
                ui.end_row();

                // Support.
                ui.label(weak("Support")).on_hover_text(
                    "What carries the track. None: no roadbed, trackbed or risers under it, \
                     for a bridge or viaduct",
                );
                let current = pieces[0].support;
                let same = pieces.iter().all(|p| p.support == current);
                let name = |s: TrackSupport| match s {
                    TrackSupport::Benchwork => "Benchwork",
                    TrackSupport::None => "None (bridge, viaduct)",
                };
                let mut chosen = None;
                egui::ComboBox::from_id_salt("piece_support")
                    .selected_text(if same { name(current) } else { "(mixed)" })
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for s in [TrackSupport::Benchwork, TrackSupport::None] {
                            if ui.selectable_label(same && s == current, name(s)).clicked() {
                                chosen = Some(s);
                            }
                        }
                    });
                if let Some(support) = chosen {
                    let r = doc.set_track_support(&ids, support);
                    self.report(r);
                }
                ui.end_row();

                // Height.
                ui.label(weak("Height"));
                let fixed = pieces.iter().find_map(|p| p.height_mm);
                ui.horizontal(|ui| {
                    let mut is_fixed = fixed.is_some();
                    if ui
                        .checkbox(&mut is_fixed, "fixed")
                        .on_hover_text("Hard-set the rail height; other track ramps to meet it")
                        .changed()
                    {
                        let c = &pieces[0].connectors;
                        let start = c.iter().map(|c| c.z).sum::<f64>() / c.len() as f64;
                        let h = is_fixed.then_some((start * 2.0).round() / 2.0);
                        let r = doc.set_piece_heights(&ids, h);
                        self.report(r);
                    }
                    if let Some(mut h) = fixed
                        && ui
                            .add(
                                egui::DragValue::new(&mut h)
                                    .suffix(" mm")
                                    .speed(0.5)
                                    .range(-500.0..=1000.0),
                            )
                            .changed()
                    {
                        let r = doc.set_piece_heights(&ids, Some(h));
                        self.report(r);
                    }
                });
                ui.end_row();

                if let [p] = pieces.as_slice() {
                    ui.label(weak("Rail top"));
                    let z: Vec<String> = p.connectors.iter().map(|c| format!("{:.1}", c.z)).collect();
                    ui.label(format!("{} mm", z.join(" / ")));
                    ui.end_row();
                    ui.label(weak("Grade"));
                    let max = doc.layout().height_rules.max_grade_percent;
                    let text = format!("{:.2} %", p.grade_percent);
                    if p.grade_percent > max + 1e-6 {
                        ui.colored_label(theme::error(), text);
                    } else {
                        ui.label(text);
                    }
                    ui.end_row();
                }

                if let [p] = pieces.as_slice()
                    && let Some(sw) = &p.switch
                {
                    self.switch_rows(ui, doc, p.id, sw);
                }
            });
    }

    /// The current layer: name, colour, shown and locked, what it holds,
    /// and for a benchwork layer the settings that shape its boards.
    fn layer_properties(&mut self, ui: &mut egui::Ui, doc: &mut Document, id: u64) {
        let Some(l) = doc.layout_view().layers.into_iter().find(|l| l.id == id) else {
            return;
        };
        let active = match l.kind {
            LayerKindView::Track => self.active_track.unwrap_or(doc.layout().default_track_layer().0) == id,
            _ => {
                self.active_drawing.or_else(|| {
                    doc.layout_view()
                        .layers
                        .iter()
                        .find(|o| o.kind != LayerKindView::Track && o.generated.is_none())
                        .map(|o| o.id)
                }) == Some(id)
            }
        };
        let mut changes = LayerChanges::default();
        egui::Grid::new("layer_props")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label(weak("Layer"));
                if let Some(name) = text_field(ui, &format!("layer_name_{id}"), &l.name, "name", 160.0)
                    && !name.is_empty()
                {
                    changes.name = Some(name);
                }
                ui.end_row();
                ui.label(weak("Holds"));
                ui.label(match (l.generated, l.kind) {
                    (Some(_), _) => format!("{} generated boards", l.items),
                    (None, LayerKindView::Track) => format!("{} track pieces", l.items),
                    (None, LayerKindView::Below) => format!("{} drawings, below the track", l.items),
                    (None, LayerKindView::Above) => format!("{} drawings, above the track", l.items),
                });
                ui.end_row();
                ui.label(weak("Colour"));
                let mut c = rgb(&l.color);
                if color_swatch(ui, &mut c) {
                    changes.color = Some(hex(c));
                }
                ui.end_row();
                ui.label("");
                ui.horizontal(|ui| {
                    let mut visible = l.visible;
                    if ui.checkbox(&mut visible, "shown").changed() {
                        changes.visible = Some(visible);
                    }
                    let mut locked = l.locked;
                    if ui.checkbox(&mut locked, "locked").changed() {
                        changes.locked = Some(locked);
                    }
                });
                ui.end_row();
                ui.label(weak("New items"));
                ui.label(match (l.generated, active, l.kind) {
                    (Some(_), _, _) => "none: made from the track".to_owned(),
                    (None, true, LayerKindView::Track) => "new track goes here".to_owned(),
                    (None, true, _) => "new drawings go here".to_owned(),
                    (None, false, _) => "go to another layer".to_owned(),
                });
                ui.end_row();
            });
        if changes != LayerChanges::default() {
            let r = doc.update_layer(id, &changes);
            self.report(r);
        }

        let Some(bench_layer) = l.generated else {
            return;
        };
        ui.add_space(8.0);
        ui.label(RichText::new("Settings for these boards").strong());
        ui.add_space(2.0);
        let mut s = doc.layout().benchwork;
        let before = s;
        let half_bed = doc.systems()[self.current_system].gauge * 2.4 / 2.0;
        egui::Grid::new("layer_bench_rows")
            .num_columns(2)
            .spacing([10.0, 5.0])
            .show(ui, |ui| bench_rows(ui, bench_layer, &mut s, half_bed));
        ui.add_space(4.0);
        ui.label(weak(
            "They apply to the whole layout; everything else is in the Benchwork panel.",
        ));
        if s != before {
            let r = doc.set_benchwork(bench_changes(&s));
            self.report(r);
        }
    }

    /// A board built by hand, to place exactly: its ends (or outline), sizes
    /// and heights; what isn't set follows the module and the settings.
    fn board_properties(&mut self, ui: &mut egui::Ui, doc: &mut Document, module: u64, board: u64) {
        use railcraft_core::BenchPartKind as K;
        let Ok(b) = doc.board_view(module, board) else {
            return;
        };
        let sheet = b.kind.is_sheet();
        let upright = matches!(b.kind, K::Leg | K::Riser);
        let mut c = BoardChanges::default();
        let mut delete = false;
        let mm = |ui: &mut egui::Ui, v: &mut f64| {
            ui.add(egui::DragValue::new(v).suffix(" mm").speed(1.0).max_decimals(1))
                .changed()
        };
        let auto = |ui: &mut egui::Ui, field: BoardField, value: f64, c: &mut BoardChanges| {
            ui.horizontal(|ui| {
                let mut v = value;
                if mm(ui, &mut v) {
                    match field {
                        BoardField::Width => c.width = Some(v),
                        BoardField::Depth => c.depth = Some(v),
                        BoardField::Top => c.top = Some(v),
                        BoardField::Bottom => c.bottom = Some(v),
                    }
                }
                if b.set.contains(&field) {
                    if ui
                        .small_button("auto")
                        .on_hover_text("Follow the module and the settings again")
                        .clicked()
                    {
                        c.follow.push(field);
                    }
                } else {
                    ui.label(weak("auto"))
                        .on_hover_text("Follows the module and the settings; type a value to set it");
                }
            });
        };
        egui::Grid::new("board_props")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label(weak("Board"));
                let kinds: &[K] = if sheet {
                    &[K::Top, K::Roadbed]
                } else {
                    &[K::SideBeam, K::EndBeam, K::Joist, K::Leg, K::Riser]
                };
                egui::ComboBox::from_id_salt(("board_kind", board))
                    .selected_text(RichText::new(b.kind.name()).strong())
                    .width(120.0)
                    .show_ui(ui, |ui| {
                        for &k in kinds {
                            if ui.selectable_label(k == b.kind, k.name()).clicked() && k != b.kind {
                                c.kind = Some(k);
                            }
                        }
                    });
                ui.end_row();
                if sheet {
                    let (lo, hi) = b
                        .outline
                        .iter()
                        .fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), p| {
                            (
                                [lo[0].min(p[0]), lo[1].min(p[1])],
                                [hi[0].max(p[0]), hi[1].max(p[1])],
                            )
                        });
                    ui.label(weak("Left x"))
                        .on_hover_text("Its leftmost edge; the sheet moves with it");
                    let mut x = lo[0];
                    if mm(ui, &mut x) {
                        c.dx = Some(x - lo[0]);
                    }
                    ui.end_row();
                    ui.label(weak("Bottom y"))
                        .on_hover_text("Its lowest edge in plan; the sheet moves with it");
                    let mut y = lo[1];
                    if mm(ui, &mut y) {
                        c.dy = Some(y - lo[1]);
                    }
                    ui.end_row();
                    ui.label(weak("Size"));
                    ui.label(format!(
                        "{:.0} × {:.0} mm, {} corners",
                        hi[0] - lo[0],
                        hi[1] - lo[1],
                        b.outline.len()
                    ));
                    ui.end_row();
                } else {
                    let ends = [
                        ("Start x", b.x1, &mut c.x1),
                        ("Start y", b.y1, &mut c.y1),
                        ("End x", b.x2, &mut c.x2),
                        ("End y", b.y2, &mut c.y2),
                    ];
                    for (name, value, change) in ends {
                        ui.label(weak(name));
                        let mut v = value;
                        if mm(ui, &mut v) {
                            *change = Some(v);
                        }
                        ui.end_row();
                    }
                    ui.label(weak("Length"))
                        .on_hover_text("Along its line; the end moves");
                    let mut l = b.length;
                    if mm(ui, &mut l) {
                        c.length = Some(l.max(1.0));
                    }
                    ui.end_row();
                    ui.label(weak("Angle"));
                    let mut deg = b.angle.to_degrees();
                    if ui
                        .add(
                            egui::DragValue::new(&mut deg)
                                .suffix("°")
                                .speed(0.5)
                                .max_decimals(2),
                        )
                        .on_hover_text(
                            "Direction, counter-clockwise from the x axis, turning about the start",
                        )
                        .changed()
                    {
                        c.angle = Some(deg.to_radians());
                    }
                    ui.end_row();
                    ui.label(weak("Width")).on_hover_text("Across its line, in plan");
                    auto(ui, BoardField::Width, b.width, &mut c);
                    ui.end_row();
                }
                if !upright {
                    ui.label(weak(if sheet { "Thickness" } else { "Depth" }));
                    auto(ui, BoardField::Depth, b.depth, &mut c);
                    ui.end_row();
                }
                ui.label(weak("Top")).on_hover_text("Above the floor");
                auto(ui, BoardField::Top, b.z_top, &mut c);
                ui.end_row();
                ui.label(weak("Bottom")).on_hover_text("Above the floor");
                auto(ui, BoardField::Bottom, b.z_bottom, &mut c);
                ui.end_row();
                let part = doc.benchwork().parts.iter().find(|p| p.board == Some(board));
                if let Some(p) = part {
                    ui.label(weak("Cut"));
                    ui.label(if sheet {
                        format!(
                            "{:.0} × {:.0} mm, {:.0} mm plywood",
                            p.length, p.width, p.thickness
                        )
                    } else {
                        format!(
                            "{:.0} mm of {:.0} × {:.0}",
                            p.length,
                            p.thickness,
                            if upright {
                                p.width.max(p.thickness)
                            } else {
                                p.width
                            }
                        )
                    });
                    ui.end_row();
                }
            });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("Delete board").clicked() {
                delete = true;
            }
            ui.label(weak("or press Delete"));
        });
        if c != BoardChanges::default() {
            let r = doc.update_board(module, board, &c);
            self.report(r);
        }
        if delete {
            let r = doc.delete_board(module, board);
            if self.report(r).is_some() {
                self.sel.board = None;
                self.sel.part = None;
            }
        }
    }

    /// A board of the benchwork: what it is, its cut size and where it sits.
    fn part_properties(&mut self, ui: &mut egui::Ui, doc: &mut Document, r: crate::selection::PartRef) {
        let bench = doc.benchwork();
        let Some(p) = bench.parts.get(r.index) else {
            return;
        };
        let module = bench.modules.get(p.module);
        let generated = module.is_some_and(|m| m.drawn.is_none());
        let s = doc.layout().benchwork;
        egui::Grid::new("part_props")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label(weak("Board"));
                ui.label(RichText::new(p.kind.name()).strong());
                ui.end_row();
                ui.label(weak("Module"));
                ui.label(match module {
                    Some(m) if generated => format!("{} (generated)", m.name),
                    Some(m) => m.name.clone(),
                    None => "?".into(),
                });
                ui.end_row();
                ui.label(weak("Cut size"));
                ui.label(if p.kind.is_sheet() {
                    format!(
                        "{:.0} × {:.0} mm, {:.0} mm plywood",
                        p.length, p.width, p.thickness
                    )
                } else if p.kind == railcraft_core::BenchPartKind::Trackbed {
                    format!(
                        "{:.0} mm long, {:.0} mm wide, {:.1} mm cork",
                        p.length, p.width, p.thickness
                    )
                } else if p.kind == railcraft_core::BenchPartKind::Leg {
                    format!("{:.0} mm, {:.0} × {:.0} timber", p.length, s.leg_size, s.leg_size)
                } else {
                    format!("{:.0} mm, {:.0} × {:.0} timber", p.length, p.thickness, p.width)
                });
                ui.end_row();
                ui.label(weak("From the floor"));
                let top = if p.outline_top.is_empty() {
                    format!("{:.0}", p.z_top)
                } else {
                    let (lo, hi) = p
                        .outline_top
                        .iter()
                        .fold((f64::MAX, f64::MIN), |(a, b), &z| (a.min(z), b.max(z)));
                    format!("{lo:.0}–{hi:.0} (follows the track)")
                };
                ui.label(format!("{:.0} to {top} mm", p.z_bottom));
                ui.end_row();
                ui.label(weak("Layer"));
                ui.label(p.kind.layer().name());
                ui.end_row();
                if !p.pieces.is_empty() {
                    ui.label(weak("Carries"));
                    ui.label(format!("{} track piece(s)", p.pieces.len()));
                    ui.end_row();
                }
            });
        let drawn = module.and_then(|m| m.drawn);
        if let Some(id) = drawn {
            ui.add_space(6.0);
            ui.label(weak(
                "This board follows the module's settings. Build the module by hand to set where \
                 this board goes, its size and its height.",
            ));
            if ui.button("Build by hand").clicked() {
                let (kind, at) = (r.kind, r.at);
                let built = doc.build_by_hand(id);
                if self.report(built).is_some() {
                    // Select the same board, now one of the module's own.
                    let board = doc
                        .benchwork()
                        .parts
                        .iter()
                        .filter(|p| p.kind == kind && p.board.is_some())
                        .min_by(|a, b| {
                            let da = crate::selection::centre(&a.outline).distance(at);
                            let db = crate::selection::centre(&b.outline).distance(at);
                            da.total_cmp(&db)
                        })
                        .and_then(|p| p.board);
                    self.sel.board = board;
                    self.sel.module = Some(id);
                    self.sel.leg = None;
                }
            }
        }
        if generated {
            ui.add_space(6.0);
            ui.label(weak(
                "This module is generated from the track. To change it, draw your own modules (M), \
                 or take over the generated ones and adjust them.",
            ));
            if ui.button("Take over the generated modules").clicked() {
                let r = doc.modules_from_generated();
                if let Some(list) = self.report(r) {
                    self.message = Some(format!("{} module(s) are now drawn by hand.", list.len()));
                    self.sel.part = None;
                }
            }
        }
    }

    /// A benchwork module drawn by hand: name, place and size, its own
    /// height and style, and its legs.
    fn module_properties(&mut self, ui: &mut egui::Ui, doc: &mut Document, id: u64) {
        let Ok(m) = doc.module_view(id) else {
            return;
        };
        let layout_style = doc.layout().benchwork.style;
        let layout_height = doc.layout().benchwork.top_height;
        let mut changes = ModuleChanges::default();
        let mut leg_action: Option<LegEdit> = None;
        let mut delete = false;
        egui::Grid::new("module_props")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label(weak("Module"));
                if let Some(name) = text_field(ui, &format!("module_name_{id}"), &m.name, "name", 160.0) {
                    changes.name = Some(name);
                }
                ui.end_row();

                let mm = |ui: &mut egui::Ui, v: &mut f64| {
                    ui.add(egui::DragValue::new(v).suffix(" mm").speed(5.0)).changed()
                };
                ui.label(weak("Corner"));
                ui.horizontal(|ui| {
                    let (mut x, mut y) = (m.x1, m.y1);
                    let moved = mm(ui, &mut x) | mm(ui, &mut y);
                    if moved {
                        // Moving the corner moves the whole module.
                        changes.x1 = Some(x);
                        changes.y1 = Some(y);
                        changes.x2 = Some(m.x2 + x - m.x1);
                        changes.y2 = Some(m.y2 + y - m.y1);
                    }
                })
                .response
                .on_hover_text("Its lower left corner; the module moves with it");
                ui.end_row();
                ui.label(weak("Size"));
                ui.horizontal(|ui| {
                    let (mut w, mut h) = (m.x2 - m.x1, m.y2 - m.y1);
                    let w_changed = mm(ui, &mut w);
                    ui.label("×");
                    let h_changed = mm(ui, &mut h);
                    if w_changed {
                        changes.x2 = Some(m.x1 + w.max(100.0));
                    }
                    if h_changed {
                        changes.y2 = Some(m.y1 + h.max(100.0));
                    }
                });
                ui.end_row();

                ui.label(weak("Height"))
                    .on_hover_text("Floor to the surface under track at height 0");
                ui.horizontal(|ui| {
                    let mut own = m.own_height;
                    if ui.checkbox(&mut own, "own").changed() {
                        changes.top_height = Some(if own { m.top_height } else { 0.0 });
                    }
                    if m.own_height {
                        let mut h = m.top_height;
                        if ui
                            .add(
                                egui::DragValue::new(&mut h)
                                    .suffix(" mm")
                                    .speed(1.0)
                                    .range(100.0..=3000.0),
                            )
                            .changed()
                        {
                            changes.top_height = Some(h);
                        }
                    } else {
                        ui.label(weak(format!("{layout_height:.0} mm, the layout's")));
                    }
                });
                ui.end_row();

                ui.label(weak("Style"));
                let style_name = |s: BenchStyle| match s {
                    BenchStyle::Table => "Table",
                    BenchStyle::OpenGrid => "Open grid",
                };
                let current = if m.own_style {
                    style_name(m.style).to_owned()
                } else {
                    format!("{} (the layout's)", style_name(layout_style))
                };
                egui::ComboBox::from_id_salt("module_style")
                    .selected_text(current)
                    .width(160.0)
                    .show_ui(ui, |ui| {
                        for (choice, label) in [
                            (
                                ModuleStyle::Layout,
                                format!("The layout's ({})", style_name(layout_style)),
                            ),
                            (ModuleStyle::Table, "Table: plywood top".to_owned()),
                            (ModuleStyle::OpenGrid, "Open grid: roadbed on risers".to_owned()),
                        ] {
                            let selected = match choice {
                                ModuleStyle::Layout => !m.own_style,
                                ModuleStyle::Table => m.own_style && m.style == BenchStyle::Table,
                                ModuleStyle::OpenGrid => m.own_style && m.style == BenchStyle::OpenGrid,
                            };
                            if ui.selectable_label(selected, label).clicked() {
                                changes.style = Some(choice);
                            }
                        }
                    });
                ui.end_row();

                if m.by_hand {
                    ui.label(weak("Frame"));
                    ui.label(format!("{} boards, built by hand", m.boards.len()));
                    ui.end_row();
                } else {
                    ui.label(weak("Legs"));
                    ui.horizontal(|ui| {
                        ui.label(if m.legs_by_hand {
                            format!("{} placed by hand", m.legs.len())
                        } else {
                            format!("{} spread automatically", m.legs.len())
                        });
                        if m.legs_by_hand && ui.small_button("Spread again").clicked() {
                            changes.auto_legs = Some(true);
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    if ui
                        .small_button("Add a leg")
                        .on_hover_text("In the middle of the module; drag it where you want it")
                        .clicked()
                    {
                        let (x, y) = ((m.x1 + m.x2) / 2.0, (m.y1 + m.y2) / 2.0);
                        leg_action = Some(LegEdit::Add(x, y));
                    }
                    ui.end_row();

                    if let Some(leg) = self.sel.leg
                        && let Some(at) = m.legs.get(leg)
                    {
                        ui.label(weak(format!("Leg {}", leg + 1)));
                        ui.horizontal(|ui| {
                            let (mut x, mut y) = (at[0], at[1]);
                            if mm(ui, &mut x) | mm(ui, &mut y) {
                                leg_action = Some(LegEdit::Move(leg, x, y));
                            }
                            if ui.small_button("Remove").clicked() {
                                leg_action = Some(LegEdit::Remove(leg));
                            }
                        });
                        ui.end_row();
                    }
                }
            });
        ui.add_space(6.0);
        ui.label(weak(if m.by_hand {
            "On the plan: drag the module to move it with its boards, an edge to resize it. \
             Draw boards with the Board tool (B); click one to edit it exactly."
        } else {
            "On the plan: drag the module to move it, an edge to resize it, a leg to move it. \
             Delete removes the selected leg, or the module."
        }));
        ui.add_space(6.0);
        let mut by_hand = None;
        ui.horizontal(|ui| {
            if !m.by_hand {
                if ui
                    .button("Build by hand")
                    .on_hover_text(
                        "Start from a copy of its generated boards, then move, change, add or delete them",
                    )
                    .clicked()
                {
                    by_hand = Some(true);
                }
            } else {
                // Throwing hand-made boards away takes a second click.
                let confirm = ui.make_persistent_id(("generate_again", id));
                let asked = ui.data(|d| d.get_temp::<bool>(confirm)).unwrap_or(false);
                let text = if asked {
                    format!("Click again to throw away {} boards", m.boards.len())
                } else {
                    "Generate again".to_owned()
                };
                if ui
                    .button(text)
                    .on_hover_text("Go back to a generated frame")
                    .clicked()
                {
                    if asked {
                        by_hand = Some(false);
                    }
                    ui.data_mut(|d| d.insert_temp(confirm, !asked));
                }
            }
            if ui.button("Delete module").clicked() {
                delete = true;
            }
        });
        match by_hand {
            Some(true) => {
                let r = doc.build_by_hand(id);
                if self.report(r).is_some() {
                    self.canvas.show_benchwork = true;
                    self.message = Some(
                        "Built by hand: click a board to edit it, or draw more with the Board tool (B)."
                            .into(),
                    );
                }
            }
            Some(false) => {
                let r = doc.generate_again(id);
                if self.report(r).is_some() {
                    self.sel.board = None;
                    self.sel.part = None;
                }
            }
            None => {}
        }

        if changes != ModuleChanges::default() {
            let r = doc.update_module(id, &changes);
            self.report(r);
        }
        if let Some(action) = leg_action {
            let removed = self
                .sel
                .leg
                .is_some_and(|l| m.legs.len() > 1 && l == m.legs.len() - 1);
            let r = match action {
                LegEdit::Add(x, y) => doc.add_leg(id, x, y),
                LegEdit::Move(leg, x, y) => doc.move_leg(id, leg, x, y),
                LegEdit::Remove(leg) => doc.remove_leg(id, leg),
            };
            if self.report(r).is_some() && removed {
                self.sel.leg = None;
            }
        }
        if delete {
            let r = doc.delete_module(id);
            if self.report(r).is_some() {
                self.sel.clear();
            }
        }
    }

    /// Decoder settings of a turnout or slip: protocol, address(es),
    /// inverted, switching time.
    fn switch_rows(&mut self, ui: &mut egui::Ui, doc: &mut Document, id: u64, sw: &SwitchView) {
        ui.label(weak("Name"))
            .on_hover_text("A logical name, unique on the layout, e.g. SS1-3");
        if let Some(name) = edit_text(
            ui,
            &format!("switch_name_{id}"),
            sw.name.as_deref().unwrap_or(""),
            "e.g. SS1-3",
            150.0,
        ) {
            let r = doc.update_switch(
                id,
                &SwitchChanges {
                    name: Some(name),
                    area: None,
                },
            );
            self.report(r);
        }
        ui.end_row();

        ui.label(weak("Area"))
            .on_hover_text("The part of the layout it belongs to: a station, shadow station, junction");
        let areas = doc.layout_view().areas;
        if let Some(area) = area_picker(ui, "switch_area", sw.area, &areas, 150.0) {
            let r = doc.update_switch(
                id,
                &SwitchChanges {
                    name: None,
                    area: Some(area),
                },
            );
            self.report(r);
        }
        ui.end_row();

        ui.label(weak("Positions"));
        ui.label(sw.positions.join(", "));
        ui.end_row();

        ui.label(weak("Decoder")).on_hover_text(
            "The accessory decoder that switches this piece. The controller uses it to set routes",
        );
        let mut control = sw.control.clone();
        let mut is_set = control.is_some();
        let label = if is_set { "set" } else { "not set up" };
        if ui.checkbox(&mut is_set, label).changed() {
            control = is_set.then(|| SwitchControl {
                protocol: AccessoryProtocol::Mm,
                addresses: (1..=sw.addresses_needed as u16).collect(),
                inverted: false,
                switch_time_ms: DEFAULT_SWITCH_TIME_MS,
            });
        }
        ui.end_row();

        if let Some(c) = control.as_mut() {
            ui.label(weak("Protocol"));
            egui::ComboBox::from_id_salt("switch_protocol")
                .selected_text(c.protocol.label())
                .width(150.0)
                .show_ui(ui, |ui| {
                    for proto in AccessoryProtocol::ALL {
                        ui.selectable_value(&mut c.protocol, proto, proto.label());
                    }
                });
            ui.end_row();

            let max = c.protocol.max_address();
            for a in &mut c.addresses {
                *a = (*a).clamp(1, max);
            }
            let names = if c.addresses.len() > 1 {
                vec!["Left drive", "Right drive"]
            } else {
                vec!["Address"]
            };
            for (a, name) in c.addresses.iter_mut().zip(names) {
                ui.label(weak(name));
                ui.add(egui::DragValue::new(a).range(1..=max).speed(0.2));
                ui.end_row();
            }

            ui.label(weak("Inverted"))
                .on_hover_text("Swap green and red, for a drive mounted the other way round");
            ui.checkbox(&mut c.inverted, "swap green / red");
            ui.end_row();

            ui.label(weak("Switch time"))
                .on_hover_text("How long the coil is powered");
            ui.add(
                egui::DragValue::new(&mut c.switch_time_ms)
                    .range(20..=5000)
                    .speed(5.0)
                    .suffix(" ms"),
            );
            ui.end_row();
        }

        if control != sw.control {
            let r = doc.set_switch_control(id, control);
            self.report(r);
        }
    }

    fn shape_properties(&mut self, ui: &mut egui::Ui, doc: &mut Document, id: u64) {
        let Some(shape) = doc.layout_view().shapes.into_iter().find(|s| s.id == id) else {
            return;
        };
        let mut style = ShapeStyle::default();
        let mut geometry = None;
        let mut layer = None;
        let is_text = matches!(shape.geometry, ShapeGeometry::Text { .. });
        egui::Grid::new("shape_props")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label(weak("Shape"));
                let kind = match shape.geometry {
                    ShapeGeometry::Rect { .. } => "Rectangle",
                    ShapeGeometry::Polygon { .. } => "Polygon",
                    ShapeGeometry::Polyline { .. } => "Line",
                    ShapeGeometry::Text { .. } => "Text",
                };
                ui.label(RichText::new(format!("{kind}  #{}", shape.id)).strong());
                ui.end_row();

                if let ShapeGeometry::Text { x, y, text, size } = &shape.geometry {
                    ui.label(weak("Text"));
                    let mut t = text.clone();
                    if ui.text_edit_singleline(&mut t).changed() {
                        geometry = Some(ShapeGeometry::Text {
                            x: *x,
                            y: *y,
                            text: t,
                            size: *size,
                        });
                    }
                    ui.end_row();
                    ui.label(weak("Size"));
                    let mut s = size.unwrap_or(40.0);
                    if ui
                        .add(egui::DragValue::new(&mut s).suffix(" mm").range(1.0..=2000.0))
                        .changed()
                    {
                        geometry = Some(ShapeGeometry::Text {
                            x: *x,
                            y: *y,
                            text: text.clone(),
                            size: Some(s),
                        });
                    }
                    ui.end_row();
                }

                ui.label(weak(if is_text { "Colour" } else { "Line" }));
                ui.horizontal(|ui| {
                    let mut c = rgb(&shape.stroke);
                    if color_swatch(ui, &mut c) {
                        style.stroke = Some(hex(c));
                    }
                    if !is_text {
                        let mut w = shape.stroke_width;
                        if ui
                            .add(egui::DragValue::new(&mut w).suffix(" mm").range(0.0..=100.0))
                            .changed()
                        {
                            style.stroke_width = Some(w);
                        }
                    }
                });
                ui.end_row();

                if matches!(
                    shape.geometry,
                    ShapeGeometry::Rect { .. } | ShapeGeometry::Polygon { .. }
                ) {
                    ui.label(weak("Fill"));
                    ui.horizontal(|ui| {
                        let mut filled = shape.fill.is_some();
                        let mut c = shape.fill.as_deref().map_or([200, 170, 120], rgb);
                        if ui.checkbox(&mut filled, "").changed() {
                            style.fill = Some(if filled { hex(c) } else { "none".into() });
                        }
                        if filled && color_swatch(ui, &mut c) {
                            style.fill = Some(hex(c));
                        }
                    });
                    ui.end_row();
                }

                ui.label(weak("Layer"));
                let layers: Vec<LayerView> = doc
                    .layout_view()
                    .layers
                    .into_iter()
                    .filter(|l| l.kind != LayerKindView::Track)
                    .collect();
                let current = layers
                    .iter()
                    .find(|l| l.id == shape.layer)
                    .map_or("?", |l| l.name.as_str());
                egui::ComboBox::from_id_salt("shape_layer")
                    .selected_text(current)
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for l in &layers {
                            if ui.selectable_label(l.id == shape.layer, &l.name).clicked() {
                                layer = Some(l.id);
                            }
                        }
                    });
                ui.end_row();
            });
        let changed = geometry.is_some()
            || layer.is_some()
            || style.stroke.is_some()
            || style.fill.is_some()
            || style.stroke_width.is_some();
        if changed {
            let r = doc.update_shape(id, geometry.as_ref(), &style, layer);
            self.report(r);
        }
    }

    // --- Layers ------------------------------------------------------------------------

    fn make_active(&mut self, id: u64, kind: LayerKindView) {
        self.layer_sel = Some(id);
        if kind == LayerKindView::Track {
            self.active_track = Some(id);
        } else {
            self.active_drawing = Some(id);
        }
    }

    /// Click on a layer: highlight it, and draw new items on it unless it
    /// holds generated benchwork.
    fn pick_layer(&mut self, id: u64, kind: LayerKindView, generated: bool) {
        if generated {
            self.layer_sel = Some(id);
        } else {
            self.make_active(id, kind);
        }
        self.sel.clear();
        self.dock.show(Pane::Properties);
    }

    fn layers(&mut self, ui: &mut egui::Ui, doc: &mut Document) {
        let layers = doc.layout_view().layers;
        let default_track = doc.layout().default_track_layer().0;
        let default_drawing = layers
            .iter()
            .find(|l| l.kind != LayerKindView::Track && l.generated.is_none())
            .map(|l| l.id);
        let mut action: Option<Deferred> = None;

        // Actions on the highlighted layer.
        egui::Frame::NONE
            .inner_margin(Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.menu_button(RichText::new("+ New layer").size(12.0), |ui| {
                        for (kind, name) in [
                            (LayerKindView::Above, "Above track (scenery, labels)"),
                            (LayerKindView::Track, "Track"),
                            (LayerKindView::Below, "Below track (base drawings)"),
                        ] {
                            if ui.button(name).clicked() {
                                let n = layers.len() + 1;
                                action = Some(Box::new(move |app, doc| {
                                    let r = doc.create_layer(&format!("Layer {n}"), kind, None);
                                    if let Some(l) = app.report(r) {
                                        app.make_active(l.id, kind);
                                        app.renaming = Some(Renaming::Layer(l.id, l.name));
                                    }
                                }));
                            }
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let Some(id) = self.layer_sel else {
                            ui.label(weak("Click a layer to draw on it").size(11.0));
                            return;
                        };
                        let generated = layers.iter().any(|l| l.id == id && l.generated.is_some());
                        if !generated
                            && icons::small(
                                ui,
                                Icon::Trash,
                                theme::text(),
                                "Delete layer (contents move to another layer)",
                            )
                            .clicked()
                        {
                            let track = layers
                                .iter()
                                .find(|l| l.id == id)
                                .map(|l| l.kind == LayerKindView::Track);
                            let fallback = layers
                                .iter()
                                .find(|o| o.id != id && Some(o.kind == LayerKindView::Track) == track)
                                .map(|o| o.id);
                            action = Some(Box::new(move |app, doc| {
                                let r = doc.delete_layer(id, fallback);
                                app.report(r);
                            }));
                        }
                        if icons::small(ui, Icon::Down, theme::text(), "Move down").clicked() {
                            action = Some(Box::new(move |app, doc| {
                                let r = doc.move_layer(id, false);
                                app.report(r);
                            }));
                        }
                        if icons::small(ui, Icon::Up, theme::text(), "Move up").clicked() {
                            action = Some(Box::new(move |app, doc| {
                                let r = doc.move_layer(id, true);
                                app.report(r);
                            }));
                        }
                    });
                });
            });

        // Top of the list draws on top.
        let mut section = None;
        for l in layers.iter().rev() {
            let id = l.id;
            let generated = l.generated.is_some();
            let group = match l.kind {
                LayerKindView::Above => "ABOVE TRACK",
                LayerKindView::Track => "TRACK",
                LayerKindView::Below => "BELOW TRACK",
            };
            if section != Some(group) {
                section = Some(group);
                egui::Frame::NONE
                    .inner_margin(Margin {
                        left: 10,
                        right: 8,
                        top: 6,
                        bottom: 2,
                    })
                    .show(ui, |ui| {
                        ui.label(weak(group).size(10.0));
                    });
            }
            // New items go to the active layers (bright name); the current
            // layer, clicked here or holding what was clicked on the plan,
            // is highlighted and is what the buttons and Properties act on.
            let active = if l.kind == LayerKindView::Track {
                self.active_track.unwrap_or(default_track) == id
            } else {
                self.active_drawing.or(default_drawing) == Some(id)
            };
            let current = self
                .layer_sel
                .unwrap_or(self.active_track.unwrap_or(default_track))
                == id;
            let row = list_row(ui, ("layer", id), current, |ui| {
                let eye = if l.visible { Icon::Eye } else { Icon::EyeOff };
                let eye_color = if l.visible {
                    theme::text()
                } else {
                    theme::text_weak()
                };
                if icons::small(ui, eye, eye_color, "Show / hide").clicked() {
                    let visible = !l.visible;
                    action = Some(Box::new(move |app, doc| {
                        let r = doc.update_layer(
                            id,
                            &LayerChanges {
                                visible: Some(visible),
                                ..Default::default()
                            },
                        );
                        app.report(r);
                    }));
                }
                let mut c = rgb(&l.color);
                if color_swatch(ui, &mut c) {
                    action = Some(Box::new(move |app, doc| {
                        let r = doc.update_layer(
                            id,
                            &LayerChanges {
                                color: Some(hex(c)),
                                ..Default::default()
                            },
                        );
                        app.report(r);
                    }));
                }
                match &mut self.renaming {
                    Some(Renaming::Layer(rid, name)) if *rid == id => {
                        let edit = ui.add(egui::TextEdit::singleline(name).desired_width(120.0));
                        edit.request_focus();
                        if edit.lost_focus() {
                            let name = name.clone();
                            action = Some(Box::new(move |app, doc| {
                                app.renaming = None;
                                if !name.trim().is_empty() {
                                    let r = doc.update_layer(
                                        id,
                                        &LayerChanges {
                                            name: Some(name.trim().to_owned()),
                                            ..Default::default()
                                        },
                                    );
                                    app.report(r);
                                }
                            }));
                        }
                    }
                    _ => {
                        if generated {
                            icons::small(
                                ui,
                                Icon::Bench,
                                theme::text_weak(),
                                "Generated from the track (Benchwork panel)",
                            );
                        }
                        let text = RichText::new(&l.name);
                        let text = if active { text.color(theme::strong()) } else { text };
                        let name = ui
                            .add(egui::Label::new(text).sense(Sense::click()).selectable(false))
                            .on_hover_text(if generated {
                                format!(
                                    "Generated benchwork · {} boards\nComes from the track; set it up in the Benchwork panel",
                                    l.items
                                )
                            } else {
                                format!(
                                    "{} · {} items{}\nDouble-click to rename",
                                    kind_label(l.kind),
                                    l.items,
                                    if active { " · new items go here" } else { "" }
                                )
                            });
                        if name.double_clicked() {
                            self.renaming = Some(Renaming::Layer(id, l.name.clone()));
                        } else if name.clicked() {
                            let kind = l.kind;
                            action = Some(Box::new(move |app, _| app.pick_layer(id, kind, generated)));
                        }
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (lock, color) = if l.locked {
                        (Icon::Lock, theme::warn())
                    } else {
                        (Icon::Unlock, theme::text_weak().gamma_multiply(0.7))
                    };
                    if icons::small(ui, lock, color, "Lock / unlock").clicked() {
                        let locked = !l.locked;
                        action = Some(Box::new(move |app, doc| {
                            let r = doc.update_layer(
                                id,
                                &LayerChanges {
                                    locked: Some(locked),
                                    ..Default::default()
                                },
                            );
                            app.report(r);
                        }));
                    }
                    ui.label(weak(l.items.to_string()).size(11.0));
                });
            });
            if row.clicked() {
                self.pick_layer(id, l.kind, generated);
            }
            let selection: Vec<u64> = self.sel.pieces.iter().copied().collect();
            let selected_shapes: Vec<u64> = self.sel.shapes.iter().copied().collect();
            let fallback = layers
                .iter()
                .find(|o| o.id != id && (o.kind == LayerKindView::Track) == (l.kind == LayerKindView::Track))
                .map(|o| o.id);
            let (name, kind) = (l.name.clone(), l.kind);
            row.context_menu(|ui| {
                if l.kind == LayerKindView::Track {
                    if ui
                        .add_enabled(
                            !selection.is_empty(),
                            egui::Button::new("Move selected pieces here"),
                        )
                        .clicked()
                    {
                        let pieces = selection.clone();
                        action = Some(Box::new(move |app, doc| {
                            let r = doc.move_pieces_to_layer(&pieces, id);
                            app.report(r);
                        }));
                    }
                } else if !generated
                    && ui
                        .add_enabled(
                            !selected_shapes.is_empty(),
                            egui::Button::new("Move selected shapes here"),
                        )
                        .clicked()
                {
                    let shapes = selected_shapes.clone();
                    action = Some(Box::new(move |app, doc| {
                        for s in shapes {
                            let r = doc.update_shape(s, None, &ShapeStyle::default(), Some(id));
                            if app.report(r).is_none() {
                                break;
                            }
                        }
                    }));
                }
                if !generated && ui.button("Draw new items here").clicked() {
                    action = Some(Box::new(move |app, _| app.make_active(id, kind)));
                }
                ui.separator();
                if ui.button("Rename").clicked() {
                    let name = name.clone();
                    action = Some(Box::new(move |app, _| {
                        app.renaming = Some(Renaming::Layer(id, name))
                    }));
                }
                if ui.button("Move up").clicked() {
                    action = Some(Box::new(move |app, doc| {
                        let r = doc.move_layer(id, true);
                        app.report(r);
                    }));
                }
                if ui.button("Move down").clicked() {
                    action = Some(Box::new(move |app, doc| {
                        let r = doc.move_layer(id, false);
                        app.report(r);
                    }));
                }
                ui.separator();
                if !generated && ui.button("Delete layer").clicked() {
                    action = Some(Box::new(move |app, doc| {
                        let r = doc.delete_layer(id, fallback);
                        app.report(r);
                    }));
                }
            });
        }
        if let Some(a) = action {
            a(self, doc);
        }
    }

    // --- Blocks ------------------------------------------------------------------------

    fn blocks(&mut self, ui: &mut egui::Ui, doc: &mut Document) {
        egui::Frame::NONE
            .inner_margin(Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if icons::labeled(
                        ui,
                        Icon::Plus,
                        "From selection",
                        !self.sel.pieces.is_empty(),
                        "Make a block of the selected pieces (B)",
                    )
                    .clicked()
                    {
                        self.block_from_selection(doc);
                    }
                });
            });
        let view = doc.layout_view();
        let (blocks, areas) = (view.blocks, view.areas);
        if blocks.is_empty() {
            padded(ui, |ui| {
                ui.label(weak(
                    "No blocks yet. Select the pieces of a track section and make a block of them; \
                     leave turnouts out.",
                ));
            });
            return;
        }
        let mut action: Option<Deferred> = None;
        for b in &blocks {
            let id = b.id;
            let selected = !b.pieces.is_empty()
                && self.sel.pieces.len() == b.pieces.len()
                && b.pieces.iter().all(|p| self.sel.pieces.contains(p));
            let row = list_row(ui, ("block", id), selected, |ui| {
                let mut c = rgb(&b.color);
                if color_swatch(ui, &mut c) {
                    action = Some(Box::new(move |app, doc| {
                        let r = doc.update_block(
                            id,
                            &BlockChanges {
                                color: Some(hex(c)),
                                ..Default::default()
                            },
                        );
                        app.report(r);
                    }));
                }
                match &mut self.renaming {
                    Some(Renaming::Block(rid, name)) if *rid == id => {
                        let edit = ui.add(egui::TextEdit::singleline(name).desired_width(120.0));
                        edit.request_focus();
                        if edit.lost_focus() {
                            let name = name.clone();
                            action = Some(Box::new(move |app, doc| {
                                app.renaming = None;
                                if !name.trim().is_empty() {
                                    let r = doc.update_block(
                                        id,
                                        &BlockChanges {
                                            name: Some(name.trim().to_owned()),
                                            ..Default::default()
                                        },
                                    );
                                    app.report(r);
                                }
                            }));
                        }
                    }
                    _ => {
                        let name = ui
                            .add(egui::Label::new(&b.name).sense(Sense::click()).selectable(false))
                            .on_hover_text("Click to select its pieces, double-click to rename");
                        if name.double_clicked() {
                            self.renaming = Some(Renaming::Block(id, b.name.clone()));
                        } else if name.clicked() {
                            action = Some(select_block(b.pieces.clone()));
                        }
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icons::small(
                        ui,
                        Icon::Trash,
                        theme::text_weak(),
                        "Delete block (keeps the track)",
                    )
                    .clicked()
                    {
                        action = Some(Box::new(move |app, doc| {
                            let r = doc.delete_block(id);
                            app.report(r);
                        }));
                    }
                    let current = b
                        .feedback
                        .map(|f| format!("{}/{}", f.module, f.contact))
                        .unwrap_or_default();
                    let r = ui
                        .scope(|ui| text_field(ui, &format!("block_s88_{id}"), &current, "s88", 38.0))
                        .inner;
                    if let Some(text) = r {
                        action = Some(Box::new(move |app, doc| match parse_contact(&text) {
                            Some(feedback) => {
                                let r = doc.update_block(
                                    id,
                                    &BlockChanges {
                                        feedback: Some(feedback),
                                        ..Default::default()
                                    },
                                );
                                app.report(r);
                            }
                            None => {
                                app.message = Some(format!(
                                    "'{text}' isn't an s88 contact: write module/contact, e.g. 2/5"
                                ));
                            }
                        }));
                    }
                    if let Some(area) = area_picker(ui, ("block_area", id), b.area, &areas, 90.0) {
                        action = Some(Box::new(move |app, doc| {
                            let r = doc.update_block(
                                id,
                                &BlockChanges {
                                    area: Some(area),
                                    ..Default::default()
                                },
                            );
                            app.report(r);
                        }));
                    }
                    ui.label(weak(format!("{} pc · {:.0} mm", b.pieces.len(), b.length_mm)).size(11.0));
                });
            });
            if row.clicked() {
                action = Some(select_block(b.pieces.clone()));
            }
            let selection: Vec<u64> = self.sel.pieces.iter().copied().collect();
            row.context_menu(|ui| {
                if ui.button("Select its pieces").clicked() {
                    action = Some(select_block(b.pieces.clone()));
                }
                if ui
                    .add_enabled(!selection.is_empty(), egui::Button::new("Add selected pieces"))
                    .clicked()
                {
                    let pieces = selection.clone();
                    action = Some(Box::new(move |app, doc| {
                        let r = doc.set_pieces_block(&pieces, Some(id));
                        app.report(r);
                    }));
                }
                let inside: Vec<u64> = selection
                    .iter()
                    .copied()
                    .filter(|p| b.pieces.contains(p))
                    .collect();
                if ui
                    .add_enabled(!inside.is_empty(), egui::Button::new("Remove selected pieces"))
                    .clicked()
                {
                    action = Some(Box::new(move |app, doc| {
                        let r = doc.set_pieces_block(&inside, None);
                        app.report(r);
                    }));
                }
                ui.separator();
                if ui.button("Rename").clicked() {
                    let name = b.name.clone();
                    action = Some(Box::new(move |app, _| {
                        app.renaming = Some(Renaming::Block(id, name))
                    }));
                }
                if ui.button("Delete block").clicked() {
                    action = Some(Box::new(move |app, doc| {
                        let r = doc.delete_block(id);
                        app.report(r);
                    }));
                }
            });
        }
        if let Some(a) = action {
            a(self, doc);
        }
    }

    // --- Heights -------------------------------------------------------------------------

    /// Areas (stations, shadow stations, junctions) and the turnouts in
    /// them, with their names. Grouping and naming can be worked out from
    /// the track.
    fn turnouts(&mut self, ui: &mut egui::Ui, doc: &mut Document) {
        let view = doc.layout_view();
        let switches: Vec<&PieceView> = view.pieces.iter().filter(|p| p.switch.is_some()).collect();
        let rename_id = ui.scope_id().with("rename_all");
        let mut rename_all = ui.data(|d| d.get_temp::<bool>(rename_id)).unwrap_or(false);
        padded(ui, |ui| {
            ui.label(weak(
                "An area is a part of the layout: a station, a shadow station, the line. \
                 Its blocks and turnouts are listed under it.",
            ));
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("Group from track")
                    .on_hover_text(
                        "Make areas from the track: turnouts between the same station tracks (blocks) \
                         form one area, named after the tracks. Turnouts already in an area stay there.",
                    )
                    .clicked()
                {
                    let areas = doc.group_switches(false);
                    self.message = Some(if areas.is_empty() {
                        "Every turnout is in an area already.".into()
                    } else {
                        format!(
                            "Grouped turnouts into {}.",
                            areas
                                .iter()
                                .map(|a| a.name.clone())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    });
                }
                if ui
                    .button("Name automatically")
                    .on_hover_text("Area code and number, left to right: SS1-1, SS1-2; W1 outside an area")
                    .clicked()
                {
                    let n = doc.name_switches(rename_all).len();
                    self.message = Some(format!("Named {n} turnout(s)."));
                }
            });
            if ui
                .checkbox(&mut rename_all, "also rename named turnouts")
                .changed()
            {
                ui.data_mut(|d| d.insert_temp(rename_id, rename_all));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(weak("New area"));
                if let Some(name) = edit_text(ui, "new_area", "", "e.g. Shadow station 1", 160.0)
                    && !name.is_empty()
                {
                    let r = doc.create_area(&name, None);
                    self.report(r);
                }
            });
        });
        let mut groups: Vec<(Option<&railcraft_document::AreaView>, Vec<&PieceView>)> = view
            .areas
            .iter()
            .map(|a| {
                let mut list: Vec<&PieceView> = a
                    .switches
                    .iter()
                    .filter_map(|id| switches.iter().copied().find(|p| p.id == *id))
                    .collect();
                list.dedup_by_key(|p| p.id);
                (Some(a), list)
            })
            .collect();
        let loose: Vec<&PieceView> = switches
            .iter()
            .copied()
            .filter(|p| p.switch.as_ref().is_some_and(|s| s.area.is_none()))
            .collect();
        let loose_blocks = view.blocks.iter().any(|b| b.area.is_none());
        if !loose.is_empty() || loose_blocks {
            groups.push((None, loose));
        }
        for (area, list) in groups {
            padded(ui, |ui| {
                ui.add_space(4.0);
                match area {
                    Some(a) => {
                        ui.horizontal(|ui| {
                            if let Some(name) =
                                edit_text(ui, &format!("area_name_{}", a.id), &a.name, "name", 130.0)
                            {
                                let r = doc.update_area(a.id, Some(&name), None);
                                self.report(r);
                            }
                            if let Some(code) =
                                edit_text(ui, &format!("area_code_{}", a.id), &a.code, "code", 44.0)
                            {
                                let r = doc.update_area(a.id, None, Some(&code));
                                self.report(r);
                            }
                            if icons::small(
                                ui,
                                Icon::Trash,
                                theme::text_weak(),
                                "Delete the area (its turnouts stay)",
                            )
                            .clicked()
                            {
                                let r = doc.delete_area(a.id);
                                self.report(r);
                            }
                        });
                    }
                    None => {
                        ui.label(RichText::new("Not in an area").strong());
                    }
                }
                self.area_blocks(ui, doc, area.map(|a| a.id), &view.blocks);
                if !list.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        ui.label(weak("Turnouts").size(11.0));
                    });
                }
                for p in list {
                    let sw = p.switch.as_ref().expect("switches only");
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        if let Some(name) = edit_text(
                            ui,
                            &format!("switch_list_name_{}", p.id),
                            sw.name.as_deref().unwrap_or(""),
                            &format!("#{}", p.id),
                            90.0,
                        ) {
                            let r = doc.update_switch(
                                p.id,
                                &SwitchChanges {
                                    name: Some(name),
                                    area: None,
                                },
                            );
                            self.report(r);
                        }
                        let selected = self.sel.pieces.len() == 1 && self.sel.pieces.contains(&p.id);
                        if ui
                            .selectable_label(selected, weak(format!("{} · {}", p.article, p.name)))
                            .on_hover_text("Select it on the plan")
                            .clicked()
                        {
                            self.sel = crate::selection::Selection {
                                pieces: [p.id].into(),
                                ..Default::default()
                            };
                        }
                    });
                }
            });
        }
    }

    /// The blocks of an area (or of none), and a way to add one.
    fn area_blocks(
        &mut self,
        ui: &mut egui::Ui,
        doc: &mut Document,
        area: Option<u64>,
        blocks: &[railcraft_document::BlockView],
    ) {
        let inside: Vec<_> = blocks.iter().filter(|b| b.area == area).collect();
        ui.horizontal_wrapped(|ui| {
            ui.add_space(10.0);
            ui.label(weak("Blocks").size(11.0));
            for b in &inside {
                let r = ui.selectable_label(false, &b.name).on_hover_text(match area {
                    Some(_) => "Click to select its pieces; right-click to take it out of the area",
                    None => "Click to select its pieces",
                });
                if r.clicked() {
                    self.sel = crate::selection::Selection {
                        pieces: b.pieces.iter().copied().collect(),
                        ..Default::default()
                    };
                }
                if area.is_some() && r.secondary_clicked() {
                    let res = doc.update_block(
                        b.id,
                        &BlockChanges {
                            area: Some(0),
                            ..Default::default()
                        },
                    );
                    self.report(res);
                }
            }
            if inside.is_empty() {
                ui.label(weak("none").size(11.0));
            }
            let Some(area) = area else { return };
            let others: Vec<_> = blocks.iter().filter(|b| b.area != Some(area)).collect();
            if others.is_empty() {
                return;
            }
            let mut add = None;
            egui::ComboBox::from_id_salt(("add_block_to_area", area))
                .selected_text("+ block")
                .width(70.0)
                .show_ui(ui, |ui| {
                    for b in others {
                        if ui.selectable_label(false, &b.name).clicked() {
                            add = Some(b.id);
                        }
                    }
                });
            if let Some(b) = add {
                let r = doc.update_block(
                    b,
                    &BlockChanges {
                        area: Some(area),
                        ..Default::default()
                    },
                );
                self.report(r);
            }
        });
    }

    fn benchwork(&mut self, ui: &mut egui::Ui, doc: &mut Document) {
        let view = doc.benchwork_view(false);
        let mut s = view.settings;
        let before = s;
        // Track bed of the current system, for the automatic widths.
        let half_bed = doc.systems()[self.current_system].gauge * 2.4 / 2.0;
        ui.checkbox(&mut s.enabled, "Generate benchwork from the track");
        if !s.enabled {
            ui.add_space(4.0);
            ui.label(weak(
                "Builds modules, frame, legs, roadbed and risers under the track, following its heights.",
            ));
        } else {
            ui.horizontal(|ui| {
                ui.radio_value(&mut s.style, BenchStyle::Table, "Table")
                    .on_hover_text("Plywood top on a frame; raised track on roadbed and risers");
                ui.radio_value(&mut s.style, BenchStyle::OpenGrid, "Open grid")
                    .on_hover_text("Frame without a top; all track on cut-out roadbed on risers");
            });
            ui.add_space(2.0);
            let mm = |ui: &mut egui::Ui, v: &mut f64, lo: f64, hi: f64| {
                ui.add(egui::DragValue::new(v).suffix(" mm").speed(1.0).range(lo..=hi));
            };
            egui::Grid::new("bench_settings")
                .num_columns(2)
                .spacing([10.0, 5.0])
                .show(ui, |ui| {
                    ui.label(weak("Top height"))
                        .on_hover_text("Floor to the surface under track at height 0");
                    mm(ui, &mut s.top_height, 100.0, 2000.0);
                    ui.end_row();
                    ui.label(weak("Module max"));
                    ui.horizontal(|ui| {
                        mm(ui, &mut s.max_module_length, 200.0, 3000.0);
                        ui.label("×");
                        mm(ui, &mut s.max_module_width, 200.0, s.max_module_length);
                    });
                    ui.end_row();
                    ui.label(weak("Modules"));
                    ui.checkbox(&mut s.fill_rest, "fill in the rest automatically")
                        .on_hover_text(
                            "Generate modules for track outside the ones you draw (M). \
                             Off: that track is flagged instead.",
                        );
                    ui.end_row();
                    for layer in [
                        BenchLayer::Frame,
                        BenchLayer::Top,
                        BenchLayer::Roadbed,
                        BenchLayer::Risers,
                        BenchLayer::Trackbed,
                    ] {
                        bench_rows(ui, layer, &mut s, half_bed);
                    }
                    ui.label(weak("Show"));
                    ui.checkbox(&mut self.canvas.show_benchwork, "on the canvas");
                    ui.end_row();
                });
        }
        if s != before {
            let result = doc.set_benchwork(bench_changes(&s));
            if s.enabled && !before.enabled {
                self.canvas.show_benchwork = true;
            }
            self.report(result);
            return;
        }
        if !s.enabled {
            return;
        }

        // The modules: drawn ones to select and edit, generated ones as made.
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Modules").strong());
            if ui
                .small_button("Draw one (M)")
                .on_hover_text("Drag a rectangle on the plan: you decide where the joints are")
                .clicked()
            {
                self.canvas.set_tool(Tool::Module);
            }
        });
        for m in &view.modules {
            let size = format!("{:.0} × {:.0}", m.x2 - m.x1, m.y2 - m.y1);
            match m.id {
                Some(id) => {
                    let mut text = format!("{}  ·  {size}", m.name);
                    if m.own_height {
                        text += &format!("  ·  {:.0} high", m.top_height);
                    }
                    if m.own_style {
                        text += if m.style == BenchStyle::OpenGrid {
                            "  ·  open grid"
                        } else {
                            "  ·  table"
                        };
                    }
                    if m.by_hand {
                        text += "  ·  by hand";
                    }
                    if ui
                        .selectable_label(self.sel.module == Some(id), text)
                        .on_hover_text("Drawn by hand: click to select and edit it")
                        .clicked()
                    {
                        self.sel = crate::selection::Selection::module(id, None);
                        self.canvas.show_benchwork = true;
                    }
                }
                None => {
                    ui.label(weak(format!("{}  ·  {size}  ·  generated", m.name)));
                }
            }
        }

        ui.add_space(8.0);
        let timber: f64 = view.timber.iter().map(|t| t.metres).sum();
        ui.label(format!(
            "{} modules · {} parts · {:.1} m timber · {:.2} m² plywood",
            view.modules.len(),
            view.part_count,
            timber,
            view.plywood_m2
        ));
        ui.add_space(4.0);
        if view.warnings.is_empty() {
            ui.label(RichText::new("No problems found").color(theme::ok()));
        }
        for w in &view.warnings {
            let text = RichText::new(&w.message).color(theme::warn());
            if ui
                .add(egui::Label::new(text).sense(Sense::click()))
                .on_hover_text("Click to select the pieces")
                .clicked()
            {
                self.sel = Selection {
                    pieces: w.pieces.iter().copied().collect(),
                    ..Default::default()
                };
            }
        }

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Cut list").strong());
            if ui
                .small_button("Copy")
                .on_hover_text("Copy the cut list as CSV")
                .clicked()
            {
                let mut csv = String::from("part,material,length_mm,width_mm,count\n");
                for c in &view.cut_list {
                    csv += &format!(
                        "{},{},{},{},{}\n",
                        c.part, c.material, c.length_mm, c.width_mm, c.count
                    );
                }
                ui.ctx().copy_text(csv);
            }
        });
        egui::Grid::new("cut_list")
            .num_columns(3)
            .spacing([10.0, 3.0])
            .show(ui, |ui| {
                let mut material = "";
                for c in &view.cut_list {
                    if c.material != material {
                        material = &c.material;
                        ui.label(weak(material));
                        ui.end_row();
                    }
                    ui.label(&c.part);
                    let size = if c.kind == BenchPartKind::Trackbed {
                        format!("{:.1} m × {:.0}", c.length_mm / 1000.0, c.width_mm)
                    } else if c.kind == BenchPartKind::Riser {
                        format!("{:.0} high × {:.0}", c.length_mm, c.width_mm)
                    } else if c.kind.is_sheet() {
                        format!("{:.0} × {:.0}", c.length_mm, c.width_mm)
                    } else {
                        format!("{:.0}", c.length_mm)
                    };
                    ui.label(RichText::new(size).monospace());
                    ui.label(format!("× {}", c.count));
                    ui.end_row();
                }
            });
        for t in &view.timber {
            ui.label(weak(format!("{}: {:.1} m", t.material, t.metres)));
        }
    }

    fn heights(&mut self, ui: &mut egui::Ui, doc: &mut Document) {
        let rules = doc.layout_view().height_rules;
        let (mut grade, mut clearance) = (rules.max_grade_percent, rules.min_clearance_mm);
        egui::Grid::new("rules")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                ui.label(weak("Max grade"));
                let a = ui.add(
                    egui::DragValue::new(&mut grade)
                        .suffix(" %")
                        .speed(0.1)
                        .range(0.0..=20.0),
                );
                ui.end_row();
                ui.label(weak("Clearance"));
                let b = ui.add(
                    egui::DragValue::new(&mut clearance)
                        .suffix(" mm")
                        .speed(1.0)
                        .range(0.0..=500.0),
                );
                ui.end_row();
                ui.label(weak("Labels"));
                ui.checkbox(&mut self.canvas.show_heights, "show on canvas (H)");
                ui.end_row();
                if a.changed() || b.changed() {
                    doc.set_height_rules(Some(grade), Some(clearance));
                }
            });
        let (lo, hi) = doc.heights().range();
        ui.add_space(4.0);
        ui.label(weak(format!(
            "Track runs from {lo:.1} to {hi:.1} mm. Fix heights in Properties; the rest follows."
        )));
        ui.add_space(6.0);
        let conflicts = doc.layout_view().conflicts;
        if conflicts.is_empty() {
            ui.label(RichText::new("No height conflicts").color(theme::ok()));
            return;
        }
        for c in conflicts {
            let text = RichText::new(&c.message).color(theme::error());
            if ui
                .add(egui::Label::new(text).sense(Sense::click()))
                .on_hover_text("Click to select the pieces")
                .clicked()
            {
                self.sel = Selection {
                    pieces: c.pieces.iter().copied().collect(),
                    ..Default::default()
                };
                self.canvas.show_heights = true;
            }
            ui.add_space(2.0);
        }
    }
}

fn select_block(pieces: Vec<u64>) -> Deferred {
    Box::new(move |app, _doc| {
        app.sel = Selection {
            pieces: pieces.into_iter().collect(),
            ..Default::default()
        };
        if app.canvas.color_mode == ColorMode::Layer {
            app.canvas.color_mode = ColorMode::Block;
        }
    })
}

/// A change to a module's legs from its Properties.
enum LegEdit {
    Add(f64, f64),
    Move(usize, f64, f64),
    Remove(usize),
}

/// A text field that commits when it loses focus (Enter or clicking
/// away): returns the new text then, if it changed. While it is being
/// edited the draft is kept, so changes from elsewhere don't overwrite it.
pub(crate) fn text_field(
    ui: &mut egui::Ui,
    key: &str,
    current: &str,
    hint: &str,
    width: f32,
) -> Option<String> {
    let id = ui.make_persistent_id(("text_field", key));
    let mut draft: String = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| current.to_owned());
    let r = ui.add(
        egui::TextEdit::singleline(&mut draft)
            .id(id.with("field"))
            .hint_text(hint)
            .desired_width(width),
    );
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, draft.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        if draft.trim() != current {
            return Some(draft.trim().to_owned());
        }
    }
    None
}

/// All benchwork settings as changes, to send them back after editing.
fn bench_changes(s: &BenchworkSettings) -> BenchworkChanges {
    BenchworkChanges {
        enabled: Some(s.enabled),
        style: Some(s.style),
        top_height: Some(s.top_height),
        margin: Some(s.margin),
        max_module_length: Some(s.max_module_length),
        max_module_width: Some(s.max_module_width),
        timber_thickness: Some(s.timber_thickness),
        timber_depth: Some(s.timber_depth),
        joist_spacing: Some(s.joist_spacing),
        leg_size: Some(s.leg_size),
        leg_spacing: Some(s.leg_spacing),
        sheet_thickness: Some(s.sheet_thickness),
        roadbed_margin: Some(s.roadbed_margin),
        grid_drop: Some(s.grid_drop),
        riser_spacing: Some(s.riser_spacing),
        min_riser: Some(s.min_riser),
        trackbed: Some(s.trackbed),
        trackbed_thickness: Some(s.trackbed_thickness),
        trackbed_margin: Some(s.trackbed_margin),
        roadbed_width: Some(s.roadbed_width.unwrap_or(0.0)),
        trackbed_width: Some(s.trackbed_width.unwrap_or(0.0)),
        fill_rest: Some(s.fill_rest),
    }
}

/// The settings that shape one benchwork layer, as rows of a two-column
/// grid: the Benchwork panel shows them all, a layer's Properties its own.
fn bench_rows(ui: &mut egui::Ui, layer: BenchLayer, s: &mut BenchworkSettings, half_bed: f64) {
    let mm = |ui: &mut egui::Ui, v: &mut f64, lo: f64, hi: f64| {
        ui.add(egui::DragValue::new(v).suffix(" mm").speed(1.0).range(lo..=hi));
    };
    match layer {
        BenchLayer::Frame => {
            ui.label(weak("Edge margin"))
                .on_hover_text("Frame edge beyond the track bed");
            mm(ui, &mut s.margin, 0.0, 500.0);
            ui.end_row();
            ui.label(weak("Timber"));
            ui.horizontal(|ui| {
                mm(ui, &mut s.timber_thickness, 5.0, 100.0);
                ui.label("×");
                mm(ui, &mut s.timber_depth, 10.0, 300.0);
            });
            ui.end_row();
            ui.label(weak("Joists every"));
            mm(ui, &mut s.joist_spacing, 100.0, 1000.0);
            ui.end_row();
            ui.label(weak("Legs"));
            ui.horizontal(|ui| {
                mm(ui, &mut s.leg_size, 10.0, 150.0);
                ui.label(weak("every"));
                mm(ui, &mut s.leg_spacing, 200.0, 3000.0);
            });
            ui.end_row();
        }
        BenchLayer::Top => {
            if s.style == BenchStyle::OpenGrid {
                ui.label(weak("Table top"));
                ui.label(weak("none: the layout is an open grid"));
                ui.end_row();
            }
            ui.label(weak("Plywood"))
                .on_hover_text("For the top and the roadbed");
            mm(ui, &mut s.sheet_thickness, 3.0, 40.0);
            ui.end_row();
        }
        BenchLayer::Roadbed => {
            ui.label(weak("Roadbed width")).on_hover_text(
                "Width of the plywood roadbed under a single track. Auto: the track bed plus a margin each side",
            );
            let auto = 2.0 * (half_bed + s.roadbed_margin);
            width_setting(ui, &mut s.roadbed_width, auto);
            ui.end_row();
        }
        BenchLayer::Risers => {
            if s.style == BenchStyle::OpenGrid {
                ui.label(weak("Frame to roadbed")).on_hover_text(
                    "From the top of the frame to the top of the roadbed under track at height 0. \
                     Higher track gets longer risers.",
                );
                ui.horizontal(|ui| {
                    mm(ui, &mut s.grid_drop, 0.0, 500.0);
                    ui.label(weak(format!("risers {:.0} mm", s.grid_drop - s.sheet_thickness)));
                });
            } else {
                ui.label(weak("Risers every"))
                    .on_hover_text("Under raised track on the table");
                mm(ui, &mut s.riser_spacing, 50.0, 1000.0);
            }
            ui.end_row();
            ui.label(weak("Shortest riser"));
            mm(ui, &mut s.min_riser, 0.0, 200.0);
            ui.end_row();
        }
        BenchLayer::Trackbed => {
            ui.label(weak("Trackbed")).on_hover_text(
                "Cork underlay under the track. Auto: not under track with its own ballast bed (Märklin C)",
            );
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("trackbed")
                    .width(64.0)
                    .selected_text(match s.trackbed {
                        TrackbedMode::Auto => "Auto",
                        TrackbedMode::On => "On",
                        TrackbedMode::Off => "Off",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut s.trackbed, TrackbedMode::Auto, "Auto");
                        ui.selectable_value(&mut s.trackbed, TrackbedMode::On, "On");
                        ui.selectable_value(&mut s.trackbed, TrackbedMode::Off, "Off");
                    });
                if s.trackbed != TrackbedMode::Off {
                    ui.add(
                        egui::DragValue::new(&mut s.trackbed_thickness)
                            .suffix(" mm")
                            .speed(0.1)
                            .range(0.5..=20.0),
                    );
                }
            });
            ui.end_row();
            if s.trackbed != TrackbedMode::Off {
                ui.label(weak("Trackbed width")).on_hover_text(
                    "Width of the cork underlay under a single track. Auto: the track bed plus a margin each side",
                );
                let auto = 2.0 * (half_bed + s.trackbed_margin);
                width_setting(ui, &mut s.trackbed_width, auto);
                ui.end_row();
            }
        }
    }
}

fn padded(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE.inner_margin(Margin::same(10)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        content(ui);
    });
}

fn parts_list(ui: &mut egui::Ui, doc: &Document) {
    let parts = doc.parts_list();
    if parts.is_empty() {
        ui.label(weak("No track yet."));
        return;
    }
    egui::Grid::new("parts")
        .striped(true)
        .num_columns(3)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            ui.label(weak("Article"));
            ui.label(weak("Name"));
            ui.label(weak("Qty"));
            ui.end_row();
            for p in &parts {
                ui.label(RichText::new(&p.article).monospace())
                    .on_hover_text(&p.system);
                ui.label(&p.name);
                ui.label(p.count.to_string());
                ui.end_row();
            }
            ui.label("");
            ui.label(RichText::new("Total").strong());
            ui.label(RichText::new(parts.iter().map(|p| p.count).sum::<usize>().to_string()).strong());
            ui.end_row();
        });
}

/// A width that is automatic (`None`) or set: the field shows the width in
/// use; editing it sets it, "Auto" goes back.
fn width_setting(ui: &mut egui::Ui, value: &mut Option<f64>, auto: f64) {
    ui.horizontal(|ui| {
        let mut w = value.unwrap_or(auto);
        if ui
            .add(
                egui::DragValue::new(&mut w)
                    .suffix(" mm")
                    .speed(1.0)
                    .range(10.0..=500.0),
            )
            .changed()
        {
            *value = Some(w);
        }
        if value.is_some() {
            if ui
                .small_button("Auto")
                .on_hover_text("Track bed plus a margin each side")
                .clicked()
            {
                *value = None;
            }
        } else {
            ui.label(weak("auto"));
        }
    });
}
