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
| `crates/document` | The open layout and every operation on it, shared by GUI and MCP |
| `crates/mcp` | The built-in MCP server (and the headless `railcraft-mcp` binary) |
| `crates/core` | Layout model, track geometry, snapping |
| `crates/catalog` | Track systems and their pieces |
| `crates/fileformat` | Design file (`.railcraft`) and train library formats |
| `crates/control` | Blocks, routes, interlocking, automation |
| `crates/protocols` | Command station drivers (Z21, DCC-EX, LocoNet, …) and a simulator |
| `crates/render3d` | 3D view |
| `crates/app` | The designer (egui/eframe) |
| `crates/roster` | The train library: collections (one SQLite file each), items, decoders, sets, pictures |
| `crates/trains-app` | RailCraft Trains, the train library app |
| `crates/ui` | Theme and icons shared by the apps |

## Building

Install Rust with [rustup](https://rustup.rs), then:

```bash
cargo run -p railcraft            # the designer
cargo run -p railcraft-trains     # the train library
cargo test --workspace
```

Installers for macOS and Windows are built on GitHub from a version tag; see
[docs/releases.md](docs/releases.md).

## Agents (MCP)

The desktop app runs an MCP server at `http://127.0.0.1:7420/mcp` while it is open.
The agent and you edit the same layout, and its changes appear in the window as it makes them.
Set `RAILCRAFT_MCP_PORT` to use another port, or to `off` to disable it.

Connect Claude Code to the running app:

```bash
claude mcp add --transport http railcraft http://127.0.0.1:7420/mcp
```

Or run it headless over stdio, without the GUI:

```bash
cargo build --release -p railcraft-mcp
claude mcp add railcraft -- "$PWD/target/release/railcraft-mcp"
```

Tools:

- Reading: `list_track_systems`, `list_pieces`, `get_layout`, `parts_list`
- Track: `add_piece`, `delete_pieces`, `flip_piece`, `move_pieces_to_layer`
- Joining ends: `plan_connection` (dry run), `connect_ends`
- Benchwork: `set_benchwork` (on/off, table or open grid, sizes), `get_benchwork` (modules, cut list, warnings, every board), `set_track_support` (no benchwork under bridges and viaducts)
- 3D model: `export_model` (glTF .glb or OBJ, choose frame/top/risers/roadbed/trackbed/track)
- Heights: `set_piece_heights`, `set_height_rules` (conflicts are listed in `get_layout`)
- Layers: `create_layer`, `update_layer`, `delete_layer`, `move_layer`
- Blocks: `create_block`, `update_block`, `delete_block`, `set_pieces_block`
- Drawing (benchwork, scenery, labels): `add_shape`, `update_shape`, `delete_shapes`
- Files: `new_layout`, `save_layout`, `open_layout`

### The train library

RailCraft Trains runs its own MCP server at `http://127.0.0.1:7421/mcp`
(`RAILCRAFT_TRAINS_MCP_PORT` to change it or `off`). Ask an agent things like
"I just bought Märklin 39218, look up its details and pictures and add it; the DCC address is 212".

```bash
claude mcp add --transport http railcraft-trains http://127.0.0.1:7421/mcp
```

- Collection: `get_collection` (counts and total value), `create_collection`, `open_collection`, `update_collection`, `list_choices`
- Items: `list_items`, `get_item`, `add_item` (with its decoder), `update_item`, `delete_items`, `duplicate_item`
- Digital: `add_decoder`, `update_decoder` (addresses, protocols, functions with roles, CVs), `delete_decoder`
- Driving: `update_driving`, `set_speed_profile`; history: `add_maintenance`, `delete_maintenance`
- Sets: `list_sets`, `get_set`, `add_set`, `update_set`, `delete_sets`
- Pictures: `add_photo` (from a web address, a file or base64), `update_photo`, `delete_photo`

A collection is a plain SQLite file (`.sqlite`) that any SQLite tool can read; see
[docs/train-library.md](docs/train-library.md).

## Licence

MIT: anyone may use, change and share the code, as long as they keep the
copyright notice and licence text. See [LICENSE](LICENSE).
