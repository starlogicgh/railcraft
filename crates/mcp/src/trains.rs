//! The train library's MCP server: agents keep the collection, the same
//! way a person does in the RailCraft Trains app. Every tool is a thin
//! wrapper over an operation on [`railcraft_roster::Collection`].

use crate::OnChange;
use railcraft_roster::{
    CollectionInfo, DecoderInput, DecoderView, Direction, DrivingFields, FunctionBehaviour, FunctionRole,
    ItemFilter, ItemInput, ItemKind, ItemSummary, ItemView, Library, MaintenanceEntry, NEM_EPOCHS, PhotoInfo,
    PhotoOwner, Protocol, RosterError, SetInput, SetKind, SetSummary, SetView, SharedLibrary, Status,
};
use rmcp::{
    Json, ServerHandler,
    handler::server::wrapper::Parameters,
    model::{Implementation, ServerCapabilities, ServerConfig},
    schemars::{self, JsonSchema},
    tool, tool_handler, tool_router,
};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Default port for the server inside the Trains app.
pub const TRAINS_PORT: u16 = 7421;

const INSTRUCTIONS: &str = "\
RailCraft Trains keeps a model railway collection: locomotives, powered units (motor cars of \
multiple units and railcars), cars, buildings, signals, accessories and loose decoders (items), \
and train sets made of rolling stock. Signals and switch decoders get a decoder with purpose \
accessory (Motorola accessory addresses go to 320). One collection is one SQLite file (.sqlite); get_collection says which is open, \
create_collection or open_collection to start. \
Items and sets have a UUID id that never changes and a unique name that can; tools take either. \
To add something someone bought: look up the facts yourself first (the manufacturer's product \
page and catalogue are best), then add_item with everything you found in one call: kind, \
manufacturer, article_number, operator (railway company), class, road_number, epochs (NEM: \
I–VI with a/b/c/d), scale, current (ac_3rail for Märklin H0, dc_2rail), length_mm over buffers, \
prototype_max_speed_kmh, and a decoder with its address and functions (F-number, label, and a role \
such as headlights, horn, telex_front, shunting_mode so automation knows what it does). Only fill \
in what you found or were told; leave the rest out rather than guessing. Prices only when the \
user gives them. Then add_photo with the web address of each picture (it is downloaded into the \
file and its source kept). list_choices gives the allowed words. Sets list their vehicles front \
to back; a vehicle can be in several sets. get_collection also totals what everything owned is \
worth.";

#[derive(Clone)]
pub struct TrainsServer {
    lib: SharedLibrary,
    on_change: Option<OnChange>,
}

type ToolResult<T> = Result<Json<T>, String>;

