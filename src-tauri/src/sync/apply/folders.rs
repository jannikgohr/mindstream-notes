//! Applying a pulled folder item, plus the parent re-linking pass.
//!
//! Folder placement is last-write-wins on `modified`, with the local row
//! winning while it has changes to push. Parents that haven't been pulled yet are
//! left NULL and stitched back up by [`repair_folder_parents`] once the
//! whole batch has landed.

use super::*;
use mindstream_storage_core::moves::{read_key, MoveKey, KEY_COLUMNS};

/// Apply a decoded folder payload if its space may write the row it names,
/// see [`crate::sync::claim`].
pub(in crate::sync) fn claim_folder(
    db: &Db,
    payload: FolderPayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_local_edits: bool,
) -> AppResult<Pulled<Option<FolderPayload>>> {
    // Decided and written in one transaction: a move made here in between
    // would be written over by a decision that no longer holds.
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        let claim = may_write(
            &tx,
            "collections",
            &payload.id,
            uid,
            scope,
            payload.came_from.as_ref(),
            &payload.order,
            payload.modified,
            etag,
        )?;
        let claim = match claim {
            Claim::Reshared
                if !take_reshared(
                    &tx,
                    "collections",
                    &payload.id,
                    payload.parent_folder_id.as_deref(),
                    scope,
                )? =>
            {
                Claim::Refuse
            }
            claim => claim,
        };
        let pulled = match claim {
            Claim::Refuse => Pulled::Refused,
            // The move that left it stands. A folder has nothing to merge
            // but the fields this version does not know, which go with a
            // move and not with a delete for good.
            Claim::Retired => {
                tx.execute(
                    "UPDATE collections SET unknown_fields = ?3
                      WHERE id = ?2
                        AND EXISTS(SELECT 1 FROM sync_items
                                    WHERE kind = 'folder' AND uid = ?1 AND space_id = ?4
                                      AND row_id = ?2 AND state = 'retiring'
                                      AND deleted_at IS NULL)",
                    params![
                        uid,
                        payload.id,
                        unknown_column(&payload.unknown)?,
                        spaces::id(scope)
                    ],
                )?;
                tx.execute(
                    "UPDATE sync_items SET etag = ?3
                      WHERE kind = 'folder' AND uid = ?1 AND space_id = ?2
                        AND row_id = ?4 AND state = 'retiring'",
                    params![uid, spaces::id(scope), etag, payload.id],
                )?;
                Pulled::Done(None)
            }
            Claim::Write | Claim::Take | Claim::Reshared => {
                let id = payload.id.clone();
                let came_from = payload.came_from.clone();
                let reshared = claim == Claim::Reshared;
                let applied = apply_folder_at(
                    &tx,
                    payload,
                    uid,
                    etag,
                    scope,
                    preserve_local_edits,
                    reshared,
                )?;
                arrived(&tx, "collections", &id, came_from.as_ref())?;
                Pulled::Done(applied)
            }
        };
        tx.commit()?;
        Ok(pulled)
    })
}

/// Apply a decoded folder payload without asking `may_write`, for tests of
/// the local-vs-remote metadata rules.
#[cfg(test)]
pub(in crate::sync) fn apply_folder_payload(
    db: &Db,
    payload: FolderPayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_local_edits: bool,
) -> AppResult<Option<FolderPayload>> {
    // One transaction, so a rename, move or delete made here cannot land
    // between reading the row and writing over it.
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        let applied = apply_folder_at(&tx, payload, uid, etag, scope, preserve_local_edits, false)?;
        tx.commit()?;
        Ok(applied)
    })
}

