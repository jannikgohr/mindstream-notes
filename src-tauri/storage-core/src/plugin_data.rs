//! Data a plugin keeps on a note: its `plugin:<id>` map in the note's Yjs
//! document, which syncs and merges with the note. What `note-data.*` host
//! calls read and write, and the note details' list and Remove. Both hosts
//! run these.
//!
//! A note without a document yet (a Markdown note no editor has opened, a
//! plugin document never saved) holds no data and refuses writes: Rust
//! cannot build the editor's document, and a document holding only plugin
//! data would make a later body-only save refuse.

use std::collections::BTreeMap;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::yrs_doc;

/// Most bytes of keys and JSON values one plugin keeps on one note.
pub const MAX_BYTES: usize = 64 * 1024;
pub const MAX_KEY_BYTES: usize = 512;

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

/// What a plugin call may read about the one note it is about.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Subject {
    pub note_id: String,
    pub editable: bool,
    /// Whether the note has a Yjs document. Without one it holds no data and
    /// takes none.
    pub has_document: bool,
    /// The calling plugin's entries: key to JSON text.
    pub entries: BTreeMap<String, String>,
}

fn state(conn: &Connection, note_id: &str, table: &str) -> AppResult<Option<Vec<u8>>> {
    Ok(conn
        .query_row(
            &format!("SELECT yrs_state FROM {table} WHERE id = ?1"),
            params![note_id],
            |row| row.get::<_, Option<Vec<u8>>>(0),
        )
        .optional()?
        .map(Option::unwrap_or_default))
}

fn editable(conn: &Connection, note_id: &str) -> bool {
    crate::sharing::ensure_note_writable(conn, note_id).is_ok()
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
        has_document: !state.is_empty(),
        entries: yrs_doc::plugin_data(&state, plugin_id),
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WriteOutcome {
    Written,
    /// The note is in the trash or gone.
    Gone,
    NoDocument,
    ReadOnly,
    /// The plugin's data on the note would pass [`MAX_BYTES`].
    TooLarge,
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
    if state.is_empty() {
        return Ok(WriteOutcome::NoDocument);
    }
    if !editable(&tx, note_id) {
        return Ok(WriteOutcome::ReadOnly);
    }
    let mut entries = yrs_doc::plugin_data(&state, plugin_id);
    for (key, value) in writes {
        match value {
            Some(value) => entries.insert(key.clone(), value.clone()),
            None => entries.remove(key),
        };
    }
    if size(&entries) > MAX_BYTES {
        return Ok(WriteOutcome::TooLarge);
    }
    if let Some(next) = yrs_doc::write_plugin_data(&state, plugin_id, writes) {
        save(&tx, note_id, &next)?;
    }
    tx.commit()?;
    Ok(WriteOutcome::Written)
}

/// A synced edit the user did not make in an editor. Bumping `modified`
/// keeps a push in flight from clearing `dirty` over it.
fn save(conn: &Connection, note_id: &str, state: &[u8]) -> AppResult<()> {
    conn.execute(
        "UPDATE notes SET yrs_state = ?2, modified = ?3, dirty = 1 WHERE id = ?1",
        params![note_id, state, crate::time::now_ms()],
    )?;
    Ok(())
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

#[cfg(test)]
mod tests;
