//! Brings the content of a database from Mindstream 0.4 into the fresh one
//! that replaced it, once, on the first open of 0.5.
//!
//! Whoever sets the old file aside creates the fresh database with
//! [`mark_pending`] before the old one moves, so a crash at any point leaves
//! either the old file in place or a fresh database that still names it. The
//! import runs in one transaction that also clears the mark, so it happens
//! exactly once and only for the file this database was made to replace.
//!
//! Ids are kept, so two devices that synced before link their rows to the
//! same server items instead of uploading each one twice. Editor documents
//! are kept byte for byte and never rebuilt from Markdown: two documents
//! built apart merge into doubled text.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::moves::MoveKey;

/// The schema of v0.4.0.
pub const OLDEST_VERSION: u32 = 35;
/// The last schema before the 0.5 baseline.
pub const NEWEST_VERSION: u32 = 41;

const OLD_TRASH: &str = "trash";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Outcome {
    Imported {
        source: String,
        notes: usize,
        folders: usize,
        attachments: usize,
        /// The names of folders that were shared, by this account or with
        /// it, and are private copies now.
        shared_folders: Vec<String>,
    },
    /// Written before v0.4.0. The file is left as it is and not tried again.
    TooOld { source: String, version: u32 },
    Failed {
        source: String,
        message: String,
        /// Whether the next start tries again. It does unless the file is
        /// gone.
        retry: bool,
    },
}

impl Outcome {
    /// The same outcome with the old file named as `name` says.
    pub fn with_source(self, name: impl FnOnce(&str) -> String) -> Self {
        match self {
            Self::Imported {
                source,
                notes,
                folders,
                attachments,
                shared_folders,
            } => Self::Imported {
                source: name(&source),
                notes,
                folders,
                attachments,
                shared_folders,
            },
            Self::TooOld { source, version } => Self::TooOld {
                source: name(&source),
                version,
            },
            Self::Failed {
                source,
                message,
                retry,
            } => Self::Failed {
                source: name(&source),
                message,
                retry,
            },
        }
    }
}

/// Create the mark in a fresh database, naming the file it replaces.
pub fn mark_pending(conn: &Connection, source: &str) -> AppResult<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS old_vault_import (
             id     INTEGER PRIMARY KEY CHECK (id = 1),
             source TEXT NOT NULL
         ) STRICT;",
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO old_vault_import (id, source) VALUES (1, ?1)",
        [source],
    )?;
    Ok(())
}

/// The file an import still has to bring in, if any.
pub fn pending(conn: &Connection) -> AppResult<Option<String>> {
    let table: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'old_vault_import')",
        [],
        |r| r.get(0),
    )?;
    if !table {
        return Ok(None);
    }
    Ok(conn
        .query_row("SELECT source FROM old_vault_import", [], |r| r.get(0))
        .optional()?)
}

fn clear_pending(conn: &Connection) -> AppResult<()> {
    conn.execute_batch("DROP TABLE IF EXISTS old_vault_import")?;
    Ok(())
}

/// Import the file this database is waiting for, if it waits for one.
/// `open` opens that file, by the name [`mark_pending`] was given, read only.
///
/// Remove after 0.5.x, with its callers, the import screen and its docs.
pub fn run(
    conn: &mut Connection,
    open: impl FnOnce(&str) -> AppResult<Connection>,
) -> AppResult<Option<Outcome>> {
    let Some(source) = pending(conn)? else {
        return Ok(None);
    };
    let old = match open(&source) {
        Ok(old) => old,
        Err(err) => {
            let gone = matches!(err, AppError::NotFound(_));
            if gone {
                clear_pending(conn)?;
            }
            return Ok(Some(Outcome::Failed {
                message: err.to_string(),
                source,
                retry: !gone,
            }));
        }
    };
    let version: u32 = old.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < OLDEST_VERSION {
        clear_pending(conn)?;
        return Ok(Some(Outcome::TooOld { source, version }));
    }
    let outcome = if version > NEWEST_VERSION {
        Err(AppError::InvalidArg(format!(
            "the old database has schema {version}, which no 0.4 release wrote"
        )))
    } else {
        import(conn, &old, &source)
    };
    Ok(Some(outcome.unwrap_or_else(|err| {
        log::error!("[old-vault] import of {source} failed: {err}");
        Outcome::Failed {
            message: err.to_string(),
            source,
            retry: true,
        }
    })))
}

