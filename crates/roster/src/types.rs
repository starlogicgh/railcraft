//! The data of a collection, as the operations take and return it.

use rusqlite::Row;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, Value, ValueRef};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A fixed choice stored as a lowercase word.
macro_rules! choice {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $v:ident = $s:literal / $label:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
        pub enum $name {
            $($(#[$vm])* #[serde(rename = $s)] $v),+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$v),+];

            /// As stored and in JSON.
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$v => $s),+ }
            }

            /// For people.
            pub fn label(self) -> &'static str {
                match self { $(Self::$v => $label),+ }
            }

            pub fn parse(s: &str) -> Option<Self> {
                match s { $($s => Some(Self::$v),)+ _ => None }
            }
        }

        impl ToSql for $name {
            fn to_sql(&self, a: Assign<'_>) -> rusqlite::Result<()> {
                self.as_str().to_sql(a)
            }
        }

        impl Column for $name {
            fn value(&self) -> Value {
                Value::Text(self.as_str().into())
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                let s = value.as_str()?;
                Self::parse(s).ok_or_else(|| FromSqlError::Other(format!("unknown {}: {s}", stringify!($name)).into()))
            }
        }
    };
}

choice! {
    /// What an item is.
    ItemKind {
        Locomotive = "locomotive" / "Locomotive",
        /// A powered car of a multiple unit or a railcar.
        PoweredUnit = "powered_unit" / "Powered unit",
        Car = "car" / "Car",
        Building = "building" / "Building",
        Signal = "signal" / "Signal",
        Accessory = "accessory" / "Accessory",
        /// A decoder on its own: a spare, or a switch or signal decoder.
        Decoder = "decoder" / "Decoder",
        Other = "other" / "Other",
    }
}

impl ItemKind {
    /// Runs on track: can go into sets and onto the layout.
    pub fn is_rolling_stock(self) -> bool {
        matches!(self, Self::Locomotive | Self::PoweredUnit | Self::Car)
    }

    /// Usually digital: shows its decoders and addresses.
    pub fn is_digital(self) -> bool {
        self.is_rolling_stock() || matches!(self, Self::Signal | Self::Decoder)
    }

    /// Has its own drive: gets driving settings.
    pub fn is_powered(self) -> bool {
        matches!(self, Self::Locomotive | Self::PoweredUnit)
    }
}

choice! {
    Status {
        Owned = "owned" / "Owned",
        Ordered = "ordered" / "Ordered",
        Wishlist = "wishlist" / "Wish list",
        Sold = "sold" / "Sold",
        InRepair = "in_repair" / "In repair",
        Lent = "lent" / "Lent out",
    }
}

impl Status {
    /// Part of what you own (counts towards the value).
    pub fn is_owned(self) -> bool {
        matches!(self, Self::Owned | Self::InRepair | Self::Lent)
    }
}

choice! {
    /// The track power the model runs on.
    Current {
        Ac3Rail = "ac_3rail" / "AC, 3-rail (Märklin)",
        Dc2Rail = "dc_2rail" / "DC, 2-rail",
    }
}

choice! {
    DecoderPurpose {
        Drive = "drive" / "Drive",
        Function = "function" / "Function",
        Sound = "sound" / "Sound",
        /// Switches turnouts, signals or lights (accessory addresses).
        Accessory = "accessory" / "Accessory",
    }
}

choice! {
    /// Digital (and analog) protocols a decoder understands.
    Protocol {
        Dcc = "dcc" / "DCC",
        Mm1 = "mm1" / "Motorola (MM1)",
        Mm2 = "mm2" / "Motorola (MM2)",
        Mfx = "mfx" / "mfx",
        MfxPlus = "mfx_plus" / "mfx+",
        Sx1 = "sx1" / "Selectrix",
        Sx2 = "sx2" / "Selectrix 2",
        AnalogDc = "analog_dc" / "Analog DC",
        AnalogAc = "analog_ac" / "Analog AC",
    }
}

