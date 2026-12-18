//! RailCraft core: the layout model, track geometry and snapping.
//!
//! This crate has no UI dependency so the geometry can be unit tested
//! and shared by the designer, the 3D view and the controller.

pub mod areas;
pub mod autoconnect;
pub mod benchwork;
pub mod geometry;
pub mod heights;
pub mod layout;
pub mod snap;
pub mod switches;
pub mod track;

pub use glam;

pub use autoconnect::{Fill, FillOptions, FillPart, FillStep, plan_fill};
pub use benchwork::{
    BenchLayer, BenchModule, BenchPart, BenchPartKind, BenchStyle, BenchWarning, Benchwork,
    BenchworkSettings, CutLine, HandBoard, Module, TrackInfo, TrackbedMode, boards_from,
};
pub use geometry::{Connector, PieceGeometry, Pose, Segment, Slips, TrackPath};
pub use heights::{HeightConflict, HeightReport};
pub use layout::{
    Area, AreaId, Block, BlockId, Color, FeedbackContact, HeightRules, Layer, LayerId, LayerKind, Layout,
    NetTransport, PieceId, PlacedPiece, Shape, ShapeId, ShapeKind, StationSettings, TrackSupport,
};
pub use snap::{SnapCandidate, attach_piece, find_snap, flip_piece, joined_to, pose_for_connection};
pub use switches::{AccessoryProtocol, Port, SwitchControl, SwitchPosition};
