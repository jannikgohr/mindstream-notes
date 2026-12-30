//! Undoing a share: leaving one that was shared with you, stopping one you
//! own, and noticing that the server has taken one away.
//!
//! All three end in the same local cleanup: the folder's rows go.

use super::*;

/// A folder's local share metadata: `(scope, share_id, shared_role,
/// shared_by_me)`, the last two from its space.
pub(super) type ShareMetadataRow = (Option<String>, Option<String>, Option<String>, bool);

fn share_metadata(db: &Db, collection_id: &str) -> AppResult<Option<ShareMetadataRow>> {
    db.with_conn(|conn| {
        Ok(conn
            .query_row(
                "SELECT c.space_id, CASE WHEN c.anchor = 1 THEN c.space_id END, s.role,
                        s.shared_by_me
                   FROM collections c JOIN spaces s ON s.id = c.space_id WHERE c.id = ?1",
                params![collection_id],
                |row| {
                    Ok((
                        mindstream_storage_core::spaces::scope(row.get(0)?),
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, i64>(3)? != 0,
                    ))
                },
            )
            .optional()?)
    })
}

/// Leave a folder that was shared with the current user. Gives up the
/// membership on the server and removes the folder's rows here, but for the
/// notes with unpushed changes. The owner and the other members are
/// unaffected, and the user can be invited again.
/// No sync may run meanwhile: it must not write into the folder's space
/// while it goes.
#[maybe_async::maybe_async]
pub async fn leave_shared_collection(session: &Session<'_>, collection_id: &str) -> AppResult<()> {
    let Session { db, account, .. } = *session;

    let Some((scope, share_id, shared_role, shared_by_me)) = share_metadata(db, collection_id)?
    else {
        return Err(AppError::NotFound(format!("collection {collection_id}")));
    };
    if shared_by_me {
        return Err(AppError::InvalidArg(
            "you own this shared folder — manage it from sharing settings instead of leaving"
                .into(),
        ));
    }
    // A row can carry any one of the three and still be a share that
    // must be removable.
    if scope.is_none() && share_id.is_none() && shared_role.is_none() {
        return Err(AppError::InvalidArg(format!(
            "collection {collection_id} is not a shared folder"
        )));
    }

    // Giving up the membership is best effort. What removes the folder
    // from this device is the purge below, and a membership that could
    // not be given up now is found gone or still there by the next sync.
    let cm = account
        .collection_manager()
        .map_err(|e| AppError::InvalidArg(format!("collection_manager: {e}")))?;
    if let Some(uid) = scope.as_deref().or(share_id.as_deref()) {
        leave_best_effort(&cm, uid).await;
    }

    if let Some(scope) = scope.as_deref() {
        purge_local_scope(db, scope)?;
    }
    // By folder as well as by scope, so that a row whose scope was lost
    // is still removed.
    purge_local_subtree(db, collection_id)?;

    Ok(())
}

/// Give up membership of one collection. Failing is logged and no more.
#[maybe_async::maybe_async]
async fn leave_best_effort(cm: &CollectionManager, uid: &str) {
    let collection = match open_space(cm, uid).await {
        Ok(Some(collection)) => collection,
        Ok(None) => return,
        Err(e) => {
            log::warn!("[sharing] fetch {uid} to leave: {e}");
            return;
        }
    };
    match cm.member_manager(&collection) {
        Ok(members) => {
            if let Err(e) = members.leave().await {
                log::warn!("[sharing] leave shared folder {uid}: {e}");
            }
        }
        Err(e) => log::warn!("[sharing] member_manager for {uid}: {e}"),
    }
}

