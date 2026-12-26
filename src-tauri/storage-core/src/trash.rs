//! Trash queries and deletion shared by native and browser storage.
//!
//! A note or folder is in the trash when it or a folder above it has
//! `trashed_at`. Only the vault and shared folders this account owns are
//! purged: a member's trashed rows in someone else's folder stay flagged
//! for the owner to purge.
use crate::error::AppResult;
use rusqlite::{params, Connection};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct TrashCounts {
    pub notes: u32,
    pub folders: u32,
}

/// Whether the folder `id` is in the trash, itself or through a folder above.
pub fn collection_is_trashed(conn: &Connection, id: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        "WITH RECURSIVE up(id, trashed_at) AS (
             SELECT id, trashed_at FROM collections WHERE id = ?1
             UNION
             SELECT c.id, c.trashed_at FROM collections c
               JOIN collections child ON child.parent_collection_id = c.id
               JOIN up ON up.id = child.id
         )
         SELECT EXISTS(SELECT 1 FROM up WHERE trashed_at IS NOT NULL)",
        params![id],
        |r| r.get(0),
    )?)
}

/// The rows a purge takes: trashed folders and notes in the vault or in a
/// shared folder this account owns, trashed before `?1`. A folder holding a
/// row of someone else's share stays, or deleting it would take that row
/// along. `gone` is those folders with every folder under them.
const PURGED: &str = "WITH RECURSIVE purgeable(scope) AS (
         SELECT id FROM spaces WHERE kind = 'vault' OR shared_by_me = 1
     ), holds_foreign(id) AS (
         SELECT parent_collection_id FROM notes
          WHERE NOT EXISTS(SELECT 1 FROM purgeable p WHERE p.scope = notes.space_id)
         UNION
         SELECT id FROM collections
          WHERE NOT EXISTS(SELECT 1 FROM purgeable p WHERE p.scope = collections.space_id)
         UNION
         SELECT c.parent_collection_id FROM collections c JOIN holds_foreign h ON c.id = h.id
     ), folder_roots(id) AS (
         SELECT id FROM collections
          WHERE trashed_at < ?1
            AND EXISTS(SELECT 1 FROM purgeable p WHERE p.scope = collections.space_id)
            AND id NOT IN (SELECT id FROM holds_foreign WHERE id IS NOT NULL)
     ), note_roots(id) AS (
         SELECT id FROM notes
          WHERE trashed_at < ?1
            AND EXISTS(SELECT 1 FROM purgeable p WHERE p.scope = notes.space_id)
     ), gone(id) AS (
         SELECT id FROM folder_roots
         UNION
         SELECT c.id FROM collections c JOIN gone g ON c.parent_collection_id = g.id
     )";

fn ids(conn: &Connection, sql: &str, before: i64) -> AppResult<Vec<String>> {
    let mut stmt = conn.prepare(&format!("{PURGED} {sql}"))?;
    let rows = stmt.query_map(params![before], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn counts_before(conn: &Connection, before: i64) -> AppResult<TrashCounts> {
    Ok(conn.query_row(
        &format!(
            "{PURGED} SELECT
                 (SELECT COUNT(*) FROM gone),
                 (SELECT COUNT(*) FROM notes
                   WHERE id IN (SELECT id FROM note_roots)
                      OR parent_collection_id IN (SELECT id FROM gone))"
        ),
        params![before],
        |r| {
            Ok(TrashCounts {
                folders: r.get(0)?,
                notes: r.get(1)?,
            })
        },
    )?)
}

/// What emptying the trash would delete.
pub fn counts(conn: &Connection) -> AppResult<TrashCounts> {
    counts_before(conn, i64::MAX)
}

/// Delete for good what this account may purge from the trash, see
/// [`counts`].
pub fn empty(conn: &mut Connection) -> AppResult<TrashCounts> {
    let totals = counts(conn)?;
    purge_before(conn, i64::MAX)?;
    Ok(totals)
}

/// Purge what has been in the trash too long, see
/// [`crate::trash_retention::in_force`]. Returns how many went, as
/// [`purge_before`] does, and `None` when nothing says that trash may go.
pub fn sweep(conn: &mut Connection, own_days: u32, signed_in: bool) -> AppResult<Option<u32>> {
    crate::trash_retention::in_force(conn, own_days, signed_in)?
        .map(|days| purge_before(conn, cutoff(days)))
        .transpose()
}

/// What went to the trash more than `days` ago.
pub fn expired_counts(conn: &Connection, days: u32) -> AppResult<TrashCounts> {
    counts_before(conn, cutoff(days))
}

fn cutoff(days: u32) -> i64 {
    crate::time::now_ms() - i64::from(days) * 86_400_000
}

/// Purge what went to the trash before `before`. Returns how many trashed
/// notes and folders went, not counting what was only in those folders.
fn purge_before(conn: &mut Connection, before: i64) -> AppResult<u32> {
    let tx = conn.transaction()?;
    let folders = ids(&tx, "SELECT id FROM folder_roots", before)?;
    let notes = ids(&tx, "SELECT id FROM note_roots", before)?;
    let mut purged = 0;
    for id in &folders {
        if exists(&tx, "collections", id)? {
            crate::collections::delete(&tx, id)?;
            purged += 1;
        }
    }
    let mut purge = crate::notes::Purge::of(&tx, &notes)?;
    for id in &notes {
        if exists(&tx, "notes", id)? {
            purge.note(&tx, id)?;
            purged += 1;
        }
    }
    tx.commit()?;
    Ok(purged)
}

fn exists(conn: &Connection, table: &str, id: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id = ?1)"),
        params![id],
        |r| r.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{open_memory_for_tests, statements_of};

    /// How often FTS5 writes to its index while the trash with `notes` notes
    /// is emptied.
    fn index_writes(notes: usize) -> usize {
        let db = open_memory_for_tests();
        let mut conn = db.lock();
        for n in 0..notes {
            let id = format!("n{n}");
            conn.execute(
                "INSERT INTO notes (id, title, body, created, modified, trashed_at)
                 VALUES (?1, 'Binned', 'text to find', 1, 1, 1)",
                [&id],
            )
            .unwrap();
            conn.execute("INSERT INTO note_tags VALUES (?1, 'tag')", [&id])
                .unwrap();
        }
        crate::search::settle(&conn).unwrap();
        let ran = statements_of(&mut conn, |conn| empty(conn).unwrap());
        let left: i64 = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM notes) + (SELECT COUNT(*) FROM note_search)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
        conn.execute(
            "INSERT INTO note_search(note_search) VALUES ('integrity-check')",
            [],
        )
        .unwrap();
        ran.iter()
            .filter(|sql| sql.starts_with("REPLACE INTO 'main'.'note_search_data'"))
            .count()
    }

    #[test]
    fn emptying_the_trash_writes_the_search_index_once_for_all_notes() {
        let one = index_writes(1);
        assert!(one > 0);
        assert_eq!(index_writes(20), one);
    }
}
