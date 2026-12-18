# RailCraft controller (design proposal)

Status: **being built**: Operate mode runs on the simulator, and the Märklin
CAN driver for the real layout is built but not yet tried on hardware. Decisions so far:

- **Command station: Märklin Mobile Station 2 with a Gleisbox.** The Gleisbox
  has no network or USB port for a PC; the PC reaches its CAN bus through a
  small bridge that speaks Märklin's CS2 network protocol (a Raspberry Pi with
  a CAN board running can2lan, or an ESP32/Pico bridge). So the first real
  driver is **Märklin CAN over the network**, which also covers a CS2 or CS3
  later without changes. The MS2 stays connected (it registers mfx locos and
  remains a handheld); changes made on it show up in RailCraft.
- **The controller is an Operate mode in the designer**, not a third app: same
  window, same live layout, and the designer's MCP server gets the control
  tools.
- **One occupancy section per block**, stopping by calculation from the
  train's speed profile and the block length; brake and stop contacts can be
  added later.
- **Signals on screen first**; driving real signals comes later.
- **Simulator first**: all logic is built and tested against the simulator
  before anything moves on the real layout.

The controller drives real trains on the layout drawn in the designer, using
the trains in the collection. Like everything in RailCraft, every operation is
a plain function in a UI-free crate, with a GUI control and an MCP tool on
top, so an agent can do what a person can: "take the V 200 to the freight
yard". Agents go through exactly the same interlocking and safety checks as
automation; nothing bypasses them, and emergency stop always wins.

## What the controller has to do

The programs people compare with (TrainController, Koploper, iTrain, Rocrail,
Win-Digipet) all work in the same layers, from bottom to top:

1. **Talk to the command station.** The PC never sends DCC or Motorola to the
   rails itself: a command station does (Märklin Central Station, Roco/Fleischmann
   Z21, ESU ECoS, DCC-EX, LocoNet systems…). The controller sends it "loco
   address 21, speed 40, forwards", "accessory 12, straight", "power off", and
   hears back what the feedback modules report and what someone did on a
   handheld.
2. **Know the layout as the trains see it.** Which pieces form which block,
   which turnout has which address and which output is which route, where the
   signals and feedback contacts are, how long each block is.
3. **Know where every train is.** Feedback only says "something is in block
   B7"; the controller keeps track of *which* train that is and which way it
   faces, by following trains from block to block.
4. **Interlocking.** A train may only move into track that is reserved for it:
   a route (blocks plus turnout positions) is locked for one train at a time,
   conflicting routes are refused, a turnout under a reserved route can't be
   switched, and track is released behind the train as it leaves.
5. **Automation.** Drive a train from A to B by itself: find a path, reserve
   ahead, set the turnouts, run at the right speed, slow down in time and stop
   at the right place. Then schedules: "shuttle between these two stations",
   "pick a free track in the staging yard".
6. **Operating.** Later: making up and splitting trains, fetching cars,
   timetables.

## What RailCraft already has that others don't

- **The real track geometry.** The designer knows every piece, how they
  connect and their exact lengths. So the controller can work out the length
  of every block, which blocks connect to which, and **every possible route
  between blocks, automatically**. In TrainController and Koploper you draw
  a separate track diagram and enter block lengths and routes by hand.
- **Blocks are already drawn** (pieces belong to a block in the designer).
- **The trains' facts are in the collection**: decoder addresses and
  protocols, functions with roles (headlights, horn, Telex coupler…), speeds,
  acceleration and braking, length. A set's length is the sum of its cars.
- **Agents are built in**, through the same operations.

## Proposal

### 1. Command stations (`crates/protocols`)

One interface for every command station: send commands, receive events.

- Commands: track power on/off, emergency stop, loco speed/direction/
  functions (by decoder address and protocol: DCC, MM, mfx), switch an
  accessory output (turnout, signal aspect), read feedback.
- Events: a feedback contact changed, a loco was changed elsewhere (handheld,
  Central Station screen), power off / short circuit, connection lost.
- It runs on its own thread; the controller never waits on the network.

Drivers, in this order:

1. **Simulator.** A pretend command station *and pretend trains*: trains move
   along the real track geometry at their real speed, and trigger feedback
   contacts as they pass. All controller logic, automation and the MCP tools
   are developed and tested against it, and anyone can try RailCraft without
   a layout.
