//! Which space a local row belongs to, and when another may take it over.
//!
//! A pulled item says which local row it is by the id in its payload. Ids
//! travel with rows from space to space, which is what lets a note keep its
//! history and its open editors when its folder is shared. It also means
//! that whoever can write to one space can send an item that carries the id
//! of a row in another: a member of a shared folder, naming one of your own
//! notes. Applied by id alone, that item would overwrite the note and move
//! it into their folder.
//!
//! So an item may write a row that is in its own space, or one that is on
//! its way out of another. The second case is a row moving between spaces
//! as a second device sees it: the old home deletes the row's item, and the
//! new home has an item with the same id. The row may be claimed once the
//! old home has said it is gone, and not before.

use super::*;

/// Whether an item pulled from the space `scope` may write the row `id` of
/// `table`.
///
/// * There is no such row: yes, it is new here.
/// * The row is in that same space: yes. What two items of one space do
///   with one id is that space's business, as it always was.
/// * The row is in another space, has no item there any more and was let go
///   by that space (`released`, see [`apply_remote_delete`]): yes.
/// * Anything else: no. The row has an item in another space, or was put in
///   another space on this device and is waiting to be uploaded there. A
///   note that stays refused is one moved to two spaces at once, which
///   [`make_way_for`] settles.
///
/// `table` is always a crate-internal literal, never user input.
pub(super) fn may_claim(
    conn: &Connection,
    table: &str,
    id: &str,
    scope: Option<&str>,
) -> AppResult<bool> {
    let home: Option<(Option<String>, Option<String>, bool)> = conn
        .query_row(
            &format!("SELECT share_scope_id, etebase_uid, released FROM {table} WHERE id = ?1"),
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)),
        )
        .optional()?;
    Ok(match home {
        None => true,
        Some((home_scope, _, _)) if home_scope.as_deref() == scope => true,
        Some((_, None, true)) => true,
        Some(_) => false,
    })
}

/// Where a space stands when two of them have an item for one note: the
/// vault before a folder this account shares, before one shared with it.
/// Only the account can write to its vault, and it decides what its own
/// folders hold. Two of a kind go by their uid, so that every device picks
/// the same one.
fn standing<'a>(conn: &Connection, scope: Option<&'a str>) -> AppResult<(u8, &'a str)> {
    let Some(scope) = scope else {
        return Ok((0, ""));
    };
    let received = crate::sharing::is_received_scope(conn, scope)?;
    Ok((if received { 2 } else { 1 }, scope))
}

