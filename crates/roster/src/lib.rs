//! RailCraft's train library.
//!
//! A *collection* is one SQLite file (`.sqlite`) holding locomotives, cars,
//! buildings and accessories (items), the train sets they form, their
//! decoders, functions, driving settings, photos and history. Every
//! operation the Trains app or an agent (over MCP) can do is a method on
//! [`Collection`]; the file is plain SQLite, readable by any tool.

mod types;

pub use types::*;

use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params, params_from_iter};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Marks the file as a RailCraft collection (`PRAGMA application_id`): "RCTR".
pub const APPLICATION_ID: i32 = 0x5243_5452;
/// The collection format this version writes (`PRAGMA user_version`).
/// Older versions are upgraded when opened; never break loading them.
pub const FORMAT_VERSION: i32 = 2;
/// File extension of collections.
pub const EXTENSION: &str = "sqlite";
/// Largest photo accepted, bytes.
pub const MAX_PHOTO_BYTES: usize = 15 * 1024 * 1024;

const SCHEMA: &str = include_str!("schema.sql");
const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%SZ', 'now')";

#[derive(Debug, thiserror::Error)]
pub enum RosterError {
    #[error("no collection is open: create_collection or open_collection first")]
    NoCollection,
    #[error("{what} {id} not found")]
    NotFound { what: &'static str, id: String },
    #[error("the name \"{0}\" is already used in this collection")]
    NameTaken(String),
    #[error("{0}")]
    Invalid(String),
    #[error("{0} already exists; choose another file name")]
    FileExists(String),
    #[error("{0} is not a RailCraft collection")]
    NotACollection(String),
    #[error(
        "{path} was made by a newer RailCraft (collection format {found}; this version reads up to {supported})"
    )]
    NewerFormat {
        path: String,
        found: i32,
        supported: i32,
    },
    #[error("database: {0}")]
    Sql(String),
}

impl From<rusqlite::Error> for RosterError {
    fn from(e: rusqlite::Error) -> Self {
        if let rusqlite::Error::SqliteFailure(f, Some(msg)) = &e
            && f.code == rusqlite::ErrorCode::ConstraintViolation
        {
            return RosterError::Invalid(format!("not allowed: {msg}"));
        }
        RosterError::Sql(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, RosterError>;

fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

fn not_found(what: &'static str, id: &str) -> RosterError {
    RosterError::NotFound {
        what,
        id: id.to_owned(),
    }
}

/// An open collection file.
pub struct Collection {
    conn: Connection,
    path: PathBuf,
    /// Bumped by every change, here or by another program.
    revision: u64,
    data_version: i64,
}

impl std::fmt::Debug for Collection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Collection").field("path", &self.path).finish()
    }
}

impl Collection {
    /// Make a new, empty collection file. Refuses to overwrite a file.
    pub fn create(path: &Path, name: &str) -> Result<Self> {
        let name = clean_name(name)?;
        if path.exists() {
            return Err(RosterError::FileExists(path.display().to_string()));
        }
        let mut conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let tx = conn.transaction()?;
        tx.execute_batch(SCHEMA)?;
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
        tx.pragma_update(None, "user_version", FORMAT_VERSION)?;
        tx.execute(
            "INSERT INTO collection (id, name) VALUES (?1, ?2)",
            params![new_id(), name],
        )?;
        tx.commit()?;
        Self::ready(conn, path)
    }