/// Delete every row this device holds of a scope: its folders, notes and
/// attachments, the deletions queued for it, and the space itself. Used when the
/// folder is left or taken away, so it stops showing and nothing of it is
/// pushed again. The notes with unpushed changes are moved out first, see
/// [`keep_unpushed_notes`]. One transaction, so no save can land between the
/// two.
pub(super) fn purge_local_scope(db: &Db, scope: &str) -> AppResult<()> {
    log::info!("[sharing] removing shared folder {scope} from this device");
    db.with_conn_mut(|conn| {
        let tx = conn.transaction()?;
        keep_unpushed_notes(&tx, scope, None)?;
        purge_scope_rows(&tx, scope)?;
        tx.commit()?;
        Ok(())
    })
}

fn purge_scope_rows(tx: &Connection, scope: &str) -> AppResult<()> {
    // A row of another space can sit in one of these folders until the
    // carry takes it along. It goes to the top of its own space, not with
    // the folder.
    for table in ["notes", "collections"] {
        tx.execute(
            &format!(
                "UPDATE {table} SET parent_collection_id = NULL, rev = rev + 1
                  WHERE space_id != ?1
                    AND parent_collection_id IN (SELECT id FROM collections WHERE space_id = ?1)"
            ),
            params![scope],
        )?;
    }
    for table in ["assets", "notes", "collections", "sync_items"] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE space_id = ?1"),
            params![scope],
        )?;
    }
    mindstream_storage_core::spaces::remove_shared(tx, scope)?;
    Ok(())
}

/// Delete a folder subtree locally: the root, the folders under it, their
/// notes and attachments, and the deletions queued for those rows. What
/// makes "Leave" remove a folder whatever state its share columns are in.
pub(super) fn purge_local_subtree(db: &Db, root_id: &str) -> AppResult<()> {
    const SUBTREE_CTE: &str = "WITH RECURSIVE subtree(id) AS (
            SELECT ?1
            UNION ALL
            SELECT c.id FROM collections c JOIN subtree s ON c.parent_collection_id = s.id
        )";
    db.with_conn_mut(|conn| {
        let tx = conn.transaction()?;
        // Deletions queued for rows that are about to vanish.
        tx.execute(
            &format!(
                "{SUBTREE_CTE} DELETE FROM sync_items
                  WHERE kind = 'folder' AND state = 'retiring'
                    AND EXISTS(SELECT 1 FROM collections r
                                WHERE r.id = sync_items.row_id AND r.space_id = sync_items.space_id
                                  AND r.id IN (SELECT id FROM subtree))"
            ),
            params![root_id],
        )?;
        tx.execute(
            &format!(
                "{SUBTREE_CTE} DELETE FROM sync_items
                  WHERE kind = 'note' AND state = 'retiring'
                    AND EXISTS(SELECT 1 FROM notes r
                                WHERE r.id = sync_items.row_id AND r.space_id = sync_items.space_id
                                  AND r.parent_collection_id IN (SELECT id FROM subtree))"
            ),
            params![root_id],
        )?;
        // Children first, so a foreign key check cannot trip.
        tx.execute(
            &format!("{SUBTREE_CTE} DELETE FROM assets WHERE owning_note_id IN (SELECT id FROM notes WHERE parent_collection_id IN (SELECT id FROM subtree))"),
            params![root_id],
        )?;
        tx.execute(
            &format!("{SUBTREE_CTE} DELETE FROM notes WHERE parent_collection_id IN (SELECT id FROM subtree)"),
            params![root_id],
        )?;
        tx.execute(
            &format!("{SUBTREE_CTE} DELETE FROM collections WHERE id IN (SELECT id FROM subtree)"),
            params![root_id],
        )?;
        tx.commit()?;
        Ok(())
    })
}

/// The scopes this device holds as shared with it.
pub(crate) fn local_received_scopes(db: &Db) -> AppResult<Vec<String>> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id FROM spaces WHERE kind = 'shared' AND shared_by_me = 0 ORDER BY id",
        )?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// The scopes held locally that the server no longer lists for this