choice! {
    /// What a decoder function does, so automation can use it whatever its number.
    FunctionRole {
        Headlights = "headlights" / "Headlights",
        TailLights = "tail_lights" / "Tail lights",
        CabLight = "cab_light" / "Cab light",
        InteriorLight = "interior_light" / "Interior light",
        ShuntingLights = "shunting_lights" / "Shunting lights",
        HighBeam = "high_beam" / "High beam",
        Horn = "horn" / "Horn",
        Whistle = "whistle" / "Whistle",
        Bell = "bell" / "Bell",
        EngineSound = "engine_sound" / "Engine sound",
        BrakeSound = "brake_sound" / "Brake sound",
        Announcement = "announcement" / "Announcement",
        Mute = "mute" / "Mute",
        MomentumOff = "momentum_off" / "Momentum off",
        ShuntingMode = "shunting_mode" / "Shunting mode",
        TelexFront = "telex_front" / "Telex coupler, front",
        TelexRear = "telex_rear" / "Telex coupler, rear",
        Smoke = "smoke" / "Smoke",
        Pantograph = "pantograph" / "Pantograph",
        Other = "other" / "Other",
    }
}

choice! {
    FunctionBehaviour {
        Toggle = "toggle" / "On/off",
        Momentary = "momentary" / "While pressed",
        Timed = "timed" / "Timed",
    }
}

choice! {
    SetKind {
        /// Bought as one article.
        BoxedSet = "boxed_set" / "Boxed set",
        /// Put together by you.
        Formation = "formation" / "Formation",
    }
}

choice! {
    Direction {
        Forward = "forward" / "Forward",
        Backward = "backward" / "Backward",
    }
}

/// NEM epochs, offered as suggestions (any text is accepted).
pub const NEM_EPOCHS: &[&str] = &[
    "I", "Ia", "Ib", "Ic", "II", "IIa", "IIb", "IIc", "III", "IIIa", "IIIb", "IV", "IVa", "IVb", "IVc", "V",
    "Va", "Vb", "Vc", "Vd", "VI", "VIa", "VIb",
];

/// A value that goes into one column.
pub(crate) trait Column {
    fn value(&self) -> Value;
}

impl Column for String {
    fn value(&self) -> Value {
        Value::Text(self.clone())
    }
}

impl Column for f64 {
    fn value(&self) -> Value {
        Value::Real(*self)
    }
}

impl Column for i64 {
    fn value(&self) -> Value {
        Value::Integer(*self)
    }
}

impl Column for bool {
    fn value(&self) -> Value {
        Value::Integer(i64::from(*self))
    }
}

