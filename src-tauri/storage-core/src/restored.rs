//! A folder taken out of the trash on one device while another deletes it
//! for good. The restore wins, and what is in the folder stays with it.
//!
//! A folder deleted for good otherwise stays deleted, so both sides have to
//! tell a restore from any other change. The device that restores remembers
//! it ([`keeps`]). The device that deletes remembers what it took from the
//! trash, and with which folder, and gives all of that up when it sees the
//! folder outside of the trash ([`let_go`]).
//!
//! The device that deletes only gives up what the server had in the trash.
//! What it trashed itself and never sent, others see outside of the trash
//! without having restored it. The one that restores can't tell: a sync that
//! was cut short may have sent the trashing.

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::AppResult;

/// Whether the server has the folder `id` in the trash, as it is here.
fn known_trashed(conn: &Connection, id: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM collections
          WHERE id = ?1 AND trashed_at IS NOT NULL
            AND pushed_rev > 0 AND trashed_rev <= pushed_rev)",
        params![id],
        |r| r.get(0),
    )?)
}

/// The folder `id` was just put in the trash. If it was in the one the server
/// has, and nothing was sent since, it never left that.
pub fn trashed(conn: &Connection, id: &str) -> AppResult<()> {
    conn.execute(
        "UPDATE collections SET trashed_rev = rev
          WHERE id = ?1 AND NOT (restored_rev > pushed_rev AND trashed_rev <= pushed_rev)",
        params![id],
    )?;
    Ok(())
}

/// The folder `id` was just taken out of the trash. `known` says whether the
/// server had it in there ([`in_known_trash`]). If not, going back to the
/// trash is a trashing the server doesn't have either.
pub fn mark(conn: &Connection, id: &str, known: bool) -> AppResult<()> {
    conn.execute(
        "UPDATE collections SET restored_rev = rev, trashed_rev = iif(?2, trashed_rev, rev)
          WHERE id = ?1",
        params![id, known],
    )?;
    Ok(())
}

/// A push of the folder `id` as it was at `rev` went through. Call it before
/// `pushed_rev` moves. Another device can have deleted the folder just before
/// that and tell of it later, so the time is kept.
pub fn sent(conn: &Connection, id: &str, rev: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE collections SET restored_at = ?3
          WHERE id = ?1 AND restored_rev > pushed_rev AND restored_rev <= ?2",
        params![id, rev, crate::time::now_ms()],
    )?;
    Ok(())
}

/// Every folder from the row `?1` of `table` up to the first that is in the
/// trash itself, starting with the row.
fn up(table: &str) -> String {
    let start = match table {
        "notes" => {
            "SELECT n.parent_collection_id, n.trashed_at, NULL, 0, 0
               FROM notes n WHERE n.id = ?1"
        }
        _ => {
            "SELECT c.parent_collection_id, c.trashed_at, c.id,
                    c.restored_rev > c.pushed_rev, c.restored_at
               FROM collections c WHERE c.id = ?1"
        }
    };
    format!(
        "WITH RECURSIVE up(parent, trashed_at, folder, unsent, restored_at) AS (
             {start}
             UNION
             SELECT c.parent_collection_id, c.trashed_at, c.id,
                    c.restored_rev > c.pushed_rev, c.restored_at
               FROM collections c JOIN up ON c.id = up.parent
              WHERE up.trashed_at IS NULL
         )"
    )
}

/// Whether the row `id` of `table` stays although another device deleted it
/// for good at `deleted_at`: it is in a folder restored here, or is one, and
/// that device cannot have known.
pub fn keeps(conn: &Connection, table: &str, id: &str, deleted_at: Option<i64>) -> AppResult<bool> {
    Ok(conn.query_row(
        &format!(
            "{} SELECT EXISTS(SELECT 1 FROM up WHERE unsent OR restored_at >= ?2)
                   AND NOT EXISTS(SELECT 1 FROM up WHERE trashed_at IS NOT NULL)",
            up(table)
        ),
        params![id, deleted_at.unwrap_or(i64::MAX)],
        |r| r.get(0),
    )?)
}

