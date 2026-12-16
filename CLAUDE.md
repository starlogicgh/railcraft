# RailCraft

Rust workspace: model railroad designer + train controller (egui/eframe desktop app).

## Agents are first-class users

RailCraft has a built-in MCP server. An AI agent must be able to do everything a
human can: design layouts, and later run trains ("fetch those cars and take them
to the freight yard").

- Every operation lives in a UI-free crate as a plain function: layout editing in
  `railcraft-document` (`Document`), later train control alongside it. The GUI
  (`crates/app`) and the MCP server (`crates/mcp`) are both thin front ends over the
  same operations; never put behaviour only in the egui code or only in a tool.
- A new operation gets both a GUI control and an MCP tool, plus a test in
  `crates/mcp/tests/protocol.rs` that drives it through the protocol.
- Operations take explicit ids/arguments (not "the current selection") and return
  structured results and errors that an agent can act on.
- Agent and human work on the same live document; changes from either side show
  up in the other.
- When running trains, agents go through the same interlocking, route reservation
  and safety checks as automation. Nothing bypasses them; emergency stop always wins.

## Conventions

- Units: layout coordinates are millimetres, y up; angles in radians, counter-clockwise.
  Connector headings point outward from their piece.
- `core`, `control`, `protocols`, `fileformat` and `roster` must not depend on egui or any UI crate.
- Two apps share `crates/ui` (theme, icons): the designer (`crates/app`, MCP on port 7420) and
  RailCraft Trains, the train library (`crates/trains-app`, MCP on 7421, tools in `crates/mcp/src/trains.rs`).
  The library's operations live in `crates/roster` (one SQLite file per collection).
- File formats are versioned (`format_version`); never break loading of older files.
- Track catalogs are built from published dimensions; never copy other programs' libraries.
- Before finishing: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
