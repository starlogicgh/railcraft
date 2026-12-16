# RailCraft

Rust workspace: model railroad designer + train controller (egui/eframe desktop app).

## Agents are first-class users

RailCraft has a built-in MCP server. An AI agent must be able to do everything a
human can: design layouts, and later run trains ("fetch those cars and take them
to the freight yard").

- Every operation lives in a UI-free crate (core, control, …) as a plain function
  or command. The GUI and the MCP server are both thin front ends over the same
  operations; never put behaviour only in the egui code.
- Operations take explicit ids/arguments (not "the current selection") and return
  structured results and errors that an agent can act on.
- Agent and human work on the same live document; changes from either side show
  up in the other.
- When running trains, agents go through the same interlocking, route reservation
  and safety checks as automation. Nothing bypasses them; emergency stop always wins.

## Conventions

- Units: layout coordinates are millimetres, y up; angles in radians, counter-clockwise.
  Connector headings point outward from their piece.
- `core`, `control`, `protocols` and `fileformat` must not depend on egui or any UI crate.
- File formats are versioned (`format_version`); never break loading of older files.
- Track catalogs are built from published dimensions; never copy other programs' libraries.
- Before finishing: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
