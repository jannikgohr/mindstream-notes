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
//! A move of a folder puts everything in it somewhere too. So a row is
//! also taken from the space it is in when it is there inside a folder that
//! this device itself moved there (`own`): the row's own record, of a move
//! made elsewhere at the same time, then wins over the ride.
//!
//! A row that moves along with its folder gets no record of its own. One
//! it already has is brought up to date, so that no record ever names a
//! space the account has since taken the row out of.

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
        "INSERT INTO placements (id, share_scope_id, moves, moved_at, nonce, dirty, own)
         VALUES (?1, ?2, 1, ?3, ?4, 1, 1)
         ON CONFLICT(id) DO UPDATE SET
            own = 1,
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

/// The rows under the folder `root` went into `scope` with it. Those that
/// have a record of their own get it brought up to date.
pub fn moved_along(conn: &Connection, root: &str, scope: Option<&str>) -> AppResult<()> {
    conn.execute(
        "WITH RECURSIVE subtree(id) AS (
            SELECT ?1
            UNION ALL
            SELECT c.id FROM collections c JOIN subtree s ON c.parent_collection_id = s.id
        )
        UPDATE placements SET
            share_scope_id = ?2, moves = moves + 1, moved_at = ?3, nonce = ?4,
            taken_from = '[]', dirty = 1, own = 1
         WHERE id != ?1
           AND (id IN (SELECT id FROM subtree)
                OR id IN (SELECT id FROM notes
                           WHERE parent_collection_id IN (SELECT id FROM subtree)))",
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

/// Whether the row `id` of `table` is in the space `home` inside a folder
/// that this device itself moved there: the nearest folder above it that
/// has a record has one of a move made here, into `home`.
pub fn rides_own_move(
    conn: &Connection,
    table: &str,
    id: &str,
    home: Option<&str>,
) -> AppResult<bool> {
    let nearest: Option<(Option<String>, bool)> = conn
        .query_row(
            &format!(
                "WITH RECURSIVE above(id, depth) AS (
                    SELECT parent_collection_id, 0 FROM {table} WHERE id = ?1
                    UNION ALL
                    SELECT c.parent_collection_id, a.depth + 1
                      FROM collections c JOIN above a ON c.id = a.id
                     WHERE a.depth < 64
                )
                SELECT p.share_scope_id, p.own FROM above a JOIN placements p ON p.id = a.id
                 ORDER BY a.depth LIMIT 1"
            ),
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(matches!(nearest, Some((scope, true)) if scope.as_deref() == home))
}
