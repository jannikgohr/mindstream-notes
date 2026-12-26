//! The vault's one connection, behind a lock.
//!
//! Commands run on their own threads in the app, so the lock is held only for
//! the duration of a single closure. Sync takes it the same way, step by step,
//! and never across a request to the server.

use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};

use rusqlite::Connection;

use crate::error::AppResult;

pub struct Db {
    conn: Mutex<Connection>,
    /// Held while waiting for the connection, so that whoever lets it go
    /// cannot take it again past a caller that waits.
    next: Mutex<()>,
}

impl Db {
    pub fn new(conn: Connection) -> Self {
        Self {
            conn: Mutex::new(conn),
            next: Mutex::new(()),
        }
    }

    /// Whether another caller waits for the connection. Work that holds it
    /// for many small steps lets it go then, and gets it back after them.
    pub fn wanted(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        if cut_in::waits() {
            return true;
        }
        matches!(self.next.try_lock(), Err(TryLockError::WouldBlock))
    }

    /// Run a closure against the connection (read).
    pub fn with_conn<F, R>(&self, f: F) -> AppResult<R>
    where
        F: FnOnce(&Connection) -> AppResult<R>,
    {
        let conn = self.lock();
        f(&conn)
    }

    /// Run a closure against the connection (write — borrowed mutably so
    /// transactions are possible).
    pub fn with_conn_mut<F, R>(&self, f: F) -> AppResult<R>
    where
        F: FnOnce(&mut Connection) -> AppResult<R>,
    {
        let mut conn = self.lock();
        f(&mut conn)
    }

    pub fn into_inner(self) -> Connection {
        self.conn
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn is_poisoned(&self) -> bool {
        self.conn.is_poisoned()
    }

    /// Take the lock, recovering from poisoning rather than propagating it.
    ///
    /// A panic while the guard is alive poisons the mutex, and the app has
    /// exactly one connection — so propagating it turned a single caught
    /// panic into every later database call failing for the rest of the
    /// process. The app catches panics in the sync pipeline to stay alive,
    /// and that pipeline runs `with_conn_mut`.
    ///
    /// Recovering is sound here because the guarded value is a `Connection`,
    /// not a hand-rolled invariant. rusqlite's `Transaction` rolls back in its
    /// `Drop`, which runs during the unwind, so an interrupted write leaves no
    /// half-applied statement behind.
    pub fn lock(&self) -> MutexGuard<'_, Connection> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(cut_in) = cut_in::due() {
            cut_in(&mut self.conn.lock().expect("unpoisoned in tests"));
        }
        let _turn = self.next.lock().unwrap_or_else(PoisonError::into_inner);
        self.conn.lock().unwrap_or_else(|poisoned| {
            log::warn!(
                "[db] connection mutex was poisoned by an earlier panic; \
                 recovering (open transactions rolled back on unwind)"
            );
            self.conn.clear_poison();
            poisoned.into_inner()
        })
    }
}

/// Another caller taking the connection between two of this thread's
/// locks, as a command on another thread can.
#[cfg(any(test, feature = "test-support"))]
pub mod cut_in {
    use super::Connection;
    use std::cell::{Cell, RefCell};

    type CutIn = Box<dyn FnOnce(&mut Connection)>;

    thread_local! {
        static NEXT: RefCell<Option<(usize, CutIn)>> = RefCell::new(None);
        static WAITS: Cell<Option<usize>> = const { Cell::new(None) };
    }

    /// Have the call of [`super::Db::wanted`] on this thread after the next
    /// `pass` find a caller waiting.
    pub fn wait_after(pass: usize) {
        WAITS.with(|waits| waits.set(Some(pass)));
    }

    pub(super) fn waits() -> bool {
        WAITS.with(|waits| {
            let left = waits.take();
            waits.set(left.and_then(|left| left.checked_sub(1)));
            left == Some(0)
        })
    }

    /// Run `write` just before the lock this thread takes after the next `pass`.
    pub fn after(pass: usize, write: impl FnOnce(&mut Connection) + 'static) {
        NEXT.with(|next| *next.borrow_mut() = Some((pass, Box::new(write))));
    }

    pub(super) fn due() -> Option<CutIn> {
        NEXT.with(|next| {
            let mut next = next.borrow_mut();
            match next.as_mut()? {
                (0, _) => next.take().map(|(_, write)| write),
                (pass, _) => {
                    *pass -= 1;
                    None
                }
            }
        })
    }
}

/// A migrated in-memory database.
#[cfg(any(test, feature = "test-support"))]
pub fn open_memory_for_tests() -> Db {
    let mut conn = Connection::open_in_memory().expect("in-memory db");
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    crate::migrations::run(&mut conn).expect("migrations");
    Db::new(conn)
}

/// The SQL of every statement `run` ran, SQLite's own on its shadow tables
/// included, for a test to count.
#[cfg(any(test, feature = "test-support"))]
pub fn statements_of<T>(
    conn: &mut Connection,
    run: impl FnOnce(&mut Connection) -> T,
) -> Vec<String> {
    use rusqlite::trace::{TraceEvent, TraceEventCodes};
    use std::cell::RefCell;
    thread_local!(static RAN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

    conn.trace_v2(
        TraceEventCodes::SQLITE_TRACE_PROFILE,
        Some(|event| {
            if let TraceEvent::Profile(statement, _) = event {
                RAN.with_borrow_mut(|ran| ran.push(statement.sql().into_owned()));
            }
        }),
    );
    run(conn);
    conn.trace_v2(TraceEventCodes::empty(), None);
    RAN.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_under_the_lock_does_not_brick_the_connection() {
        use std::panic::{catch_unwind, AssertUnwindSafe};

        let db = open_memory_for_tests();

        // A panic raised while the guard is alive, swallowed so the process
        // keeps running. Turbofished because the closure only ever diverges,
        // so `R` is otherwise unconstrained.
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
        assert!(db.is_poisoned(), "std Mutex poisons on an unwind");

        // The next caller still gets a working connection...
        let count: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM collections", [], |r| r.get(0))?))
            .expect("connection is usable after a poisoning panic");

        // ...and the interrupted write rolled back with the Transaction's Drop.
        assert_eq!(count, 0, "the doomed insert must not have survived");

        // Poison was cleared, so this isn't merely papering over each call.
        assert!(!db.is_poisoned());
    }

    #[test]
    fn a_caller_in_line_for_the_connection_is_seen() {
        let db = open_memory_for_tests();
        let holds = db.lock();
        assert!(!db.wanted(), "whoever has it is out of the line");
        let waits = db.next.lock().unwrap();
        assert!(db.wanted());
        drop((waits, holds));
        assert!(!db.wanted());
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
