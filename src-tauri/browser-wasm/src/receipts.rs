//! Browser save receipts participate in the note's own SQLite transaction.
use mindstream_storage_core::error::AppResult;
use mindstream_storage_core::migrations::{self, Lineage};
use rusqlite::{Connection, OptionalExtension};
use sha2::{Digest, Sha256};

/// Bring the vault to the latest schema; say whether it was empty before, and
/// so got what `seed` writes and its receipts table.
pub fn migrate(
    conn: &mut Connection,
    seed: impl FnOnce(&Connection) -> AppResult<()>,
) -> AppResult<bool> {
    migrate_with(conn, |conn| {
        migrations::run_seeded(conn, |tx| {
            seed(tx)?;
            Ok(create_table(tx)?)
        })
    })
}

/// Migrations write notes before this connection's trigger exists. The
/// receipts wait outside the table meanwhile, so a migration that removes a
/// note fails no foreign key check, and an interrupted open loses them rather
/// than vouching for content a migration rewrote. Each comes back if its
/// note's content is as it was.
fn migrate_with(
    conn: &mut Connection,
    run: impl FnOnce(&mut Connection) -> AppResult<bool>,
) -> AppResult<bool> {
    let version: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let held = if migrations::lineage(conn)? == Lineage::Current
        && version < migrations::latest_version()
        && conn.table_exists(None, "browser_write_receipts")?
    {
        let held = conn
            .prepare("SELECT note_id, token FROM browser_write_receipts")?
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .map(|(id, token)| Ok((content(conn, &id)?, id, token)))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        conn.execute("DELETE FROM browser_write_receipts", [])?;
        held
    } else {
        Vec::new()
    };
    let fresh = run(conn)?;
    if !held.is_empty() {
        let tx = conn.transaction()?;
        for (before, id, token) in held {
            if before.is_some() && content(&tx, &id)? == before {
                tx.execute(
                    "INSERT INTO browser_write_receipts (note_id, token) VALUES (?1, ?2)",
                    [&id, &token],
                )?;
            }
        }
        tx.commit()?;
    }
    Ok(fresh)
}

fn content(conn: &Connection, id: &str) -> rusqlite::Result<Option<[u8; 32]>> {
    conn.query_row(
        "SELECT body, yrs_state FROM notes WHERE id = ?1",
        [id],
        |row| {
            let body = row.get_ref(0)?.as_str()?;
            let state = row.get_ref(1)?.as_blob_or_null()?;
            let mut hash = Sha256::new();
            hash.update((body.len() as u64).to_le_bytes());
            hash.update(body);
            if let Some(state) = state {
                hash.update([1]);
                hash.update(state);
            }
            Ok(hash.finalize().into())
        },
    )
    .optional()
}

fn create_table(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS browser_write_receipts (
            note_id TEXT PRIMARY KEY REFERENCES notes(id) ON DELETE CASCADE,
            token TEXT NOT NULL
         ) STRICT;",
    )
}

fn install_temp(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS browser_write_context (note_id TEXT, token TEXT) STRICT;
         INSERT INTO browser_write_context SELECT NULL, NULL
            WHERE NOT EXISTS (SELECT 1 FROM browser_write_context);
         CREATE TEMP TRIGGER IF NOT EXISTS browser_note_receipt
         AFTER UPDATE OF body, yrs_state ON main.notes BEGIN
            DELETE FROM browser_write_receipts WHERE note_id = NEW.id;
            INSERT INTO browser_write_receipts (note_id, token)
                SELECT NEW.id, token FROM browser_write_context
                WHERE note_id = NEW.id AND token IS NOT NULL;
         END;",
    )
}

pub fn install(conn: &Connection) -> rusqlite::Result<()> {
    if !conn.table_exists(None, "browser_write_receipts")? {
        create_table(conn)?;
    }
    install_temp(conn)
}

