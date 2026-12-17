# Benchwork boards drawn by hand

Status: steps 1 to 3 built (core model and generator, document operations and MCP tools, the designer); step 4 to do. Follows on from
[benchwork-modules.md](benchwork-modules.md).

## What it is

Today every board of the benchwork is generated: the frame, legs, top,
risers and roadbed are worked out again from the track and the modules on
every change. You can shape them only through settings, module edges and leg
positions. This feature lets you build a module board by board yourself, and
place every board exactly.

Decisions (2026-12-16):

- **Per module.** A module is either generated or built by hand. "Build by
  hand" starts from a copy of its generated boards, which you then move, add
  to or delete. "Generate again" goes back and throws the hand-made boards
  away (with a warning). Other modules stay generated.
- **Line plus timber.** A beam, joist, leg or riser is drawn like a ruler,
  from one end to the other, at any angle. It gets the timber section from
  the settings (for example 18 × 70), which can be changed per board. Its
  length is exact and goes into the cut list.
- **Board kinds:** beams and joists, legs, risers, and plywood sheets (top or
  roadbed) drawn as an outline.
- **Precision:** Properties shows exact fields; dragging snaps to 1 mm and to
  the ends and edges of other boards; while drawing you can type a length.

## Heights: default, or set

Every height has a default that follows the module, and can be overridden:

| Board | Default bottom → top | Override |
| --- | --- | --- |
| Beam, joist | the module's frame: frame top − timber depth → frame top | z of the top |
| Leg | floor → under the frame | z of the top (the floor stays 0) |
| Riser | frame top → under the roadbed or track above it | z of the top |
| Sheet (top) | the module's table top height − plywood → top height | z of the top |
| Sheet (roadbed) | follows the track it carries, like generated roadbed | z of the top |

A field showing a default says so ("auto, 930 mm") and turns into a set value
when you type in it; clearing it goes back to the default.

## What stays automatic in a hand-built module

The trackbed (cork) still follows the track. The checks still run: track
that isn't carried, roadbed without risers, legs outside the module, boards
crossing each other's space. A riser drawn under track you then move up gets
a warning, not a silent change.

## Steps

1. **Core model and generator** (`railcraft-core`)
   - `BenchModule.by_hand: bool` and `BenchModule.boards: Vec<HandBoard>`.
   - `HandBoard { id, kind, a, b, outline, holes, w, d, top, bottom }`: all
     timber is a centre line `a`–`b` in plan with a width `w` across it (a
     leg is a short line, a riser a line across the track); beams and
     joists are `d` deep, sheets are their `outline`, `d` thick. `None`
     means the default above. The kinds are the generated ones (side beam,
     end beam, joist, leg, riser, top, roadbed).
   - The generator turns a by-hand module's boards into parts on the right
     layer, with real outlines, lengths and heights, and skips generating
     frame, legs, top, risers and roadbed for it. The checks run as usual.
   - `copy_generated(module)` gives the boards "Build by hand" starts from.
   - Format version 8 (older files have no hand-made boards).
   - Tests: a module built by hand gives the same cut list as before until
     something changes; heights follow the module until set; a riser under
     moved track is flagged.
2. **Document operations and MCP tools**: `build_by_hand(module)`,
   `generate_again(module)`, `add_board(module, kind, a, b, ...)`,
   `update_board(module, board, changes)` with exact x/y/z, length, angle,
   section and orientation, and `delete_board`. Plus a protocol test that
   builds a module by hand through the protocol.
3. **Designer**
   - **Board tool (B)** with a kind picker (beam/joist, leg, riser, sheet).
     Click start, click end; snaps to 1 mm and to the ends and edges of other
     boards; type a length while drawing. Sheets are drawn as a polygon.
   - Selecting and dragging a board, or one of its ends.
   - **Properties**: x, y, z of both ends, length, angle, section, on edge or
     flat, with defaults shown as "auto" until set.
   - "Build by hand" and "Generate again" on a module (Properties and the
     Benchwork pane's module list).
   - New boards go to their own layer (Frame, Risers, Table top, Roadbed),
     whatever the current layer is.
   - Fix: a drawing tool used while the current layer is a benchwork layer
     says where the drawing went, instead of moving it silently.
4. **Try it** with the boards of the real test track.
