//! Reusable signature library.
//!
//! A signature is a drawn snapshot the user can re-apply to any PDF note.
//! They're user-global (not tied to a note), so they live in their own
//! table rather than inside a note's Yjs state. It syncs like `assets`, its
//! items kept in `sync_items` under the vault, and the sync engine (sync/mod.rs) pushes/pulls each row as its own item in a
//! `mindstream.signatures` Etebase collection — so the library follows the
//! user across devices instead of being stranded in one browser's
//! localStorage.
//!
//! The `data` column is opaque JSON owned by the frontend
//! (`PdfSignatureSnapshot` minus its `id`): `{ width, height, strokes[] }`.
//! Keeping it opaque here means the stroke shape can evolve without a DB
//! migration.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignatureRecord {
    pub id: String,
    /// Opaque JSON: `{ width, height, strokes[] }`. The frontend parses
    /// this and re-attaches `id` to rebuild a `PdfSignatureSnapshot`.
    pub data: String,
    pub created: String,
    pub modified: String,
    /// True while the signature has an item on the server. Mirrors
    /// the same field on `AssetSummary` / `NoteSummary`.
    pub pushed: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SaveSignature {
    pub id: String,
    pub data: String,
}

pub fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<SignatureRecord> {
    Ok(SignatureRecord {
        id: row.get("id")?,
        data: row.get("data")?,
        created: crate::time::column(row, "created")?,
        modified: crate::time::column(row, "modified")?,
        pushed: row.get("pushed")?,
    })
}

pub fn list(conn: &Connection) -> AppResult<Vec<SignatureRecord>> {
    let mut stmt = conn.prepare(
        "SELECT id, data, created, modified,
                EXISTS(SELECT 1 FROM sync_items s
                        WHERE s.kind = 'signature' AND s.row_id = signatures.id
                          AND s.state = 'live') AS pushed
         FROM signatures ORDER BY created",
    )?;
    let rows = stmt.query_map([], row_to_record)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn load(conn: &Connection, id: &str) -> AppResult<SignatureRecord> {
    let mut stmt = conn.prepare(
        "SELECT id, data, created, modified,
                EXISTS(SELECT 1 FROM sync_items s
                        WHERE s.kind = 'signature' AND s.row_id = signatures.id
                          AND s.state = 'live') AS pushed
         FROM signatures WHERE id = ?1",
    )?;
    stmt.query_row(params![id], row_to_record)
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("signature {id}")))
}

/// Insert a new signature or replace an existing one's geometry. Either way
/// the next sync pushes it. `created` is set on
/// first insert and preserved on update.
pub fn upsert(conn: &Connection, input: SaveSignature) -> AppResult<SignatureRecord> {
    let now = crate::time::now_ms();
    conn.execute(
        "INSERT INTO signatures(id, data, created, modified)
         VALUES (?1, ?2, ?3, ?3)
         ON CONFLICT(id) DO UPDATE SET
             data     = excluded.data,
             modified = excluded.modified",
        params![input.id, input.data, now],
    )?;
    load(conn, &input.id)
}

/// Delete a signature and, if it had been pushed, queue a tombstone so the
/// remote item is removed on the next sync. Idempotent — deleting an
/// unknown id is a no-op.
pub fn delete(conn: &Connection, id: &str) -> AppResult<()> {
    crate::sync_items::retire(conn, "signature", id)?;
    conn.execute("DELETE FROM signatures WHERE id = ?1", params![id])?;
    Ok(())
}

// ---------- Tauri commands ----------
