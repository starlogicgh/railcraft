//! File formats: the design file (`.railcraft`) and the train library (`.rctrains`).
//!
//! Every file carries a format version so older files keep loading
//! as the format grows.

use railcraft_core::Layout;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const DESIGN_EXTENSION: &str = "railcraft";
pub const DESIGN_FORMAT_VERSION: u32 = 1;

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
        let file: DesignFile = serde_json::from_str(s)?;
        if file.format_version > DESIGN_FORMAT_VERSION {
            return Err(FileError::TooNew {
                found: file.format_version,
                supported: DESIGN_FORMAT_VERSION,
            });
        }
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
    fn rejects_newer_version() {
        let json = r#"{"format_version": 999, "layout": {"name": "x", "pieces": [], "next_id": 0}}"#;
        assert!(matches!(
            DesignFile::from_json(json),
            Err(FileError::TooNew { .. })
        ));
    }
}
