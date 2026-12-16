# RailCraft Trains: the train library (design proposal)

Status: **agreed**; first version built (collection crate, MCP tools, Trains app). Decisions:

- Collection files end in `.sqlite`.
- A vehicle can be in several sets; on a layout it can be placed only once
  (the controller treats a second placement as a conflict).
- Purchase, value, condition and photos are in the first version.
- Buildings and accessories are in the collection too, so the total value
  of everything is known. Only rolling stock goes into sets and onto track.
- A vehicle can belong to several epochs.
- Agents use it fully over MCP, e.g. "I just bought Märklin 39xxx, look up
  its details and pictures and add it; the DCC address is 212": the agent
  looks up the facts and pictures itself, then adds the item with its
  decoder in one call and attaches photos by web address.
- Import and export come later.

The train library is a second application next to the layout designer. It
keeps an inventory of locomotives and cars, groups them into train sets, and
holds everything the designer (placing trains on the track) and the
controller (driving them) need to know about each vehicle.

## What other programs store

Checked: JMRI DecoderPro roster, Rocrail, iTrain, TrainController, Märklin
Central Station 3, Z21, and inventory apps (Tracker Ten, Yard Office,
Railroad record keepers, spreadsheets people share on forums).

| Kind of data | Inventory apps | Controllers (JMRI, Rocrail, iTrain, TC, CS3) |
|---|---|---|
| Name, road name/operator, road number, class | yes | yes (name, road name, number) |
| Manufacturer, article number, scale | yes | some |
| Era/epoch, livery, country | some | rarely |
| Purchase date, price, shop, value, condition, box | yes | no |
| Photos | yes | yes (one image) |
| Decoder: protocol, address, model | some (address) | yes |
| Function labels and what they do | no | yes (needed for throttles and automation) |
| CV backup | no | JMRI |
| Length, weight | some | yes (length is needed to fit trains in blocks) |
| Speed profile (measured speed per step) | no | JMRI, iTrain, TrainController |
| Preset speeds (Vmax / Vmid / Vmin, shunting) | no | Rocrail, TrainController |
| Acceleration / braking behaviour | no | yes |
| Running hours, maintenance | some | some |

The inventory apps describe the *object*; the controllers describe how to
*drive* it. RailCraft needs both, in one place.

## Digital facts that shape the data

- **DCC** (NMRA, RailCommunity RCN-211/212): short address 1–127, long
  address 1–10239; 14, 28 or 128 (really 126) speed steps; functions
  F0–F68; consist address (CV19); RailCom feedback; decoder configuration in
  CVs (with index CV31/32 for big decoders).
- **Märklin Motorola (MM1/MM2)**: address 1–80 (up to 255 on newer
  systems), 14 (27 with MM2 tricks) steps, F0–F4.
- **mfx / mfx+**: no address to set; each decoder has a 32-bit UID and
  registers itself with the Central Station, which assigns a session
  address. Up to 32 functions; 126 steps.
- **Selectrix (SX1/SX2)**: addresses 0–111 (SX1), 31 speed steps.
- A loco may speak several protocols (a Märklin mfx decoder also does MM and
  DCC). A car can carry its own function decoder (lighting, Telex coupler,
  sound), with its own address.
- Function *meaning* differs per decoder (F2 is the horn on one loco, the
  cab light on another). Throttles only need a label; automation needs to
  know what a function *does* (lights on when moving, Telex at the uncoupling
  spot, shunting mode in yards). So every function gets a **role** from a
  fixed list, next to its free label.
- Occupancy detection sees a car only if it draws current (lit, or
  resistor-coated wheelsets). The controller must know which cars are
  detectable to know whether a train's tail is seen.

## Files: one SQLite database per collection

- A collection is a single **SQLite** file. SQLite is the most widely
  readable database format: DB Browser for SQLite, Excel/LibreOffice (ODBC),
  Python, any programming language, all open it directly.
- Readable on purpose: plain tables, text ids, lowercase text for choices
  (`"locomotive"`, `"dcc"`), units in column names (`length_mm`,
  `weight_g`, `max_speed_kmh`), dates as ISO-8601 text. Each table and
  column is commented in its `CREATE` statement, which SQLite keeps in the
  file. A few views (`item_overview`, `set_overview`) give a
  spreadsheet-like listing.
- The file says what it is: `PRAGMA application_id` marks it as a RailCraft
  collection; `PRAGMA user_version` is the format version. Older versions
  are upgraded in place, never broken (the same rule as layout files).
  Version 2 added the `signal` and `decoder` kinds and accessory decoders
  (purpose `accessory`, Motorola addresses up to 320).
- **WAL mode**, so the train library, the designer and the controller can
  have the same collection open at once; changes from one show up in the
  others (they watch `PRAGMA data_version`).
- File extension: `.sqlite`.

### Ids and names

- Every vehicle, set, decoder, photo has a **UUID** (text) as its id. Ids
  never change, so a layout file or a controller timetable can refer to
  "vehicle 0193…" safely, and two collections can be merged without clashes.
- The **name** is unique within the collection (case-insensitive) but can be
  changed at any time.

## Tables

### collection (one row)
`id`, `name`, `description`, `default_scale`, `created_at`, `updated_at`.

### item (locomotives, powered units, cars, buildings, signals, accessories, decoders)
- **Identity**: `id`, `name` (unique), `kind` (`locomotive`,
  `powered_unit` for a motor car of a multiple unit/railcar, `car`,
  `building`, `signal`, `accessory`, `decoder` for a loose decoder such as a
  spare or a switch decoder, `other`),
  `type` (steam, diesel, electric, …; for cars passenger, freight, baggage,
  service, …), `status` (`owned`, `wishlist`, `sold`, `in_repair`, `lent`).