/// Settle a note that two devices of this account moved to different
/// spaces while apart. Each space then has an item for it, each device
/// refuses the other's, and the note is split: the two halves stop
/// exchanging edits, and nothing says so.
///
/// `scope` is the space of the refused item. When it stands before the
/// space the row `id` is in, see [`standing`], the row makes way: what it
/// holds stays in its own space as a conflict copy, a note of its own, and
/// its item there is queued for deletion. The refused item then finds no
/// row and creates the note. Every device ends up with the note in one
/// space and the copy in the other.
///
/// Nothing of the row goes into the item's space, so an item somebody put
/// there under the id of a note that is not theirs gets none of it. A row
/// in a folder shared with this account stays: that folder is not this
/// account's to tidy.
///
/// Returns whether the row made way.
pub(super) fn make_way_for(
    conn: &mut Connection,
    id: &str,
    scope: Option<&str>,
) -> AppResult<bool> {
    type Row = (Option<String>, Option<String>, String);
    let row: Option<Row> = conn
        .query_row(
            "SELECT share_scope_id, etebase_uid, title FROM notes WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((Some(home), uid, title)) = row else {
        return Ok(false);
    };
    let at_home = standing(conn, Some(&home))?;
    if at_home.0 != 1 || standing(conn, scope)? >= at_home {
        return Ok(false);
    }
    // From the item that makes way: two devices that settle it make one
    // copy, and the same note settled a second time gets another.
    let copy = derived_id("note", &[id, &home, uid.as_deref().unwrap_or("")]);
    let now = Utc::now();
    let title = format!(
        "{title} (conflict, {}, {})",
        auth::device_name(),
        now.format("%Y-%m-%d")
    );

    let tx = conn.transaction()?;
    let made = tx.execute(
        "INSERT OR IGNORE INTO notes
                (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, dirty, payload_schema, favourite, note_kind,
                 tags_state, share_scope_id)
         SELECT ?2, parent_collection_id, ?3, body, position, created, ?4, trashed_at,
                yrs_state, 1, payload_schema, favourite, note_kind, tags_state,
                share_scope_id
           FROM notes WHERE id = ?1",
        params![id, copy, title, now.to_rfc3339()],
    )?;
    if made == 0 {
        return Ok(false);
    }
    tx.execute(
        "INSERT INTO note_tags(note_id, tag) SELECT ?2, tag FROM note_tags WHERE note_id = ?1",
        params![id, copy],
    )?;
    tx.execute(
        "UPDATE note_versions SET note_id = ?2 WHERE note_id = ?1",
        params![id, copy],
    )?;
    // The note's attachments have the same ids in both spaces, and a row is
    // in one of them. The copy gets them under ids of its own, and the rows
    // leave with the note.
    let attached: Vec<(String, Option<String>)> = {
        let mut stmt = tx.prepare(
            "SELECT id, etebase_uid FROM assets
              WHERE share_scope_id IS ?2
                AND (owning_note_id = ?1
                     OR id IN (SELECT asset_id FROM asset_refs WHERE note_id = ?1))",
        )?;
        let rows = stmt.query_map(params![id, home], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (asset, asset_uid) in attached {
        let own = derived_id("asset", &[&asset, &copy]);
        tx.execute(
            "INSERT OR IGNORE INTO assets(id, owning_note_id, mime_type, bytes, size, created,
                                          modified, share_scope_id, content_hash, dirty)
             SELECT ?2, ?3, mime_type, bytes, size, created, ?4, share_scope_id, content_hash, 1
               FROM assets WHERE id = ?1",
            params![asset, own, copy, now.to_rfc3339()],
        )?;
        mindstream_storage_core::sharing::rewrite_note_asset_id(&tx, &copy, &asset, &own)?;
        mindstream_storage_core::assets::add_ref(&tx, &own, &copy)?;
        // Another note here that shows it goes over to the new one too. Left
        // behind under the old id, the row would keep out the attachment
        // the note brings from the other space.
        let also_shown_in: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT note_id FROM asset_refs WHERE asset_id = ?1 AND note_id NOT IN (?2, ?3)",
            )?;
            let rows = stmt.query_map(params![asset, id, copy], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for other in also_shown_in {
            mindstream_storage_core::sharing::rewrite_note_asset_id(&tx, &other, &asset, &own)?;
            mindstream_storage_core::assets::add_ref(&tx, &own, &other)?;
        }
        if let Some(uid) = asset_uid {
            mindstream_storage_core::tombstones::queue_tombstone(&tx, "asset", &uid)?;
        }
        tx.execute("DELETE FROM assets WHERE id = ?1", params![asset])?;
    }
    if let Some(uid) = uid {
        // Without the row it belonged to: a revision of it that this device
        // has not seen is not for the note the other space brings.
        tx.execute(
            "INSERT OR IGNORE INTO tombstones (kind, etebase_uid, queued_at, share_scope_id)
             VALUES ('note', ?1, ?2, ?3)",
            params![uid, now.to_rfc3339(), home],
        )?;
    }
    tx.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
    tx.commit()?;
    Ok(true)
}

/// Where the notes are kept whose items a space's pull gave up on.
fn passed_over_key(stoken_key: &str) -> String {
    format!("passed:{stoken_key}")
}

/// Remember that the pull of `stoken_key` gave up on its items for the
/// notes `ids`, whose rows were at home in another space. See
/// [`come_back_for`].
pub(super) fn note_passed_over(
    conn: &Connection,
    stoken_key: &str,
    ids: &[String],
) -> AppResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO sync_state (kind, stoken) VALUES (?1, ?2)
         ON CONFLICT(kind) DO UPDATE SET stoken = stoken || char(10) || excluded.stoken",
        params![passed_over_key(stoken_key), ids.join("\n")],
    )?;
    Ok(())
}

/// The note under the item `uid` of `scope` is about to go from that space,
/// or to be let go by it. A space whose item for the same note was given up
/// on can have the note now, and nothing would bring that item again: its
/// cursor has moved past it. So that space is pulled whole by the next
/// sync. The account's cursor goes too, and waits behind a hold, or the
/// next sync would not visit a space the server has not changed since.
///
/// This is how a member of two folders gets a note that its owner settled
/// into the second, see [`make_way_for`]: the member cannot make way.
fn come_back_for(conn: &Connection, uid: &str, scope: Option<&str>) -> AppResult<()> {
    let waiting: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT s.kind FROM sync_state s
               JOIN notes n ON n.etebase_uid = ?1 AND n.share_scope_id IS ?2
              WHERE s.kind LIKE 'passed:%'
                AND instr(char(10) || s.stoken || char(10), char(10) || n.id || char(10)) > 0",
        )?;
        let rows = stmt.query_map(params![uid, scope], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for passed in waiting {
        let stoken_key = &passed["passed:".len()..];
        conn.execute(
            "UPDATE sync_state SET stoken = NULL WHERE kind = ?1",
            params![stoken_key],
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO sync_state (kind, stoken) VALUES (?1, '0')",
            params![held_key(stoken_key)],
        )?;
        conn.execute("DELETE FROM sync_state WHERE kind = ?1", params![passed])?;
        forget_account_cursor(conn)?;
    }
    Ok(())
}