/// Writes only what differs, so that a request which only reads does not count
/// as a change to the vault (`settle_search`).
pub fn context(conn: &Connection, write: Option<(&str, &str)>) -> rusqlite::Result<()> {
    let (id, token) = write.map_or((None, None), |(id, token)| (Some(id), Some(token)));
    conn.execute(
        "UPDATE browser_write_context SET note_id = ?1, token = ?2
         WHERE note_id IS NOT ?1 OR token IS NOT ?2",
        rusqlite::params![id, token],
    )?;
    Ok(())
}

pub fn read(conn: &Connection, id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT token FROM browser_write_receipts WHERE note_id = ?1",
        [id],
        |row| row.get(0),
    )
    .optional()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE notes (id TEXT PRIMARY KEY, body TEXT, yrs_state BLOB, title TEXT);
             INSERT INTO notes VALUES ('note', 'original', X'01', 'Title');",
        )
        .unwrap();
        install(&conn).unwrap();
        conn
    }

    #[test]
    fn receipt_commits_with_normalized_content_and_survives_context_reinstallation() {
        let mut conn = database();
        context(&conn, Some(("note", "write-one"))).unwrap();
        let tx = conn.transaction().unwrap();
        tx.execute("UPDATE notes SET body = 'normalized' WHERE id = 'note'", [])
            .unwrap();
        tx.execute("UPDATE notes SET yrs_state = X'0203' WHERE id = 'note'", [])
            .unwrap();
        tx.commit().unwrap();
        context(&conn, None).unwrap();
        // A new connection would install the same persistent table and a fresh
        // temporary context. Reinstallation must not discard the committed token.
        conn.execute_batch("DROP TRIGGER browser_note_receipt; DROP TABLE browser_write_context;")
            .unwrap();
        install(&conn).unwrap();
        assert_eq!(read(&conn, "note").unwrap().as_deref(), Some("write-one"));
    }

    #[test]
    fn a_request_without_a_receipt_changes_nothing_itself() {
        let conn = database();
        let before = conn.total_changes();
        context(&conn, None).unwrap();
        assert_eq!(conn.total_changes(), before);
    }

    /// A vault whose notes were last written by editor saves, reopened by a
    /// new connection with the last migration still to run.
    fn vault_with_receipts() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        migrations::run(&mut conn).unwrap();
        conn.execute(
            "INSERT INTO notes (id, body, yrs_state, created, modified)
             VALUES ('note', 'original', X'01', 1, 1), ('other', 'other', X'01', 1, 1),
                    ('gone', 'gone', X'01', 1, 1)",
            [],
        )
        .unwrap();
        install(&conn).unwrap();
        context(&conn, Some(("note", "write-one"))).unwrap();
        conn.execute("UPDATE notes SET body = 'saved' WHERE id = 'note'", [])
            .unwrap();
        context(&conn, Some(("other", "write-two"))).unwrap();
        conn.execute("UPDATE notes SET body = 'saved' WHERE id = 'other'", [])
            .unwrap();
        context(&conn, Some(("gone", "write-three"))).unwrap();
        conn.execute("UPDATE notes SET body = 'saved' WHERE id = 'gone'", [])
            .unwrap();
        conn.execute_batch(&format!(
            "DROP TRIGGER browser_note_receipt; DROP TABLE browser_write_context;
             PRAGMA user_version = {};",
            migrations::latest_version() - 1
        ))
        .unwrap();
        conn
    }

    #[test]
    fn an_appended_migration_keeps_the_receipts_of_notes_it_leaves_alone() {
        let mut conn = vault_with_receipts();
        let appended = |conn: &mut Connection| {
            conn.execute_batch(&format!(
                "CREATE TABLE appended (x INTEGER) STRICT; PRAGMA user_version = {};",
                migrations::latest_version()
            ))?;
            Ok(false)
        };
        assert!(!migrate_with(&mut conn, appended).unwrap());
        install(&conn).unwrap();
        assert_eq!(read(&conn, "note").unwrap().as_deref(), Some("write-one"));
    }

    /// The browser vault's connection takes the note version rule with its
    /// migrations (`note_schema`).
    #[test]
    fn a_migrated_vault_has_the_note_version_rule() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn, |_| Ok(())).unwrap();
        let rules: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_temp_master WHERE name = 'note_schema_guard'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rules, 1);
    }

    /// The tab can go away at any point of a vault's first open.
    #[test]
    fn a_first_open_cut_short_while_seeding_is_made_up_for_by_the_next() {
        use mindstream_storage_core::{demo_notes, error::AppError};
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn, |tx| {
            demo_notes::seed(tx)?;
            Err(AppError::InvalidArg("the tab closed".into()))
        })
        .unwrap_err();
        assert!(migrate(&mut conn, demo_notes::seed).unwrap());
        assert!(!migrate(&mut conn, demo_notes::seed).unwrap());
        let welcomes: i64 = conn
            .query_row(
                "SELECT count(*) FROM notes WHERE title = 'Welcome'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(welcomes, 1);
    }

    #[test]
    fn a_migration_that_rewrites_or_removes_a_note_drops_only_its_receipt() {
        let mut conn = vault_with_receipts();
        migrate_with(&mut conn, |conn| {
            conn.execute_batch(&format!(
                "PRAGMA foreign_keys = OFF;
                 UPDATE notes SET yrs_state = X'02' WHERE id = 'other';
                 DELETE FROM notes WHERE id = 'gone';
                 PRAGMA user_version = {};",
                migrations::latest_version()
            ))?;
            // What `migrations::run` checks before it reports success.
            let orphans: i64 =
                conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
                    r.get(0)
                })?;
            assert_eq!(orphans, 0);
            Ok(false)
        })
        .unwrap();
        install(&conn).unwrap();
        assert_eq!(read(&conn, "note").unwrap().as_deref(), Some("write-one"));
        assert_eq!(read(&conn, "other").unwrap(), None);
        assert_eq!(read(&conn, "gone").unwrap(), None);
    }

    #[test]
    fn rollback_restores_the_previous_receipt() {
        let mut conn = database();
        context(&conn, Some(("note", "write-one"))).unwrap();
        conn.execute("UPDATE notes SET body = 'first' WHERE id = 'note'", [])
            .unwrap();
        context(&conn, Some(("note", "write-two"))).unwrap();
        let tx = conn.transaction().unwrap();
        tx.execute("UPDATE notes SET body = 'refused' WHERE id = 'note'", [])
            .unwrap();
        tx.rollback().unwrap();
        assert_eq!(read(&conn, "note").unwrap().as_deref(), Some("write-one"));
    }

    #[test]
    fn independent_content_writes_invalidate_even_identical_content() {
        let conn = database();
        context(&conn, Some(("note", "write-one"))).unwrap();
        conn.execute("UPDATE notes SET body = 'first' WHERE id = 'note'", [])
            .unwrap();
        context(&conn, None).unwrap();
        conn.execute("UPDATE notes SET title = 'Metadata' WHERE id = 'note'", [])
            .unwrap();
        assert_eq!(read(&conn, "note").unwrap().as_deref(), Some("write-one"));
        conn.execute("UPDATE notes SET body = 'first' WHERE id = 'note'", [])
            .unwrap();
        assert_eq!(read(&conn, "note").unwrap(), None);
    }

    #[test]
    fn receipts_are_specific_to_the_note_and_removed_on_purge() {
        let conn = database();
        context(&conn, Some(("other", "other-write"))).unwrap();
        conn.execute(
            "UPDATE notes SET body = 'independent' WHERE id = 'note'",
            [],
        )
        .unwrap();
        assert_eq!(read(&conn, "note").unwrap(), None);
        context(&conn, Some(("note", "write-one"))).unwrap();
        conn.execute("UPDATE notes SET yrs_state = X'02' WHERE id = 'note'", [])
            .unwrap();
        conn.execute("DELETE FROM notes WHERE id = 'note'", [])
            .unwrap();
        assert_eq!(read(&conn, "note").unwrap(), None);
    }
}
