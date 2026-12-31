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
//! So an item may write a row of its own space, and an item of another
//! space takes a row over only when both ends of a move name each other:
//! the delete this device sees in the row's space says the row was moved to
//! that item (`ItemMeta::moved_to`), and the item says it came from the one
//! deleted (`came_from`). Both are end to end, written by the device that
//! moved the row, and the server sends them in one commit (`push`). An item
//! that only claims to come from a row gets nothing. The one exception is an
//! item of the account's own vault, which nobody else can write: it is
//! believed when it came from where a move this device has not sent yet
//! starts, see [`resolve_pending`].
//!
//! A row whose item was moved away waits for that item to come (`awaiting`
//! it), one step only: a row whose item went where this device cannot
//! follow, or whose awaited item moved on or was deleted before it came,
//! keeps what it holds as a copy, see [`give_up`]. A row that was clean is
//! not kept waiting. It goes, and the item makes it again.
//!
//! Two moves of one row made while apart both start from the same item, and
//! the second device to sync finds it gone or changed. It decides by the
//! order of the two moves (`mindstream_storage_core::moves`) and either
//! gives way, or carries its own move on from where the other one put the
//! row. See [`resolve_pending`].

use super::*;
use mindstream_storage_core::assets::Mentions;
use mindstream_storage_core::deleted_notes;
use mindstream_storage_core::moves::{read_key, MoveKey, KEY_COLUMNS};
use mindstream_storage_core::note_schema;
use mindstream_storage_core::restored;

/// How many syncs a row waits for an item of a space it may write to before
/// it gives up: a pull of that space that failed or was paused, say.
const AWAITS: i64 = 3;

/// What becomes of a pulled item.
pub(super) enum Pulled<T> {
    /// It was applied, or there was nothing to apply.
    Done(T),
    /// The row it names has its home in another space. The pull keeps the
    /// item and tries again once every space has been pulled, by when the
    /// move that brought it may have been seen.
    Refused,
}

impl<T> Pulled<T> {
    pub(super) fn done(&self) -> bool {
        matches!(self, Pulled::Done(_))
    }
}

fn kind_of(table: &str) -> &'static str {
    if table == "notes" {
        "note"
    } else {
        "folder"
    }
}

// ---------- spaces ----------

fn vault_uid(conn: &Connection) -> AppResult<Option<String>> {
    spaces::vault_collection(conn)
}

/// The collection uid of the space `scope`, as links name it.
pub(super) fn wire_space(conn: &Connection, scope: Option<&str>) -> AppResult<String> {
    match scope {
        Some(scope) => Ok(scope.to_string()),
        // Before the vault has a collection nothing has moved out of it.
        None => Ok(vault_uid(conn)?.unwrap_or_default()),
    }
}

/// The local scope of the space a link names: the vault's collection is
/// `None`, a shared folder's is its uid.
pub(super) fn scope_of_space(conn: &Connection, space: &str) -> AppResult<Option<String>> {
    Ok((vault_uid(conn)?.as_deref() != Some(space)).then(|| space.to_string()))
}

/// The local space a link names, for a delete queued against its item. A
/// shared folder this device has not pulled yet is added, unseen, so that
/// the delete has a space to wait in; a sync pulls it, or finds it gone.
fn queue_space(conn: &Connection, space: &str) -> AppResult<String> {
    let scope = scope_of_space(conn, space)?;
    if let Some(scope) = &scope {
        spaces::add_shared(conn, scope)?;
    }
    Ok(spaces::id(scope.as_deref()).to_string())
}

/// What this device can do with a space a link names.
#[derive(Debug, PartialEq, Eq)]
enum Reach {
    /// It has the space and may write to it.
    Writable,
    /// It has the space and may only read it, which would take what a row
    /// holds and keep nothing of it.
    ReadOnly,
    /// It does not have the space, or not yet.
    Unseen,
}

fn reach(conn: &Connection, space: &str) -> AppResult<Reach> {
    if vault_uid(conn)?.as_deref() == Some(space) {
        return Ok(Reach::Writable);
    }
    // A shared folder is seen once a pull has said what this account is in
    // it.
    let read_only: Option<bool> = conn
        .query_row(
            "SELECT role = 'read_only' AND shared_by_me = 0
               FROM spaces WHERE id = ?1 AND kind = 'shared' AND role IS NOT NULL",
            params![space],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match read_only {
        Some(true) => Reach::ReadOnly,
        Some(false) => Reach::Writable,
        None => Reach::Unseen,
    })
}

/// Whether `scope` is a shared folder somebody else shares with this
/// account.
fn shared_with_me(conn: &Connection, scope: Option<&str>) -> AppResult<bool> {
    let Some(scope) = scope else {
        return Ok(false);
    };
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM spaces
          WHERE id = ?1 AND kind = 'shared' AND role IS NOT NULL AND shared_by_me = 0)",
        params![scope],
        |r| r.get(0),
    )?)
}

fn read_only_scope(t: &str) -> String {
    spaces::read_only_sql(&format!("{t}.space_id"))
}

// ---------- rows ----------

/// A note or folder row as this module sees it.
struct Row {
    scope: Option<String>,
    uid: Option<String>,
    claim: String,
    from: Option<Link>,
    awaits: Option<Link>,
    key: MoveKey,
    modified: i64,
}

fn link(space: Option<String>, uid: Option<String>) -> Option<Link> {
    Some(Link {
        space: space?,
        uid: uid?,
    })
}

fn row(conn: &Connection, table: &str, id: &str) -> AppResult<Option<Row>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT space_id, {}, claim, from_space, from_uid,
                        awaits_space, awaits_uid, modified, {KEY_COLUMNS}
                   FROM {table} WHERE id = ?1",
                live_uid_sql(kind_of(table), &format!("{table}.id"))
            ),
            params![id],
            |r| {
                Ok(Row {
                    scope: spaces::scope(r.get(0)?),
                    uid: r.get(1)?,
                    claim: r.get(2)?,
                    from: link(r.get(3)?, r.get(4)?),
                    awaits: link(r.get(5)?, r.get(6)?),
                    modified: r.get(7)?,
                    key: read_key(r, 8)?,
                })
            },
        )
        .optional()?)
}

/// A row holds something that was not sent, whoever made the change.
const UNSENT: &str = "rev > pushed_rev";

/// Whether a delete of the item of the row `id` would take a note with it
/// that `notes` is true of ([`UNSENT`] or [`EDITED`]), or a folder changed or
/// made here.
fn holds(conn: &Connection, table: &str, id: &str, notes: &str) -> AppResult<bool> {
    if table == "notes" {
        return Ok(conn.query_row(
            &format!("SELECT {notes} FROM notes WHERE id = ?1"),
            params![id],
            |r| r.get(0),
        )?);
    }
    Ok(conn.query_row(
        &format!(
            "WITH RECURSIVE subtree(id) AS (
                SELECT ?1
                UNION ALL
                SELECT c.id FROM collections c JOIN subtree s ON c.parent_collection_id = s.id
            )
            SELECT EXISTS(SELECT 1 FROM collections
                           WHERE id IN (SELECT id FROM subtree) AND {UNSENT})
                OR EXISTS(SELECT 1 FROM notes
                           WHERE parent_collection_id IN (SELECT id FROM subtree)
                             AND {notes})"
        ),
        params![id],
        |r| r.get(0),
    )?)
}