/// An id made from `parts`, the same on every device that makes it.
fn derived_id(prefix: &str, parts: &[&str]) -> String {
    let digest = <Sha256 as sha2::Digest>::digest(parts.join("\n"));
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    format!("{prefix}_{}", uuid::Uuid::from_bytes(bytes))
}

/// What became of a pulled item.
pub(super) enum Pulled<T> {
    /// It was applied, or there was nothing to apply.
    Done(T),
    /// The row it names has its home in another space. The pull keeps the
    /// item and tries again once every space has been pulled, by when a row
    /// that is moving will have been let go.
    Refused,
}

/// Apply a server-side deletion of the item `etebase_uid` of the space
/// `scope` to `table`.
///
/// Edit-wins-over-delete: a row with unpushed local edits (`dirty = 1`) is
/// never destroyed by a remote tombstone. Instead we *detach* it — drop the
/// server identity (`etebase_uid`/`etebase_etag`) but keep the row and its
/// dirty flag — so the next push re-homes it. This makes re-home
/// non-destructive: when a shared folder's items are tombstoned out of the
/// vault and recreated in a scope, a device holding offline edits detaches its
/// vault copy here, then the scope pull reclaims that same row by stable `id`
/// and CRDT-merges the edits in (see `apply_note_payload`). It also turns a
/// genuine delete-vs-offline-edit conflict into a resurrection of the edited
/// copy rather than a silent loss. A clean row is a real delete and is removed.
///
/// A detached row is marked `released`. That is the old home saying the row
/// is gone from it, which is what lets another space claim it, see
/// [`may_claim`]. The mark is taken off by whatever gives the row an item
/// again or a space to go to.
///
/// Only a row of the space the deletion came from is touched. An item's uid
/// means nothing outside its own collection.
///
/// An asset gets one more exception: a clean asset that a note here still
/// references from its body or live CRDT is kept and re-uploaded, the same
/// way an edited row is. The device that deleted it judged from its own copy
/// of the note, which can lag this one (its rendered body predating the
/// image, say), and bytes deleted on that judgement are gone for everyone.
/// An image someone really removed is gone from the note's live content by
/// the time its delete arrives, because a pull applies notes before assets,
/// so it is still deleted here.
///
/// `table` is always a crate-internal literal ("notes"/"collections"/
/// "assets"), never user input, so the format! is injection-safe.
pub(super) fn apply_remote_delete(
    conn: &Connection,
    table: &str,
    etebase_uid: &str,
    scope: Option<&str>,
) -> AppResult<()> {
    if table == "notes" {
        come_back_for(conn, etebase_uid, scope)?;
        // A note that outlives its delete goes up again as a new item. Its
        // attachments go up again with it: a device that pulled while the
        // note was gone passed them over, and nothing else brings them.
        conn.execute(
            "UPDATE assets SET dirty = 1
              WHERE share_scope_id IS ?2
                AND (owning_note_id IN (SELECT id FROM notes
                                         WHERE etebase_uid = ?1 AND share_scope_id IS ?2
                                           AND dirty = 1)
                     OR id IN (SELECT r.asset_id FROM asset_refs r
                                 JOIN notes n ON n.id = r.note_id
                                WHERE n.etebase_uid = ?1 AND n.share_scope_id IS ?2
                                  AND n.dirty = 1))",
            params![etebase_uid, scope],
        )?;
    }
    let drawn_by = if table == "assets" {
        note_still_drawing(conn, etebase_uid, scope)?
    } else {
        None
    };
    if let Some(note_id) = &drawn_by {
        // An asset that is uploaded again goes up under a note that still
        // shows it. The note that created it may be the one just deleted,
        // which left `owning_note_id` NULL, and a dirty asset without an
        // owner is never uploaded. Or it is still here and no longer shows
        // the asset: once it is deleted, other devices skip an asset that
        // names it.
        conn.execute(
            "UPDATE assets SET owning_note_id = ?3
             WHERE etebase_uid = ?1 AND share_scope_id IS ?2",
            params![etebase_uid, scope, note_id],
        )?;
    }
    let detached = conn.execute(
        &format!(
            "UPDATE {table} SET etebase_uid = NULL, etebase_etag = NULL, released = 1
             WHERE etebase_uid = ?1 AND share_scope_id IS ?2 AND dirty = 1"
        ),
        params![etebase_uid, scope],
    )?;
    if detached > 0 {
        return Ok(());
    }
    if drawn_by.is_some() {
        conn.execute(
            "UPDATE assets SET etebase_uid = NULL, etebase_etag = NULL, released = 1, dirty = 1
             WHERE etebase_uid = ?1 AND share_scope_id IS ?2",
            params![etebase_uid, scope],
        )?;
        log::warn!(
            "[sync] kept asset item {etebase_uid}: deleted remotely but a note here still shows it; re-uploading"
        );
        return Ok(());
    }
    if table == "collections" && keep_unpushed_notes_under(conn, etebase_uid, scope)? {
        return Ok(());
    }
    conn.execute(
        &format!("DELETE FROM {table} WHERE etebase_uid = ?1 AND share_scope_id IS ?2"),
        params![etebase_uid, scope],
    )?;
    Ok(())
}

