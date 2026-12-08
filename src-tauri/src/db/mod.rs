//! The vault's SQLite connection, opened from a file. The lock around it is
//! [`mindstream_storage_core::db::Db`], which the sync engine takes too.

use std::path::Path;

use mindstream_storage_core::migrations::{lineage, Lineage};
use rusqlite::{config::DbConfig, Connection, OpenFlags};

use crate::error::{AppError, AppResult};

pub mod migrations;

// Fields drop in declaration order: close SQLite before releasing ownership.
pub struct Db {
    conn: mindstream_storage_core::db::Db,
    _ownership: Option<crate::storage_locks::VaultLock>,
    /// This open created the database.
    created: bool,
}

impl std::ops::Deref for Db {
    type Target = mindstream_storage_core::db::Db;

    fn deref(&self) -> &Self::Target {
        &self.conn
    }
}

/// Move a database from before the baseline out of the way, so that a fresh
/// one is started in its place, which imports its content on the first start
/// (`old_vault`). The fresh database is made beside it first and names it, so
/// that a crash at any step leaves either the old file in place or a database
/// that still knows what to import. A database of a newer app is refused here
/// and stays as it is, WAL included: updating the app brings it back.
fn set_aside_obsolete(path: &Path) -> AppResult<()> {
    let staged = sidecar(path, ".new");
    if staged.exists() {
        if path.exists() {
            // Stopped before the old file moved: start over.
            std::fs::remove_file(&staged)?;
            let _ = std::fs::remove_file(sidecar(&staged, "-journal"));
        } else {
            std::fs::rename(&staged, path)?;
            return Ok(());
        }
    }
    // Not `try_exists`: Windows rejects the name `:memory:` with an error.
    if !path.exists() {
        return Ok(());
    }
    {
        let mut probe = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        // Closing the last connection folds the WAL into the file, which
        // would write to a database this app then refuses.
        probe.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        match lineage(&probe)? {
            Lineage::Obsolete => {}
            Lineage::Newer(_) => {
                migrations::run(&mut probe)?;
                return Ok(());
            }
            Lineage::Empty | Lineage::Current => return Ok(()),
        }
        // Fold the WAL in, so that the file is whole on its own. Frames
        // that stayed would be lost with the WAL if the move stopped halfway.
        let busy: i64 = probe.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
        if busy != 0 {
            return Err(AppError::InvalidArg(format!(
                "cannot set {} aside while another process has it open",
                path.display()
            )));
        }
        probe.close().map_err(|(_, err)| AppError::Db(err))?;
    }
    let aside = path.with_file_name(format!(
        "mindstream-obsolete-{}-{}.db",
        chrono::Utc::now().format("%Y-%m-%dT%H-%M-%S"),
        uuid::Uuid::new_v4()
    ));
    {
        let mut fresh = Connection::open(&staged)?;
        migrations::run(&mut fresh)?;
        let name = aside.file_name().unwrap_or_default().to_string_lossy();
        mindstream_storage_core::old_vault::mark_pending(&fresh, &name)?;
        fresh.close().map_err(|(_, err)| AppError::Db(err))?;
    }
    for suffix in ["-wal", "-shm"] {
        match std::fs::rename(sidecar(path, suffix), sidecar(&aside, suffix)) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
            _ => {}
        }
    }
    std::fs::rename(path, &aside)?;
    std::fs::rename(&staged, path)?;
    log::warn!(
        "[db] {} is from an older version of Mindstream and was set aside as {}",
        path.display(),
        aside.display()
    );
    Ok(())
}

pub(crate) fn sidecar(file: &Path, suffix: &str) -> std::path::PathBuf {
    let mut name = file.as_os_str().to_os_string();
    name.push(suffix);
    std::path::PathBuf::from(name)
}