- **Prototype**: `operator` (railway company, e.g. DB, NS, SNCF),
  `country`, `class` (e.g. "BR 218", "1700"), `road_number`, `livery`,
  `prototype_max_speed_kmh`; epochs (NEM epochs like "IVa", or US eras) in
  an `item_epoch` table, as many as apply.
- **Model**: `manufacturer`, `article_number`, `scale` (Z, N, TT, H0, 0, 1,
  G…), `gauge` (standard, narrow: H0m, H0e, …), `current` (`ac_3rail`,
  `dc_2rail`), `production_year`, `serial`.
- **Physical** (the controller uses these): `length_mm` over buffers,
  `weight_g`, `axles`, `min_radius_mm`, `couplers` (short coupler head,
  Kadee, Telex, …), `detectable` (draws current for occupancy detection),
  `lights` (head/tail/interior), `has_sound`.
- **Collection**: `purchase_date`, `price`, `currency`, `shop`,
  `estimated_value`, `condition`, `original_box`, `storage` (shelf/box),
  `notes`.
- `created_at`, `updated_at`; tags in a small `item_tag` table.

### decoder (zero or more per item)
`id`, `item_id`, `purpose` (`drive`, `function`, `sound`, `accessory`),
`manufacturer`, `model`, `firmware`, `interface` (NEM 652, 21MTC, PluX22,
Next18, hard-wired), `protocols` (set of `dcc`, `mm1`, `mm2`, `mfx`,
`mfx_plus`, `sx1`, `sx2`, `analog_dc`, `analog_ac`), `dcc_address`,
`dcc_long_address`, `mm_address`, `mfx_uid`, `sx_address`, `speed_steps`,
`railcom`, `consist_address`, `notes`.

### function (per decoder)
`decoder_id`, `number` (F0…F68), `label` ("Horn high"), `role` (from a fixed
list: `headlights`, `tail_lights`, `cab_light`, `interior_light`,
`shunting_lights`, `horn`, `whistle`, `bell`, `engine_sound`, `mute`,
`announcement`, `momentum_off`, `shunting_mode`, `telex_front`,
`telex_rear`, `smoke`, `pantograph`, `other`), `behaviour` (`toggle`,
`momentary`, `timed` with `duration_ms`), `icon`.

### cv (per decoder, optional backup)
`decoder_id`, `cv`, `index_high`, `index_low` (CV31/32), `value`, `note`.

### driving (per locomotive / powered unit; the controller's settings)
`item_id`, `max_speed_kmh` (scale speed the controller won't exceed),
preset speeds `cruise_kmh`, `slow_kmh`, `shunt_kmh`, `creep_kmh` (approach
to a stop marker), `acceleration_s` and `braking_s` (as tuned in the
decoder), `brake_distance_mm` at cruise speed, `can_push` (may run
pushing cars), `max_train_weight_g` or `max_cars`, `forward_is_cab` (which
end leads when driving "forward").

### speed_step (measured speed profile, per direction)
`item_id`, `direction` (`forward`/`backward`), `step`, `speed_mm_s`,
`measured_at`. Filled in later by the controller's calibration run, or by
hand.

### train_set and set_member
- `train_set`: `id`, `name` (unique), `kind` (`boxed_set` bought as one
  article, or `formation` you put together), `manufacturer`,
  `article_number`, purchase fields, `notes`.
- `set_member`: `set_id`, `position` (1, 2, …), `item_id`, `reversed`
  (the vehicle runs the other way round in this set). A vehicle may be in
  several sets.
- Derived, not stored: total length, total weight, number of locomotives
  (double heading needs a consist), lowest maximum speed of all members,
  and whether the tail is detectable.

### photo, maintenance, running
- `photo`: `id`, `item_id` or `set_id`, `data` (the image, inside the
  file so a collection is one file), `mime`, `caption`, `position`.
- `maintenance`: `item_id`, `date`, `kind` (service, wheel cleaning,
  decoder fitted, repair), `note`.
- `running`: `item_id`, total `minutes` and `distance_mm`, kept up to
  date by the controller.

## Applications and crates

Following the project rules (everything is a plain operation in a UI-free
crate; GUI and MCP are thin front ends):

- `crates/roster`: the collection model and every operation (create/open
  collection, add/update/delete/duplicate vehicle, decoders, functions,
  sets and their order, photos, search and filter, import/export). Uses
  `rusqlite` with SQLite bundled, so nothing has to be installed.
- `crates/trains-app`: the **RailCraft Trains** application (egui, same
  look as the designer): collection list, a table of vehicles with filters
  (kind, operator, epoch, scale, address), a detail editor with tabs
  (General, Prototype & model, Digital, Functions, Driving, Collection,
  Photos), and a sets editor where you drag vehicles into order.
- MCP: the same tools for agents (`list_items`, `get_item`, `add_item`,
  `update_item`, `update_decoder`, `add_set`, `add_photo`, …), with
  protocol tests, served by the Trains app on port 7421.
- Later, in the designer: open a collection, place a vehicle or a set on a
  track piece (by id), see the train's real length on the plan. The
  layout file stores the collection id and vehicle/set ids, never copies.
- Later, in the controller: read decoders, functions, roles and driving
  settings; write running time and measured speed profiles back.

## Not included

- No manufacturer catalogs are shipped (we only use published dimensions,
  and never copy other programs' libraries). You enter your own vehicles;
  "duplicate" makes a similar one quick.
- Importers (JMRI roster XML, Märklin CS2/CS3 loco lists, CSV) and a CSV
  export are useful but come after the first version.
