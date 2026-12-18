//! The open layout document and every operation on it.
//!
//! The GUI and the MCP server are both thin front ends over [`Document`]:
//! operations take explicit ids, return serializable views and fail with
//! errors that say how to recover. Angles in this API are in degrees,
//! counter-clockwise; positions in millimetres with y up.

mod views;

pub use railcraft_core::switches::{
    AccessoryProtocol, DEFAULT_SWITCH_TIME_MS, Port, SwitchControl, SwitchPosition,
};
pub use railcraft_core::{BenchPartKind, FeedbackContact, NetTransport, StationSettings, TrackSupport};
pub use views::*;

use railcraft_catalog::{CatalogPiece, Category, TrackSystem, builtin_systems};
use railcraft_core::{
    AreaId, Benchwork, BlockId, Color, HeightConflict, HeightReport, LayerId, LayerKind, Layout,
    PieceGeometry, PieceId, PlacedPiece, Pose, Segment, ShapeId, Slips, attach_piece, autoconnect, benchwork,
    flip_piece, heights, joined_to, snap::free_connectors,
};
use railcraft_fileformat::{DesignFile, FileError};
pub use railcraft_model::export::ModelFormat;
pub use railcraft_model::{ModelGroup, Scene};
use railcraft_model::{ModelInput, TrackLook, export};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The document shared between the GUI and the MCP server.
pub type SharedDocument = Arc<Mutex<Document>>;

#[derive(Debug, thiserror::Error)]
pub enum OpError {
    #[error("unknown track system '{0}'; list_track_systems shows the available systems")]
    UnknownSystem(String),
    #[error("track system '{system}' has no article '{article}'; list_pieces shows its pieces")]
    UnknownArticle { system: String, article: String },
    #[error("unknown category '{0}'; use straight, curve, turnout or crossing")]
    UnknownCategory(String),
    #[error("no piece with id {0} on the layout; get_layout lists the pieces")]
    UnknownPiece(u64),
    #[error("no layer with id {0}; get_layout lists the layers")]
    UnknownLayer(u64),
    #[error("no block with id {0}; get_layout lists the blocks")]
    UnknownBlock(u64),
    #[error("no area with id {0}; get_layout lists the areas")]
    UnknownArea(u64),
    #[error("{0}")]
    NameTaken(String),
    #[error("invalid feedback contact: {0}")]
    InvalidFeedback(String),
    #[error("no shape with id {0}; get_layout lists the shapes")]
    UnknownShape(u64),
    #[error(
        "no module drawn by hand with id {0}; get_benchwork lists the modules (generated ones have no id)"
    )]
    UnknownModule(u64),
    #[error("module {module} has no leg {leg} (it has {count}); get_benchwork lists them")]
    UnknownLeg { module: u64, leg: usize, count: usize },
    #[error("invalid module: {0}")]
    InvalidModule(String),
    #[error("module {module} has no board {board}; get_benchwork lists its boards")]
    UnknownBoard { module: u64, board: u64 },
    #[error("invalid board: {0}")]
    InvalidBoard(String),
    #[error("piece {piece} has no connector {connector} (it has {count})")]
    UnknownConnector {
        piece: u64,
        connector: usize,
        count: usize,
    },
    #[error("article {article} has no connector {connector} (it has {count})")]
    UnknownNewConnector {
        article: String,
        connector: usize,
        count: usize,
    },
    #[error(
        "connector {connector} of piece {piece} is already joined to piece {other}; pick an open end from get_layout"
    )]
    ConnectorInUse {
        piece: u64,
        connector: usize,
        other: u64,
    },
    #[error("give either attach_to (an open end) or position, not both")]
    AmbiguousPlacement,
    #[error("the layout already has pieces: give attach_to (an open end from get_layout) or position")]
    NeedPlacement,
    #[error("layer '{0}' is locked; unlock it with update_layer first")]
    LayerLocked(String),
    #[error("layer '{name}' is a {kind} layer; {needed}")]
    WrongLayerKind {
        name: String,
        kind: &'static str,
        needed: &'static str,
    },
    #[error("a layout needs at least one track layer")]
    LastTrackLayer,
    #[error(
        "layer '{0}' holds generated benchwork: it can't be drawn on or deleted (switch benchwork off with set_benchwork to remove it)"
    )]
    GeneratedLayer(String),
    #[error(
        "layer '{name}' still holds {items} item(s); give move_to (another layer of the same kind) or delete them first"
    )]
    LayerNotEmpty { name: String, items: usize },
    #[error("invalid colour '{0}'; use \"#rrggbb\"")]
    InvalidColor(String),
    #[error("{0}")]
    NoConnection(String),
    #[error("piece {piece} end {connector} is not an open end; get_layout lists open_ends")]
    NotOpenEnd { piece: u64, connector: usize },
    #[error("no pieces given")]
    NoPieces,
    #[error("piece {piece}: {message}")]
    Switch { piece: u64, message: String },
    #[error("invalid shape: {0}")]
    InvalidShape(String),
    #[error("invalid benchwork setting: {0}")]
    InvalidSetting(String),
    #[error("{0}")]
    Export(String),
    #[error("the layout has never been saved: give a path")]
    NoPath,
    #[error(transparent)]
    File(#[from] FileError),
}

pub struct Document {
    systems: Vec<TrackSystem>,
    layout: Layout,
    path: Option<PathBuf>,
    dirty: bool,
    revision: u64,
    /// Counts layouts opened or started (from the window or an agent), so
    /// a front end knows when to fit the view to a new plan.
    loaded: u64,
    report: HeightReport,
    bench: Benchwork,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

fn parse_color(s: &str) -> Result<Color, OpError> {
    Color::from_hex(s).ok_or_else(|| OpError::InvalidColor(s.to_owned()))
}

fn kind_name(k: LayerKind) -> &'static str {
    match k {
        LayerKind::Below => "below-track",
        LayerKind::Track => "track",
        LayerKind::Above => "above-track",
    }
}

impl Document {
    pub fn new() -> Self {
        Self::with_layout(Layout::new("Untitled"))
    }

    fn with_layout(layout: Layout) -> Self {
        let report = heights::solve(&layout);
        let mut doc = Self {
            systems: builtin_systems(),
            layout,
            path: None,
            dirty: false,
            revision: 0,
            loaded: 0,
            report,
            bench: Benchwork::default(),
        };
        doc.build_benchwork();
        doc
    }

    pub fn shared(self) -> SharedDocument {
        Arc::new(Mutex::new(self))
    }

    /// Increases with every change, so front ends can tell when to redraw.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Changes each time a layout is opened or a new one started.
    pub fn loaded(&self) -> u64 {
        self.loaded
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn systems(&self) -> &[TrackSystem] {
        &self.systems
    }

    /// Heights and height conflicts, kept up to date with every change.
    pub fn heights(&self) -> &HeightReport {
        &self.report
    }

    /// File the layout was last saved to or opened from.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn has_unsaved_changes(&self) -> bool {
        self.dirty
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.touched();
    }

    /// Something visible changed (not necessarily the file contents).
    fn touched(&mut self) {
        self.revision += 1;
        self.report = heights::solve(&self.layout);
        self.build_benchwork();
    }

    fn build_benchwork(&mut self) {
        let settings = self.layout.benchwork;
        self.bench = if settings.enabled {
            let systems = &self.systems;
            let bed = |p: &PlacedPiece| {
                let system = p.article.split_once('/').map_or("", |(s, _)| s);
                let sys = systems.iter().find(|s| s.id == system);
                benchwork::TrackInfo {
                    bed_width: sys.map_or(16.5, |s| s.gauge) * 2.4,
                    ballasted: sys.is_some_and(|s| s.ballasted),
                }
            };
            benchwork::generate(&self.layout, &self.report, &settings, &bed)
        } else {
            Benchwork::default()
        };
    }

    /// The generated benchwork (empty unless enabled).
    pub fn benchwork(&self) -> &Benchwork {
        &self.bench
    }

