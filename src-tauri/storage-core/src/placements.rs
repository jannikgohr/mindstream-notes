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
//! rows gets a record too. So one rule covers a note that one device moved
//! on its own while another moved the folder it was in: the later of the
//! two moves of that note wins, like any other.

use crate::error::AppResult;
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};

/// One row's record. Two for the same row are ordered by `moves`, then
/// `moved_at`, then `nonce`: a move made knowing of another counts one
/// higher and so wins whatever the clocks say, and device time only
/// decides between moves made while apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub id: String,
    /// `None` is the vault.
    pub scope: Option<String>,
    pub moves: i64,
    /// Device time of the move, in milliseconds.
    pub moved_at: i64,
    pub nonce: String,
    /// The spaces an item of `scope` may take the row from on this device.
    /// Not part of the record that syncs.
    pub taken_from: Vec<Option<String>>,
}

impl Placement {
    pub fn is_later_than(&self, other: &Placement) -> bool {
        self.order() > other.order()
    }

    fn order(&self) -> (i64, i64, &str) {
        (self.moves, self.moved_at, &self.nonce)
    }
}

/// `taken_from` as its column holds it.
pub fn taken_from_column(taken_from: &[Option<String>]) -> String {
    serde_json::to_string(taken_from).unwrap_or_else(|_| "[]".into())
}

/// The row `id` may be taken from `home` by an item of the space its record
/// names.
pub fn take_from(conn: &Connection, id: &str, home: Option<&str>) -> AppResult<()> {
    let Some(mut record) = of(conn, id)? else {
        return Ok(());
    };
    let home = home.map(str::to_string);
    if record.scope != home && !record.taken_from.contains(&home) {
        record.taken_from.push(home);
        conn.execute(
            "UPDATE placements SET taken_from = ?2 WHERE id = ?1",
            params![id, taken_from_column(&record.taken_from)],
        )?;
    }
    Ok(())
}

/// The row `id` is in the space its record names, so there is nowhere left
/// to take it from.
pub fn arrived(conn: &Connection, id: &str, scope: Option<&str>) -> AppResult<()> {
    conn.execute(
        "UPDATE placements SET taken_from = '[]'
          WHERE id = ?1 AND share_scope_id IS ?2 AND taken_from != '[]'",
        params![id, scope],
    )?;
    Ok(())
}

/// Write down that this device moved the row `id` into `scope`.
pub fn moved(conn: &Connection, id: &str, scope: Option<&str>) -> AppResult<()> {
    conn.execute(
        "INSERT INTO placements (id, share_scope_id, moves, moved_at, nonce, dirty)
         VALUES (?1, ?2, 1, ?3, ?4, 1)
         ON CONFLICT(id) DO UPDATE SET
            share_scope_id = excluded.share_scope_id,
            moves = moves + 1,
            moved_at = excluded.moved_at,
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

/// The rows under the folder `root` went into `scope` with it, and that
/// is written down for each.
pub fn moved_along(conn: &Connection, root: &str, scope: Option<&str>) -> AppResult<()> {
    conn.execute(
        "WITH RECURSIVE subtree(id) AS (
            SELECT ?1
            UNION ALL
            SELECT c.id FROM collections c JOIN subtree s ON c.parent_collection_id = s.id
        )
        INSERT INTO placements (id, share_scope_id, moves, moved_at, nonce, dirty)
        SELECT id, ?2, 1, ?3, ?4, 1 FROM (
            SELECT id FROM subtree WHERE id != ?1
            UNION ALL
            SELECT id FROM notes WHERE parent_collection_id IN (SELECT id FROM subtree)
        ) WHERE true
        ON CONFLICT(id) DO UPDATE SET
            share_scope_id = excluded.share_scope_id,
            moves = moves + 1,
            moved_at = excluded.moved_at,
            nonce = excluded.nonce,
            taken_from = '[]',
            dirty = 1",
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
            "SELECT id, share_scope_id, moves, moved_at, nonce, taken_from
               FROM placements WHERE id = ?1",
            params![id],
            read,
        )
        .optional()?)
}

/// A record from a row of `id, share_scope_id, moves, moved_at, nonce,
/// taken_from`.
pub fn read(r: &rusqlite::Row<'_>) -> rusqlite::Result<Placement> {
    let taken_from: String = r.get(5)?;
    Ok(Placement {
        id: r.get(0)?,
        scope: r.get(1)?,
        moves: r.get(2)?,
        moved_at: r.get(3)?,
        nonce: r.get(4)?,
        taken_from: serde_json::from_str(&taken_from).unwrap_or_default(),
    })
}