/// The row `id` of `table`, whose own item `left` was just deleted by a
/// revision that does not read, after a delete seen earlier said it came
/// from `left`, was this row and went on (`moves_seen`): it follows that
/// step, see `quarantine`.
pub(super) fn follow_missed_move(
    conn: &Connection,
    table: &str,
    id: &str,
    left: &Link,
) -> AppResult<bool> {
    let seen: Option<(String, String, String, String)> = conn
        .query_row(
            "SELECT space_id, uid, to_space, to_uid FROM moves_seen
              WHERE row_id = ?1 AND to_space IS NOT NULL AND to_uid IS NOT NULL
                AND from_space = ?2 AND from_uid = ?3
              ORDER BY moved_at DESC, carry_gen DESC LIMIT 1",
            params![id, left.space, left.uid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((space_id, uid, to_space, to_uid)) = seen else {
        return Ok(false);
    };
    let here = Link {
        space: wire_space(conn, spaces::scope(space_id).as_deref())?,
        uid,
    };
    let to = Link {
        space: to_space,
        uid: to_uid,
    };
    wait_for(conn, table, id, &here, &to)?;
    Ok(true)
}

/// Let the row `id` wait for the item `to`, having been the item `from`.
fn wait_for(conn: &Connection, table: &str, id: &str, from: &Link, to: &Link) -> AppResult<()> {
    // A space not seen yet may still be pulled in this sync, as one shared
    // since the last: [`finish_waiting`] asks again once every space has
    // been.
    let writable = match reach(conn, &to.space)? {
        Reach::Writable => true,
        Reach::Unseen => false,
        // That folder would keep nothing of what the row holds.
        Reach::ReadOnly => return give_up(conn, table, id, Lost::Moved),
    };
    sync_items::forget(conn, kind_of(table), id)?;
    conn.execute(
        &format!(
            "UPDATE {table}
                SET claim = 'awaiting', waited = 0,
                    from_space = ?2, from_uid = ?3, awaits_space = ?4, awaits_uid = ?5
              WHERE id = ?1"
        ),
        params![id, from.space, from.uid, to.space, to.uid],
    )?;
    if table == "notes" && writable {
        let target = scope_of_space(conn, &to.space)?;
        mindstream_storage_core::sharing::rehome_assets_for_notes(
            conn,
            &[id.to_string()],
            target.as_deref(),
            false,
        )?;
    }
    follow_seen(conn, &to.space, &to.uid)
}

/// How a row came to lose its item, as far as this device can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lost {
    /// Deleted for good: the delete says it went nowhere.
    Deleted,
    /// Moved where this device cannot follow, or it cannot tell: the id
    /// lives on somewhere else.
    Moved,
}

/// The row `id` lost its item, and may hold what was not sent.
///
/// A note no person changed here goes ([`EDITED`]). Otherwise, deleted for
/// good, a note goes up again under its id, in every space: an edit wins over
/// a delete. A folder stays deleted, see [`drop_folder`], except the top of
/// a share, which goes up again with what it holds. Moved where this device
/// cannot follow, the id went with the item. Under it here the row would be one id in two spaces, which
/// the devices that followed the move refuse. So a note's unsent changes stay
/// as a copy with an id of its own, see [`keep_copy`]. A folder of a
/// space shared with this account sends its changed notes to the vault, see
/// [`crate::sharing::keep_unpushed_notes`].
fn give_up(conn: &Connection, table: &str, id: &str, lost: Lost) -> AppResult<()> {
    if table == "collections"
        && lost == Lost::Deleted
        && !mindstream_storage_core::sharing::is_share_anchor(conn, id)?
    {
        return drop_folder(conn, id);
    }
    let Some(row) = row(conn, table, id)? else {
        return Ok(());
    };
    // Nobody here changed it, so there is nothing to keep.
    if !holds(conn, table, id, EDITED)? {
        // What is in it may not have gone, or have gone elsewhere than the
        // folder. Its own delete says so.
        if table == "collections" && !mindstream_storage_core::sharing::is_share_anchor(conn, id)? {
            return drop_folder(conn, id);
        }
        conn.execute(&format!("DELETE FROM {table} WHERE id = ?1"), params![id])?;
        return Ok(());
    }
    if lost == Lost::Moved {
        match table {
            "notes" => {
                keep_copy(conn, id, CopyPlace::Instead)?;
                return Ok(());
            }
            "collections"
                if shared_with_me(conn, row.scope.as_deref())?
                    && !mindstream_storage_core::sharing::is_share_anchor(conn, id)? =>
            {
                let kept = crate::sharing::keep_unpushed_notes(
                    conn,
                    row.scope.as_deref().unwrap_or(""),
                    Some(id),
                )?;
                for (old, new) in kept {
                    record_replaced(conn, &old, &new)?;
                    if old != new {
                        conn.execute("DELETE FROM notes WHERE id = ?1", params![old])?;
                    }
                }
                return drop_folder(conn, id);
            }
            // Its id went with the item: what is in it stays, at the top.
            "collections" if !mindstream_storage_core::sharing::is_share_anchor(conn, id)? => {
                return drop_folder(conn, id);
            }
            _ => {}
        }
    }
    go_up_again(conn, table, id)
}

/// The row `id` lost its item and stays: it goes up as a new one.
fn go_up_again(conn: &Connection, table: &str, id: &str) -> AppResult<()> {
    sync_items::forget(conn, kind_of(table), id)?;
    conn.execute(
        &format!(
            "UPDATE {table}
                SET claim = 'home', waited = 0, rev = rev + 1, from_space = NULL,
                    from_uid = NULL, awaits_space = NULL, awaits_uid = NULL
              WHERE id = ?1"
        ),
        params![id],
    )?;
    Ok(())
}

/// The folder `id` was deleted for good: it goes, whatever it holds. What
/// is directly in it goes to the top of its own space first, as it is, and
/// meets its own delete there: the deleting device sends one for every row
/// in the folder that it knew. A row with unsent changes goes up from the
/// top, and one nobody deleted stays there, as it does on a device that
/// never had the folder.
///
/// Not the top of a share, which has no top to go to, see [`give_up`].
fn drop_folder(conn: &Connection, id: &str) -> AppResult<()> {
    for table in ["notes", "collections"] {
        conn.execute(
            &format!(
                "UPDATE {table} SET {}, parent_collection_id =
                        (SELECT r.id FROM collections r
                          WHERE r.space_id = {table}.space_id AND r.anchor = 1
                            AND r.id NOT IN (?1, {table}.id))
                  WHERE parent_collection_id = ?1",
                unchanged(table)
            ),
            params![id],
        )?;
    }
    delete_unsent(conn, "collections", id)
}

// ---------- deletes ----------

/// What a deleted item's metadata says became of the row.
pub(super) struct Fate {
    pub(super) moved_to: Option<Link>,
    /// Where the deleted item had itself come from.
    pub(super) came_from: Option<Link>,
    /// The row the deleted item says it was.
    pub(super) row: Option<String>,
    /// `None` from a client that wrote none: as late as can be.
    pub(super) order: Option<MoveKey>,
}

impl Fate {
    /// A delete for good from a client that says nothing more.
    #[cfg(test)]
    pub(super) fn for_good() -> Fate {
        Fate {
            moved_to: None,
            came_from: None,
            order: None,
            row: None,
        }
    }

    pub(super) fn of(meta: &ItemMeta) -> Fate {
        Fate {
            moved_to: meta.moved_to.clone(),
            came_from: meta.came_from.clone(),
            order: meta.order.map(MoveKey::pulled),
            row: meta.row.clone(),
        }
    }

    fn deleted_at(&self) -> Option<i64> {
        self.order.map(|order| order.moved_at)
    }

    fn beats(&self, key: &MoveKey) -> bool {
        self.order.is_none_or(|order| order.is_later_than(key))
    }
}

/// Apply a server-side deletion of the item `etebase_uid` of the space
/// `scope` to `table`.
///
/// A row whose item was moved goes, if this device has nothing of it to
/// send: the item it was moved to makes it again. A folder leaves what is in
/// it, which the move may not have known of, see [`drop_folder`]. One that
/// holds unsent changes waits for that item, see [`wait_for`]. A note deleted
/// for good goes, unless it holds unsent changes: an edit wins over a delete,
/// see [`give_up`]. A folder deleted for good goes, see [`drop_folder`],
/// unless it was restored here meanwhile: it stays with what is in it
/// (`restored`).
///
/// A move this device has queued from the same item meets the other one,
/// see [`resolve_pending`]. A delete nothing here was waiting for is kept
/// (`moves_seen`): a row may learn later that it was moved to that item.
///
/// A note's delete for good is recorded whether this device had the note or
/// not, so that a link to it reads as deleted, see [`record_note_fate`].
///
/// An asset gets one more exception: a clean asset that a note here still
/// references from its body or live CRDT is kept and re-uploaded, the same
/// way an edited row is. The device that deleted it judged from its own copy
/// of the note, which can lag this one (its rendered body predating the
/// image, say), and bytes deleted on that judgement are gone for everyone.
/// An image someone really removed is gone from the note's live content by
/// the time its delete arrives, because a pull applies notes before assets,
/// so it is still deleted here. A note that waits for another space does
/// not count: it shows the asset there.
///
/// `table` is always a crate-internal literal ("notes"/"collections"/
/// "assets"), never user input, so the format! is injection-safe.
pub(super) fn apply_remote_delete(
    conn: &Connection,
    table: &str,
    etebase_uid: &str,
    scope: Option<&str>,
    fate: &Fate,
) -> AppResult<()> {
    if table == "assets" {
        return delete_asset(conn, etebase_uid, scope, &mut AssetDeletes::default());
    }
    in_transaction(conn, |tx| {
        if !deleted_item(tx, table, etebase_uid, scope, fate)? {
            if let Some(order) = fate.order {
                let to = fate.moved_to.as_ref();
                tx.execute(
                    &format!(
                        "INSERT OR REPLACE INTO moves_seen
                        (space_id, uid, to_space, to_uid, {KEY_COLUMNS}, row_id,
                         from_space, from_uid)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"
                    ),
                    params![
                        spaces::id(scope),
                        etebase_uid,
                        to.map(|to| &to.space),
                        to.map(|to| &to.uid),
                        order.moved_at,
                        order.carry_gen,
                        order.carry_depth,
                        order.carried_at,
                        fate.row,
                        fate.came_from.as_ref().map(|from| &from.space),
                        fate.came_from.as_ref().map(|from| &from.uid)
                    ],
                )?;
            }
        }
        if table == "notes" {
            record_note_fate(tx, scope, fate)?;
        }
        Ok(())
    })
}

/// What a note's deleted item says for the record of deleted notes
/// (`deleted_notes`). A delete for good is recorded, unless the note is still
/// here: an unsent edit kept it. A move out of the space ends an earlier
/// record of the note there, because the note lived on after it. One from a
/// client that wrote no order or row says too little either way.
fn record_note_fate(conn: &Connection, scope: Option<&str>, fate: &Fate) -> AppResult<()> {
    let (Some(row), Some(order)) = (&fate.row, fate.order) else {
        return Ok(());
    };
    let space = spaces::id(scope);
    if fate.moved_to.is_some() {
        deleted_notes::forget_until(conn, row, space, order.moved_at)?;
        return Ok(());
    }
    let here: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM notes WHERE id = ?1)",
        params![row],
        |r| r.get(0),
    )?;
    if !here {
        // A pulled order can be clamped to 0, which the record refuses.
        deleted_notes::record(conn, row, space, order.moved_at.max(1))?;
    }
    Ok(())
}

