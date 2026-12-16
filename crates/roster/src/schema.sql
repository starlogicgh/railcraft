-- RailCraft train collection, format 1.
-- One collection per file. Ids are UUIDs (text) and never change; names
-- can. Choices are lowercase words; units are in the column names; dates
-- are ISO-8601 text. Anyone can read this file with any SQLite tool.

CREATE TABLE collection ( -- The collection itself: one row.
    id TEXT PRIMARY KEY, -- UUID
    name TEXT NOT NULL,
    description TEXT,
    default_scale TEXT, -- e.g. H0, N, Z
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE TABLE item ( -- Everything in the collection: rolling stock, buildings, signals, accessories, decoders.
    id TEXT PRIMARY KEY, -- UUID
    name TEXT NOT NULL UNIQUE COLLATE NOCASE, -- unique in the collection, can change
    kind TEXT NOT NULL CHECK (kind IN ('locomotive', 'powered_unit', 'car', 'building', 'signal', 'accessory', 'decoder', 'other')),
    category TEXT, -- steam, diesel, electric; passenger, freight; station, signal, ...
    status TEXT CHECK (status IN ('owned', 'ordered', 'wishlist', 'sold', 'in_repair', 'lent')),
    -- The prototype.
    operator TEXT, -- railway company, e.g. DB, NS, SNCF
    country TEXT,
    class TEXT, -- e.g. BR 218, 1700
    road_number TEXT, -- e.g. 218 434-1
    livery TEXT,
    prototype_max_speed_kmh REAL,
    -- The model.
    manufacturer TEXT,
    article_number TEXT,
    scale TEXT, -- Z, N, TT, H0, 0, 1, G
    gauge TEXT, -- standard, or narrow: H0m, H0e, ...
    current TEXT CHECK (current IN ('ac_3rail', 'dc_2rail')),
    production_year INTEGER,
    serial TEXT,
    -- Physical, used by the designer and the controller.
    length_mm REAL, -- over buffers
    weight_g REAL,
    axles INTEGER,
    min_radius_mm REAL,
    couplers TEXT, -- e.g. NEM 362 close coupler, Kadee, Telex
    lights TEXT, -- e.g. head and tail lights, interior lighting
    detectable INTEGER, -- 1: draws current, so occupancy detection sees it
    has_sound INTEGER,
    -- Collecting.
    purchase_date TEXT, -- YYYY-MM-DD (or YYYY-MM, YYYY)
    price REAL,
    currency TEXT, -- ISO 4217, e.g. EUR
    shop TEXT,
    estimated_value REAL,
    condition TEXT,
    original_box INTEGER,
    storage TEXT, -- where it is kept
    notes TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE TABLE item_epoch ( -- Epochs an item belongs to (NEM: I, II, IIIa, IVb, ...; or US eras).
    item_id TEXT NOT NULL REFERENCES item(id) ON DELETE CASCADE,
    epoch TEXT NOT NULL,
    PRIMARY KEY (item_id, epoch)
);

CREATE TABLE item_tag ( -- Free tags.
    item_id TEXT NOT NULL REFERENCES item(id) ON DELETE CASCADE,
    tag TEXT NOT NULL,
    PRIMARY KEY (item_id, tag)
);

CREATE TABLE decoder ( -- Digital decoders in an item: a loco's drive decoder, a car's function decoder, a signal's accessory decoder, ...
    id TEXT PRIMARY KEY, -- UUID
    item_id TEXT NOT NULL REFERENCES item(id) ON DELETE CASCADE,
    position INTEGER NOT NULL DEFAULT 0,
    purpose TEXT CHECK (purpose IN ('drive', 'function', 'sound', 'accessory')),
    manufacturer TEXT,
    model TEXT,
    firmware TEXT,
    interface TEXT, -- NEM 652, 21MTC, PluX22, Next18, hard-wired
    protocols TEXT, -- comma-separated: dcc, mm1, mm2, mfx, mfx_plus, sx1, sx2, analog_dc, analog_ac
    dcc_address INTEGER CHECK (dcc_address BETWEEN 1 AND 10239),
    dcc_long_address INTEGER, -- 1: the long (extended) address is used
    mm_address INTEGER CHECK (mm_address BETWEEN 1 AND 320), -- Märklin Motorola: 1-255, accessories 1-320
    mfx_uid TEXT, -- mfx decoder UID, 8 hex digits
    sx_address INTEGER CHECK (sx_address BETWEEN 0 AND 111), -- Selectrix
    speed_steps INTEGER,
    railcom INTEGER,
    consist_address INTEGER CHECK (consist_address BETWEEN 1 AND 127), -- DCC CV19
    notes TEXT
);

CREATE TABLE function ( -- Decoder functions: F0, F1, ... with what they do.
    decoder_id TEXT NOT NULL REFERENCES decoder(id) ON DELETE CASCADE,
    number INTEGER NOT NULL CHECK (number BETWEEN 0 AND 68),
    label TEXT,
    role TEXT NOT NULL DEFAULT 'other', -- headlights, horn, telex_front, shunting_mode, ... (see the app)
    behaviour TEXT NOT NULL DEFAULT 'toggle' CHECK (behaviour IN ('toggle', 'momentary', 'timed')),
    duration_ms INTEGER, -- for timed functions
    icon TEXT,
    PRIMARY KEY (decoder_id, number)
);

CREATE TABLE cv ( -- Decoder configuration backup.
    decoder_id TEXT NOT NULL REFERENCES decoder(id) ON DELETE CASCADE,
    cv INTEGER NOT NULL CHECK (cv BETWEEN 1 AND 1024),
    index_high INTEGER NOT NULL DEFAULT 0, -- CV31, for indexed CVs
    index_low INTEGER NOT NULL DEFAULT 0, -- CV32
    value INTEGER NOT NULL CHECK (value BETWEEN 0 AND 255),
    note TEXT,
    PRIMARY KEY (decoder_id, cv, index_high, index_low)
);

CREATE TABLE driving ( -- How the controller drives a locomotive or powered unit. Speeds are scale km/h.
    item_id TEXT PRIMARY KEY REFERENCES item(id) ON DELETE CASCADE,
    max_speed_kmh REAL, -- never faster
    cruise_kmh REAL,
    slow_kmh REAL,
    shunt_kmh REAL,
    creep_kmh REAL, -- approaching a stop
    acceleration_s REAL, -- 0 to top speed, as set in the decoder
    braking_s REAL, -- top speed to 0, as set in the decoder
    brake_distance_mm REAL, -- from cruise speed
    can_push INTEGER, -- may push cars (push-pull, shunting)
    max_cars INTEGER,
    max_train_weight_g REAL,
    forward_is_cab INTEGER -- 1: driving forward, cab 1 leads
);

CREATE TABLE speed_step ( -- Measured speed per decoder step and direction.
    item_id TEXT NOT NULL REFERENCES item(id) ON DELETE CASCADE,
    direction TEXT NOT NULL CHECK (direction IN ('forward', 'backward')),
    step INTEGER NOT NULL,
    speed_mm_s REAL NOT NULL, -- on the model, millimetres per second
    measured_at TEXT,
    PRIMARY KEY (item_id, direction, step)
);

CREATE TABLE train_set ( -- A boxed set bought as one article, or a formation put together.
    id TEXT PRIMARY KEY, -- UUID
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    kind TEXT CHECK (kind IN ('boxed_set', 'formation')),
    manufacturer TEXT,
    article_number TEXT,
    purchase_date TEXT,
    price REAL,
    currency TEXT,
    shop TEXT,
    estimated_value REAL,
    condition TEXT,
    original_box INTEGER,
    storage TEXT,
    notes TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE TABLE set_member ( -- The vehicles of a set, front to back. A vehicle can be in several sets.
    set_id TEXT NOT NULL REFERENCES train_set(id) ON DELETE CASCADE,
    position INTEGER NOT NULL, -- 1 is the front
    item_id TEXT NOT NULL REFERENCES item(id) ON DELETE CASCADE,
    reversed INTEGER NOT NULL DEFAULT 0, -- 1: runs the other way round in this set
    PRIMARY KEY (set_id, position)
);

CREATE TABLE photo ( -- Pictures of an item or a set, kept inside the file.
    id TEXT PRIMARY KEY, -- UUID
    item_id TEXT REFERENCES item(id) ON DELETE CASCADE,
    set_id TEXT REFERENCES train_set(id) ON DELETE CASCADE,
    position INTEGER NOT NULL DEFAULT 0, -- 0 is the main picture
    mime TEXT NOT NULL, -- image/jpeg, image/png, image/webp, image/gif
    caption TEXT,
    source TEXT, -- where it came from, e.g. a web address
    data BLOB NOT NULL,
    added_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    CHECK ((item_id IS NULL) <> (set_id IS NULL))
);

CREATE TABLE maintenance ( -- Service history.
    id TEXT PRIMARY KEY, -- UUID
    item_id TEXT NOT NULL REFERENCES item(id) ON DELETE CASCADE,
    date TEXT NOT NULL,
    kind TEXT, -- service, wheel cleaning, decoder fitted, repair, ...
    note TEXT
);

CREATE TABLE running ( -- Running time, kept by the controller.
    item_id TEXT PRIMARY KEY REFERENCES item(id) ON DELETE CASCADE,
    minutes REAL NOT NULL DEFAULT 0,
    distance_mm REAL NOT NULL DEFAULT 0
);

CREATE INDEX decoder_item ON decoder(item_id);
CREATE INDEX set_member_item ON set_member(item_id);
CREATE INDEX photo_item ON photo(item_id);
CREATE INDEX photo_set ON photo(set_id);

CREATE VIEW item_overview AS -- One line per item, for reading the file in a spreadsheet.
SELECT
    i.name, i.kind, i.category, i.status, i.operator, i.class, i.road_number,
    i.manufacturer, i.article_number, i.scale,
    (SELECT group_concat(epoch, ', ') FROM item_epoch e WHERE e.item_id = i.id) AS epochs,
    (SELECT group_concat(dcc_address, ', ') FROM decoder d WHERE d.item_id = i.id) AS dcc_addresses,
    i.length_mm, i.price, i.estimated_value, i.currency, i.purchase_date, i.id
FROM item i
ORDER BY i.name;

CREATE VIEW set_overview AS -- One line per set.
SELECT
    s.name, s.kind,
    (SELECT count(*) FROM set_member m WHERE m.set_id = s.id) AS vehicles,
    (SELECT sum(i.length_mm) FROM set_member m JOIN item i ON i.id = m.item_id WHERE m.set_id = s.id) AS length_mm,
    s.price, s.estimated_value, s.currency, s.id
FROM train_set s
ORDER BY s.name;
