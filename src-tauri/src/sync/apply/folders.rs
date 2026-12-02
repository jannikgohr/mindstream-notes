//! Applying a pulled folder item, plus the parent re-linking pass.
//!
//! Folder placement is last-write-wins on `modified`, with the local row
//! winning while it is dirty. Parents that haven't been pulled yet are
//! left NULL and stitched back up by [`repair_folder_parents`] once the
//! whole batch has landed.

use super::*;
use mindstream_storage_core::moves::{read_key, MoveKey, KEY_COLUMNS};

/// Apply one pulled folder item to the local DB.
///
/// Returns `Some(payload)` if we wrote a row (so the pull can
/// queue it for the repair pass), `None` for deletes and missing-
/// content items where there's nothing to re-link.
pub(in crate::sync) fn apply_folder(
    db: &Db,
    item: &Item,
    scope: Option<&str>,
    preserve_dirty_local_edits: bool,
) -> AppResult<Pulled<Option<FolderPayload>>> {
    if item.is_deleted() {
        // Server-side delete: drop our row if we have one matched by uid,
        // unless it has unpushed edits — see `apply_remote_delete`.
        let fate = Fate::of(&ItemMeta::of(item));
        db.with_conn(|c| apply_remote_delete(c, "collections", item.uid(), scope, &fate))?;
        return Ok(Pulled::Done(None));
    }
    if item.is_missing_content() {
        return Ok(Pulled::Done(None));
    }
    let raw = item
        .content()
        .map_err(|e| AppError::InvalidArg(format!("folder content: {e}")))?;
    let payload: FolderPayload = rmp_serde::from_slice(&raw)
        .map_err(|e| AppError::InvalidArg(format!("folder msgpack: {e}")))?;
    let etag = item.etag().to_string();
    claim_folder(
        db,
        payload,
        item.uid(),
        &etag,
        scope,
        preserve_dirty_local_edits,
    )
}

/// Apply a decoded folder payload if its space may write the row it names,
/// see [`crate::sync::claim`].
pub(in crate::sync) fn claim_folder(
    db: &Db,
    payload: FolderPayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_dirty_local_edits: bool,
) -> AppResult<Pulled<Option<FolderPayload>>> {
    let claim = db.with_conn(|c| {
        may_write(
            c,
            "collections",
            &payload.id,
            uid,
            scope,
            payload.came_from.as_ref(),
            &payload.order,
            payload.modified,
            etag,
        )
    })?;
    match claim {
        Claim::Refuse => return Ok(Pulled::Refused),
        // The move that left it stands. A folder has nothing to merge.
        Claim::Retired => {
            db.with_conn(|c| {
                c.execute(
                    "UPDATE tombstones SET seen_etag = ?3
                      WHERE kind = 'folder' AND etebase_uid = ?1 AND space_id = ?2
                        AND row_id = ?4",
                    params![uid, spaces::id(scope), etag, payload.id],
                )?;
                Ok(())
            })?;
            return Ok(Pulled::Done(None));
        }
        Claim::Write | Claim::Take => {}
    }
    let id = payload.id.clone();
    let came_from = payload.came_from.clone();
    let applied = apply_folder_payload(db, payload, uid, etag, scope, preserve_dirty_local_edits)?;
    db.with_conn(|c| arrived(c, "collections", &id, came_from.as_ref()))?;
    Ok(Pulled::Done(applied))
}