    fn system(&self, id: &str) -> Result<&TrackSystem, OpError> {
        self.systems
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| OpError::UnknownSystem(id.to_owned()))
    }

    fn catalog_piece(&self, system: &str, article: &str) -> Result<&CatalogPiece, OpError> {
        self.system(system)?
            .piece(article)
            .ok_or_else(|| OpError::UnknownArticle {
                system: system.to_owned(),
                article: article.to_owned(),
            })
    }

    fn placed(&self, id: u64) -> Result<&PlacedPiece, OpError> {
        self.layout.piece(PieceId(id)).ok_or(OpError::UnknownPiece(id))
    }

    /// The piece, if it exists and its layer is not locked.
    fn editable_piece(&self, id: u64) -> Result<&PlacedPiece, OpError> {
        let p = self.placed(id)?;
        self.check_unlocked(p.layer)?;
        Ok(p)
    }

    fn layer_ref(&self, id: u64) -> Result<&railcraft_core::Layer, OpError> {
        self.layout.layer(LayerId(id)).ok_or(OpError::UnknownLayer(id))
    }

    fn check_unlocked(&self, layer: LayerId) -> Result<(), OpError> {
        match self.layout.layer(layer) {
            Some(l) if l.locked => Err(OpError::LayerLocked(l.name.clone())),
            _ => Ok(()),
        }
    }

    /// A track layer to put new pieces on: `layer` if given, else the first track layer.
    fn track_layer(&self, layer: Option<u64>) -> Result<LayerId, OpError> {
        let id = match layer {
            Some(id) => {
                let l = self.layer_ref(id)?;
                if !l.kind.holds_track() {
                    return Err(OpError::WrongLayerKind {
                        name: l.name.clone(),
                        kind: kind_name(l.kind),
                        needed: "track pieces go on a track layer",
                    });
                }
                l.id
            }
            None => self.layout.default_track_layer(),
        };
        self.check_unlocked(id)?;
        Ok(id)
    }

    /// A drawing layer for shapes: `layer` if given, else the first
    /// above-track layer for text (labels go over the track) and the first
    /// below-track layer for the rest; either falls back to the other.
    fn drawing_layer(&self, layer: Option<u64>, text: bool) -> Result<LayerId, OpError> {
        let id = match layer {
            Some(id) => {
                let l = self.layer_ref(id)?;
                if l.kind.holds_track() {
                    return Err(OpError::WrongLayerKind {
                        name: l.name.clone(),
                        kind: kind_name(l.kind),
                        needed: "shapes go on a below- or above-track layer",
                    });
                }
                if l.generated.is_some() {
                    return Err(OpError::GeneratedLayer(l.name.clone()));
                }
                l.id
            }
            None => match self.default_drawing_layer(text) {
                Some(l) => l.id,
                None => {
                    return Err(OpError::WrongLayerKind {
                        name: "(none)".into(),
                        kind: "missing",
                        needed: "create a below- or above-track layer first",
                    });
                }
            },
        };
        self.check_unlocked(id)?;
        Ok(id)
    }

    fn default_drawing_layer(&self, text: bool) -> Option<&railcraft_core::Layer> {
        let drawable = |l: &&railcraft_core::Layer| !l.kind.holds_track() && l.generated.is_none();
        let preferred = if text { LayerKind::Above } else { LayerKind::Below };
        let layers = &self.layout.layers;
        layers
            .iter()
            .filter(drawable)
            .find(|l| l.kind == preferred)
            .or_else(|| layers.iter().find(drawable))
    }

    // --- Catalog ---------------------------------------------------------------

    pub fn list_track_systems(&self) -> Vec<SystemInfo> {
        self.systems
            .iter()
            .map(|s| SystemInfo {
                id: s.id.clone(),
                name: s.name.clone(),
                manufacturer: s.manufacturer.clone(),
                gauge_mm: s.gauge,
                piece_count: s.pieces.len(),
            })
            .collect()
    }

    pub fn list_pieces(&self, system: &str, category: Option<&str>) -> Result<Vec<PieceInfo>, OpError> {
        let filter = category.map(parse_category).transpose()?;
        Ok(self
            .system(system)?
            .pieces
            .iter()
            .filter(|p| filter.is_none_or(|c| p.category == c))
            .map(|p| PieceInfo {
                article: p.article.clone(),
                name: p.name.clone(),
                category: category_id(p.category).to_owned(),
                shape: describe_shape(&p.geometry),
                connector_count: p.geometry.connectors().len(),
                note: p.note.clone(),
            })
            .collect())
    }

    // --- Reading the layout ------------------------------------------------------

    pub fn layout_view(&self) -> LayoutView {
        let l = &self.layout;
        LayoutView {
            name: l.name.clone(),
            path: self.path.as_ref().map(|p| p.display().to_string()),
            unsaved_changes: self.dirty,
            layers: l.draw_order().into_iter().map(|x| self.layer_view(x)).collect(),
            blocks: l.blocks.iter().map(|b| self.block_view(b.id)).collect(),
            areas: l.areas.iter().map(|a| self.area_view(a.id)).collect(),
            pieces: l.pieces.iter().map(|p| self.view(p)).collect(),
            open_ends: free_connectors(l)
                .into_iter()
                .map(|(id, connector, c)| OpenEnd {
                    piece: id.0,
                    connector,
                    x: round(c.pos.x),
                    y: round(c.pos.y),
                    z: round(self.connector_height(id, connector)),
                    heading_deg: round(c.heading.to_degrees()),
                })
                .collect(),
            shapes: l.shapes.iter().map(shape_view).collect(),
            height_rules: HeightRulesView {
                max_grade_percent: l.height_rules.max_grade_percent,
                min_clearance_mm: l.height_rules.min_clearance,
            },
            conflicts: self.report.conflicts.iter().map(conflict_view).collect(),
        }
    }

    pub fn piece_view(&self, id: u64) -> Result<PieceView, OpError> {
        Ok(self.view(self.placed(id)?))
    }

    fn connector_height(&self, id: PieceId, connector: usize) -> f64 {
        self.report
            .connector_heights
            .get(&id)
            .and_then(|h| h.get(connector))
            .copied()
            .unwrap_or(0.0)
    }

    fn view(&self, p: &PlacedPiece) -> PieceView {
        let (system, article) = p.article.split_once('/').unwrap_or(("", p.article.as_str()));
        let name = self
            .catalog_piece(system, article)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        PieceView {
            id: p.id.0,
            system: system.to_owned(),
            article: article.to_owned(),
            name,
            x: round(p.pose.pos.x),
            y: round(p.pose.pos.y),
            rotation_deg: round(p.pose.heading.to_degrees()),
            layer: p.layer.0,
            block: p.block.map(|b| b.0),
            height_mm: p.height,
            grade_percent: round(self.report.grades.get(&p.id).copied().unwrap_or(0.0)),
            support: p.support,
            switch: {
                let positions = railcraft_core::switches::positions(&p.geometry);
                (!positions.is_empty()).then(|| SwitchView {
                    addresses_needed: railcraft_core::switches::addresses_needed(positions.len()),
                    positions: positions.into_iter().map(|p| p.name).collect(),
                    control: p.switch.clone(),
                    name: p.label.clone(),
                    area: p.area.map(|a| a.0),
                })
            },
            connectors: p
                .world_connectors()
                .iter()
                .enumerate()
                .map(|(index, c)| ConnectorView {
                    index,
                    x: round(c.pos.x),
                    y: round(c.pos.y),
                    z: round(self.connector_height(p.id, index)),
                    heading_deg: round(c.heading.to_degrees()),
                    joined_to: joined_to(&self.layout, p.id, index).map(|(id, connector)| EndRef {
                        piece: id.0,
                        connector,
                    }),
                })
                .collect(),
        }
    }

    fn layer_view(&self, l: &railcraft_core::Layer) -> LayerView {
        let items = if let Some(g) = l.generated {
            self.bench.parts.iter().filter(|p| p.kind.layer() == g).count()
        } else if l.kind.holds_track() {
            self.layout.pieces.iter().filter(|p| p.layer == l.id).count()
        } else {
            self.layout.shapes.iter().filter(|s| s.layer == l.id).count()
        };
        LayerView {
            id: l.id.0,
            name: l.name.clone(),
            kind: l.kind.into(),
            color: l.color.hex(),
            visible: l.visible,
            locked: l.locked,
            items,
            generated: l.generated,
        }
    }

    pub fn area_view(&self, id: AreaId) -> AreaView {
        let a = self.layout.area(id);
        let mut switches: Vec<PieceId> = self
            .layout
            .pieces
            .iter()
            .filter(|p| p.area == Some(id))
            .map(|p| p.id)
            .collect();
        railcraft_core::areas::sort_by_placement(&self.layout, &mut switches);
        AreaView {
            id: id.0,
            name: a.map(|a| a.name.clone()).unwrap_or_default(),
            code: a.map(|a| a.code.clone()).unwrap_or_default(),
            switches: switches.into_iter().map(|p| p.0).collect(),
            blocks: self
                .layout
                .blocks
                .iter()
                .filter(|b| b.area == Some(id))
                .map(|b| b.id.0)
                .collect(),
        }
    }

    pub fn block_view(&self, id: BlockId) -> BlockView {
        let b = self.layout.block(id);
        let pieces: Vec<&PlacedPiece> = self.layout.block_pieces(id).collect();
        BlockView {
            id: id.0,
            name: b.map(|b| b.name.clone()).unwrap_or_default(),
            color: b.map(|b| b.color.hex()).unwrap_or_default(),
            pieces: pieces.iter().map(|p| p.id.0).collect(),
            length_mm: round(pieces.iter().map(|p| p.main_length()).sum()),
            area: b.and_then(|b| b.area).map(|a| a.0),
            feedback: b.and_then(|b| b.feedback),
        }
    }

    /// The command station the layout runs on ("modellbahn" over TCP when
    /// none is set).
    pub fn command_station(&self) -> StationSettings {
        self.layout.station.clone().unwrap_or_default()
    }

    /// Set the network address of the layout's command station.
    pub fn set_command_station(
        &mut self,
        host: Option<&str>,
        transport: Option<NetTransport>,
    ) -> StationSettings {
        let mut s = self.command_station();
        if let Some(h) = host {
            s.host = h.trim().to_owned();
        }
        if let Some(t) = transport {
            s.transport = t;
        }
        if self.layout.station.as_ref() != Some(&s) {
            self.layout.station = Some(s.clone());
            self.changed();
        }
        s
    }

    /// How many of each article the layout uses.
    pub fn parts_list(&self) -> Vec<PartLine> {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for p in &self.layout.pieces {
            *counts.entry(p.article.as_str()).or_default() += 1;
        }
        counts
            .into_iter()
            .map(|(key, count)| {
                let (system, article) = key.split_once('/').unwrap_or(("", key));
                PartLine {
                    system: system.to_owned(),
                    article: article.to_owned(),
                    name: self
                        .catalog_piece(system, article)
                        .map(|c| c.name.clone())
                        .unwrap_or_default(),
                    count,
                }
            })
            .collect()
    }

    // --- Track ---------------------------------------------------------------------

    /// Add a catalog piece. Either join its connector `attach_by` (default 0)
    /// to the open end `attach_to`, or put it at `position`. On an empty
    /// layout with neither, it goes at the origin. The piece goes on `layer`
    /// (default: the first track layer).
    pub fn add_piece(
        &mut self,
        system: &str,
        article: &str,
        attach_to: Option<EndRef>,
        attach_by: Option<usize>,
        position: Option<Placement>,
        layer: Option<u64>,
    ) -> Result<PieceView, OpError> {
        let piece = self.catalog_piece(system, article)?.clone();
        let layer = self.track_layer(layer)?;
        let key = format!("{system}/{article}");
        // By default a curve joined to a curve keeps bending the same way.
        let by = attach_by
            .or_else(|| attach_to.and_then(|end| self.follow_curve(&piece.geometry, end)))
            .unwrap_or(0);
        let count = piece.geometry.connectors().len();
        if by >= count {
            return Err(OpError::UnknownNewConnector {
                article: article.to_owned(),
                connector: by,
                count,
            });
        }

        let id = match (attach_to, position) {
            (Some(_), Some(_)) => return Err(OpError::AmbiguousPlacement),
            (Some(end), None) => {
                let target = self.placed(end.piece)?;
                let target_count = target.geometry.connectors().len();
                if end.connector >= target_count {
                    return Err(OpError::UnknownConnector {
                        piece: end.piece,
                        connector: end.connector,
                        count: target_count,
                    });
                }
                if let Some((other, _)) = joined_to(&self.layout, PieceId(end.piece), end.connector) {
                    return Err(OpError::ConnectorInUse {
                        piece: end.piece,
                        connector: end.connector,
                        other: other.0,
                    });
                }
                let id = attach_piece(
                    &mut self.layout,
                    key,
                    piece.geometry,
                    by,
                    (PieceId(end.piece), end.connector),
                )
                .expect("checked: the end is open and the connector exists");
                self.layout.piece_mut(id).expect("just added").layer = layer;
                id
            }
            (None, placement) => {
                if placement.is_none() && !self.layout.pieces.is_empty() {
                    return Err(OpError::NeedPlacement);
                }
                let at = placement.unwrap_or(Placement {
                    x: 0.0,
                    y: 0.0,
                    rotation_deg: 0.0,
                });
                // Put connector `by` at the given point, the piece running
                // away from it in the given direction. The target is the
                // (imaginary) neighbour's connector, facing the same way.
                let local = piece.geometry.connectors()[by];
                let target = Pose::new(at.x, at.y, at.rotation_deg.to_radians());
                let pose = railcraft_core::pose_for_connection(local, target);
                self.layout.add_piece_on(layer, key, piece.geometry, pose)
            }
        };
        self.changed();
        self.piece_view(id.0)
    }

    /// Delete pieces. Returns the ends of remaining pieces that became open.
    pub fn delete_pieces(&mut self, ids: &[u64]) -> Result<DeleteResult, OpError> {
        if ids.is_empty() {
            return Err(OpError::NoPieces);
        }
        for &id in ids {
            self.editable_piece(id)?;
        }
        let mut freed = Vec::new();
        for &id in ids {
            let count = self.placed(id)?.geometry.connectors().len();
            for c in 0..count {
                if let Some((other, oc)) = joined_to(&self.layout, PieceId(id), c)
                    && !ids.contains(&other.0)
                {
                    let end = EndRef {
                        piece: other.0,
                        connector: oc,
                    };
                    if !freed.contains(&end) {
                        freed.push(end);
                    }
                }
            }
        }
        for &id in ids {
            self.layout.remove_piece(PieceId(id));
        }
        self.changed();
        Ok(DeleteResult {
            deleted: ids.to_vec(),
            freed_ends: freed,
        })
    }

    /// Lay a piece the other way round where it is (swaps a curve between
    /// left and right; cycles a turnout through its ends).
    pub fn flip_piece(&mut self, id: u64) -> Result<PieceView, OpError> {
        self.editable_piece(id)?;
        flip_piece(&mut self.layout, PieceId(id));
        self.changed();
        self.piece_view(id)
    }

    /// Hard-set the rail-top height of pieces (mm), or with `None` let it be
    /// calculated from the surrounding track again.
    pub fn set_piece_heights(&mut self, ids: &[u64], height: Option<f64>) -> Result<Vec<PieceView>, OpError> {
        if ids.is_empty() {
            return Err(OpError::NoPieces);
        }
        for &id in ids {
            self.editable_piece(id)?;
        }
        for &id in ids {
            self.layout.piece_mut(PieceId(id)).expect("checked").height = height;
        }
        self.changed();
        ids.iter().map(|&id| self.piece_view(id)).collect()
    }

    pub fn set_height_rules(
        &mut self,
        max_grade_percent: Option<f64>,
        min_clearance_mm: Option<f64>,
    ) -> HeightRulesView {
        let rules = &mut self.layout.height_rules;
        if let Some(g) = max_grade_percent {
            rules.max_grade_percent = g.max(0.0);
        }
        if let Some(c) = min_clearance_mm {
            rules.min_clearance = c.max(0.0);
        }
        let view = HeightRulesView {
            max_grade_percent: rules.max_grade_percent,
            min_clearance_mm: rules.min_clearance,
        };
        self.changed();
        view
    }

    /// For a curve joined to the end of a curve: the connector that makes
    /// the new curve bend the same way as the one it continues.
    fn follow_curve(&self, new: &PieceGeometry, end: EndRef) -> Option<usize> {
        let PieceGeometry::Curve { angle: new_angle, .. } = *new else {
            return None;
        };
        let target = self.layout.piece(PieceId(end.piece))?;
        let PieceGeometry::Curve { angle, .. } = target.geometry else {
            return None;
        };
        // Leaving the curve at connector 1 means it was travelled 0 → 1,
        // which turns the way its angle says; leaving at 0 turns the other way.
        let turns_left = (end.connector == 1) == (angle > 0.0);
        Some(if turns_left == (new_angle > 0.0) { 0 } else { 1 })
    }

    /// The world connector of an open end, or why it isn't one.
    fn open_end(&self, end: EndRef) -> Result<railcraft_core::Connector, OpError> {
        let piece = self.placed(end.piece)?;
        let connectors = piece.world_connectors();
        let c = *connectors.get(end.connector).ok_or(OpError::UnknownConnector {
            piece: end.piece,
            connector: end.connector,
            count: connectors.len(),
        })?;
        if joined_to(&self.layout, PieceId(end.piece), end.connector).is_some() {
            return Err(OpError::NotOpenEnd {
                piece: end.piece,
                connector: end.connector,
            });
        }
        Ok(c)
    }

    /// Work out the cleanest way to join two open ends with straights and
    /// curves of a track system (default: the system of the `from` piece),
    /// without changing the layout.
    pub fn plan_connection(
        &self,
        from: EndRef,
        to: EndRef,
        system: Option<&str>,
    ) -> Result<ConnectionPlan, OpError> {
        let (plan, _) = self.plan_and_lay(from, to, system)?;
        Ok(plan)
    }

    /// Join two open ends with the pieces `plan_connection` finds.
    pub fn connect_ends(
        &mut self,
        from: EndRef,
        to: EndRef,
        system: Option<&str>,
    ) -> Result<ConnectResult, OpError> {
        let layer = self.placed(from.piece)?.layer;
        self.check_unlocked(layer)?;
        let (plan, laid) = self.plan_and_lay(from, to, system)?;
        let ids: Vec<PieceId> = laid.pieces[self.layout.pieces.len()..]
            .iter()
            .map(|p| p.id)
            .collect();
        self.layout = laid;
        self.changed();
        let last = *ids.last().expect("a plan has pieces");
        let last_piece = self.placed(last.0)?;
        let far = last_piece
            .world_connectors()
            .iter()
            .position(|c| c.pos.distance(self.open_end_pos(to)) < railcraft_core::snap::JOIN_TOLERANCE);
        let joined = far.is_some();
        Ok(ConnectResult {
            pieces: ids
                .iter()
                .map(|id| self.piece_view(id.0))
                .collect::<Result<_, _>>()?,
            gap_mm: plan.gap_mm,
            joined,
        })
    }

    fn open_end_pos(&self, end: EndRef) -> railcraft_core::glam::DVec2 {
        self.layout
            .piece(PieceId(end.piece))
            .and_then(|p| p.world_connectors().get(end.connector).copied())
            .map(|c| c.pos)
            .unwrap_or_default()
    }

    /// The plan, and a copy of the layout with its pieces laid.
    fn plan_and_lay(
        &self,
        from: EndRef,
        to: EndRef,
        system: Option<&str>,
    ) -> Result<(ConnectionPlan, Layout), OpError> {
        if from == to {
            return Err(OpError::NoConnection("pick two different open ends".into()));
        }
        let a = self.open_end(from)?;
        let b = self.open_end(to)?;
        let system_id = match system {
            Some(s) => s.to_owned(),
            None => {
                let article = &self.placed(from.piece)?.article;
                article.split_once('/').map_or("", |(s, _)| s).to_owned()
            }
        };
        let sys = self.system(&system_id)?;
        let candidates: Vec<&CatalogPiece> = sys
            .pieces
            .iter()
            .filter(|p| {
                matches!(
                    p.geometry,
                    PieceGeometry::Straight { .. } | PieceGeometry::Curve { .. }
                )
            })
            .collect();
        let parts: Vec<autoconnect::FillPart> = candidates
            .iter()
            .map(|p| autoconnect::FillPart {
                geometry: p.geometry.clone(),
            })
            .collect();
        let fill = autoconnect::plan_fill(a, b, &parts, autoconnect::FillOptions::default()).map_err(|closest| {
            let turn = railcraft_core::geometry::normalize_angle(b.heading + std::f64::consts::PI - a.heading)
                .to_degrees()
                .abs();
            OpError::NoConnection(match closest {
                Some(c) => format!(
                    "no combination of {} straights and curves joins these ends: the closest leaves a {:.1} mm gap. \
                     Move an end, or use flexible track",
                    sys.name, c.gap
                ),
                None => format!(
                    "the ends differ by {turn:.1}° in heading, which no combination of {} curves makes. \
                     Move or turn an end, or use flexible track",
                    sys.name
                ),
            })
        })?;

        // Lay the pieces on a copy to find where each goes.
        let layer = self.placed(from.piece)?.layer;
        let mut layout = self.layout.clone();
        let mut at = (PieceId(from.piece), from.connector);
        let mut pieces = Vec::with_capacity(fill.steps.len());
        for step in &fill.steps {
            let c = candidates[step.part];
            let (by, out) = if step.reversed { (1, 0) } else { (0, 1) };
            let key = format!("{}/{}", sys.id, c.article);
            let id = attach_piece(&mut layout, key, c.geometry.clone(), by, at).ok_or_else(|| {
                OpError::NoConnection("a planned piece could not be attached (overlapping track?)".into())
            })?;
            let placed = layout.piece_mut(id).expect("just added");
            placed.layer = layer;
            pieces.push(PlannedPiece {
                system: sys.id.clone(),
                article: c.article.clone(),
                name: c.name.clone(),
                attach_by: by,
                x: round(placed.pose.pos.x),
                y: round(placed.pose.pos.y),
                rotation_deg: round(placed.pose.heading.to_degrees()),
            });
            at = (id, out);
        }
        let plan = ConnectionPlan {
            from,
            to,
            system: sys.id.clone(),
            pieces,
            gap_mm: round(fill.gap),
            heading_error_deg: round(fill.heading_error.to_degrees()),
        };
        Ok((plan, layout))
    }

    // --- Benchwork ------------------------------------------------------------------

    /// The benchwork: modules, warnings and cut list, and every board when
    /// `include_parts`.
    pub fn benchwork_view(&self, include_parts: bool) -> BenchworkView {
        let settings = self.layout.benchwork;
        let b = &self.bench;
        let module_name = |m: usize| b.modules.get(m).map(|m| m.name.clone()).unwrap_or_default();
        BenchworkView {
            settings,
            modules: (0..b.modules.len()).map(|m| self.module_view_at(m)).collect(),
            parts: include_parts.then(|| {
                b.parts
                    .iter()
                    .map(|p| BenchPartView {
                        kind: p.kind,
                        layer: p.kind.layer(),
                        module: module_name(p.module),
                        outline: p.outline.iter().map(|v| [round(v.x), round(v.y)]).collect(),
                        z_bottom: round(p.z_bottom),
                        z_top: round(p.z_top),
                        length: round(p.length),
                        width: round(p.width),
                        thickness: round(p.thickness),
                        pieces: p.pieces.iter().map(|id| id.0).collect(),
                        board: p.board,
                    })
                    .collect()
            }),
            part_count: b.parts.len(),
            warnings: b
                .warnings
                .iter()
                .map(|w| BenchWarningView {
                    message: w.message.clone(),
                    x: round(w.at.x),
                    y: round(w.at.y),
                    pieces: w.pieces.iter().map(|id| id.0).collect(),
                })
                .collect(),
            cut_list: b
                .cut_list(&settings)
                .into_iter()
                .map(|c| CutLineView {
                    kind: c.kind,
                    part: c.kind.name().to_owned(),
                    material: c.material,
                    length_mm: c.length,
                    width_mm: c.width,
                    count: c.count,
                })
                .collect(),
            timber: b
                .timber_totals(&settings)
                .into_iter()
                .map(|(material, mm)| TimberTotal {
                    material,
                    metres: (mm / 10.0).round() / 100.0,
                })
                .collect(),
            plywood_m2: (b.sheet_area() * 100.0).round() / 100.0,
        }
    }

    /// A built module, as an agent or the panel sees it.
    fn module_view_at(&self, m: usize) -> ModuleView {
        let module = &self.bench.modules[m];
        let drawn = module.drawn.and_then(|id| self.layout.module(id));
        ModuleView {
            id: module.drawn,
            name: module.name.clone(),
            x1: round(module.min.x),
            y1: round(module.min.y),
            x2: round(module.max.x),
            y2: round(module.max.y),
            top_height: round(module.top_height),
            style: module.style,
            own_height: drawn.is_some_and(|d| d.top_height.is_some()),
            own_style: drawn.is_some_and(|d| d.style.is_some()),
            legs: self
                .bench
                .parts
                .iter()
                .filter(|p| p.kind == benchwork::BenchPartKind::Leg && p.module == m)
                .map(|p| {
                    let c = p.outline.iter().copied().sum::<railcraft_core::glam::DVec2>()
                        / p.outline.len() as f64;
                    [round(c.x), round(c.y)]
                })
                .collect(),
            legs_by_hand: module.legs.is_some(),
            by_hand: module.by_hand,
            boards: drawn.map_or(Vec::new(), |d| {
                d.boards.iter().map(|b| self.board_view_of(b)).collect()
            }),
        }
    }

    /// A board as built: the part it became, or (not built) as drawn.
    fn board_view_of(&self, b: &benchwork::HandBoard) -> BoardView {
        let s = &self.layout.benchwork;
        let part = self.bench.parts.iter().find(|p| p.board == Some(b.id));
        let outline = part.map_or_else(|| b.footprint(s), |p| p.outline.clone());
        let mut set = Vec::new();
        for (v, f) in [
            (b.w, BoardField::Width),
            (b.d, BoardField::Depth),
            (b.top, BoardField::Top),
            (b.bottom, BoardField::Bottom),
        ] {
            if v.is_some() {
                set.push(f);
            }
        }
        let dir = b.b - b.a;
        BoardView {
            id: b.id,
            kind: b.kind,
            layer: b.kind.layer(),
            x1: round(b.a.x),
            y1: round(b.a.y),
            x2: round(b.b.x),
            y2: round(b.b.y),
            length: round(dir.length()),
            angle: (dir.y.atan2(dir.x) * 1e6).round() / 1e6,
            outline: outline.iter().map(|v| [round(v.x), round(v.y)]).collect(),
            width: round(b.width(s)),
            depth: round(b.depth(s)),
            z_bottom: round(part.map_or(b.bottom.unwrap_or(0.0), |p| p.z_bottom)),
            z_top: round(part.map_or(b.top.unwrap_or(0.0), |p| p.z_top)),
            set,
        }
    }

    /// A module drawn by hand, as built.
    pub fn module_view(&self, id: u64) -> Result<ModuleView, OpError> {
        let d = self.layout.module(id).ok_or(OpError::UnknownModule(id))?;
        match self.bench.modules.iter().position(|m| m.drawn == Some(id)) {
            Some(m) => Ok(self.module_view_at(m)),
            // Not built (benchwork off): what is drawn.
            None => {
                let (min, max) = d.rect();
                let s = &self.layout.benchwork;
                Ok(ModuleView {
                    id: Some(id),
                    name: d.name.clone(),
                    x1: round(min.x),
                    y1: round(min.y),
                    x2: round(max.x),
                    y2: round(max.y),
                    top_height: round(d.top_height.unwrap_or(s.top_height)),
                    style: d.style.unwrap_or(s.style),
                    own_height: d.top_height.is_some(),
                    own_style: d.style.is_some(),
                    legs: d
                        .legs
                        .iter()
                        .flatten()
                        .map(|p| [round(min.x + p.x), round(min.y + p.y)])
                        .collect(),
                    legs_by_hand: d.legs.is_some(),
                    by_hand: d.by_hand,
                    boards: d.boards.iter().map(|b| self.board_view_of(b)).collect(),
                })
            }
        }
    }

    fn check_module_rect(
        &self,
        min: railcraft_core::glam::DVec2,
        max: railcraft_core::glam::DVec2,
    ) -> Result<(), OpError> {
        let s = &self.layout.benchwork;
        let smallest = 2.0 * s.timber_thickness + s.leg_size + 20.0;
        let size = (max - min).abs();
        if !(size.x.is_finite() && size.y.is_finite()) || size.x < smallest || size.y < smallest {
            return Err(OpError::InvalidModule(format!(
                "a module must be at least {smallest:.0} mm each way (it is {:.0} × {:.0})",
                size.x, size.y
            )));
        }
        Ok(())
    }

    fn check_module_name(&self, name: &str, except: Option<u64>) -> Result<(), OpError> {
        if name.trim().is_empty() {
            return Err(OpError::InvalidModule("a module needs a name".into()));
        }
        if self
            .layout
            .modules
            .iter()
            .any(|m| Some(m.id) != except && m.name.eq_ignore_ascii_case(name.trim()))
        {
            return Err(OpError::InvalidModule(format!(
                "there is already a module called {}",
                name.trim()
            )));
        }
        Ok(())
    }

    /// Draw a benchwork module: a rectangle between two corners, mm. It
    /// switches the benchwork on. Name: "Module n" when left out.
    pub fn create_module(
        &mut self,
        name: Option<&str>,
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
    ) -> Result<ModuleView, OpError> {
        use railcraft_core::glam::DVec2;
        let (a, b) = (DVec2::new(x1, y1), DVec2::new(x2, y2));
        self.check_module_rect(a, b)?;
        let name = match name {
            Some(n) => {
                self.check_module_name(n, None)?;
                n.trim().to_owned()
            }
            None => {
                let mut n = self.layout.modules.len() + 1;
                while self
                    .layout
                    .modules
                    .iter()
                    .any(|m| m.name == format!("Module {n}"))
                {
                    n += 1;
                }
                format!("Module {n}")
            }
        };
        let id = self.layout.add_module(name, a, b);
        self.layout.benchwork.enabled = true;
        self.layout.sync_bench_layers();
        self.changed();
        self.module_view(id)
    }

    pub fn update_module(&mut self, id: u64, c: &ModuleChanges) -> Result<ModuleView, OpError> {
        use railcraft_core::glam::DVec2;
        let d = self.layout.module(id).ok_or(OpError::UnknownModule(id))?.clone();
        if let Some(n) = &c.name {
            self.check_module_name(n, Some(id))?;
        }
        let (min, max) = d.rect();
        let a = DVec2::new(c.x1.unwrap_or(min.x), c.y1.unwrap_or(min.y));
        let b = DVec2::new(c.x2.unwrap_or(max.x), c.y2.unwrap_or(max.y));
        self.check_module_rect(a, b)?;
        if let Some(h) = c.top_height
            && h != 0.0
            && !(100.0..=3000.0).contains(&h)
        {
            return Err(OpError::InvalidModule(format!(
                "a height of {h} mm is out of range (100 to 3000; 0 for the layout's)"
            )));
        }
        // Legs placed by hand stay where they stand on the floor when an
        // edge moves.
        let (new_min, new_max) = (a.min(b), a.max(b));
        let m = self.layout.module_mut(id).expect("checked");
        if let Some(n) = &c.name {
            m.name = n.trim().to_owned();
        }
        if let Some(legs) = &mut m.legs {
            for l in legs.iter_mut() {
                *l = *l + min - new_min;
            }
        }
        // Moved (not resized): a module built by hand takes its boards along.
        let shift = new_min - min;
        if (new_max - new_min - (max - min)).abs().max_element() < 1e-6 && shift != DVec2::ZERO {
            for b in &mut m.boards {
                b.a += shift;
                b.b += shift;
                for p in b.outline.iter_mut().chain(b.holes.iter_mut().flatten()) {
                    *p += shift;
                }
            }
        }
        (m.min, m.max) = (new_min, new_max);
        if let Some(h) = c.top_height {
            m.top_height = (h != 0.0).then_some(h);
        }
        match c.style {
            Some(ModuleStyle::Table) => m.style = Some(benchwork::BenchStyle::Table),
            Some(ModuleStyle::OpenGrid) => m.style = Some(benchwork::BenchStyle::OpenGrid),
            Some(ModuleStyle::Layout) => m.style = None,
            None => {}
        }
        if c.auto_legs == Some(true) {
            m.legs = None;
        }
        self.changed();
        self.module_view(id)
    }

    /// Remove a module drawn by hand (the track stays; it is filled in or
    /// flagged again).
    pub fn delete_module(&mut self, id: u64) -> Result<(), OpError> {
        self.layout.module(id).ok_or(OpError::UnknownModule(id))?;
        self.layout.modules.retain(|m| m.id != id);
        self.changed();
        Ok(())
    }

    /// Turn the generated modules into drawn ones, to adjust them by hand.
    /// Returns the new drawn modules.
    pub fn modules_from_generated(&mut self) -> Result<Vec<ModuleView>, OpError> {
        if !self.layout.benchwork.enabled {
            return Err(OpError::InvalidModule(
                "the benchwork is off: switch it on with set_benchwork first".into(),
            ));
        }
        let generated: Vec<benchwork::Module> = self
            .bench
            .modules
            .iter()
            .filter(|m| m.drawn.is_none())
            .cloned()
            .collect();
        let mut ids = Vec::new();
        for g in generated {
            let mut name = g.name.clone();
            let mut n = 1;
            while self
                .layout
                .modules
                .iter()
                .any(|m| m.name.eq_ignore_ascii_case(&name))
            {
                n += 1;
                name = format!("{} ({n})", g.name);
            }
            ids.push(self.layout.add_module(name, g.min, g.max));
        }
        self.changed();
        ids.into_iter().map(|id| self.module_view(id)).collect()
    }

    /// The legs of a module as a list to edit by hand: as placed, or where
    /// the automatic ones stand now. Relative to the module's corner.
    fn legs_by_hand(&self, id: u64) -> Result<Vec<railcraft_core::glam::DVec2>, OpError> {
        let d = self.layout.module(id).ok_or(OpError::UnknownModule(id))?;
        if let Some(l) = &d.legs {
            return Ok(l.clone());
        }
        let (min, _) = d.rect();
        let view = self.module_view(id)?;
        Ok(view
            .legs
            .iter()
            .map(|p| railcraft_core::glam::DVec2::new(p[0], p[1]) - min)
            .collect())
    }

    fn set_legs(&mut self, id: u64, legs: Vec<railcraft_core::glam::DVec2>) -> Result<ModuleView, OpError> {
        self.layout.module_mut(id).ok_or(OpError::UnknownModule(id))?.legs = Some(legs);
        self.changed();
        self.module_view(id)
    }

    /// Add a leg at (x, y), layout mm. The module's legs are placed by hand
    /// from then on.
    pub fn add_leg(&mut self, module: u64, x: f64, y: f64) -> Result<ModuleView, OpError> {
        let mut legs = self.legs_by_hand(module)?;
        let (min, _) = self.layout.module(module).expect("checked").rect();
        legs.push(railcraft_core::glam::DVec2::new(x, y) - min);
        self.set_legs(module, legs)
    }

    /// Move leg `leg` (its index in get_benchwork) to (x, y), layout mm.
    pub fn move_leg(&mut self, module: u64, leg: usize, x: f64, y: f64) -> Result<ModuleView, OpError> {
        let mut legs = self.legs_by_hand(module)?;
        let count = legs.len();
        let (min, _) = self.layout.module(module).expect("checked").rect();
        *legs
            .get_mut(leg)
            .ok_or(OpError::UnknownLeg { module, leg, count })? =
            railcraft_core::glam::DVec2::new(x, y) - min;
        self.set_legs(module, legs)
    }

    /// Leave out leg `leg` (its index in get_benchwork).
    pub fn remove_leg(&mut self, module: u64, leg: usize) -> Result<ModuleView, OpError> {
        let mut legs = self.legs_by_hand(module)?;
        let count = legs.len();
        if leg >= count {
            return Err(OpError::UnknownLeg { module, leg, count });
        }
        legs.remove(leg);
        self.set_legs(module, legs)
    }

    /// Build a module board by board: its boards start as a copy of what
    /// was generated for it, which can then be moved, changed, added to and
    /// deleted. Nothing is generated for it any more except the trackbed.
    pub fn build_by_hand(&mut self, id: u64) -> Result<ModuleView, OpError> {
        let d = self.layout.module(id).ok_or(OpError::UnknownModule(id))?;
        if d.by_hand {
            return Err(OpError::InvalidModule(format!(
                "{} is already built by hand",
                d.name
            )));
        }
        let Some(m) = self.bench.modules.iter().position(|m| m.drawn == Some(id)) else {
            return Err(OpError::InvalidModule(
                "the benchwork is off: switch it on with set_benchwork first".into(),
            ));
        };
        let boards = benchwork::boards_from(&self.bench, m, &self.layout.benchwork);
        self.layout.module_mut(id).expect("checked").by_hand = true;
        for b in boards {
            self.layout.add_board(id, b);
        }
        self.changed();
        self.module_view(id)
    }

    /// Generate a module built by hand again: its boards are thrown away.
    pub fn generate_again(&mut self, id: u64) -> Result<ModuleView, OpError> {
        let m = self.layout.module_mut(id).ok_or(OpError::UnknownModule(id))?;
        m.by_hand = false;
        m.boards.clear();
        self.changed();
        self.module_view(id)
    }

    /// A board of a module built by hand.
    pub fn board_view(&self, module: u64, board: u64) -> Result<BoardView, OpError> {
        let d = self.layout.module(module).ok_or(OpError::UnknownModule(module))?;
        let b = d
            .boards
            .iter()
            .find(|b| b.id == board)
            .ok_or(OpError::UnknownBoard { module, board })?;
        Ok(self.board_view_of(b))
    }

    /// Add a board to a module built by hand. Timber needs its centre line
    /// (x1, y1 to x2, y2, or x1, y1 with length and angle); a sheet needs
    /// its outline. Sizes and heights left out follow the module.
    pub fn add_board(
        &mut self,
        module: u64,
        kind: benchwork::BenchPartKind,
        c: &BoardChanges,
    ) -> Result<BoardView, OpError> {
        use railcraft_core::glam::DVec2;
        let d = self.layout.module(module).ok_or(OpError::UnknownModule(module))?;
        if !d.by_hand {
            return Err(OpError::InvalidBoard(format!(
                "{} is generated: build_by_hand first to draw its boards",
                d.name
            )));
        }
        let mut board = if kind.is_sheet() {
            if c.outline.is_none() {
                return Err(OpError::InvalidBoard(format!(
                    "a {} needs an outline",
                    kind.name().to_lowercase()
                )));
            }
            benchwork::HandBoard::sheet(kind, Vec::new())
        } else {
            let (Some(x1), Some(y1)) = (c.x1, c.y1) else {
                return Err(OpError::InvalidBoard(
                    "timber needs x1 and y1, where its line starts".into(),
                ));
            };
            if (c.x2.is_none() || c.y2.is_none()) && c.length.is_none() {
                return Err(OpError::InvalidBoard(
                    "timber needs where its line ends: x2 and y2, or a length (and angle)".into(),
                ));
            }
            let a = DVec2::new(x1, y1);
            benchwork::HandBoard::timber(kind, a, a + DVec2::X)
        };
        board.kind = kind;
        apply_board(&mut board, c)?;
        let id = self.layout.add_board(module, board).expect("checked");
        self.changed();
        self.board_view(module, id)
    }

    /// Change a board of a module built by hand.
    pub fn update_board(&mut self, module: u64, board: u64, c: &BoardChanges) -> Result<BoardView, OpError> {
        let d = self.layout.module(module).ok_or(OpError::UnknownModule(module))?;
        let mut b = d
            .boards
            .iter()
            .find(|b| b.id == board)
            .ok_or(OpError::UnknownBoard { module, board })?
            .clone();
        apply_board(&mut b, c)?;
        let m = self.layout.module_mut(module).expect("checked");
        *m.boards.iter_mut().find(|x| x.id == board).expect("checked") = b;
        self.changed();
        self.board_view(module, board)
    }

    /// Delete a board of a module built by hand.
    pub fn delete_board(&mut self, module: u64, board: u64) -> Result<ModuleView, OpError> {
        let m = self
            .layout
            .module_mut(module)
            .ok_or(OpError::UnknownModule(module))?;
        let before = m.boards.len();
        m.boards.retain(|b| b.id != board);
        if m.boards.len() == before {
            return Err(OpError::UnknownBoard { module, board });
        }
        self.changed();
        self.module_view(module)
    }

    /// Change how the benchwork is built (and switch it on or off).
    pub fn set_benchwork(&mut self, c: BenchworkChanges) -> Result<BenchworkView, OpError> {
        let mut s = self.layout.benchwork;
        if let Some(v) = c.enabled {
            s.enabled = v;
        }
        if let Some(v) = c.style {
            s.style = v;
        }
        if let Some(v) = c.trackbed {
            s.trackbed = v;
        }
        if let Some(v) = c.fill_rest {
            s.fill_rest = v;
        }
        let sizes: [(&str, Option<f64>, &mut f64, f64); 16] = [
            ("top_height", c.top_height, &mut s.top_height, 100.0),
            ("margin", c.margin, &mut s.margin, 0.0),
            (
                "max_module_length",
                c.max_module_length,
                &mut s.max_module_length,
                200.0,
            ),
            (
                "max_module_width",
                c.max_module_width,
                &mut s.max_module_width,
                200.0,
            ),
            (
                "timber_thickness",
                c.timber_thickness,
                &mut s.timber_thickness,
                5.0,
            ),
            ("timber_depth", c.timber_depth, &mut s.timber_depth, 10.0),
            ("joist_spacing", c.joist_spacing, &mut s.joist_spacing, 100.0),
            ("leg_size", c.leg_size, &mut s.leg_size, 10.0),
            ("leg_spacing", c.leg_spacing, &mut s.leg_spacing, 200.0),
            ("sheet_thickness", c.sheet_thickness, &mut s.sheet_thickness, 3.0),
            ("roadbed_margin", c.roadbed_margin, &mut s.roadbed_margin, 0.0),
            ("grid_drop", c.grid_drop, &mut s.grid_drop, 0.0),
            ("riser_spacing", c.riser_spacing, &mut s.riser_spacing, 50.0),
            ("min_riser", c.min_riser, &mut s.min_riser, 0.0),
            (
                "trackbed_thickness",
                c.trackbed_thickness,
                &mut s.trackbed_thickness,
                0.5,
            ),
            ("trackbed_margin", c.trackbed_margin, &mut s.trackbed_margin, 0.0),
        ];
        for (name, value, field, min) in sizes {
            if let Some(v) = value {
                if !v.is_finite() || v < min {
                    return Err(OpError::InvalidSetting(format!(
                        "{name} must be at least {min} mm"
                    )));
                }
                *field = v;
            }
        }
        for (name, value, field) in [
            ("roadbed_width", c.roadbed_width, &mut s.roadbed_width),
            ("trackbed_width", c.trackbed_width, &mut s.trackbed_width),
        ] {
            match value {
                Some(0.0) => *field = None,
                Some(v) if !v.is_finite() || v < 10.0 => {
                    return Err(OpError::InvalidSetting(format!(
                        "{name} must be at least 10 mm (or 0 for automatic)"
                    )));
                }
                Some(v) => *field = Some(v),
                None => {}
            }
        }
        if s.max_module_width > s.max_module_length {
            return Err(OpError::InvalidSetting(
                "max_module_width can't be more than max_module_length".into(),
            ));
        }
        self.layout.benchwork = s;
        self.layout.sync_bench_layers();
        self.changed();
        Ok(self.benchwork_view(false))
    }

    // --- Layers ------------------------------------------------------------------

    pub fn create_layer(
        &mut self,
        name: &str,
        kind: LayerKindView,
        color: Option<&str>,
    ) -> Result<LayerView, OpError> {
        let color = match color {
            Some(c) => parse_color(c)?,
            None => {
                railcraft_core::layout::PALETTE
                    [self.layout.layers.len() % railcraft_core::layout::PALETTE.len()]
            }
        };
        let id = self.layout.add_layer(name, kind.into(), color);
        self.changed();
        Ok(self.layer_view(self.layout.layer(id).expect("just added")))
    }

    pub fn update_layer(&mut self, id: u64, changes: &LayerChanges) -> Result<LayerView, OpError> {
        let color = changes.color.as_deref().map(parse_color).transpose()?;
        let layer = self
            .layout
            .layer_mut(LayerId(id))
            .ok_or(OpError::UnknownLayer(id))?;
        if let Some(name) = &changes.name {
            layer.name = name.clone();
        }
        if let Some(c) = color {
            layer.color = c;
        }
        if let Some(v) = changes.visible {
            layer.visible = v;
        }
        if let Some(l) = changes.locked {
            layer.locked = l;
        }
        self.changed();
        Ok(self.layer_view(self.layout.layer(LayerId(id)).expect("exists")))
    }

    /// Delete a layer. If it holds anything, `move_to` (a layer of the same
    /// kind of content) receives it.
    pub fn delete_layer(&mut self, id: u64, move_to: Option<u64>) -> Result<(), OpError> {
        let layer = self.layer_ref(id)?.clone();
        if layer.generated.is_some() {
            return Err(OpError::GeneratedLayer(layer.name));
        }
        let track = layer.kind.holds_track();
        if track && self.layout.layers.iter().filter(|l| l.kind.holds_track()).count() == 1 {
            return Err(OpError::LastTrackLayer);
        }
        let items = self.layer_view(&layer).items;
        if items > 0 {
            let Some(target) = move_to else {
                return Err(OpError::LayerNotEmpty {
                    name: layer.name,
                    items,
                });
            };
            let t = self.layer_ref(target)?;
            if t.id == layer.id || t.kind.holds_track() != track {
                return Err(OpError::WrongLayerKind {
                    name: t.name.clone(),
                    kind: kind_name(t.kind),
                    needed: "move_to must be another layer holding the same kind of content",
                });
            }
            let t = t.id;
            for p in self.layout.pieces.iter_mut().filter(|p| p.layer == layer.id) {
                p.layer = t;
            }
            for s in self.layout.shapes.iter_mut().filter(|s| s.layer == layer.id) {
                s.layer = t;
            }
        }
        self.layout.layers.retain(|l| l.id != layer.id);
        self.changed();
        Ok(())
    }

    /// Move a layer up (towards drawing later, i.e. on top) or down within its kind.
    pub fn move_layer(&mut self, id: u64, up: bool) -> Result<(), OpError> {
        let layers = &mut self.layout.layers;
        let i = layers
            .iter()
            .position(|l| l.id == LayerId(id))
            .ok_or(OpError::UnknownLayer(id))?;
        let kind = layers[i].kind;
        let other = if up {
            (i + 1..layers.len()).find(|&j| layers[j].kind == kind)
        } else {
            (0..i).rev().find(|&j| layers[j].kind == kind)
        };
        if let Some(j) = other {
            layers.swap(i, j);
            self.changed();
        }
        Ok(())
    }

    pub fn move_pieces_to_layer(&mut self, ids: &[u64], layer: u64) -> Result<(), OpError> {
        let target = self.track_layer(Some(layer))?;
        for &id in ids {
            self.editable_piece(id)?;
        }
        for &id in ids {
            self.layout.piece_mut(PieceId(id)).expect("checked").layer = target;
        }
        self.changed();
        Ok(())
    }

    // --- Blocks --------------------------------------------------------------------

    /// Create a block from pieces (moving them out of any other block).
    pub fn create_block(
        &mut self,
        name: Option<&str>,
        pieces: &[u64],
        color: Option<&str>,
    ) -> Result<BlockView, OpError> {
        for &id in pieces {
            self.editable_piece(id)?;
        }
        let color = match color {
            Some(c) => parse_color(c)?,
            None => self.layout.next_block_color(),
        };
        let name = match name {
            Some(n) => n.to_owned(),
            None => {
                let mut n = self.layout.blocks.len() + 1;
                while self.layout.blocks.iter().any(|b| b.name == format!("Block {n}")) {
                    n += 1;
                }
                format!("Block {n}")
            }
        };
        let id = self.layout.add_block(name, color);
        for &p in pieces {
            self.layout.piece_mut(PieceId(p)).expect("checked").block = Some(id);
        }
        self.changed();
        Ok(self.block_view(id))
    }

    pub fn update_block(&mut self, id: u64, changes: &BlockChanges) -> Result<BlockView, OpError> {
        let color = changes.color.as_deref().map(parse_color).transpose()?;
        if let Some(a) = changes.area.filter(|a| *a != 0) {
            self.layout.area(AreaId(a)).ok_or(OpError::UnknownArea(a))?;
        }
        if let Some(f) = changes.feedback.filter(|f| f.module != 0) {
            if f.contact == 0 {
                return Err(OpError::InvalidFeedback("contacts are counted from 1".into()));
            }
            if let Some(other) = self
                .layout
                .blocks
                .iter()
                .find(|b| b.id.0 != id && b.feedback == Some(f))
            {
                return Err(OpError::InvalidFeedback(format!(
                    "{f} already reports block {} ({})",
                    other.id.0, other.name
                )));
            }
        }
        let block = self
            .layout
            .block_mut(BlockId(id))
            .ok_or(OpError::UnknownBlock(id))?;
        if let Some(name) = &changes.name {
            block.name = name.clone();
        }
        if let Some(c) = color {
            block.color = c;
        }
        if let Some(a) = changes.area {
            block.area = (a != 0).then_some(AreaId(a));
        }
        if let Some(f) = changes.feedback {
            block.feedback = (f.module != 0).then_some(f);
        }
        self.changed();
        Ok(self.block_view(BlockId(id)))
    }

    /// Delete a block; its pieces stay on the layout, outside any block.
    pub fn delete_block(&mut self, id: u64) -> Result<(), OpError> {
        let bid = BlockId(id);
        self.layout.block(bid).ok_or(OpError::UnknownBlock(id))?;
        for p in self.layout.pieces.iter_mut().filter(|p| p.block == Some(bid)) {
            p.block = None;
        }
        self.layout.blocks.retain(|b| b.id != bid);
        self.changed();
        Ok(())
    }

    /// Put pieces in a block, or with `None` take them out of their block.
    pub fn set_pieces_block(&mut self, ids: &[u64], block: Option<u64>) -> Result<(), OpError> {
        if ids.is_empty() {
            return Err(OpError::NoPieces);
        }
        if let Some(b) = block {
            self.layout.block(BlockId(b)).ok_or(OpError::UnknownBlock(b))?;
        }
        for &id in ids {
            self.editable_piece(id)?;
        }
        for &id in ids {
            self.layout.piece_mut(PieceId(id)).expect("checked").block = block.map(BlockId);
        }
        self.changed();
        Ok(())
    }

    /// Set what carries the pieces: the generated benchwork, or nothing
    /// (track spanning a gap, for a bridge or viaduct).
    pub fn set_track_support(&mut self, ids: &[u64], support: TrackSupport) -> Result<(), OpError> {
        if ids.is_empty() {
            return Err(OpError::NoPieces);
        }
        for &id in ids {
            self.editable_piece(id)?;
        }
        for &id in ids {
            self.layout.piece_mut(PieceId(id)).expect("checked").support = support;
        }
        self.changed();
        Ok(())
    }

    /// Set how a turnout or slip is switched (decoder address(es), outputs,
    /// switching time), or `None` to remove it.
    pub fn set_switch_control(&mut self, id: u64, control: Option<SwitchControl>) -> Result<(), OpError> {
        let piece = self.editable_piece(id)?;
        let positions = railcraft_core::switches::positions(&piece.geometry).len();
        if positions == 0 {
            return Err(OpError::Switch {
                piece: id,
                message: "this piece doesn't switch; only turnouts and slips have decoder addresses".into(),
            });
        }
        if let Some(c) = &control {
            railcraft_core::switches::check(c, positions)
                .map_err(|message| OpError::Switch { piece: id, message })?;
        }
        self.layout.piece_mut(PieceId(id)).expect("checked").switch = control;
        self.changed();
        Ok(())
    }

    // --- Areas and turnout names ---------------------------------------------------

    /// A new area (station, shadow station…). The code, for turnout names,
    /// is made from the name when not given.
    pub fn create_area(&mut self, name: &str, code: Option<&str>) -> Result<AreaView, OpError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(OpError::NameTaken("an area needs a name".into()));
        }
        if self
            .layout
            .areas
            .iter()
            .any(|a| a.name.eq_ignore_ascii_case(name))
        {
            return Err(OpError::NameTaken(format!("there is already an area '{name}'")));
        }
        let taken: Vec<String> = self.layout.areas.iter().map(|a| a.code.clone()).collect();
        let code = match code.map(str::trim).filter(|c| !c.is_empty()) {
            Some(c) if taken.iter().any(|t| t.eq_ignore_ascii_case(c)) => {
                return Err(OpError::NameTaken(format!("another area has code '{c}'")));
            }
            Some(c) => c.to_owned(),
            None => railcraft_core::areas::unique_code(&railcraft_core::areas::code_for(name), &taken),
        };
        let id = self.layout.add_area(name, code);
        self.changed();
        Ok(self.area_view(id))
    }

    /// Rename an area or change its code (turnout names stay as they are;
    /// name them again to follow the new code).
    pub fn update_area(
        &mut self,
        id: u64,
        name: Option<&str>,
        code: Option<&str>,
    ) -> Result<AreaView, OpError> {
        let aid = AreaId(id);
        self.layout.area(aid).ok_or(OpError::UnknownArea(id))?;
        let others = || self.layout.areas.iter().filter(move |a| a.id != aid);
        if let Some(n) = name
            && others().any(|a| a.name.eq_ignore_ascii_case(n.trim()))
        {
            return Err(OpError::NameTaken(format!(
                "there is already an area '{}'",
                n.trim()
            )));
        }
        if let Some(c) = code
            && others().any(|a| a.code.eq_ignore_ascii_case(c.trim()))
        {
            return Err(OpError::NameTaken(format!(
                "another area has code '{}'",
                c.trim()
            )));
        }
        let area = self.layout.area_mut(aid).expect("checked");
        if let Some(n) = name.map(str::trim).filter(|n| !n.is_empty()) {
            area.name = n.to_owned();
        }
        if let Some(c) = code.map(str::trim).filter(|c| !c.is_empty()) {
            area.code = c.to_owned();
        }
        self.changed();
        Ok(self.area_view(aid))
    }

    /// Delete an area; its turnouts stay, outside any area.
    pub fn delete_area(&mut self, id: u64) -> Result<(), OpError> {
        let aid = AreaId(id);
        self.layout.area(aid).ok_or(OpError::UnknownArea(id))?;
        for p in self.layout.pieces.iter_mut().filter(|p| p.area == Some(aid)) {
            p.area = None;
        }
        for b in self.layout.blocks.iter_mut().filter(|b| b.area == Some(aid)) {
            b.area = None;
        }
        self.layout.areas.retain(|a| a.id != aid);
        self.changed();
        Ok(())
    }

    /// Name a turnout or slip, or put it in an area.
    pub fn update_switch(&mut self, id: u64, changes: &SwitchChanges) -> Result<PieceView, OpError> {
        let piece = self.placed(id)?;
        if railcraft_core::switches::positions(&piece.geometry).is_empty() {
            return Err(OpError::Switch {
                piece: id,
                message: "this piece doesn't switch; only turnouts and slips get names and areas".into(),
            });
        }
        let name = changes.name.as_deref().map(str::trim);
        if let Some(n) = name.filter(|n| !n.is_empty())
            && let Some(other) = self
                .layout
                .pieces
                .iter()
                .find(|p| p.id.0 != id && p.label.as_deref().is_some_and(|l| l.eq_ignore_ascii_case(n)))
        {
            return Err(OpError::NameTaken(format!(
                "turnout {} is already called '{n}'",
                other.id.0
            )));
        }
        let area = match changes.area {
            None => None,
            Some(0) => Some(None),
            Some(a) => {
                self.layout.area(AreaId(a)).ok_or(OpError::UnknownArea(a))?;
                Some(Some(AreaId(a)))
            }
        };
        let p = self.layout.piece_mut(PieceId(id)).expect("checked");
        if let Some(n) = name {
            p.label = (!n.is_empty()).then(|| n.to_owned());
        }
        if let Some(a) = area {
            p.area = a;
        }
        self.changed();
        self.piece_view(id)
    }

    /// Group turnouts into areas worked out from the track: turnouts joined
    /// outside blocks form a throat, throats sharing two or more blocks are
    /// one station, named after its tracks. Turnouts already in an area
    /// stay there unless `replace`. Returns the areas that got turnouts.
    pub fn group_switches(&mut self, replace: bool) -> Vec<AreaView> {
        let suggestions = railcraft_core::areas::suggest_areas(&self.layout);
        let mut touched = Vec::new();
        for s in suggestions {
            let free: Vec<PieceId> = s
                .switches
                .iter()
                .copied()
                .filter(|&p| replace || self.layout.piece(p).is_some_and(|p| p.area.is_none()))
                .collect();
            if free.is_empty() {
                continue;
            }
            let id = match self.layout.areas.iter().find(|a| a.name == s.name) {
                Some(a) => a.id,
                None => self.layout.add_area(s.name, s.code),
            };
            for p in free {
                self.layout.piece_mut(p).expect("suggested").area = Some(id);
            }
            touched.push(id);
        }
        if !touched.is_empty() {
            self.changed();
        }
        touched.into_iter().map(|a| self.area_view(a)).collect()
    }

    /// Name turnouts by area code and number, left to right ("SS1-1",
    /// "SS1-2"; "W1" outside an area). Named turnouts keep their name
    /// unless `overwrite`. Returns (piece, new name) for each change.
    pub fn name_switches(&mut self, overwrite: bool) -> Vec<(u64, String)> {
        let names = railcraft_core::areas::suggest_switch_names(&self.layout, overwrite);
        for (id, name) in &names {
            self.layout.piece_mut(*id).expect("suggested").label = Some(name.clone());
        }
        if !names.is_empty() {
            self.changed();
        }
        names.into_iter().map(|(id, n)| (id.0, n)).collect()
    }

    /// The positions a turnout or slip can be in (empty for other track).
    pub fn switch_positions(&self, id: u64) -> Result<Vec<SwitchPosition>, OpError> {
        Ok(railcraft_core::switches::positions(&self.placed(id)?.geometry))
    }

    // --- Shapes --------------------------------------------------------------------

    pub fn add_shape(
        &mut self,
        layer: Option<u64>,
        geometry: &ShapeGeometry,
        style: &ShapeStyle,
    ) -> Result<ShapeView, OpError> {
        let layer = self.drawing_layer(layer, matches!(geometry, ShapeGeometry::Text { .. }))?;
        let kind = geometry.to_kind().map_err(OpError::InvalidShape)?;
        let layer_color = self
            .layout
            .layer(layer)
            .map(|l| l.color)
            .unwrap_or(Color::rgb(0, 0, 0));
        let stroke = style
            .stroke
            .as_deref()
            .map(parse_color)
            .transpose()?
            .unwrap_or(layer_color);
        let fill = match style.fill.as_deref() {
            None | Some("none") => None,
            Some(c) => Some(parse_color(c)?),
        };
        let id = self.layout.add_shape(
            layer,
            kind,
            stroke,
            fill,
            style.stroke_width.unwrap_or(3.0).max(0.0),
        );
        self.changed();
        Ok(shape_view(self.layout.shape(id).expect("just added")))
    }

    pub fn update_shape(
        &mut self,
        id: u64,
        geometry: Option<&ShapeGeometry>,
        style: &ShapeStyle,
        layer: Option<u64>,
    ) -> Result<ShapeView, OpError> {
        let sid = ShapeId(id);
        let current = self.layout.shape(sid).ok_or(OpError::UnknownShape(id))?.layer;
        self.check_unlocked(current)?;
        let layer = layer.map(|l| self.drawing_layer(Some(l), false)).transpose()?;
        let kind = geometry
            .map(|g| g.to_kind().map_err(OpError::InvalidShape))
            .transpose()?;
        let stroke = style.stroke.as_deref().map(parse_color).transpose()?;
        let fill = match style.fill.as_deref() {
            None => None,
            Some("none") => Some(None),
            Some(c) => Some(Some(parse_color(c)?)),
        };
        let shape = self.layout.shape_mut(sid).expect("checked");
        if let Some(k) = kind {
            shape.kind = k;
        }
        if let Some(s) = stroke {
            shape.stroke = s;
        }
        if let Some(f) = fill {
            shape.fill = f;
        }
        if let Some(w) = style.stroke_width {
            shape.stroke_width = w.max(0.0);
        }
        if let Some(l) = layer {
            shape.layer = l;
        }
        self.changed();
        Ok(shape_view(self.layout.shape(sid).expect("exists")))
    }

    pub fn delete_shapes(&mut self, ids: &[u64]) -> Result<(), OpError> {
        for &id in ids {
            let s = self.layout.shape(ShapeId(id)).ok_or(OpError::UnknownShape(id))?;
            self.check_unlocked(s.layer)?;
        }
        self.layout.shapes.retain(|s| !ids.contains(&s.id.0));
        self.changed();
        Ok(())
    }

    // --- Layout and files ------------------------------------------------------------

    pub fn new_layout(&mut self, name: &str) {
        self.layout = Layout::new(name);
        self.path = None;
        self.dirty = false;
        self.loaded += 1;
        self.touched();
    }

    pub fn rename_layout(&mut self, name: &str) {
        self.layout.name = name.to_owned();
        self.changed();
    }

    /// Save to `path`, or to the file it was last saved to. Returns the path.
    /// The 3D model: generated benchwork and track. `groups` chooses what
    /// goes in (empty: everything); `visible_only` leaves out hidden layers.
    pub fn model(&self, groups: &[ModelGroup], visible_only: bool) -> Scene {
        let settings = self.layout.benchwork;
        let systems = &self.systems;
        let look = |p: &PlacedPiece| {
            let system = p.article.split_once('/').map_or("", |(s, _)| s);
            let sys = systems.iter().find(|s| s.id == system);
            let gauge = sys.map_or(16.5, |s| s.gauge);
            let ballasted = sys.is_some_and(|s| s.ballasted);
            let cork = settings.enabled
                && match settings.trackbed {
                    railcraft_core::TrackbedMode::On => true,
                    railcraft_core::TrackbedMode::Off => false,
                    railcraft_core::TrackbedMode::Auto => !ballasted,
                };
            TrackLook {
                gauge,
                bed_width: gauge * 2.4,
                ballasted,
                underlay: if cork { settings.trackbed_thickness } else { 0.0 },
            }
        };
        railcraft_model::build(
            &ModelInput {
                layout: &self.layout,
                heights: &self.report,
                benchwork: &self.bench,
                track: &look,
            },
            groups,
            visible_only,
        )
    }

    /// Write the 3D model to a file for other programs: glTF binary (.glb)
    /// or OBJ (.obj, with an .mtl next to it). `format` defaults to the
    /// path's extension.
    pub fn export_model(
        &self,
        path: &Path,
        format: Option<ModelFormat>,
        groups: &[ModelGroup],
        visible_only: bool,
    ) -> Result<ModelExport, OpError> {
        let format = format
            .or_else(|| {
                path.extension()
                    .and_then(|e| e.to_str())
                    .and_then(ModelFormat::from_extension)
            })
            .ok_or_else(|| {
                OpError::Export("give format glb or obj, or a path ending in .glb or .obj".into())
            })?;
        let path = path.with_extension(format.extension());
        let scene = self.model(groups, visible_only);
        if scene.objects.is_empty() {
            return Err(OpError::Export(
                "nothing to export: no track, or the chosen groups are empty or hidden (benchwork is generated only when switched on with set_benchwork)".into(),
            ));
        }
        let io = |e: std::io::Error| OpError::Export(format!("could not write {}: {e}", path.display()));
        let mut files = vec![path.display().to_string()];
        match format {
            ModelFormat::Glb => std::fs::write(&path, export::to_glb(&scene)).map_err(io)?,
            ModelFormat::Obj => {
                let mtl = path.with_extension("mtl");
                let mtl_name = mtl
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("layout.mtl")
                    .to_owned();
                let (obj, materials) = export::to_obj(&scene, &mtl_name);
                std::fs::write(&path, obj).map_err(io)?;
                std::fs::write(&mtl, materials).map_err(io)?;
                files.push(mtl.display().to_string());
            }
        }
        let (lo, hi) = scene.bounds().unwrap_or_default();
        let mut groups: Vec<ModelGroup> = scene.objects.iter().map(|o| o.group).collect();
        groups.sort();
        groups.dedup();
        Ok(ModelExport {
            files,
            format,
            groups,
            objects: scene.objects.len(),
            triangles: scene.triangle_count(),
            size_mm: [0, 1, 2].map(|k| round((hi[k] - lo[k]) as f64)),
        })
    }

    pub fn save(&mut self, path: Option<&Path>) -> Result<String, OpError> {
        let path = path
            .map(Path::to_path_buf)
            .or_else(|| self.path.clone())
            .ok_or(OpError::NoPath)?;
        DesignFile::new(self.layout.clone()).save(&path)?;
        self.path = Some(path.clone());
        self.dirty = false;
        self.revision += 1;
        Ok(path.display().to_string())
    }

    pub fn open(&mut self, path: &Path) -> Result<LayoutView, OpError> {
        let file = DesignFile::load(path)?;
        self.layout = file.layout;
        self.path = Some(path.to_path_buf());
        self.dirty = false;
        self.loaded += 1;
        self.touched();
        Ok(self.layout_view())
    }
}