struct Folder {
    id: String,
    parent: Option<String>,
    name: String,
    position: i64,
    created: i64,
    modified: i64,
    trashed_at: Option<i64>,
    trashed_from: Option<String>,
    shared: bool,
}

fn import(conn: &mut Connection, old: &Connection, source: &str) -> AppResult<Outcome> {
    let tx = conn.transaction()?;
    // Folders arrive in any order and may name a parent that comes later.
    tx.pragma_update(None, "defer_foreign_keys", true)?;
    let now = crate::time::now_ms();

    let mut folders = old
        .prepare(
            "SELECT id, parent_collection_id, name, position, created, modified, trashed_at,
                    trashed_from, share_id IS NOT NULL
             FROM collections WHERE id != ?1 ORDER BY rowid",
        )?
        .query_map([OLD_TRASH], |r| {
            Ok(Folder {
                id: r.get(0)?,
                parent: r.get(1)?,
                name: r.get(2)?,
                position: r.get(3)?,
                created: time(r.get(4)?).unwrap_or(now),
                modified: time(r.get(5)?).unwrap_or(now),
                trashed_at: r.get::<_, Option<String>>(6)?.and_then(time),
                trashed_from: r.get(7)?,
                shared: r.get(8)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let folder_ids: HashSet<String> = folders.iter().map(|f| f.id.clone()).collect();
    // A row in the old trash folder goes back where it was trashed from and
    // is flagged; one whose folder is gone goes to the top of the vault.
    let place = |parent: Option<String>,
                 trashed_from: Option<String>,
                 trashed_at: Option<i64>,
                 modified: i64|
     -> (Option<String>, Option<i64>) {
        if parent.as_deref() == Some(OLD_TRASH) {
            let back = trashed_from.filter(|id| folder_ids.contains(id));
            (back, Some(trashed_at.unwrap_or(modified)))
        } else {
            (parent.filter(|id| folder_ids.contains(id)), None)
        }
    };
    for folder in &mut folders {
        let (parent, trashed_at) = place(
            folder.parent.take(),
            folder.trashed_from.take(),
            folder.trashed_at,
            folder.modified,
        );
        folder.parent = parent;
        folder.trashed_at = trashed_at;
    }
    break_cycles(&mut folders);

    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS old_vault_rows (
             kind   TEXT NOT NULL,
             row_id TEXT NOT NULL,
             PRIMARY KEY (kind, row_id)
         ) STRICT;",
    )?;
    let list = |kind: &str, id: &str| -> rusqlite::Result<usize> {
        tx.execute(
            "INSERT OR IGNORE INTO old_vault_rows (kind, row_id) VALUES (?1, ?2)",
            [kind, id],
        )
    };
    // The name and place each row came with, for its first meeting with
    // the server's version (`kept_at_meeting`). Removed with `old_vault_rows`.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS old_vault_baseline (
             kind       TEXT NOT NULL,
             row_id     TEXT NOT NULL,
             name       TEXT NOT NULL,
             parent     TEXT,
             position   INTEGER NOT NULL,
             trashed_at INTEGER,
             modified   INTEGER NOT NULL,
             PRIMARY KEY (kind, row_id)
         ) STRICT;",
    )?;
    let mut baseline = tx.prepare(
        "INSERT OR REPLACE INTO old_vault_baseline
                (kind, row_id, name, parent, position, trashed_at, modified)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    let shared_root = shared_roots(&folders);
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS old_vault_shared (
             kind    TEXT NOT NULL,
             row_id  TEXT NOT NULL,
             root_id TEXT NOT NULL,
             space   TEXT,
             PRIMARY KEY (kind, row_id)
         ) STRICT;",
    )?;
    let mut mark_shared = tx.prepare(
        "INSERT OR IGNORE INTO old_vault_shared (kind, row_id, root_id) VALUES (?1, ?2, ?3)",
    )?;

    let mut shared_folders = Vec::new();
    let mut folder_count = 0;
    for folder in &folders {
        if folder.shared {
            shared_folders.push(folder.name.clone());
        }
        let inserted = tx.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created,
                                      modified, trashed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (id) DO NOTHING",
            params![
                folder.id,
                folder.parent,
                folder.name,
                folder.position,
                folder.created,
                folder.modified,
                folder.trashed_at
            ],
        )?;
        if inserted > 0 {
            list("folder", &folder.id)?;
            baseline.execute(params![
                "folder",
                folder.id,
                folder.name,
                folder.parent,
                folder.position,
                folder.trashed_at,
                folder.modified
            ])?;
        }
        folder_count += inserted;
        if let (1, Some(root)) = (inserted, shared_root.get(&folder.id)) {
            mark_shared.execute(params!["folder", folder.id, root])?;
        }
    }

    let notes = crate::import::writer::index_search_after(&tx, || {
        let mut read = old.prepare(
            "SELECT id, parent_collection_id, title, body, position, created, modified,
                    trashed_at, trashed_from, favourite, note_kind, yrs_state, tags_state,
                    pdf_text, pdf_text_signature
             FROM notes ORDER BY rowid",
        )?;
        let mut rows = read.query([])?;
        let mut insert = tx.prepare(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created,
                                modified, trashed_at, note_kind, yrs_state,
                                tags_state, pdf_text, pdf_text_signature)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT (id) DO NOTHING",
        )?;
        let mut tag = tx.prepare("INSERT INTO note_tags (note_id, tag) VALUES (?1, ?2)")?;
        let mut favourite =
            tx.prepare("INSERT OR IGNORE INTO favourites (id, created) VALUES (?1, ?2)")?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS old_vault_body_only (
                 note_id TEXT PRIMARY KEY REFERENCES notes (id) ON DELETE CASCADE,
                 copy_rev INTEGER
             ) STRICT;",
        )?;
        let mut tags = old.prepare("SELECT tag FROM note_tags WHERE note_id = ?1")?;
        let mut count = 0;
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            let created = time(r.get(5)?).unwrap_or(now);
            let modified = time(r.get(6)?).unwrap_or(created);
            let (parent, trashed_at) = place(
                r.get(1)?,
                r.get(8)?,
                r.get::<_, Option<String>>(7)?.and_then(time),
                modified,
            );
            let kind: String = r.get(10)?;
            let title: String = r.get(2)?;
            let position: i64 = r.get(4)?;
            // A Markdown note's old plain-text document is no editor document,
            // and neither device may build one: the editor seeds it from the
            // body on first open, the same way on every device. The bytes say
            // which it is: 0.4 stamped `payload_schema` 2 on every push.
            let state = r
                .get::<_, Option<Vec<u8>>>(11)?
                .filter(|state| !state.is_empty())
                .filter(|state| kind != "markdown" || crate::yrs_doc::has_editor_content(state));
            let body_only = kind == "markdown" && state.is_none();
            let inserted = insert.execute(params![
                id,
                parent,
                title,
                r.get::<_, String>(3)?,
                position,
                created,
                modified,
                trashed_at,
                kind,
                state,
                r.get::<_, Option<Vec<u8>>>(12)?,
                r.get::<_, Option<String>>(13)?,
                r.get::<_, Option<String>>(14)?,
            ])?;
            if inserted == 0 {
                continue;
            }
            count += 1;
            list("note", &id)?;
            baseline.execute(params![
                "note", id, title, parent, position, trashed_at, modified
            ])?;
            if let Some(root) = parent.as_ref().and_then(|p| shared_root.get(p)) {
                mark_shared.execute(params!["note", id, root])?;
            }
            if body_only {
                mark_body_only(&tx, &id, None)?;
            }
            if r.get::<_, i64>(9)? != 0 {
                favourite.execute(params![id, now])?;
            }
            for name in tags.query_map([&id], |r| r.get::<_, String>(0))? {
                tag.execute(params![id, name?])?;
            }
        }
        Ok(count)
    })?;

    let mut attachments = 0;
    {
        let mut read = old.prepare(
            "SELECT id, owning_note_id, mime_type, bytes, size, created, modified
             FROM assets ORDER BY rowid",
        )?;
        let mut rows = read.query([])?;
        let mut insert = tx.prepare(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, content_hash,
                                 created, modified)
             VALUES (?1, (SELECT id FROM notes WHERE id = ?2), ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (space_id, id) DO NOTHING",
        )?;
        while let Some(r) = rows.next()? {
            let bytes: Vec<u8> = r.get(3)?;
            // 0.4 left the hash empty on rows its backfill had not reached.
            let hash = crate::asset_hash::content_hash(&bytes);
            let created = time(r.get(5)?).unwrap_or(now);
            let id: String = r.get(0)?;
            let inserted = insert.execute(params![
                id,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
                bytes,
                r.get::<_, i64>(4)?,
                hash,
                created,
                time(r.get(6)?).unwrap_or(created),
            ])?;
            if inserted > 0 {
                list("asset", &id)?;
            }
            attachments += inserted;
        }
    }
    {
        let mut read = old.prepare("SELECT asset_id, note_id FROM asset_refs")?;
        let mut rows = read.query([])?;
        let mut insert = tx.prepare(
            "INSERT OR IGNORE INTO asset_refs (asset_id, note_id)
             SELECT ?1, ?2
             WHERE EXISTS (SELECT 1 FROM assets WHERE space_id = 'vault' AND id = ?1)
               AND EXISTS (SELECT 1 FROM notes WHERE id = ?2)",
        )?;
        while let Some(r) = rows.next()? {
            insert.execute(params![r.get::<_, String>(0)?, r.get::<_, String>(1)?])?;
        }
        // 0.4 kept an attachment another note still showed when its owner was
        // purged. This version uploads only owned attachments.
        tx.execute(
            "UPDATE assets SET owning_note_id =
                 (SELECT MIN(note_id) FROM asset_refs WHERE asset_id = assets.id)
             WHERE owning_note_id IS NULL",
            [],
        )?;
    }
    {
        let mut read = old
            .prepare("SELECT asset_id, page_index, extraction_version, text FROM pdf_page_text")?;
        let mut rows = read.query([])?;
        let mut insert = tx.prepare(
            "INSERT OR IGNORE INTO pdf_page_text
                    (space_id, asset_id, page_index, extraction_version, text)
             SELECT 'vault', ?1, ?2, ?3, ?4
              WHERE EXISTS (SELECT 1 FROM assets WHERE space_id = 'vault' AND id = ?1)",
        )?;
        while let Some(r) = rows.next()? {
            insert.execute(params![
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?
            ])?;
        }
    }
    {
        let mut read = old.prepare("SELECT id, data, created, modified FROM signatures")?;
        let mut rows = read.query([])?;
        let mut insert = tx.prepare(
            "INSERT INTO signatures (id, data, created, modified) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO NOTHING",
        )?;
        while let Some(r) = rows.next()? {
            let created = time(r.get(2)?).unwrap_or(now);
            let id: String = r.get(0)?;
            let inserted = insert.execute(params![
                id,
                r.get::<_, String>(1)?,
                created,
                time(r.get(3)?).unwrap_or(created),
            ])?;
            if inserted > 0 {
                list("signature", &id)?;
            }
        }
    }

    drop(mark_shared);
    drop(baseline);
    clear_pending(&tx)?;
    tx.commit()?;
    log::info!(
        "[old-vault] imported {notes} notes, {folder_count} folders and {attachments} attachments from {source}"
    );
    Ok(Outcome::Imported {
        source: source.to_string(),
        notes,
        folders: folder_count,
        attachments,
        shared_folders,
    })
}