/// [`apply_remote_delete`] for notes and folders. Returns whether anything
/// here had to do with the item.
fn deleted_item(
    conn: &Connection,
    table: &str,
    uid: &str,
    scope: Option<&str>,
    fate: &Fate,
) -> AppResult<bool> {
    let mut matched = resolve_pending(conn, table, uid, scope, fate)?;
    let here = Link {
        space: wire_space(conn, scope)?,
        uid: uid.to_string(),
    };

    let home = sync_items::row_of(conn, kind_of(table), spaces::id(scope), uid)?;
    // A row that missed a move out of its own item, whose delete does not
    // read, and this delete says it was that row and went on: it follows
    // from here, see `quarantine`.
    if let (None, Some(id), Some(to)) = (&home, &fate.row, &fate.moved_to) {
        if quarantine::left_unreadably(conn, table, id, scope, fate.came_from.as_ref())? {
            matched = true;
            wait_for(conn, table, id, &here, to)?;
        }
    }
    if let Some(id) = home {
        matched = true;
        let restored =
            fate.moved_to.is_none() && restored::keeps(conn, table, &id, fate.deleted_at())?;
        // What is not of this space has no say in whether the folder goes.
        if table == "collections"
            && !restored
            && (fate.moved_to.is_some()
                || mindstream_storage_core::sharing::is_share_anchor(conn, &id)?)
        {
            keep_other_spaces(conn, &id)?;
        }
        let edited = holds(conn, table, &id, EDITED)?;
        let own = mindstream_storage_core::moves::key_of(conn, table, &id)?.unwrap_or_default();
        match &fate.moved_to {
            // Put somewhere on purpose here, later than the move took it:
            // the row stays, and goes on from where that move put it.
            Some(to) if edited && !fate.beats(&own) => go_on_from(conn, table, &id, to)?,
            // A note waits even with nothing to send: its attachments go
            // ahead to where it went, and this device may hold one that
            // went nowhere else. What a plugin wrote waits too: it merges
            // into the note there.
            Some(to)
                if holds(conn, table, &id, UNSENT)?
                    || (table == "notes" && reach(conn, &to.space)? == Reach::Writable) =>
            {
                wait_for(conn, table, &id, &here, to)?
            }
            None if restored => go_up_again(conn, table, &id)?,
            None if edited || table == "collections" => give_up(conn, table, &id, Lost::Deleted)?,
            _ if table == "collections"
                && !mindstream_storage_core::sharing::is_share_anchor(conn, &id)? =>
            {
                drop_folder(conn, &id)?
            }
            _ => {
                conn.execute(&format!("DELETE FROM {table} WHERE id = ?1"), params![id])?;
            }
        }
    }

    let waiting: Vec<String> = {
        let mut stmt = conn.prepare(&format!(
            "SELECT id FROM {table}
              WHERE claim != 'home' AND awaits_space = ?1 AND awaits_uid = ?2"
        ))?;
        let rows = stmt.query_map(params![here.space, here.uid], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    // The item it waits for went before it came. Moved on: a move is
    // followed one step only. Deleted for good, by its own delete: the id
    // lives nowhere, and the edit wins.
    for id in waiting {
        matched = true;
        let lost = if fate.moved_to.is_none() && fate.row.as_deref() == Some(id.as_str()) {
            Lost::Deleted
        } else {
            Lost::Moved
        };
        give_up(conn, table, &id, lost)?;
    }
    Ok(matched)
}

/// Rows of another space somewhere in the folder `id`, about to be deleted,
/// go to the top of their own space instead of going with it.
fn keep_other_spaces(conn: &Connection, id: &str) -> AppResult<()> {
    for table in ["notes", "collections"] {
        conn.execute(
            &format!(
                "WITH RECURSIVE subtree(id) AS (
                     SELECT ?1
                     UNION
                     SELECT c.id FROM collections c JOIN subtree s ON c.parent_collection_id = s.id
                 )
                 UPDATE {table} SET parent_collection_id = NULL, rev = rev + 1
                  WHERE parent_collection_id IN (SELECT id FROM subtree)
                    AND space_id != (SELECT space_id FROM collections WHERE id = ?1)"
            ),
            params![id],
        )?;
    }
    Ok(())
}

/// The item `uid` of `scope` is gone, and this device has a delete queued
/// for it: the first half of a move it has not sent yet, or a delete for
/// good. The two meet here. Returns whether there was one.
///
/// For a move this device made:
/// - the other one moved the row too. The later of the two stands. When
///   that is the other, the row waits for its item, see [`wait_for`]. When
///   it is this one, it goes on from that item: the delete queued here now
///   names it, and the push deletes it.
/// - the other one deleted the row for good. What was restored here first
///   stays (`restored`). A folder goes otherwise, see [`drop_folder`]. A
///   later delete wins over the move of a note and the note goes, unless it
///   was changed after the delete. The move otherwise stands, as a new item
///   where it went.
///
/// For a delete for good this device made, against a move made without
/// knowing of it: a folder's delete stands, and the later of the two for a
/// note. When that is the delete, the copy the move made is deleted too,
/// unless it is a note changed after the delete.
fn resolve_pending(
    conn: &Connection,
    table: &str,
    uid: &str,
    scope: Option<&str>,
    fate: &Fate,
) -> AppResult<bool> {
    let kind = kind_of(table);
    type Queued = (
        Option<String>,
        Option<i64>,
        Option<String>,
        bool,
        Option<String>,
    );
    let queued: Vec<Queued> = {
        let mut stmt = conn.prepare(
            "SELECT row_id, deleted_at, etag, from_trash, from_folder FROM sync_items
              WHERE kind = ?1 AND uid = ?2 AND space_id = ?3 AND state = 'retiring'",
        )?;
        let rows = stmt.query_map(params![kind, uid, spaces::id(scope)], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    if queued.is_empty() {
        return Ok(false);
    }
    let here = Link {
        space: wire_space(conn, scope)?,
        uid: uid.to_string(),
    };
    let drop_queued = || -> AppResult<()> {
        conn.execute(
            "DELETE FROM sync_items
              WHERE kind = ?1 AND uid = ?2 AND space_id = ?3 AND state = 'retiring'",
            params![kind, uid, spaces::id(scope)],
        )?;
        Ok(())
    };
    for (row_id, deleted_at, seen, from_trash, from_folder) in queued {
        let moving = match row_id.as_deref() {
            Some(id) => row(conn, table, id)?
                .filter(|row| row.scope.as_deref() != scope && row.uid.is_none()),
            None => None,
        };
        // Queued on the word of a delete that named this item, and never
        // confirmed by it: only its own delete saying it was the row counts.
        if seen.is_none() && fate.row != row_id {
            drop_queued()?;
            continue;
        }
        match (moving, row_id) {
            (Some(row), Some(id)) if deleted_at.is_none() => {
                drop_queued()?;
                match &fate.moved_to {
                    // This move, or one into the same space: the item there
                    // is the row's, see `may_write`.
                    Some(to) if scope_of_space(conn, &to.space)? == row.scope => {}
                    Some(to) if fate.beats(&row.key) => {
                        wait_for(conn, table, &id, &here, to)?;
                    }
                    // This move goes on from where the other put the row.
                    Some(to) => go_on_from(conn, table, &id, to)?,
                    // Restored here first: it goes up where the move put it.
                    None if restored::keeps(conn, table, &id, fate.deleted_at())? => {}
                    // A folder shared since stays, as the share.
                    None if table == "collections" => {
                        if !mindstream_storage_core::sharing::is_share_anchor(conn, &id)? {
                            drop_folder(conn, &id)?;
                        }
                    }
                    None if fate.beats(&row.key) => {
                        let edited_after = fate
                            .order
                            .is_some_and(|order| row.modified > order.moved_at);
                        if !edited_after {
                            delete_unsent(conn, table, &id)?;
                        }
                    }
                    None => {}
                }
            }
            (_, row_id) => {
                // A delete for good queued here, or one whose row has an
                // item again.
                drop_queued()?;
                let (Some(deleted_at), Some(to), Some(row_id)) =
                    (deleted_at, fate.moved_to.as_ref(), row_id)
                else {
                    continue;
                };
                let ours = MoveKey {
                    moved_at: deleted_at,
                    ..MoveKey::default()
                };
                // A folder deleted for good stays deleted.
                if table == "notes" && fate.beats(&ours) {
                    continue;
                }
                // The copy goes too, once its item says it is that row: the
                // delete that names it is one end only. Sent without that,
                // see `push`. The item may have made the row again here.
                let there = queue_space(conn, &to.space)?;
                let copy: Option<(String, Option<String>)> = conn
                    .query_row(
                        "SELECT row_id, etag FROM sync_items
                          WHERE uid = ?1 AND space_id = ?2 AND kind = ?3 AND state = 'live'",
                        params![to.uid, there, kind],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let seen = match copy {
                    // Moved out of the trash this device deleted it from,
                    // and so restored first.
                    Some((copy, _))
                        if from_trash
                            && copy == row_id
                            && !restored::in_trash(conn, table, &copy)? =>
                    {
                        restored::let_go(conn, &copy)?;
                        continue;
                    }
                    Some((copy, etag)) if copy == row_id => {
                        if table == "collections" {
                            // A folder the other device shared stays, as
                            // the share.
                            if mindstream_storage_core::sharing::is_share_anchor(conn, &copy)? {
                                continue;
                            }
                            drop_folder(conn, &copy)?;
                        } else {
                            // A note changed after the delete stays.
                            let edited: bool = conn.query_row(
                                "SELECT modified > ?2 FROM notes WHERE id = ?1",
                                params![copy, deleted_at],
                                |r| r.get(0),
                            )?;
                            if edited {
                                continue;
                            }
                            conn.execute("DELETE FROM notes WHERE id = ?1", params![copy])?;
                        }
                        etag
                    }
                    Some(_) => continue,
                    None => None,
                };
                conn.execute(
                    "INSERT OR REPLACE INTO sync_items
                        (space_id, uid, kind, state, row_id, etag, deleted_at, from_trash,
                         from_folder)
                     VALUES (?1, ?2, ?3, 'retiring', ?4, ?5, ?6, ?7, ?8)",
                    params![
                        there,
                        to.uid,
                        kind,
                        row_id,
                        seen,
                        deleted_at,
                        from_trash,
                        from_folder
                    ],
                )?;
                follow_seen(conn, &to.space, &to.uid)?;
            }
        }
    }
    Ok(true)
}

/// The row `id` keeps its own later move over the one that took its item
/// to `to`: it is moved back from there, with the item there deleted in
/// the same request (`push`).
fn go_on_from(conn: &Connection, table: &str, id: &str, to: &Link) -> AppResult<()> {
    sync_items::forget(conn, kind_of(table), id)?;
    conn.execute(
        "INSERT INTO sync_items (space_id, uid, kind, state, row_id)
         VALUES (?1, ?2, ?3, 'retiring', ?4)
         ON CONFLICT (space_id, uid) DO UPDATE SET
            state = 'retiring', deleted_at = NULL,
            etag = CASE WHEN row_id IS excluded.row_id THEN etag END,
            row_id = excluded.row_id
          WHERE state = 'retiring' OR (kind = excluded.kind AND row_id IS excluded.row_id)",
        params![queue_space(conn, &to.space)?, to.uid, kind_of(table), id],
    )?;
    conn.execute(
        &format!("UPDATE {table} SET rev = rev + 1 WHERE id = ?1"),
        params![id],
    )?;
    follow_seen(conn, &to.space, &to.uid)
}

/// Delete a row that has no item, and what it held.
fn delete_unsent(conn: &Connection, table: &str, id: &str) -> AppResult<()> {
    conn.execute(
        "DELETE FROM sync_items WHERE row_id = ?1 AND kind = ?2",
        params![id, kind_of(table)],
    )?;
    if table == "notes" {
        mindstream_storage_core::assets::release_note_assets(conn, id)?;
    }
    conn.execute(&format!("DELETE FROM {table} WHERE id = ?1"), params![id])?;
    Ok(())
}

/// The item `uid` of `space` now matters to a row here. If a pull saw it
/// go already, that is applied now.
fn follow_seen(conn: &Connection, space: &str, uid: &str) -> AppResult<()> {
    let scope = scope_of_space(conn, space)?;
    let space_id = spaces::id(scope.as_deref());
    type Seen = (
        Option<String>,
        Option<String>,
        MoveKey,
        Option<String>,
        Option<Link>,
    );
    let seen: Option<Seen> = conn
        .query_row(
            &format!(
                "SELECT to_space, to_uid, {KEY_COLUMNS}, row_id, from_space, from_uid
                   FROM moves_seen WHERE space_id = ?1 AND uid = ?2"
            ),
            params![space_id, uid],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    read_key(r, 2)?,
                    r.get(6)?,
                    link(r.get(7)?, r.get(8)?),
                ))
            },
        )
        .optional()?;
    let Some((to_space, to_uid, order, row, came_from)) = seen else {
        return Ok(());
    };
    conn.execute(
        "DELETE FROM moves_seen WHERE space_id = ?1 AND uid = ?2",
        params![space_id, uid],
    )?;
    let fate = Fate {
        moved_to: link(to_space, to_uid),
        came_from,
        order: Some(order),
        row,
    };
    for table in ["collections", "notes"] {
        deleted_item(conn, table, uid, scope.as_deref(), &fate)?;
    }
    Ok(())
}

/// The items of attachments one commit of a pull deletes. The notes are read
/// once for all of them. Good for that commit only, in which no note changes.
#[derive(Default)]
pub(super) struct AssetDeletes {
    pub(super) uids: Vec<String>,
    mentions: Option<Mentions>,
}

impl AssetDeletes {
    /// A note at home in the space `space` that shows the attachment `id`.
    fn shown_by(&mut self, conn: &Connection, space: &str, id: &str) -> AppResult<Option<String>> {
        let mentions = match self.mentions.take().filter(|m| m.covers(id)) {
            Some(mentions) => mentions,
            None => {
                let mut ids = HashSet::from([id.to_string()]);
                for uid in &self.uids {
                    ids.extend(sync_items::row_of(conn, "asset", space, uid)?);
                }
                Mentions::read(conn, space, ids, true)?
            }
        };
        self.mentions
            .insert(mentions)
            .first_showing(conn, id, |_| false)
    }
}

/// Apply the delete of an attachment's item, one of `deletes` when the pull
/// brought more.
pub(super) fn delete_asset(
    conn: &Connection,
    etebase_uid: &str,
    scope: Option<&str>,
    deletes: &mut AssetDeletes,
) -> AppResult<()> {
    let space = spaces::id(scope);
    let Some(id) = sync_items::row_of(conn, "asset", space, etebase_uid)? else {
        // A delete queued here for the same item is done. Left in the queue,
        // an attachment that comes back to the space would take the item back
        // (`take_back_left_assets`), and could never go up on it. Next to a
        // delete from the trash it stays, for `restored::let_go` to find.
        conn.execute(
            "DELETE FROM sync_items
              WHERE kind = 'asset' AND uid = ?1 AND space_id = ?2 AND state = 'retiring'
                AND NOT EXISTS(SELECT 1 FROM sync_items t
                                WHERE t.space_id = ?2 AND t.state = 'retiring'
                                  AND t.from_trash = 1)",
            params![etebase_uid, space],
        )?;
        return Ok(());
    };
    let unsent: bool = conn.query_row(
        "SELECT rev > pushed_rev FROM assets WHERE space_id = ?1 AND id = ?2",
        params![space, id],
        |r| r.get(0),
    )?;
    let drawn_by = deletes.shown_by(conn, space, &id)?;
    if let Some(note_id) = &drawn_by {
        // An asset that is uploaded again goes up under a note that still
        // shows it. The note that created it may be the one just deleted,
        // which left `owning_note_id` NULL, and an asset without an owner is
        // never uploaded. Or it is still here and no longer shows the asset:
        // once it is deleted, other devices skip an asset that names it.
        conn.execute(
            "UPDATE assets SET owning_note_id = ?3 WHERE space_id = ?1 AND id = ?2",
            params![space, id, note_id],
        )?;
    }
    // A note here that waits for the space it was moved to still shows the
    // attachment here until that space's item takes it, which then lets it
    // go. The item is gone either way.
    let waited_for: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM asset_refs r JOIN notes n ON n.id = r.note_id
                        WHERE r.asset_id = ?2 AND n.space_id = ?1 AND n.claim != 'home')",
        params![space, id],
        |r| r.get(0),
    )?;
    if !unsent && drawn_by.is_none() && waited_for {
        sync_items::forget_asset(conn, space, &id)?;
        return Ok(());
    }
    if unsent || drawn_by.is_some() {
        sync_items::forget_asset(conn, space, &id)?;
        conn.execute(
            "UPDATE assets SET rev = rev + 1 WHERE space_id = ?1 AND id = ?2",
            params![space, id],
        )?;
        if !unsent {
            log::warn!(
                "[sync] kept asset item {etebase_uid}: deleted remotely but a note here still shows it; re-uploading"
            );
        }
        return Ok(());
    }
    conn.execute(
        "DELETE FROM assets WHERE space_id = ?1 AND id = ?2",
        params![space, id],
    )?;
    Ok(())
}

