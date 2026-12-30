//! What a plugin with `notes.read` sees of the vault, kept from one call to
//! the next while nothing is written.

use std::sync::{Arc, Mutex};

use rusqlite::Connection;

use super::{folders_json, note_snapshot_with_collections, runtime};
use crate::error::AppResult;

/// How much was written to the database so far, by `conn` itself and by other
/// connections. Two equal readings of the same connection mean that nothing
/// was written in between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Written {
    here: u64,
    elsewhere: i64,
}

pub(super) fn written(conn: &Connection) -> AppResult<Written> {
    Ok(Written {
        here: conn.total_changes(),
        elsewhere: conn.pragma_query_value(None, "data_version", |row| row.get(0))?,
    })
}

/// Every note outside the trash, and every folder.
#[derive(Clone)]
pub(super) struct Snapshot {
    pub notes: Arc<Vec<runtime::host::NoteMeta>>,
    pub folders: Arc<Vec<serde_json::Value>>,
}

/// The last snapshot taken of the vault's one connection.
#[derive(Default)]
pub struct Snapshots(Mutex<Option<(Written, Snapshot)>>);

impl Snapshots {
    pub(super) fn take(&self, conn: &Connection) -> AppResult<Snapshot> {
        let now = written(conn)?;
        let mut last = self.0.lock().unwrap_or_else(|err| err.into_inner());
        if let Some((_, snapshot)) = last.as_ref().filter(|(at, _)| *at == now) {
            return Ok(snapshot.clone());
        }
        let collections = crate::collections::list(conn)?;
        let snapshot = Snapshot {
            notes: Arc::new(note_snapshot_with_collections(conn, &collections)?),
            folders: Arc::new(folders_json(&collections)),
        };
        *last = Some((now, snapshot.clone()));
        Ok(snapshot)
    }
}
