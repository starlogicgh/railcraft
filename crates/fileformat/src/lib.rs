//! File formats: the design file (`.railcraft`) and the train library (`.rctrains`).
//!
//! Every file carries a format version so older files keep loading
//! as the format grows.

use railcraft_core::Layout;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const DESIGN_EXTENSION: &str = "railcraft";
/// 1: track pieces only. 2: layers, blocks, shapes and heights.
/// 3: benchwork settings. 4: track support per piece (bridges) and
/// roadbed/trackbed widths. (5 and 6 are on the controller branch.)
/// 7: benchwork modules drawn by hand. 8: modules built board by board.
/// Older versions load: missing parts get defaults (see `Layout::normalize`).
pub const DESIGN_FORMAT_VERSION: u32 = 8;

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid file: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("file format version {found} is newer than this RailCraft supports ({supported})")]
    TooNew { found: u32, supported: u32 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignFile {
    pub format_version: u32,
    pub layout: Layout,
}

impl DesignFile {
    pub fn new(layout: Layout) -> Self {
        Self {
            format_version: DESIGN_FORMAT_VERSION,
            layout,
        }
    }

    pub fn to_json(&self) -> Result<String, FileError> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn from_json(s: &str) -> Result<Self, FileError> {
        let mut file: DesignFile = serde_json::from_str(s)?;
        if file.format_version > DESIGN_FORMAT_VERSION {
            return Err(FileError::TooNew {
                found: file.format_version,
                supported: DESIGN_FORMAT_VERSION,
            });
        }
        file.layout.normalize();
        Ok(file)
    }

    pub fn save(&self, path: &Path) -> Result<(), FileError> {
        Ok(std::fs::write(path, self.to_json()?)?)
    }

    pub fn load(path: &Path) -> Result<Self, FileError> {
        Self::from_json(&std::fs::read_to_string(path)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use railcraft_core::{PieceGeometry, Pose};

    #[test]
    fn round_trip() {
        let mut layout = Layout::new("Test");
        layout.add_piece(
            "generic-h0/G1",
            PieceGeometry::Straight { length: 180.0 },
            Pose::IDENTITY,
        );
        let file = DesignFile::new(layout);
        let loaded = DesignFile::from_json(&file.to_json().unwrap()).unwrap();
        assert_eq!(file, loaded);
    }

    #[test]
    fn drawn_modules_round_trip_and_older_files_have_none() {
        let mut layout = Layout::new("Test");
        let id = layout.add_module(
            "Station",
            railcraft_core::glam::DVec2::new(0.0, 0.0),
            railcraft_core::glam::DVec2::new(1200.0, 600.0),
        );
        let m = layout.module_mut(id).unwrap();
        m.top_height = Some(900.0);
        m.style = Some(railcraft_core::benchwork::BenchStyle::OpenGrid);
        m.legs = Some(vec![railcraft_core::glam::DVec2::new(40.0, 40.0)]);
        let file = DesignFile::new(layout);
        let json = file.to_json().unwrap();
        assert!(json.contains("\"format_version\": 8"), "{json}");
        assert_eq!(DesignFile::from_json(&json).unwrap(), file);

        let old = r#"{"format_version": 4, "layout": {"name": "v4", "pieces": [], "next_id": 1}}"#;
        let loaded = DesignFile::from_json(old).unwrap();
        assert!(loaded.layout.modules.is_empty());
        assert!(
            loaded.layout.benchwork.fill_rest,
            "older files fill in everything, as before"
        );
    }

    #[test]
    fn boards_built_by_hand_round_trip_and_version_7_files_have_none() {
        use railcraft_core::{BenchPartKind, HandBoard, glam::DVec2};
        let mut layout = Layout::new("Test");
        let id = layout.add_module("Station", DVec2::ZERO, DVec2::new(1200.0, 600.0));
        layout.module_mut(id).unwrap().by_hand = true;
        let mut joist = HandBoard::timber(
            BenchPartKind::Joist,
            DVec2::new(600.0, 18.0),
            DVec2::new(600.0, 582.0),
        );
        joist.d = Some(45.0);
        joist.top = Some(980.0);
        layout.add_board(id, joist).unwrap();
        let top = HandBoard::sheet(
            BenchPartKind::Top,
            vec![DVec2::ZERO, DVec2::new(1200.0, 0.0), DVec2::new(1200.0, 600.0)],
        );
        layout.add_board(id, top).unwrap();
        assert_eq!(
            layout.add_board(999, HandBoard::timber(BenchPartKind::Leg, DVec2::ZERO, DVec2::X)),
            None
        );
        let file = DesignFile::new(layout);
        let json = file.to_json().unwrap();
        assert_eq!(DesignFile::from_json(&json).unwrap(), file);

        let v7 = r#"{"format_version": 7, "layout": {"name": "v7", "pieces": [], "next_id": 2,
            "modules": [{"id": 1, "name": "A", "min": [0.0, 0.0], "max": [1000.0, 500.0]}]}}"#;
        let loaded = DesignFile::from_json(v7).unwrap();
        let a = &loaded.layout.modules[0];
        assert!(!a.by_hand && a.boards.is_empty());
    }

    #[test]
    fn loads_version_1_files() {
        let json = r#"{"format_version": 1, "layout": {"name": "v1", "pieces": [
            {"id": 0, "article": "marklin-c/24188",
             "geometry": {"kind": "straight", "length": 188.3},
             "pose": {"pos": [0.0, 0.0], "heading": 0.0}}], "next_id": 1}}"#;
        let file = DesignFile::from_json(json).unwrap();
        let layout = &file.layout;
        assert_eq!(layout.pieces.len(), 1);
        assert_eq!(layout.pieces[0].layer, layout.default_track_layer());
        assert_eq!(layout.pieces[0].height, None);
    }

    #[test]
    fn rejects_newer_version() {
        let json = r#"{"format_version": 999, "layout": {"name": "x", "pieces": [], "next_id": 0}}"#;
        assert!(matches!(
            DesignFile::from_json(json),
            Err(FileError::TooNew { .. })
        ));
    }
}