/// The item of the row `id`, in the folder `parent`, came in a pull. If it is
/// out of the trash that this device deleted it from, somebody restored it
/// and could not know of the delete: that is dropped, see
/// [`restored::let_go`]. A row whose folder is in the trash here, or was
/// deleted from it, comes out when that folder does.
pub(super) fn restored_elsewhere(
    conn: &Connection,
    id: &str,
    parent: Option<&str>,
    trashed: bool,
) -> AppResult<()> {
    if !restored::deletes(conn, id)? {
        return Ok(());
    }
    if trashed {
        return restored::in_trash_with(conn, id, None);
    }
    if let Some(parent) = parent {
        if restored::deletes(conn, parent)?
            || mindstream_storage_core::trash::collection_is_trashed(conn, parent)?
        {
            return restored::in_trash_with(conn, id, Some(parent));
        }
    }
    restored::let_go(conn, id)
}

/// Drop the delete queued here for the item `uid` of `scope`.
fn drop_retiring(conn: &Connection, scope: Option<&str>, uid: &str) -> AppResult<()> {
    conn.execute(
        "DELETE FROM sync_items WHERE space_id = ?1 AND uid = ?2 AND state = 'retiring'",
        params![spaces::id(scope), uid],
    )?;
    Ok(())
}

// ---------- pulled items ----------