/// Of the rows `ids` of `kind` (`note`, `folder`, `asset`, `signature`),
/// the ones this import brought over that have not met a server item yet.
/// Their first upload goes under a uid every device that imported them
/// derives the same, so two devices that import one vault and sync at once
/// make one item of each, not two.
pub fn first_uploads(conn: &Connection, kind: &str, ids: &[&str]) -> AppResult<HashSet<String>> {
    if ids.is_empty() || !table_exists(conn, "old_vault_rows")? {
        return Ok(HashSet::new());
    }
    let mut stmt = conn.prepare("SELECT 1 FROM old_vault_rows WHERE kind = ?1 AND row_id = ?2")?;
    let mut listed = HashSet::new();
    for id in ids {
        if stmt.exists([kind, id])? {
            listed.insert(id.to_string());
        }
    }
    Ok(listed)
}

/// Whether the row `row_id` of `kind` is one this import brought over that
/// has not met a server item yet, see [`first_uploads`].
pub fn unmet(conn: &Connection, kind: &str, row_id: &str) -> AppResult<bool> {
    Ok(first_uploads(conn, kind, &[row_id])?.contains(row_id))
}

/// The row `row_id` of `kind` met a server item: it goes up as any row.
pub fn met_server(conn: &Connection, kind: &str, row_id: &str) -> AppResult<()> {
    for table in ["old_vault_rows", "old_vault_baseline"] {
        if table_exists(conn, table)? {
            conn.execute(
                &format!("DELETE FROM {table} WHERE kind = ?1 AND row_id = ?2"),
                [kind, row_id],
            )?;
        }
    }
    Ok(())
}

