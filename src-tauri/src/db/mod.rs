//! The vault's SQLite connection, opened from a file. The lock around it is
//! [`mindstream_storage_core::db::Db`], which the sync engine takes too.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use mindstream_storage_core::migrations::{lineage, Lineage};
use rusqlite::{config::DbConfig, Connection, OpenFlags};
use tauri::{AppHandle, Manager, Runtime};

use crate::error::{AppError, AppResult, CommandError, CommandResult};
use crate::vault_jobs::{Jobs, Saves};

pub mod migrations;

// Fields drop in declaration order: close SQLite before releasing ownership.
pub struct Db {
    /// `None` when it could not be opened, and for a database in memory.
    reader: Option<Mutex<Connection>>,
    path: Option<PathBuf>,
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

/// Open the database at `path`, moving a pre-baseline file aside first so a
/// fresh one starts in its place. A database of a newer app is refused here
/// and stays as it is, WAL included: updating the app brings it back.
fn open_current(path: &Path) -> AppResult<Connection> {
    // Not `try_exists`: Windows rejects the name `:memory:` with an error.
    if !path.exists() {
        return Ok(Connection::open(path)?);
    }
    let mut conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    // Closing the last connection folds the WAL into the file, which
    // would write to a database this app then refuses.
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    match lineage(&conn)? {
        Lineage::Empty | Lineage::Current => {
            conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
            return Ok(conn);
        }
        Lineage::Newer(_) => {
            migrations::run(&mut conn)?;
            return Ok(conn);
        }
        Lineage::Obsolete => {}
    }
    // Fold the WAL in, so that the file is whole on its own. Frames
    // that stayed would be lost with the WAL if the move stopped halfway.
    let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    if busy != 0 {
        return Err(AppError::InvalidArg(format!(
            "cannot set {} aside while another process has it open",
            path.display()
        )));
    }
    conn.close().map_err(|(_, err)| AppError::Db(err))?;
    let aside = path.with_file_name(format!(
        "mindstream-obsolete-{}-{}.db",
        chrono::Utc::now().format("%Y-%m-%dT%H-%M-%S"),
        uuid::Uuid::new_v4()
    ));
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
    Ok(Connection::open(path)?)
}

/// A read-only connection to the open database at `path`. It sees what was
/// committed last and waits for neither the app's connection nor a write
/// that is under way, which is what WAL is for.
fn reader(path: &Path) -> AppResult<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.pragma_update(None, "cache_size", -2000_i64)?;
    Ok(conn)
}

/// Told of every change here that a sync has to send, see
/// [`mindstream_storage_core::unsent`].
pub static UNSENT_CHANGE: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Held by work that changes the vault, for as long as it does.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Runs work on the vault that can take a while, off the main thread, so that
/// the window stays usable. Closing the vault waits for it.
pub async fn off_main<R: Runtime, T: Send + 'static>(
    app: AppHandle<R>,
    work: impl FnOnce(&Db) -> AppResult<T> + Send + 'static,
) -> CommandResult<T> {
    let job = app.state::<Jobs>().enter()?;
    run(app, job, work).await
}

/// [`off_main`] for work that changes the vault: such changes are made in the
/// order they arrived.
pub async fn in_turn<R: Runtime, T: Send + 'static>(
    app: AppHandle<R>,
    work: impl FnOnce(&Db) -> AppResult<T> + Send + 'static,
) -> CommandResult<T> {
    let job = app.state::<Jobs>().enter()?;
    let turn = TURN.lock().await;
    run(app, (job, turn), work).await
}

/// [`in_turn`] for the quick changes a window makes, the saves of its editors
/// first of all. The last of them come while the vault is closing, once its
/// services have stopped.
pub async fn save_in_turn<R: Runtime, T: Send + 'static>(
    app: AppHandle<R>,
    work: impl FnOnce(&Db) -> AppResult<T> + Send + 'static,
) -> CommandResult<T> {
    let job = app.state::<Saves>().enter()?;
    let turn = TURN.lock().await;
    run(app, (job, turn), work).await
}

/// Resolves once the changes that arrived before it are made.
pub async fn earlier_changes_made() {
    drop(TURN.lock().await);
}