fn apply_folder_at(
    c: &Connection,
    payload: FolderPayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_local_edits: bool,
    reshared: bool,
) -> AppResult<Option<FolderPayload>> {
    let space = spaces::id(scope);
    let now = mindstream_storage_core::time::now_ms();
    // The pulled revision's, whichever side's metadata stays.
    let unknown = unknown_column(&payload.unknown)?;

    // Folder metadata (parent / name / position / trash) is last-write-wins, not a
    // CRDT. When the local row has unpushed edits, a pull must NOT
    // overwrite that metadata with the remote's older copy — otherwise an
    // offline rename / move / reorder silently reverts. Mirrors the note
    // metadata-preservation path in `apply_note_payload`.
    type Existing = (bool, i64, i64, Option<String>, MoveKey);
    let existing: Option<Existing> = c
        .query_row(
            &format!(
                "SELECT rev > pushed_rev, created, modified, space_id, {KEY_COLUMNS}
                   FROM collections WHERE id = ?1"
            ),
            params![payload.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, read_key(r, 4)?)),
        )
        .optional()?;
    // A row another space takes over lands where that space has it, as a
    // note does (`apply_note_payload`). Its old parent belongs to the space
    // it left. A name changed here is still kept.
    let changes_space = existing
        .as_ref()
        .is_some_and(|(_, _, _, local_space, _)| local_space.as_deref() != Some(space));
    // A copy the 0.4 import made takes the shared folder's name and place,
    // see `Claim::Reshared`.
    let keep_local_meta = preserve_local_edits && !reshared && matches!(existing, Some((true, ..)));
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
        Some((.., local)) if !changes_space && preserve_local_edits => local.max(payload.order),
        _ => payload.order,
    };

    'write: {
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
                // and scope, keeping it unsent so the next push reconciles. This
                // is what makes an offline rename survive a re-home: the row is
                // reclaimed into its scope without losing the local name.
                c.execute(
                    "UPDATE collections
                     SET rev = rev + 1, space_id = ?1,
                         anchor = CASE WHEN ?3 THEN 0 ELSE anchor END,
                         parent_collection_id =
                             CASE WHEN ?3 OR ?10 THEN ?4 ELSE parent_collection_id END,
                         trashed_at = CASE WHEN ?3 THEN ?5 ELSE trashed_at END,
                         moved_at = ?6, carry_gen = ?7, carry_depth = ?8, carried_at = ?9,
                         unknown_fields = ?11
                     WHERE id = ?2",
                    params![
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
                        unknown,
                    ],
                )?;
            }
            Some(_) => {
                c.execute(
                    &format!(
                        "UPDATE collections
                         SET parent_collection_id = ?1, name = ?2, position = ?3,
                             created = ?4, modified = ?5, {SYNCED}, space_id = ?6,
                             anchor = CASE WHEN ?13 THEN 0 ELSE anchor END,
                             trashed_at = ?8, moved_at = ?9, carry_gen = ?10,
                             carry_depth = ?11, carried_at = ?12, unknown_fields = ?14
                         WHERE id = ?7"
                    ),
                    params![
                        resolved_parent,
                        payload.name,
                        payload.position,
                        remote_created,
                        remote_modified,
                        space,
                        payload.id,
                        remote_trashed_at,
                        order.moved_at,
                        order.carry_gen,
                        order.carry_depth,
                        order.carried_at,
                        changes_space,
                        unknown,
                    ],
                )?;
            }
            None => {
                c.execute(
                    "INSERT INTO collections (id, parent_collection_id, name, position,
                                               created, modified, rev, pushed_rev,
                                               space_id, trashed_at, moved_at, carry_gen,
                                               carry_depth, carried_at, unknown_fields)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, 1, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        payload.id,
                        resolved_parent,
                        payload.name,
                        payload.position,
                        remote_created,
                        remote_modified,
                        space,
                        remote_trashed_at,
                        order.moved_at,
                        order.carry_gen,
                        order.carry_depth,
                        order.carried_at,
                        unknown,
                    ],
                )?;
            }
        }
        sync_items::set_live(c, "folder", &payload.id, space, uid, etag)?;
        // A copy the 0.4 import made is not carried: what the shared folder
        // has comes by its own items, and the rest stays in the vault
        // (`old_vault::settle_share`).
        if changes_space && !reshared {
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
                     WHERE NOT EXISTS(SELECT 1 FROM sync_items s
                                       WHERE s.kind = 'folder' AND s.row_id = c.id
                                         AND s.state = 'live')
                       AND c.claim = 'home' AND c.trashed_at IS NULL
                       AND c.space_id = ?3
                ), unsent(id, depth) AS (
                    SELECT n.id, m.depth + 1
                      FROM notes n JOIN moved m ON m.id = n.parent_collection_id
                     WHERE NOT EXISTS(SELECT 1 FROM sync_items s
                                       WHERE s.kind = 'note' AND s.row_id = n.id
                                         AND s.state = 'live')
                       AND n.claim = 'home' AND n.trashed_at IS NULL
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
            if !preserve_local_edits {
                // A folder this account can only read would drop them. They
                // were never sent, and stay in their own space.
                for (id, _) in &notes {
                    stay_behind(c, id)?;
                }
                break 'write;
            }
            let moving: Vec<String> = notes.iter().map(|(id, _)| id.clone()).collect();
            mindstream_storage_core::sharing::rehome_assets_for_notes(c, &moving, scope, true)?;
            for (table, rows) in [("notes", &notes), ("collections", &folders)] {
                for (id, depth) in rows {
                    mindstream_storage_core::moves::carried_row(c, table, id, *depth)?;
                    c.execute(
                        &format!("UPDATE {table} SET space_id = ?2, rev = rev + 1 WHERE id = ?1"),
                        params![id, space],
                    )?;
                }
            }
            for (table, kind) in [("collections", "folder"), ("notes", "note")] {
                mindstream_storage_core::sharing::take_back_left_items(c, table, kind)?;
            }
        }
    }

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
                &format!(
                    "UPDATE collections SET parent_collection_id = ?1, {UNCHANGED}
                     WHERE id = ?2
                   AND parent_collection_id IS NULL
                   AND EXISTS (SELECT 1 FROM collections WHERE id = ?1)"
                ),
                params![parent, p.id],
            )?;
        }
        tx.commit()?;
        Ok(())
    })
}