/// What a pulled note or folder item may do with the row it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Claim {
    /// Write it, or make it.
    Write,
    /// Write it as the row's own item again, although the row is in
    /// another space now: a move of it here lost.
    Take,
    /// The item is one this device has a delete queued for, and the row it
    /// was is somewhere else now. Nothing is written under it.
    Retired,
    /// Not now, see [`Pulled::Refused`].
    Refuse,
}

/// What the item `uid` of `scope`, which says it is the row `id` and came
/// from `came_from` with the order `order`, may do here.
///
/// * There is no such row: write it, it is new here.
/// * The row is in that same space: write it. What two items of one space
///   do with one id is that space's business, as it always was. A row that
///   waited is home again.
/// * The row waits for exactly this item, which came from the item the row
///   was let go from: take it over.
/// * The item is one a move of this device starts from, see
///   [`pending_source`].
/// * Anything else: no.
///
/// `table` is a crate-internal literal.
#[allow(clippy::too_many_arguments)]
pub(super) fn may_write(
    conn: &Connection,
    table: &str,
    id: &str,
    uid: &str,
    scope: Option<&str>,
    came_from: Option<&Link>,
    order: &MoveKey,
    modified: i64,
    etag: &str,
) -> AppResult<Claim> {
    if let Some(claim) = pending_source(
        conn, table, id, uid, etag, scope, came_from, order, modified,
    )? {
        return Ok(claim);
    }
    let Some(row) = row(conn, table, id)? else {
        return Ok(Claim::Write);
    };
    // Two moves into one space: the one item stands for both, once the
    // space the move here leaves says so (`resolve_pending`), not on this
    // item's word. Until then the move here still goes up as its own.
    if row.scope.as_deref() == scope {
        let leaving: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_items
              WHERE kind = ?1 AND row_id = ?2 AND state = 'retiring'
                AND deleted_at IS NULL AND space_id != ?3)",
            params![kind_of(table), id, spaces::id(scope)],
            |r| r.get(0),
        )?;
        if leaving && row.uid.is_none() {
            return Ok(Claim::Refuse);
        }
        return Ok(Claim::Write);
    }
    let this = Link {
        space: wire_space(conn, scope)?,
        uid: uid.to_string(),
    };
    let awaited = row.awaits.as_ref() == Some(&this) && came_from == row.from.as_ref();
    if row.claim != "home" && awaited {
        return Ok(Claim::Write);
    }
    // The delete where the row was does not read. The item that says it
    // came from there is all there is to go by.
    if let Some(from) = came_from {
        if quarantine::source_set_aside(conn, from, row.scope.as_deref(), row.uid.as_deref())? {
            return Ok(Claim::Write);
        }
    }
    log::info!(
        "[sync] {table} {id}: item {uid} refused; the row is {} in {:?}, the item came from {:?}",
        row.claim,
        row.scope,
        came_from
    );
    Ok(Claim::Refuse)
}