impl Db {
    /// Open or create the SQLite database at `path`, run migrations, and
    /// return a ready-to-use connection wrapped in a Mutex.
    pub fn open(path: &Path) -> AppResult<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        set_aside_obsolete(path)?;
        let mut conn = Connection::open(path)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let created = migrations::run(&mut conn)?;
        // The first sync of a run asks the server about everything, see
        // `sync::changes`.
        crate::sync::forget_account_cursor(&conn)?;
        Ok(Self {
            conn: mindstream_storage_core::db::Db::new(conn),
            _ownership: None,
            created,
        })
    }

    pub fn was_created(&self) -> bool {
        self.created
    }

    pub fn open_owned(path: &Path, ownership: crate::storage_locks::VaultLock) -> AppResult<Self> {
        let mut db = Self::open(path)?;
        db._ownership = Some(ownership);
        Ok(db)
    }

    pub fn into_inner(self) -> Connection {
        self.conn.into_inner()
    }

    /// Run a closure against the connection (read).
    pub fn with_conn<F, R>(&self, f: F) -> AppResult<R>
    where
        F: FnOnce(&Connection) -> AppResult<R>,
    {
        let conn = self.conn.lock();
        f(&conn)
    }

    /// Run a closure against the connection (write — borrowed mutably so
    /// transactions are possible).
    pub fn with_conn_mut<F, R>(&self, f: F) -> AppResult<R>
    where
        F: FnOnce(&mut Connection) -> AppResult<R>,
    {
        let mut conn = self.conn.lock();
        f(&mut conn)
    }
}

#[cfg(test)]
pub use mindstream_storage_core::db::cut_in;