/// Where a note or folder is: its folder, its place in it, and whether it
/// is in the trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub parent: Option<String>,
    pub position: i64,
    pub trashed_at: Option<i64>,
}

/// A version of a note's or folder's name and place, and when it last
/// changed.
#[derive(Debug, Clone)]
pub struct Version<'a> {
    pub name: &'a str,
    pub place: Place,
    pub modified: i64,
    pub order: MoveKey,
}

/// The name and place the import gave a row, and its time then.
#[derive(Debug, Clone)]
pub struct Baseline {
    pub name: String,
    pub place: Place,
    pub modified: i64,
}

/// The [`Baseline`] of the row `row_id` of `kind` (`note` or `folder`),
/// while it has not met a server item. `None` for a database imported by a
/// 0.5 build that kept none.
pub fn baseline(conn: &Connection, kind: &str, row_id: &str) -> AppResult<Option<Baseline>> {
    if !table_exists(conn, "old_vault_baseline")? {
        return Ok(None);
    }
    Ok(conn
        .query_row(
            "SELECT name, parent, position, trashed_at, modified FROM old_vault_baseline
              WHERE kind = ?1 AND row_id = ?2",
            [kind, row_id],
            |r| {
                Ok(Baseline {
                    name: r.get(0)?,
                    place: Place {
                        parent: r.get(1)?,
                        position: r.get(2)?,
                        trashed_at: r.get(3)?,
                    },
                    modified: r.get(4)?,
                })
            },
        )
        .optional()?)
}

