//! Data a plugin keeps on a note: its map in the note's plugin data state
//! (`notes.plugin_data_state`), which syncs and merges with the note. What
//! `note-data.*` host calls read and write, and the note details' list and
//! Remove. Both hosts run these.
//!
//! Every note can hold data, from the moment it is created. Writing it does
//! not change the note's `modified` or `change_seq`: it is no edit of the
//! note, and a plugin must not get `note.changed` for its own write.
//!
//! `note_plugin_data` indexes the values a plugin can search by. [`settle`]
//! derives it for the notes the triggers marked stale; whatever reads it
//! calls that first.

use std::collections::BTreeMap;

use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::yrs_doc;

/// Most bytes of keys and JSON values one plugin keeps on one note.
pub const MAX_BYTES: usize = 64 * 1024;
pub const MAX_KEY_BYTES: usize = 512;
/// Longest string value the index holds.
pub const MAX_INDEXED_STRING_BYTES: usize = 255;

pub fn size(entries: &BTreeMap<String, String>) -> usize {
    entries
        .iter()
        .map(|(key, value)| key.len() + value.len())
        .sum()
}

/// Why a key or value is refused, as the hosts word it.
pub fn check_entry(key: &str, value: Option<&str>) -> Result<(), String> {
    if key.is_empty() || key.len() > MAX_KEY_BYTES {
        return Err(format!("a key must be 1 to {MAX_KEY_BYTES} bytes"));
    }
    if let Some(value) = value {
        if serde_json::from_str::<serde_json::Value>(value).is_err() {
            return Err(format!("the value for '{key}' is not JSON"));
        }
    }
    Ok(())
}

/// A JSON value as the index stores it: a string of up to
/// [`MAX_INDEXED_STRING_BYTES`] as text, a number as an integer or a real.
/// Anything else is not indexed.
pub fn indexed(json: &str) -> Option<Value> {
    match serde_json::from_str(json).ok()? {
        serde_json::Value::String(s) if s.len() <= MAX_INDEXED_STRING_BYTES => Some(Value::Text(s)),
        serde_json::Value::Number(n) => Some(match n.as_i64() {
            Some(i) => Value::Integer(i),
            None => Value::Real(n.as_f64()?),
        }),
        _ => None,
    }
}

/// What the calling plugin's call may read about the one note it is about.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Subject {
    pub note_id: String,
    pub editable: bool,
    /// The calling plugin's entries: key to JSON text.
    pub entries: BTreeMap<String, String>,
}

/// One plugin's data for a note being created.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Initial {
    pub plugin_id: String,
    /// Key to JSON text.
    pub entries: BTreeMap<String, String>,
}

/// The plugin data state a note is created with, after the checks a write
/// makes.
pub fn initial_state(initial: &Initial) -> AppResult<Vec<u8>> {
    for (key, value) in &initial.entries {
        check_entry(key, Some(value)).map_err(AppError::InvalidArg)?;
    }
    if size(&initial.entries) > MAX_BYTES {
        return Err(AppError::InvalidArg(format!(
            "plugin data passes {MAX_BYTES} bytes"
        )));
    }
    let writes: Vec<_> = initial
        .entries
        .iter()
        .map(|(key, value)| (key.clone(), Some(value.clone())))
        .collect();
    Ok(yrs_doc::write_plugin_data(&[], &initial.plugin_id, &writes).unwrap_or_default())
}

/// The note's plugin data state, empty for none, or `None` when `table`
/// has no such note.
fn state(conn: &Connection, note_id: &str, table: &str) -> AppResult<Option<Vec<u8>>> {
    Ok(conn
        .query_row(
            &format!("SELECT plugin_data_state FROM {table} WHERE id = ?1"),
            params![note_id],
            |row| row.get::<_, Option<Vec<u8>>>(0),
        )
        .optional()?
        .map(Option::unwrap_or_default))
}

/// Whether this app may write what plugins keep on the note: its share and
/// its version allow it.
pub(crate) fn editable(conn: &Connection, note_id: &str) -> bool {
    crate::sharing::ensure_note_writable(conn, note_id).is_ok()
        && crate::note_schema::content_writable(conn, note_id).unwrap_or(false)
}

