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

fn kind_of(table: &str) -> &'static str {
    if table == "notes" {
        "note"
    } else {
        "folder"
    }
}

// ---------- spaces ----------

fn vault_uid(conn: &Connection) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT etebase_collection_uid FROM sync_state WHERE kind = ?1",
            params![KIND_VAULT],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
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
    let anchor: Option<bool> = conn
        .query_row(
            "SELECT shared_role = 'read_only' AND COALESCE(shared_by_me, 0) = 0
               FROM collections WHERE share_scope_id = ?1 AND share_id IS NOT NULL",
            params![space],
            |r| r.get::<_, Option<bool>>(0),
        )
        .optional()?
        .map(|read_only| read_only.unwrap_or(false));
    Ok(match anchor {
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
        "SELECT EXISTS(SELECT 1 FROM collections
          WHERE share_scope_id = ?1 AND share_id IS NOT NULL AND COALESCE(shared_by_me, 0) = 0)",
        params![scope],
        |r| r.get(0),
    )?)
}

fn read_only_scope(t: &str) -> String {
    format!(
        "EXISTS(SELECT 1 FROM collections o
                 WHERE o.share_scope_id = {t}.share_scope_id AND o.shared_role = 'read_only'
                   AND COALESCE(o.shared_by_me, 0) = 0)"
    )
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
                "SELECT share_scope_id, etebase_uid, claim, from_space, from_uid,
                        awaits_space, awaits_uid, modified, {KEY_COLUMNS}
                   FROM {table} WHERE id = ?1"
            ),
            params![id],
            |r| {
                Ok(Row {
                    scope: r.get(0)?,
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
            "SELECT dirty = 1 FROM notes WHERE id = ?1",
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
        SELECT EXISTS(SELECT 1 FROM collections WHERE id IN (SELECT id FROM subtree) AND dirty = 1)
            OR EXISTS(SELECT 1 FROM notes
                       WHERE parent_collection_id IN (SELECT id FROM subtree) AND dirty = 1)",
        params![id],
        |r| r.get(0),
    )?)
}

/// Let the row `id` wait for the item `to`, having been the item `from`.
fn wait_for(conn: &Connection, table: &str, id: &str, from: &Link, to: &Link) -> AppResult<()> {
    let claim = match reach(conn, &to.space)? {
        Reach::Writable => "awaiting",
        Reach::Unseen => "grace",
        // That folder would keep nothing of what the row holds.
        Reach::ReadOnly => return give_up(conn, table, id),
    };
    conn.execute(
        &format!(
            "UPDATE {table}
                SET claim = ?2, waited = 0, etebase_uid = NULL, etebase_etag = NULL,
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
        )?;
    }
    follow_seen(conn, &to.space, &to.uid)
}