/// What of this device's version of a row stays at its first meeting with
/// the server's: the fields it holds a value for that differs from the
/// server's and wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept {
    pub name: bool,
    pub place: bool,
}

impl Kept {
    pub fn any(&self) -> bool {
        self.name || self.place
    }
}

/// [`Kept`] for a row the import gave `base`, at its first meeting with the
/// server's version `remote` of it.
///
/// A side changed a field when it differs from `base`. What only the server
/// changed is taken, what only this device changed is kept. Where the two
/// devices imported different values, the server's is a later version only
/// when it changed after `base` did, or moved since the import. Where both
/// changed a field, the later change wins: the later move for the place, the
/// later `modified` for the name.
pub fn kept_at_meeting(base: &Baseline, local: &Version<'_>, remote: &Version<'_>) -> Kept {
    let take = |local_changed: bool, remote_changed: bool, remote_later: bool, moved: bool| {
        remote_changed
            && if local_changed {
                remote_later
            } else {
                moved || remote.modified > base.modified
            }
    };
    let take_name = take(
        local.name != base.name,
        remote.name != base.name,
        remote.modified > local.modified,
        false,
    );
    // A move key later than this device's is a move made since the import.
    let moved = remote.order.is_later_than(&local.order);
    let take_place = take(
        local.place != base.place,
        remote.place != base.place,
        moved || (!local.order.is_later_than(&remote.order) && remote.modified > local.modified),
        moved,
    );
    Kept {
        name: !take_name && local.name != remote.name,
        place: !take_place && local.place != remote.place,
    }
}