async fn run<R: Runtime, T: Send + 'static>(
    app: AppHandle<R>,
    held: impl Send + 'static,
    work: impl FnOnce(&Db) -> AppResult<T> + Send + 'static,
) -> CommandResult<T> {
    tauri::async_runtime::spawn_blocking(move || {
        let _held = held;
        work(&app.state::<Db>()).map_err(Into::into)
    })
    .await
    .map_err(|e| CommandError::task(format!("vault task: {e}")))?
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
        let mut conn = open_current(path)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "cache_size", -2000_i64)?;
        conn.pragma_update(None, "journal_size_limit", 16_i64 * 1024 * 1024)?;
        let created = migrations::run(&mut conn)?;
        // The first sync of a run asks the server about everything, see
        // `sync::changes`.
        crate::sync::forget_account_cursor(&conn)?;
        mindstream_storage_core::trash_retention::forget_reading(&conn)?;
        mindstream_storage_core::unsent::watch(&conn, || UNSENT_CHANGE.notify_one())?;
        let path = conn
            .path()
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        let reader = path.as_deref().and_then(|path| {
            reader(path)
                .inspect_err(|err| log::warn!("[db] no separate connection for reads: {err}"))
                .ok()
        });
        Ok(Self {
            reader: reader.map(Mutex::new),
            path,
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

    /// A read-only connection of its own for a long read, so that the app goes
    /// on using the vault meanwhile.
    pub fn open_reader(&self) -> AppResult<Connection> {
        let path = self.path.as_deref();
        reader(path.ok_or_else(|| AppError::InvalidArg("the database has no file".into()))?)
    }

    /// A short read the user waits for, such as opening a note. It does not
    /// wait for a long write that holds the connection.
    pub fn read<R>(&self, f: impl FnOnce(&Connection) -> AppResult<R>) -> AppResult<R> {
        let Some(reader) = &self.reader else {
            return self.with_conn(f);
        };
        let conn = reader.lock().unwrap_or_else(|err| err.into_inner());
        // One transaction, so that several statements see the same state.
        let tx = conn.unchecked_transaction()?;
        f(&tx)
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

    /// Ask SQLite to release unused page-cache memory back to the allocator.
    pub fn shrink_memory(&self) {
        let conn = self.conn.lock();
        let _ = conn.execute_batch("PRAGMA shrink_memory");
    }
}

#[cfg(test)]
pub use mindstream_storage_core::db::cut_in;

#[cfg(test)]
pub fn open_memory_for_tests() -> Db {
    Db {
        reader: None,
        path: None,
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
            let cache_size: i64 = c.query_row("PRAGMA cache_size", [], |r| r.get(0)).unwrap();
            assert_eq!(cache_size, -2000);
            let journal_limit: i64 = c
                .query_row("PRAGMA journal_size_limit", [], |r| r.get(0))
                .unwrap();
            assert_eq!(journal_limit, 16 * 1024 * 1024);
            // The rule for note versions is on the connection.
            let rules: i64 = c
                .query_row(
                    "SELECT count(*) FROM sqlite_temp_master WHERE name = 'note_schema_guard'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(rules, 1);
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

    /// A long write holds the app's connection. Reads that go around it still
    /// answer, with what was committed last.
    #[test]
    fn reads_do_not_wait_for_a_long_write() {
        let (dir, path) = temp_db();
        let db = Db::open(&path).unwrap();
        let folders = |conn: &Connection| {
            Ok(conn.query_row("SELECT COUNT(*) FROM collections", [], |r| {
                r.get::<_, i64>(0)
            })?)
        };
        let add = |conn: &Connection, id: &str| {
            conn.execute(
                "INSERT INTO collections (id, name, created, modified) VALUES (?1, ?1, 1, 1)",
                [id],
            )
        };
        let before = db.read(folders).unwrap();
        db.with_conn_mut(|conn| {
            add(conn, "first")?;
            let tx = conn.transaction()?;
            add(&tx, "second")?;
            assert_eq!(db.read(folders)?, before + 1);
            assert_eq!(folders(&db.open_reader()?)?, before + 1);
            Ok(tx.commit()?)
        })
        .unwrap();
        assert_eq!(db.read(folders).unwrap(), before + 2);
        assert!(db.read(|conn| Ok(add(conn, "third")?)).is_err());
        drop(db);
        assert_eq!(files(&dir), ["mindstream.db"], "the WAL was folded in");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A database from before the baseline: no application id.
    fn old_database(path: &Path) -> Connection {
        let old = Connection::open(path).unwrap();
        old.execute_batch(
            "CREATE TABLE notes (id TEXT PRIMARY KEY, title TEXT NOT NULL);
             INSERT INTO notes (id, title) VALUES ('old_note', 'Kept');",
        )
        .unwrap();
        old
    }

    fn old_title(file: &Path) -> String {
        Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap()
            .query_row("SELECT title FROM notes WHERE id = 'old_note'", [], |r| {
                r.get(0)
            })
            .unwrap()
    }

    /// A file from before the baseline is set aside whole, including what
    /// still sits in its WAL, and a new database takes its place.
    #[test]
    fn a_database_from_before_the_baseline_is_set_aside_whole() {
        let (dir, path) = temp_db();
        let old = old_database(&path);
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
        assert!(db.was_created());
        let aside = set_aside(&dir);
        assert_eq!(aside.len(), 1, "{:?}", files(&dir));
        db.with_conn(|c| {
            assert_eq!(lineage(c)?, Lineage::Current);
            let notes: i64 = c.query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))?;
            assert_eq!(notes, 0);
            Ok(())
        })
        .unwrap();
        drop(db);
        assert_eq!(old_title(&dir.join(&aside[0])), "Kept in the WAL");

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
}
