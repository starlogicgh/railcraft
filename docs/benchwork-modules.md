# Benchwork modules drawn by hand

Status: steps 1 to 3 built (core model and generator, document operations and MCP tools, the designer); steps 4 and 5 to do.

## Today

The benchwork is generated from the track. RailCraft takes the track's
footprint, cuts it into a grid of modules no larger than the maximum module
size, and gives each module a frame, legs, a top or roadbed and risers. The
settings are stored in the layout; the parts are worked out again whenever
the track changes. Shapes drawn on a below-track layer are only drawings:
the generator ignores them.

## What we're adding

You draw the modules yourself. Each rectangle you mark as a module is one
module: you decide where the joints go, for example so that a module fits
your car or through a doorway. RailCraft builds everything on it as it does
now: the frame, legs, top or roadbed, risers and the cut list.

Decided:

- One drawn rectangle is one module. L and U shapes are built from several
  rectangles. Angled and odd shapes come later.
- Per module you can set its own **name**, **height**, **style** (table top
  or open grid) and **legs** (move one, or leave it out).
- Modules you haven't drawn are still generated, so a layout with no drawn
  modules works exactly as now.

## How it works

### Layout (core, design format 7)

- `Layout.modules: Vec<BenchModule>` (empty by default, so older files load
  unchanged):
  - `id`, `name`;
  - `min`, `max`: the rectangle, mm;
  - `top_height: Option<f64>`, `style: Option<BenchStyle>`: none means the
    layout-wide setting;
  - `legs: LegPlan`: `Auto`, or `Manual(Vec<DVec2>)`, leg centres relative
    to the module, so they move with it;
  - `rotation` stays 0 for now (rectangles along the axes, like today's
    modules).
- A drawn module is a real object, not a shape with a flag. It stays
  editable when you move or resize it, and it can't drift onto a drawing
  layer by accident.

### Generator (core::benchwork)

- `generate` starts from `layout.modules` when there are any. The grid it
  builds today is only used for track outside every drawn module, and only
  when "fill the rest automatically" is on (the default). Otherwise that
  track gets a warning: "track off the benchwork".
- `frame()` already builds one rectangular module. It gets the module's own
  height and style, and builds the legs from the module's leg plan instead
  of always spreading them.
- Roadbed, risers and trackbed are clipped per module as now. Risers stand
  on that module's frame at that module's height.
- New warnings:
  - modules that overlap;
  - a turnout across a module joint (already found for generated modules);
  - a manual leg outside its module or in the way of a joist;
  - a module lower than the track it carries needs, given the shortest
    riser.
- Module names come from `BenchModule.name`, then go to the cut list,
  drawings and the 3D export.

### Document operations (railcraft-document)

- `create_module(name, min, max)`, `update_module(id, &ModuleChanges)`
  (name, rectangle, height, style, legs), `delete_module(id)`.
- `modules_from_generated()`: turns the current generated modules into
  drawn ones, so you can start from the automatic design and adjust it.
- `set_leg(module, index, at)`, `add_leg`, `remove_leg`: these switch the
  module's leg plan to manual.

### Designer (crates/app)

- A **Module** tool on the tool strip (M). Drag a rectangle on the plan to
  make one; it snaps to 10 mm and to the edges of neighbouring modules.
- Selecting a module shows handles: drag the body to move it, an edge to
  resize, a leg to move it. Delete removes the selected module or leg.
- **Properties** for a selected module show its name, size and position,
  height ("layout default" or a value), style, and legs (automatic or by
  hand, with "Reset legs").
- The **Benchwork** pane gets a Modules list (name, size, click to select),
  "Start from the generated modules", and "Fill the rest automatically".
- Drawn modules show with a solid outline and their name; generated ones
  are dashed. That way you can see what you set yourself.

### MCP (crates/mcp)

- Tools: `create_module`, `update_module`, `delete_module`,
  `modules_from_generated`, and the leg operations. `get_benchwork` lists
  modules with `drawn: true|false`.
- Protocol test: an agent draws two modules for an L-shaped layout, lowers
  one, moves a leg, and reads back the cut list and warnings.

## Steps

1. Core: `BenchModule`, format 7, and the generator working from drawn
   modules (height, style, legs). Unit tests: an L of two modules; a
   lowered module, with risers following it; a manual leg; overlap and
   off-the-benchwork warnings.
2. Document operations and MCP tools, with the protocol test.
3. Designer: the Module tool, selection and handles, Properties, and the
   Benchwork pane's Modules list.
4. "Start from the generated modules", and the generated/drawn look on the
   plan.
5. Try it on the test loop: draw modules to fit your test track's real
   boards, and compare the cut list.

## Later

- Angled and odd-shaped modules (polygon outlines and frames with slanted
  sides).
- Lift-out sections and bridges between modules.
- Separate drawings per module for building (top view with dimensions).