/// The snapshot behind `note-data.*` for one call, or `None` when the note
/// is not outside the trash.
pub fn subject(conn: &Connection, plugin_id: &str, note_id: &str) -> AppResult<Option<Subject>> {
    let Some(state) = state(conn, note_id, "active_notes")? else {
        return Ok(None);
    };
    Ok(Some(Subject {
        note_id: note_id.into(),
        editable: editable(conn, note_id),
        entries: yrs_doc::plugin_data(&state, plugin_id),
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WriteOutcome {
    Written,
    /// The note is in the trash or gone.
    Gone,
    ReadOnly,
    /// The plugin's data on the note would pass [`MAX_BYTES`] and grow.
    TooLarge,
}

/// Whether a local write may leave a plugin's data at `after` bytes. Data
/// past the cap, which a merge can make, may still shrink.
pub fn fits(before: usize, after: usize) -> bool {
    after <= MAX_BYTES || after <= before
}

/// Applies a call's writes (`None` deletes a key) in one transaction that
/// checks the size against the data as it is now. Nothing is written unless
/// all of it fits.
pub fn write(
    conn: &mut Connection,
    plugin_id: &str,
    note_id: &str,
    writes: &[(String, Option<String>)],
) -> AppResult<WriteOutcome> {
    for (key, value) in writes {
        check_entry(key, value.as_deref()).map_err(AppError::InvalidArg)?;
    }
    let tx = conn.transaction()?;
    let Some(state) = state(&tx, note_id, "active_notes")? else {
        return Ok(WriteOutcome::Gone);
    };
    if !editable(&tx, note_id) {
        return Ok(WriteOutcome::ReadOnly);
    }
    let mut entries = yrs_doc::plugin_data(&state, plugin_id);
    let before = size(&entries);
    for (key, value) in writes {
        match value {
            Some(value) => entries.insert(key.clone(), value.clone()),
            None => entries.remove(key),
        };
    }
    if !fits(before, size(&entries)) {
        return Ok(WriteOutcome::TooLarge);
    }
    if let Some(next) = yrs_doc::write_plugin_data(&state, plugin_id, writes) {
        save(&tx, note_id, &next)?;
    }
    tx.commit()?;
    Ok(WriteOutcome::Written)
}

/// A synced edit (`notes_rev` counts it) that leaves `modified` and
/// `change_seq` alone. On a row with nothing else to push it marks the `rev`
/// it leaves as `data_rev`.
fn save(conn: &Connection, note_id: &str, state: &[u8]) -> AppResult<()> {
    conn.execute(
        "UPDATE notes SET plugin_data_state = ?2,
                data_rev = CASE WHEN plugin_data_state IS NOT ?2
                                     AND (rev = pushed_rev OR rev = data_rev)
                                THEN rev + 1 ELSE data_rev END
          WHERE id = ?1",
        params![note_id, state],
    )?;
    settle(conn)
}

/// Two plugin data states merged, as a pull or a push retry does. Empty
/// when both are.
pub fn merge(local: &[u8], remote: &[u8]) -> Vec<u8> {
    match (local.is_empty(), remote.is_empty()) {
        (true, _) => remote.to_vec(),
        (_, true) => local.to_vec(),
        _ => yrs_doc::merge_remote(local, remote),
    }
}

/// Whether two plugin data states hold the same entries for every plugin.
pub fn same_entries(a: &[u8], b: &[u8]) -> bool {
    let all = |state: &[u8]| -> Vec<(String, BTreeMap<String, String>)> {
        yrs_doc::plugin_data_owners(state)
            .into_iter()
            .map(|plugin_id| {
                let entries = yrs_doc::plugin_data(state, &plugin_id);
                (plugin_id, entries)
            })
            .collect()
    };
    all(a) == all(b)
}

/// One plugin's data on a note, for the note details.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Carried {
    pub plugin_id: String,
    pub keys: u32,
    pub bytes: u32,
}

/// Every plugin's data on the note, installed or not, trash included.
pub fn carried(conn: &Connection, note_id: &str) -> AppResult<Vec<Carried>> {
    let state = state(conn, note_id, "notes")?.unwrap_or_default();
    Ok(yrs_doc::plugin_data_owners(&state)
        .into_iter()
        .map(|plugin_id| {
            let entries = yrs_doc::plugin_data(&state, &plugin_id);
            Carried {
                keys: entries.len() as u32,
                bytes: size(&entries) as u32,
                plugin_id,
            }
        })
        .collect())
}

/// Deletes every key the plugin keeps on the note, as a synced edit.
pub fn remove(conn: &mut Connection, note_id: &str, plugin_id: &str) -> AppResult<()> {
    crate::sharing::ensure_note_writable(conn, note_id)?;
    let tx = conn.transaction()?;
    let state = state(&tx, note_id, "notes")?.unwrap_or_default();
    let keys: Vec<_> = yrs_doc::plugin_data(&state, plugin_id)
        .into_keys()
        .map(|key| (key, None))
        .collect();
    if let Some(next) = yrs_doc::write_plugin_data(&state, plugin_id, &keys) {
        save(&tx, note_id, &next)?;
    }
    tx.commit()?;
    Ok(())
}

/// Notes `n` in the vault or in a folder this account shared: leaves out
/// folders other accounts shared with it.
const OWN_SPACE: &str = "(n.space_id = 'vault'
     OR n.space_id IN (SELECT id FROM spaces WHERE shared_by_me = 1))";

/// The note outside the trash whose value under `key` is `json`, for
/// `openOrCreateNote` with `match`. Of several, the one created first, then
/// the lowest id. Searches what [`index`] does.
pub fn lookup(
    conn: &Connection,
    plugin_id: &str,
    key: &str,
    json: &str,
) -> AppResult<Option<String>> {
    let Some(value) = indexed(json) else {
        return Err(AppError::InvalidArg(format!(
            "a value to match must be a JSON number or a string of at most \
             {MAX_INDEXED_STRING_BYTES} bytes"
        )));
    };
    settle(conn)?;
    Ok(conn
        .query_row(
            &format!(
                "SELECT d.note_id FROM note_plugin_data d
                   JOIN active_notes n ON n.id = d.note_id
                  WHERE d.plugin_id = ?1 AND d.key = ?2 AND d.value = ?3 AND {OWN_SPACE}
                  ORDER BY n.created, n.id
                  LIMIT 1"
            ),
            params![plugin_id, key, value],
            |row| row.get(0),
        )
        .optional()?)
}

/// One indexed value of a plugin's data, for `note-data.find`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Indexed {
    pub note_id: String,
    pub key: String,
    /// The value as JSON: a string or a number.
    pub json: String,
}

/// Every indexed value the plugin keeps on notes outside the trash, ordered
/// by key, value and note, as `note-data.find` answers from them. Notes in
/// a folder another account shared with this one are left out: their data
/// is that account's.
pub fn index(conn: &Connection, plugin_id: &str) -> AppResult<Vec<Indexed>> {
    settle(conn)?;
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT d.note_id, d.key, d.value FROM note_plugin_data d
           JOIN active_notes n ON n.id = d.note_id
          WHERE d.plugin_id = ?1 AND {OWN_SPACE}
          ORDER BY d.key, d.value, d.note_id"
    ))?;
    let rows = stmt.query_map(params![plugin_id], |row| {
        let json = match row.get::<_, Value>(2)? {
            Value::Integer(i) => i.to_string(),
            Value::Real(f) => serde_json::Number::from_f64(f)
                .map(|n| n.to_string())
                .unwrap_or_default(),
            Value::Text(s) => serde_json::Value::String(s).to_string(),
            _ => String::new(),
        };
        Ok(Indexed {
            note_id: row.get(0)?,
            key: row.get(1)?,
            json,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Derives `note_plugin_data` again for every note marked stale, and clears
/// the marks. Cheap when nothing is marked.
pub fn settle(conn: &Connection) -> AppResult<()> {
    let stale: Vec<String> = conn
        .prepare_cached("SELECT note_id FROM note_plugin_data_stale")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    if stale.is_empty() {
        return Ok(());
    }
    if conn.is_autocommit() {
        let tx = conn.unchecked_transaction()?;
        derive(&tx, &stale)?;
        tx.commit()?;
        return Ok(());
    }
    derive(conn, &stale)
}

fn derive(conn: &Connection, notes: &[String]) -> AppResult<()> {
    let mut insert = conn.prepare_cached(
        "INSERT INTO note_plugin_data(note_id, plugin_id, key, value) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for note_id in notes {
        conn.execute(
            "DELETE FROM note_plugin_data WHERE note_id = ?1",
            params![note_id],
        )?;
        let state = state(conn, note_id, "notes")?.unwrap_or_default();
        for plugin_id in yrs_doc::plugin_data_owners(&state) {
            for (key, json) in yrs_doc::plugin_data(&state, &plugin_id) {
                if let Some(value) = indexed(&json) {
                    insert.execute(params![note_id, plugin_id, key, value])?;
                }
            }
        }
        conn.execute(
            "DELETE FROM note_plugin_data_stale WHERE note_id = ?1",
            params![note_id],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