/// A pulled item that a delete queued here names, or that came from where
/// a move this device has not sent yet starts. `None` when neither.
///
/// * A delete for good of the item: it is retired, unless it is a note
///   changed after the delete. Then the edit wins and the delete goes.
/// * The first half of a move of the row: the item changed in place since
///   the move. When that was a move of the row too (trashed, filed
///   elsewhere) and the later one, the row goes back to it and the move is
///   dropped. Otherwise the move stands and the item is retired; what it
///   holds that the row lacks is taken into the row first (`absorb_*`).
/// * An item of the vault that came from where the row's move starts: the
///   account moved the row twice from the same item, and the server has the
///   other. The later stands, see [`resolve_pending`]. Only in the vault,
///   which nobody else can write: elsewhere the delete has to say so too,
///   unless it does not read (`quarantine`). Then only someone who may
///   write where the row was can have deleted it, as in the vault.
#[allow(clippy::too_many_arguments)]
fn pending_source(
    conn: &Connection,
    table: &str,
    id: &str,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    came_from: Option<&Link>,
    order: &MoveKey,
    modified: i64,
) -> AppResult<Option<Claim>> {
    let kind = kind_of(table);
    let queued: Option<(Option<String>, Option<i64>)> = conn
        .query_row(
            "SELECT row_id, deleted_at FROM sync_items
              WHERE kind = ?1 AND uid = ?2 AND space_id = ?3 AND state = 'retiring'",
            params![kind, uid, spaces::id(scope)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((row_id, deleted_at)) = queued {
        if let Some(deleted_at) = deleted_at {
            // The copy of a row this device deleted, if it says it is. A
            // note changed after the delete is the one exception.
            if (table == "collections" || modified <= deleted_at) && row_id.as_deref() == Some(id) {
                conn.execute(
                    "UPDATE sync_items SET etag = ?3 WHERE space_id = ?1 AND uid = ?2",
                    params![spaces::id(scope), uid, etag],
                )?;
                return Ok(Some(Claim::Retired));
            }
            drop_retiring(conn, scope, uid)?;
            return Ok(None);
        }
        let Some(row) = row(conn, table, id)?.filter(|_| row_id.as_deref() == Some(id)) else {
            return Ok(Some(Claim::Retired));
        };
        // Moved out and back before it was sent: the row is that item's
        // again, and nothing is to be deleted.
        if row.scope.as_deref() == scope {
            drop_retiring(conn, scope, uid)?;
            return Ok(None);
        }
        if !order.is_later_than(&row.key) {
            return Ok(Some(Claim::Retired));
        }
        // The other device put the row somewhere on purpose, later. The
        // item takes it back, as one that took it over.
        drop_retiring(conn, scope, uid)?;
        return Ok(Some(Claim::Take));
    }

    let Some(came_from) = came_from else {
        return Ok(None);
    };
    let source = scope_of_space(conn, &came_from.space)?;
    // Elsewhere the delete has to say where the row went, unless it cannot
    // be read: then the item is all there is to go by (`quarantine`).
    if scope.is_some() && !quarantine::unreadable_delete(conn, source.as_deref(), &came_from.uid)? {
        return Ok(None);
    }
    let starts_there: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_items
          WHERE kind = ?1 AND uid = ?2 AND space_id = ?3 AND row_id = ?4
            AND state = 'retiring' AND deleted_at IS NULL)",
        params![kind, came_from.uid, spaces::id(source.as_deref()), id],
        |r| r.get(0),
    )?;
    if !starts_there {
        return Ok(None);
    }
    let fate = Fate {
        moved_to: Some(Link {
            space: wire_space(conn, scope)?,
            uid: uid.to_string(),
        }),
        came_from: Some(came_from.clone()),
        order: Some(*order),
        row: Some(id.to_string()),
    };
    resolve_pending(conn, table, &came_from.uid, source.as_deref(), &fate)?;
    // This move won and goes on from the item, or the item takes the row.
    let goes_on: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_items
          WHERE kind = ?1 AND uid = ?2 AND space_id = ?3 AND state = 'retiring')",
        params![kind, uid, spaces::id(scope)],
        |r| r.get(0),
    )?;
    Ok(goes_on.then_some(Claim::Retired))
}

/// The row `id` of `table` was written by an item of its own space, or
/// taken over by one: it is home there, and came from where that item did.
/// Every revision it sends says so too, see `push`.
pub(super) fn arrived(
    conn: &Connection,
    table: &str,
    id: &str,
    came_from: Option<&Link>,
) -> AppResult<()> {
    conn.execute(
        &format!(
            "UPDATE {table}
                SET claim = 'home', waited = 0, from_space = ?2, from_uid = ?3,
                    awaits_space = NULL, awaits_uid = NULL
              WHERE id = ?1"
        ),
        params![
            id,
            came_from.map(|link| &link.space),
            came_from.map(|link| &link.uid)
        ],
    )?;
    Ok(())
}

// ---------- after the pulls ----------

/// Rows that wait count one more sync. Once every space has been pulled
/// (`pulled_all`), one that has waited a sync for an item of a space this
/// device still cannot write to gives up, see [`give_up`]: the move went
/// where it cannot follow. One that has waited a few syncs gives up too: the item is not
/// coming after all. Either way the row was moved, and where it went this
/// device cannot tell.
///
/// Folders first: a folder's changed notes go with it.
pub(super) fn finish_waiting(conn: &mut Connection, pulled_all: bool) -> AppResult<()> {
    let tx = conn.transaction()?;
    for table in ["collections", "notes"] {
        let waiting: Vec<(String, i64, Option<String>)> = {
            let mut stmt = tx.prepare(&format!(
                "SELECT id, waited, awaits_space FROM {table} WHERE claim != 'home'"
            ))?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (id, waited, space) in waiting {
            // A sync later: a folder shared after this sync listed the
            // spaces is only seen by the next.
            let out_of_sight = pulled_all
                && waited >= 1
                && match &space {
                    Some(space) => reach(&tx, space)? != Reach::Writable,
                    None => true,
                };
            if out_of_sight || waited >= AWAITS {
                give_up(&tx, table, &id, Lost::Moved)?;
            }
        }
        tx.execute(
            &format!("UPDATE {table} SET waited = waited + 1 WHERE claim != 'home'"),
            [],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// What a pull saw go is kept only while an item is held back for it. That
/// this device stopped sharing a folder is kept until every space has been
/// pulled (`pulled_all`), see [`crate::sharing::ends_here`].
pub(super) fn forget_moves_seen(conn: &Connection, pulled_all: bool) -> AppResult<()> {
    // Kept: a move out of the item its row is still at home in here. Its
    // own delete has not been met, and may not read when it is
    // (`quarantine`).
    conn.execute(
        "DELETE FROM moves_seen
          WHERE (?1 OR uid != space_id)
            AND NOT EXISTS(SELECT 1 FROM sync_items t JOIN spaces s ON s.id = t.space_id
                            WHERE t.state = 'live' AND t.row_id = moves_seen.row_id
                              AND t.uid = moves_seen.from_uid
                              AND COALESCE(s.collection_uid, s.id) = moves_seen.from_space)",
        params![pulled_all],
    )?;
    Ok(())
}

/// A row belongs in the space its folder is in. Once every space has been
/// pulled, one that is not there was in the folder before the folder moved
/// to another space, by a move made here or one pulled as a linked move,
/// and the device that moved it did not know of the row or the row's own
/// move beat the folder's carry. It goes where its folder is, as a carry by
/// that folder.
///
/// A pull never puts a row into a folder of another space
/// (`resolve_parent_id`), so what is found here is always a folder that
/// moved away from its rows, never a pulled item asking to be taken
/// somewhere else.
///
/// Not the top of a share, whose space is its own. Not a row that waits,
/// nor into a folder this account can only read. Not a row in the trash:
/// being trashed beats the carry. It goes to the top of its own space
/// instead.
pub(super) fn follow_parent_space(conn: &mut Connection) -> AppResult<()> {
    let elsewhere = |t: &str| {
        format!(
            "SELECT {t}.id, p.space_id FROM {t}
               JOIN collections p ON p.id = {t}.parent_collection_id
              WHERE {t}.claim = 'home' AND p.claim = 'home' AND {t}.trashed_at IS NULL
                AND {t}.space_id != p.space_id
                AND NOT {}",
            read_only_scope("p")
        )
    };
    let tx = conn.transaction()?;
    loop {
        let folders: Vec<(String, Option<String>)> = {
            let mut stmt = tx.prepare(&format!(
                "{} AND collections.anchor = 0",
                elsewhere("collections")
            ))?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, spaces::scope(r.get(1)?))))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let Some((id, scope)) = folders.into_iter().next() else {
            break;
        };
        mindstream_storage_core::moves::carried(&tx, &id, true)?;
        mindstream_storage_core::moves::carried_row(&tx, "collections", &id, 1)?;
        mindstream_storage_core::sharing::carry_folder_subtree(&tx, &id, scope.as_deref(), true)?;
        log::info!("[sync] folder {id} follows the folder it is in to its space");
    }
    let notes: Vec<(String, Option<String>)> = {
        let mut stmt = tx.prepare(&elsewhere("notes"))?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, spaces::scope(r.get(1)?))))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (id, scope) in notes {
        mindstream_storage_core::moves::carried_row(&tx, "notes", &id, 1)?;
        sync_items::retire(&tx, "note", &id)?;
        mindstream_storage_core::sharing::rehome_assets_for_notes(
            &tx,
            std::slice::from_ref(&id),
            scope.as_deref(),
            true,
        )?;
        tx.execute(
            "UPDATE notes SET space_id = ?2, rev = rev + 1 WHERE id = ?1",
            params![id, spaces::id(scope.as_deref())],
        )?;
        mindstream_storage_core::sharing::take_back_left_items(&tx, "notes", "note")?;
        log::info!("[sync] note {id} follows the folder it is in to its space");
    }
    // A trashed row left behind goes to the top of its own space, where a
    // restore would put it, so that every device has it in the same place.
    for t in ["notes", "collections"] {
        let anchor = if t == "collections" {
            "AND anchor = 0"
        } else {
            ""
        };
        tx.execute(
            &format!(
                "UPDATE {t} SET rev = rev + 1, parent_collection_id =
                        (SELECT r.id FROM collections r
                          WHERE r.space_id = {t}.space_id AND r.anchor = 1)
                  WHERE trashed_at IS NOT NULL AND claim = 'home' {anchor}
                    AND EXISTS(SELECT 1 FROM collections p
                                WHERE p.id = {t}.parent_collection_id
                                  AND p.space_id != {t}.space_id)"
            ),
            [],
        )?;
    }
    file_at_top(&tx)?;
    tx.commit()?;
    Ok(())
}