2. **Märklin CAN over the network** (Märklin's published CS2 CAN protocol,
   wrapped in UDP/TCP on port 15731): a Mobile Station 2 with a Gleisbox through
   a CAN bridge, or a Central Station 2/3 directly. Handles MM, mfx and DCC
   locos, accessories, and s88 feedback on the CAN bus.
3. **Z21** (Roco's published LAN protocol, UDP 21105), including its R-Bus and
   LocoNet feedback.
4. **DCC-EX** (open source, serial or network).
5. Later: ESU ECoS, LocoNet (Intellibox, Digitrax).

### 2. The layout's control settings (design file, `format_version` 5)

Stored in the layout, next to the track, edited where you see the track:

- **Turnouts and slips**: the accessory decoder address (and protocol), which
  output means which route, inverted or not, switching time. A three-way
  turnout or double slip uses two addresses.
- **Feedback contacts**: bus and address (e.g. s88 module 2, contact 5), what
  kind (an isolated occupancy section, or a momentary contact), and where on
  the track it is.
- **Blocks**, adding to what the designer has: which contact(s) report the
  block occupied, optional brake and stop contacts per direction, the stop
  position per direction, maximum speed, kind (main line, station track,
  siding, staging), which trains may use it, whether trains may reverse there.
- **Signals**: placed at the end of a block, facing a direction, with their
  aspects and the accessory address(es) that show each aspect. Signals can be
  real or only on screen.
- **Routes** are computed from the track, not stored; you can forbid some or
  give some preference.

### 3. Trains on the layout

- A train on the layout is a set from the collection (loco plus cars, in
  order) or a single loco or car. Each collection item can be on the layout
  only once; placing it twice is a conflict (as agreed for the library).
- The layout refers to the collection and items by id, never copies.
- Where each train stands (block, which way it faces) is saved, so after a
  restart the trains are where they were. Feedback is checked against it at
  start: "B7 occupied, but no train there: which one is it?"
- Train tracking: when a train leaves a block, the block it enters is the one
  that becomes occupied next along its path; unexpected occupancy stops
  everything near it (a car came loose, something fell on the track).

### 4. Interlocking and safety (`crates/control`)

- A route is reserved for one train: its blocks and turnouts are locked.
  Locked turnouts can't be switched, by hand, by automation or by an agent.
- Conflicting routes (sharing track, crossing, flank) are refused.
- Track is released behind the train, block by block.
- Speed limits: block, route (diverging turnouts), train (from the
  collection), lowest wins.
- **Emergency stop** stops all trains and switches the track off; nothing
  overrides it. A lost connection or an unexplained occupancy also stops
  trains.
- Every refusal comes back as a clear reason an agent can act on: "route
  blocked: turnout W3 is locked by train ICE 4".

### 5. Automation

- **Send a train**: from its block to a destination block or a kind of block
  ("any free staging track"). The controller finds the path over the block
  graph, reserves a few blocks ahead, sets turnouts, sets signals, drives, and
  brakes in time.
- **Stopping at the right place**: with a stop contact if there is one;
  otherwise by calculation from the train's speed and its measured speed
  profile and the block length (which RailCraft knows from the geometry). One
  occupancy section per block is enough; brake and stop contacts are optional
  and make it more exact.
- **Speed measuring**: a guided run over a known stretch of track measures a
  loco's real speed per speed step and stores it in the collection (the
  collection already has a place for it).
- **Schedules**: a list of destinations with waits, run once or repeatedly;
  shuttle trains; a pick of free tracks.
- Later: making up trains (couple, uncouple with the Telex function, run
  around), and timetables against a model clock.

### 6. The application

Two options (see the questions below). Either way it shows the plan from the
designer (blocks coloured by state: free, reserved, occupied, with train
names), throttles for trains, clickable turnouts and signals, power and a big
emergency stop button, and a log of what happened and why.

### 7. MCP for agents

The same operations as tools, for example: `get_layout_state` (power, trains
and where they are, blocks, turnouts), `power`, `emergency_stop`,
`place_train`, `drive` (manual speed), `set_function` (by F-number or role,
like "horn"), `switch_turnout`, `set_route`, `send_train` (automation; returns
a job id), `stop_train`, `get_events`. Every tool goes through interlocking;
a refusal says why. Protocol tests drive them against the simulator.

