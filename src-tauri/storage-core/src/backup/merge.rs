//! Merge import: copy rows the live DB is missing out of a backup.
//!
//! Merge never restores sync identity — every imported row lands
//! detached, so the next sync re-homes it under this account.

use rusqlite::{params, types::ToSqlOutput, Connection, OptionalExtension};
use serde::Serialize;

use crate::asset_hash::content_hash;
use crate::error::AppResult;

#[derive(Debug, Clone, Serialize)]
pub struct MergeReport {
    pub folders_added: u32,
    pub notes_added: u32,
    pub assets_added: u32,
    /// Notes whose `parent_collection_id` referenced a folder that
    /// didn't exist in the merged DB and was rerouted to root. Useful
    /// to surface in the success toast so the user knows where to
    /// look.
    pub notes_orphaned: u32,
}

pub fn merge_into(live: &mut Connection, backup: &Connection) -> AppResult<MergeReport> {
    let tx = live.transaction()?;

    // ---- Folders first (children depend on parents existing). ----
    let mut stmt = backup.prepare(
        "SELECT id, parent_collection_id, name, position, created, modified, trashed_at,
                unknown_fields
         FROM collections",
    )?;
    let folder_rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, Option<i64>>(6)?,
                r.get::<_, Option<Vec<u8>>>(7)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);

    // Two-pass insert: first insert all folders with parent = NULL so
    // we don't trip the FK on intra-backup orphans (a folder that
    // points at a sibling later in the iteration). Second pass fixes
    // up parents to whatever resolves in the merged DB; anything that
    // doesn't is left at root, matching the user's stated preference
    // for orphan-to-root.
    let mut added_folder_ids = std::collections::HashSet::new();
    let mut folders_added = 0u32;
    for (id, _parent, name, position, created, modified, trashed_at, unknown) in &folder_rows {
        let exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM collections WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_some() {
            continue;
        }
        tx.execute(
            "INSERT INTO collections(id, parent_collection_id, name, position, created, modified,
                                     trashed_at, unknown_fields)
             VALUES (?1, NULL, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id, name, position, created, modified, trashed_at, unknown],
        )?;
        added_folder_ids.insert(id.clone());
        folders_added += 1;
    }
    for (id, parent, ..) in &folder_rows {
        let Some(parent_id) = parent else {
            continue;
        };
        // Only re-parent folders we just added (don't touch pre-existing
        // ones whose parent might be intentionally different locally).
        if !added_folder_ids.contains(id) {
            continue;
        }
        let parent_exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM collections WHERE id = ?1",
                params![parent_id],
                |r| r.get(0),
            )
            .optional()?;
        if parent_exists.is_some() {
            crate::sharing::ensure_collection_writable(&tx, parent_id)?;
            tx.execute(
                "UPDATE collections SET parent_collection_id = ?1 WHERE id = ?2",
                params![parent_id, id],
            )?;
        }
        // else: orphan parent — leave at root.
    }

    // ---- Notes ----
    // Which are missing comes first, from their ids alone, so that only those
    // are read, one at a time: a vault's bodies, states and attachments do not
    // fit in memory together.
    let mut missing = Vec::new();
    {
        let mut ids = backup.prepare("SELECT id FROM notes ORDER BY rowid")?;
        let mut here = tx.prepare("SELECT 1 FROM notes WHERE id = ?1")?;
        for id in ids.query_map([], |r| r.get::<_, String>(0))? {
            let id = id?;
            if !here.exists([&id])? {
                missing.push(id);
            }
        }
    }
    let notes_added = missing.len() as u32;
    let mut notes_orphaned = 0u32;
    if !missing.is_empty() {
        crate::search::index_after(&tx, || {
            for id in &missing {
                notes_orphaned += u32::from(copy_note(&tx, backup, id)?);
            }
            Ok(())
        })?;
    }

    // ---- Assets ----
    let assets: Vec<(i64, String, Option<String>)> = backup
        .prepare(
            "SELECT a.rowid, a.id, COALESCE(a.owning_note_id,
                        (SELECT r.note_id FROM asset_refs r WHERE r.asset_id = a.id ORDER BY r.note_id LIMIT 1))
             FROM assets a ORDER BY a.rowid",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;

    let mut assets_added = 0u32;
    for (rowid, id, owning_note_id) in &assets {
        let Some(owning_note_id) = owning_note_id else {
            // A purged creator can leave an unreferenced blob pending the
            // next sweep. It must not prevent the rest of a backup merging.
            continue;
        };
        // Skip assets whose owning note didn't make it (either it
        // already existed locally with different content, or the user
        // chose merge mode and the note collided). Don't import an
        // orphan blob.
        let owner_present = tx
            .prepare_cached("SELECT 1 FROM notes WHERE id = ?1")?
            .exists([owning_note_id])?;
        if !owner_present {
            continue;
        }
        // The attachment goes where its owner is, which is where the notes
        // that show it find it.
        let exists = tx
            .prepare_cached(
                "SELECT 1 FROM assets a JOIN notes n ON n.space_id = a.space_id
                  WHERE n.id = ?2 AND a.id = ?1",
            )?
            .exists(params![id, owning_note_id])?;
        if exists {
            restore_asset_refs(&tx, backup, id)?;
            continue;
        }
        crate::sharing::ensure_note_writable(&tx, owning_note_id)?;
        copy_asset(&tx, backup, *rowid, owning_note_id)?;
        // Lifetime is driven by asset_refs, not by owning_note_id — without a
        // row here the next sweep would free everything the merge just
        // restored.
        crate::assets::add_ref(&tx, id, owning_note_id)?;
        restore_asset_refs(&tx, backup, id)?;
        assets_added += 1;
    }

    // ---- Signatures (user-global; no owning note to gate on) ----
    let mut stmt =
        backup.prepare("SELECT id, data, created, modified, unknown_fields FROM signatures")?;
    let signature_rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<Vec<u8>>>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);

    for (id, data, created, modified, unknown) in &signature_rows {
        let exists: Option<i64> = tx
            .query_row("SELECT 1 FROM signatures WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?;
        if exists.is_some() {
            continue;
        }
        // A new row, so the imported signature goes up under the current
        // account. Not surfaced in MergeReport — the import preview/report
        // only counts notes/folders/assets, so that contract stays put.
        tx.execute(
            "INSERT INTO signatures(id, data, created, modified, unknown_fields)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, data, created, modified, unknown],
        )?;
    }

    tx.commit()?;
    Ok(MergeReport {
        folders_added,
        notes_added,
        assets_added,
        notes_orphaned,
    })
}