/// account: the owner stopped sharing the folder, or removed this member.
pub(super) fn scopes_to_purge<'a>(
    local_scopes: &'a [String],
    live_scopes: &HashSet<String>,
) -> Vec<&'a str> {
    local_scopes
        .iter()
        .filter(|scope| !live_scopes.contains(*scope))
        .map(String::as_str)
        .collect()
}

/// Remove the shared folders this account has lost. `live_scopes` must be
/// every shared collection the server lists for the account, from a listing
/// that ran to its end: a folder is removed for being absent from it, so a
/// partial list would remove folders that are still shared.
pub(crate) fn reconcile_revoked_shares(db: &Db, live_scopes: &HashSet<String>) -> AppResult<()> {
    let local_scopes = local_received_scopes(db)?;
    for scope in scopes_to_purge(&local_scopes, live_scopes) {
        purge_local_scope(db, scope)?;
    }
    let owned_scopes = local_owned_scopes(db)?;
    for scope in scopes_to_purge(&owned_scopes, live_scopes) {
        release_owned_scope(db, scope)?;
    }
    Ok(())
}

/// Before rows of a folder that was shared with this account are removed here,
/// because the user left it or because it, or a folder in it, was taken away,
/// keep the notes with unpushed edits ([`EDITED`]). Each becomes a note of the
/// user's own at the top of the vault, named after the shared folder it came
/// from, and goes up with the next sync. The folder's owner never sees it:
/// what was written here and never arrived is not lost with the access.
/// `under` narrows it to one folder's subtree.
///
/// The kept note is a new row, as a conflict copy is. Under its old id it
/// would stand in the way of the shared note if the folder came back. A note
/// that was never sent keeps its id: the folder never had it. Returns each
/// replaced note's old and new id.
pub(crate) fn keep_unpushed_notes(
    conn: &Connection,
    scope: &str,
    under: Option<&str>,
) -> AppResult<Vec<(String, String)>> {
    let folder: String = conn
        .query_row(
            "SELECT name FROM collections WHERE space_id = ?1 AND anchor = 1",
            params![scope],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_default();
    let unpushed: Vec<String> = {
        let mut stmt = conn.prepare(&format!(
            "SELECT id FROM notes
              WHERE space_id = ?1 AND {EDITED}
                AND (?2 IS NULL OR parent_collection_id IN (
                    WITH RECURSIVE subtree(id) AS (
                        SELECT ?2
                        UNION ALL
                        SELECT c.id FROM collections c
                          JOIN subtree s ON c.parent_collection_id = s.id
                    )
                    SELECT id FROM subtree))"
        ))?;
        let rows = stmt.query_map(params![scope, under], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let mut kept_as = Vec::new();
    for old in &unpushed {
        // Never sent: nobody else has its id, and it keeps it. A note that
        // waits for where it was moved has no item here either, and was.
        let sent = conn.query_row(
            &format!(
                "SELECT claim != 'home' OR {} FROM notes WHERE id = ?1",
                has_live_sql("note", "?1")
            ),
            params![old],
            |r| r.get::<_, bool>(0),
        )?;
        let kept = if sent {
            format!("note_{}", uuid::Uuid::new_v4())
        } else {
            old.clone()
        };
        if sent {
            conn.execute(
                "INSERT INTO notes (id, parent_collection_id, title, body, position, created,
                                    modified, trashed_at, yrs_state,
                                    note_kind, tags_state, plugin_data_state, payload_schema)
                 SELECT ?2, NULL, title || ' (unsynced, from ' || ?3 || ')', body, position,
                        created, modified, trashed_at, yrs_state,
                        note_kind, tags_state, plugin_data_state, payload_schema
                   FROM notes WHERE id = ?1",
                params![old, kept, folder],
            )?;
            conn.execute(
                "INSERT INTO note_tags(note_id, tag) SELECT ?2, tag FROM note_tags WHERE note_id = ?1",
                params![old, kept],
            )?;
            mindstream_storage_core::favourites::carry(conn, old, &kept)?;
        } else {
            conn.execute(
                "UPDATE notes
                    SET parent_collection_id = NULL, space_id = 'vault', rev = rev + 1,
                        title = title || ' (unsynced, from ' || ?2 || ')'
                  WHERE id = ?1",
                params![old, folder],
            )?;
        }
        // What it shows goes to the vault with it, under the same ids. The
        // folder's own rows go with the folder. An image the vault still has
        // from a deleted note is this one's now: without an owner on the
        // server, a new device leaves it out.
        conn.execute(
            "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created, modified,
                                space_id, content_hash, unknown_fields)
             SELECT id, ?2, mime_type, bytes, size, created, modified, 'vault', content_hash,
                    unknown_fields
               FROM assets
              WHERE space_id = ?3
                AND (owning_note_id = ?1
                     OR id IN (SELECT asset_id FROM asset_refs WHERE note_id = ?1))
             ON CONFLICT (space_id, id) DO UPDATE SET owning_note_id = excluded.owning_note_id
              WHERE assets.owning_note_id IS NULL",
            params![old, kept, scope],
        )?;
        if !sent {
            continue;
        }
        conn.execute(
            "INSERT OR IGNORE INTO asset_refs(asset_id, note_id)
             SELECT asset_id, ?2 FROM asset_refs WHERE note_id = ?1",
            params![old, kept],
        )?;
        conn.execute(
            "UPDATE note_versions SET note_id = ?2 WHERE note_id = ?1",
            params![old, kept],
        )?;
        conn.execute("DELETE FROM notes WHERE id = ?1", params![old])?;
        kept_as.push((old.clone(), kept));
    }
    if !unpushed.is_empty() {
        // A note on its way in from the vault is back where its item is. Not
        // so its images: an item another device deleted meanwhile would come
        // back as one to change, and the image could never go up.
        mindstream_storage_core::sharing::take_back_left_items(conn, "notes", "note")?;
        log::info!(
            "[sharing] kept {} note(s) with unpushed changes from {scope}",
            unpushed.len()
        );
    }
    Ok(kept_as)
}

/// Every scope this device holds a shared folder of.
pub(crate) fn local_shared_scopes(db: &Db) -> AppResult<Vec<String>> {
    let mut scopes = local_received_scopes(db)?;
    scopes.extend(local_owned_scopes(db)?);
    Ok(scopes)
}

/// [`forget_deleted_scope`] for a scope the server no longer has and that
/// no row here is in any more. Returns whether that was so.
pub(crate) fn forget_emptied_scope(db: &Db, scope: &str) -> AppResult<bool> {
    db.with_conn(|conn| {
        let in_use = scope_in_use(conn, scope)?;
        if !in_use {
            forget_deleted_scope(conn, scope)?;
        }
        Ok(!in_use)
    })
}

fn scope_in_use(conn: &Connection, scope: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM collections WHERE space_id = ?1)
             OR EXISTS(SELECT 1 FROM notes WHERE space_id = ?1)
             OR EXISTS(SELECT 1 FROM assets WHERE space_id = ?1)",
        params![scope],
        |r| r.get(0),
    )?)
}

