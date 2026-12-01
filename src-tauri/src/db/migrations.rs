//! Native adapter for the shared migration runner.
use crate::error::AppResult;
use rusqlite::Connection;

pub fn run(conn: &mut Connection) -> AppResult<bool> {
    mindstream_storage_core::migrations::run(conn).map_err(Into::into)
}