## Architecture: state, threads and commands

The hard part of a controller is not sending a command; it's keeping one true
picture of the layout while a person, an agent, automation and the command
station all change things at the same time. The plan:

### Three kinds of state, kept apart

| Kind | What | Where it lives | Changes |
|---|---|---|---|
| **Configuration** | Turnout addresses and outputs, switching time, contacts, block settings, signals | The layout file (designer), `format_version` 5 | When you set things up |
| **Operating state** | Turnout positions, which train stands where and which way it faces, track power | A small operating file next to the layout (`<layout>.railcraft-state`), saved shortly after every change | While running |
| **Live state** | Speeds, reservations, jobs, commands on their way, timers | Memory only | Many times a second |

The layout file stays a clean design you can share; the operating file is what
makes "the trains are where I left them" work.

**Turnout positions have to be remembered by RailCraft.** Märklin accessory
decoders don't report where a turnout stands, so RailCraft is the source of
truth: it remembers the last position it commanded. Each turnout has a
*commanded* position, a *moving* flag while the coil is switching, and
*unknown* until it has been switched once. At start you can resend every
position ("sync turnouts"), paced so the coils don't all fire at once.

### One place decides: the controller core

All operating and live state is owned by a single **controller core** running
on its own thread. Nothing else changes state directly; everything sends the
core a request and gets an answer.

```
  Person (UI)  ─┐                                 ┌─> snapshot (read-only) ─> UI, MCP
  Agent (MCP)  ─┼─> requests ─> CONTROLLER CORE ──┤
  Automation   ─┘     ^           (one thread,     └─> commands ─> station queue ─> driver ─> CAN bridge
                      │            owns all state)                                   │
                      └──────────── events: feedback, loco changed on MS2, power, ack, timeouts
```

- The core handles one thing at a time, in order: a request from the UI or an
  agent, an event from the command station, or a timer tick (every 50 ms, for
  acceleration, braking and position estimates). Because only the core
  decides, there are no races: two requests for the same turnout can't both
  win, and interlocking is checked in exactly one place.