/// A group of optional columns. In a view, `None` is "not known"; in a
/// change, `None` is "keep" (see the `clear` lists to empty a field).
macro_rules! columns {
    ($(#[$m:meta])* $name:ident { $($(#[$fm:meta])* $f:ident : $t:ty),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
        pub struct $name {
            $($(#[$fm])* #[serde(default, skip_serializing_if = "Option::is_none")] pub $f: Option<$t>,)*
        }

        impl $name {
            pub const COLUMNS: &'static [&'static str] = &[$(stringify!($f)),*];

            pub(crate) fn values(&self) -> Vec<Value> {
                vec![$(self.$f.as_ref().map_or(Value::Null, |v| v.value())),*]
            }

            pub(crate) fn from_row(row: &Row<'_>, start: usize) -> rusqlite::Result<Self> {
                let mut index = start..;
                Ok(Self {
                    $($f: row.get(index.next().expect("endless"))?,)*
                })
            }

            /// Take every field `other` sets.
            pub fn merge(&mut self, other: &Self) {
                $(if other.$f.is_some() {
                    self.$f = other.$f.clone();
                })*
            }

            /// The names of the fields that are not set.
            pub fn unset(&self) -> Vec<String> {
                let mut out = Vec::new();
                $(if self.$f.is_none() {
                    out.push(stringify!($f).to_owned());
                })*
                out
            }

            /// Empty the named field; false if there is no such field.
            pub fn clear(&mut self, field: &str) -> bool {
                match field {
                    $(stringify!($f) => {
                        self.$f = None;
                        true
                    })*
                    _ => false,
                }
            }
        }
    };
}

columns! {
    /// The descriptive fields of an item.
    ItemFields {
        /// steam, diesel, electric; passenger, freight; station, signal, ...
        category: String,
        status: Status,
        /// Railway company, e.g. DB, NS, SNCF.
        operator: String,
        country: String,
        /// e.g. "BR 218", "1700".
        class: String,
        /// e.g. "218 434-1".
        road_number: String,
        livery: String,
        prototype_max_speed_kmh: f64,
        manufacturer: String,
        article_number: String,
        /// Z, N, TT, H0, 0, 1, G.
        scale: String,
        /// standard, or narrow: H0m, H0e, ...
        gauge: String,
        current: Current,
        production_year: i64,
        serial: String,
        /// Over buffers, mm.
        length_mm: f64,
        weight_g: f64,
        axles: i64,
        min_radius_mm: f64,
        /// e.g. NEM 362 close coupler, Kadee, Telex.
        couplers: String,
        /// e.g. head and tail lights, interior lighting.
        lights: String,
        /// Draws current, so occupancy detection sees it.
        detectable: bool,
        has_sound: bool,
        /// YYYY-MM-DD, YYYY-MM or YYYY.
        purchase_date: String,
        price: f64,
        /// ISO 4217, e.g. EUR.
        currency: String,
        shop: String,
        estimated_value: f64,
        condition: String,
        original_box: bool,
        /// Where it is kept.
        storage: String,
        notes: String,
    }
}

columns! {
    /// A decoder's settings (its protocols and functions are separate).
    DecoderFields {
        purpose: DecoderPurpose,
        manufacturer: String,
        model: String,
        firmware: String,
        /// NEM 652, 21MTC, PluX22, Next18, hard-wired.
        interface: String,
        /// DCC address, 1–10239.
        dcc_address: i64,
        /// The long (extended) DCC address is used; default: when the address is over 127.
        dcc_long_address: bool,
        /// Märklin Motorola address, 1–255.
        mm_address: i64,
        /// mfx decoder UID, 8 hex digits.
        mfx_uid: String,
        /// Selectrix address, 0–111.
        sx_address: i64,
        /// 14, 27, 28, 31, 126 or 128.
        speed_steps: i64,
        railcom: bool,
        /// DCC consist address (CV19), 1–127.
        consist_address: i64,
        notes: String,
    }
}

columns! {
    /// How the controller drives a locomotive or powered unit. Speeds are scale km/h.
    DrivingFields {
        /// Never faster.
        max_speed_kmh: f64,
        cruise_kmh: f64,
        slow_kmh: f64,
        shunt_kmh: f64,
        /// Approaching a stop.
        creep_kmh: f64,
        /// 0 to top speed, as set in the decoder, seconds.
        acceleration_s: f64,
        /// Top speed to 0, as set in the decoder, seconds.
        braking_s: f64,
        /// From cruise speed, mm.
        brake_distance_mm: f64,
        /// May push cars (push-pull, shunting).
        can_push: bool,
        max_cars: i64,
        max_train_weight_g: f64,
        /// Driving forward, cab 1 leads.
        forward_is_cab: bool,
    }
}

columns! {
    /// The descriptive fields of a train set.
    SetFields {
        kind: SetKind,
        manufacturer: String,
        article_number: String,
        purchase_date: String,
        price: f64,
        currency: String,
        shop: String,
        estimated_value: f64,
        condition: String,
        original_box: bool,
        storage: String,
        notes: String,
    }
}

/// One decoder function.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Function {
    /// F-number, 0–68.
    pub number: i64,
    /// For people, e.g. "Horn high".
    #[serde(default)]
    pub label: String,
    /// What it does, for automation.
    #[serde(default = "other_role")]
    pub role: FunctionRole,
    #[serde(default = "toggle")]
    pub behaviour: FunctionBehaviour,
    /// For timed functions, milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

fn other_role() -> FunctionRole {
    FunctionRole::Other
}

fn toggle() -> FunctionBehaviour {
    FunctionBehaviour::Toggle
}

/// One stored CV value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CvValue {
    /// 1–1024.
    pub cv: i64,
    /// CV31 for indexed CVs, else 0.
    #[serde(default)]
    pub index_high: i64,
    /// CV32 for indexed CVs, else 0.
    #[serde(default)]
    pub index_low: i64,
    /// 0–255.
    pub value: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DecoderView {
    pub id: String,
    #[serde(flatten)]
    pub fields: DecoderFields,
    pub protocols: Vec<Protocol>,
    pub functions: Vec<Function>,
    pub cvs: Vec<CvValue>,
}

/// A new decoder, or changes to one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DecoderInput {
    #[serde(flatten)]
    pub fields: DecoderFields,
    /// Replaces the protocols when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocols: Option<Vec<Protocol>>,
    /// Replaces all functions when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub functions: Option<Vec<Function>>,
    /// Replaces the CV backup when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cvs: Option<Vec<CvValue>>,
    /// Fields to empty, by name (e.g. ["mm_address"]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clear: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeedStep {
    pub direction: Direction,
    pub step: i64,
    /// On the model, mm/s.
    pub speed_mm_s: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_at: Option<String>,
}

/// A picture, without its data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PhotoInfo {
    pub id: String,
    /// 0 is the main picture.
    pub position: i64,
    pub mime: String,
    pub bytes: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    /// Where it came from, e.g. a web address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MaintenanceEntry {
    pub id: String,
    /// YYYY-MM-DD.
    pub date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SetRef {
    pub id: String,
    pub name: String,
}

/// Everything about one item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemView {
    pub id: String,
    pub name: String,
    pub kind: ItemKind,
    #[serde(flatten)]
    pub fields: ItemFields,
    pub epochs: Vec<String>,
    pub tags: Vec<String>,
    pub decoders: Vec<DecoderView>,
    /// Locomotives and powered units only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driving: Option<DrivingFields>,
    pub speed_profile: Vec<SpeedStep>,
    pub photos: Vec<PhotoInfo>,
    pub maintenance: Vec<MaintenanceEntry>,
    /// Sets this item is in.
    pub sets: Vec<SetRef>,
    pub running_minutes: f64,
    pub running_distance_mm: f64,
    pub created_at: String,
    pub updated_at: String,
}