/// The row `id` lost its item for good, or the item it waited for is not
/// coming, and it holds what was not sent. In the vault, and in a folder
/// this account shares, it goes up again under its id: an edit wins over a
/// delete. In a folder shared with this account, a note is kept as a new
/// note, see [`recover_as_new_note`], and a folder's changed notes go to the
/// vault, see [`crate::sharing::keep_unpushed_notes`].
fn give_up(conn: &Connection, table: &str, id: &str) -> AppResult<()> {
    let Some(row) = row(conn, table, id)? else {
        return Ok(());
    };
    // A clean note waited for nothing it could lose.
    if !holds_unsent(conn, table, id)? {
        conn.execute(&format!("DELETE FROM {table} WHERE id = ?1"), params![id])?;
        return Ok(());
    }
    let shared = row.scope.is_some();
    match table {
        "notes" if shared => return recover_as_new_note(conn, id),
        "collections" if shared_with_me(conn, row.scope.as_deref())? => {
            crate::sharing::keep_unpushed_notes(
                conn,
                row.scope.as_deref().unwrap_or(""),
                Some(id),
            )?;
            conn.execute("DELETE FROM collections WHERE id = ?1", params![id])?;
            return Ok(());
        }
        _ => {}
    }
    conn.execute(
        &format!(
            "UPDATE {table}
                SET claim = 'home', waited = 0, etebase_uid = NULL, etebase_etag = NULL,
                    dirty = 1, from_space = NULL, from_uid = NULL, awaits_space = NULL,
                    awaits_uid = NULL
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
            order: None,
            row: None,
        }
    }

    pub(super) fn of(meta: &ItemMeta) -> Fate {
        Fate {
            moved_to: meta.moved_to.clone(),
            order: meta.order,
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
                        (space, uid, to_space, to_uid, {KEY_COLUMNS}, row_id)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"
                ),
                params![
                    wire_space(&tx, scope)?,
                    etebase_uid,
                    to.map(|to| &to.space),
                    to.map(|to| &to.uid),
                    order.moved_at,
                    order.carry_gen,
                    order.carry_depth,
                    order.carried_at,
                    fate.row
                ],
            )?;
        }
    }
    tx.commit()?;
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

    // Or the row that was the item before this device signed out, see
    // `auth::reset_sync_cursors`.
    let home: Option<String> = conn
        .query_row(
            &format!(
                "SELECT id FROM {table}
                  WHERE share_scope_id IS ?2
                    AND (etebase_uid = ?1
                         OR (etebase_uid IS NULL AND claim = 'home'
                             AND from_space = ?3 AND from_uid = ?1
                             AND NOT EXISTS(SELECT 1 FROM tombstones t
                                             WHERE t.row_id = {table}.id)))"
            ),
            params![uid, scope, here.space],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = home {
        matched = true;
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
            None if unsent => give_up(conn, table, &id)?,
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
            give_up(conn, table, &id)?;
            continue;
        }
        match &fate.moved_to {
            Some(to) => wait_for(conn, table, &id, &here, to)?,
            None => give_up(conn, table, &id)?,
        }
    }
    Ok(matched)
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
            "SELECT row_id, deleted_at, seen_etag FROM tombstones
              WHERE kind = ?1 AND etebase_uid = ?2 AND share_scope_id IS ?3",
        )?;
        let rows = stmt.query_map(params![kind, uid, scope], |r| {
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
            "DELETE FROM tombstones WHERE kind = ?1 AND etebase_uid = ?2 AND share_scope_id IS ?3",
            params![kind, uid, scope],
        )?;
        Ok(())
    };
    for (row_id, deleted_at, seen) in queued {
        // Queued on the word of a delete that named this item, and never
        // confirmed by it: only its own delete saying it was the row counts.
        if seen.is_none() && fate.row != row_id {
            drop_queued()?;
            continue;
        }
        let moving = match row_id.as_deref() {
            Some(id) => row(conn, table, id)?
                .filter(|row| row.scope.as_deref() != scope && row.uid.is_none()),
            None => None,
        };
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
                                "INSERT OR REPLACE INTO tombstones
                                    (kind, etebase_uid, queued_at, share_scope_id, row_id,
                                     deleted_at)
                                 VALUES ('folder', ?1, ?2, ?3, ?4, ?5)",
                                params![
                                    uid,
                                    mindstream_storage_core::time::now_ms(),
                                    scope,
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
                let there = scope_of_space(conn, &to.space)?;
                let copy: Option<(String, Option<String>)> = conn
                    .query_row(
                        &format!(
                            "SELECT id, etebase_etag FROM {table}
                              WHERE etebase_uid = ?1 AND share_scope_id IS ?2"
                        ),
                        params![to.uid, there],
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
                                "INSERT OR REPLACE INTO tombstones
                                    (kind, etebase_uid, queued_at, share_scope_id, seen_etag,
                                     row_id, deleted_at)
                                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                                params![
                                    kind,
                                    to.uid,
                                    mindstream_storage_core::time::now_ms(),
                                    there,
                                    etag,
                                    copy,
                                    deleted_at
                                ],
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
                    "INSERT OR REPLACE INTO tombstones
                        (kind, etebase_uid, queued_at, share_scope_id, seen_etag, row_id,
                         deleted_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        kind,
                        to.uid,
                        mindstream_storage_core::time::now_ms(),
                        there,
                        seen,
                        row_id,
                        deleted_at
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
    conn.execute(
        "INSERT INTO tombstones (kind, etebase_uid, queued_at, share_scope_id, seen_etag, row_id)
         VALUES (?1, ?2, ?3, ?4, NULL, ?5)
         ON CONFLICT(kind, etebase_uid) DO UPDATE SET
            share_scope_id = excluded.share_scope_id, deleted_at = NULL,
            seen_etag = CASE WHEN row_id IS excluded.row_id THEN seen_etag END,
            row_id = excluded.row_id",
        params![
            kind_of(table),
            to.uid,
            mindstream_storage_core::time::now_ms(),
            scope_of_space(conn, &to.space)?,
            id
        ],
    )?;
    conn.execute(
        &format!(
            "UPDATE {table} SET etebase_uid = NULL, etebase_etag = NULL, dirty = 1 WHERE id = ?1"
        ),
        params![id],
    )?;
    follow_seen(conn, &to.space, &to.uid)
}

/// Delete a row that has no item, and what it held.
fn delete_unsent(conn: &Connection, table: &str, id: &str) -> AppResult<()> {
    conn.execute(
        "DELETE FROM tombstones WHERE row_id = ?1 AND kind = ?2",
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
    type Seen = (Option<String>, Option<String>, MoveKey, Option<String>);
    let seen: Option<Seen> = conn
        .query_row(
            &format!(
                "SELECT to_space, to_uid, {KEY_COLUMNS}, row_id FROM moves_seen
                  WHERE space = ?1 AND uid = ?2"
            ),
            params![space, uid],
            |r| Ok((r.get(0)?, r.get(1)?, read_key(r, 2)?, r.get(6)?)),
        )
        .optional()?;
    let Some((to_space, to_uid, order, row)) = seen else {
        return Ok(());
    };
    conn.execute(
        "DELETE FROM moves_seen WHERE space = ?1 AND uid = ?2",
        params![space, uid],
    )?;
    let fate = Fate {
        moved_to: link(to_space, to_uid),
        order: Some(order),
        row,
    };
    let scope = scope_of_space(conn, space)?;
    for table in ["collections", "notes"] {
        deleted_item(conn, table, uid, scope.as_deref(), &fate)?;
    }
    Ok(())
}

fn delete_asset(conn: &Connection, etebase_uid: &str, scope: Option<&str>) -> AppResult<()> {
    let drawn_by = note_still_drawing(conn, etebase_uid, scope)?;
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
        "UPDATE assets SET etebase_uid = NULL, etebase_etag = NULL, claim = 'let_go'
         WHERE etebase_uid = ?1 AND share_scope_id IS ?2 AND dirty = 1",
        params![etebase_uid, scope],
    )?;
    if detached > 0 {
        return Ok(());
    }
    if drawn_by.is_some() {
        conn.execute(
            "UPDATE assets SET etebase_uid = NULL, etebase_etag = NULL, claim = 'let_go',
                    dirty = 1
             WHERE etebase_uid = ?1 AND share_scope_id IS ?2",
            params![etebase_uid, scope],
        )?;
        log::warn!(
            "[sync] kept asset item {etebase_uid}: deleted remotely but a note here still shows it; re-uploading"
        );
        return Ok(());
    }
    conn.execute(
        "DELETE FROM assets WHERE etebase_uid = ?1 AND share_scope_id IS ?2",
        params![etebase_uid, scope],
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

// ---------- pulled items ----------

/// What a pulled note or folder item may do with the row it names.
#[derive(Debug, PartialEq, Eq)]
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
///   was let go from: take it over. Under `grace` an item that came from the
///   one the row waits for carries the move on, from a space this device
///   cannot see, and takes it over too.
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
    if row.scope.as_deref() == scope {
        // Two moves into one space: the one item stands for both, and the
        // delete queued here went with the other.
        if let Some(came_from) = came_from {
            conn.execute(
                "DELETE FROM tombstones
                  WHERE kind = ?1 AND row_id = ?2 AND etebase_uid = ?3 AND share_scope_id IS ?4",
                params![
                    kind_of(table),
                    id,
                    came_from.uid,
                    scope_of_space(conn, &came_from.space)?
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
///   which nobody else can write: elsewhere the delete has to say so too.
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
            "SELECT row_id, deleted_at FROM tombstones
              WHERE kind = ?1 AND etebase_uid = ?2 AND share_scope_id IS ?3",
            params![kind, uid, scope],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((row_id, deleted_at)) = queued {
        if let Some(deleted_at) = deleted_at {
            // The copy of a row this device deleted, if it says it is.
            if modified <= deleted_at && row_id.as_deref() == Some(id) {
                conn.execute(
                    "UPDATE tombstones SET seen_etag = ?3 WHERE kind = ?1 AND etebase_uid = ?2",
                    params![kind, uid, etag],
                )?;
                return Ok(Some(Claim::Retired));
            }
            conn.execute(
                "DELETE FROM tombstones WHERE kind = ?1 AND etebase_uid = ?2",
                params![kind, uid],
            )?;
            return Ok(None);
        }
        let Some(row) = row(conn, table, id)?.filter(|_| row_id.as_deref() == Some(id)) else {
            return Ok(Some(Claim::Retired));
        };
        // Moved out and back before it was sent: the row is that item's
        // again, and nothing is to be deleted.
        if row.scope.as_deref() == scope {
            conn.execute(
                "DELETE FROM tombstones WHERE kind = ?1 AND etebase_uid = ?2",
                params![kind, uid],
            )?;
            return Ok(None);
        }
        if !order.is_later_than(&row.key) {
            return Ok(Some(Claim::Retired));
        }
        // The other device put the row somewhere on purpose, later. The
        // item takes it back, as one that took it over.
        conn.execute(
            "DELETE FROM tombstones WHERE kind = ?1 AND etebase_uid = ?2",
            params![kind, uid],
        )?;
        return Ok(Some(Claim::Take));
    }

    let (Some(came_from), None) = (came_from, scope) else {
        return Ok(None);
    };
    let source = scope_of_space(conn, &came_from.space)?;
    let starts_there: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM tombstones
          WHERE kind = ?1 AND etebase_uid = ?2 AND share_scope_id IS ?3 AND row_id = ?4
            AND deleted_at IS NULL)",
        params![kind, came_from.uid, source, id],
        |r| r.get(0),
    )?;
    if !starts_there {
        return Ok(None);
    }
    let fate = Fate {
        moved_to: Some(Link {
            space: wire_space(conn, None)?,
            uid: uid.to_string(),
        }),
        order: Some(*order),
        row: Some(id.to_string()),
    };
    resolve_pending(conn, table, &came_from.uid, source.as_deref(), &fate)?;
    // This move won and goes on from the item, or the item takes the row.
    let goes_on: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM tombstones
          WHERE kind = ?1 AND etebase_uid = ?2 AND share_scope_id IS NULL)",
        params![kind, uid],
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

/// Whether an asset pulled from `scope` may write the row `id`: there is
/// none, it is in that space, or its own space let it go.
pub(super) fn may_write_asset(conn: &Connection, id: &str, scope: Option<&str>) -> AppResult<bool> {
    let home: Option<(Option<String>, Option<String>, String)> = conn
        .query_row(
            "SELECT share_scope_id, etebase_uid, claim FROM assets WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(match home {
        None => true,
        Some((home, ..)) if home.as_deref() == scope => true,
        Some((_, None, claim)) => claim == "let_go",
        Some(_) => false,
    })
}

// ---------- after the pulls ----------

/// Rows that wait count one more sync. One that has waited long enough
/// stays where it is, see [`give_up`]: under `grace` after one sync, which
/// is when a move carried on elsewhere would have come; otherwise after a
/// few, when the item it waited for is not coming after all.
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
            give_up(&tx, table, &id)?;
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
/// put it, as a folder an edit kept.
pub(super) fn drop_emptied_folders(conn: &mut Connection) -> AppResult<()> {
    let tx = conn.transaction()?;
    let doomed = "SELECT t.row_id FROM tombstones t JOIN collections c ON c.id = t.row_id
                   WHERE t.kind = 'folder' AND t.deleted_at IS NOT NULL
                     AND c.etebase_uid IS NULL AND c.share_scope_id IS NOT t.share_scope_id";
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
    tx.execute(
        &format!("DELETE FROM tombstones WHERE kind = 'folder' AND row_id IN ({doomed})"),
        [],
    )?;
    // The same for a copy such a carry made that a pull brought here, whose
    // item is queued for deletion: it goes with its item if it is empty now.
    let copies = "SELECT t.row_id FROM tombstones t JOIN collections c ON c.id = t.row_id
                   WHERE t.kind = 'folder' AND t.deleted_at IS NOT NULL
                     AND c.etebase_uid = t.etebase_uid AND c.share_scope_id IS t.share_scope_id";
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
        &format!("DELETE FROM tombstones WHERE kind = 'folder' AND row_id IN ({copies})"),
        [],
    )?;
    tx.commit()?;
    Ok(())
}

/// What a pull saw go is kept only while an item is held back for it.
pub(super) fn forget_moves_seen(conn: &Connection) -> AppResult<()> {
    conn.execute("DELETE FROM moves_seen", [])?;
    Ok(())
}

/// A row belongs in the space its folder is in. Once every space has been
/// pulled, one that is not there was put into the folder on one device
/// while another moved or shared the folder without knowing: its own move
/// beat the folder's carry, or the other device never saw it in the folder
/// at all. It goes where its folder is, as a carry by that folder.
///
/// Not the top of a share, whose space is its own. Not a row that waits,
/// nor into a folder this account can only read. Not a row in the trash:
/// being trashed beats the carry. It goes to the top of its own space
/// instead.
pub(super) fn follow_parent_space(conn: &mut Connection) -> AppResult<()> {
    let elsewhere = |t: &str| {
        format!(
            "SELECT {t}.id, p.share_scope_id FROM {t}
               JOIN collections p ON p.id = {t}.parent_collection_id
              WHERE {t}.claim = 'home' AND p.claim = 'home' AND {t}.trashed_at IS NULL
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
        mindstream_storage_core::moves::carried(&tx, &id, true)?;
        mindstream_storage_core::moves::carried_row(&tx, "collections", &id, 1)?;
        mindstream_storage_core::sharing::carry_folder_subtree(&tx, &id, scope.as_deref(), true)?;
        log::info!("[sync] folder {id} follows the folder it is in to its space");
    }
    let notes: Vec<(String, Option<String>)> = {
        let mut stmt = tx.prepare(&elsewhere("notes"))?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (id, scope) in notes {
        mindstream_storage_core::moves::carried_row(&tx, "notes", &id, 1)?;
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
        mindstream_storage_core::sharing::take_back_left_items(&tx, "notes", "note")?;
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
                  WHERE trashed_at IS NOT NULL AND claim = 'home' {anchor}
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
        let mut stmt = conn.prepare(&format!(
            "SELECT DISTINCT n.id, n.share_scope_id FROM notes n
               JOIN assets a ON a.owning_note_id = n.id
                             OR a.id IN (SELECT asset_id FROM asset_refs WHERE note_id = n.id)
              WHERE n.claim = 'home' AND a.claim = 'home'
                AND a.share_scope_id IS NOT n.share_scope_id
                AND NOT {}",
            read_only_scope("n")
        ))?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (id, scope) in notes {
        mindstream_storage_core::sharing::rehome_assets_for_notes(conn, &[id], scope.as_deref())?;
    }
    Ok(())
}

/// Give the note `id` a new id, and its attachments with it, so that what
/// this device holds of a note somebody else took where this device cannot
/// follow survives as a note of its own in the shared folder. Under its old
/// id it would go up as an item that the devices of whoever moved it
/// refuse, visible to some members and not to others. An attachment keeps
/// its id for the other notes that show it, and goes otherwise: under the
/// old id it would stand in the way of the one the note has wherever it was
/// moved to.
///
/// FIXME: an editor open on the note closes when its id changes. The sync
/// should report old and new id so the tab can carry on, see
/// docs/internal/limitations.md.
pub(super) fn recover_as_new_note(tx: &Connection, id: &str) -> AppResult<()> {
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
    log::info!("[sync] kept the unsent changes of note {id} as a new note {new}");
    Ok(())
}

/// Forget what sync keeps about the pulls of a shared folder this account
/// no longer has. A hold left behind would keep the account's cursor from
/// ever moving on: nothing visits the folder again to clear it.
pub(crate) fn forget_pull_markers(
    conn: &Connection,
    live_scopes: &dyn Fn(&str) -> bool,
) -> AppResult<()> {
    let markers: Vec<String> = {
        let mut stmt =
            conn.prepare("SELECT kind FROM sync_state WHERE kind LIKE 'held:scope:%'")?;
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