fn table_exists(conn: &Connection, name: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1)",
        [name],
        |r| r.get(0),
    )?)
}

/// List `note_id` for [`first_meeting`]. The import lists its body-only
/// notes, and the sync the conflict copies it makes of them, with the copy's
/// `rev` as it was made.
pub fn mark_body_only(conn: &Connection, note_id: &str, copy_rev: Option<i64>) -> AppResult<()> {
    conn.execute(
        "INSERT OR IGNORE INTO old_vault_body_only (note_id, copy_rev) VALUES (?1, ?2)",
        rusqlite::params![note_id, copy_rev],
    )?;
    Ok(())
}

/// Each folder inside a folder shared under 0.4, itself included, and the
/// nearest such folder above it.
fn shared_roots(folders: &[Folder]) -> HashMap<String, String> {
    let by_id: HashMap<&str, &Folder> = folders.iter().map(|f| (f.id.as_str(), f)).collect();
    let mut roots = HashMap::new();
    for folder in folders {
        let mut at = Some(folder);
        let mut steps = 0;
        while let Some(f) = at.filter(|_| steps <= folders.len()) {
            if f.shared {
                roots.insert(folder.id.clone(), f.id.clone());
                break;
            }
            at = f.parent.as_deref().and_then(|p| by_id.get(p).copied());
            steps += 1;
        }
    }
    roots
}

// A folder shared under 0.4 comes over as a private copy on the owner's
// device and on every member's, under the same ids. When the owner shares it
// again, [`reshared`] lets a member's sync turn the copy into the shared
// folder. Everything below goes with the import after 0.5.x.

fn shared_table(conn: &Connection) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema
                         WHERE type = 'table' AND name = 'old_vault_shared')",
        [],
        |r| r.get(0),
    )?)
}

/// The shared folder `space` names `root_id` as its top. If the import
/// brought that folder from a share and no other shared folder came for it
/// first, its rows may go to `space`.
pub fn share_met(conn: &Connection, space: &str, root_id: &str) -> AppResult<()> {
    if !shared_table(conn)? {
        return Ok(());
    }
    conn.execute(
        "UPDATE old_vault_shared SET space = ?1
          WHERE root_id = ?2
            AND NOT EXISTS (SELECT 1 FROM old_vault_shared
                             WHERE root_id = ?2 AND space IS NOT NULL)",
        params![space, root_id],
    )?;
    Ok(())
}