// --- Parameters and results -----------------------------------------------------------

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateCollectionParams {
    /// Where to make the file; ".sqlite" is added if missing. It must not exist yet.
    pub path: String,
    /// e.g. "My H0 collection".
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PathParams {
    pub path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateCollectionParams {
    pub name: Option<String>,
    pub description: Option<String>,
    /// e.g. H0, N.
    pub default_scale: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ItemList {
    pub items: Vec<ItemSummary>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SetList {
    pub sets: Vec<SetSummary>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ItemRef {
    /// Item id or exact name.
    pub item: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetRefParams {
    /// Set id or exact name.
    pub set: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddItemParams {
    #[serde(flatten)]
    pub item: ItemInput,
    /// Its decoder, if it has one (address, protocols, functions).
    pub decoder: Option<DecoderInput>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateItemParams {
    /// Item id or exact name.
    pub item: String,
    /// Only the fields given change; list fields to empty in "clear".
    pub changes: ItemInput,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ItemsParams {
    /// Item ids or exact names.
    pub items: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DuplicateParams {
    /// Item id or exact name.
    pub item: String,
    /// Name of the copy (default: "<name> (2)").
    pub name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddDecoderParams {
    /// Item id or exact name.
    pub item: String,
    pub decoder: DecoderInput,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateDecoderParams {
    /// Decoder id (from get_item).
    pub decoder: String,
    /// Only what is given changes; functions and protocols are replaced when given.
    pub changes: DecoderInput,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DecoderParams {
    pub decoder: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DrivingParams {
    /// Item id or exact name (a locomotive or powered unit).
    pub item: String,
    pub changes: DrivingFields,
    /// Fields to empty.
    #[serde(default)]
    pub clear: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StepParam {
    pub step: i64,
    /// Measured on the model, mm/s.
    pub speed_mm_s: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SpeedProfileParams {
    pub item: String,
    pub direction: Direction,
    /// Replaces the measured speeds of this direction.
    pub steps: Vec<StepParam>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MaintenanceParams {
    pub item: String,
    /// YYYY-MM-DD.
    pub date: String,
    /// service, wheel cleaning, decoder fitted, repair, ...
    pub kind: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct IdParams {
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateSetParams {
    /// Set id or exact name.
    pub set: String,
    /// Only what is given changes; "members" replaces the vehicles (front to back).
    pub changes: SetInput,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetsParams {
    /// Set ids or exact names.
    pub sets: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddPhotoParams {
    /// The item it shows (id or name); or give `set`.
    pub item: Option<String>,
    /// The set it shows (id or name).
    pub set: Option<String>,
    /// Web address of the picture (http or https); it is downloaded.
    pub url: Option<String>,
    /// Or a picture file on this computer.
    pub path: Option<String>,
    /// Or the picture itself, base64.
    pub data_base64: Option<String>,
    pub caption: Option<String>,
    /// Where it came from, if not the url (e.g. "Märklin product page").
    pub source: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdatePhotoParams {
    pub photo: String,
    pub caption: Option<String>,
    /// Make it the main picture.
    #[serde(default)]
    pub main: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Choices {
    pub item_kinds: Vec<Choice>,
    pub statuses: Vec<Choice>,
    pub protocols: Vec<Choice>,
    pub function_roles: Vec<Choice>,
    pub function_behaviours: Vec<Choice>,
    pub set_kinds: Vec<Choice>,
    pub currents: Vec<Choice>,
    /// Suggestions; any text is accepted.
    pub nem_epochs: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Done {
    pub message: String,
}

fn choices<T: Copy>(
    all: &[T],
    value: impl Fn(T) -> &'static str,
    label: impl Fn(T) -> &'static str,
) -> Vec<Choice> {
    all.iter()
        .map(|&c| Choice {
            value: value(c).into(),
            label: label(c).into(),
        })
        .collect()
}

// --- Tools ------------------------------------------------------------------------------

#[tool_router]
impl TrainsServer {
    pub fn new(lib: SharedLibrary, on_change: Option<OnChange>) -> Self {
        Self { lib, on_change }
    }

    fn with_lib<T>(
        &self,
        changes: bool,
        f: impl FnOnce(&mut Library) -> Result<T, RosterError>,
    ) -> Result<T, String> {
        let result = {
            let mut lib = self.lib.lock().map_err(|_| "library lock poisoned".to_owned())?;
            f(&mut lib).map_err(|e| e.to_string())
        };
        if changes
            && result.is_ok()
            && let Some(cb) = &self.on_change
        {
            cb();
        }
        result
    }

    fn read<T>(
        &self,
        f: impl FnOnce(&railcraft_roster::Collection) -> Result<T, RosterError>,
    ) -> ToolResult<T> {
        self.with_lib(false, |l| f(l.collection()?)).map(Json)
    }

    fn edit<T>(
        &self,
        f: impl FnOnce(&mut railcraft_roster::Collection) -> Result<T, RosterError>,
    ) -> ToolResult<T> {
        self.with_lib(true, |l| f(l.collection_mut()?)).map(Json)
    }

    // --- The collection ---

    #[tool(
        description = "The open collection: name, file, counts per kind, sets, and the total value of everything owned per currency.",
        annotations(read_only_hint = true)
    )]
    async fn get_collection(&self) -> ToolResult<CollectionInfo> {
        self.read(|c| c.info())
    }

    #[tool(description = "Make a new, empty collection file (.sqlite) and open it.")]
    async fn create_collection(
        &self,
        Parameters(p): Parameters<CreateCollectionParams>,
    ) -> ToolResult<CollectionInfo> {
        let mut path = std::path::PathBuf::from(&p.path);
        if path.extension().is_none() {
            path.set_extension(railcraft_roster::EXTENSION);
        }
        self.with_lib(true, |l| l.create(&path, &p.name)).map(Json)
    }

    #[tool(description = "Open a collection file (.sqlite).")]
    async fn open_collection(&self, Parameters(p): Parameters<PathParams>) -> ToolResult<CollectionInfo> {
        self.with_lib(true, |l| l.open(Path::new(&p.path))).map(Json)
    }

    #[tool(description = "Rename the collection or change its description or default scale.")]
    async fn update_collection(
        &self,
        Parameters(p): Parameters<UpdateCollectionParams>,
    ) -> ToolResult<CollectionInfo> {
        self.edit(|c| {
            c.update_info(
                p.name.as_deref(),
                p.description.as_deref(),
                p.default_scale.as_deref(),
            )
        })
    }

    #[tool(
        description = "The allowed words for kinds, statuses, protocols, function roles and behaviours, set kinds and currents, and the NEM epochs.",
        annotations(read_only_hint = true)
    )]
    async fn list_choices(&self) -> ToolResult<Choices> {
        Ok(Json(Choices {
            item_kinds: choices(ItemKind::ALL, ItemKind::as_str, ItemKind::label),
            statuses: choices(Status::ALL, Status::as_str, Status::label),
            protocols: choices(Protocol::ALL, Protocol::as_str, Protocol::label),
            function_roles: choices(FunctionRole::ALL, FunctionRole::as_str, FunctionRole::label),
            function_behaviours: choices(
                FunctionBehaviour::ALL,
                FunctionBehaviour::as_str,
                FunctionBehaviour::label,
            ),
            set_kinds: choices(SetKind::ALL, SetKind::as_str, SetKind::label),
            currents: choices(
                railcraft_roster::Current::ALL,
                railcraft_roster::Current::as_str,
                railcraft_roster::Current::label,
            ),
            nem_epochs: NEM_EPOCHS.iter().map(|e| (*e).to_owned()).collect(),
        }))
    }

    // --- Items ---

    #[tool(
        description = "List items, by name, optionally filtered by kind, status, words, epoch, tag, scale or a decoder address.",
        annotations(read_only_hint = true)
    )]
    async fn list_items(&self, Parameters(filter): Parameters<ItemFilter>) -> ToolResult<ItemList> {
        self.read(|c| {
            Ok(ItemList {
                items: c.list_items(&filter)?,
            })
        })
    }

    #[tool(
        description = "Everything about one item: fields, epochs, tags, decoders with functions and CVs, driving settings, photos (without data), maintenance and the sets it is in.",
        annotations(read_only_hint = true)
    )]
    async fn get_item(&self, Parameters(p): Parameters<ItemRef>) -> ToolResult<ItemView> {
        self.read(|c| c.item(&c.find_item(&p.item)?))
    }

    #[tool(
        description = "Add an item (needs name and kind), with its decoder if it has one, in one call. Status defaults to owned. Locomotives and powered units also get driving settings (see update_driving)."
    )]
    async fn add_item(&self, Parameters(p): Parameters<AddItemParams>) -> ToolResult<ItemView> {
        self.edit(|c| c.add_item(&p.item, p.decoder.as_ref()))
    }

    #[tool(
        description = "Change an item. Only the fields given change; \"clear\" lists fields to empty; epochs and tags are replaced when given."
    )]
    async fn update_item(&self, Parameters(p): Parameters<UpdateItemParams>) -> ToolResult<ItemView> {
        self.edit(|c| {
            let id = c.find_item(&p.item)?;
            c.update_item(&id, &p.changes)
        })
    }

    #[tool(
        description = "Delete items with their decoders, photos and history. They leave the sets they were in.",
        annotations(destructive_hint = true)
    )]
    async fn delete_items(&self, Parameters(p): Parameters<ItemsParams>) -> ToolResult<Done> {
        self.edit(|c| {
            let ids = p
                .items
                .iter()
                .map(|i| c.find_item(i))
                .collect::<Result<Vec<_>, _>>()?;
            let n = c.delete_items(&ids)?;
            Ok(Done {
                message: format!("Deleted {n} item(s)."),
            })
        })
    }

    #[tool(
        description = "Copy an item (fields, epochs, tags, decoders, functions, driving settings; not photos) under a new name."
    )]
    async fn duplicate_item(&self, Parameters(p): Parameters<DuplicateParams>) -> ToolResult<ItemView> {
        self.edit(|c| {
            let id = c.find_item(&p.item)?;
            c.duplicate_item(&id, p.name.as_deref())
        })
    }

    // --- Decoders ---

    #[tool(description = "Add a decoder to an item (a loco's drive decoder, a car's function decoder, ...).")]
    async fn add_decoder(&self, Parameters(p): Parameters<AddDecoderParams>) -> ToolResult<DecoderView> {
        self.edit(|c| {
            let id = c.find_item(&p.item)?;
            c.add_decoder(&id, &p.decoder)
        })
    }

    #[tool(description = "Change a decoder: address, protocols, functions (replaced when given), CVs, ...")]
    async fn update_decoder(
        &self,
        Parameters(p): Parameters<UpdateDecoderParams>,
    ) -> ToolResult<DecoderView> {
        self.edit(|c| c.update_decoder(&p.decoder, &p.changes))
    }

    #[tool(
        description = "Remove a decoder from its item.",
        annotations(destructive_hint = true)
    )]
    async fn delete_decoder(&self, Parameters(p): Parameters<DecoderParams>) -> ToolResult<Done> {
        self.edit(|c| {
            c.delete_decoder(&p.decoder)?;
            Ok(Done {
                message: "Deleted the decoder.".into(),
            })
        })
    }

    // --- Driving ---

    #[tool(
        description = "Change how the controller drives a locomotive or powered unit: top, cruise, slow, shunting and creep speeds (scale km/h), acceleration and braking times, brake distance, pushing."
    )]
    async fn update_driving(&self, Parameters(p): Parameters<DrivingParams>) -> ToolResult<DrivingFields> {
        self.edit(|c| {
            let id = c.find_item(&p.item)?;
            c.update_driving(&id, &p.changes, &p.clear)
        })
    }

    #[tool(
        description = "Store measured speeds (mm/s on the model) per decoder speed step for one direction."
    )]
    async fn set_speed_profile(&self, Parameters(p): Parameters<SpeedProfileParams>) -> ToolResult<Done> {
        self.edit(|c| {
            let id = c.find_item(&p.item)?;
            let steps: Vec<(i64, f64)> = p.steps.iter().map(|s| (s.step, s.speed_mm_s)).collect();
            c.set_speed_profile(&id, p.direction, &steps)?;
            Ok(Done {
                message: format!("Stored {} speed steps.", steps.len()),
            })
        })
    }

    #[tool(description = "Record maintenance (service, wheel cleaning, decoder fitted, repair) for an item.")]
    async fn add_maintenance(
        &self,
        Parameters(p): Parameters<MaintenanceParams>,
    ) -> ToolResult<MaintenanceEntry> {
        self.edit(|c| {
            let id = c.find_item(&p.item)?;
            c.add_maintenance(&id, &p.date, p.kind.as_deref(), p.note.as_deref())
        })
    }

    #[tool(
        description = "Delete a maintenance entry.",
        annotations(destructive_hint = true)
    )]
    async fn delete_maintenance(&self, Parameters(p): Parameters<IdParams>) -> ToolResult<Done> {
        self.edit(|c| {
            c.delete_maintenance(&p.id)?;
            Ok(Done {
                message: "Deleted the entry.".into(),
            })
        })
    }

    // --- Sets ---

    #[tool(description = "List the train sets.", annotations(read_only_hint = true))]
    async fn list_sets(&self) -> ToolResult<SetList> {
        self.read(|c| Ok(SetList { sets: c.list_sets()? }))
    }

    #[tool(
        description = "Everything about one set: its vehicles front to back, total length and weight, locomotives, top speed and vehicles detection can't see.",
        annotations(read_only_hint = true)
    )]
    async fn get_set(&self, Parameters(p): Parameters<SetRefParams>) -> ToolResult<SetView> {
        self.read(|c| c.set(&c.find_set(&p.set)?))
    }

    #[tool(
        description = "Make a train set: a boxed_set bought as one article, or a formation (default). members: rolling stock front to back, each {item, reversed}."
    )]
    async fn add_set(&self, Parameters(p): Parameters<SetInput>) -> ToolResult<SetView> {
        self.edit(|c| {
            let mut input = p;
            resolve_members(c, &mut input)?;
            c.add_set(&input)
        })
    }

    #[tool(description = "Change a set: its fields, or its vehicles (members replaces them, front to back).")]
    async fn update_set(&self, Parameters(p): Parameters<UpdateSetParams>) -> ToolResult<SetView> {
        self.edit(|c| {
            let id = c.find_set(&p.set)?;
            let mut input = p.changes;
            resolve_members(c, &mut input)?;
            c.update_set(&id, &input)
        })
    }

    #[tool(
        description = "Delete sets; their vehicles stay in the collection.",
        annotations(destructive_hint = true)
    )]
    async fn delete_sets(&self, Parameters(p): Parameters<SetsParams>) -> ToolResult<Done> {
        self.edit(|c| {
            let ids = p
                .sets
                .iter()
                .map(|s| c.find_set(s))
                .collect::<Result<Vec<_>, _>>()?;
            let n = c.delete_sets(&ids)?;
            Ok(Done {
                message: format!("Deleted {n} set(s)."),
            })
        })
    }

    // --- Photos ---

    #[tool(
        description = "Add a picture (JPEG, PNG, WebP or GIF, up to 15 MB) to an item or set, from a web address (downloaded into the collection), a file, or base64 data. The first picture is the main one."
    )]
    async fn add_photo(&self, Parameters(p): Parameters<AddPhotoParams>) -> ToolResult<PhotoInfo> {
        let (data, source) = match (&p.url, &p.path, &p.data_base64) {
            (Some(url), None, None) => {
                let url = url.clone();
                let data = tokio::task::spawn_blocking(move || download(&url))
                    .await
                    .map_err(|e| e.to_string())??;
                (data, p.source.clone().or(p.url.clone()))
            }
            (None, Some(path), None) => (
                std::fs::read(path).map_err(|e| format!("can't read {path}: {e}"))?,
                p.source.clone(),
            ),
            (None, None, Some(b64)) => (base64_decode(b64)?, p.source.clone()),
            _ => return Err("give exactly one of url, path or data_base64".into()),
        };
        self.edit(|c| {
            let owner_id = match (&p.item, &p.set) {
                (Some(i), None) => c.find_item(i)?,
                (None, Some(s)) => c.find_set(s)?,
                _ => return Err(RosterError::Invalid("give either item or set".into())),
            };
            let owner = if p.item.is_some() {
                PhotoOwner::Item(&owner_id)
            } else {
                PhotoOwner::Set(&owner_id)
            };
            c.add_photo(owner, &data, p.caption.as_deref(), source.as_deref())
        })
    }

    #[tool(description = "Change a picture's caption, or make it the main picture.")]
    async fn update_photo(&self, Parameters(p): Parameters<UpdatePhotoParams>) -> ToolResult<Done> {
        self.edit(|c| {
            c.update_photo(&p.photo, p.caption.as_deref(), p.main)?;
            Ok(Done {
                message: "Updated the picture.".into(),
            })
        })
    }

    #[tool(description = "Delete a picture.", annotations(destructive_hint = true))]
    async fn delete_photo(&self, Parameters(p): Parameters<IdParams>) -> ToolResult<Done> {
        self.edit(|c| {
            c.delete_photo(&p.id)?;
            Ok(Done {
                message: "Deleted the picture.".into(),
            })
        })
    }
}

