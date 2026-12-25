//! The order of a note's or folder's moves, which decides between two
//! moves of one row made while apart.
//!
//! A row that goes from one space to another (the vault, each shared
//! folder) is deleted where it was and made again where it goes, in one
//! request (`sync::push`). Both halves name each other end to end: the
//! deleted revision says where the row went, the new item where it came
//! from. Neither the server nor anyone who can only write to one of the two
//! spaces can forge that pairing.
//!
//! Two devices that move one row while apart both start from the same item.
//! The second to sync finds it gone and has to decide which move stands.
//! Every item carries the order of the row's moves for that, and so does
//! every row here:
//!
//! - `moved_at`: when the row itself was last moved, on the clock of the
//!   device that did it, and never less than a millisecond after the move
//!   that device knew of. So a move made knowing of another is the later
//!   one whatever the clocks say, and clocks only decide between moves made
//!   while apart. Moving inside one space, trashing and restoring count as
//!   a move of the row too: they are the user putting it somewhere on
//!   purpose.
//! - A folder's move carries what is in it along. A carry keeps `moved_at`,
//!   so a move of the row itself wins over a folder carrying it without
//!   knowing, whichever came later. `carry_gen` counts the carries since:
//!   one made knowing of another is later. Of two made without knowing of
//!   each other the one by the nearer folder (`carry_depth`, one for the
//!   folder the row is in) wins, then the later (`carried_at`). What is in
//!   a folder moved on purpose ends up where that folder went.
//! - Deleting a row for good is a move of the row that ends nowhere. It
//!   wins over a carry that did not know of it, and the copy that carry
//!   made is deleted too. A note edited after the delete, by its own date,
//!   stays: an edit wins over a delete.

use crate::error::AppResult;
use rusqlite::{params, Connection, OptionalExtension};

const AHEAD_MS: i64 = 24 * 60 * 60 * 1000;
const MOST_COUNTED: i64 = 1 << 32;

/// Where a row is in the order of its moves. The later of two wins.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MoveKey {
    pub moved_at: i64,
    pub carry_gen: i64,
    pub carry_depth: i64,
    pub carried_at: i64,
}

impl MoveKey {
    fn order(&self) -> (i64, i64, i64, i64) {
        (
            self.moved_at,
            self.carry_gen,
            -self.carry_depth,
            self.carried_at,
        )
    }

    pub fn is_later_than(&self, other: &MoveKey) -> bool {
        self.order() > other.order()
    }

    /// The later of the two.
    pub fn max(self, other: MoveKey) -> MoveKey {
        if other.is_later_than(&self) {
            other
        } else {
            self
        }
    }

    /// A key another device sent, as this device keeps it: nothing below
    /// zero, no time more than a day past this device's clock, and counts
    /// that later moves can still add to. A move dated further ahead counts
    /// as one a day ahead, so a move made here after that wins over it.
    pub fn pulled(self) -> MoveKey {
        self.bounded(crate::time::now_ms())
    }

    fn bounded(self, now: i64) -> MoveKey {
        let latest = now.saturating_add(AHEAD_MS);
        MoveKey {
            moved_at: self.moved_at.clamp(0, latest),
            carry_gen: self.carry_gen.clamp(0, MOST_COUNTED),
            carry_depth: self.carry_depth.clamp(0, MOST_COUNTED),
            carried_at: self.carried_at.clamp(0, latest),
        }
    }

    /// The key of a delete for good of a row at `self`: a move of the row.
    pub fn deleted(&self) -> MoveKey {
        MoveKey {
            moved_at: (self.moved_at + 1).max(crate::time::now_ms()),
            ..MoveKey::default()
        }
    }
}

/// The columns a [`MoveKey`] is kept in, in its field order.
pub const KEY_COLUMNS: &str = "moved_at, carry_gen, carry_depth, carried_at";

