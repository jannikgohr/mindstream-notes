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
//! A row whose item was moved away waits for the item to come, `awaiting`
//! it, or under `grace` while it went to a space this device does not have:
//! another space may still carry the move on to one it has. A row that was
//! clean is not kept waiting. It goes, and the item makes it again.
//!
//! Two moves of one row made while apart both start from the same item, and
//! the second device to sync finds it gone or changed. It decides by the
//! order of the two moves (`mindstream_storage_core::moves`) and either
//! gives way, or carries its own move on from where the other one put the
//! row. See [`resolve_pending`].

use super::*;
use mindstream_storage_core::deleted_notes;
use mindstream_storage_core::moves::{read_key, MoveKey, KEY_COLUMNS};

/// How many syncs a row waits for an item of a space it can see, or one of
/// a space it cannot see under `grace`, before it stays where it is.
const AWAITS: i64 = 3;
const GRACE: i64 = 1;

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

/// Whether a delete of the folder `id`'s item would take what this device
/// has not sent with it: changes, or rows made here.
fn holds_unsent(conn: &Connection, table: &str, id: &str) -> AppResult<bool> {
    if table == "notes" {
        return Ok(conn.query_row(
            "SELECT rev > pushed_rev FROM notes WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?);
    }
    Ok(conn.query_row(
        "WITH RECURSIVE subtree(id) AS (
            SELECT ?1
            UNION ALL
            SELECT c.id FROM collections c JOIN subtree s ON c.parent_collection_id = s.id
        )
        SELECT EXISTS(SELECT 1 FROM collections
                       WHERE id IN (SELECT id FROM subtree) AND rev > pushed_rev)
            OR EXISTS(SELECT 1 FROM notes
                       WHERE parent_collection_id IN (SELECT id FROM subtree)
                         AND rev > pushed_rev)",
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
    let claim = match reach(conn, &to.space)? {
        Reach::Writable => "awaiting",
        Reach::Unseen => "grace",
        // That folder would keep nothing of what the row holds.
        Reach::ReadOnly => return give_up(conn, table, id, Lost::Moved),
    };
    sync_items::forget(conn, kind_of(table), id)?;
    conn.execute(
        &format!(
            "UPDATE {table}
                SET claim = ?2, waited = 0,
                    from_space = ?3, from_uid = ?4, awaits_space = ?5, awaits_uid = ?6
              WHERE id = ?1"
        ),
        params![id, claim, from.space, from.uid, to.space, to.uid],
    )?;
    if table == "notes" && claim == "awaiting" {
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

/// The row `id` lost its item, and holds what was not sent.
///
/// Deleted for good, it goes up again under its id, in every space: an edit
/// wins over a delete. Moved where this device cannot follow, the id went
/// with the item. Under it here the row would be one id in two spaces, which
/// the devices that followed the move refuse. So a note's unsent changes stay
/// as a copy with an id of its own, see [`keep_as_copy`]. A folder of a
/// space shared with this account sends its changed notes to the vault, see
/// [`crate::sharing::keep_unpushed_notes`].
fn give_up(conn: &Connection, table: &str, id: &str, lost: Lost) -> AppResult<()> {
    let Some(row) = row(conn, table, id)? else {
        return Ok(());
    };
    // A clean note waited for nothing it could lose.
    if !holds_unsent(conn, table, id)? {
        conn.execute(&format!("DELETE FROM {table} WHERE id = ?1"), params![id])?;
        return Ok(());
    }
    if lost == Lost::Moved {
        match table {
            "notes" => {
                keep_as_copy(conn, id)?;
                return Ok(());
            }
            "collections" if shared_with_me(conn, row.scope.as_deref())? => {
                let kept = crate::sharing::keep_unpushed_notes(
                    conn,
                    row.scope.as_deref().unwrap_or(""),
                    Some(id),
                )?;
                for (old, new) in kept {
                    record_replaced(conn, &old, &new)?;
                }
                conn.execute("DELETE FROM collections WHERE id = ?1", params![id])?;
                return Ok(());
            }
            _ => {}
        }
    }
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

    fn beats(&self, key: &MoveKey) -> bool {
        self.order.is_none_or(|order| order.is_later_than(key))
    }
}

/// Apply a server-side deletion of the item `etebase_uid` of the space
/// `scope` to `table`.
///
/// A row whose item was moved goes, if this device has nothing of it to
/// send: the item it was moved to makes it again. One that holds unsent
/// changes waits for that item, see [`wait_for`]. A row deleted for good
/// goes, unless it holds unsent changes: an edit wins over a delete, see
/// [`give_up`].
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
        return delete_asset(conn, etebase_uid, scope);
    }
    let tx = conn.unchecked_transaction()?;
    if !deleted_item(&tx, table, etebase_uid, scope, fate)? {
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
        record_note_fate(&tx, scope, fate)?;
    }
    tx.commit()?;
    Ok(())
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
    // A folder copy whose item waits for `drop_emptied_folders` is still
    // that item's row.
    let deferred: Option<String> = conn
        .query_row(
            &format!(
                "SELECT t.row_id FROM sync_items t JOIN {table} r ON r.id = t.row_id
                  WHERE t.space_id = ?1 AND t.uid = ?2 AND t.kind = ?3 AND t.state = 'retiring'
                    AND t.held = 1 AND r.space_id = t.space_id AND NOT {}",
                has_live_sql(kind_of(table), "r.id")
            ),
            params![spaces::id(scope), uid, kind_of(table)],
            |r| r.get(0),
        )
        .optional()?;
    let mut matched = resolve_pending(conn, table, uid, scope, fate)?;
    let here = Link {
        space: wire_space(conn, scope)?,
        uid: uid.to_string(),
    };

    let home = sync_items::row_of(conn, kind_of(table), spaces::id(scope), uid)?.or(deferred);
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
        // What is not of this space has no say in whether the folder goes.
        if table == "collections" {
            keep_other_spaces(conn, &id)?;
        }
        let unsent = holds_unsent(conn, table, &id)?;
        let own = mindstream_storage_core::moves::key_of(conn, table, &id)?.unwrap_or_default();
        match &fate.moved_to {
            // Put somewhere on purpose here, later than the move took it:
            // the row stays, and goes on from where that move put it.
            Some(to) if unsent && !fate.beats(&own) => go_on_from(conn, table, &id, to)?,
            // A note waits even with nothing to send: its attachments go
            // ahead to where it went, and this device may hold one that
            // went nowhere else.
            Some(to)
                if unsent || (table == "notes" && reach(conn, &to.space)? == Reach::Writable) =>
            {
                wait_for(conn, table, &id, &here, to)?
            }
            None if unsent => give_up(conn, table, &id, Lost::Deleted)?,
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
    for id in waiting {
        matched = true;
        // The item it waits for was never seen: its own delete has to say
        // it was this row.
        if fate.row.as_deref() != Some(id.as_str()) {
            give_up(conn, table, &id, Lost::Moved)?;
            continue;
        }
        match &fate.moved_to {
            Some(to) => wait_for(conn, table, &id, &here, to)?,
            // Moved, then deleted for good where it went.
            None => give_up(conn, table, &id, Lost::Deleted)?,
        }
    }
    Ok(matched)
}

/// Rows of another space somewhere in the folder `id`, about to be deleted,
/// go to the top of their own space instead of going with it. A member's
/// copy from the 0.4 import waits in a shared folder that way for a sync.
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
/// - the other one deleted the row for good. A later delete wins over the
///   move and the row goes, unless it was changed after the delete, or is a
///   folder something is still in. The move otherwise stands, as a new item
///   where it went.
///
/// For a delete for good this device made, against a move made without
/// knowing of it: the later stands. When that is the delete, the copy the
/// move made is deleted too.
fn resolve_pending(
    conn: &Connection,
    table: &str,
    uid: &str,
    scope: Option<&str>,
    fate: &Fate,
) -> AppResult<bool> {
    let kind = kind_of(table);
    type Queued = (Option<String>, Option<i64>, Option<String>);
    let queued: Vec<Queued> = {
        let mut stmt = conn.prepare(
            "SELECT row_id, deleted_at, etag FROM sync_items
              WHERE kind = ?1 AND uid = ?2 AND space_id = ?3 AND state = 'retiring'",
        )?;
        let rows = stmt.query_map(params![kind, uid, spaces::id(scope)], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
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
    for (row_id, deleted_at, seen) in queued {
        let moving = match row_id.as_deref() {
            Some(id) => row(conn, table, id)?
                .filter(|row| row.scope.as_deref() != scope && row.uid.is_none()),
            None => None,
        };
        // A delete for good, pulled again, of a folder it left here because
        // something was still in it: that is still for
        // [`drop_emptied_folders`] to decide, by the later of the two.
        if table == "collections"
            && moving.is_some()
            && deleted_at.is_some()
            && seen.is_none()
            && fate.moved_to.is_none()
        {
            conn.execute(
                "UPDATE sync_items SET deleted_at = MAX(deleted_at, ?4)
                  WHERE kind = ?1 AND uid = ?2 AND space_id = ?3 AND state = 'retiring'",
                params![
                    kind,
                    uid,
                    spaces::id(scope),
                    fate.order.map_or(i64::MAX, |order| order.moved_at)
                ],
            )?;
            continue;
        }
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
                    None if fate.beats(&row.key) => {
                        let edited_after = fate
                            .order
                            .is_some_and(|order| row.modified > order.moved_at);
                        let holds_rows = table == "collections"
                            && conn.query_row(
                                "SELECT EXISTS(SELECT 1 FROM notes WHERE parent_collection_id = ?1)
                                     OR EXISTS(SELECT 1 FROM collections
                                                WHERE parent_collection_id = ?1)",
                                params![id],
                                |r| r.get::<_, bool>(0),
                            )?;
                        if !edited_after && !holds_rows {
                            delete_unsent(conn, table, &id)?;
                        } else if !edited_after {
                            // What is in it may be deleted later in this
                            // pull, see [`drop_emptied_folders`].
                            conn.execute(
                                "INSERT OR REPLACE INTO sync_items
                                    (space_id, uid, kind, state, row_id, deleted_at)
                                 VALUES (?1, ?2, 'folder', 'retiring', ?3, ?4)",
                                params![
                                    spaces::id(scope),
                                    uid,
                                    id,
                                    fate.order.map_or(i64::MAX, |order| order.moved_at)
                                ],
                            )?;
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
                if fate.beats(&ours) {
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
                    Some((copy, etag)) if copy == row_id => {
                        // Not one changed after the delete, nor a folder
                        // something is still in.
                        let (edited, holds): (bool, bool) = conn.query_row(
                            &format!(
                                "SELECT modified > ?2,
                                        EXISTS(SELECT 1 FROM notes WHERE parent_collection_id = ?1)
                                     OR EXISTS(SELECT 1 FROM collections
                                                WHERE parent_collection_id = ?1)
                                   FROM {table} WHERE id = ?1"
                            ),
                            params![copy, deleted_at],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )?;
                        if edited {
                            continue;
                        }
                        if holds {
                            // What is in it may go later in this pull, see
                            // [`drop_emptied_folders`].
                            conn.execute(
                                "UPDATE sync_items
                                    SET state = 'retiring', deleted_at = ?3, held = 1
                                  WHERE space_id = ?1 AND uid = ?2",
                                params![there, to.uid, deleted_at],
                            )?;
                            continue;
                        }
                        conn.execute(&format!("DELETE FROM {table} WHERE id = ?1"), params![copy])?;
                        etag
                    }
                    Some(_) => continue,
                    None => None,
                };
                conn.execute(
                    "INSERT OR REPLACE INTO sync_items
                        (space_id, uid, kind, state, row_id, etag, deleted_at)
                     VALUES (?1, ?2, ?3, 'retiring', ?4, ?5, ?6)",
                    params![there, to.uid, kind, row_id, seen, deleted_at],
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
            state = 'retiring', deleted_at = NULL, held = 0,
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

fn delete_asset(conn: &Connection, etebase_uid: &str, scope: Option<&str>) -> AppResult<()> {
    let space = spaces::id(scope);
    let Some(id) = sync_items::row_of(conn, "asset", space, etebase_uid)? else {
        return Ok(());
    };
    let unsent: bool = conn.query_row(
        "SELECT rev > pushed_rev FROM assets WHERE space_id = ?1 AND id = ?2",
        params![space, id],
        |r| r.get(0),
    )?;
    let drawn_by = crate::assets::live_note_referencing_asset(conn, &id, scope)?;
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

/// Drop the delete queued here for the item `uid` of `scope`.
fn drop_retiring(conn: &Connection, scope: Option<&str>, uid: &str) -> AppResult<()> {
    conn.execute(
        "DELETE FROM sync_items WHERE space_id = ?1 AND uid = ?2 AND state = 'retiring'",
        params![spaces::id(scope), uid],
    )?;
    Ok(())
}

// ---------- pulled items ----------

/// Take the row `id` of `table` for the shared folder `scope` after
/// [`Claim::Reshared`], retiring its vault item. Not when the item puts it in
/// a folder of another space, such as one the member moved out of the copy:
/// the row would join a folder of the vault, and the item stays unapplied. A
/// folder this shared folder is about to take as well does not count: folders
/// come in any order.
pub(super) fn take_reshared(
    conn: &Connection,
    table: &str,
    id: &str,
    parent: Option<&str>,
    scope: Option<&str>,
) -> AppResult<bool> {
    let elsewhere: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM collections WHERE id = ?1 AND space_id != ?2)",
        params![parent, spaces::id(scope)],
        |r| r.get(0),
    )?;
    let coming = match (elsewhere, parent, scope) {
        (true, Some(parent), Some(space)) => {
            mindstream_storage_core::old_vault::reshared(conn, "collections", parent, space)?
        }
        _ => false,
    };
    if elsewhere && !coming {
        log::info!("[sync] {table} {id}: its folder is in another space here; refused");
        return Ok(false);
    }
    sync_items::retire(conn, kind_of(table), id)?;
    Ok(true)
}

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
    /// Take a vault row the 0.4 import brought from a folder that was
    /// shared then and is shared again in this space, see
    /// `old_vault::reshared`. Its vault item goes. Remove after 0.5.x.
    Reshared,
}

/// What the item `uid` of `scope`, which says it is the row `id` and came
/// from `came_from` with the order `order`, may do here.
///
/// * There is no such row: write it, it is new here.
/// * The row is in that same space: write it. What two items of one space
///   do with one id is that space's business, as it always was. A row that
///   waited is home again.
/// * The row waits for exactly this item, which came from the item the row
///   was let go from: take it over. Under `grace` an item that came from the
///   one the row waits for carries the move on, from a space this device
///   cannot see, and takes it over too.
/// * The item is one a move of this device starts from, see
///   [`pending_source`].
/// * The row came from the 0.4 import, from a folder that this space shares
///   again: take it, see [`Claim::Reshared`].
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
    if row.scope.as_deref() == scope {
        // Two moves into one space: the one item stands for both, and the
        // delete queued here went with the other.
        if let Some(came_from) = came_from {
            conn.execute(
                "DELETE FROM sync_items
                  WHERE kind = ?1 AND row_id = ?2 AND uid = ?3 AND space_id = ?4
                    AND state = 'retiring'",
                params![
                    kind_of(table),
                    id,
                    came_from.uid,
                    spaces::id(scope_of_space(conn, &came_from.space)?.as_deref())
                ],
            )?;
        }
        return Ok(Claim::Write);
    }
    let this = Link {
        space: wire_space(conn, scope)?,
        uid: uid.to_string(),
    };
    let awaited = row.awaits.as_ref() == Some(&this) && came_from == row.from.as_ref();
    let carried_on =
        row.claim == "grace" && came_from.is_some() && came_from == row.awaits.as_ref();
    if row.claim != "home" && (awaited || carried_on) {
        return Ok(Claim::Write);
    }
    // The delete where the row was does not read. The item that says it
    // came from there is all there is to go by.
    if let Some(from) = came_from {
        if quarantine::source_set_aside(conn, from, row.scope.as_deref(), row.uid.as_deref())? {
            return Ok(Claim::Write);
        }
    }
    if let (None, Some(space)) = (row.scope.as_deref(), scope) {
        if mindstream_storage_core::old_vault::reshared(conn, table, id, space)? {
            return Ok(Claim::Reshared);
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
/// * A delete for good of the item: it is retired, unless it was changed
///   after the delete. Then the edit wins and the delete goes.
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
            // The copy of a row this device deleted, if it says it is.
            if modified <= deleted_at && row_id.as_deref() == Some(id) {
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

/// Rows that wait count one more sync. One that has waited long enough
/// gives up, see [`give_up`]: under `grace` after one sync, which is when a
/// move carried on elsewhere would have come; otherwise after a few, when
/// the item it waited for is not coming after all. Either way the row was
/// moved, and where it went this device cannot tell.
///
/// Folders first: a folder's changed notes go with it.
pub(super) fn finish_waiting(conn: &mut Connection) -> AppResult<()> {
    let tx = conn.transaction()?;
    for table in ["collections", "notes"] {
        let over: Vec<String> = {
            let mut stmt = tx.prepare(&format!(
                "SELECT id FROM {table}
                  WHERE (claim = 'grace' AND waited >= ?1) OR (claim = 'awaiting' AND waited >= ?2)"
            ))?;
            let rows = stmt.query_map(params![GRACE, AWAITS], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for id in over {
            give_up(&tx, table, &id, Lost::Moved)?;
        }
        tx.execute(
            &format!("UPDATE {table} SET waited = waited + 1 WHERE claim != 'home'"),
            [],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// A folder this device carried off that was deleted for good, later, while
/// something was still in it: once every space has been pulled, the delete
/// may have taken what was in it too. A folder that is empty now goes, the
/// ones inside first. One that still holds something stays where the carry
/// put it, and is asked again after every sync until it empties, is changed
/// after the delete or goes up as the carry's new item.
pub(super) fn drop_emptied_folders(conn: &mut Connection) -> AppResult<()> {
    let tx = conn.transaction()?;
    let marked = "FROM sync_items t JOIN collections c ON c.id = t.row_id
          WHERE t.kind = 'folder' AND t.state = 'retiring' AND t.deleted_at IS NOT NULL";
    let doomed = format!(
        "SELECT t.row_id {marked} AND c.space_id != t.space_id AND NOT {}",
        has_live_sql("folder", "c.id")
    );
    loop {
        let empty: Vec<String> = {
            let mut stmt = tx.prepare(&format!(
                "{doomed} AND c.modified <= t.deleted_at
                   AND NOT EXISTS(SELECT 1 FROM notes n WHERE n.parent_collection_id = c.id)
                   AND NOT EXISTS(SELECT 1 FROM collections k WHERE k.parent_collection_id = c.id)"
            ))?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        if empty.is_empty() {
            break;
        }
        for id in empty {
            delete_unsent(&tx, "collections", &id)?;
        }
    }
    // What is left of them keeps only its marker, while it was not changed
    // after the delete. A marker goes once its folder went up as a new item.
    tx.execute(
        &format!(
            "DELETE FROM sync_items WHERE (space_id, uid) IN (
                SELECT o.space_id, o.uid FROM sync_items o JOIN collections c ON c.id = o.row_id
                 WHERE o.kind = 'folder' AND o.state = 'retiring' AND o.row_id IN ({doomed})
                   AND NOT (o.etag IS NULL AND o.deleted_at IS NOT NULL
                            AND c.space_id != o.space_id AND c.modified <= o.deleted_at)
                UNION
                SELECT t.space_id, t.uid {marked} AND t.etag IS NULL
                   AND c.space_id != t.space_id AND {})",
            has_live_sql("folder", "c.id")
        ),
        [],
    )?;
    // The same for a copy such a carry made that a pull brought here, whose
    // item is queued for deletion: it goes with its item if it is empty now,
    // and keeps the item otherwise.
    let copies = format!(
        "SELECT t.row_id FROM sync_items t JOIN collections c ON c.id = t.row_id
          WHERE t.kind = 'folder' AND t.held = 1 AND c.space_id = t.space_id AND NOT {}",
        has_live_sql("folder", "c.id")
    );
    loop {
        let empty: Vec<String> = {
            let mut stmt = tx.prepare(&format!(
                "{copies} AND c.modified <= t.deleted_at
                   AND NOT EXISTS(SELECT 1 FROM notes n WHERE n.parent_collection_id = c.id)
                   AND NOT EXISTS(SELECT 1 FROM collections k WHERE k.parent_collection_id = c.id)"
            ))?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        if empty.is_empty() {
            break;
        }
        for id in empty {
            tx.execute("DELETE FROM collections WHERE id = ?1", params![id])?;
        }
    }
    tx.execute(
        &format!(
            "UPDATE sync_items SET state = 'live', deleted_at = NULL, held = 0
              WHERE kind = 'folder' AND held = 1 AND row_id IN ({copies})
                AND space_id = (SELECT space_id FROM collections WHERE id = sync_items.row_id)"
        ),
        [],
    )?;
    // The copies that went leave their item's delete queued, and nothing
    // held any more.
    tx.execute("UPDATE sync_items SET held = 0 WHERE held = 1", [])?;
    tx.commit()?;
    Ok(())
}

/// What a pull saw go is kept only while an item is held back for it.
pub(super) fn forget_moves_seen(conn: &Connection) -> AppResult<()> {
    // Kept: a move out of the item its row is still at home in here. Its
    // own delete has not been met, and may not read when it is
    // (`quarantine`).
    conn.execute(
        "DELETE FROM moves_seen
          WHERE NOT EXISTS(SELECT 1 FROM sync_items t JOIN spaces s ON s.id = t.space_id
                            WHERE t.state = 'live' AND t.row_id = moves_seen.row_id
                              AND t.uid = moves_seen.from_uid
                              AND COALESCE(s.collection_uid, s.id) = moves_seen.from_space)",
        [],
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
    // 0.5.x only: a copy the 0.4 import made waits for its shared folder.
    let reshare_pending =
        mindstream_storage_core::old_vault::share_pending_sql(conn, "p.space_id")?;
    let elsewhere = |t: &str| {
        format!(
            "SELECT {t}.id, p.space_id FROM {t}
               JOIN collections p ON p.id = {t}.parent_collection_id
              WHERE {t}.claim = 'home' AND p.claim = 'home' AND {t}.trashed_at IS NULL
                AND {t}.space_id != p.space_id
                AND NOT {} AND NOT {reshare_pending}",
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
                "UPDATE {t} SET {UNCHANGED}, parent_collection_id =
                        (SELECT r.id FROM collections r
                          WHERE r.space_id = {t}.space_id AND r.anchor = 1)
                  WHERE parent_collection_id IS NULL AND claim = 'home' {anchor}
                    AND EXISTS(SELECT 1 FROM collections r
                                WHERE r.space_id = {t}.space_id AND r.anchor = 1)"
            ),
            [],
        )?;
    }
    Ok(())
}

/// Keep what this device holds of the note `id`, which was moved where this
/// device cannot follow, as a conflict copy where the note was. The copy's
/// id comes from the note's id and text, so every device that holds the same
/// leftover makes the same copy. It shows the note's attachments under their
/// ids, as the note did. Returns the copy's id.
///
/// An editor open on the note carries on in the copy: the sync reports both
/// ids (`SyncCompletedEvent::notes_replaced`).
pub(super) fn keep_as_copy(tx: &Connection, id: &str) -> AppResult<String> {
    let (title, body, modified): (String, String, i64) = tx.query_row(
        "SELECT title, body, modified FROM notes WHERE id = ?1",
        params![id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let mut new = mindstream_storage_core::notes::copy_id(id, &body);
    // A copy of the same text that was moved to another space since is no
    // longer this one's to add to.
    loop {
        let elsewhere: Option<String> = tx
            .query_row(
                "SELECT o.space_id FROM notes c, notes o
                  WHERE c.id = ?1 AND o.id = ?2 AND c.space_id != o.space_id",
                params![new, id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(space) = elsewhere else { break };
        new = mindstream_storage_core::notes::copy_id(&new, &space);
    }
    let date = chrono::DateTime::from_timestamp_millis(modified)
        .unwrap_or_default()
        .format("%Y-%m-%d");
    let made = tx.execute(
        "INSERT INTO notes
                (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, note_kind,
                 tags_state, space_id)
         SELECT ?2, parent_collection_id, ?3, body, position, created, modified, trashed_at,
                yrs_state, note_kind, tags_state,
                space_id
           FROM notes WHERE id = ?1
         ON CONFLICT (id) DO NOTHING",
        params![id, new, format!("{title} (conflict, {date})")],
    )? > 0;
    if made {
        copy_contents(tx, id, &new)?;
    } else {
        merge_into_copy(tx, id, &new)?;
    }
    copy_attachments(tx, id, &new)?;
    mindstream_storage_core::favourites::carry(tx, id, &new)?;
    tx.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
    record_replaced(tx, id, &new)?;
    log::info!("[sync] kept the unsent changes of note {id} as its copy {new}");
    Ok(new)
}

/// The copy `new` was here already, made from the same text. A drawing or
/// another kind whose text does not show all of it may still hold more here:
/// it goes into the copy, merged as a pull merges it.
fn merge_into_copy(tx: &Connection, id: &str, new: &str) -> AppResult<()> {
    let (ours, theirs): (Option<Vec<u8>>, Option<Vec<u8>>) = tx.query_row(
        "SELECT o.yrs_state, c.yrs_state FROM notes o, notes c WHERE o.id = ?1 AND c.id = ?2",
        params![id, new],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let ours = ours.unwrap_or_default();
    let theirs = theirs.unwrap_or_default();
    if ours.is_empty() || mindstream_storage_core::yrs_doc::contains_state(&theirs, &ours) {
        return Ok(());
    }
    let merged = if theirs.is_empty() {
        ours
    } else {
        mindstream_storage_core::yrs_doc::merge_remote(&theirs, &ours)
    };
    tx.execute(
        "UPDATE notes SET yrs_state = ?2, rev = rev + 1 WHERE id = ?1",
        params![new, merged],
    )?;
    Ok(())
}

/// What [`keep_as_copy`] gives the copy `new` of the note `id` it made,
/// besides its row: its place, tags and history.
fn copy_contents(tx: &Connection, id: &str, new: &str) -> AppResult<()> {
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
    tx.execute(
        "INSERT INTO note_tags(note_id, tag) SELECT ?2, tag FROM note_tags WHERE note_id = ?1",
        params![id, new],
    )?;
    tx.execute(
        "UPDATE note_versions SET note_id = ?2 WHERE note_id = ?1",
        params![id, new],
    )?;
    Ok(())
}

/// The attachments of the note `id`, for its copy `new` in the same space,
/// which shows them under the same ids. One that went ahead to where the
/// note was moved and is gone from here comes back from there.
fn copy_attachments(tx: &Connection, id: &str, new: &str) -> AppResult<()> {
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
        tx.execute(
            "UPDATE assets SET owning_note_id = ?3
              WHERE space_id = ?1 AND id = ?2
                AND (owning_note_id IS NULL OR owning_note_id = ?4)",
            params![space, asset, new, id],
        )?;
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
fn record_replaced(conn: &Connection, old: &str, new: &str) -> AppResult<()> {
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
