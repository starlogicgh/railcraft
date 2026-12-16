# RailCraft

Model railroad design and train control in one application, for macOS, Linux and Windows.

- **Designer**: drag-and-drop sectional track, snapping, heights, landscape and a 3D view.
- **Train library**: locomotives, decoders, speed profiles.
- **Controller**: drives trains automatically using the blocks, turnouts and signals from the design.
- **Built-in MCP server**: AI agents can design layouts and run trains with the same
  capabilities as a human operator.

## Workspace

| Crate | Purpose |
|---|---|
| `crates/core` | Layout model, track geometry, snapping |
| `crates/catalog` | Track systems and their pieces |
| `crates/fileformat` | Design file (`.railcraft`) and train library formats |
| `crates/control` | Blocks, routes, interlocking, automation |
| `crates/protocols` | Command station drivers (Z21, DCC-EX, LocoNet, …) and a simulator |
| `crates/render3d` | 3D view |
| `crates/app` | The desktop application (egui/eframe) |

## Building

Install Rust with [rustup](https://rustup.rs), then:

```bash
cargo run -p railcraft
cargo test --workspace
```
