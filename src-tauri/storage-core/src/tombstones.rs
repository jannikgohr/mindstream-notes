use crate::error::AppResult;
use rusqlite::{params, Connection, OptionalExtension};
pub fn queue_tombstone(conn: &Connection, kind: &str, etebase_uid: &str) -> AppResult<()> {
    let table = match kind {
        "folder" => Some("collections"),
        "note" => Some("notes"),
        "asset" => Some("assets"),
        _ => None,
    };
    type Row = (Option<String>, Option<String>, Option<String>);
    let (space_id, seen_etag, row_id): Row = match table {
        Some(table) => conn
            .query_row(
                &format!("SELECT space_id, etebase_etag, id FROM {table} WHERE etebase_uid = ?1"),
                params![etebase_uid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .unwrap_or_default(),
        None => (None, None, None),
    };
    conn.execute(
        "INSERT OR IGNORE INTO tombstones
            (kind, etebase_uid, queued_at, space_id, seen_etag, row_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            kind,
            etebase_uid,
            crate::time::now_ms(),
            space_id.as_deref().unwrap_or(crate::spaces::VAULT),
            seen_etag,
            row_id
        ],
    )?;
    Ok(())
}

/// The shared folder of the row that owns `etebase_uid` in `table` (a
/// crate-internal constant at every call site). `None` when the row is
/// already gone or in the vault.
pub fn scope_of(conn: &Connection, table: &str, etebase_uid: &str) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            &format!("SELECT space_id FROM {table} WHERE etebase_uid = ?1"),
            params![etebase_uid],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .and_then(crate::spaces::scope))
}