/// The scopes of the folders this device holds as shared by this account.
fn local_owned_scopes(db: &Db) -> AppResult<Vec<String>> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id FROM spaces WHERE kind = 'shared' AND shared_by_me = 1 ORDER BY id",
        )?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

/// A folder this account shared is shared no more: another of its devices
/// stopped sharing it and the collection is gone. The rows are the owner's
/// own content, so they stay and are let go to the vault, where that
/// device's copies claim them by id and unpushed edits here merge in (see
/// `sync::claim`). Nothing is deleted on the server: there is nothing left
/// there to delete. If it was this device that stopped sharing it, see
/// [`ends_here`], there are no such copies, and the rows go up from here.
pub(crate) fn release_owned_scope(db: &Db, scope: &str) -> AppResult<()> {
    log::info!(
        "[sharing] shared folder {scope} is no longer shared; its rows go back to the vault"
    );
    db.with_conn_mut(|conn| {
        let tx = conn.transaction()?;
        let ended_here: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM moves_seen WHERE space_id = ?1 AND uid = ?1)",
            params![scope],
            |r| r.get(0),
        )?;
        if ended_here {
            // Not what waits for another space, which has it already.
            for (table, waits) in [
                ("collections", "claim != 'home'"),
                ("notes", "claim != 'home'"),
                (
                    "assets",
                    "owning_note_id IN (SELECT id FROM notes WHERE claim != 'home')",
                ),
            ] {
                tx.execute(
                    &format!(
                        "UPDATE {table} SET rev = rev + 1
                          WHERE space_id = ?1 AND ({waits}) IS NOT TRUE"
                    ),
                    params![scope],
                )?;
            }
        }
        tx.execute(
            "UPDATE collections SET anchor = 0 WHERE space_id = ?1",
            params![scope],
        )?;
        tx.execute(
            "DELETE FROM sync_items WHERE space_id = ?1 AND state = 'live'",
            params![scope],
        )?;
        for table in ["collections", "notes"] {
            tx.execute(
                &format!(
                    "UPDATE {table} SET space_id = 'vault', claim = 'home', {}
                      WHERE space_id = ?1",
                    unchanged(table)
                ),
                params![scope],
            )?;
        }
        // An attachment the vault has under the same id already is that one.
        tx.execute(
            &format!(
                "UPDATE OR IGNORE assets SET space_id = 'vault', {} WHERE space_id = ?1",
                unchanged("assets")
            ),
            params![scope],
        )?;
        tx.execute("DELETE FROM assets WHERE space_id = ?1", params![scope])?;
        forget_deleted_scope(&tx, scope)?;
        tx.commit()?;
        Ok(())
    })
}