fn shape_view(s: &railcraft_core::Shape) -> ShapeView {
    ShapeView {
        id: s.id.0,
        layer: s.layer.0,
        geometry: ShapeGeometry::from_kind(&s.kind),
        stroke: s.stroke.hex(),
        fill: s.fill.map(|c| c.hex()),
        stroke_width: s.stroke_width,
    }
}

fn conflict_view(c: &HeightConflict) -> ConflictView {
    let (kind, at) = match c {
        HeightConflict::TooSteep { .. } => ("too_steep", None),
        HeightConflict::Step { .. } => ("step", None),
        HeightConflict::Clearance { at, .. } => ("clearance", Some(*at)),
    };
    ConflictView {
        kind: kind.to_owned(),
        pieces: c.pieces().iter().map(|p| p.0).collect(),
        message: c.message(),
        x: at.map(|p| round(p.x)),
        y: at.map(|p| round(p.y)),
    }
}

fn parse_category(s: &str) -> Result<Category, OpError> {
    Category::ALL
        .into_iter()
        .find(|c| category_id(*c) == s.to_ascii_lowercase())
        .ok_or_else(|| OpError::UnknownCategory(s.to_owned()))
}

fn category_id(c: Category) -> &'static str {
    match c {
        Category::Straight => "straight",
        Category::Curve => "curve",
        Category::Turnout => "turnout",
        Category::Crossing => "crossing",
    }
}