/// The folders above the row `id` of `table`, and the row itself when it
/// is a folder, by the place it has now.
fn tree_sql(table: &str) -> String {
    let start = if table == "notes" {
        "SELECT parent_collection_id, 0 FROM notes WHERE id = ?1"
    } else {
        "SELECT id, 0 FROM collections WHERE id = ?1"
    };
    format!(
        "WITH RECURSIVE above(id, depth) AS (
             {start}
             UNION ALL
             SELECT c.parent_collection_id, a.depth + 1 FROM collections c
               JOIN above a ON c.id = a.id
              WHERE c.parent_collection_id IS NOT NULL AND a.depth < 10000
         )"
    )
}

/// Whether the shared folder `space` may take the row `id` of `table`
/// (`notes` or `collections`) from the vault: the import brought the row
/// from the folder that [`share_met`] gave to `space`, and the row is still
/// in the vault and inside that folder.
pub fn reshared(conn: &Connection, table: &str, id: &str, space: &str) -> AppResult<bool> {
    if !shared_table(conn)? {
        return Ok(false);
    }
    let kind = if table == "notes" { "note" } else { "folder" };
    Ok(conn.query_row(
        &format!(
            "{}
             SELECT EXISTS (
                 SELECT 1 FROM old_vault_shared m JOIN {table} r ON r.id = m.row_id
                  WHERE m.kind = ?2 AND m.row_id = ?1 AND m.space = ?3
                    AND r.space_id = ?4
                    AND m.root_id IN (SELECT id FROM above))",
            tree_sql(table)
        ),
        params![id, kind, space, crate::spaces::VAULT],
        |r| r.get(0),
    )?)
}

/// SQL that is true while the import still lists rows for the shared folder
/// whose space id is the column `space`, so that nothing is carried into it
/// before [`settle_share`] has run for it.
pub fn share_pending_sql(conn: &Connection, space: &str) -> AppResult<String> {
    Ok(if shared_table(conn)? {
        format!("EXISTS (SELECT 1 FROM old_vault_shared WHERE space = {space})")
    } else {
        "0".to_string()
    })
}

/// Once `space` holds the folder it took, what is still in the vault inside
/// it moves to the top of the vault and stays the user's own: rows made in
/// the copy since the import, and rows the owner no longer has. Nothing more
/// is taken for the folder after that.
pub fn settle_share(conn: &Connection, space: &str) -> AppResult<()> {
    if !shared_table(conn)? {
        return Ok(());
    }
    let root: Option<String> = conn
        .query_row(
            "SELECT m.root_id FROM old_vault_shared m JOIN collections c ON c.id = m.root_id
              WHERE m.space = ?1 AND c.space_id = ?1 LIMIT 1",
            [space],
            |r| r.get(0),
        )
        .optional()?;
    let Some(root) = root else {
        return Ok(());
    };
    // The owner's devices carry what was in the folder when it was shared.
    let mine: bool = conn
        .query_row(
            "SELECT shared_by_me FROM spaces WHERE id = ?1",
            [space],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(false);
    if mine {
        conn.execute("DELETE FROM old_vault_shared WHERE root_id = ?1", [&root])?;
        return Ok(());
    }
    let inside = "WITH RECURSIVE inside(id) AS (
                      SELECT ?1
                      UNION
                      SELECT c.id FROM collections c JOIN inside i ON c.parent_collection_id = i.id
                       WHERE c.space_id = ?2
                  )";
    for table in ["notes", "collections"] {
        let left: Vec<String> = conn
            .prepare(&format!(
                "{inside} SELECT id FROM {table}
                  WHERE space_id = ?3 AND parent_collection_id IN (SELECT id FROM inside)"
            ))?
            .query_map(params![root, space, crate::spaces::VAULT], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in left {
            conn.execute(
                &format!(
                    "UPDATE {table} SET parent_collection_id = NULL, rev = rev + 1 WHERE id = ?1"
                ),
                [&id],
            )?;
            crate::moves::moved(conn, table, &id)?;
        }
    }
    conn.execute("DELETE FROM old_vault_shared WHERE root_id = ?1", [&root])?;
    Ok(())
}

/// What [`first_meeting`] found the row to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Meeting {
    /// A note the import brought over as its body alone, or a copy below
    /// that was edited since.
    Import,
    /// A conflict copy this device made of one of them, untouched since.
    Copy,
}