/// Apply a decoded folder payload to local SQLite. Split out from
/// `apply_folder` so the local-vs-remote metadata logic can be unit-tested
/// without constructing an etebase `Item`.
pub(in crate::sync) fn apply_folder_payload(
    db: &Db,
    payload: FolderPayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_dirty_local_edits: bool,
) -> AppResult<Option<FolderPayload>> {
    let space = spaces::id(scope);
    let now = mindstream_storage_core::time::now_ms();

    // Folder metadata (parent / name / position / trash) is last-write-wins, not a
    // CRDT. When the local row has unpushed edits (dirty), a pull must NOT
    // overwrite that metadata with the remote's older copy — otherwise an
    // offline rename / move / reorder silently reverts. Mirrors the note
    // metadata-preservation path in `apply_note_payload`.
    type Existing = (i64, i64, i64, Option<String>, MoveKey);
    let existing: Option<Existing> = db.with_conn(|c| {
        Ok(c.query_row(
            &format!(
                "SELECT dirty, created, modified, space_id, {KEY_COLUMNS}
                   FROM collections WHERE id = ?1"
            ),
            params![payload.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, read_key(r, 4)?)),
        )
        .optional()?)
    })?;
    // A row another space takes over lands where that space has it, as a
    // note does (`apply_note_payload`). Its old parent belongs to the space
    // it left. A name changed here is still kept.
    let changes_space = existing
        .as_ref()
        .is_some_and(|(_, _, _, local_space, _)| local_space.as_deref() != Some(space));
    let keep_local_meta =
        preserve_dirty_local_edits && matches!(existing, Some((dirty, ..)) if dirty != 0);
    let remote_created = wire_time(payload.created).unwrap_or(now);
    let remote_modified = wire_time(payload.modified).unwrap_or_else(|| {
        existing
            .as_ref()
            .map_or(now, |(_, _, modified, ..)| *modified)
    });
    // A time that cannot stand in a row still says the folder is trashed.
    let remote_trashed_at = payload.trashed_at.map(|at| wire_time(at).unwrap_or(now));
    // Where the row is is a move of it, and the later move stands even over
    // unsent changes here.
    let moved_later = existing
        .as_ref()
        .is_some_and(|(.., local)| payload.order.is_later_than(local));
    // The later of the two orders, unless the row changes space: then the
    // item's move is the one that stands.
    let order = match &existing {
        Some((.., local)) if !changes_space && preserve_dirty_local_edits => {
            local.max(payload.order)
        }
        _ => payload.order,
    };

    db.with_conn(|c| {
        // Defensive: if the payload's parent folder isn't in collections
        // yet (subfolder arrived before its parent in this pull, or the
        // server orphaned it), store NULL for now. `repair_folder_parents`
        // re-links us once the parent lands later in the same pull.
        // Without this, the INSERT would hit a FOREIGN KEY violation and
        // abort the entire sync.
        let resolved_parent = resolve_parent_id(c, payload.parent_folder_id.as_deref())?;
        match existing {
            Some(_) if keep_local_meta => {
                // Keep the local metadata; only (re)stamp the server identity
                // and scope, forcing dirty=1 so the next push reconciles. This
                // is what makes an offline rename survive a re-home: the row is
                // reclaimed into its scope without losing the local name.
                c.execute(
                    "UPDATE collections
                     SET etebase_uid = ?1, etebase_etag = ?2, dirty = 1, space_id = ?3,
                         anchor = CASE WHEN ?5 THEN 0 ELSE anchor END,
                         parent_collection_id =
                             CASE WHEN ?5 OR ?12 THEN ?6 ELSE parent_collection_id END,
                         trashed_at = CASE WHEN ?5 THEN ?7 ELSE trashed_at END,
                         moved_at = ?8, carry_gen = ?9, carry_depth = ?10, carried_at = ?11
                     WHERE id = ?4",
                    params![
                        uid,
                        etag,
                        space,
                        payload.id,
                        changes_space,
                        resolved_parent,
                        remote_trashed_at,
                        order.moved_at,
                        order.carry_gen,
                        order.carry_depth,
                        order.carried_at,
                        moved_later,
                    ],
                )?;
            }
            Some(_) => {
                c.execute(
                    "UPDATE collections
                     SET parent_collection_id = ?1, name = ?2, position = ?3,
                         created = ?4, modified = ?5, etebase_uid = ?6,
                         etebase_etag = ?7, dirty = 0, space_id = ?8,
                         anchor = CASE WHEN ?15 THEN 0 ELSE anchor END,
                         trashed_at = ?10, moved_at = ?11, carry_gen = ?12, carry_depth = ?13,
                         carried_at = ?14
                     WHERE id = ?9",
                    params![
                        resolved_parent,
                        payload.name,
                        payload.position,
                        remote_created,
                        remote_modified,
                        uid,
                        etag,
                        space,
                        payload.id,
                        remote_trashed_at,
                        order.moved_at,
                        order.carry_gen,
                        order.carry_depth,
                        order.carried_at,
                        changes_space,
                    ],
                )?;
            }
            None => {
                c.execute(
                    "INSERT INTO collections (id, parent_collection_id, name, position,
                                               created, modified, etebase_uid, etebase_etag, dirty,
                                               space_id, trashed_at, moved_at, carry_gen,
                                               carry_depth, carried_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9, ?10, ?11, ?12, ?13, ?14)",
                    params![
                        payload.id,
                        resolved_parent,
                        payload.name,
                        payload.position,
                        remote_created,
                        remote_modified,
                        uid,
                        etag,
                        space,
                        remote_trashed_at,
                        order.moved_at,
                        order.carry_gen,
                        order.carry_depth,
                        order.carried_at,
                    ],
                )?;
            }
        }
        if changes_space {
            let left = existing
                .as_ref()
                .and_then(|(_, _, _, left, _)| left.clone());
            // What was made in the folder and never went up has no item to
            // follow it with: subfolders, the notes in them and in the
            // folder itself, and their attachments. It goes where the
            // folder went, as carried by it. So does what this device moved
            // into it and has not sent yet. Not a row in the trash: being
            // trashed beats the carry.
            const UNPUSHED: &str = "WITH RECURSIVE moved(id, depth) AS (
                    SELECT ?2, 0
                    UNION ALL
                    SELECT c.id, m.depth + 1
                      FROM collections c JOIN moved m ON c.parent_collection_id = m.id
                     WHERE c.etebase_uid IS NULL AND c.claim = 'home' AND c.trashed_at IS NULL
                       AND c.space_id = ?3
                ), unsent(id, depth) AS (
                    SELECT n.id, m.depth + 1
                      FROM notes n JOIN moved m ON m.id = n.parent_collection_id
                     WHERE n.etebase_uid IS NULL AND n.claim = 'home' AND n.trashed_at IS NULL
                       AND n.space_id = ?3
                )";
            let moved = params![space, payload.id, left];
            let rows = |sql: &str| -> AppResult<Vec<(String, i64)>> {
                let mut stmt = c.prepare(&format!("{UNPUSHED} SELECT id, depth FROM {sql}"))?;
                let rows = stmt.query_map(moved, |r| Ok((r.get(0)?, r.get(1)?)))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            };
            let notes = rows("unsent")?;
            let folders = rows("moved WHERE id != ?2")?;
            if !preserve_dirty_local_edits {
                // A folder this account can only read would drop them.
                for (id, _) in &notes {
                    recover_as_new_note(c, id)?;
                }
                return Ok(());
            }
            for (table, rows) in [("notes", &notes), ("collections", &folders)] {
                for (id, depth) in rows {
                    mindstream_storage_core::moves::carried_row(c, table, id, *depth)?;
                    c.execute(
                        &format!("UPDATE {table} SET space_id = ?2, dirty = 1 WHERE id = ?1"),
                        params![id, space],
                    )?;
                }
            }
            let notes: Vec<String> = notes.into_iter().map(|(id, _)| id).collect();
            mindstream_storage_core::sharing::rehome_assets_for_notes(c, &notes, scope)?;
            for (table, kind) in [("collections", "folder"), ("notes", "note")] {
                mindstream_storage_core::sharing::take_back_left_items(c, table, kind)?;
            }
        }
        Ok(())
    })?;

    // When we preserved local metadata, the local parent is authoritative —
    // return None so `repair_folder_parents` won't reattach it from the remote
    // payload (a folder moved to root offline must stay at root).
    if keep_local_meta && !changes_space && !moved_later {
        Ok(None)
    } else {
        Ok(Some(payload))
    }
}

