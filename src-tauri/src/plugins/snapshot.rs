//! Tells whether anything was written to the vault.

use rusqlite::Connection;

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