/// The folder `id` is about to be moved. If it came out of the trash with the
/// folders around it, it takes that along. Going back to the trash after that
/// is a trashing of its own, but not for a folder that was itself restored.
/// Call before the move, which raises `rev`.
pub fn moving(conn: &Connection, id: &str) -> AppResult<()> {
    conn.execute(
        &format!(
            "{} UPDATE collections
                SET restored_rev = CASE WHEN restored_rev <= pushed_rev AND (SELECT MAX(unsent) FROM up)
                                        THEN rev + 1 ELSE restored_rev END,
                    trashed_rev = CASE WHEN restored_rev <= pushed_rev AND (SELECT MAX(unsent) FROM up)
                                       THEN rev + 1 ELSE trashed_rev END,
                    restored_at = (SELECT MAX(restored_at) FROM up)
              WHERE id = ?1 AND NOT EXISTS(SELECT 1 FROM up WHERE trashed_at IS NOT NULL)
                AND EXISTS(SELECT 1 FROM up WHERE unsent OR restored_at > 0)",
            up("collections")
        ),
        params![id],
    )?;
    Ok(())
}

/// Whether the row `id` of `table` is in the trash, by itself or with a
/// folder.
pub fn in_trash(conn: &Connection, table: &str, id: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        &format!(
            "{} SELECT EXISTS(SELECT 1 FROM up WHERE trashed_at IS NOT NULL)",
            up(table)
        ),
        params![id],
        |r| r.get(0),
    )?)
}

/// Whether the row `id` of `table` is in the trash with a folder, or is that
/// folder, and the server knows. A note or folder trashed by itself is not
/// in there with the folder around it.
pub fn in_known_trash(conn: &Connection, table: &str, id: &str) -> AppResult<bool> {
    let folder: Option<String> = conn
        .query_row(
            &format!(
                "{} SELECT folder FROM up WHERE trashed_at IS NOT NULL",
                up(table)
            ),
            params![id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    match folder {
        Some(folder) => known_trashed(conn, &folder),
        None => Ok(false),
    }
}

/// The row `id` of `table` is about to be deleted for good, and its deletes
/// are queued. Note the folder it was in the trash with.
pub fn deleting(conn: &Connection, table: &str, id: &str) -> AppResult<()> {
    if !in_known_trash(conn, table, id)? {
        return Ok(());
    }
    conn.execute(
        &format!(
            "UPDATE sync_items SET from_trash = 1,
                    from_folder = (SELECT parent_collection_id FROM {table}
                                    WHERE id = ?1 AND trashed_at IS NULL)
              WHERE row_id = ?1 AND kind = ?2 AND state = 'retiring'"
        ),
        params![id, crate::sync_items::kind_of(table)],
    )?;
    Ok(())
}

/// The row `?1` and what is in the trash with it: rows deleted here, by the
/// folder they were in, and folders that are still here.
const BACK: &str = "WITH RECURSIVE back(id) AS (
         SELECT ?1
         UNION
         SELECT t.row_id FROM sync_items t JOIN back ON t.from_folder = back.id
          WHERE t.state = 'retiring' AND t.from_trash = 1
         UNION
         SELECT c.id FROM collections c JOIN back ON c.parent_collection_id = back.id
          WHERE c.trashed_at IS NULL
     )";

/// The row `id` is outside of the trash, on the word of its item. Drop the
/// deletes queued for it and for what was in the trash with it. A pull skips
/// items this device has a delete for, so their spaces are read again. So is
/// one with attachments to delete, which may be needed again.
pub fn let_go(conn: &Connection, id: &str) -> AppResult<()> {
    conn.execute(
        &format!(
            "{BACK} UPDATE spaces SET read_again = 1
              WHERE id IN (SELECT space_id FROM sync_items t
                            WHERE state = 'retiring' AND from_trash = 1
                              AND row_id IN (SELECT id FROM back)
                              AND (row_id != ?1
                                   OR EXISTS(SELECT 1 FROM sync_items a
                                              WHERE a.space_id = t.space_id
                                                AND a.kind = 'asset' AND a.state = 'retiring')))"
        ),
        params![id],
    )?;
    conn.execute(
        &format!(
            "{BACK} DELETE FROM sync_items
              WHERE state = 'retiring' AND from_trash = 1 AND row_id IN (SELECT id FROM back)"
        ),
        params![id],
    )?;
    Ok(())
}

/// The row `id`, whose deletes are queued here, is in the trash with the
/// folder `folder` now, or by itself if that is `None`.
pub fn in_trash_with(conn: &Connection, id: &str, folder: Option<&str>) -> AppResult<()> {
    conn.execute(
        "UPDATE sync_items SET from_folder = ?2
          WHERE row_id = ?1 AND state = 'retiring' AND from_trash = 1",
        params![id, folder],
    )?;
    Ok(())
}

/// Asked for every item of a pull, so it has to come from an index.
const ANY_DELETES: &str =
    "SELECT EXISTS(SELECT 1 FROM sync_items INDEXED BY idx_sync_items_from_trash
                                          WHERE state = 'retiring' AND from_trash = 1)";