- Requests are intents ("switch W3 to diverging", "train V 200 speed 60",
  "send ICE to staging"). The core checks them against interlocking and
  answers **accepted** or **refused, with a reason** ("W3 is locked by the route
  of ICE 4"). The same answer goes to the UI and to an agent.
- After every change the core publishes a **snapshot** (an immutable copy with
  a revision number). The UI draws from the latest snapshot every frame and
  MCP tools read it; neither can block the core, and the core never waits for
  the screen.
- Every change is also an **event** in a numbered log (power off, train
  entered B7, route set, request refused…), shown in the UI and readable by
  agents ("what happened since event 1200?").

### Talking to the command station: a queue with priorities

The driver runs on its own thread and owns the network connection. The core
puts commands in its queue; the driver sends them in this order:

1. **Emergency stop and power**: jump the queue, always.
2. **Loco speed and direction**: a newer speed for the same loco replaces one
   still waiting, so a throttle being dragged doesn't flood the bus; stops go
   first.
3. **Functions** (lights, horn).
4. **Accessories** (turnouts, later signals): one coil at a time, switched on
   for the turnout's switching time (e.g. 200 ms) and off again, then the next.
   A route with five turnouts takes about a second; the route only counts as
   set when the last one is done.

The driver reports back: confirmed by the station, failed, or timed out. A lost
connection becomes an event: the core stops all automation and shows it.

### Manual and automatic trains together

Each train on the layout has a **driver**:

- **Manual**: speed and functions come from a throttle (yours or an agent's).
- **Automatic**: a **job** drives it ("go to block B12 via the north loop",
  "run schedule Shuttle").

Both kinds run at the same time, under the same interlocking:

- Blocks occupied by any train are obstacles for every job; turnouts under a
  train are locked.
- A job reserves its route ahead, sets the turnouts and waits until they're
  done before giving the train permission to move, then drives it, brakes in
  time and stops.
- Between feedback contacts the core estimates where each moving train is from
  its speed and speed profile; every contact it passes corrects the estimate.
  That's how it knows when to brake in a block with only one occupancy
  section.
- You can give a running train a job ("train A: take this route now"), take a
  train out of automation into manual, or stop one job, while the rest keep
  running. Fully automatic running is a dispatcher that keeps giving jobs to
  trains from their schedules: the same mechanism.
- Manual trains are protected too: if a manual train heads into a block that
  is reserved for another train, the core stops it.

### Time, testing and the simulator

The core never reads the clock itself; it gets time from a clock that is either
real or simulated. With the simulator (a pretend command station with trains
that move along the real track) tests run whole scenarios in milliseconds and
always the same way: "two trains, one single-track section: neither may
enter while the other is in it".

### Refactoring first

Done (branch `controller`):

- Turnouts and slips have decoder settings (`railcraft_core::switches`):
  positions come from the geometry (straight/diverging, left/right for
  Y and three-way turnouts, straight/diverging for slips), the settings say
  which address and output sets each. Designer: piece properties → Decoder.
  MCP: `set_switch_control`; `get_layout` shows positions and settings.
  Design format 5.
- Operating file `<layout>.railcraft-state` (format 1): turnout positions,
  written atomically.
- `railcraft-protocols`: `Command`/`StationEvent`, the priority
  `CommandQueue`, `StationLink` (station thread, reconnects), `Simulator`.
- `railcraft-control`: `Controller` (requests, refusals, switch tracking,
  locks, emergency stop, log, snapshot), `ControllerHandle` (controller
  thread, debounced saving).

The plan was:

1. **Turnout configuration in the layout**: address(es), protocol, which output
   is which route, inverted, switching time, per turnout piece; with the
   designer controls, document operations and MCP tools to set them. Layout
   format 5.
2. **Operating file**: turnout positions and train positions, versioned like
   the other files.
3. **`crates/protocols` rebuilt** around the queue and events (the placeholder
   trait sends blocking commands and can't receive anything).
4. **`crates/control`**: the core, its requests, snapshot and event log, and
   the simulator.

## Next: trains on the layout and destinations

Agreed after trying the first Operate mode:

- **Window**: operating controls on the left (power, STOP, running trains, a
  loco finder with one cab, turnouts, log). The right side is kept for
  routes and automatic operation.
- **Running list**: every train that moves (by hand, by a destination, or by
  automation) shows there with its speed and the block it is in; it leaves
  the list when it stops.
- **Placing**: a loco or a set from the collection (loco plus cars; the
  length comes from the cars) is placed on a block by clicking the block,
  facing a direction. Each item is on the layout once. Positions are kept in
  the operating file.
- **Simulator**: placed trains move along the real track at their speed
  (scale km/h from the speed step), follow the turnouts, and occupy blocks
  as they go, as if each block had one occupancy section. Driving off the
  end of the track or onto a turnout set the wrong way stops everything with
  an alarm.
- **Block tracking**: the controller follows each train from block to block;
  occupied and reserved blocks show on the plan with the train's name.
- **Manual protection**: a train driven by hand towards a block that is
  occupied or reserved stops before it, with a message ("waiting: Station
  track 1 is occupied by V 200"), and drives on by itself once it is free.
- **Destinations**: select a train, "Send to…", then click a block on the
  plan or pick one from a list (or a kind: "any free station track"). The
  controller finds the route over the block graph, reserves it ahead, sets
  the turnouts, drives, brakes and stops in the destination. If the route is
  blocked it says what it is waiting for and goes when it is free. MCP: the
  same as tools (`place_train`, `send_train`, …).

Then: block settings for real feedback (contacts per block, for the Gleisbox
with s88), and automatic operation (schedules) in the right-hand panel.

### Built

- `core::track`: which connectors touch, and the ways through each piece.
- `control::blocks`: the block graph worked out from the track: block ends
  (with where they are on the plan), lengths, and every link from block to
  block with the turnout positions it needs; route search (shortest, without
  reversing).
- `control::sim`: the simulator runs placed trains along the track by time
  and speed (a loco's scale top speed, 120 km/h when unknown), follows the
  turnouts as they really stand, reports occupancy per block, and switches
  the power off when a train runs off the track or through a turnout set
  the wrong way.
- The controller follows trains from block to block on occupancy. It keeps
  reservations, reserves the block ahead and locks the turnouts on the way
  (a lock is released once the train's tail has passed), and estimates
  where the front is. A train stops 60 mm before the end of its block when
  the way ahead isn't free, says why, and drives on by itself when it is.
  Occupancy where no train is expected is an emergency stop. Turning round
  swaps the train's front and tail. Trains are saved in the operating file
  (format 2; format 1 still loads).
- Destinations: the route is set ahead link by link. Driving by hand
  cancels a destination, and the train stops in its destination block.
- Window: occupied and reserved blocks and the train names (with an arrow
  for the way each faces) on the plan. Click a train's block to take it into
  the cab. In the cab: "Place loco…" or "Place <set>…", then click a block
  (it faces the end nearest the click), "Send to…" (list) or "Pick on plan",
  and "Take off". The running list shows each train's block, destination
  and what it waits for.
- MCP: `place_train`, `remove_train` and `send_train`; `get_operation` gives
  trains, blocks and sets.

Then, after feedback on the window:

- Operate mode has three panels around the plan:
  - Left: command station, power, STOP and the log.
  - Right: Trains. The selected train's controls are at the top: speed
    (for a waiting train, the speed it is asked to run at), direction,
    functions, Send to…, Move, and Take off. Below that is every train on
    the layout with its block, state and quick Stop/✕, then the collection
    to pick from.
  - Bottom: Turnouts, one card per area, side by side like a control desk.
- Taking a train off works in any state: a moving train is stopped first,
  its destination cancelled, and its blocks and turnouts freed.
- Placing uses a form. Choose the train (the loco alone or one of its
  sets), the block (from a list or on the plan), the end it faces ("east
  end → Loop"), and where in the block: beginning, middle or end. Where a
  train stands is saved (`gap_mm`), so it comes back at the same spot.
- Areas (design format 6): a station, shadow station or junction, with a
  short code. Turnouts and slips get a logical name and an area.
  - "Group from track" makes areas. Turnouts joined outside blocks form a
    throat, and throats sharing two or more blocks are one station, named
    after its tracks ("Shadow 1 track 1/2" → "Shadow 1", code "SHA1").
  - "Name automatically" numbers turnouts left to right ("SS1-1",
    "SS1-2"; "W1" outside an area).
  - Both are in the designer's Turnouts pane and in MCP (`group_switches`,
    `name_switches`, `create_area`, `update_area`, `delete_area`,
    `update_switch`).
  - The log and messages use the names, and `set_switch` accepts a name.

- Trains are drawn on the track itself: a bar as long as the train, from
  its estimated front back along the rails, through the turnouts as they
  are set, with a pointed front. The snapshot carries it as `body`, so
  agents can see where a train stands too.

- Block names are shown on the plan in Operate mode, beside their track,
  with the block's colour (and "for <train>" while reserved).
- Blocks belong to an area too (a station, the line). The designer's
  Areas pane lists each area's blocks and turnouts, and every row in the
  Blocks pane has an area picker. Agents use `update_block` with `area`.
- Saved trains are put back in the simulator only where the controller
  puts them. When the blocks have changed since, the two used to disagree
  about where a train stood.

Learned from trying it: two trains sent head-on over the one-block loop
wait for each other (safe, but stuck), and a person has to resolve it.
Automation will need to see deadlocks coming, for example by reserving
further ahead or keeping passing places free. Stopping is open loop (speed
× time), so with real hardware it needs measured speeds and braking
distances, or a stop contact per block.

## Plan

### Phases

1. **Simulator and manual driving**: the refactoring above, then connect,
   power, emergency stop, throttles for trains from the collection, functions
   by role, turnouts you can click (positions remembered); MCP tools. Then the
   first real driver for your command station.
2. **Control settings and feedback**: addresses for turnouts, contacts and
   blocks; occupancy shown on the plan; placing trains and tracking them.
3. **Routes and interlocking**, signals.
4. **Automation**: send a train, stopping at the right place, speed measuring,
   schedules.
5. **Operating**: making up trains, fetching cars, timetables.

Each phase ends usable, and is merged into `railcraft-master` when you're
happy.

## Questions (answered)

1. **Which command station and feedback do you have?** (Central Station 3, a
   Mobile Station 2 with a Gleisbox, a Z21…? s88 modules, LinkS88, other
   feedback?) This decides which real driver comes first.
2. **One app or two?** The controller could be an *Operate* mode inside the
   designer (like TrainController: same window, same live layout, the MCP
   server gets control tools), or a third app next to the designer and the
   train library. My recommendation: an Operate mode in the designer, because
   the controller needs the live layout and you'll often switch between
   setting an address and trying it.
3. **How are your blocks detected?** Isolated contact track sections (one per
   block, the usual Märklin way), or several contacts per block (brake, stop)
   like Koploper? I'd support both, starting with one per block plus
   calculated stopping.
4. **Signals**: do you have real signals that need driving, or are on-screen
   signals enough to start with?
5. **Start with the simulator?** I'd build phase 1 against the simulator and
   then test with your hardware, so nothing on the real layout moves until the
   logic is proven.

## The real layout: Märklin CAN (built, not yet tried on hardware)

The layout's Gleisbox has an **SRSEII** (Gerhard Bertelsmann's board with
an Onion Omega2+ inside the Gleisbox). It runs `can2lan`, which puts the
Gleisbox's CAN bus on the network with Märklin's CS2 protocol, and it has
a CAN–s88 converter, so the Rosoft S88sd16-n modules plug straight into
the Gleisbox. Its usual network name is `modellbahn`.

- `railcraft-protocols::marklin`: the driver (`MarklinCan`), over TCP
  (port 15731) or UDP (to 15731, from 15730). Track power and emergency
  stop, loco speed (0–1000), direction and functions for MM, DCC and mfx
  (UIDs 0x0000+, 0xC000+, 0x4000+SID), accessories (MM 0x3000+, DCC
  0x3800+; position 1 green/straight, 0 red/diverging), s88 events.
  Changes made on the Mobile Station come back as events; the station's
  echo of RailCraft's own commands does not.
- s88 contacts are numbered on over the modules, 16 each: contact 21 is
  module 2, contact 5.
- `probe` lists the devices on the bus (Gleisbox, Mobile Station 2…);
  `discover` sends a ping broadcast and tries `modellbahn`.
- `FakeGleisbox`: a pretend SRSEII on this computer for the tests.
- The layout keeps its command station (`station`: host, TCP or UDP) and
  each block its feedback contact (design format 9).
- The controller maps contacts to blocks. A block counts as free only
  after its contact has reported free for 0.8 s, because dirty wheels make
  contacts flicker. Occupancy where no train is expected stops everything.
- Operate mode: "Märklin CAN (network)" with Address, TCP/UDP, Find and
  Test connection; occupied contacts are listed with their block. Blocks
  pane: an s88 field per block ("2/5" or "21").
- MCP: `set_command_station`, `test_command_station`,
  `find_command_stations`, `start_operating` with `marklin_can`, and
  `update_block` with `feedback`.

To try on the real layout, step by step:

1. Computer on the layout network; Operate → Märklin CAN → Find, or type
   `modellbahn` and press Test connection: it should list the Gleisbox and
   the Mobile Station 2.
2. Connect, power on and off, then one loco slowly, then one turnout.
3. Put a loco on a contact track and note the contact the panel lists;
   set it on the block. Then trains on blocks.

Still open: reading the occupancy of all contacts at start (the driver
only hears changes), and whether the SRSEII's converter numbers contacts
the same way (check with step 3).

## References

- Märklin, *CS2 CAN protocol 2.0* (CAN over TCP/UDP, port 15731), published
  on Märklin's media server; community notes at
  [JMRI Märklin CS2/CS3](https://jmri.org/help/en/html/hardware/marklin/index.shtml).
- Gleisbox bridges: [can2lan (CS2 gateway emulation)](https://github.com/GBert/railroad/blob/2f1f03b553eb509b7b8ef59d6939af828929185e/can2udp/README.md),
  [controlling an MS2 from a PC](https://www.marklin-users.net/forum/posts/t37949-Controlling-a-MS2-from-a-PC).
- Roco/Fleischmann, [Z21 LAN protocol 1.13](https://www.z21.eu/media/Kwc_Basic_DownloadTag_Component/root-en-main_47-1652-959-downloadTag-download/default/d559b9cf/1558675126/z21-lan-protokoll-en.pdf).
- TrainController and Koploper concepts (blocks with brake/stop markers,
  schedules) from their manuals and user forums.
