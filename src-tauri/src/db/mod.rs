//! SQLite connection wrapper.
//!
//! One Connection lives behind a Mutex on the Tauri AppState. Tauri runs
//! commands on its own thread pool, so the lock is held only for the
//! duration of a single query — fine for typical desktop write rates.
//! For very high-throughput cases (vault scans, batch imports) refactor
//! to a writer thread or move to a real connection pool (r2d2_sqlite).

use std::path::Path;
use std::sync::Mutex;

use mindstream_storage_core::migrations::{lineage, Lineage};
use rusqlite::{config::DbConfig, Connection, OpenFlags};

use crate::error::{AppError, AppResult};

pub mod migrations;

// Fields drop in declaration order: close SQLite before releasing ownership.
pub struct Db(
    pub Mutex<Connection>,
    Option<crate::storage_locks::VaultLock>,
    /// This open created the database.
    bool,
);

/// Move a database from before the baseline out of the way, so that a fresh
/// one is started in its place. It keeps its content, for the app version
/// that wrote it to export. A database of a newer app is refused here and
/// stays as it is, WAL included: updating the app brings it back.
fn set_aside_obsolete(path: &Path) -> AppResult<()> {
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
    let sidecar = |file: &Path, suffix: &str| {
        let mut name = file.as_os_str().to_os_string();
        name.push(suffix);
        std::path::PathBuf::from(name)
    };
    for suffix in ["-wal", "-shm"] {
        match std::fs::rename(sidecar(path, suffix), sidecar(&aside, suffix)) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
            _ => {}
        }
    }
    std::fs::rename(path, &aside)?;
    log::warn!(
        "[db] {} is from an older version of Mindstream and was set aside as {}",
        path.display(),
        aside.display()
    );
    Ok(())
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
        Ok(Self(Mutex::new(conn), None, created))
    }

    pub fn was_created(&self) -> bool {
        self.2
    }

    pub fn open_owned(path: &Path, ownership: crate::storage_locks::VaultLock) -> AppResult<Self> {
        let mut db = Self::open(path)?;
        db.1 = Some(ownership);
        Ok(db)
    }

    /// Run a closure against the connection (read).
    pub fn with_conn<F, R>(&self, f: F) -> AppResult<R>
    where
        F: FnOnce(&Connection) -> AppResult<R>,
    {
        let conn = self.lock_recovering();
        f(&conn)
    }

    /// Run a closure against the connection (write — borrowed mutably so
    /// transactions are possible).
    pub fn with_conn_mut<F, R>(&self, f: F) -> AppResult<R>
    where
        F: FnOnce(&mut Connection) -> AppResult<R>,
    {
        let mut conn = self.lock_recovering();
        f(&mut conn)
    }

    /// Take the lock, recovering from poisoning rather than propagating it.
    ///
    /// A panic while the guard is alive poisons the mutex, and the app has
    /// exactly one connection — so the old `map_err(...)?` turned a single
    /// caught panic into every subsequent database call failing for the rest
    /// of the process. That is reachable in practice: `sync::catch_blocking_panic`
    /// exists to keep the app alive after a panic in the sync pipeline, and
    /// that pipeline runs `with_conn_mut`. On a scheduler, it then retried
    /// into a permanently broken store.
    ///
    /// Recovering is sound here because the guarded value is a `Connection`,
    /// not a hand-rolled invariant. rusqlite's `Transaction` rolls back in its
    /// `Drop`, which runs during the unwind, so an interrupted write leaves no
    /// half-applied statement behind — the connection is back to a consistent
    /// state by the time the next caller sees it.
    fn lock_recovering(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|poisoned| {
            log::warn!(
                "[db] connection mutex was poisoned by an earlier panic; \
                 recovering (open transactions rolled back on unwind)"
            );
            self.0.clear_poison();
            poisoned.into_inner()
        })
    }
}