/// Returns the parent id unchanged if a collection with that id exists
/// locally, or `None` if it's missing — used by `apply_folder`/`apply_note`
/// during pull so a dangling `parent_folder_id` on the server doesn't
/// abort the sync with `FOREIGN KEY constraint failed`. The original
/// payload value is preserved by the pull so the repair pass can
/// reattach folders once the parent arrives.
pub(in crate::sync) fn resolve_parent_id(
    conn: &Connection,
    parent: Option<&str>,
) -> rusqlite::Result<Option<String>> {
    let Some(p) = parent else {
        return Ok(None);
    };
    let exists: bool = conn
        .query_row(
            "SELECT 1 FROM collections WHERE id = ?1",
            params![p],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false);
    if exists {
        Ok(Some(p.to_string()))
    } else {
        log::warn!("[sync] parent collection {p} not present locally; orphaning to root");
        Ok(None)
    }
}

/// After all folders in this pull have been applied, walk the buffered
/// payloads and reattach any row we had to nullify because its parent
/// wasn't yet known. We only touch rows whose parent is currently NULL
/// to avoid clobbering a user-initiated move that ran concurrently —
/// since folder upserts in this pull set parent to NULL only when the
/// parent was missing at apply time, NULL here unambiguously means
/// "we orphaned this one".
pub(in crate::sync) fn repair_folder_parents(db: &Db, applied: &[FolderPayload]) -> AppResult<()> {
    if applied.is_empty() {
        return Ok(());
    }
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        for p in applied {
            let Some(parent) = &p.parent_folder_id else {
                continue;
            };
            tx.execute(
                "UPDATE collections SET parent_collection_id = ?1
                 WHERE id = ?2
                   AND parent_collection_id IS NULL
                   AND EXISTS (SELECT 1 FROM collections WHERE id = ?1)",
                params![parent, p.id],
            )?;
        }
        tx.commit()?;
        Ok(())
    })
}
