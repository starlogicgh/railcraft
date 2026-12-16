# RailCraft

Rust workspace: model railroad designer + train controller (egui/eframe desktop app).

- Units: layout coordinates are millimetres, y up; angles in radians, counter-clockwise.
  Connector headings point outward from their piece.
- `core`, `control`, `protocols` and `fileformat` must not depend on egui or any UI crate.
- File formats are versioned (`format_version`); never break loading of older files.
- Track catalogs are built from published dimensions; never copy other programs' libraries.
- Before finishing: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