/// A [`MoveKey`] from four columns starting at `first`.
pub fn read_key(r: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<MoveKey> {
    Ok(MoveKey {
        moved_at: r.get(first)?,
        carry_gen: r.get(first + 1)?,
        carry_depth: r.get(first + 2)?,
        carried_at: r.get(first + 3)?,
    })
}

/// The key of the row `id` of `table`. `table` is a crate-internal literal.
pub fn key_of(conn: &Connection, table: &str, id: &str) -> AppResult<Option<MoveKey>> {
    Ok(conn
        .query_row(
            &format!("SELECT {KEY_COLUMNS} FROM {table} WHERE id = ?1"),
            params![id],
            |r| read_key(r, 0),
        )
        .optional()?)
}

/// Write down that the user moved the row `id` of `table`, or trashed or
/// restored it. A row that waited for another space's item stays where it
/// was put and goes up from here.
pub fn moved(conn: &Connection, table: &str, id: &str) -> AppResult<()> {
    conn.execute(
        &format!(
            "UPDATE {table}
                SET moved_at = MAX(?2, moved_at + 1), carry_gen = 0, carry_depth = 0,
                    carried_at = 0, waited = 0, awaits_space = NULL, awaits_uid = NULL,
                    from_space = CASE WHEN claim = 'home' THEN from_space END,
                    from_uid = CASE WHEN claim = 'home' THEN from_uid END,
                    claim = 'home'
              WHERE id = ?1"
        ),
        params![id, crate::time::now_ms()],
    )?;
    Ok(())
}

/// [`moved`] for a move from the folder `from` inside one space, which
/// changes no space but is the user putting the row somewhere on purpose.
pub fn moved_within(conn: &Connection, table: &str, id: &str, from: Option<&str>) -> AppResult<()> {
    if folder_of(conn, table, id)?.as_deref() != from {
        moved(conn, table, id)?;
    }
    Ok(())
}

/// The rows under the folder `root` went to another space with it: a carry
/// for each, by the folder as many levels up as they are deep.
/// `leave_trashed` as for `sharing::carry_folder_subtree`. Call before the
/// rows' deletes are queued: carries made in a row before a sync count as
/// one.
pub fn carried(conn: &Connection, root: &str, leave_trashed: bool) -> AppResult<()> {
    let kept = |t: &str| {
        if leave_trashed {
            format!("AND {t}.trashed_at IS NULL")
        } else {
            String::new()
        }
    };
    let subtree = format!(
        "WITH RECURSIVE subtree(id, depth) AS (
            SELECT ?1, 0
            UNION ALL
            SELECT c.id, s.depth + 1
              FROM collections c JOIN subtree s ON c.parent_collection_id = s.id
             WHERE c.anchor = 0 {}
        )",
        kept("c")
    );
    for (table, rows) in [
        (
            "collections",
            "SELECT id, depth FROM subtree WHERE id != ?1".to_string(),
        ),
        (
            "notes",
            format!(
                "SELECT n.id, s.depth + 1 FROM notes n JOIN subtree s ON s.id = n.parent_collection_id
                  WHERE true {}",
                kept("n")
            ),
        ),
    ] {
        conn.execute(
            &format!(
                "{subtree}, carried(id, depth) AS ({rows})
                 UPDATE {table}
                    SET carry_gen = CASE
                            WHEN carry_gen > 0 AND EXISTS(
                                SELECT 1 FROM sync_items t WHERE t.row_id = {table}.id
                                   AND t.kind IN ('note', 'folder') AND t.state = 'retiring')
                            THEN carry_gen ELSE carry_gen + 1 END,
                        carry_depth = (SELECT depth FROM carried WHERE carried.id = {table}.id),
                        carried_at = MAX(?2, carried_at + 1)
                  WHERE id IN (SELECT id FROM carried)"
            ),
            params![root, crate::time::now_ms()],
        )?;
    }
    Ok(())
}

/// [`carried`] for one row, by the folder `depth` levels up.
pub fn carried_row(conn: &Connection, table: &str, id: &str, depth: i64) -> AppResult<()> {
    conn.execute(
        &format!(
            "UPDATE {table}
                SET carry_gen = CASE
                        WHEN carry_gen > 0 AND EXISTS(
                            SELECT 1 FROM sync_items t WHERE t.row_id = {table}.id
                               AND t.kind IN ('note', 'folder') AND t.state = 'retiring')
                        THEN carry_gen ELSE carry_gen + 1 END,
                    carry_depth = ?2, carried_at = MAX(?3, carried_at + 1)
              WHERE id = ?1"
        ),
        params![id, depth, crate::time::now_ms()],
    )?;
    Ok(())
}

/// The row `id` of `table` is about to be deleted for good. Its item is
/// queued for deletion, and so is any item a move of it left behind and
/// not yet deleted, each as a delete for good with the time of this one.
/// A row that never had an item has nothing to queue: no other device has
/// it. A note is recorded as deleted either way (`deleted_notes`), and
/// stops being a favourite.
pub fn deleted(conn: &Connection, table: &str, id: &str) -> AppResult<()> {
    let Some(key) = key_of(conn, table, id)? else {
        return Ok(());
    };
    let deleted_at = key.deleted().moved_at;
    crate::sync_items::retire(conn, crate::sync_items::kind_of(table), id)?;
    conn.execute(
        "UPDATE sync_items SET deleted_at = ?2
          WHERE row_id = ?1 AND kind IN ('note', 'folder') AND state = 'retiring'",
        params![id, deleted_at],
    )?;
    crate::restored::deleting(conn, table, id)?;
    if table == "notes" {
        let space: String = conn.query_row(
            "SELECT space_id FROM notes WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?;
        crate::deleted_notes::record(conn, id, &space, deleted_at)?;
        crate::favourites::set(conn, id, false)?;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn at(moved_at: i64) -> MoveKey {
        MoveKey {
            moved_at,
            ..MoveKey::default()
        }
    }

    #[test]
    fn a_pulled_key_from_far_ahead_wins_for_a_day_at_most() {
        assert!(at(NOW)
            .bounded(NOW)
            .is_later_than(&at(NOW - 10).bounded(NOW)));

        let ahead = MoveKey {
            moved_at: i64::MAX,
            carry_gen: i64::MAX,
            carry_depth: i64::MAX,
            carried_at: i64::MAX,
        }
        .bounded(NOW);
        assert!(ahead.is_later_than(&at(NOW)));
        assert!(at(NOW + AHEAD_MS + 1).is_later_than(&ahead));
        assert_eq!(ahead.bounded(NOW + 5 * AHEAD_MS), ahead, "kept, it stays");
    }
}