#[cfg(test)]
pub fn open_memory_for_tests() -> Db {
    let mut conn = rusqlite::Connection::open_in_memory().expect("in-memory db");
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    migrations::run(&mut conn).expect("migrations");
    Db(std::sync::Mutex::new(conn), None, true)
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

    /// A file from before the baseline carries no application id, whatever
    /// its schema version. Its content must come through the move, including
    /// what still sits in its WAL.
    #[test]
    fn a_database_from_before_the_baseline_is_set_aside_and_a_fresh_one_started() {
        let (dir, path) = temp_db();
        let old = Connection::open(&path).unwrap();
        old.pragma_update(None, "journal_mode", "WAL").unwrap();
        old.execute_batch(
            "CREATE TABLE notes (id TEXT PRIMARY KEY, title TEXT NOT NULL, created TEXT NOT NULL);
             INSERT INTO notes VALUES ('old_note', 'Kept', '2025-01-01T00:00:00Z');
             PRAGMA user_version = 41;",
        )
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
        assert!(db.was_created());
        db.with_conn(|c| {
            assert_eq!(lineage(c)?, Lineage::Current);
            let notes: i64 = c.query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))?;
            assert_eq!(notes, 0);
            Ok(())
        })
        .unwrap();

        let aside = set_aside(&dir);
        assert_eq!(aside.len(), 1, "{:?}", files(&dir));
        let kept = Connection::open(dir.join(&aside[0])).unwrap();
        let (title, version): (String, u32) = kept
            .query_row(
                "SELECT title, (SELECT user_version FROM pragma_user_version) FROM notes",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((title.as_str(), version), ("Kept", 41));
        assert_eq!(lineage(&kept).unwrap(), Lineage::Obsolete);
        drop((db, kept));

        // The next start finds a current database and leaves both alone.
        let again = Db::open(&path).unwrap();
        assert!(!again.was_created());
        assert_eq!(set_aside(&dir), aside);
        drop(again);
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

    #[test]
    fn a_panic_under_the_lock_does_not_brick_the_connection() {
        use std::panic::{catch_unwind, AssertUnwindSafe};

        let db = open_memory_for_tests();

        // Same shape as `sync::catch_blocking_panic`: a panic raised while
        // the guard is alive, swallowed so the process keeps running.
        // Turbofished because the closure only ever diverges, so `R` is
        // otherwise unconstrained.
        let panicked = catch_unwind(AssertUnwindSafe(|| {
            db.with_conn_mut::<_, ()>(|c| {
                let tx = c.transaction()?;
                tx.execute(
                    "INSERT INTO collections (id, name, parent_collection_id, created, modified)
                     VALUES ('doomed', 'Folder', NULL, 1, 1)",
                    [],
                )?;
                panic!("boom, mid-transaction");
            })
        }));
        assert!(
            panicked.is_err(),
            "the panic must have escaped with_conn_mut"
        );
        assert!(db.0.is_poisoned(), "std Mutex poisons on an unwind");

        // The next caller still gets a working connection...
        let count: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM collections", [], |r| r.get(0))?))
            .expect("connection is usable after a poisoning panic");

        // ...and the interrupted write rolled back with the Transaction's Drop,
        // so only the seeded trash row is there.
        assert_eq!(count, 1, "the doomed insert must not have survived");

        // Poison was cleared, so this isn't merely papering over each call.
        assert!(!db.0.is_poisoned());
    }

    #[test]
    fn with_conn_mut_supports_transactions() {
        let db = open_memory_for_tests();
        db.with_conn_mut(|c| {
            let tx = c.transaction()?;
            tx.execute(
                "INSERT INTO collections (id, name, parent_collection_id, created, modified)
                 VALUES ('c1', 'Folder', NULL, 1, 1)",
                [],
            )?;
            tx.commit()?;
            Ok(())
        })
        .unwrap();

        let count: i64 = db
            .with_conn(|c| {
                Ok(
                    c.query_row("SELECT COUNT(*) FROM collections WHERE id='c1'", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(count, 1);
    }
}