fn describe_segment(s: &Segment) -> String {
    match *s {
        Segment::Straight { length } => format!("straight {length} mm"),
        Segment::Arc { radius, angle } => format!(
            "arc R{radius} mm {}° {}",
            round(angle.abs().to_degrees()),
            if angle > 0.0 { "left" } else { "right" }
        ),
    }
}

/// The shape of a piece in words, including what its connectors are.
pub fn describe_shape(g: &PieceGeometry) -> String {
    match g {
        PieceGeometry::Straight { length } => format!("straight {length} mm"),
        PieceGeometry::Curve { radius, angle } => format!(
            "curve R{radius} mm {}° {} (flip to turn the other way)",
            round(angle.abs().to_degrees()),
            if *angle > 0.0 { "left" } else { "right" }
        ),
        PieceGeometry::Turnout { routes } => {
            let routes: Vec<String> = routes
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let segs: Vec<String> = r.iter().map(describe_segment).collect();
                    format!("connector {} via {}", i + 1, segs.join(" + "))
                })
                .collect();
            format!(
                "turnout; connector 0 is the points, routes: {}",
                routes.join("; ")
            )
        }
        PieceGeometry::Crossing {
            length_a,
            length_b,
            angle,
            slips,
        } => format!(
            "{} {}°; legs {length_a} / {length_b} mm; connectors 0-1 leg A, 2-3 leg B",
            match slips {
                Slips::None => "crossing",
                Slips::Single => "single slip",
                Slips::Double => "double slip",
            },
            round(angle.to_degrees())
        ),
    }
}

