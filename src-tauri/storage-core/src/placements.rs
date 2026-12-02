//! Where this account last put a row that it moved between spaces.
//!
//! A note or folder that goes from the vault into a shared folder, out of
//! one, or from one to another is deleted in the space it leaves and made
//! again in the space it enters. Two devices that move the same row to
//! different spaces while apart leave an item for it in each, and nothing
//! in those items says which move was the later one, or that either was
//! this account's doing: whoever can write to a shared folder can put an
//! item there under any id.
//!
//! So every such move is also written down here, and the records sync
//! through the vault, which only this account can write. The latest record
//! for a row is where the account wants it. Sync lets an item of that
//! space take the row over, and an item of no other.
//!
//! A record does not say where the row is now. Others can move it too: the
//! owner of a folder it was put in, say. So an item of the recorded space
//! takes the row only from where a move of this account that lost had it
//! on this device when the later record came, which the device keeps with
//! the record (`taken_from`) until the row has arrived. Anywhere else the
//! row is, the account did not put it, and the usual rule holds: the space
//! it is in has to let it go.
//!
//! A folder that moves takes everything in it along, and each of those
//! rows gets a record too, of having been carried. A move of the row
//! itself wins over being carried, whichever came later: someone put that
//! note somewhere on purpose. Only a folder moved by a device that knew of
//! that move takes the note along again.
//!
//! Deleting a row for good is written down the same way, as a move that
//! ends nowhere (`deleted`). It wins over a folder that carries the row off
//! without knowing, as a move of the row does, and the copy that folder
//! made is deleted too, see `sync::claim::drop_rows_deleted_elsewhere`.

use crate::error::AppResult;
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};

/// One row's record. Two for the same row are ordered by `moved_at`, then
/// `gen`, then by the smaller `depth`, then `carried_at`, then `nonce`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub id: String,
    /// `None` is the vault.
    pub scope: Option<String>,
    /// When the row itself was last moved, as far as the device that wrote
    /// this knew: its own time in milliseconds for a move it made, and
    /// never less than a millisecond after the record it had. So a move
    /// made knowing of another is the later one whatever its clock says,
    /// and clocks only decide between moves made while apart. Zero when the
    /// row was only ever carried.
    pub moved_at: i64,
    /// When a folder last carried the row along since then, kept ahead of
    /// the record the device had in the same way. Zero for a move of the
    /// row itself, which is how that wins over a carry made without
    /// knowing of it.
    pub carried_at: i64,
    /// Zero for a move of the row itself. For a carry, one more than the
    /// highest the device had seen come from the server for this
    /// `moved_at`. So a carry made knowing of another is the later of the
    /// two, and carries a device makes in a row before it syncs count as
    /// one.
    pub gen: i64,
    /// For a carry, how many folders up the folder that was moved is: one
    /// for the folder the row is in. Of two carries made without knowing
    /// of each other the one by the nearer folder wins, whichever was
    /// later. That folder was moved on purpose, which wins over a folder
    /// further up taking it along, and what is in it has to end up where
    /// it does.
    pub depth: i64,
    pub nonce: String,
    /// The row was deleted for good in `scope`.
    pub deleted: bool,
    /// The spaces an item of `scope` may take the row from on this device.
    /// Not part of the record that syncs.
    pub taken_from: Vec<Option<String>>,
    /// The spaces records that lost to this one named. Their items do not
    /// get the row when it is let go. Not part of the record that syncs.
    pub lost: Vec<Option<String>>,
}

impl Placement {
    pub fn is_later_than(&self, other: &Placement) -> bool {
        self.order() > other.order()
    }

    fn order(&self) -> (i64, i64, i64, i64, &str) {
        (
            self.moved_at,
            self.gen,
            -self.depth,
            self.carried_at,
            &self.nonce,
        )
    }
}

/// `taken_from` as its column holds it.
pub fn taken_from_column(taken_from: &[Option<String>]) -> String {
    serde_json::to_string(taken_from).unwrap_or_else(|_| "[]".into())
}

/// The row `id` is in the space its record names, so there is nowhere left
/// to take it from.
pub fn arrived(conn: &Connection, id: &str, scope: Option<&str>) -> AppResult<()> {
    conn.execute(
        "UPDATE placements SET taken_from = '[]', lost = '[]'
          WHERE id = ?1 AND share_scope_id IS ?2 AND (taken_from != '[]' OR lost != '[]')",
        params![id, scope],
    )?;
    Ok(())
}

/// Write down that this device moved the row `id` into `scope`.
pub fn moved(conn: &Connection, id: &str, scope: Option<&str>) -> AppResult<()> {
    conn.execute(
        "INSERT INTO placements (id, share_scope_id, moved_at, nonce, dirty)
         VALUES (?1, ?2, ?3, ?4, 1)
         ON CONFLICT(id) DO UPDATE SET
            share_scope_id = excluded.share_scope_id,
            moved_at = MAX(excluded.moved_at, moved_at + 1),
            carried_at = 0,
            depth = 0,
            gen = 0,
            seen_gen = 0,
            lost = '[]',
            deleted = 0,
            strays = '[]',
            nonce = excluded.nonce,
            taken_from = '[]',
            dirty = 1",
        params![
            id,
            scope,
            Utc::now().timestamp_millis(),
            uuid::Uuid::new_v4().to_string()
        ],
    )?;
    Ok(())
}

