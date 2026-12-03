//! Notes deleted for good, see `deleted_notes` in the schema.

use rusqlite::{params, Connection};

use crate::error::AppResult;

/// The note `id` of the space `space_id` was deleted for good at
/// `deleted_at`. A later record of the same note replaces an earlier one.
pub fn record(conn: &Connection, id: &str, space_id: &str, deleted_at: i64) -> AppResult<()> {
    conn.execute(
        "INSERT INTO deleted_notes (id, space_id, deleted_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (id) DO UPDATE SET space_id = excluded.space_id,
                deleted_at = MAX(deleted_at, excluded.deleted_at)",
        params![id, space_id, deleted_at],
    )?;
    Ok(())
}

/// The notes deleted for good that this device has no row of. A row with the
/// same id, one an edit kept or a backup brought back, is the note again.
pub fn ids(conn: &Connection) -> AppResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT d.id FROM deleted_notes d
          WHERE NOT EXISTS (SELECT 1 FROM notes n WHERE n.id = d.id)
          ORDER BY d.id",
    )?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        conn
    }

    fn note(conn: &Connection, id: &str, parent: Option<&str>) {
        conn.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified)
             VALUES (?1, ?2, 'T', '', 0, 1, 1)",
            params![id, parent],
        )
        .unwrap();
    }

    #[test]
    fn a_note_deleted_for_good_here_is_recorded_and_a_trashed_one_is_not() {
        let conn = open();
        note(&conn, "gone", None);
        note(&conn, "binned", None);
        crate::notes::trash(&conn, "binned").unwrap();
        crate::notes::purge(&conn, "gone").unwrap();
        assert_eq!(ids(&conn).unwrap(), vec!["gone".to_string()]);
    }

    #[test]
    fn deleting_a_folder_for_good_records_the_notes_in_it() {
        let conn = open();
        conn.execute(
            "INSERT INTO collections (id, name, position, created, modified)
             VALUES ('outer', 'O', 0, 1, 1), ('inner', 'I', 0, 1, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE collections SET parent_collection_id = 'outer' WHERE id = 'inner'",
            [],
        )
        .unwrap();
        note(&conn, "top", Some("outer"));
        note(&conn, "deep", Some("inner"));
        note(&conn, "elsewhere", None);
        crate::collections::delete(&conn, "outer").unwrap();
        assert_eq!(
            ids(&conn).unwrap(),
            vec!["deep".to_string(), "top".to_string()]
        );
    }

    #[test]
    fn a_row_with_the_id_again_is_the_note_and_not_a_deleted_one() {
        let conn = open();
        record(&conn, "back", crate::spaces::VAULT, 5).unwrap();
        note(&conn, "back", None);
        assert!(ids(&conn).unwrap().is_empty());
    }

    #[test]
    fn leaving_a_shared_folder_forgets_what_was_deleted_in_it() {
        let conn = open();
        crate::spaces::add_shared(&conn, "shared-col").unwrap();
        record(&conn, "theirs", "shared-col", 5).unwrap();
        record(&conn, "mine", crate::spaces::VAULT, 5).unwrap();
        crate::spaces::remove_shared(&conn, "shared-col").unwrap();
        assert_eq!(ids(&conn).unwrap(), vec!["mine".to_string()]);
    }
}