/// Deal with the shared folders the server named as lost: ones the account
/// was taken out of, or whose collection was deleted. A folder that was
/// shared with this account is removed. A folder this account shares is the
/// owner's own content and goes back to the vault, see
/// [`release_owned_scope`].
pub(crate) fn purge_lost_shares(db: &Db, lost: &[String]) -> AppResult<()> {
    if lost.is_empty() {
        return Ok(());
    }
    for scope in local_received_scopes(db)?
        .iter()
        .filter(|scope| lost.contains(scope))
    {
        purge_local_scope(db, scope)?;
    }
    for scope in local_owned_scopes(db)?
        .iter()
        .filter(|scope| lost.contains(scope))
    {
        release_owned_scope(db, scope)?;
    }
    Ok(())
}

/// Stop sharing a folder the current user owns. The owner keeps the folder:
/// its subtree goes back into the vault as a personal folder. The shared
/// collection is deleted, which is what tells every other member's device
/// to drop its copy.
///
/// What the members pushed has to be here before the folder leaves the
/// shared space, since deleting the collection deletes what was not pulled.
/// So the caller syncs first, runs this with no other sync between, and
/// syncs again after, so that the vault copies go up and the owner's other
/// devices find them.
#[maybe_async::maybe_async]
pub async fn stop_sharing_synced(session: &Session<'_>, collection_id: &str) -> AppResult<()> {
    let Session {
        db,
        account,
        username,
        ..
    } = *session;

    let (scope, share_id, _, shared_by_me) =
        share_metadata(db, collection_id)?.unwrap_or((None, None, None, false));
    if !shared_by_me && scope.is_none() && share_id.is_none() {
        return Err(AppError::InvalidArg(
            "you're not sharing this folder".into(),
        ));
    }

    let cm = account
        .collection_manager()
        .map_err(|e| AppError::InvalidArg(format!("collection_manager: {e}")))?;
    // A sync does not fail for one shared folder it could not pull, so
    // this folder is pulled once more, and this time it has to work.
    if let Some(scope) = scope.as_deref() {
        crate::sync::scopes::pull_shared_folder(db, &cm, scope, Some(username)).await?;
    }

    // The collection first: deleting it is what takes the members' access
    // away. If that fails, nothing changes here and the folder still shows
    // as shared, so the owner sees the error and can try again. If the
    // local step fails after it, the next sync finds the collection gone
    // and gives the folder back to the vault all the same.
    let uid = scope.as_deref().or(share_id.as_deref());
    if let Some(uid) = uid {
        delete_space(db, &cm, uid).await?;
    }

    db.with_conn_mut(|conn| {
        let tx = conn.transaction()?;
        detach_owner_share(&tx, collection_id)?;
        if let Some(uid) = uid {
            forget_deleted_scope(&tx, uid)?;
        }
        tx.commit()?;
        Ok(())
    })
}