/// Write down that this device moved the row `id` of `table` from the
/// folder `from` to the folder it is in now, inside one space. Such a move
/// changes no space, but it is the user putting the row somewhere on
/// purpose, and has to win over a folder that carries the row off without
/// knowing.
///
/// `table` is a crate-internal literal.
pub fn moved_within(conn: &Connection, table: &str, id: &str, from: Option<&str>) -> AppResult<()> {
    if folder_of(conn, table, id)?.as_deref() != from {
        put(conn, table, id)?;
    }
    Ok(())
}

/// Write down that the user put the row `id` of `table` where it is, in
/// its own space, as [`moved_within`] does. Trashing and restoring a row
/// count as that too.
pub fn put(conn: &Connection, table: &str, id: &str) -> AppResult<()> {
    let scope: Option<Option<String>> = conn
        .query_row(
            &format!("SELECT share_scope_id FROM {table} WHERE id = ?1"),
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(scope) = scope else {
        return Ok(());
    };
    // Filed on purpose while it waited for an item of another space: it
    // stays here, and goes up from here.
    conn.execute(
        &format!("UPDATE {table} SET released = 0 WHERE id = ?1 AND released >= 3"),
        params![id],
    )?;
    moved(conn, id, scope.as_deref())
}

/// Write down that this device is about to delete the row `id` of `table`
/// for good. Not for a row no other device can have: one that never had an
/// item and was never moved.
pub fn deleted(conn: &Connection, table: &str, id: &str) -> AppResult<()> {
    let known: Option<Option<String>> = conn
        .query_row(
            &format!(
                "SELECT share_scope_id FROM {table}
                  WHERE id = ?1 AND (etebase_uid IS NOT NULL
                        OR EXISTS(SELECT 1 FROM placements p WHERE p.id = {table}.id))"
            ),
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(scope) = known else {
        return Ok(());
    };
    // Where moves that lost to the record so far left the row, as far as
    // this device knows. A copy still there is one this delete is to drop.
    let mut strays = of(conn, id)?.map(|record| record.lost).unwrap_or_default();
    strays.retain(|stray| *stray != scope);
    moved(conn, id, scope.as_deref())?;
    conn.execute(
        "UPDATE placements SET deleted = 1, strays = ?2 WHERE id = ?1",
        params![id, taken_from_column(&strays)],
    )?;
    Ok(())
}

/// The folder the row `id` of `table` is in.
pub fn folder_of(conn: &Connection, table: &str, id: &str) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            &format!("SELECT parent_collection_id FROM {table} WHERE id = ?1"),
            params![id],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
}

/// The rows under the folder `root` went into `scope` with it, and that
/// is written down for each, as a carry. `leave_trashed` as for
/// `sharing::carry_folder_subtree`.
pub fn moved_along(
    conn: &Connection,
    root: &str,
    scope: Option<&str>,
    leave_trashed: bool,
) -> AppResult<()> {
    let kept = |t: &str| {
        if leave_trashed {
            format!("AND {t}.trashed_at IS NULL")
        } else {
            String::new()
        }
    };
    conn.execute(
        &format!(
            "WITH RECURSIVE subtree(id, depth) AS (
            SELECT ?1, 0
            UNION ALL
            SELECT c.id, s.depth + 1
              FROM collections c JOIN subtree s ON c.parent_collection_id = s.id
             WHERE c.share_id IS NULL {}
        )
        INSERT INTO placements
            (id, share_scope_id, moved_at, carried_at, depth, gen, nonce, dirty)
        SELECT id, ?2, 0, ?3, depth, 1, ?4, 1 FROM (
            SELECT id, depth FROM subtree WHERE id != ?1
            UNION ALL
            SELECT n.id, s.depth + 1 FROM notes n JOIN subtree s ON s.id = n.parent_collection_id
             WHERE true {}
        ) WHERE true
        ON CONFLICT(id) DO UPDATE SET
            share_scope_id = excluded.share_scope_id,
            carried_at = MAX(excluded.carried_at, carried_at + 1),
            depth = excluded.depth,
            gen = seen_gen + 1,
            deleted = 0,
            strays = '[]',
            nonce = excluded.nonce,
            taken_from = '[]',
            dirty = 1",
            kept("c"),
            kept("n")
        ),
        params![
            root,
            scope,
            Utc::now().timestamp_millis(),
            uuid::Uuid::new_v4().to_string()
        ],
    )?;
    Ok(())
}

/// The record for the row `id`, if the account ever moved it.
pub fn of(conn: &Connection, id: &str) -> AppResult<Option<Placement>> {
    Ok(conn
        .query_row(
            "SELECT id, share_scope_id, moved_at, carried_at, nonce, taken_from, depth, gen,
                    lost, deleted
               FROM placements WHERE id = ?1",
            params![id],
            read,
        )
        .optional()?)
}

/// A record from a row of `id, share_scope_id, moved_at, carried_at, nonce,
/// taken_from, depth, gen, lost, deleted`.
pub fn read(r: &rusqlite::Row<'_>) -> rusqlite::Result<Placement> {
    let taken_from: String = r.get(5)?;
    let lost: String = r.get(8)?;
    Ok(Placement {
        id: r.get(0)?,
        scope: r.get(1)?,
        moved_at: r.get(2)?,
        carried_at: r.get(3)?,
        depth: r.get(6)?,
        gen: r.get(7)?,
        nonce: r.get(4)?,
        deleted: r.get(9)?,
        taken_from: serde_json::from_str(&taken_from).unwrap_or_default(),
        lost: serde_json::from_str(&lost).unwrap_or_default(),
    })
}
