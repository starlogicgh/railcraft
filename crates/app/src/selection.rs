//! What the user has selected in the GUI. Agents work with explicit ids
//! instead, so this lives only in the app.

use railcraft_core::{BenchPartKind, PieceId, ShapeId, glam::DVec2, snap::free_connectors};
use railcraft_document::{Document, EndRef};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Selection {
    pub pieces: BTreeSet<u64>,
    pub shapes: BTreeSet<u64>,
    /// The open end a new piece from the library joins.
    pub end: Option<EndRef>,
    /// A second open end, picked with Shift: the two ends to connect.
    pub other_end: Option<EndRef>,
    /// A benchwork module drawn by hand, and one of its legs.
    pub module: Option<u64>,
    pub leg: Option<usize>,
    /// A board of the benchwork (beam, joist, leg, top, riser, roadbed).
    pub part: Option<PartRef>,
    /// The board built by hand it is (in module `module`), to edit.
    pub board: Option<u64>,
}

/// A board of the generated benchwork. The boards are worked out again on
/// every change, so it is found again by what it is and where it lies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PartRef {
    pub index: usize,
    pub kind: BenchPartKind,
    pub at: DVec2,
}

/// The middle of a board's outline.
pub fn centre(outline: &[DVec2]) -> DVec2 {
    outline.iter().copied().sum::<DVec2>() / outline.len().max(1) as f64
}

impl Selection {
    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty() && self.shapes.is_empty() && self.module.is_none() && self.part.is_none()
    }

    pub fn module(id: u64, leg: Option<usize>) -> Self {
        Self {
            module: Some(id),
            leg,
            ..Default::default()
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn piece(id: u64) -> Self {
        Self {
            pieces: [id].into(),
            ..Default::default()
        }
    }

    /// Select a piece and one of its open ends.
    pub fn at_end(end: EndRef) -> Self {
        Self {
            pieces: [end.piece].into(),
            end: Some(end),
            ..Default::default()
        }
    }

    pub fn single_piece(&self) -> Option<u64> {
        (self.pieces.len() == 1 && self.shapes.is_empty()).then(|| *self.pieces.first().expect("len 1"))
    }

    pub fn single_shape(&self) -> Option<u64> {
        (self.shapes.len() == 1 && self.pieces.is_empty()).then(|| *self.shapes.first().expect("len 1"))
    }

    pub fn toggle_piece(&mut self, id: u64) {
        if !self.pieces.remove(&id) {
            self.pieces.insert(id);
        }
        self.end = None;
        self.other_end = None;
    }

    pub fn toggle_shape(&mut self, id: u64) {
        if !self.shapes.remove(&id) {
            self.shapes.insert(id);
        }
        self.end = None;
        self.other_end = None;
    }

    /// Drop anything that no longer exists (an agent may have deleted it),
    /// and an end that is no longer open.
    pub fn retain_existing(&mut self, doc: &Document) {
        let layout = doc.layout();
        self.pieces.retain(|&id| layout.piece(PieceId(id)).is_some());
        self.shapes.retain(|&id| layout.shape(ShapeId(id)).is_some());
        if self.module.is_some_and(|id| layout.module(id).is_none()) {
            self.module = None;
        }
        if self.module.is_none() {
            self.leg = None;
        }
        if let Some(b) = self.board
            && !self
                .module
                .and_then(|m| layout.module(m))
                .is_some_and(|m| m.boards.iter().any(|x| x.id == b))
        {
            self.board = None;
        }
        if let Some(p) = self.part {
            let parts = &doc.benchwork().parts;
            let same = |i: usize| {
                parts
                    .get(i)
                    .is_some_and(|q| q.kind == p.kind && centre(&q.outline).distance(p.at) < 1.0)
            };
            // A board built by hand is found by its id.
            let by_board = self
                .board
                .and_then(|b| parts.iter().position(|q| q.board == Some(b)));
            self.part = if let Some(index) = by_board {
                let q = &parts[index];
                Some(PartRef {
                    index,
                    kind: q.kind,
                    at: centre(&q.outline),
                })
            } else if same(p.index) {
                Some(p)
            } else {
                (0..parts.len())
                    .find(|&i| same(i))
                    .map(|index| PartRef { index, ..p })
            };
        }
        if let Some(end) = self.end
            && !is_open(doc, end)
        {
            self.end = None;
        }
        if self.end.is_none() || self.other_end.is_some_and(|e| !is_open(doc, e)) {
            self.other_end = None;
        }
    }
}

pub fn is_open(doc: &Document, end: EndRef) -> bool {
    free_connectors(doc.layout())
        .iter()
        .any(|&(id, c, _)| id.0 == end.piece && c == end.connector)
}

/// The first open end of a piece, skipping `except`.
pub fn first_open_end(doc: &Document, piece: u64, except: Option<usize>) -> Option<EndRef> {
    free_connectors(doc.layout())
        .into_iter()
        .find(|&(id, c, _)| id.0 == piece && Some(c) != except)
        .map(|(_, connector, _)| EndRef { piece, connector })
}