/// Copy the note `id`, with its tags and its favourite, out of the backup.
/// Returns whether its folder is not here, which leaves it at the root.
fn copy_note(live: &Connection, backup: &Connection, id: &str) -> AppResult<bool> {
    let mut select = backup.prepare_cached(
        "SELECT id, parent_collection_id, title, body, position, created, modified,
                note_kind, trashed_at, yrs_state, tags_state, unknown_fields,
                plugin_data_state, payload_schema
         FROM notes WHERE id = ?1",
    )?;
    let mut rows = select.query([id])?;
    let Some(note) = rows.next()? else {
        return Ok(false);
    };
    let parent: Option<String> = note.get(1)?;
    let folder = match &parent {
        Some(parent)
            if live
                .prepare_cached("SELECT 1 FROM collections WHERE id = ?1")?
                .exists([parent])? =>
        {
            Some(parent)
        }
        _ => None,
    };
    crate::sharing::ensure_parent_writable(live, folder.map(String::as_str))?;
    let column = |index| note.get_ref(index).map(ToSqlOutput::Borrowed);
    live.prepare_cached(
        "INSERT INTO notes(id, parent_collection_id, title, body, position,
                           created, modified, note_kind, trashed_at,
                           yrs_state, tags_state, unknown_fields,
                           plugin_data_state, payload_schema)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
    )?
    .execute(params![
        id,
        folder,
        column(2)?,
        column(3)?,
        column(4)?,
        column(5)?,
        column(6)?,
        column(7)?,
        column(8)?,
        column(9)?,
        column(10)?,
        column(11)?,
        column(12)?,
        column(13)?,
    ])?;

    let mut tags = backup.prepare_cached("SELECT tag FROM note_tags WHERE note_id = ?1")?;
    for tag in tags.query_map([id], |r| r.get::<_, String>(0))? {
        // INSERT OR IGNORE because the PK is (note_id, tag).
        live.prepare_cached("INSERT OR IGNORE INTO note_tags(note_id, tag) VALUES (?1, ?2)")?
            .execute(params![id, tag?])?;
    }
    // A new row, so the favourite goes up under the current account.
    let favourite: Option<(i64, Option<Vec<u8>>)> = backup
        .prepare_cached("SELECT created, unknown_fields FROM favourites WHERE id = ?1")?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    if let Some((created, unknown)) = favourite {
        live.execute(
            "INSERT OR IGNORE INTO favourites(id, created, unknown_fields) VALUES (?1, ?2, ?3)",
            params![id, created, unknown],
        )?;
    }
    Ok(parent.is_some() && folder.is_none())
}