/// Round to 0.01 so views stay readable.
fn round(v: f64) -> f64 {
    let r = (v * 100.0).round() / 100.0;
    if r == 0.0 { 0.0 } else { r }
}

/// Apply changes to a board built by hand, checking them first.
fn apply_board(b: &mut benchwork::HandBoard, c: &BoardChanges) -> Result<(), OpError> {
    use railcraft_core::glam::DVec2;
    let bad = |m: String| Err(OpError::InvalidBoard(m));
    if let Some(k) = c.kind {
        if k == benchwork::BenchPartKind::Trackbed {
            return bad("the trackbed is always generated from the track".into());
        }
        if k.is_sheet() != b.kind.is_sheet() {
            return bad(format!(
                "a {} can't become a {}: timber stays timber, sheets stay sheets",
                b.kind.name().to_lowercase(),
                k.name().to_lowercase()
            ));
        }
        b.kind = k;
    }
    if b.kind == benchwork::BenchPartKind::Trackbed {
        return bad("the trackbed is always generated from the track".into());
    }
    let finite = [
        c.x1, c.y1, c.x2, c.y2, c.length, c.angle, c.dx, c.dy, c.width, c.depth, c.top, c.bottom,
    ]
    .into_iter()
    .flatten()
    .all(f64::is_finite);
    if !finite {
        return bad("numbers must be finite".into());
    }
    if b.kind.is_sheet() {
        if c.x1.is_some()
            || c.y1.is_some()
            || c.x2.is_some()
            || c.y2.is_some()
            || c.length.is_some()
            || c.angle.is_some()
        {
            return bad("a sheet has an outline, not a line: give outline (or dx, dy to move it)".into());
        }
        if let Some(o) = &c.outline {
            if o.len() < 3 || o.iter().flatten().any(|v| !v.is_finite()) {
                return bad("an outline needs at least three points".into());
            }
            b.outline = o.iter().map(|p| DVec2::new(p[0], p[1])).collect();
            b.holes.clear();
        }
    } else {
        if c.outline.is_some() {
            return bad("timber has a line, not an outline: give x1, y1, x2, y2 (or length, angle)".into());
        }
        let (mut a, mut e) = (b.a, b.b);
        a.x = c.x1.unwrap_or(a.x);
        a.y = c.y1.unwrap_or(a.y);
        e.x = c.x2.unwrap_or(e.x);
        e.y = c.y2.unwrap_or(e.y);
        if c.length.is_some() || c.angle.is_some() {
            let dir = e - a;
            let length = c.length.unwrap_or(dir.length());
            let angle = c.angle.unwrap_or(dir.y.atan2(dir.x));
            e = a + DVec2::from_angle(angle) * length;
        }
        if a.distance(e) < 1.0 {
            return bad("a board's line must be at least 1 mm long".into());
        }
        (b.a, b.b) = (a, e);
    }
    if c.dx.is_some() || c.dy.is_some() {
        let d = DVec2::new(c.dx.unwrap_or(0.0), c.dy.unwrap_or(0.0));
        b.a += d;
        b.b += d;
        for p in b.outline.iter_mut().chain(b.holes.iter_mut().flatten()) {
            *p += d;
        }
    }
    for (v, name, lo, hi) in [(c.width, "width", 1.0, 500.0), (c.depth, "depth", 1.0, 500.0)] {
        if let Some(v) = v
            && !(lo..=hi).contains(&v)
        {
            return bad(format!("a {name} of {v} mm is out of range ({lo} to {hi})"));
        }
    }
    for (v, name) in [(c.top, "top"), (c.bottom, "bottom")] {
        if let Some(v) = v
            && !(0.0..=3000.0).contains(&v)
        {
            return bad(format!(
                "a {name} of {v} mm is out of range (0 to 3000 above the floor)"
            ));
        }
    }
    b.w = c.width.or(b.w);
    b.d = c.depth.or(b.d);
    b.top = c.top.or(b.top);
    b.bottom = c.bottom.or(b.bottom);
    for f in &c.follow {
        match f {
            BoardField::Width => b.w = None,
            BoardField::Depth => b.d = None,
            BoardField::Top => b.top = None,
            BoardField::Bottom => b.bottom = None,
        }
    }
    if let (Some(t), Some(bt)) = (b.top, b.bottom)
        && t <= bt
    {
        return bad(format!("its top ({t} mm) must be above its bottom ({bt} mm)"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