    /// Open a collection file, upgrading an older format.
    pub fn open(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Err(RosterError::Invalid(format!("{} does not exist", path.display())));
        }
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|_| RosterError::NotACollection(path.display().to_string()))?;
        let app: i32 = conn
            .pragma_query_value(None, "application_id", |r| r.get(0))
            .map_err(|_| RosterError::NotACollection(path.display().to_string()))?;
        if app != APPLICATION_ID {
            return Err(RosterError::NotACollection(path.display().to_string()));
        }
        let version: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > FORMAT_VERSION {
            return Err(RosterError::NewerFormat {
                path: path.display().to_string(),
                found: version,
                supported: FORMAT_VERSION,
            });
        }
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let mut conn = conn;
        if version < 2 {
            upgrade_to_2(&mut conn)?;
        }
        Self::ready(conn, path)
    }

    fn ready(conn: Connection, path: &Path) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let data_version = conn.pragma_query_value(None, "data_version", |r| r.get(0))?;
        Ok(Self {
            conn,
            path: path.to_owned(),
            revision: 0,
            data_version,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Changes with every edit, here or (after [`Self::poll`]) elsewhere.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Notice changes another program made to the file. Returns true when
    /// there were any.
    pub fn poll(&mut self) -> bool {
        let version: i64 = self
            .conn
            .pragma_query_value(None, "data_version", |r| r.get(0))
            .unwrap_or(self.data_version);
        if version != self.data_version {
            self.data_version = version;
            self.revision += 1;
            true
        } else {
            false
        }
    }

    /// Run `f` in a transaction; a change bumps the revision.
    fn write<T>(&mut self, f: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let tx = self.conn.transaction()?;
        let out = f(&tx)?;
        tx.execute(&format!("UPDATE collection SET updated_at = {NOW}"), [])?;
        tx.commit()?;
        self.revision += 1;
        Ok(out)
    }

    // --- The collection ---------------------------------------------------------

    pub fn info(&self) -> Result<CollectionInfo> {
        let c = &self.conn;
        let (id, name, description, default_scale): (String, String, Option<String>, Option<String>) = c
            .query_row(
                "SELECT id, name, description, default_scale FROM collection LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
        let mut by_kind = Vec::new();
        let mut items = 0;
        for &kind in ItemKind::ALL {
            let count: i64 =
                c.query_row("SELECT count(*) FROM item WHERE kind = ?1", [kind], |r| r.get(0))?;
            if count > 0 {
                by_kind.push(KindCount {
                    kind,
                    count: count as usize,
                });
            }
            items += count as usize;
        }
        let sets: i64 = c.query_row("SELECT count(*) FROM train_set", [], |r| r.get(0))?;
        Ok(CollectionInfo {
            id,
            name,
            description,
            default_scale,
            path: self.path.display().to_string(),
            items,
            by_kind,
            sets: sets as usize,
            value: self.value()?,
        })
    }

    /// Rename the collection or change its description or default scale.
    pub fn update_info(
        &mut self,
        name: Option<&str>,
        description: Option<&str>,
        default_scale: Option<&str>,
    ) -> Result<CollectionInfo> {
        let name = name.map(clean_name).transpose()?;
        self.write(|tx| {
            if let Some(n) = name {
                tx.execute("UPDATE collection SET name = ?1", [n])?;
            }
            if let Some(d) = description {
                tx.execute("UPDATE collection SET description = ?1", [non_empty(d)])?;
            }
            if let Some(s) = default_scale {
                tx.execute("UPDATE collection SET default_scale = ?1", [non_empty(s)])?;
            }
            Ok(())
        })?;
        self.info()
    }

    /// Totals per currency of everything owned (owned, in repair, lent),
    /// plus boxed sets.
    fn value(&self) -> Result<Vec<ValueTotal>> {
        let mut totals: Vec<ValueTotal> = Vec::new();
        let mut add = |currency: Option<String>, price: Option<f64>, estimate: Option<f64>| {
            if price.is_none() && estimate.is_none() {
                return;
            }
            let currency = currency.unwrap_or_default();
            let i = match totals.iter().position(|t| t.currency == currency) {
                Some(i) => i,
                None => {
                    totals.push(ValueTotal {
                        currency,
                        paid: 0.0,
                        estimated: 0.0,
                        counted: 0,
                    });
                    totals.len() - 1
                }
            };
            let t = &mut totals[i];
            t.paid += price.unwrap_or(0.0);
            t.estimated += estimate.or(price).unwrap_or(0.0);
            t.counted += 1;
        };
        let mut stmt = self.conn.prepare(
            "SELECT currency, price, estimated_value FROM item
             WHERE status IS NULL OR status IN ('owned', 'in_repair', 'lent')",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        for row in rows {
            let (c, p, e) = row?;
            add(c, p, e);
        }
        let mut stmt = self
            .conn
            .prepare("SELECT currency, price, estimated_value FROM train_set")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        for row in rows {
            let (c, p, e) = row?;
            add(c, p, e);
        }
        totals.sort_by(|a, b| b.estimated.total_cmp(&a.estimated));
        Ok(totals)
    }

    // --- Items ------------------------------------------------------------------

    /// Add an item, with its decoder if given. Needs a name and a kind.
    pub fn add_item(&mut self, input: &ItemInput, decoder: Option<&DecoderInput>) -> Result<ItemView> {
        let name = clean_name(input.name.as_deref().unwrap_or(""))?;
        let kind = input
            .kind
            .ok_or_else(|| RosterError::Invalid("an item needs a kind".into()))?;
        let mut fields = input.fields.clone();
        if fields.status.is_none() {
            fields.status = Some(Status::Owned);
        }
        check_item(&mut fields)?;
        let epochs = clean_list(input.epochs.as_deref().unwrap_or(&[]), "epoch")?;
        let tags = clean_list(input.tags.as_deref().unwrap_or(&[]), "tag")?;
        let id = new_id();
        self.write(|tx| {
            ensure_name_free(tx, "item", &name, None)?;
            let cols = ItemFields::COLUMNS.join(", ");
            let marks = vec!["?"; ItemFields::COLUMNS.len() + 3].join(", ");
            let mut values = vec![
                Value::Text(id.clone()),
                Value::Text(name),
                Value::Text(kind.as_str().into()),
            ];
            values.extend(fields.values());
            tx.execute(
                &format!("INSERT INTO item (id, name, kind, {cols}) VALUES ({marks})"),
                params_from_iter(values),
            )?;
            write_list(tx, "item_epoch", "epoch", &id, &epochs)?;
            write_list(tx, "item_tag", "tag", &id, &tags)?;
            if kind.is_powered() {
                tx.execute("INSERT INTO driving (item_id) VALUES (?1)", [&id])?;
            }
            if let Some(d) = decoder {
                insert_decoder(tx, &id, d)?;
            }
            Ok(())
        })?;
        self.item(&id)
    }

    /// Change an item: only what `input` gives changes.
    pub fn update_item(&mut self, id: &str, input: &ItemInput) -> Result<ItemView> {
        let current = self.item(id)?;
        let mut fields = current.fields.clone();
        fields.merge(&input.fields);
        for f in &input.clear {
            if !fields.clear(f) {
                return Err(RosterError::Invalid(format!("unknown field to clear: {f}")));
            }
        }
        check_item(&mut fields)?;
        let name = input.name.as_deref().map(clean_name).transpose()?;
        let kind = input.kind.unwrap_or(current.kind);
        if !kind.is_rolling_stock() && !current.sets.is_empty() {
            return Err(RosterError::Invalid(format!(
                "{} is in a set; only rolling stock can be",
                current.name
            )));
        }
        let epochs = input
            .epochs
            .as_deref()
            .map(|e| clean_list(e, "epoch"))
            .transpose()?;
        let tags = input.tags.as_deref().map(|t| clean_list(t, "tag")).transpose()?;
        self.write(|tx| {
            if let Some(n) = &name {
                ensure_name_free(tx, "item", n, Some(id))?;
                tx.execute("UPDATE item SET name = ?1 WHERE id = ?2", [n, id])?;
            }
            let sets: Vec<String> = ItemFields::COLUMNS.iter().map(|c| format!("{c} = ?")).collect();
            let mut values = vec![Value::Text(kind.as_str().into())];
            values.extend(fields.values());
            values.push(Value::Text(id.into()));
            tx.execute(
                &format!(
                    "UPDATE item SET kind = ?, {}, updated_at = {NOW} WHERE id = ?",
                    sets.join(", ")
                ),
                params_from_iter(values),
            )?;
            if let Some(e) = &epochs {
                write_list(tx, "item_epoch", "epoch", id, e)?;
            }
            if let Some(t) = &tags {
                write_list(tx, "item_tag", "tag", id, t)?;
            }
            if kind.is_powered() {
                tx.execute("INSERT OR IGNORE INTO driving (item_id) VALUES (?1)", [id])?;
            }
            Ok(())
        })?;
        self.item(id)
    }

    /// Delete items, with their decoders, photos and history; they leave
    /// the sets they were in.
    pub fn delete_items(&mut self, ids: &[String]) -> Result<usize> {
        for id in ids {
            self.item_name(id)?;
        }
        self.write(|tx| {
            for id in ids {
                let sets: Vec<String> = tx
                    .prepare("SELECT DISTINCT set_id FROM set_member WHERE item_id = ?1")?
                    .query_map([id], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                tx.execute("DELETE FROM item WHERE id = ?1", [id])?;
                for set in sets {
                    renumber_members(tx, &set)?;
                }
            }
            Ok(ids.len())
        })
    }

    /// Copy an item under a new name: fields, epochs, tags, decoders,
    /// functions, CVs and driving settings (not photos or history).
    pub fn duplicate_item(&mut self, id: &str, name: Option<&str>) -> Result<ItemView> {
        let item = self.item(id)?;
        let name = match name {
            Some(n) => n.to_owned(),
            None => self.free_name(&item.name)?,
        };
        let input = ItemInput {
            name: Some(name),
            kind: Some(item.kind),
            fields: item.fields.clone(),
            epochs: Some(item.epochs.clone()),
            tags: Some(item.tags.clone()),
            clear: Vec::new(),
        };
        let copy = self.add_item(&input, None)?;
        for d in &item.decoders {
            self.add_decoder(&copy.id, &decoder_input(d))?;
        }
        if let Some(driving) = &item.driving {
            self.update_driving(&copy.id, driving, &[])?;
        }
        self.item(&copy.id)
    }

    /// "Name (2)", "Name (3)", ...: the first that is free.
    fn free_name(&self, base: &str) -> Result<String> {
        for n in 2.. {
            let name = format!("{base} ({n})");
            let taken: bool = self.conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM item WHERE name = ?1)",
                [&name],
                |r| r.get(0),
            )?;
            if !taken {
                return Ok(name);
            }
        }
        unreachable!()
    }

    fn item_name(&self, id: &str) -> Result<String> {
        self.conn
            .query_row("SELECT name FROM item WHERE id = ?1", [id], |r| r.get(0))
            .optional()?
            .ok_or_else(|| not_found("item", id))
    }

    /// Find an item by id, or by exact name (case-insensitive).
    pub fn find_item(&self, id_or_name: &str) -> Result<String> {
        self.conn
            .query_row(
                "SELECT id FROM item WHERE id = ?1 OR name = ?1 COLLATE NOCASE",
                [id_or_name],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| not_found("item", id_or_name))
    }

    pub fn item(&self, id: &str) -> Result<ItemView> {
        let c = &self.conn;
        let cols = ItemFields::COLUMNS.join(", ");
        let (name, kind, fields, created_at, updated_at) = c
            .query_row(
                &format!("SELECT name, kind, created_at, updated_at, {cols} FROM item WHERE id = ?1"),
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, ItemKind>(1)?,
                        ItemFields::from_row(r, 4)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| not_found("item", id))?;
        let list = |table: &str, col: &str| -> Result<Vec<String>> {
            Ok(c.prepare(&format!(
                "SELECT {col} FROM {table} WHERE item_id = ?1 ORDER BY {col}"
            ))?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
        };
        let epochs = list("item_epoch", "epoch")?;
        let tags = list("item_tag", "tag")?;
        let decoder_ids: Vec<String> = c
            .prepare("SELECT id FROM decoder WHERE item_id = ?1 ORDER BY position, rowid")?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let decoders = decoder_ids
            .iter()
            .map(|d| self.decoder(d))
            .collect::<Result<Vec<_>>>()?;
        let driving = if kind.is_powered() {
            let cols = DrivingFields::COLUMNS.join(", ");
            c.query_row(
                &format!("SELECT {cols} FROM driving WHERE item_id = ?1"),
                [id],
                |r| DrivingFields::from_row(r, 0),
            )
            .optional()?
            .or_else(|| Some(DrivingFields::default()))
        } else {
            None
        };
        let speed_profile = c
            .prepare(
                "SELECT direction, step, speed_mm_s, measured_at FROM speed_step
                 WHERE item_id = ?1 ORDER BY direction, step",
            )?
            .query_map([id], |r| {
                Ok(SpeedStep {
                    direction: r.get(0)?,
                    step: r.get(1)?,
                    speed_mm_s: r.get(2)?,
                    measured_at: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let maintenance = c
            .prepare("SELECT id, date, kind, note FROM maintenance WHERE item_id = ?1 ORDER BY date DESC")?
            .query_map([id], |r| {
                Ok(MaintenanceEntry {
                    id: r.get(0)?,
                    date: r.get(1)?,
                    kind: r.get(2)?,
                    note: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let sets = c
            .prepare(
                "SELECT DISTINCT s.id, s.name FROM set_member m JOIN train_set s ON s.id = m.set_id
                 WHERE m.item_id = ?1 ORDER BY s.name",
            )?
            .query_map([id], |r| {
                Ok(SetRef {
                    id: r.get(0)?,
                    name: r.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let (running_minutes, running_distance_mm) = c
            .query_row(
                "SELECT minutes, distance_mm FROM running WHERE item_id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .unwrap_or((0.0, 0.0));
        Ok(ItemView {
            id: id.to_owned(),
            name,
            kind,
            fields,
            epochs,
            tags,
            decoders,
            driving,
            speed_profile,
            photos: self.photos("item_id", id)?,
            maintenance,
            sets,
            running_minutes,
            running_distance_mm,
            created_at,
            updated_at,
        })
    }

    /// List items matching `filter`, by name.
    pub fn list_items(&self, filter: &ItemFilter) -> Result<Vec<ItemSummary>> {
        let mut wheres = Vec::new();
        let mut values: Vec<Value> = Vec::new();
        if let Some(k) = filter.kind {
            wheres.push("i.kind = ?".to_owned());
            values.push(Value::Text(k.as_str().into()));
        }
        if filter.rolling_stock {
            wheres.push("i.kind IN ('locomotive', 'powered_unit', 'car')".to_owned());
        }
        if let Some(s) = filter.status {
            wheres.push("i.status = ?".to_owned());
            values.push(Value::Text(s.as_str().into()));
        }
        if let Some(s) = filter.scale.as_deref().filter(|s| !s.trim().is_empty()) {
            wheres.push("i.scale = ? COLLATE NOCASE".to_owned());
            values.push(Value::Text(s.trim().into()));
        }
        if let Some(e) = filter.epoch.as_deref().filter(|s| !s.trim().is_empty()) {
            wheres.push(
                "EXISTS (SELECT 1 FROM item_epoch e WHERE e.item_id = i.id AND e.epoch = ? COLLATE NOCASE)"
                    .to_owned(),
            );
            values.push(Value::Text(e.trim().into()));
        }
        if let Some(t) = filter.tag.as_deref().filter(|s| !s.trim().is_empty()) {
            wheres.push(
                "EXISTS (SELECT 1 FROM item_tag t WHERE t.item_id = i.id AND t.tag = ? COLLATE NOCASE)"
                    .to_owned(),
            );
            values.push(Value::Text(t.trim().into()));
        }
        if let Some(a) = filter.address {
            wheres.push(
                "EXISTS (SELECT 1 FROM decoder d WHERE d.item_id = i.id
                 AND (d.dcc_address = ?1x OR d.mm_address = ?1x OR d.sx_address = ?1x))"
                    .replace("?1x", "?"),
            );
            values.extend([Value::Integer(a), Value::Integer(a), Value::Integer(a)]);
        }
        for word in filter.text.as_deref().unwrap_or("").split_whitespace() {
            wheres.push(
                "(i.name LIKE ?x OR i.operator LIKE ?x OR i.class LIKE ?x OR i.road_number LIKE ?x
                  OR i.manufacturer LIKE ?x OR i.article_number LIKE ?x OR i.category LIKE ?x
                  OR i.notes LIKE ?x OR EXISTS (SELECT 1 FROM item_tag t WHERE t.item_id = i.id AND t.tag LIKE ?x))"
                    .replace("?x", "?"),
            );
            let pattern = format!("%{}%", word.replace(['%', '_'], ""));
            values.extend(std::iter::repeat_n(Value::Text(pattern), 9));
        }
        let wheres = if wheres.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", wheres.join(" AND "))
        };
        let sql = format!(
            "SELECT i.id, i.name, i.kind, i.category, i.status, i.operator, i.class, i.road_number,
                    i.manufacturer, i.article_number, i.scale, coalesce(i.estimated_value, i.price),
                    i.currency, i.length_mm,
                    (SELECT p.id FROM photo p WHERE p.item_id = i.id ORDER BY p.position, p.rowid LIMIT 1)
             FROM item i {wheres} ORDER BY i.name COLLATE NOCASE"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(values), |r| {
            Ok(ItemSummary {
                id: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                category: r.get(3)?,
                status: r.get(4)?,
                operator: r.get(5)?,
                class: r.get(6)?,
                road_number: r.get(7)?,
                manufacturer: r.get(8)?,
                article_number: r.get(9)?,
                scale: r.get(10)?,
                value: r.get(11)?,
                currency: r.get(12)?,
                length_mm: r.get(13)?,
                photo: r.get(14)?,
                epochs: Vec::new(),
                addresses: Vec::new(),
            })
        })?;
        let mut out: Vec<ItemSummary> = rows.collect::<rusqlite::Result<_>>()?;
        let mut epochs = self
            .conn
            .prepare("SELECT epoch FROM item_epoch WHERE item_id = ?1 ORDER BY epoch")?;
        let mut decoders = self.conn.prepare(
            "SELECT dcc_address, mm_address, mfx_uid, sx_address FROM decoder
             WHERE item_id = ?1 ORDER BY position, rowid",
        )?;
        for s in &mut out {
            s.epochs = epochs
                .query_map([&s.id], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let rows = decoders.query_map([&s.id], |r| {
                Ok((
                    r.get::<_, Option<i64>>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                ))
            })?;
            for row in rows {
                let (dcc, mm, mfx, sx) = row?;
                s.addresses.extend(dcc.map(|a| format!("DCC {a}")));
                s.addresses.extend(mm.map(|a| format!("MM {a}")));
                s.addresses.extend(mfx.map(|u| format!("mfx {u}")));
                s.addresses.extend(sx.map(|a| format!("SX {a}")));
            }
        }
        Ok(out)
    }

    /// Items using a DCC, Motorola or Selectrix address, other than `except`.
    pub fn address_users(&self, address: i64, except: Option<&str>) -> Result<Vec<SetRef>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT i.id, i.name FROM decoder d JOIN item i ON i.id = d.item_id
             WHERE (d.dcc_address = ?1 OR d.mm_address = ?1 OR d.sx_address = ?1)
               AND i.id IS NOT ?2 ORDER BY i.name",
        )?;
        let rows = stmt.query_map(params![address, except], |r| {
            Ok(SetRef {
                id: r.get(0)?,
                name: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // --- Decoders ---------------------------------------------------------------

    pub fn add_decoder(&mut self, item: &str, input: &DecoderInput) -> Result<DecoderView> {
        self.item_name(item)?;
        let id = self.write(|tx| insert_decoder(tx, item, input))?;
        self.decoder(&id)
    }

    /// Change a decoder: only what `input` gives changes.
    pub fn update_decoder(&mut self, id: &str, input: &DecoderInput) -> Result<DecoderView> {
        let current = self.decoder(id)?;
        let mut fields = current.fields.clone();
        fields.merge(&input.fields);
        for f in &input.clear {
            if !fields.clear(f) {
                return Err(RosterError::Invalid(format!("unknown field to clear: {f}")));
            }
        }
        // A new short address drops an old long-address flag, and back.
        if input.fields.dcc_address.is_some() && input.fields.dcc_long_address.is_none() {
            fields.dcc_long_address = None;
        }
        check_decoder(&mut fields)?;
        let protocols = input.protocols.clone().unwrap_or(current.protocols);
        let functions = input.functions.as_deref().map(check_functions).transpose()?;
        let cvs = input.cvs.as_deref().map(check_cvs).transpose()?;
        self.write(|tx| {
            let sets: Vec<String> = DecoderFields::COLUMNS
                .iter()
                .map(|c| format!("{c} = ?"))
                .collect();
            let mut values = fields.values();
            values.push(Value::Text(protocol_text(&protocols)));
            values.push(Value::Text(id.into()));
            tx.execute(
                &format!(
                    "UPDATE decoder SET {}, protocols = ? WHERE id = ?",
                    sets.join(", ")
                ),
                params_from_iter(values),
            )?;
            if let Some(f) = &functions {
                write_functions(tx, id, f)?;
            }
            if let Some(c) = &cvs {
                write_cvs(tx, id, c)?;
            }
            touch_item_of_decoder(tx, id)
        })?;
        self.decoder(id)
    }

    pub fn delete_decoder(&mut self, id: &str) -> Result<()> {
        self.decoder(id)?;
        self.write(|tx| {
            touch_item_of_decoder(tx, id)?;
            tx.execute("DELETE FROM decoder WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    pub fn decoder(&self, id: &str) -> Result<DecoderView> {
        let c = &self.conn;
        let cols = DecoderFields::COLUMNS.join(", ");
        let (fields, protocols) = c
            .query_row(
                &format!("SELECT protocols, {cols} FROM decoder WHERE id = ?1"),
                [id],
                |r| Ok((DecoderFields::from_row(r, 1)?, r.get::<_, Option<String>>(0)?)),
            )
            .optional()?
            .ok_or_else(|| not_found("decoder", id))?;
        let protocols = protocols
            .unwrap_or_default()
            .split(',')
            .filter_map(|p| Protocol::parse(p.trim()))
            .collect();
        let functions = c
            .prepare(
                "SELECT number, label, role, behaviour, duration_ms, icon FROM function
                 WHERE decoder_id = ?1 ORDER BY number",
            )?
            .query_map([id], |r| {
                Ok(Function {
                    number: r.get(0)?,
                    label: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    role: r
                        .get::<_, String>(2)
                        .map(|s| FunctionRole::parse(&s).unwrap_or(FunctionRole::Other))?,
                    behaviour: r.get(3)?,
                    duration_ms: r.get(4)?,
                    icon: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let cvs = c
            .prepare(
                "SELECT cv, index_high, index_low, value, note FROM cv
                 WHERE decoder_id = ?1 ORDER BY index_high, index_low, cv",
            )?
            .query_map([id], |r| {
                Ok(CvValue {
                    cv: r.get(0)?,
                    index_high: r.get(1)?,
                    index_low: r.get(2)?,
                    value: r.get(3)?,
                    note: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(DecoderView {
            id: id.to_owned(),
            fields,
            protocols,
            functions,
            cvs,
        })
    }

    // --- Driving ----------------------------------------------------------------

    /// Change how the controller drives a locomotive or powered unit.
    pub fn update_driving(
        &mut self,
        item: &str,
        changes: &DrivingFields,
        clear: &[String],
    ) -> Result<DrivingFields> {
        let view = self.item(item)?;
        let Some(mut fields) = view.driving else {
            return Err(RosterError::Invalid(format!(
                "{} is not a locomotive or powered unit",
                view.name
            )));
        };
        fields.merge(changes);
        for f in clear {
            if !fields.clear(f) {
                return Err(RosterError::Invalid(format!("unknown field to clear: {f}")));
            }
        }
        for (name, v) in [
            ("max_speed_kmh", fields.max_speed_kmh),
            ("cruise_kmh", fields.cruise_kmh),
            ("slow_kmh", fields.slow_kmh),
            ("shunt_kmh", fields.shunt_kmh),
            ("creep_kmh", fields.creep_kmh),
            ("acceleration_s", fields.acceleration_s),
            ("braking_s", fields.braking_s),
            ("brake_distance_mm", fields.brake_distance_mm),
            ("max_train_weight_g", fields.max_train_weight_g),
        ] {
            positive(name, v)?;
        }
        if let (Some(max), Some(cruise)) = (fields.max_speed_kmh, fields.cruise_kmh)
            && cruise > max
        {
            return Err(RosterError::Invalid(
                "cruise_kmh can't be above max_speed_kmh".into(),
            ));
        }
        self.write(|tx| {
            tx.execute("INSERT OR IGNORE INTO driving (item_id) VALUES (?1)", [item])?;
            let sets: Vec<String> = DrivingFields::COLUMNS
                .iter()
                .map(|c| format!("{c} = ?"))
                .collect();
            let mut values = fields.values();
            values.push(Value::Text(item.into()));
            tx.execute(
                &format!("UPDATE driving SET {} WHERE item_id = ?", sets.join(", ")),
                params_from_iter(values),
            )?;
            tx.execute(
                &format!("UPDATE item SET updated_at = {NOW} WHERE id = ?1"),
                [item],
            )?;
            Ok(())
        })?;
        Ok(fields)
    }

    /// Replace the measured speeds of one direction.
    pub fn set_speed_profile(
        &mut self,
        item: &str,
        direction: Direction,
        steps: &[(i64, f64)],
    ) -> Result<()> {
        let view = self.item(item)?;
        if !view.kind.is_powered() {
            return Err(RosterError::Invalid(format!("{} has no drive", view.name)));
        }
        for &(step, speed) in steps {
            if !(0..=128).contains(&step) || !speed.is_finite() || speed < 0.0 {
                return Err(RosterError::Invalid(format!("bad speed step {step}: {speed}")));
            }
        }
        self.write(|tx| {
            tx.execute(
                "DELETE FROM speed_step WHERE item_id = ?1 AND direction = ?2",
                params![item, direction],
            )?;
            for &(step, speed) in steps {
                tx.execute(
                    &format!(
                        "INSERT INTO speed_step (item_id, direction, step, speed_mm_s, measured_at)
                         VALUES (?1, ?2, ?3, ?4, {NOW})"
                    ),
                    params![item, direction, step, speed],
                )?;
            }
            Ok(())
        })
    }

    // --- Maintenance ------------------------------------------------------------

    pub fn add_maintenance(
        &mut self,
        item: &str,
        date: &str,
        kind: Option<&str>,
        note: Option<&str>,
    ) -> Result<MaintenanceEntry> {
        self.item_name(item)?;
        let date = check_date(date)?;
        let id = new_id();
        self.write(|tx| {
            tx.execute(
                "INSERT INTO maintenance (id, item_id, date, kind, note) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, item, date, kind.and_then(non_empty), note.and_then(non_empty)],
            )?;
            Ok(())
        })?;
        Ok(MaintenanceEntry {
            id,
            date,
            kind: kind.and_then(non_empty).map(str::to_owned),
            note: note.and_then(non_empty).map(str::to_owned),
        })
    }

    pub fn delete_maintenance(&mut self, id: &str) -> Result<()> {
        let n = self.write(|tx| Ok(tx.execute("DELETE FROM maintenance WHERE id = ?1", [id])?))?;
        if n == 0 {
            return Err(not_found("maintenance entry", id));
        }
        Ok(())
    }

    // --- Sets -------------------------------------------------------------------

    pub fn add_set(&mut self, input: &SetInput) -> Result<SetView> {
        let name = clean_name(input.name.as_deref().unwrap_or(""))?;
        let mut fields = input.fields.clone();
        if fields.kind.is_none() {
            fields.kind = Some(SetKind::Formation);
        }
        check_set(&mut fields)?;
        let members = input.members.clone().unwrap_or_default();
        self.check_members(&members)?;
        let id = new_id();
        self.write(|tx| {
            ensure_name_free(tx, "train_set", &name, None)?;
            let cols = SetFields::COLUMNS.join(", ");
            let marks = vec!["?"; SetFields::COLUMNS.len() + 2].join(", ");
            let mut values = vec![Value::Text(id.clone()), Value::Text(name)];
            values.extend(fields.values());
            tx.execute(
                &format!("INSERT INTO train_set (id, name, {cols}) VALUES ({marks})"),
                params_from_iter(values),
            )?;
            write_members(tx, &id, &members)
        })?;
        self.set(&id)
    }

    pub fn update_set(&mut self, id: &str, input: &SetInput) -> Result<SetView> {
        let current = self.set(id)?;
        let mut fields = current.fields.clone();
        fields.merge(&input.fields);
        for f in &input.clear {
            if !fields.clear(f) {
                return Err(RosterError::Invalid(format!("unknown field to clear: {f}")));
            }
        }
        check_set(&mut fields)?;
        let name = input.name.as_deref().map(clean_name).transpose()?;
        if let Some(m) = &input.members {
            self.check_members(m)?;
        }
        self.write(|tx| {
            if let Some(n) = &name {
                ensure_name_free(tx, "train_set", n, Some(id))?;
                tx.execute("UPDATE train_set SET name = ?1 WHERE id = ?2", [n, id])?;
            }
            let sets: Vec<String> = SetFields::COLUMNS.iter().map(|c| format!("{c} = ?")).collect();
            let mut values = fields.values();
            values.push(Value::Text(id.into()));
            tx.execute(
                &format!(
                    "UPDATE train_set SET {}, updated_at = {NOW} WHERE id = ?",
                    sets.join(", ")
                ),
                params_from_iter(values),
            )?;
            if let Some(m) = &input.members {
                write_members(tx, id, m)?;
            }
            Ok(())
        })?;
        self.set(id)
    }

    /// Delete sets; their vehicles stay in the collection.
    pub fn delete_sets(&mut self, ids: &[String]) -> Result<usize> {
        for id in ids {
            self.set_name(id)?;
        }
        self.write(|tx| {
            for id in ids {
                tx.execute("DELETE FROM train_set WHERE id = ?1", [id])?;
            }
            Ok(ids.len())
        })
    }

    fn check_members(&self, members: &[MemberInput]) -> Result<()> {
        for m in members {
            let kind: ItemKind = self
                .conn
                .query_row("SELECT kind FROM item WHERE id = ?1", [&m.item], |r| r.get(0))
                .optional()?
                .ok_or_else(|| not_found("item", &m.item))?;
            if !kind.is_rolling_stock() {
                return Err(RosterError::Invalid(format!(
                    "only locomotives, powered units and cars go into sets, not a {}",
                    kind.label().to_lowercase()
                )));
            }
        }
        Ok(())
    }

    fn set_name(&self, id: &str) -> Result<String> {
        self.conn
            .query_row("SELECT name FROM train_set WHERE id = ?1", [id], |r| r.get(0))
            .optional()?
            .ok_or_else(|| not_found("set", id))
    }

    /// Find a set by id, or by exact name (case-insensitive).
    pub fn find_set(&self, id_or_name: &str) -> Result<String> {
        self.conn
            .query_row(
                "SELECT id FROM train_set WHERE id = ?1 OR name = ?1 COLLATE NOCASE",
                [id_or_name],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| not_found("set", id_or_name))
    }

    pub fn set(&self, id: &str) -> Result<SetView> {
        let c = &self.conn;
        let cols = SetFields::COLUMNS.join(", ");
        let (name, fields, created_at, updated_at) = c
            .query_row(
                &format!("SELECT name, created_at, updated_at, {cols} FROM train_set WHERE id = ?1"),
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        SetFields::from_row(r, 3)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| not_found("set", id))?;
        // Each member with its weight, detectable, and driving and prototype top speeds.
        type MemberRow = (MemberView, Option<f64>, Option<bool>, Option<f64>, Option<f64>);
        let rows: Vec<MemberRow> = c
            .prepare(
                "SELECT m.position, m.item_id, i.name, i.kind, m.reversed, i.length_mm, i.weight_g,
                        i.detectable, d.max_speed_kmh, i.prototype_max_speed_kmh
                 FROM set_member m JOIN item i ON i.id = m.item_id
                 LEFT JOIN driving d ON d.item_id = i.id
                 WHERE m.set_id = ?1 ORDER BY m.position",
            )?
            .query_map([id], |r| {
                Ok((
                    MemberView {
                        position: r.get(0)?,
                        item: r.get(1)?,
                        name: r.get(2)?,
                        kind: r.get(3)?,
                        reversed: r.get(4)?,
                        length_mm: r.get(5)?,
                    },
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut view = SetView {
            id: id.to_owned(),
            name,
            fields,
            members: Vec::new(),
            length_mm: 0.0,
            unknown_lengths: 0,
            weight_g: 0.0,
            powered: 0,
            max_speed_kmh: None,
            undetectable: Vec::new(),
            photos: self.photos("set_id", id)?,
            created_at,
            updated_at,
        };
        for (m, weight, detectable, driving_max, prototype_max) in rows {
            match m.length_mm {
                Some(l) => view.length_mm += l,
                None => view.unknown_lengths += 1,
            }
            view.weight_g += weight.unwrap_or(0.0);
            if m.kind.is_powered() {
                view.powered += 1;
            }
            if let Some(v) = driving_max.or(prototype_max) {
                view.max_speed_kmh = Some(view.max_speed_kmh.map_or(v, |s: f64| s.min(v)));
            }
            if detectable != Some(true) {
                view.undetectable.push(m.name.clone());
            }
            view.members.push(m);
        }
        Ok(view)
    }

    pub fn list_sets(&self) -> Result<Vec<SetSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT s.id, s.name, s.kind,
                    (SELECT count(*) FROM set_member m WHERE m.set_id = s.id),
                    (SELECT coalesce(sum(i.length_mm), 0) FROM set_member m JOIN item i ON i.id = m.item_id
                     WHERE m.set_id = s.id),
                    (SELECT p.id FROM photo p WHERE p.set_id = s.id ORDER BY p.position, p.rowid LIMIT 1)
             FROM train_set s ORDER BY s.name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SetSummary {
                id: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                vehicles: r.get::<_, i64>(3)? as usize,
                length_mm: r.get(4)?,
                photo: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // --- Photos -----------------------------------------------------------------

    /// Add a picture to an item or a set. `data` must be a JPEG, PNG, WebP
    /// or GIF image. It becomes the main picture if it is the first.
    pub fn add_photo(
        &mut self,
        owner: PhotoOwner<'_>,
        data: &[u8],
        caption: Option<&str>,
        source: Option<&str>,
    ) -> Result<PhotoInfo> {
        let mime = image_type(data).ok_or_else(|| {
            RosterError::Invalid("not a picture: photos must be JPEG, PNG, WebP or GIF images".into())
        })?;
        if data.len() > MAX_PHOTO_BYTES {
            return Err(RosterError::Invalid(format!(
                "the picture is {:.1} MB; the most is {} MB",
                data.len() as f64 / 1e6,
                MAX_PHOTO_BYTES / 1024 / 1024
            )));
        }
        let (col, owner_id) = match owner {
            PhotoOwner::Item(id) => {
                self.item_name(id)?;
                ("item_id", id)
            }
            PhotoOwner::Set(id) => {
                self.set_name(id)?;
                ("set_id", id)
            }
        };
        let id = new_id();
        let caption = caption.and_then(non_empty);
        let source = source.and_then(non_empty);
        let position = self.write(|tx| {
            let position: i64 = tx.query_row(
                &format!("SELECT coalesce(max(position) + 1, 0) FROM photo WHERE {col} = ?1"),
                [owner_id],
                |r| r.get(0),
            )?;
            tx.execute(
                &format!(
                    "INSERT INTO photo (id, {col}, position, mime, caption, source, data)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"
                ),
                params![id, owner_id, position, mime, caption, source, data],
            )?;
            Ok(position)
        })?;
        Ok(PhotoInfo {
            id,
            position,
            mime: mime.to_owned(),
            bytes: data.len() as i64,
            caption: caption.map(str::to_owned),
            source: source.map(str::to_owned),
        })
    }

    /// The picture's type and bytes.
    pub fn photo_data(&self, id: &str) -> Result<(String, Vec<u8>)> {
        self.conn
            .query_row("SELECT mime, data FROM photo WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?
            .ok_or_else(|| not_found("photo", id))
    }

    /// Change a caption, or make the picture the main one (`main`).
    pub fn update_photo(&mut self, id: &str, caption: Option<&str>, main: bool) -> Result<()> {
        let (item, set): (Option<String>, Option<String>) = self
            .conn
            .query_row("SELECT item_id, set_id FROM photo WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?
            .ok_or_else(|| not_found("photo", id))?;
        self.write(|tx| {
            if let Some(c) = caption {
                tx.execute(
                    "UPDATE photo SET caption = ?1 WHERE id = ?2",
                    params![non_empty(c), id],
                )?;
            }
            if main {
                let (col, owner) = match (&item, &set) {
                    (Some(i), _) => ("item_id", i),
                    (_, Some(s)) => ("set_id", s),
                    _ => return Ok(()),
                };
                tx.execute(
                    &format!("UPDATE photo SET position = position + 1 WHERE {col} = ?1"),
                    [owner],
                )?;
                tx.execute("UPDATE photo SET position = 0 WHERE id = ?1", [id])?;
            }
            Ok(())
        })
    }

    pub fn delete_photo(&mut self, id: &str) -> Result<()> {
        let n = self.write(|tx| Ok(tx.execute("DELETE FROM photo WHERE id = ?1", [id])?))?;
        if n == 0 {
            return Err(not_found("photo", id));
        }
        Ok(())
    }

    fn photos(&self, col: &str, owner: &str) -> Result<Vec<PhotoInfo>> {
        Ok(self
            .conn
            .prepare(&format!(
                "SELECT id, position, mime, length(data), caption, source FROM photo
                 WHERE {col} = ?1 ORDER BY position, rowid"
            ))?
            .query_map([owner], |r| {
                Ok(PhotoInfo {
                    id: r.get(0)?,
                    position: r.get(1)?,
                    mime: r.get(2)?,
                    bytes: r.get(3)?,
                    caption: r.get(4)?,
                    source: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
}

/// What a photo belongs to.
#[derive(Debug, Clone, Copy)]
pub enum PhotoOwner<'a> {
    Item(&'a str),
    Set(&'a str),
}

/// JPEG, PNG, WebP or GIF, by their first bytes.
pub fn image_type(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.len() > 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some("image/webp")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

// --- The app's shared state ---------------------------------------------------------

/// The collection an app (and its MCP server) works on, if any.
#[derive(Debug, Default)]
pub struct Library {
    collection: Option<Collection>,
}

pub type SharedLibrary = Arc<Mutex<Library>>;

impl Library {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn shared(self) -> SharedLibrary {
        Arc::new(Mutex::new(self))
    }

    pub fn create(&mut self, path: &Path, name: &str) -> Result<CollectionInfo> {
        let c = Collection::create(path, name)?;
        let info = c.info()?;
        self.collection = Some(c);
        Ok(info)
    }

    pub fn open(&mut self, path: &Path) -> Result<CollectionInfo> {
        let c = Collection::open(path)?;
        let info = c.info()?;
        self.collection = Some(c);
        Ok(info)
    }

    pub fn close(&mut self) {
        self.collection = None;
    }

    pub fn collection(&self) -> Result<&Collection> {
        self.collection.as_ref().ok_or(RosterError::NoCollection)
    }

    pub fn collection_mut(&mut self) -> Result<&mut Collection> {
        self.collection.as_mut().ok_or(RosterError::NoCollection)
    }

    pub fn is_open(&self) -> bool {
        self.collection.is_some()
    }
}

// --- Helpers ------------------------------------------------------------------------

fn non_empty(s: &str) -> Option<&str> {
    let s = s.trim();
    (!s.is_empty()).then_some(s)
}

fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(RosterError::Invalid("a name is needed".into()));
    }
    if name.chars().count() > 200 {
        return Err(RosterError::Invalid("names can be at most 200 characters".into()));
    }
    Ok(name.to_owned())
}

fn clean_list(values: &[String], what: &str) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for v in values {
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        if v.chars().count() > 60 {
            return Err(RosterError::Invalid(format!("{what} \"{v}\" is too long")));
        }
        if !out.iter().any(|o| o.eq_ignore_ascii_case(v)) {
            out.push(v.to_owned());
        }
    }
    Ok(out)
}

fn ensure_name_free(tx: &Transaction<'_>, table: &str, name: &str, except: Option<&str>) -> Result<()> {
    let taken: bool = tx.query_row(
        &format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE name = ?1 AND id IS NOT ?2)"),
        params![name, except],
        |r| r.get(0),
    )?;
    if taken {
        return Err(RosterError::NameTaken(name.to_owned()));
    }
    Ok(())
}

fn write_list(tx: &Transaction<'_>, table: &str, col: &str, item: &str, values: &[String]) -> Result<()> {
    tx.execute(&format!("DELETE FROM {table} WHERE item_id = ?1"), [item])?;
    for v in values {
        tx.execute(
            &format!("INSERT INTO {table} (item_id, {col}) VALUES (?1, ?2)"),
            [item, v],
        )?;
    }
    Ok(())
}

fn write_members(tx: &Transaction<'_>, set: &str, members: &[MemberInput]) -> Result<()> {
    tx.execute("DELETE FROM set_member WHERE set_id = ?1", [set])?;
    for (i, m) in members.iter().enumerate() {
        tx.execute(
            "INSERT INTO set_member (set_id, position, item_id, reversed) VALUES (?1, ?2, ?3, ?4)",
            params![set, i as i64 + 1, m.item, m.reversed],
        )?;
    }
    tx.execute(
        &format!("UPDATE train_set SET updated_at = {NOW} WHERE id = ?1"),
        [set],
    )?;
    Ok(())
}

/// Close the gaps a deleted vehicle left in a set.
fn renumber_members(tx: &Transaction<'_>, set: &str) -> Result<()> {
    let rows: Vec<(String, bool)> = tx
        .prepare("SELECT item_id, reversed FROM set_member WHERE set_id = ?1 ORDER BY position")?
        .query_map([set], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let members: Vec<MemberInput> = rows
        .into_iter()
        .map(|(item, reversed)| MemberInput { item, reversed })
        .collect();
    write_members(tx, set, &members)
}

fn insert_decoder(tx: &Transaction<'_>, item: &str, input: &DecoderInput) -> Result<String> {
    let mut fields = input.fields.clone();
    if fields.purpose.is_none() {
        // What a decoder in this kind of item usually does; a loose decoder
        // could be anything.
        let kind: ItemKind = tx.query_row("SELECT kind FROM item WHERE id = ?1", [item], |r| r.get(0))?;
        fields.purpose = match kind {
            ItemKind::Locomotive | ItemKind::PoweredUnit => Some(DecoderPurpose::Drive),
            ItemKind::Signal => Some(DecoderPurpose::Accessory),
            ItemKind::Decoder => None,
            ItemKind::Car | ItemKind::Building | ItemKind::Accessory | ItemKind::Other => {
                Some(DecoderPurpose::Function)
            }
        };
    }
    check_decoder(&mut fields)?;
    let functions = check_functions(input.functions.as_deref().unwrap_or(&[]))?;
    let cvs = check_cvs(input.cvs.as_deref().unwrap_or(&[]))?;
    let mut protocols = input.protocols.clone().unwrap_or_default();
    if protocols.is_empty() {
        if fields.dcc_address.is_some() {
            protocols.push(Protocol::Dcc);
        }
        if fields.mm_address.is_some() {
            protocols.push(Protocol::Mm2);
        }
        if fields.mfx_uid.is_some() {
            protocols.push(Protocol::Mfx);
        }
        if fields.sx_address.is_some() {
            protocols.push(Protocol::Sx1);
        }
    }
    let id = new_id();
    let position: i64 = tx.query_row(
        "SELECT coalesce(max(position) + 1, 0) FROM decoder WHERE item_id = ?1",
        [item],
        |r| r.get(0),
    )?;
    let cols = DecoderFields::COLUMNS.join(", ");
    let marks = vec!["?"; DecoderFields::COLUMNS.len() + 4].join(", ");
    let mut values = vec![
        Value::Text(id.clone()),
        Value::Text(item.into()),
        Value::Integer(position),
        Value::Text(protocol_text(&protocols)),
    ];
    values.extend(fields.values());
    tx.execute(
        &format!("INSERT INTO decoder (id, item_id, position, protocols, {cols}) VALUES ({marks})"),
        params_from_iter(values),
    )?;
    write_functions(tx, &id, &functions)?;
    write_cvs(tx, &id, &cvs)?;
    tx.execute(
        &format!("UPDATE item SET updated_at = {NOW} WHERE id = ?1"),
        [item],
    )?;
    Ok(id)
}

fn touch_item_of_decoder(tx: &Transaction<'_>, decoder: &str) -> Result<()> {
    tx.execute(
        &format!("UPDATE item SET updated_at = {NOW} WHERE id = (SELECT item_id FROM decoder WHERE id = ?1)"),
        [decoder],
    )?;
    Ok(())
}

fn decoder_input(d: &DecoderView) -> DecoderInput {
    DecoderInput {
        fields: d.fields.clone(),
        protocols: Some(d.protocols.clone()),
        functions: Some(d.functions.clone()),
        cvs: Some(d.cvs.clone()),
        clear: Vec::new(),
    }
}

fn protocol_text(protocols: &[Protocol]) -> String {
    let mut p: Vec<Protocol> = protocols.to_vec();
    p.sort();
    p.dedup();
    p.iter().map(|p| p.as_str()).collect::<Vec<_>>().join(",")
}

fn write_functions(tx: &Transaction<'_>, decoder: &str, functions: &[Function]) -> Result<()> {
    tx.execute("DELETE FROM function WHERE decoder_id = ?1", [decoder])?;
    for f in functions {
        tx.execute(
            "INSERT INTO function (decoder_id, number, label, role, behaviour, duration_ms, icon)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                decoder,
                f.number,
                non_empty(&f.label),
                f.role.as_str(),
                f.behaviour,
                f.duration_ms,
                f.icon
            ],
        )?;
    }
    Ok(())
}

fn write_cvs(tx: &Transaction<'_>, decoder: &str, cvs: &[CvValue]) -> Result<()> {
    tx.execute("DELETE FROM cv WHERE decoder_id = ?1", [decoder])?;
    for c in cvs {
        tx.execute(
            "INSERT INTO cv (decoder_id, cv, index_high, index_low, value, note) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![decoder, c.cv, c.index_high, c.index_low, c.value, c.note],
        )?;
    }
    Ok(())
}

fn positive(name: &str, v: Option<f64>) -> Result<()> {
    if let Some(v) = v
        && (!v.is_finite() || v < 0.0)
    {
        return Err(RosterError::Invalid(format!("{name} can't be negative")));
    }
    Ok(())
}

/// YYYY, YYYY-MM or YYYY-MM-DD.
fn check_date(date: &str) -> Result<String> {
    let d = date.trim();
    let parts: Vec<&str> = d.split('-').collect();
    let ok = match parts.as_slice() {
        [y] => y.len() == 4,
        [y, m] => y.len() == 4 && m.len() == 2,
        [y, m, day] => y.len() == 4 && m.len() == 2 && day.len() == 2,
        _ => false,
    } && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit()));
    let month_ok = parts
        .get(1)
        .is_none_or(|m| (1..=12).contains(&m.parse::<u32>().unwrap_or(0)));
    let day_ok = parts
        .get(2)
        .is_none_or(|x| (1..=31).contains(&x.parse::<u32>().unwrap_or(0)));
    if ok && month_ok && day_ok {
        Ok(d.to_owned())
    } else {
        Err(RosterError::Invalid(format!(
            "dates are written YYYY-MM-DD (or YYYY-MM, YYYY), not \"{date}\""
        )))
    }
}

fn trim_text(v: &mut Option<String>) {
    if let Some(s) = v {
        let t = s.trim();
        if t.is_empty() {
            *v = None;
        } else if t.len() != s.len() {
            *v = Some(t.to_owned());
        }
    }
}

fn check_currency(c: &mut Option<String>) -> Result<()> {
    trim_text(c);
    if let Some(cur) = c {
        let up = cur.to_ascii_uppercase();
        if up.len() != 3 || !up.chars().all(|ch| ch.is_ascii_alphabetic()) {
            return Err(RosterError::Invalid(format!(
                "currency is a three-letter code like EUR, USD or CHF, not \"{cur}\""
            )));
        }
        *cur = up;
    }
    Ok(())
}

fn check_item(f: &mut ItemFields) -> Result<()> {
    for t in [
        &mut f.category,
        &mut f.operator,
        &mut f.country,
        &mut f.class,
        &mut f.road_number,
        &mut f.livery,
        &mut f.manufacturer,
        &mut f.article_number,
        &mut f.scale,
        &mut f.gauge,
        &mut f.serial,
        &mut f.couplers,
        &mut f.lights,
        &mut f.shop,
        &mut f.condition,
        &mut f.storage,
        &mut f.notes,
    ] {
        trim_text(t);
    }
    for (name, v) in [
        ("prototype_max_speed_kmh", f.prototype_max_speed_kmh),
        ("length_mm", f.length_mm),
        ("weight_g", f.weight_g),
        ("min_radius_mm", f.min_radius_mm),
        ("price", f.price),
        ("estimated_value", f.estimated_value),
    ] {
        positive(name, v)?;
    }
    if let Some(a) = f.axles
        && !(0..=64).contains(&a)
    {
        return Err(RosterError::Invalid("axles must be 0–64".into()));
    }
    if let Some(y) = f.production_year
        && !(1800..=2200).contains(&y)
    {
        return Err(RosterError::Invalid(format!("production year {y} looks wrong")));
    }
    trim_text(&mut f.purchase_date);
    if let Some(d) = &f.purchase_date {
        f.purchase_date = Some(check_date(d)?);
    }
    check_currency(&mut f.currency)
}

fn check_set(f: &mut SetFields) -> Result<()> {
    for t in [
        &mut f.manufacturer,
        &mut f.article_number,
        &mut f.shop,
        &mut f.condition,
        &mut f.storage,
        &mut f.notes,
    ] {
        trim_text(t);
    }
    positive("price", f.price)?;
    positive("estimated_value", f.estimated_value)?;
    trim_text(&mut f.purchase_date);
    if let Some(d) = &f.purchase_date {
        f.purchase_date = Some(check_date(d)?);
    }
    check_currency(&mut f.currency)
}

fn check_decoder(f: &mut DecoderFields) -> Result<()> {
    for t in [
        &mut f.manufacturer,
        &mut f.model,
        &mut f.firmware,
        &mut f.interface,
        &mut f.mfx_uid,
        &mut f.notes,
    ] {
        trim_text(t);
    }
    if let Some(a) = f.dcc_address {
        if !(1..=10239).contains(&a) {
            return Err(RosterError::Invalid(format!(
                "DCC addresses are 1–10239, not {a}"
            )));
        }
        if a > 127 && f.dcc_long_address == Some(false) {
            return Err(RosterError::Invalid(format!(
                "DCC address {a} is above 127, so it must be a long address"
            )));
        }
        if f.dcc_long_address.is_none() {
            f.dcc_long_address = Some(a > 127);
        }
    } else {
        f.dcc_long_address = None;
    }
    if let Some(a) = f.mm_address {
        let accessory = f.purpose == Some(DecoderPurpose::Accessory);
        let top = if accessory { 320 } else { 255 };
        if !(1..=top).contains(&a) {
            return Err(RosterError::Invalid(if accessory {
                format!("Motorola accessory addresses are 1–320, not {a}")
            } else {
                format!(
                    "Motorola addresses are 1–255, not {a} (accessory decoders go to 320: set purpose to accessory)"
                )
            }));
        }
    }
    if let Some(a) = f.sx_address
        && !(0..=111).contains(&a)
    {
        return Err(RosterError::Invalid(format!(
            "Selectrix addresses are 0–111, not {a}"
        )));
    }
    if let Some(a) = f.consist_address
        && !(1..=127).contains(&a)
    {
        return Err(RosterError::Invalid(format!(
            "consist addresses are 1–127, not {a}"
        )));
    }
    if let Some(s) = f.speed_steps
        && ![14, 27, 28, 31, 126, 128].contains(&s)
    {
        return Err(RosterError::Invalid(format!(
            "speed steps are 14, 27, 28, 31, 126 or 128, not {s}"
        )));
    }
    if let Some(u) = &mut f.mfx_uid {
        let hex = u.trim_start_matches("0x").to_ascii_lowercase();
        if hex.len() != 8 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(RosterError::Invalid(format!(
                "an mfx UID is 8 hex digits, like 7f3a21c4, not \"{u}\""
            )));
        }
        *u = hex;
    }
    Ok(())
}

fn check_functions(functions: &[Function]) -> Result<Vec<Function>> {
    let mut out: Vec<Function> = Vec::new();
    for f in functions {
        if !(0..=68).contains(&f.number) {
            return Err(RosterError::Invalid(format!(
                "functions are F0–F68, not F{}",
                f.number
            )));
        }
        if out.iter().any(|o| o.number == f.number) {
            return Err(RosterError::Invalid(format!("F{} is listed twice", f.number)));
        }
        if let Some(d) = f.duration_ms
            && d <= 0
        {
            return Err(RosterError::Invalid(format!(
                "F{}: duration must be positive",
                f.number
            )));
        }
        out.push(Function {
            label: f.label.trim().to_owned(),
            ..f.clone()
        });
    }
    out.sort_by_key(|f| f.number);
    Ok(out)
}

fn check_cvs(cvs: &[CvValue]) -> Result<Vec<CvValue>> {
    for c in cvs {
        if !(1..=1024).contains(&c.cv) {
            return Err(RosterError::Invalid(format!("CVs are 1–1024, not {}", c.cv)));
        }
        if !(0..=255).contains(&c.value)
            || !(0..=255).contains(&c.index_high)
            || !(0..=255).contains(&c.index_low)
        {
            return Err(RosterError::Invalid(format!("CV {}: values are 0–255", c.cv)));
        }
    }
    Ok(cvs.to_vec())
}

#[cfg(test)]
mod tests;

// --- Upgrades of older files ----------------------------------------------------------

/// Version 2: signals and decoders as kinds, accessory decoders (Motorola
/// addresses up to 320). SQLite can't change a CHECK in place, so the two
/// tables are rebuilt with the new rules (the way the SQLite docs describe).
fn upgrade_to_2(conn: &mut Connection) -> Result<()> {
    rebuild_table(
        conn,
        2,
        &[
            (
                "item",
                &[(
                    "kind IN ('locomotive', 'powered_unit', 'car', 'building', 'accessory', 'other')",
                    "kind IN ('locomotive', 'powered_unit', 'car', 'building', 'signal', 'accessory', 'decoder', 'other')",
                )],
            ),
            (
                "decoder",
                &[
                    (
                        "purpose IN ('drive', 'function', 'sound')",
                        "purpose IN ('drive', 'function', 'sound', 'accessory')",
                    ),
                    ("mm_address BETWEEN 1 AND 255", "mm_address BETWEEN 1 AND 320"),
                ],
            ),
        ],
    )
}

/// Rebuild tables with changed constraints and set the format version, all
/// in one transaction: either the whole upgrade happens or none of it.
fn rebuild_table(conn: &mut Connection, version: i32, tables: &[(&str, &[(&str, &str)])]) -> Result<()> {
    conn.pragma_update(None, "foreign_keys", false)?;
    let tx = conn.transaction()?;
    // Views name the tables; they are made again afterwards.
    let views: Vec<(String, String)> = tx
        .prepare("SELECT name, sql FROM sqlite_schema WHERE type = 'view'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (name, _) in &views {
        tx.execute_batch(&format!("DROP VIEW \"{name}\""))?;
    }
    for (table, changes) in tables {
        let mut sql: String = tx.query_row(
            "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = ?1",
            [table],
            |r| r.get(0),
        )?;
        for (old, new) in *changes {
            if !sql.contains(old) {
                return Err(RosterError::Invalid(format!(
                    "can't upgrade this collection: table {table} is not as expected"
                )));
            }
            sql = sql.replacen(old, new, 1);
        }
        let temp = format!("{table}_upgrade");
        sql = sql.replacen(
            &format!("CREATE TABLE {table} "),
            &format!("CREATE TABLE {temp} "),
            1,
        );
        let indexes: Vec<String> = tx
            .prepare("SELECT sql FROM sqlite_schema WHERE type IN ('index', 'trigger') AND tbl_name = ?1 AND sql IS NOT NULL")?
            .query_map([table], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        tx.execute_batch(&sql)?;
        tx.execute_batch(&format!(
            "INSERT INTO {temp} SELECT * FROM {table}; DROP TABLE {table}; ALTER TABLE {temp} RENAME TO {table};"
        ))?;
        for index in indexes {
            tx.execute_batch(&index)?;
        }
    }
    for (_, sql) in &views {
        tx.execute_batch(sql)?;
    }
    let broken: i64 = tx.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0))?;
    if broken > 0 {
        return Err(RosterError::Invalid(
            "can't upgrade this collection: broken links between tables".into(),
        ));
    }
    tx.pragma_update(None, "user_version", version)?;
    tx.commit()?;
    Ok(())
}

// --- The collection last opened -----------------------------------------------------------

/// Where the train library remembers the collection it had open, so the
/// designer and controller find the same trains.
fn settings_file() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(PathBuf::from(home).join(".railcraft-trains"))
}

/// The collection the train library had open last.
pub fn last_collection() -> Option<PathBuf> {
    let text = std::fs::read_to_string(settings_file()?).ok()?;
    let path = PathBuf::from(text.trim());
    (!text.trim().is_empty()).then_some(path)
}

pub fn remember_collection(path: &Path) {
    if let Some(f) = settings_file() {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        std::fs::write(f, path.display().to_string()).ok();
    }
}
