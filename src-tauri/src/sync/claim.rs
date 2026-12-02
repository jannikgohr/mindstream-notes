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
//!
//! One thing more lets a row go: the account's own word. Every move
//! between spaces that a device of this account makes is written down and
//! synced through the vault, which nobody else can write (see
//! `mindstream_storage_core::placements`). When two devices move one row
//! to two spaces while apart, each space has an item for it and neither
//! old home ever lets go. The later record says where the account wants
//! the row, and an item of that space takes it from the space the move
//! that lost put it in, see [`follow_record`]. An item of any other space never
//! does, whatever it carries.

use super::*;

/// Whether an item pulled from the space `scope` may write the row `id` of
/// `table`.
///
/// * There is no such row: yes, it is new here.
/// * The row is in that same space: yes. What two items of one space do
///   with one id is that space's business, as it always was.
/// * The row is in another space, has no item there any more and was let go
///   by that space (`released`, see [`apply_remote_delete`]): yes. A row
///   that was let go for one space in particular only for that one.
/// * Anything else: no. The row has an item in another space, or was put in
///   another space on this device and is waiting to be uploaded there.
///   [`follow_record`] lets such a row go first where the account moved it
///   to the item's space.
///
/// `table` is always a crate-internal literal, never user input.
pub(super) fn may_claim(
    conn: &Connection,
    table: &str,
    id: &str,
    scope: Option<&str>,
) -> AppResult<bool> {
    let home: Option<(Option<String>, Option<String>, i64)> = conn
        .query_row(
            &format!("SELECT share_scope_id, etebase_uid, released FROM {table} WHERE id = ?1"),
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(match home {
        None => true,
        Some((home_scope, _, _)) if home_scope.as_deref() == scope => true,
        // Let go for the space its record names, and for no other. An
        // item of a space whose move lost would otherwise take it first.
        // For the same reason no row that was let go is claimed by a space
        // a record of the account named and lost with: the delete that let
        // it go was the other half of that move, and the row goes up again
        // where it is.
        Some((_, None, released)) if released != 0 => {
            match mindstream_storage_core::placements::of(conn, id)? {
                Some(record) if released >= WAITS => record.scope.as_deref() == scope,
                Some(record) => !record.lost.contains(&scope.map(str::to_string)),
                None => true,
            }
        }
        Some(_) => false,
    })
}

/// `released` from this value up: the row was let go for the item of the
/// space its record names, see [`let_go_of_contents`]. Nothing sends it
/// anywhere while it waits. The value counts the syncs it has waited, up to
/// [`WAITED_OUT`].
pub(super) const WAITS: i64 = 3;
/// A row that has waited this long has no item coming, and follows its
/// folder, see [`carry_waited_out_rows`].
const WAITED_OUT: i64 = WAITS + 3;

/// Let the row `id` of `table` go to the space `scope`, whose item for it
/// is about to be applied, when that is where the account last moved it
/// and the row is still where a move of the account that lost had put it.
/// The item then claims it as it would a row its old home had deleted,
/// see [`may_claim`]: content is merged and the row lands where the item
/// has it.
///
/// The item the row has in the space it leaves is queued for deletion, as
/// a move on this device would queue it. What the row holds and the item
/// lacks goes up to the new space (`apply_at`). The row is not marked
/// changed for it: its name and place are not this device's to push over
/// what others have set since. What
/// belongs to the row has items in the space it leaves too, and nothing
/// there to let it go. A note's attachments go ahead to the new space. What
/// is in a folder goes with it, see [`let_go_of_contents`]. All of it
/// in one transaction, so that a sync cut short leaves nothing half moved.
///
/// Never into a folder this account can only read (`writable` false). Such
/// a folder takes what the server has and keeps nothing of the row, and the
/// item the row has where it is would be deleted with what only it holds.
///
/// Returns whether the row was let go. `table` is a crate-internal
/// literal.
pub(super) fn follow_record(
    conn: &Connection,
    table: &str,
    id: &str,
    scope: Option<&str>,
    writable: bool,
) -> AppResult<bool> {
    if !writable {
        return Ok(false);
    }
    let Some(record) = mindstream_storage_core::placements::of(conn, id)? else {
        return Ok(false);
    };
    if record.scope.as_deref() != scope {
        return Ok(false);
    }
    let row: Option<(Option<String>, Option<String>)> = conn
        .query_row(
            &format!("SELECT share_scope_id, etebase_uid FROM {table} WHERE id = ?1"),
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((home, uid)) = row else {
        return Ok(false);
    };
    // Only from where a move of the account that lost had it. Wherever
    // else the row is, somebody else moved it there since.
    if home.as_deref() == scope || !record.taken_from.contains(&home) {
        return Ok(false);
    }
    let tx = conn.unchecked_transaction()?;
    if let Some(uid) = uid {
        let kind = if table == "notes" { "note" } else { "folder" };
        mindstream_storage_core::tombstones::queue_tombstone(&tx, kind, &uid)?;
    }
    tx.execute(
        &format!(
            "UPDATE {table}
                SET etebase_uid = NULL, etebase_etag = NULL, released = 1
              WHERE id = ?1"
        ),
        params![id],
    )?;
    if table == "notes" {
        mindstream_storage_core::sharing::rehome_assets_for_notes(&tx, &[id.to_string()], scope)?;
    } else {
        let_go_of_contents(&tx, id, home.as_deref(), scope)?;
    }
    tx.commit()?;
    log::info!("[sync] {table} row {id} follows the account's move to another space");
    Ok(true)
}

/// The folder `root` is leaving `home` for `target`, and what is in it
/// goes along, see [`follow_record`]: the folders and notes under it that
/// are in `home` too, and the notes' attachments.
///
/// The records say which of them the device that moved the folder there
/// carried: those whose own record names `target`. That device sends an
/// item for each, so they are let go and wait for it ([`WAITS`]), and the
/// item claims them like any row that is moving. The others it never saw:
/// made here since, or carried here by the move that lost. No item is
/// coming for them, so this device takes them to `target` itself and
/// writes that down as a carry. What is under a folder that waits waits
/// with it, so that nothing goes up before the folder it is in.
///
/// Not a row whose own record names a third space. Its own move is settled
/// on its own, and it stays with what is under it.
fn let_go_of_contents(
    conn: &Connection,
    root: &str,
    home: Option<&str>,
    target: Option<&str>,
) -> AppResult<()> {
    // `waits` is 1 for a row the other device carried, or under one.
    // `depth` counts the folders up to the one that moved.
    const CONTENTS: &str = "WITH RECURSIVE carried(id) AS (
            SELECT id FROM placements WHERE share_scope_id IS ?2
        ), keeps(id) AS (
            SELECT id FROM placements
             WHERE share_scope_id IS NOT ?2 AND share_scope_id IS NOT ?3
        ), subtree(id, waits, depth) AS (
            SELECT ?1, 0, 0
            UNION ALL
            SELECT c.id, s.waits OR c.id IN (SELECT id FROM carried), s.depth + 1
              FROM collections c JOIN subtree s ON c.parent_collection_id = s.id
             WHERE c.share_scope_id IS ?3 AND c.share_id IS NULL
               AND c.id NOT IN (SELECT id FROM keeps)
        ), folders(id, waits, depth) AS (
            SELECT id, waits, depth FROM subtree WHERE id != ?1
        ), going(id, waits, depth) AS (
            SELECT n.id, s.waits OR n.id IN (SELECT id FROM carried), s.depth + 1
              FROM notes n JOIN subtree s ON s.id = n.parent_collection_id
             WHERE n.share_scope_id IS ?3 AND n.id NOT IN (SELECT id FROM keeps)
        ), attached(id, depth) AS (
            SELECT a.id, 0 FROM assets a
             WHERE a.share_scope_id IS ?3
               AND (a.owning_note_id IN (SELECT id FROM going WHERE waits)
                    OR a.id IN (SELECT asset_id FROM asset_refs
                                 WHERE note_id IN (SELECT id FROM going WHERE waits)))
        )";
    let leaving = params![root, target, home];
    let rows = |sql: &str| -> AppResult<Vec<(String, i64)>> {
        let mut stmt = conn.prepare(&format!("{CONTENTS} SELECT id, depth FROM {sql}"))?;
        let rows = stmt.query_map(leaving, |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    };
    // Read before anything is written: the records written below would
    // make every row look carried.
    let waiting = [
        ("assets", "asset", rows("attached")?),
        ("notes", "note", rows("going WHERE waits")?),
        ("collections", "folder", rows("folders WHERE waits")?),
    ];
    let taken = [
        ("notes", "note", rows("going WHERE NOT waits")?),
        ("collections", "folder", rows("folders WHERE NOT waits")?),
    ];
    let retire = |table: &str, kind: &str, id: &str| -> AppResult<()> {
        let uid: Option<String> = conn.query_row(
            &format!("SELECT etebase_uid FROM {table} WHERE id = ?1"),
            params![id],
            |r| r.get(0),
        )?;
        if let Some(uid) = uid {
            mindstream_storage_core::tombstones::queue_tombstone(conn, kind, &uid)?;
        }
        Ok(())
    };
    for (table, kind, ids) in &waiting {
        for (id, _) in ids {
            retire(table, kind, id)?;
            conn.execute(
                &format!(
                    "UPDATE {table}
                        SET etebase_uid = NULL, etebase_etag = NULL, released = {WAITS}
                      WHERE id = ?1"
                ),
                params![id],
            )?;
        }
    }
    for (table, kind, ids) in &taken {
        for (id, depth) in ids {
            retire(table, kind, id)?;
            conn.execute(
                &format!(
                    "UPDATE {table}
                        SET share_scope_id = ?2, etebase_uid = NULL, etebase_etag = NULL,
                            released = 0, dirty = 1
                      WHERE id = ?1"
                ),
                params![id, target],
            )?;
            carried_here(conn, id, target, *depth)?;
        }
    }
    let notes: Vec<String> = taken[0].2.iter().map(|(id, _)| id.clone()).collect();
    mindstream_storage_core::sharing::rehome_assets_for_notes(conn, &notes, target)?;
    Ok(())
}

/// Write down that this device took the row `id` to `scope` on behalf of
/// a folder move it follows: a carry by the folder `depth` levels up.
fn carried_here(conn: &Connection, id: &str, scope: Option<&str>, depth: i64) -> AppResult<()> {
    conn.execute(
        "INSERT INTO placements
            (id, share_scope_id, moved_at, carried_at, depth, gen, nonce, dirty)
         VALUES (?1, ?2, 0, ?3, ?4, 1, ?5, 1)
         ON CONFLICT(id) DO UPDATE SET
            share_scope_id = excluded.share_scope_id,
            carried_at = MAX(excluded.carried_at, carried_at + 1),
            depth = excluded.depth, gen = seen_gen + 1, deleted = 0, strays = '[]',
            nonce = excluded.nonce, taken_from = '[]', dirty = 1",
        params![
            id,
            scope,
            Utc::now().timestamp_millis(),
            depth,
            uuid::Uuid::new_v4().to_string()
        ],
    )?;
    Ok(())
}

/// A row that waited for an item of the space its record names
/// ([`WAITS`]) counts one more sync. One that has waited [`WAITED_OUT`]
/// has none coming: the device that carried it deleted it since, say. It
/// goes where its folder is and is sent from here. Not into a folder this
/// account can only read, which would drop it. There, and with a folder
/// that is not elsewhere after all, it is an ordinary row that was let go
/// again, see [`apply_remote_delete`].
pub(super) fn carry_waited_out_rows(conn: &mut Connection) -> AppResult<()> {
    // Of the row of table `t`: its folder is in another space, and one
    // this account can write to.
    let parent_elsewhere = |t: &str| {
        format!(
            "{t}.released >= {WAITED_OUT} AND {t}.etebase_uid IS NULL
             AND {t}.parent_collection_id IS NOT NULL AND {t}.trashed_at IS NULL
             AND EXISTS(SELECT 1 FROM collections p
                         WHERE p.id = {t}.parent_collection_id AND p.released = 0
                           AND p.share_scope_id IS NOT {t}.share_scope_id
                           AND NOT EXISTS(SELECT 1 FROM placements r
                                           WHERE r.id = {t}.id
                                             AND r.share_scope_id IS NOT p.share_scope_id)
                           AND NOT EXISTS(SELECT 1 FROM collections o
                                           WHERE o.share_scope_id = p.share_scope_id
                                             AND o.shared_role = 'read_only'
                                             AND COALESCE(o.shared_by_me, 0) = 0))"
        )
    };
    let parent_scope = |t: &str| {
        format!(
            "(SELECT p.share_scope_id FROM collections p WHERE p.id = {t}.parent_collection_id)"
        )
    };
    let tx = conn.transaction()?;
    for table in ["collections", "notes", "assets"] {
        tx.execute(
            &format!("UPDATE {table} SET released = released + 1 WHERE released >= {WAITS}"),
            [],
        )?;
    }
    // A folder first, so that what is in it finds it in its new space, and
    // as often as there are folders one inside the other. Each is a carry
    // by the folder it is in, and written down as one.
    loop {
        let folders: Vec<(String, Option<String>)> = {
            let mut stmt = tx.prepare(&format!(
                "SELECT id, {} FROM collections WHERE {}",
                parent_scope("collections"),
                parent_elsewhere("collections")
            ))?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        if folders.is_empty() {
            break;
        }
        for (id, scope) in folders {
            tx.execute(
                "UPDATE collections SET share_scope_id = ?2, released = 0, dirty = 1
                  WHERE id = ?1",
                params![id, scope],
            )?;
            carried_here(&tx, &id, scope.as_deref(), 1)?;
        }
    }
    let notes: Vec<(String, Option<String>)> = {
        let mut stmt = tx.prepare(&format!(
            "SELECT id, {} FROM notes WHERE {}",
            parent_scope("notes"),
            parent_elsewhere("notes")
        ))?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (id, scope) in notes {
        tx.execute(
            "UPDATE notes SET share_scope_id = ?2, released = 0, dirty = 1 WHERE id = ?1",
            params![id, scope],
        )?;
        carried_here(&tx, &id, scope.as_deref(), 1)?;
        tx.execute(
            "UPDATE assets SET released = 1
              WHERE released >= ?2 AND (owning_note_id = ?1
                    OR id IN (SELECT asset_id FROM asset_refs WHERE note_id = ?1))",
            params![id, WAITS],
        )?;
        mindstream_storage_core::sharing::rehome_assets_for_notes(&tx, &[id], scope.as_deref())?;
    }
    // A row its own record sends somewhere else again was moved on purpose
    // while it waited. It goes on waiting, for the item of that space.
    for table in ["collections", "notes"] {
        tx.execute(
            &format!(
                "UPDATE {table} SET released = {WAITS}
                  WHERE released >= {WAITED_OUT}
                    AND EXISTS(SELECT 1 FROM placements r
                                WHERE r.id = {table}.id
                                  AND r.share_scope_id IS NOT {table}.share_scope_id)"
            ),
            [],
        )?;
    }
    for table in ["collections", "notes", "assets"] {
        tx.execute(
            &format!("UPDATE {table} SET released = 1 WHERE released >= {WAITED_OUT}"),
            [],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// The item `uid` of `scope` is queued for deletion here, as the old half
/// of a move this device made, and the account's record now says the row
/// `id` belongs in `scope` after all: the move lost. The item is kept, so
/// that it can take the row back, see [`follow_record`].
pub(super) fn keep_item_the_record_names(
    conn: &Connection,
    table: &str,
    id: &str,
    uid: &str,
    scope: Option<&str>,
) -> AppResult<()> {
    let Some(record) = mindstream_storage_core::placements::of(conn, id)? else {
        return Ok(());
    };
    let home: Option<Option<String>> = conn
        .query_row(
            &format!("SELECT share_scope_id FROM {table} WHERE id = ?1"),
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(home) = home else {
        return Ok(());
    };
    if record.scope.as_deref() == scope
        && home.as_deref() != scope
        && record.taken_from.contains(&home)
    {
        conn.execute(
            "DELETE FROM tombstones
              WHERE etebase_uid = ?1 AND share_scope_id IS ?2 AND row_id = ?3",
            params![uid, scope, id],
        )?;
    }
    Ok(())
}

/// The account deleted a row for good, and a move that lost to that had
/// taken it to another space: a folder carried it off on a device that had
/// not heard of the delete (`placements.strays`). The row that move left
/// here goes, and its item with it. That is so on the device that deleted it too, where the item
/// of the other space made the row again.
///
/// Not a note changed since the delete, by its own date: an edit wins over
/// a delete. It stays where it is, as a carry made knowing of the delete.
/// So does a folder that still has something in it. Nor in a folder this
/// account can only read.
pub(super) fn drop_rows_deleted_elsewhere(conn: &mut Connection) -> AppResult<()> {
    let deleted = |t: &str| {
        format!(
            "SELECT {t}.id, {t}.share_scope_id, {t}.etebase_uid, {t}.modified, p.moved_at
               FROM {t} JOIN placements p ON p.id = {t}.id AND p.deleted = 1
              WHERE EXISTS(SELECT 1 FROM json_each(p.strays) l
                            WHERE l.value IS {t}.share_scope_id)
                AND NOT EXISTS(SELECT 1 FROM collections o
                                WHERE o.share_scope_id = {t}.share_scope_id
                                  AND o.shared_role = 'read_only'
                                  AND COALESCE(o.shared_by_me, 0) = 0)"
        )
    };
    type Row = (String, Option<String>, Option<String>, i64, i64);
    let tx = conn.transaction()?;
    // A copy whose item this device gave up on while it had the row is
    // not coming again by itself, so its space is pulled once more. Not
    // while the row is here again: the item would be given up on again.
    let passed: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT s.kind FROM sync_state s
               JOIN placements p ON p.deleted = 1 AND p.strays != '[]'
              WHERE s.kind LIKE 'passed:%'
                AND instr(char(10) || s.stoken || char(10), char(10) || p.id || char(10)) > 0
                AND NOT EXISTS(SELECT 1 FROM notes n WHERE n.id = p.id)
                AND NOT EXISTS(SELECT 1 FROM collections c WHERE c.id = p.id)",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for passed in passed {
        replay(&tx, &passed["passed:".len()..])?;
        tx.execute("DELETE FROM sync_state WHERE kind = ?1", params![passed])?;
    }
    let rows = |sql: &str| -> AppResult<Vec<Row>> {
        let mut stmt = tx.prepare(sql)?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    };
    let stays = |table: &str, id: &str, scope: Option<&str>| -> AppResult<()> {
        tx.execute(
            &format!(
                "UPDATE {table}
                    SET released = 0,
                        dirty = CASE WHEN etebase_uid IS NULL THEN 1 ELSE dirty END
                  WHERE id = ?1"
            ),
            params![id],
        )?;
        carried_here(&tx, id, scope, 1)
    };
    let mut dropped = 0;
    for (id, scope, _, modified, deleted_at) in rows(&deleted("notes"))? {
        if modified > deleted_at {
            stays("notes", &id, scope.as_deref())?;
        } else {
            mindstream_storage_core::notes::purge_unrecorded(&tx, &id)?;
            dropped += 1;
        }
    }
    // A folder inside another goes first, as often as they are nested.
    let empty = format!(
        "{} AND collections.share_id IS NULL
            AND NOT EXISTS(SELECT 1 FROM notes n WHERE n.parent_collection_id = collections.id)
            AND NOT EXISTS(SELECT 1 FROM collections c
                            WHERE c.parent_collection_id = collections.id)",
        deleted("collections")
    );
    loop {
        let folders = rows(&empty)?;
        if folders.is_empty() {
            break;
        }
        for (id, _, uid, ..) in folders {
            if let Some(uid) = uid {
                mindstream_storage_core::tombstones::queue_tombstone(&tx, "folder", &uid)?;
            }
            tx.execute("DELETE FROM collections WHERE id = ?1", params![id])?;
            dropped += 1;
        }
    }
    for (id, scope, ..) in rows(&format!(
        "{} AND collections.share_id IS NULL",
        deleted("collections")
    ))? {
        stays("collections", &id, scope.as_deref())?;
    }
    tx.commit()?;
    if dropped > 0 {
        log::info!("[sync] dropped {dropped} row(s) the account had deleted before a folder carried them off");
    }
    Ok(())
}

/// A row belongs in the space its folder is in. Once every space has been
/// pulled, one that is not there was put into the folder on one device
/// while another moved or shared the folder without knowing: its own
/// record, of being filed there, beat the folder's carry, or the other
/// device never saw it in the folder at all. It goes where its folder is,
/// as a carry by that folder, which the record of filing it does not beat.
///
/// Not the top of a share, whose space is its own. Not a row that was let
/// go or waits, nor into a folder this account can only read. Not a row in
/// the trash: its record of being trashed beats the carry. It goes to the
/// top of its own space instead.
pub(super) fn follow_parent_space(conn: &mut Connection) -> AppResult<()> {
    let elsewhere = |t: &str| {
        format!(
            "SELECT {t}.id, p.share_scope_id FROM {t}
               JOIN collections p ON p.id = {t}.parent_collection_id
              WHERE {t}.released = 0 AND p.released = 0 AND {t}.trashed_at IS NULL
                AND {t}.share_scope_id IS NOT p.share_scope_id
                AND NOT EXISTS(SELECT 1 FROM collections o
                                WHERE o.share_scope_id = p.share_scope_id
                                  AND o.shared_role = 'read_only'
                                  AND COALESCE(o.shared_by_me, 0) = 0)"
        )
    };
    let tx = conn.transaction()?;
    loop {
        let folders: Vec<(String, Option<String>)> = {
            let mut stmt = tx.prepare(&format!(
                "{} AND collections.share_id IS NULL",
                elsewhere("collections")
            ))?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let Some((id, scope)) = folders.into_iter().next() else {
            break;
        };
        mindstream_storage_core::sharing::carry_folder_subtree(&tx, &id, scope.as_deref(), true)?;
        mindstream_storage_core::placements::moved_along(&tx, &id, scope.as_deref(), true)?;
        carried_here(&tx, &id, scope.as_deref(), 1)?;
        log::info!("[sync] folder {id} follows the folder it is in to its space");
    }
    let notes: Vec<(String, Option<String>)> = {
        let mut stmt = tx.prepare(&elsewhere("notes"))?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (id, scope) in notes {
        let uid: Option<String> = tx.query_row(
            "SELECT etebase_uid FROM notes WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?;
        if let Some(uid) = uid {
            mindstream_storage_core::tombstones::queue_tombstone(&tx, "note", &uid)?;
        }
        tx.execute(
            "UPDATE notes SET share_scope_id = ?2, etebase_uid = NULL, etebase_etag = NULL,
                    dirty = 1
              WHERE id = ?1",
            params![id, scope],
        )?;
        mindstream_storage_core::sharing::rehome_assets_for_notes(
            &tx,
            std::slice::from_ref(&id),
            scope.as_deref(),
        )?;
        carried_here(&tx, &id, scope.as_deref(), 1)?;
        log::info!("[sync] note {id} follows the folder it is in to its space");
    }
    // A trashed row left behind goes to the top of its own space, where a
    // restore would put it, so that every device has it in the same place.
    for t in ["notes", "collections"] {
        let anchor = if t == "collections" {
            "AND share_id IS NULL"
        } else {
            ""
        };
        tx.execute(
            &format!(
                "UPDATE {t} SET dirty = 1, parent_collection_id =
                        (SELECT r.id FROM collections r
                          WHERE r.share_scope_id = {t}.share_scope_id AND r.share_id IS NOT NULL)
                  WHERE trashed_at IS NOT NULL AND released = 0 {anchor}
                    AND EXISTS(SELECT 1 FROM collections p
                                WHERE p.id = {t}.parent_collection_id
                                  AND p.share_scope_id IS NOT {t}.share_scope_id)"
            ),
            [],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// An attachment belongs in the space its note is in. One that has an
/// item elsewhere once every space has been pulled was not known to the
/// device that moved the note: added on another device before that one
/// heard of the move. Nothing else will move it, so this device does, as a
/// move here would. Not into a folder this account can only read.
pub(super) fn bring_attachments_along(conn: &Connection) -> AppResult<()> {
    // By what the note shows as well as by who owns it: a note that was
    // deleted and made again by the item of its new space is no owner any
    // more, and an image that another note has too has that one for owner.
    let notes: Vec<(String, Option<String>)> = {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT n.id, n.share_scope_id FROM notes n
               JOIN assets a ON a.owning_note_id = n.id
                             OR a.id IN (SELECT asset_id FROM asset_refs WHERE note_id = n.id)
              WHERE n.released = 0 AND a.released = 0
                AND a.share_scope_id IS NOT n.share_scope_id
                AND NOT EXISTS(SELECT 1 FROM collections o
                                WHERE o.share_scope_id = n.share_scope_id
                                  AND o.shared_role = 'read_only'
                                  AND COALESCE(o.shared_by_me, 0) = 0)",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (id, scope) in notes {
        mindstream_storage_core::sharing::rehome_assets_for_notes(conn, &[id], scope.as_deref())?;
    }
    Ok(())
}

/// Have the space `scope` pulled whole by the next sync: an item of it
/// that was refused, and that its cursor may have moved past, can be
/// applied now. The request is carried out once this sync's pulls are
/// over, see [`replay_requested_spaces`]. A pull that is under way saves
/// the cursor it reached when it ends, and would undo it.
pub(super) fn replay_space(conn: &Connection, scope: Option<&str>) -> AppResult<()> {
    let stoken_key = match scope {
        Some(scope) => crate::sharing::scope_stoken_key(scope),
        None => KIND_VAULT.to_string(),
    };
    replay(conn, &stoken_key)
}

fn replay(conn: &Connection, stoken_key: &str) -> AppResult<()> {
    conn.execute(
        "INSERT OR IGNORE INTO sync_state (kind, stoken) VALUES (?1, NULL)",
        params![format!("replay:{stoken_key}")],
    )?;
    Ok(())
}

/// Carry out what [`replay_space`] asked for. The space's cursor goes, and
/// the account's with it. A hold makes the account's cursor wait, or the
/// next sync would not visit a space the server has not changed since. A
/// space this device no longer has gets none: nothing would ever clear it.
pub(super) fn replay_requested_spaces(conn: &Connection) -> AppResult<()> {
    let requested: Vec<String> = {
        let mut stmt = conn.prepare("SELECT kind FROM sync_state WHERE kind LIKE 'replay:%'")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    if requested.is_empty() {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    for request in requested {
        let stoken_key = &request["replay:".len()..];
        let known = tx.execute(
            "UPDATE sync_state SET stoken = NULL WHERE kind = ?1",
            params![stoken_key],
        )?;
        if known > 0 {
            tx.execute(
                "INSERT OR IGNORE INTO sync_state (kind, stoken) VALUES (?1, '0')",
                params![held_key(stoken_key)],
            )?;
            forget_account_cursor(&tx)?;
        }
        tx.execute("DELETE FROM sync_state WHERE kind = ?1", params![request])?;
    }
    tx.commit()?;
    Ok(())
}

/// Every row of `scope` is about to go from this device. What
/// [`come_back_for`] does for one deleted item, for all of them.
pub(crate) fn come_back_for_scope(conn: &Connection, scope: &str) -> AppResult<()> {
    let waiting: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT s.kind FROM sync_state s
              WHERE s.kind LIKE 'passed:%'
                AND EXISTS(SELECT 1 FROM (SELECT id FROM notes WHERE share_scope_id = ?1
                                          UNION ALL
                                          SELECT id FROM collections WHERE share_scope_id = ?1) r
                            WHERE instr(char(10) || s.stoken || char(10),
                                        char(10) || r.id || char(10)) > 0)",
        )?;
        let rows = stmt.query_map(params![scope], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for passed in waiting {
        replay(conn, &passed["passed:".len()..])?;
        conn.execute("DELETE FROM sync_state WHERE kind = ?1", params![passed])?;
    }
    Ok(())
}

/// Records of moves belong to the account that made them. A device that
/// signs out keeps them, for signing back in, see `auth::reset_sync_cursors`.
/// Another account signing in here must not send them as its own, nor go
/// by them. `account` is the server and user of the session that syncs.
pub(crate) fn keep_own_placements(conn: &Connection, account: &str) -> AppResult<()> {
    let username = account;
    let owner: Option<String> = conn
        .query_row(
            "SELECT stoken FROM sync_state WHERE kind = ?1",
            params![PLACEMENTS_OWNER],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    if owner.as_deref() == Some(username) {
        return Ok(());
    }
    // With no owner on record they are from before this account's first
    // sync here, which is whoever made them: this account, or one that
    // signed out since, and that sign-out would have named it.
    if owner.is_some() {
        conn.execute("DELETE FROM placements", [])?;
    }
    conn.execute(
        "INSERT INTO sync_state (kind, stoken) VALUES (?1, ?2)
         ON CONFLICT(kind) DO UPDATE SET stoken = excluded.stoken",
        params![PLACEMENTS_OWNER, username],
    )?;
    Ok(())
}

/// The `sync_state` row that names the account the placement records on
/// this device belong to. It outlives a sign-out.
pub(crate) const PLACEMENTS_OWNER: &str = "placements-owner";

/// A note in a shared folder whose item was deleted while it had unpushed
/// changes, and that no other space claimed, see [`apply_remote_delete`].
/// Someone deleted the note, or moved it to where this device cannot see.
/// The changes are kept, as a new note in the same folder: under its old id
/// the note would go up as an item that the devices of whoever moved it
/// refuse, visible to some members and not to others.
///
/// It waits one sync first (`released = 2`, which the push leaves alone).
/// A move deletes the old item before it makes the new one, and a device
/// that syncs in between sees only the delete. The next sync brings the
/// new item, which claims the row and merges the changes into the note.
///
/// A note that the item of another space can take from here, going by the
/// account's record of moving it, keeps its id and goes up where it is, see
/// [`follow_record`].
///
/// FIXME: an editor open on the note closes when its id changes. The sync
/// should report old and new id so the tab can carry on, see
/// docs/internal/limitations.md.
pub(super) fn recover_unclaimed_notes(conn: &mut Connection) -> AppResult<()> {
    const UNCLAIMED: &str = "etebase_uid IS NULL AND dirty = 1 AND share_scope_id IS NOT NULL";
    // The item of the space the account moved it to can take it from here.
    const BEING_MOVED: &str = "EXISTS(SELECT 1 FROM placements p, json_each(p.taken_from) f
          WHERE p.id = notes.id AND f.value IS notes.share_scope_id)";
    let tx = conn.transaction()?;
    // Nor does a note wait that a folder took along into the vault.
    tx.execute(
        &format!(
            "UPDATE notes SET released = 1
              WHERE released = 2 AND (share_scope_id IS NULL OR {BEING_MOVED})"
        ),
        [],
    )?;
    let waited: Vec<String> = {
        let mut stmt = tx.prepare(&format!(
            "SELECT id FROM notes WHERE released = 2 AND {UNCLAIMED}"
        ))?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    tx.execute(
        &format!(
            "UPDATE notes SET released = 2
              WHERE released = 1 AND {UNCLAIMED} AND NOT {BEING_MOVED}"
        ),
        [],
    )?;
    for id in &waited {
        recover_as_new_note(&tx, id)?;
    }
    tx.commit()?;
    if !waited.is_empty() {
        log::info!(
            "[sync] kept {} note(s) with unpushed changes whose shared item was deleted, as new notes",
            waited.len()
        );
    }
    Ok(())
}

/// Give the note `id` a new id, and its attachments with it. An attachment
/// keeps its id for the other notes that show it, and goes otherwise: under
/// the old id it would stand in the way of the one the note has wherever it
/// was moved to.
fn recover_as_new_note(tx: &Connection, id: &str) -> AppResult<()> {
    let new = format!("note_{}", uuid::Uuid::new_v4());
    let now = mindstream_storage_core::time::now_ms();
    tx.execute(
        "INSERT INTO notes
                (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, dirty, favourite, note_kind,
                 tags_state, share_scope_id)
         SELECT ?2, parent_collection_id, title, body, position, created, modified, trashed_at,
                yrs_state, 1, favourite, note_kind, tags_state,
                share_scope_id
           FROM notes WHERE id = ?1",
        params![id, new],
    )?;
    // Its folder may have left for a space the note could not follow to.
    // It then goes to the top of the shared folder it is in.
    tx.execute(
        "UPDATE notes SET parent_collection_id =
                (SELECT r.id FROM collections r
                  WHERE r.share_scope_id = notes.share_scope_id AND r.share_id IS NOT NULL)
          WHERE id = ?1 AND trashed_at IS NULL
            AND EXISTS(SELECT 1 FROM collections p
                        WHERE p.id = notes.parent_collection_id
                          AND p.share_scope_id IS NOT notes.share_scope_id)",
        params![new],
    )?;
    tx.execute(
        "INSERT INTO note_tags(note_id, tag) SELECT ?2, tag FROM note_tags WHERE note_id = ?1",
        params![id, new],
    )?;
    tx.execute(
        "UPDATE note_versions SET note_id = ?2 WHERE note_id = ?1",
        params![id, new],
    )?;
    let attached: Vec<(String, Option<String>)> = {
        let mut stmt = tx.prepare(
            "SELECT a.id, a.etebase_uid FROM assets a
               JOIN notes n ON n.id = ?1 AND a.share_scope_id IS n.share_scope_id
              WHERE a.owning_note_id = ?1
                 OR a.id IN (SELECT asset_id FROM asset_refs WHERE note_id = ?1)",
        )?;
        let rows = stmt.query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (asset, asset_uid) in attached {
        let own = format!("asset_{}", uuid::Uuid::new_v4());
        tx.execute(
            "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created,
                                modified, share_scope_id, content_hash, dirty)
             SELECT ?2, ?3, mime_type, bytes, size, created, ?4, share_scope_id, content_hash, 1
               FROM assets WHERE id = ?1",
            params![asset, own, new, now],
        )?;
        mindstream_storage_core::sharing::rewrite_note_asset_id(tx, &new, &asset, &own)?;
        mindstream_storage_core::assets::add_ref(tx, &own, &new)?;
        tx.execute(
            "DELETE FROM asset_refs WHERE asset_id = ?1 AND note_id = ?2",
            params![asset, id],
        )?;
        let shown_by: Option<String> = tx
            .query_row(
                "SELECT note_id FROM asset_refs WHERE asset_id = ?1 LIMIT 1",
                params![asset],
                |r| r.get(0),
            )
            .optional()?;
        match shown_by {
            Some(other) => {
                tx.execute(
                    "UPDATE assets SET owning_note_id = ?2 WHERE id = ?1 AND owning_note_id = ?3",
                    params![asset, other, id],
                )?;
            }
            None => {
                if let Some(uid) = asset_uid {
                    mindstream_storage_core::tombstones::queue_tombstone(tx, "asset", &uid)?;
                }
                tx.execute("DELETE FROM assets WHERE id = ?1", params![asset])?;
            }
        }
    }
    tx.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
    Ok(())
}

/// Where the notes are kept whose items a space's pull gave up on.
fn passed_over_key(stoken_key: &str) -> String {
    format!("passed:{stoken_key}")
}

/// Remember that the pull of `stoken_key` gave up on its items for the
/// notes and folders `ids`, whose rows were at home in another space. See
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

/// The row of `table` under the item `uid` of `scope` is about to go from
/// that space, or to be let go by it. A space whose item for the same row
/// was given up on can have it now, and nothing would bring that item
/// again: its cursor has moved past it. So that space is pulled whole by
/// the next sync, see [`replay_space`].
///
/// This is how a member of two folders gets a note that its owner moved
/// to both at once and whose devices then settled on the second, see
/// [`follow_record`]: the member has no record to go by.
fn come_back_for(conn: &Connection, table: &str, uid: &str, scope: Option<&str>) -> AppResult<()> {
    let waiting: Vec<String> = {
        let mut stmt = conn.prepare(&format!(
            "SELECT s.kind FROM sync_state s
               JOIN {table} n ON n.etebase_uid = ?1 AND n.share_scope_id IS ?2
              WHERE s.kind LIKE 'passed:%'
                AND instr(char(10) || s.stoken || char(10), char(10) || n.id || char(10)) > 0"
        ))?;
        let rows = stmt.query_map(params![uid, scope], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for passed in waiting {
        replay(conn, &passed["passed:".len()..])?;
        conn.execute("DELETE FROM sync_state WHERE kind = ?1", params![passed])?;
    }
    Ok(())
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
    if table != "assets" {
        come_back_for(conn, table, etebase_uid, scope)?;
    }
    if table == "notes" {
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
/// The folder is let go. The delete may be one half of a move, and then
/// the folder's copy in the other space claims the row with its notes
/// still in it. If it was a delete, the folder goes up again with them,
/// see [`reupload_unclaimed_folders`]: an edit wins over a delete. Not in a
/// folder shared with this account, where the notes become the user's own
/// instead, see [`keep_notes_of_unclaimed_folders`].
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

/// A folder in a folder shared with this account that was let go for the
/// notes in it, see [`keep_unpushed_notes_under`], and that no space
/// claimed: its owner deleted it, or moved it to where this account cannot
/// see. The notes with unpushed changes become the user's own, see
/// [`crate::sharing::keep_unpushed_notes`], and the folder goes.
///
/// It waits one sync first (`released = 2`), as a note does and for the
/// same reason, see [`recover_unclaimed_notes`]. The notes in it are not
/// sent meanwhile.
pub(super) fn keep_notes_of_unclaimed_folders(conn: &mut Connection) -> AppResult<()> {
    const UNCLAIMED: &str = "etebase_uid IS NULL
        AND EXISTS(SELECT 1 FROM collections o
                    WHERE o.share_scope_id = collections.share_scope_id
                      AND o.share_id IS NOT NULL AND COALESCE(o.shared_by_me, 0) = 0)";
    let tx = conn.transaction()?;
    let waited: Vec<(String, String)> = {
        let mut stmt = tx.prepare(&format!(
            "SELECT id, share_scope_id FROM collections WHERE released = 2 AND {UNCLAIMED}"
        ))?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    tx.execute(
        &format!(
            "UPDATE collections SET released = 2
              WHERE released = 1 AND dirty = 0 AND {UNCLAIMED}"
        ),
        [],
    )?;
    for (id, scope) in &waited {
        crate::sharing::keep_unpushed_notes(&tx, scope, Some(id))?;
        tx.execute("DELETE FROM collections WHERE id = ?1", params![id])?;
    }
    tx.commit()?;
    Ok(())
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

/// Forget what sync keeps about the pulls of a shared folder this account
/// no longer has. A hold left behind would keep the account's cursor from
/// ever moving on: nothing visits the folder again to clear it.
pub(crate) fn forget_pull_markers(
    conn: &Connection,
    live_scopes: &dyn Fn(&str) -> bool,
) -> AppResult<()> {
    let markers: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT kind FROM sync_state
              WHERE kind LIKE 'held:scope:%' OR kind LIKE 'replay:scope:%'
                 OR kind LIKE 'passed:scope:%'",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for marker in markers {
        let scope = marker.splitn(3, ':').nth(2).unwrap_or_default();
        if !live_scopes(scope) {
            conn.execute("DELETE FROM sync_state WHERE kind = ?1", params![marker])?;
        }
    }
    Ok(())
}
