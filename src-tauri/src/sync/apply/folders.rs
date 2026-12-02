//! Applying a pulled folder item, plus the parent re-linking pass.
//!
//! Folder placement is last-write-wins on `modified`, with the local row
//! winning while it is dirty. Parents that haven't been pulled yet are
//! left NULL and stitched back up by [`repair_folder_parents`] once the
//! whole batch has landed.

use super::*;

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
        db.with_conn(|c| apply_remote_delete(c, "collections", item.uid(), scope))?;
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
    db.with_conn(|c| keep_item_the_record_names(c, "collections", &payload.id, uid, scope))?;
    // A local delete or re-home has already retired this remote identity.
    // Pull runs before the queued delete is pushed, so the server can still
    // return its old copy. Reattaching that copy would undo the new scope and
    // let the subsequent vault tombstone delete the re-homed folder.
    let retired = db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM tombstones
             WHERE kind = 'folder' AND etebase_uid = ?1 AND share_scope_id IS ?2)",
            params![uid, scope],
            |r| r.get::<_, bool>(0),
        )?)
    })?;
    if retired {
        return Ok(Pulled::Done(None));
    }
    db.with_conn(|c| {
        follow_record(
            c,
            "collections",
            &payload.id,
            scope,
            preserve_dirty_local_edits,
        )
    })?;
    if !db.with_conn(|c| may_claim(c, "collections", &payload.id, scope))? {
        return Ok(Pulled::Refused);
    }
    let id = payload.id.clone();
    let applied = apply_folder_payload(db, payload, uid, etag, scope, preserve_dirty_local_edits)?;
    db.with_conn(|c| Ok(mindstream_storage_core::placements::arrived(c, &id, scope)?))?;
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
    let now = mindstream_storage_core::time::now_ms();

    // Folder metadata (parent / name / position / trash) is last-write-wins, not a
    // CRDT. When the local row has unpushed edits (dirty), a pull must NOT
    // overwrite that metadata with the remote's older copy — otherwise an
    // offline rename / move / reorder silently reverts. Mirrors the note
    // metadata-preservation path in `apply_note_payload`.
    type Existing = (i64, i64, i64, Option<String>);
    let existing: Option<Existing> = db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT dirty, created, modified, share_scope_id FROM collections WHERE id = ?1",
            params![payload.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?)
    })?;
    // A row another space takes over lands where that space has it, as a
    // note does (`apply_note_payload`). Its old parent belongs to the space
    // it left. A name changed here is still kept.
    let changes_space = existing
        .as_ref()
        .is_some_and(|(.., local_scope)| local_scope.as_deref() != scope);
    let keep_local_meta =
        preserve_dirty_local_edits && matches!(existing, Some((dirty, ..)) if dirty != 0);
    let remote_created = wire_time(payload.created).unwrap_or(now);
    let remote_modified = wire_time(payload.modified).unwrap_or_else(|| {
        existing
            .as_ref()
            .map_or(now, |(_, _, modified, _)| *modified)
    });
    // A time that cannot stand in a row still says the folder is trashed.
    let remote_trashed_at = payload.trashed_at.map(|at| wire_time(at).unwrap_or(now));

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
                     SET etebase_uid = ?1, etebase_etag = ?2, dirty = 1, share_scope_id = ?3,
                         released = 0,
                         parent_collection_id =
                             CASE WHEN ?5 THEN ?6 ELSE parent_collection_id END,
                         trashed_at = CASE WHEN ?5 THEN ?7 ELSE trashed_at END
                     WHERE id = ?4",
                    params![
                        uid,
                        etag,
                        scope,
                        payload.id,
                        changes_space,
                        resolved_parent,
                        remote_trashed_at,
                    ],
                )?;
            }
            Some(_) => {
                c.execute(
                    "UPDATE collections
                     SET parent_collection_id = ?1, name = ?2, position = ?3,
                         created = ?4, modified = ?5, etebase_uid = ?6,
                         etebase_etag = ?7, dirty = 0, share_scope_id = ?8,
                         released = 0, trashed_at = ?10
                     WHERE id = ?9",
                    params![
                        resolved_parent,
                        payload.name,
                        payload.position,
                        remote_created,
                        remote_modified,
                        uid,
                        etag,
                        scope,
                        payload.id,
                        remote_trashed_at,
                    ],
                )?;
            }
            None => {
                c.execute(
                    "INSERT INTO collections (id, parent_collection_id, name, position,
                                               created, modified, etebase_uid, etebase_etag, dirty,
                                               share_scope_id, trashed_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9, ?10)",
                    params![
                        payload.id,
                        resolved_parent,
                        payload.name,
                        payload.position,
                        remote_created,
                        remote_modified,
                        uid,
                        etag,
                        scope,
                        remote_trashed_at,
                    ],
                )?;
            }
        }
        if changes_space {
            let left = existing.as_ref().and_then(|(.., left)| left.clone());
            // What was made in the folder and never went up has no item to
            // follow it with: subfolders, the notes in them and in the
            // folder itself, and their attachments. It goes where the
            // folder went. A row that was let go has an item coming, which
            // claims it and brings its name and place.
            // Not a row whose own record names a third space. That record
            // says where it belongs, and an item there will take it.
            // Not a row in the trash either: being trashed beats the carry.
            const UNPUSHED: &str = "WITH RECURSIVE placed_elsewhere(id) AS (
                    SELECT id FROM placements
                     WHERE share_scope_id IS NOT ?1 AND share_scope_id IS NOT ?3
                ), moved(id, depth) AS (
                    SELECT ?2, 0
                    UNION ALL
                    SELECT c.id, m.depth + 1
                      FROM collections c JOIN moved m ON c.parent_collection_id = m.id
                     WHERE c.etebase_uid IS NULL AND c.released = 0 AND c.trashed_at IS NULL
                       AND c.id NOT IN (SELECT id FROM placed_elsewhere)
                ), unsent(id, depth) AS (
                    SELECT n.id, m.depth + 1
                      FROM notes n JOIN moved m ON m.id = n.parent_collection_id
                     WHERE n.etebase_uid IS NULL AND n.released = 0 AND n.trashed_at IS NULL
                       AND n.id NOT IN (SELECT id FROM placed_elsewhere)
                )";
            let moved = params![scope, payload.id, left];
            if !preserve_dirty_local_edits {
                // A folder this account can only read would drop them. They
                // are let go where they are, to be kept as new notes there
                // (`recover_unclaimed_notes`).
                c.execute(
                    &format!(
                        "{UNPUSHED} UPDATE notes SET released = 1, dirty = 1
                          WHERE id IN (SELECT id FROM unsent)"
                    ),
                    moved,
                )?;
                return Ok(());
            }
            c.execute(
                &format!(
                    "{UNPUSHED} UPDATE assets SET share_scope_id = ?1
                      WHERE etebase_uid IS NULL
                        AND owning_note_id IN (SELECT id FROM unsent)"
                ),
                moved,
            )?;
            // Only this device knows of them, so it is the one to write
            // down that they went. A record that went on naming the space
            // they left would be the account's word for a place it has
            // taken them out of.
            c.execute(
                &format!(
                    "{UNPUSHED} UPDATE placements
                        SET share_scope_id = ?1, carried_at = MAX(?4, carried_at + 1),
                            gen = seen_gen + 1,
                            depth = COALESCE(
                                (SELECT depth FROM moved WHERE id = placements.id),
                                (SELECT depth FROM unsent WHERE id = placements.id), 1),
                            nonce = ?5, deleted = 0, strays = '[]',
                            taken_from = '[]', dirty = 1
                      WHERE share_scope_id IS ?3 AND ?1 IS NOT ?3
                        AND (id IN (SELECT id FROM moved WHERE id != ?2)
                             OR id IN (SELECT id FROM unsent))"
                ),
                params![
                    scope,
                    payload.id,
                    left,
                    Utc::now().timestamp_millis(),
                    uuid::Uuid::new_v4().to_string()
                ],
            )?;
            c.execute(
                &format!(
                    "{UNPUSHED} UPDATE notes SET share_scope_id = ?1, dirty = 1
                      WHERE id IN (SELECT id FROM unsent)"
                ),
                moved,
            )?;
            c.execute(
                &format!(
                    "{UNPUSHED} UPDATE collections SET share_scope_id = ?1, dirty = 1
                      WHERE id != ?2 AND id IN (SELECT id FROM moved)"
                ),
                moved,
            )?;
        }
        Ok(())
    })?;

    // When we preserved local metadata, the local parent is authoritative —
    // return None so `repair_folder_parents` won't reattach it from the remote
    // payload (a folder moved to root offline must stay at root).
    if keep_local_meta && !changes_space {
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