/// Whether a delete queued here took the row `id` from the trash, or
/// something that was in there with it.
pub fn deletes(conn: &Connection, id: &str) -> AppResult<bool> {
    let any: bool = conn.query_row(ANY_DELETES, [], |r| r.get(0))?;
    Ok(any
        && conn.query_row(
            &format!(
                "{BACK} SELECT EXISTS(SELECT 1 FROM sync_items
                  WHERE state = 'retiring' AND from_trash = 1 AND row_id IN (SELECT id FROM back))"
            ),
            params![id],
            |r| r.get(0),
        )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree_batch::{restore_many_items, TreeItemRef};

    /// F in the trash with N and S in it, and in S the notes M and T, T
    /// trashed on its own. The server has it all, but F's trashing only
    /// when `synced`.
    fn trashed(synced: bool) -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        conn.execute_batch(
            "INSERT INTO collections (id, name, parent_collection_id, created, modified, trashed_at, rev, pushed_rev)
             VALUES ('F', 'F', NULL, 1, 1, 5, 2, 2), ('S', 'S', 'F', 1, 1, NULL, 1, 1);
             INSERT INTO notes (id, title, body, position, created, modified, parent_collection_id, trashed_at, rev, pushed_rev)
             VALUES ('N', 'N', '', 0, 1, 1, 'F', NULL, 1, 1), ('M', 'M', '', 0, 1, 1, 'S', NULL, 1, 1),
                    ('T', 'T', '', 0, 1, 1, 'S', 5, 1, 1);",
        )
        .unwrap();
        if !synced {
            conn.execute(
                "UPDATE collections SET pushed_rev = 1, trashed_rev = 2 WHERE id = 'F'",
                [],
            )
            .unwrap();
        }
        conn
    }

    fn restore(conn: &mut Connection, id: &str) {
        restore_many_items(conn, vec![TreeItemRef::Folder { id: id.into() }]).unwrap();
    }

    /// The rows that stay when their delete for good, made at `deleted_at`, arrives.
    fn kept(conn: &Connection, deleted_at: i64) -> String {
        ids(conn, |c, table, id| keeps(c, table, id, Some(deleted_at)))
    }

    fn ids(conn: &Connection, test: impl Fn(&Connection, &str, &str) -> AppResult<bool>) -> String {
        [("collections", "FS"), ("notes", "NMT")]
            .iter()
            .flat_map(|(table, ids)| ids.chars().map(move |id| (table, id)))
            .filter(|(table, id)| test(conn, table, &id.to_string()).unwrap())
            .map(|(_, id)| id)
            .collect()
    }

    #[test]
    fn a_restore_keeps_what_came_out_with_the_folder_from_older_deletes() {
        let mut conn = trashed(true);
        assert_eq!(ids(&conn, in_known_trash), "FSNM");
        restore(&mut conn, "F");
        assert_eq!(ids(&conn, in_known_trash), "");
        assert_eq!(kept(&conn, i64::MAX), "FSNM");

        let rev = conn
            .query_row("SELECT rev FROM collections WHERE id = 'F'", [], |r| {
                r.get(0)
            })
            .unwrap();
        sent(&conn, "F", rev).unwrap();
        conn.execute_batch("UPDATE collections SET pushed_rev = rev;")
            .unwrap();
        assert_eq!(kept(&conn, 1), "FSNM");
        assert_eq!(kept(&conn, i64::MAX), "");

        crate::sync_items::forget_account(&conn).unwrap();
        assert_eq!(kept(&conn, 1), "");
    }

    #[test]
    fn a_folder_renamed_in_the_trash_is_still_known_there() {
        let mut conn = trashed(true);
        conn.execute("UPDATE collections SET rev = rev + 1 WHERE id = 'F'", [])
            .unwrap();
        restore(&mut conn, "F");
        assert_eq!(kept(&conn, i64::MAX), "FSNM");
    }

    #[test]
    fn a_restored_subfolder_leaves_the_rest_in_the_trash() {
        let mut conn = trashed(true);
        restore(&mut conn, "S");
        assert_eq!(kept(&conn, i64::MAX), "SM");
        assert_eq!(ids(&conn, in_known_trash), "FN");
    }

    #[test]
    fn a_trashing_no_sync_confirmed_is_not_known_but_its_restore_counts() {
        let mut conn = trashed(false);
        assert_eq!(ids(&conn, in_known_trash), "");
        restore(&mut conn, "F");
        assert_eq!(kept(&conn, i64::MAX), "FSNM");
    }

    #[test]
    fn a_folder_in_and_out_of_the_trash_since_the_last_sync_is_not_known_there() {
        let mut conn = trashed(false);
        restore(&mut conn, "F");
        crate::tree_batch::trash_many_items(
            &mut conn,
            vec![TreeItemRef::Folder { id: "F".into() }],
        )
        .unwrap();
        assert_eq!(ids(&conn, in_known_trash), "");
    }

    #[test]
    fn a_folder_out_of_an_unsent_trashing_is_not_known_in_the_trash_later() {
        for synced in [true, false] {
            let mut conn = trashed(synced);
            restore(&mut conn, "S");
            crate::tree_batch::trash_many_items(
                &mut conn,
                vec![TreeItemRef::Folder { id: "S".into() }],
            )
            .unwrap();
            assert_eq!(ids(&conn, in_known_trash), if synced { "FSNM" } else { "" });
        }
    }

    #[test]
    fn a_folder_moved_out_of_a_restored_one_was_restored_with_it() {
        for restored in [true, false] {
            let mut conn = trashed(true);
            if restored {
                restore(&mut conn, "F");
            } else {
                conn.execute("UPDATE collections SET trashed_at = NULL", [])
                    .unwrap();
            }
            crate::tree_batch::move_many_items(
                &mut conn,
                vec![TreeItemRef::Folder { id: "S".into() }],
                None,
            )
            .unwrap();
            assert_eq!(kept(&conn, i64::MAX), if restored { "FSNM" } else { "" });
        }
    }

    #[test]
    fn a_folder_trashed_again_is_in_the_trash_the_server_has() {
        let mut conn = trashed(true);
        restore(&mut conn, "F");
        crate::tree_batch::trash_many_items(
            &mut conn,
            vec![TreeItemRef::Folder { id: "F".into() }],
        )
        .unwrap();
        assert_eq!(kept(&conn, i64::MAX), "");
        assert_eq!(ids(&conn, in_known_trash), "FSNM");
    }
}