/// Members may name items by name; store their ids.
fn resolve_members(c: &railcraft_roster::Collection, input: &mut SetInput) -> Result<(), RosterError> {
    if let Some(members) = &mut input.members {
        for m in members {
            m.item = c.find_item(&m.item)?;
        }
    }
    Ok(())
}

/// Fetch a picture from the web: http(s) only, 15 MB at most.
fn download(url: &str) -> Result<Vec<u8>, String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("only http and https addresses can be downloaded".into());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build()
        .into();
    let mut response = agent
        .get(url)
        .header("User-Agent", concat!("RailCraft/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| format!("couldn't download {url}: {e}"))?;
    let data = response
        .body_mut()
        .with_config()
        .limit(railcraft_roster::MAX_PHOTO_BYTES as u64 + 1)
        .read_to_vec()
        .map_err(|e| format!("couldn't download {url}: {e}"))?;
    if railcraft_roster::image_type(&data).is_none() {
        return Err(format!(
            "{url} is not a picture (JPEG, PNG, WebP or GIF); it may be a web page around the picture"
        ));
    }
    Ok(data)
}

fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    let text = text.split_once("base64,").map_or(text, |(_, b)| b);
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for ch in text.bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return Err("data_base64 is not valid base64".into()),
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

#[tool_handler]
impl ServerHandler for TrainsServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(
                Implementation::new("railcraft-trains", env!("CARGO_PKG_VERSION"))
                    .with_title("RailCraft Trains"),
            )
            .with_instructions(INSTRUCTIONS)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_round_trip() {
        assert_eq!(super::base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(super::base64_decode("data:image/png;base64,aGk=").unwrap(), b"hi");
        assert!(super::base64_decode("!!").is_err());
    }
}