/// A row of a share whose item named a folder this device does not have
/// there is at the top of the share, as on every other device. Its item
/// keeps what its author wrote: nothing goes up for it, so no device writes
/// over another's placement.
pub(super) fn file_at_top(conn: &Connection) -> AppResult<()> {
    for t in ["notes", "collections"] {
        let anchor = if t == "collections" {
            "AND anchor = 0"
        } else {
            ""
        };
        conn.execute(
            &format!(
                "UPDATE {t} SET {}, parent_collection_id =
                        (SELECT r.id FROM collections r
                          WHERE r.space_id = {t}.space_id AND r.anchor = 1)
                  WHERE parent_collection_id IS NULL AND claim = 'home' {anchor}
                    AND EXISTS(SELECT 1 FROM collections r
                                WHERE r.space_id = {t}.space_id AND r.anchor = 1)",
                unchanged(t)
            ),
            [],
        )?;
    }
    Ok(())
}

/// Where [`keep_copy`] puts the copy of a note.
pub(super) enum CopyPlace<'a> {
    /// The note was moved where this device cannot follow and goes from
    /// here. The copy takes its place, its history and its star, and an
    /// editor open on the note carries on in the copy
    /// (`SyncCompletedEvent::notes_replaced`).
    Instead,
    /// The note stays and takes a version its unsent work cannot merge
    /// with. The copy goes into the folder `parent` of the space `scope`,
    /// next to where the note is then. The note keeps its history and star.
    Beside {
        parent: Option<&'a str>,
        scope: Option<&'a str>,
    },
}

/// Keep the unsent work this device holds of the note `id` as a conflict
/// copy, and return the copy's id. The one maker of conflict copies.
///
/// The copy's id comes from the note's id and text, and its name from the
/// note's name and when it was last changed, so every device that holds the
/// same leftover makes the same copy, and it goes up as one item (`push`).
/// When the copy is here already, made here or by another device, the
/// leftover is merged into it as a pull merges: the later name, the tags,
/// and the content. The copy shows the note's attachments under their ids.
///
/// It carries no plugin data (Jannik, 2026-12-08): two notes would hold the
/// same Journal day. What the note held of it stays with the note, or with
/// the note that moved.
pub(super) fn keep_copy(tx: &Connection, id: &str, place: CopyPlace) -> AppResult<String> {
    let (title, body, kind, version, state, modified, space): (
        String,
        String,
        String,
        Option<i64>,
        Option<Vec<u8>>,
        i64,
        String,
    ) = tx.query_row(
        "SELECT title, body, note_kind, payload_schema, yrs_state, modified, space_id
           FROM notes WHERE id = ?1",
        params![id],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        },
    )?;
    // A plugin document's text is what its body mirrors; an older app could
    // leave the body behind it. Not of a version this app cannot read.
    let text = (crate::notes::is_valid_plugin_note_kind(&kind)
        && note_schema::is_known(&kind, version))
    .then(|| yrs_doc::text(state.as_deref().unwrap_or_default()))
    .flatten()
    .unwrap_or(body);
    let (parent, space) = match place {
        CopyPlace::Instead => (None, space),
        CopyPlace::Beside { parent, scope } => (parent, spaces::id(scope).to_string()),
    };
    let mut new = mindstream_storage_core::notes::copy_id(id, &text);
    // A copy of the same text that was moved to another space since, or that
    // is of a version this one does not merge with, is no longer this one's to
    // add to.
    loop {
        let there: Option<(String, Option<i64>)> = tx
            .query_row(
                "SELECT space_id, payload_schema FROM notes WHERE id = ?1",
                params![new],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((its_space, its_version)) = there else {
            break;
        };
        let apart = if its_space != space {
            space.clone()
        } else if !note_schema::merges(&kind, version, its_version) {
            version.map_or("version none".into(), |version| {
                format!("version {version}")
            })
        } else {
            break;
        };
        new = mindstream_storage_core::notes::copy_id(&new, &apart);
    }
    let instead = matches!(place, CopyPlace::Instead);
    let made = tx.execute(
        "INSERT INTO notes
                (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, note_kind, tags_state, space_id, payload_schema)
         SELECT ?2, CASE WHEN ?6 THEN parent_collection_id ELSE ?4 END, ?3, ?5, position,
                created, modified, trashed_at, yrs_state, note_kind, tags_state, ?7,
                payload_schema
           FROM notes WHERE id = ?1
         ON CONFLICT (id) DO NOTHING",
        params![
            id,
            new,
            copy_title(&title, modified),
            parent,
            text,
            instead,
            space
        ],
    )? > 0;
    if made {
        copy_contents(tx, id, &new, instead)?;
    } else {
        merge_into_copy(tx, id, &new)?;
    }
    copy_attachments(tx, id, &new, instead)?;
    if instead {
        tx.execute(
            "UPDATE note_versions SET note_id = ?2 WHERE note_id = ?1",
            params![id, new],
        )?;
        mindstream_storage_core::favourites::carry(tx, id, &new)?;
        tx.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
        record_replaced(tx, id, &new)?;
    }
    log::info!("[sync] kept the unsent changes of note {id} as its copy {new}");
    Ok(new)
}

/// The name of a copy of the note named `title`, last changed at
/// `modified`. Every device gives it alike, so it names no device.
fn copy_title(title: &str, modified: i64) -> String {
    let date = chrono::DateTime::from_timestamp_millis(modified)
        .unwrap_or_default()
        .format("%Y-%m-%d");
    format!("{title} (conflict, {date})")
}