/// Deleting a folder's row deletes the rows of everything in it, and a
/// note in it may have unpushed changes. Returns whether the folder was
/// kept for that reason, and then nothing is to be deleted.
///
/// In a folder shared with this account the notes become the user's own,
/// see [`crate::sharing::keep_unpushed_notes`], and the folder goes: it is
/// gone or no longer shared. Anywhere else the folder is let go. The delete
/// may be one half of a move, and then the folder's copy in the other space
/// claims the row with its notes still in it. If it was a delete, the
/// folder goes up again with them, see [`reupload_unclaimed_folders`]: an
/// edit wins over a delete.
fn keep_unpushed_notes_under(
    conn: &Connection,
    etebase_uid: &str,
    scope: Option<&str>,
) -> AppResult<bool> {
    let folder: Option<String> = conn
        .query_row(
            "SELECT id FROM collections WHERE etebase_uid = ?1 AND share_scope_id IS ?2",
            params![etebase_uid, scope],
            |r| r.get(0),
        )
        .optional()?;
    let Some(folder) = folder else {
        return Ok(false);
    };
    if let Some(scope) = scope {
        if crate::sharing::is_received_scope(conn, scope)? {
            crate::sharing::keep_unpushed_notes(conn, scope, Some(&folder))?;
            return Ok(false);
        }
    }
    let unpushed: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM notes
          WHERE dirty = 1 AND parent_collection_id IN (
                WITH RECURSIVE subtree(id) AS (
                    SELECT ?1
                    UNION ALL
                    SELECT c.id FROM collections c
                      JOIN subtree s ON c.parent_collection_id = s.id
                )
                SELECT id FROM subtree))",
        params![folder],
        |r| r.get(0),
    )?;
    if unpushed {
        conn.execute(
            "UPDATE collections
                SET etebase_uid = NULL, etebase_etag = NULL, released = 1
              WHERE id = ?1",
            params![folder],
        )?;
    }
    Ok(unpushed)
}

/// Once every space has been pulled and the items that waited have been
/// applied, a folder that was let go for the notes in it and that no space
/// claimed was deleted, not moved. It goes up again with those notes. Until
/// here it was not marked changed, so a space claiming it gives it that
/// space's name and place.
pub(super) fn reupload_unclaimed_folders(conn: &Connection) -> AppResult<()> {
    conn.execute(
        "UPDATE collections SET dirty = 1
          WHERE released = 1 AND etebase_uid IS NULL AND dirty = 0",
        [],
    )?;
    Ok(())
}

/// A note whose current content still references the asset row behind item
/// `etebase_uid`, see [`crate::assets::live_note_references_asset`].
fn note_still_drawing(
    conn: &Connection,
    etebase_uid: &str,
    scope: Option<&str>,
) -> AppResult<Option<String>> {
    let asset_id: Option<String> = conn
        .query_row(
            "SELECT id FROM assets WHERE etebase_uid = ?1 AND share_scope_id IS ?2",
            params![etebase_uid, scope],
            |r| r.get(0),
        )
        .optional()?;
    match asset_id {
        Some(id) => Ok(crate::assets::live_note_referencing_asset(
            conn, &id, scope,
        )?),
        None => Ok(None),
    }
}