/// Whether `note_id` is a listed note that has not met its server item yet,
/// and forget that it was. Another device may have imported different text
/// for it, and the two bodies are two versions, not an edit and its base.
/// Another device may also have made the same copy first and changed it
/// since. The pull of that item calls this.
pub fn first_meeting(conn: &Connection, note_id: &str) -> AppResult<Option<Meeting>> {
    let table: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema
                         WHERE type = 'table' AND name = 'old_vault_body_only')",
        [],
        |r| r.get(0),
    )?;
    if !table {
        return Ok(None);
    }
    let listed: Option<bool> = conn
        .query_row(
            "SELECT b.copy_rev IS NOT NULL AND b.copy_rev = n.rev
               FROM old_vault_body_only b JOIN notes n ON n.id = b.note_id
              WHERE b.note_id = ?1
                AND NOT EXISTS (SELECT 1 FROM sync_items
                                 WHERE kind = 'note' AND row_id = ?1 AND state = 'live')",
            [note_id],
            |r| r.get(0),
        )
        .optional()?;
    conn.execute(
        "DELETE FROM old_vault_body_only WHERE note_id = ?1",
        [note_id],
    )?;
    Ok(listed.map(|copy| if copy { Meeting::Copy } else { Meeting::Import }))
}

/// Of two versions of an imported note, whether the local one keeps the
/// note's id: the later `modified`, and on equal times the body that sorts
/// later, so every device picks the same one.
pub fn local_keeps_id(local: (i64, &str), remote: (i64, &str)) -> bool {
    local > remote
}

/// The id of the conflict copy that keeps `body` of `note_id`, see
/// [`crate::notes::copy_id`].
pub fn conflict_copy_id(note_id: &str, body: &str) -> String {
    crate::notes::copy_id(note_id, body)
}

/// An old time as ms. A time before 1970 fits no column.
fn time(value: String) -> Option<i64> {
    crate::time::from_rfc3339(&value).filter(|ms| *ms > 0)
}

/// A trashed folder put back into its old place may land inside itself, when
/// that place was moved into it while it was in the trash. It goes to the top
/// of the vault instead.
fn break_cycles(folders: &mut [Folder]) {
    let index: HashMap<String, usize> = folders
        .iter()
        .enumerate()
        .map(|(i, f)| (f.id.clone(), i))
        .collect();
    for i in 0..folders.len() {
        let mut seen = HashSet::new();
        let mut at = folders[i]
            .parent
            .as_ref()
            .and_then(|p| index.get(p))
            .copied();
        while let Some(next) = at {
            if next == i {
                folders[i].parent = None;
                break;
            }
            if !seen.insert(next) {
                break;
            }
            at = folders[next]
                .parent
                .as_ref()
                .and_then(|p| index.get(p))
                .copied();
        }
    }
}

/// A database as the 0.4 app at schema `version` left it, empty.
#[cfg(any(test, feature = "test-support"))]
pub fn old_database_for_tests(path: &std::path::Path, version: u32) -> Connection {
    let conn = Connection::open(path).unwrap();
    let schema = include_str!("old_vault/old_schema.sql");
    for block in schema
        .split("\n-- migration ")
        .skip(1)
        .take(version as usize)
    {
        let (to, sql) = block.split_once('\n').unwrap();
        conn.execute_batch(sql).unwrap();
        conn.pragma_update(None, "user_version", to.trim().parse::<u32>().unwrap())
            .unwrap();
    }
    conn
}

#[cfg(test)]
mod tests;