/// The copy `new` was here already, made from the same text, here or by
/// another device. What the note `id` holds goes into it as a pull merges
/// it: the later name of the two, the tags, and its content. A drawing or
/// another kind whose text does not show all of it may hold more here. Not
/// the content of a copy of a version this app does not know, which nothing
/// here could have edited, nor across versions that don't merge.
fn merge_into_copy(tx: &Connection, id: &str, new: &str) -> AppResult<()> {
    let (title, modified, theirs): (String, i64, i64) = tx.query_row(
        "SELECT o.title, o.modified, c.modified FROM notes o, notes c
          WHERE o.id = ?1 AND c.id = ?2",
        params![id, new],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    if modified > theirs {
        tx.execute(
            "UPDATE notes SET title = ?2, modified = ?3, rev = rev + 1 WHERE id = ?1",
            params![new, copy_title(&title, modified), modified],
        )?;
    }
    merge_tags_into(tx, id, new)?;

    let (ours, theirs): (Option<i64>, Option<i64>) = tx.query_row(
        "SELECT o.payload_schema, c.payload_schema FROM notes o, notes c
          WHERE o.id = ?1 AND c.id = ?2",
        params![id, new],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let kind: String = tx.query_row(
        "SELECT note_kind FROM notes WHERE id = ?1",
        params![new],
        |r| r.get(0),
    )?;
    if !note_schema::merges(&kind, ours, theirs) || !note_schema::content_writable(tx, new)? {
        return Ok(());
    }
    if theirs < ours {
        note_schema::write_converted(tx, new, || {
            tx.execute(
                "UPDATE notes SET payload_schema = ?2, rev = rev + 1 WHERE id = ?1",
                params![new, ours],
            )?;
            Ok(())
        })?;
    }
    let (ours, theirs): (Option<Vec<u8>>, Option<Vec<u8>>) = tx.query_row(
        "SELECT o.yrs_state, c.yrs_state FROM notes o, notes c WHERE o.id = ?1 AND c.id = ?2",
        params![id, new],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let ours = ours.unwrap_or_default();
    let theirs = theirs
        .filter(|state| yrs_doc::decodes(state))
        .unwrap_or_default();
    if ours.is_empty() || !yrs_doc::decodes(&ours) || yrs_doc::contains_state(&theirs, &ours) {
        return Ok(());
    }
    let markdown = kind == crate::notes::NoteKind::Markdown.as_str();
    let plugin_text = crate::notes::is_valid_plugin_note_kind(&kind);
    // Two texts of the same words started apart, as two devices' copies of
    // a note no editor had opened: merged, the text would show twice. The
    // copy has the words already. A drawing's or ink's parts merge by key.
    if (markdown || plugin_text) && !theirs.is_empty() && !yrs_doc::share_history(&theirs, &ours) {
        return Ok(());
    }
    let merged = if theirs.is_empty() {
        ours
    } else {
        yrs_doc::merge_remote(&theirs, &ours)
    };
    // Its body shows the merged state, as after a pull.
    let body = if markdown {
        yrs_doc::markdown_body(&merged)
    } else if plugin_text {
        yrs_doc::text(&merged)
    } else {
        None
    };
    tx.execute(
        "UPDATE notes SET yrs_state = ?2, body = COALESCE(?3, body), rev = rev + 1
          WHERE id = ?1",
        params![new, merged, body],
    )?;
    Ok(())
}

/// Merge the tags of the note `id` into those of its copy `new`, as a pull
/// merges two devices' tags.
fn merge_tags_into(tx: &Connection, id: &str, new: &str) -> AppResult<()> {
    let state_of = |note: &str| -> AppResult<Vec<u8>> {
        let state: Option<Vec<u8>> = tx.query_row(
            "SELECT tags_state FROM notes WHERE id = ?1",
            params![note],
            |r| r.get(0),
        )?;
        // Tags without a state are only in `note_tags`.
        Ok(match state.filter(|s| !s.is_empty()) {
            Some(state) => state,
            None => tags_crdt::init(&load_tags_for_note(tx, note)?),
        })
    };
    let theirs = state_of(new)?;
    let merged = tags_crdt::merge(&theirs, &state_of(id)?);
    // A removal can change the state and not the tags shown.
    if merged != theirs {
        tx.execute(
            "UPDATE notes SET tags_state = ?2, rev = rev + 1 WHERE id = ?1",
            params![new, merged],
        )?;
    }
    let tags = tags_crdt::tags(&merged);
    if tags == load_tags_for_note(tx, new)? {
        return Ok(());
    }
    tx.execute("DELETE FROM note_tags WHERE note_id = ?1", params![new])?;
    for tag in &tags {
        tx.execute(
            "INSERT INTO note_tags(note_id, tag) VALUES (?1, ?2)",
            params![new, tag],
        )?;
    }
    Ok(())
}

/// What [`keep_copy`] gives the copy `new` of the note `id` it made,
/// besides its row: its tags, and when it takes the note's place, a place
/// in its own space.
fn copy_contents(tx: &Connection, id: &str, new: &str, instead: bool) -> AppResult<()> {
    tx.execute(
        "INSERT INTO note_tags(note_id, tag) SELECT ?2, tag FROM note_tags WHERE note_id = ?1",
        params![id, new],
    )?;
    if !instead {
        return Ok(());
    }
    // Its folder may have left for a space the note could not follow to.
    // It then goes to the top of the space it is in.
    tx.execute(
        "UPDATE notes SET parent_collection_id =
                (SELECT r.id FROM collections r
                  WHERE r.space_id = notes.space_id AND r.anchor = 1)
          WHERE id = ?1 AND trashed_at IS NULL
            AND EXISTS(SELECT 1 FROM collections p
                        WHERE p.id = notes.parent_collection_id
                          AND p.space_id != notes.space_id)",
        params![new],
    )?;
    Ok(())
}

/// The attachments of the note `id`, for its copy `new`, which shows them
/// under the same ids. One that is not in the copy's space, as when it went
/// ahead to where the note was moved and is gone from here, comes from
/// where the note has it. The copy owns those the note owned when it takes
/// the note's place (`instead`).
fn copy_attachments(tx: &Connection, id: &str, new: &str, instead: bool) -> AppResult<()> {
    let now = mindstream_storage_core::time::now_ms();
    let space: String = tx.query_row(
        "SELECT space_id FROM notes WHERE id = ?1",
        params![new],
        |r| r.get(0),
    )?;
    let attached: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT asset_id FROM asset_refs WHERE note_id = ?1
             UNION SELECT id FROM assets WHERE owning_note_id = ?1",
        )?;
        let rows = stmt.query_map(params![id], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for asset in attached {
        tx.execute(
            "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created,
                                modified, space_id, content_hash, unknown_fields)
             SELECT id, ?3, mime_type, bytes, size, created, ?4, ?2, content_hash,
                    unknown_fields
               FROM assets WHERE id = ?1 AND owning_note_id = ?5
              ORDER BY space_id LIMIT 1
             ON CONFLICT (space_id, id) DO NOTHING",
            params![asset, space, new, now, id],
        )?;
        let here: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM assets WHERE space_id = ?1 AND id = ?2)",
            params![space, asset],
            |r| r.get(0),
        )?;
        if !here {
            continue;
        }
        // Its item names a note of its space: the copy, once the note goes.
        if instead {
            tx.execute(
                "UPDATE assets SET owning_note_id = ?3
                  WHERE space_id = ?1 AND id = ?2
                    AND (owning_note_id IS NULL OR owning_note_id = ?4)",
                params![space, asset, new, id],
            )?;
        }
        mindstream_storage_core::assets::add_ref(tx, &asset, new)?;
    }
    Ok(())
}

/// A note that stays where it is while the folder it was in went where it
/// cannot follow: to a space this account can only read. It was never sent,
/// so nobody else has its id, and it keeps it. It goes to the top of its own
/// space.
pub(super) fn stay_behind(tx: &Connection, id: &str) -> AppResult<()> {
    tx.execute(
        "UPDATE notes SET parent_collection_id =
                (SELECT r.id FROM collections r
                  WHERE r.space_id = notes.space_id AND r.anchor = 1)
          WHERE id = ?1
            AND EXISTS(SELECT 1 FROM collections p
                        WHERE p.id = notes.parent_collection_id
                          AND p.space_id != notes.space_id)",
        params![id],
    )?;
    Ok(())
}

/// A note whose id this sync replaced with a copy's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NoteReplaced {
    pub old_id: String,
    pub new_id: String,
}

/// Note the copy `new` of `old` for the end of the sync. A temporary table
/// of the one connection, so a sync that rolls back reports nothing.
pub(crate) fn record_replaced(conn: &Connection, old: &str, new: &str) -> AppResult<()> {
    conn.execute(
        "CREATE TEMP TABLE IF NOT EXISTS replaced_notes (old_id TEXT PRIMARY KEY, new_id TEXT)",
        [],
    )?;
    // A copy of a copy made earlier in the same sync: the editor follows on.
    conn.execute(
        "UPDATE temp.replaced_notes SET new_id = ?2 WHERE new_id = ?1",
        params![old, new],
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO temp.replaced_notes (old_id, new_id) VALUES (?1, ?2)",
        params![old, new],
    )?;
    Ok(())
}

/// The notes this sync replaced with copies, see [`record_replaced`].
pub fn take_replaced(conn: &Connection) -> AppResult<Vec<NoteReplaced>> {
    conn.execute(
        "CREATE TEMP TABLE IF NOT EXISTS replaced_notes (old_id TEXT PRIMARY KEY, new_id TEXT)",
        [],
    )?;
    let replaced = {
        let mut stmt =
            conn.prepare("SELECT old_id, new_id FROM temp.replaced_notes ORDER BY old_id")?;
        let rows = stmt.query_map([], |r| {
            Ok(NoteReplaced {
                old_id: r.get(0)?,
                new_id: r.get(1)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    conn.execute("DELETE FROM temp.replaced_notes", [])?;
    Ok(replaced)
}
