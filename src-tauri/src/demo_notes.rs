//! Native adapters for the example notes.
use crate::error::AppResult;
pub use mindstream_storage_core::demo_notes::DemoNote;
use rusqlite::Connection;

pub fn insert(conn: &Connection, notes: Vec<DemoNote>) -> AppResult<Vec<String>> {
    mindstream_storage_core::demo_notes::insert(conn, notes).map_err(Into::into)
}

pub fn seed(conn: &Connection) -> AppResult<()> {
    mindstream_storage_core::demo_notes::seed(conn).map_err(Into::into)
}
