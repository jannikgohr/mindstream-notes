//! The notes this account marked as favourites.
//!
//! A favourite belongs to the account, not to the note: each is a row of
//! its own, synced as an item of the vault (`sync::push::push_favourites`).
//! So members of a shared folder each keep their own, and marking a note in
//! a read-only share is allowed.

use rusqlite::{params, Connection};

use crate::error::AppResult;

/// Mark the note `note_id` as a favourite or not. Unmarking queues the
/// delete of its item.
pub fn set(conn: &Connection, note_id: &str, favourite: bool) -> AppResult<()> {
    if favourite {
        crate::notes::ensure_exists(conn, note_id)?;
        conn.execute(
            "INSERT INTO favourites(id, created) VALUES (?1, ?2) ON CONFLICT(id) DO NOTHING",
            params![note_id, crate::time::now_ms()],
        )?;
    } else {
        crate::sync_items::retire(conn, "favourite", note_id)?;
        conn.execute("DELETE FROM favourites WHERE id = ?1", params![note_id])?;
    }
    Ok(())
}

/// Mark the note `to` if `from` is marked, for a copy that takes a note's
/// place.
pub fn carry(conn: &Connection, from: &str, to: &str) -> AppResult<()> {
    conn.execute(
        "INSERT INTO favourites(id, created) SELECT ?2, created FROM favourites WHERE id = ?1
         ON CONFLICT(id) DO NOTHING",
        params![from, to],
    )?;
    Ok(())
}

/// Unmark every note that was deleted for good, by anyone, and is not here.
/// Run once a sync has pulled every space: a favourite can arrive before or
/// after its note's delete, and a note an edit revived is here again.
pub fn drop_deleted(conn: &Connection) -> AppResult<()> {
    let mut stmt = conn.prepare(
        "SELECT f.id FROM favourites f
          WHERE EXISTS(SELECT 1 FROM deleted_notes d WHERE d.id = f.id)
            AND NOT EXISTS(SELECT 1 FROM notes n WHERE n.id = f.id)",
    )?;
    let gone: Vec<String> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in gone {
        set(conn, &id, false)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        conn
    }

    fn note(conn: &Connection) -> String {
        conn.execute(
            "INSERT INTO notes (id, title, body, position, created, modified)
             VALUES ('note', 'T', '', 0, 1, 1)",
            [],
        )
        .unwrap();
        "note".into()
    }

    #[test]
    fn a_note_in_a_read_only_share_can_be_marked() {
        let conn = open();
        let id = note(&conn);
        crate::spaces::share_for_tests(&conn, "shared", Some("read_only"), Some("owner"), false)
            .unwrap();
        conn.execute(
            "UPDATE notes SET space_id = 'shared' WHERE id = ?1",
            params![id],
        )
        .unwrap();
        assert!(crate::sharing::ensure_note_writable(&conn, &id).is_err());

        set(&conn, &id, true).unwrap();
        assert!(crate::notes::load(&conn, &id).unwrap().summary.favourite);
        set(&conn, &id, false).unwrap();
        assert!(!crate::notes::load(&conn, &id).unwrap().summary.favourite);
    }

    #[test]
    fn unmarking_a_pushed_favourite_deletes_its_item() {
        let conn = open();
        let id = note(&conn);
        set(&conn, &id, true).unwrap();
        crate::sync_items::live_for_tests(&conn, "favourites", &id, "uid", "etag");

        set(&conn, &id, false).unwrap();
        let state: String = conn
            .query_row(
                "SELECT state FROM sync_items WHERE space_id = 'vault' AND uid = 'uid'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(state, "retiring");
    }

    #[test]
    fn a_note_deleted_for_good_elsewhere_is_unmarked_once_it_is_gone() {
        let conn = open();
        set(&conn, &note(&conn), true).unwrap();
        crate::sync_items::live_for_tests(&conn, "favourites", "note", "uid", "etag");
        // An unsent edit kept the note here: it stays marked.
        crate::deleted_notes::record(&conn, "note", "vault", 5).unwrap();
        drop_deleted(&conn).unwrap();
        assert!(crate::notes::load(&conn, "note").unwrap().summary.favourite);

        conn.execute("DELETE FROM notes", []).unwrap();
        crate::deleted_notes::record(&conn, "note", "vault", 5).unwrap();
        drop_deleted(&conn).unwrap();
        let (left, state): (i64, String) = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM favourites),
                        (SELECT state FROM sync_items WHERE uid = 'uid')",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((left, state.as_str()), (0, "retiring"));
    }

    #[test]
    fn deleting_a_note_for_good_unmarks_it() {
        let conn = open();
        let id = note(&conn);
        set(&conn, &id, true).unwrap();
        crate::notes::purge(&conn, &id).unwrap();
        let left: i64 = conn
            .query_row("SELECT COUNT(*) FROM favourites", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }
}