/// Write down that this device is about to end the shared folder `scope`, in
/// `moves_seen` under the collection's own uid. If the answer is lost, or the
/// app ends before the folder is back in the vault, the next sync finds the
/// collection gone, and [`release_owned_scope`] has to know that no other
/// device sends the rows. A sync that finds it still there forgets this.
pub(crate) fn ends_here(conn: &Connection, scope: &str) -> AppResult<()> {
    conn.execute(
        "INSERT OR REPLACE INTO moves_seen
                (space_id, uid, moved_at, carry_gen, carry_depth, carried_at)
         VALUES (?1, ?1, ?2, 0, 0, 0)",
        params![scope, mindstream_storage_core::time::now_ms()],
    )?;
    Ok(())
}

/// Delete the collection of the shared folder `scope` on the server.
#[maybe_async::maybe_async]
pub(crate) async fn delete_space(db: &Db, cm: &CollectionManager, scope: &str) -> AppResult<()> {
    let Some(mut collection) = open_space(cm, scope).await? else {
        return Ok(());
    };
    // Without its name, as `ItemMeta::for_delete` leaves it out.
    collection
        .set_meta(&ItemMetadata::new())
        .and_then(|()| collection.delete())
        .map_err(|e| AppError::InvalidArg(format!("mark {scope} deleted: {e}")))?;
    db.with_conn(|conn| ends_here(conn, scope))?;
    cm.upload(&collection, None)
        .await
        .map_err(|e| crate::error::from_server(format_args!("delete {scope}"), e))
}

/// The deletes queued for a shared collection that is gone, and the space
/// once no row is in it. Its items went with it. Left queued, they name a
/// space with work to send on every sync, which then never finds it. A row
/// this device moved out of it and has not sent yet still goes up saying
/// where it came from, see `sync::claim`.
pub(super) fn forget_deleted_scope(conn: &Connection, scope: &str) -> AppResult<()> {
    for (table, kind) in [("notes", "note"), ("collections", "folder")] {
        conn.execute(
            &format!(
                "UPDATE {table} SET from_space = t.space_id, from_uid = t.uid
                   FROM sync_items t
                  WHERE t.kind = ?2 AND t.row_id = {table}.id AND t.space_id = ?1
                    AND t.state = 'retiring' AND t.deleted_at IS NULL
                    AND NOT {}
                    AND {table}.claim = 'home' AND {table}.space_id != ?1",
                has_live_sql(kind, &format!("{table}.id"))
            ),
            params![scope, kind],
        )?;
    }
    conn.execute(
        "DELETE FROM sync_items WHERE space_id = ?1 AND state = 'retiring'",
        params![scope],
    )?;
    if scope_in_use(conn, scope)? {
        conn.execute(
            "UPDATE spaces SET stoken = NULL, holds = 0 WHERE id = ?1",
            params![scope],
        )?;
    } else {
        mindstream_storage_core::spaces::remove_shared(conn, scope)?;
    }
    Ok(())
}
