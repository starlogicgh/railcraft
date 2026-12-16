//! RailCraft core: the layout model, track geometry and snapping.
//!
//! This crate has no UI dependency so the geometry can be unit tested
//! and shared by the designer, the 3D view and the controller.

pub mod geometry;
pub mod layout;
pub mod snap;

pub use geometry::{Connector, PieceGeometry, Pose};
pub use layout::{Layout, PieceId, PlacedPiece};
pub use snap::{SnapCandidate, find_snap, pose_for_connection};