/// A new item, or changes to one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ItemKind>,
    #[serde(flatten)]
    pub fields: ItemFields,
    /// Replaces the epochs when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epochs: Option<Vec<String>>,
    /// Replaces the tags when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// Fields to empty, by name (e.g. ["shop", "price"]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clear: Vec<String>,
}

/// One line of a list of items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemSummary {
    pub id: String,
    pub name: String,
    pub kind: ItemKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub road_number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub article_number: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<String>,
    pub epochs: Vec<String>,
    /// e.g. "DCC 212", "mfx 7f3a21c4".
    pub addresses: Vec<String>,
    /// Estimated value, else purchase price.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_mm: Option<f64>,
    /// The main picture, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo: Option<String>,
}

/// Which items to list. Everything given must match.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemFilter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ItemKind>,
    /// Only rolling stock (locomotives, powered units, cars).
    #[serde(default)]
    pub rolling_stock: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    /// Words to find in the name, operator, class, road number,
    /// manufacturer, article number, category, notes or tags.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<String>,
    /// A DCC, Motorola or Selectrix address any of its decoders has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<i64>,
}

/// A vehicle's place in a set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MemberInput {
    pub item: String,
    /// Runs the other way round in this set.
    #[serde(default)]
    pub reversed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MemberView {
    /// 1 is the front.
    pub position: i64,
    pub item: String,
    pub name: String,
    pub kind: ItemKind,
    pub reversed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_mm: Option<f64>,
}

/// Everything about one set, with totals worked out from its vehicles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SetView {
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    pub fields: SetFields,
    pub members: Vec<MemberView>,
    /// Sum of the known lengths over buffers, mm.
    pub length_mm: f64,
    /// Vehicles whose length is not known.
    pub unknown_lengths: usize,
    pub weight_g: f64,
    /// Locomotives and powered units: more than one needs a consist.
    pub powered: usize,
    /// The lowest top speed of its vehicles, scale km/h.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_speed_kmh: Option<f64>,
    /// Vehicles occupancy detection does not see (not marked detectable).
    pub undetectable: Vec<String>,
    pub photos: Vec<PhotoInfo>,
    pub created_at: String,
    pub updated_at: String,
}

/// A new set, or changes to one.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SetInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(flatten)]
    pub fields: SetFields,
    /// Replaces the vehicles, front to back, when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub members: Option<Vec<MemberInput>>,
    /// Fields to empty, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clear: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SetSummary {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<SetKind>,
    pub vehicles: usize,
    pub length_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KindCount {
    pub kind: ItemKind,
    pub count: usize,
}

/// What everything you own is worth, per currency.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ValueTotal {
    /// Empty when items have no currency.
    pub currency: String,
    /// Sum of purchase prices.
    pub paid: f64,
    /// Sum of estimated values, using the price where no estimate is known.
    pub estimated: f64,
    /// Items and sets counted.
    pub counted: usize,
}

/// The collection at a glance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CollectionInfo {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_scale: Option<String>,
    pub path: String,
    pub items: usize,
    pub by_kind: Vec<KindCount>,
    pub sets: usize,
    /// Owned items (owned, in repair, lent) and boxed sets.
    pub value: Vec<ValueTotal>,
}