/// Copy the attachment in the backup's row `rowid` into the space of `owner`.
fn copy_asset(live: &Connection, backup: &Connection, rowid: i64, owner: &str) -> AppResult<()> {
    let mut select = backup.prepare_cached(
        "SELECT id, mime_type, bytes, size, created, modified, unknown_fields
         FROM assets WHERE rowid = ?1",
    )?;
    let mut rows = select.query([rowid])?;
    let Some(asset) = rows.next()? else {
        return Ok(());
    };
    let column = |index| asset.get_ref(index).map(ToSqlOutput::Borrowed);
    let bytes = asset.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?;
    live.prepare_cached(
        "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size,
                            created, modified, content_hash, space_id, unknown_fields)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                 (SELECT space_id FROM notes WHERE id = ?2), ?9)",
    )?
    .execute(params![
        column(0)?,
        owner,
        column(1)?,
        bytes,
        column(3)?,
        column(4)?,
        column(5)?,
        content_hash(bytes),
        column(6)?,
    ])?;
    Ok(())
}

fn restore_asset_refs(live: &Connection, backup: &Connection, asset_id: &str) -> AppResult<()> {
    let mut refs = backup.prepare_cached("SELECT note_id FROM asset_refs WHERE asset_id = ?1")?;
    for referrer in refs.query_map(params![asset_id], |r| r.get::<_, String>(0))? {
        live.prepare_cached(
            "INSERT OR IGNORE INTO asset_refs(asset_id, note_id)
             SELECT ?1, id FROM notes WHERE id = ?2",
        )?
        .execute(params![asset_id, referrer?])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{open_memory_for_tests, statements_of};

    fn vault(notes: &[&str]) -> Connection {
        let conn = open_memory_for_tests().into_inner();
        for id in notes {
            conn.execute(
                "INSERT INTO notes (id, title, body, position, created, modified)
                 VALUES (?1, 'Title ' || ?1, 'words of ' || ?1, 0, 1, 1)",
                [id],
            )
            .unwrap();
            for tag in ["one", "two"] {
                conn.execute("INSERT INTO note_tags VALUES (?1, ?2)", [id, tag])
                    .unwrap();
            }
            conn.execute(
                "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created,
                                     modified, content_hash, space_id)
                 VALUES ('of-' || ?1, ?1, 'image/png', x'01', 1, 1, 1, 'h' || ?1, 'vault')",
                [id],
            )
            .unwrap();
        }
        conn
    }

    /// The backup's bodies and attachments are read only for what is missing,
    /// one row at a time, and the search index gets the new notes together.
    #[test]
    fn a_merge_reads_only_what_is_missing_and_indexes_it_once() {
        let mut backup = vault(&["b", "c", "a", "d"]);
        let mut live = vault(&["a", "b"]);
        let wrote = statements_of(&mut live, |live| {
            let report = merge_into(live, &backup).unwrap();
            assert_eq!((report.notes_added, report.assets_added), (2, 2));
        });
        let read = statements_of(&mut backup, |backup| {
            merge_into(&mut vault(&["a", "b"]), backup).unwrap();
        });
        let count =
            |ran: &[String], part: &str| ran.iter().filter(|sql| sql.contains(part)).count();
        assert_eq!(count(&read, "yrs_state"), 2, "{read:#?}");
        assert_eq!(count(&read, "bytes"), 2, "{read:#?}");
        assert_eq!(
            count(&wrote, "DELETE FROM note_search_stale;"),
            1,
            "{wrote:#?}"
        );

        let order: Vec<String> = live
            .prepare("SELECT id FROM notes ORDER BY rowid")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(order, ["a", "b", "c", "d"]);
        for query in ["words", "one", "title"] {
            let hits: i64 = live
                .query_row(
                    "SELECT COUNT(*) FROM note_search WHERE note_search MATCH ?1",
                    [query],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(hits, 4, "{query}");
        }
        live.execute_batch("INSERT INTO note_search(note_search) VALUES ('integrity-check')")
            .unwrap();
        // The trigger is back, and indexes a changed note at the next change.
        live.execute_batch(
            "UPDATE notes SET body = 'other' WHERE id = 'c';
             UPDATE notes SET body = 'next' WHERE id = 'd'",
        )
        .unwrap();
        let hits: i64 = live
            .query_row(
                "SELECT COUNT(*) FROM note_search WHERE note_search MATCH 'other'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hits, 1);
    }
}
