//! Notes deleted for good, see `deleted_notes` in the schema.

use rusqlite::{params, Connection};

use crate::error::AppResult;

/// The note `id` of the space `space_id` was deleted for good at
/// `deleted_at`. The space keeps the later of two records of one note.
pub fn record(conn: &Connection, id: &str, space_id: &str, deleted_at: i64) -> AppResult<()> {
    conn.execute(
        "INSERT INTO deleted_notes (space_id, id, deleted_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (space_id, id) DO UPDATE SET
                deleted_at = MAX(deleted_at, excluded.deleted_at)",
        params![space_id, id, deleted_at],
    )?;
    Ok(())
}

/// The note `id` lived on in `space_id` after `at`: it was moved out. A
/// record of a delete from before then is wrong now.
pub fn forget_until(conn: &Connection, id: &str, space_id: &str, at: i64) -> AppResult<()> {
    conn.execute(
        "DELETE FROM deleted_notes WHERE space_id = ?1 AND id = ?2 AND deleted_at <= ?3",
        params![space_id, id, at],
    )?;
    Ok(())
}

/// How many records a shared space keeps. Its members choose what their
/// deletes say, so one of them could otherwise fill this table. A record
/// that goes only turns a link that read as deleted into one that reads as
/// unavailable. The vault's are this account's own and have no cap.
pub const SHARED_CAP: i64 = 10_000;

/// Which of `ids` name a note deleted for good that this device has no row
/// of, in any space it has. A link does not say which space its note was in.
/// A row with the same id, one an edit kept or a backup brought back, is the
/// note again.
pub fn among(conn: &Connection, ids: &[String]) -> AppResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT d.id FROM deleted_notes d
          WHERE d.id IN (SELECT value FROM json_each(?1))
            AND NOT EXISTS (SELECT 1 FROM notes n WHERE n.id = d.id)
          ORDER BY d.id",
    )?;
    let ids = serde_json::to_string(ids)
        .map_err(|e| crate::error::AppError::InvalidArg(e.to_string()))?;
    let rows = stmt.query_map(params![ids], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Keep the latest [`SHARED_CAP`] records of each shared space.
pub fn trim(conn: &Connection) -> AppResult<()> {
    trim_to(conn, SHARED_CAP)
}

fn trim_to(conn: &Connection, cap: i64) -> AppResult<()> {
    conn.execute(
        "DELETE FROM deleted_notes WHERE (space_id, id) IN (
            SELECT space_id, id FROM (
                SELECT space_id, id, row_number() OVER (
                    PARTITION BY space_id ORDER BY deleted_at DESC, id DESC) AS newer
                FROM deleted_notes WHERE space_id != 'vault')
             WHERE newer > ?1)",
        params![cap],
    )?;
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

    /// What a link to any of these reads as deleted.
    fn all(conn: &Connection) -> Vec<String> {
        let ids: Vec<String> = [
            "gone",
            "binned",
            "top",
            "deep",
            "elsewhere",
            "back",
            "theirs",
            "mine",
        ]
        .map(String::from)
        .to_vec();
        among(conn, &ids).unwrap()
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
        assert_eq!(all(&conn), vec!["gone".to_string()]);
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
        assert_eq!(all(&conn), vec!["deep".to_string(), "top".to_string()]);
    }

    #[test]
    fn a_row_with_the_id_again_is_the_note_and_not_a_deleted_one() {
        let conn = open();
        record(&conn, "back", crate::spaces::VAULT, 5).unwrap();
        note(&conn, "back", None);
        assert!(all(&conn).is_empty());
    }

    #[test]
    fn leaving_a_shared_folder_forgets_what_was_deleted_in_it() {
        let conn = open();
        crate::spaces::add_shared(&conn, "shared-col").unwrap();
        record(&conn, "theirs", "shared-col", 5).unwrap();
        record(&conn, "mine", crate::spaces::VAULT, 5).unwrap();
        crate::spaces::remove_shared(&conn, "shared-col").unwrap();
        assert_eq!(all(&conn), vec!["mine".to_string()]);
    }

    #[test]
    fn a_link_asks_only_about_its_own_ids() {
        let conn = open();
        record(&conn, "asked", crate::spaces::VAULT, 5).unwrap();
        record(&conn, "other", crate::spaces::VAULT, 5).unwrap();
        let asked = vec!["asked".to_string(), "never-seen".to_string()];
        assert_eq!(among(&conn, &asked).unwrap(), vec!["asked".to_string()]);
    }

    #[test]
    fn a_shared_space_keeps_its_latest_records_and_the_vault_keeps_all() {
        let conn = open();
        crate::spaces::add_shared(&conn, "shared-col").unwrap();
        for (id, at) in [("s1", 1), ("s2", 2), ("s3", 3)] {
            record(&conn, id, "shared-col", at).unwrap();
        }
        for (id, at) in [("v1", 1), ("v2", 2), ("v3", 3)] {
            record(&conn, id, crate::spaces::VAULT, at).unwrap();
        }
        trim_to(&conn, 2).unwrap();
        let ids: Vec<String> = ["s1", "s2", "s3", "v1", "v2", "v3"]
            .map(String::from)
            .to_vec();
        assert_eq!(
            among(&conn, &ids).unwrap(),
            ["s2", "s3", "v1", "v2", "v3"].map(String::from).to_vec()
        );
    }

    #[test]
    fn a_space_keeps_its_own_record_when_another_space_goes() {
        let conn = open();
        crate::spaces::add_shared(&conn, "shared-col").unwrap();
        record(&conn, "mine", crate::spaces::VAULT, 5).unwrap();
        record(&conn, "mine", "shared-col", 9).unwrap();
        crate::spaces::remove_shared(&conn, "shared-col").unwrap();
        assert_eq!(all(&conn), vec!["mine".to_string()]);
    }

    #[test]
    fn another_account_starts_without_the_last_ones_records() {
        let conn = open();
        record(&conn, "mine", crate::spaces::VAULT, 5).unwrap();
        crate::sync_items::forget_account(&conn).unwrap();
        assert!(all(&conn).is_empty());
    }
}