#[cfg(test)]
pub fn open_memory_for_tests() -> Db {
    Db {
        conn: mindstream_storage_core::db::open_memory_for_tests(),
        _ownership: None,
        created: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_creates_the_db_file_and_runs_migrations() {
        let dir = std::env::temp_dir().join(format!("ms-db-open-{}", uuid::Uuid::new_v4()));
        // Nested path so the create_dir_all(parent) branch runs.
        let path = dir.join("nested").join("mindstream.db");
        let db = Db::open(&path).expect("open db");
        assert!(path.exists(), "db file created");

        // Migrations ran: the notes table exists and foreign keys are on.
        db.with_conn(|c| {
            let n: i64 = c
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='notes'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1);
            let fk: i64 = c
                .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
                .unwrap();
            assert_eq!(fk, 1);
            Ok(())
        })
        .unwrap();

        std::fs::remove_dir_all(&dir).ok();
    }

    /// The first sync of every run asks about everything, so opening the
    /// database drops the account's cursor and keeps the spaces'.
    #[test]
    fn opening_the_database_forgets_the_account_cursor() {
        let (dir, path) = temp_db();
        let cursors = |db: &Db| {
            db.with_conn(|c| {
                Ok(c.query_row(
                    "SELECT (SELECT stoken FROM account), (SELECT stoken FROM spaces
                      WHERE id = 'vault')",
                    [],
                    |r| {
                        Ok((
                            r.get::<_, Option<String>>(0)?,
                            r.get::<_, Option<String>>(1)?,
                        ))
                    },
                )?)
            })
            .unwrap()
        };
        {
            let db = Db::open(&path).unwrap();
            db.with_conn(|c| {
                c.execute(
                    "INSERT INTO account (id, server_url, username, stoken)
                     VALUES (1, 'https://example.com/', 'ann', 'st_account')",
                    [],
                )?;
                c.execute(
                    "UPDATE spaces SET stoken = 'st_vault' WHERE id = 'vault'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        }
        let db = Db::open(&path).unwrap();
        assert_eq!(cursors(&db), (None, Some("st_vault".into())));
        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }

    fn temp_db() -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("ms-db-open-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mindstream.db");
        (dir, path)
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn set_aside(dir: &Path) -> Vec<String> {
        files(dir)
            .into_iter()
            .filter(|name| name.starts_with("mindstream-obsolete-") && name.ends_with(".db"))
            .collect()
    }

    fn old_vault(path: &Path) -> Connection {
        let old = mindstream_storage_core::old_vault::old_database_for_tests(path, 41);
        old.execute_batch(
            "INSERT INTO notes (id, title, body, created, modified)
             VALUES ('old_note', 'Kept', 'Old body', '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z');",
        )
        .unwrap();
        old
    }

    /// A file from before the baseline carries no application id. It is set
    /// aside whole, including what still sits in its WAL, and the fresh
    /// database that replaces it imports it once, with no demo notes.
    #[test]
    fn a_database_from_before_the_baseline_is_set_aside_and_imported_once() {
        let (dir, path) = temp_db();
        let old = old_vault(&path);
        old.pragma_update(None, "journal_mode", "WAL").unwrap();
        old.execute("UPDATE notes SET title = 'Kept in the WAL'", [])
            .unwrap();
        // Closed without a checkpoint, as after a crash.
        old.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .unwrap();
        drop(old);
        assert!(
            std::fs::metadata(dir.join("mindstream.db-wal"))
                .unwrap()
                .len()
                > 0
        );

        let db = Db::open(&path).expect("open starts a fresh database");
        assert!(
            !db.was_created(),
            "demo notes are seeded only into a database made empty"
        );
        let aside = set_aside(&dir);
        assert_eq!(aside.len(), 1, "{:?}", files(&dir));
        db.with_conn(|c| {
            assert_eq!(lineage(c)?, Lineage::Current);
            let notes: i64 = c.query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))?;
            assert_eq!(notes, 0);
            assert_eq!(
                mindstream_storage_core::old_vault::pending(c)?,
                Some(aside[0].clone())
            );
            Ok(())
        })
        .unwrap();
        let before = std::fs::read(dir.join(&aside[0])).unwrap();

        let outcome = crate::old_vault::import(&db, &dir).unwrap().unwrap();
        assert!(
            matches!(
                outcome,
                mindstream_storage_core::old_vault::Outcome::Imported { notes: 1, .. }
            ),
            "{outcome:?}"
        );
        let title: String = db
            .with_conn(|c| {
                Ok(
                    c.query_row("SELECT title FROM notes WHERE id = 'old_note'", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(title, "Kept in the WAL");
        assert_eq!(std::fs::read(dir.join(&aside[0])).unwrap(), before);
        drop(db);

        // The next start finds a current database and leaves both alone.
        let again = Db::open(&path).unwrap();
        assert!(!again.was_created());
        assert_eq!(set_aside(&dir), aside);
        assert_eq!(crate::old_vault::import(&again, &dir).unwrap(), None);
        drop(again);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The fresh database is made beside the old one before either moves.
    /// Wherever a start stopped, the next one ends with a database that
    /// still waits for the import, and never with an empty one that forgot.
    #[test]
    fn a_start_cut_off_while_setting_aside_is_finished_by_the_next() {
        // Stopped after the fresh database was made: the old one is still there.
        let (dir, path) = temp_db();
        drop(old_vault(&path));
        std::fs::write(sidecar(&path, ".new"), b"half written").unwrap();
        let db = Db::open(&path).unwrap();
        assert_eq!(set_aside(&dir).len(), 1);
        let outcome = crate::old_vault::import(&db, &dir).unwrap();
        assert!(
            matches!(
                outcome,
                Some(mindstream_storage_core::old_vault::Outcome::Imported { notes: 1, .. })
            ),
            "{outcome:?}"
        );
        assert!(!sidecar(&path, ".new").exists());
        drop(db);
        std::fs::remove_dir_all(&dir).ok();

        // Stopped after the old one moved, before the fresh one took its place.
        let (dir, path) = temp_db();
        drop(old_vault(&path));
        drop(Db::open(&path).unwrap());
        std::fs::rename(&path, sidecar(&path, ".new")).unwrap();
        let db = Db::open(&path).unwrap();
        assert_eq!(set_aside(&dir).len(), 1);
        let outcome = crate::old_vault::import(&db, &dir).unwrap();
        assert!(
            matches!(
                outcome,
                Some(mindstream_storage_core::old_vault::Outcome::Imported { notes: 1, .. })
            ),
            "{outcome:?}"
        );
        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_database_from_a_newer_app_is_refused_and_left_in_place() {
        let (dir, path) = temp_db();
        drop(Db::open(&path).unwrap());
        // The newer app's last write is still in its WAL.
        let newer = Connection::open(&path).unwrap();
        newer
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .unwrap();
        newer.pragma_update(None, "user_version", 9999).unwrap();
        drop(newer);
        let wal = dir.join("mindstream.db-wal");
        let before = (std::fs::read(&path).unwrap(), std::fs::read(&wal).unwrap());
        assert!(!before.1.is_empty());

        let Err(err) = Db::open(&path) else {
            panic!("a newer database must not open");
        };
        assert!(
            matches!(
                err,
                AppError::Refused {
                    reason: mindstream_storage_core::migrations::REASON_DATABASE_NEWER,
                    ..
                }
            ),
            "{err}"
        );
        assert!(err.to_string().contains("Update the app"), "{err}");
        assert!(set_aside(&dir).is_empty());
        let after = (std::fs::read(&path).unwrap(), std::fs::read(&wal).unwrap());
        assert!(after == before, "the refused database changed");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_empty_file_becomes_a_database() {
        let (dir, path) = temp_db();
        std::fs::write(&path, b"").unwrap();
        let db = Db::open(&path).unwrap();
        assert!(db.was_created());
        assert!(set_aside(&dir).is_empty());
        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }
}
