//! The server items this device knows, see `sync_items` in the schema, and
//! how a write says what it means for a row's push.

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::AppResult;

/// A write that records sync: the row now is what the server has. It moves
/// `rev`, so the change trigger leaves it alone.
pub const SYNCED: &str = "rev = rev + 1, pushed_rev = rev + 1";

/// A write to a row of `table` that records sync and leaves the row needing
/// a push or not, as it was, and for a note, whether that is for an edit
/// ([`EDITED`]).
pub fn unchanged(table: &str) -> &'static str {
    match table {
        "notes" => {
            "rev = rev + 1,
             pushed_rev = CASE WHEN pushed_rev = rev THEN rev + 1 ELSE pushed_rev END,
             data_rev = CASE WHEN data_rev = rev THEN rev + 1 ELSE data_rev END"
        }
        _ => {
            "rev = rev + 1,
             pushed_rev = CASE WHEN pushed_rev = rev THEN rev + 1 ELSE pushed_rev END"
        }
    }
}

/// Whether a note holds a change a person made that was not sent. What a
/// plugin wrote to its own data and what a recognizer read leave `rev` at
/// `data_rev`: they go up, and no note is kept, copied or brought back for
/// them alone.
pub const EDITED: &str = "rev > pushed_rev AND rev != data_rev";

/// The kind of item the rows of `table` go up as.
pub fn kind_of(table: &str) -> &'static str {
    match table {
        "notes" => "note",
        "collections" => "folder",
        "assets" => "asset",
        "favourites" => "favourite",
        _ => "signature",
    }
}

/// The item the row `row` of `kind` has in its space, as a SQL expression.
/// `row` is SQL too.
pub fn live_uid_sql(kind: &str, row: &str) -> String {
    format!(
        "(SELECT uid FROM sync_items
           WHERE kind = '{kind}' AND row_id = {row} AND state = 'live')"
    )
}

/// The item the attachment `alias` (a row of `assets`) has in its space, as
/// a SQL expression.
pub fn asset_live_uid_sql(alias: &str) -> String {
    format!(
        "(SELECT uid FROM sync_items
           WHERE kind = 'asset' AND row_id = {alias}.id AND space_id = {alias}.space_id
             AND state = 'live')"
    )
}

/// Whether the row `row` of `kind` has an item in its space, as SQL.
pub fn has_live_sql(kind: &str, row: &str) -> String {
    format!(
        "EXISTS(SELECT 1 FROM sync_items
                 WHERE kind = '{kind}' AND row_id = {row} AND state = 'live')"
    )
}

/// The item of the row `row_id` of `kind`, and the revision last merged.
pub fn live(conn: &Connection, kind: &str, row_id: &str) -> AppResult<Option<(String, String)>> {
    Ok(conn
        .prepare_cached(
            "SELECT uid, etag FROM sync_items
              WHERE kind = ?1 AND row_id = ?2 AND state = 'live'",
        )?
        .query_row(params![kind, row_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?)
}

pub fn live_uid(conn: &Connection, kind: &str, row_id: &str) -> AppResult<Option<String>> {
    Ok(live(conn, kind, row_id)?.map(|(uid, _)| uid))
}

/// The row the item `uid` of the space `space_id` is live for.
pub fn row_of(
    conn: &Connection,
    kind: &str,
    space_id: &str,
    uid: &str,
) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT row_id FROM sync_items
              WHERE space_id = ?1 AND uid = ?2 AND kind = ?3 AND state = 'live'",
            params![space_id, uid, kind],
            |r| r.get(0),
        )
        .optional()?)
}

/// The row `row_id` of `kind` is the item `uid` of `space_id` at `etag`. An
/// item it had before is forgotten, not deleted. An attachment has one item
/// in each space it is in, so only its item in `space_id` is replaced.
pub fn set_live(
    conn: &Connection,
    kind: &str,
    row_id: &str,
    space_id: &str,
    uid: &str,
    etag: &str,
) -> AppResult<()> {
    conn.prepare_cached(
        "DELETE FROM sync_items
          WHERE kind = ?1 AND row_id = ?2 AND state = 'live'
            AND (kind != 'asset' OR space_id = ?3)
            AND NOT (space_id = ?3 AND uid = ?4)",
    )?
    .execute(params![kind, row_id, space_id, uid])?;
    conn.prepare_cached(
        "INSERT INTO sync_items (space_id, uid, kind, state, row_id, etag)
         VALUES (?1, ?2, ?3, 'live', ?4, ?5)
         ON CONFLICT (space_id, uid) DO UPDATE SET
            kind = excluded.kind, state = 'live', row_id = excluded.row_id,
            etag = excluded.etag, deleted_at = NULL, held = 0",
    )?
    .execute(params![space_id, uid, kind, row_id, etag])?;
    Ok(())
}

/// The server should lose the item of the row `row_id` of `kind`: it is
/// queued for deletion, as of the revision last merged here. Nothing
/// happens to a row that has none.
pub fn retire(conn: &Connection, kind: &str, row_id: &str) -> AppResult<()> {
    conn.execute(
        "UPDATE sync_items SET state = 'retiring'
          WHERE kind = ?1 AND row_id = ?2 AND state = 'live'",
        params![kind, row_id],
    )?;
    Ok(())
}

/// [`retire`] for the attachment `asset_id` of the space `space_id`.
pub fn retire_asset(conn: &Connection, space_id: &str, asset_id: &str) -> AppResult<()> {
    conn.execute(
        "UPDATE sync_items SET state = 'retiring'
          WHERE kind = 'asset' AND row_id = ?2 AND space_id = ?1 AND state = 'live'",
        params![space_id, asset_id],
    )?;
    Ok(())
}

/// [`forget`] for the attachment `asset_id` of the space `space_id`.
pub fn forget_asset(conn: &Connection, space_id: &str, asset_id: &str) -> AppResult<()> {
    conn.execute(
        "DELETE FROM sync_items
          WHERE kind = 'asset' AND row_id = ?2 AND space_id = ?1 AND state = 'live'",
        params![space_id, asset_id],
    )?;
    Ok(())
}

/// The row `row_id` of `kind` has no item any more, and nothing is to be
/// deleted for it.
pub fn forget(conn: &Connection, kind: &str, row_id: &str) -> AppResult<()> {
    conn.execute(
        "DELETE FROM sync_items WHERE kind = ?1 AND row_id = ?2 AND state = 'live'",
        params![kind, row_id],
    )?;
    Ok(())
}

/// Make the row `row_id` of `table` the item `uid` at `etag`, in the row's
/// own space, as a pull or push would have recorded it. Whether the row
/// needs pushing is left as it is.
#[cfg(any(test, feature = "test-support"))]
pub fn live_for_tests(conn: &Connection, table: &str, row_id: &str, uid: &str, etag: &str) {
    let space: String = if table == "signatures" || table == "favourites" {
        crate::spaces::VAULT.to_string()
    } else {
        conn.query_row(
            &format!("SELECT space_id FROM {table} WHERE id = ?1"),
            params![row_id],
            |r| r.get(0),
        )
        .unwrap()
    };
    set_live(conn, kind_of(table), row_id, &space, uid, etag).unwrap();
}

/// Queue the delete of the item `uid` of `space_id`, which was the row
/// `row_id` of `kind` at `etag`, as a test would have it.
#[cfg(any(test, feature = "test-support"))]
pub fn retiring_for_tests(
    conn: &Connection,
    space_id: &str,
    kind: &str,
    uid: &str,
    etag: Option<&str>,
    row_id: Option<&str>,
) {
    conn.execute(
        "INSERT INTO sync_items (space_id, uid, kind, state, etag, row_id)
         VALUES (?1, ?2, ?3, 'retiring', ?4, ?5)",
        params![space_id, uid, kind, etag, row_id],
    )
    .unwrap();
}

/// Forget what this device knew of the account it synced with: every item,
/// the vault's collection, every cursor, every move in progress and every
/// note it saw deleted. Every row goes up as new to whichever account comes
/// next, and so does how long this device kept trash.
pub fn forget_account(conn: &Connection) -> AppResult<()> {
    conn.execute_batch(
        "DELETE FROM sync_items;
         DELETE FROM moves_seen;
         DELETE FROM quarantine;
         DELETE FROM deleted_notes;
         DELETE FROM awaited_assets;
         UPDATE spaces SET stoken = NULL, holds = 0, read_again = 0,
                collection_uid = CASE WHEN kind = 'vault' THEN NULL ELSE collection_uid END;
         UPDATE account SET stoken = NULL;
         UPDATE trash_retention SET pick = COALESCE(pick, days, had), days = NULL, had = NULL,
                read_at = NULL;
         UPDATE notes SET pushed_rev = 0, data_rev = 0, claim = 'home', waited = 0, from_space = NULL,
                from_uid = NULL, awaits_space = NULL, awaits_uid = NULL;
         UPDATE collections SET pushed_rev = 0, claim = 'home', waited = 0, from_space = NULL,
                from_uid = NULL, awaits_space = NULL, awaits_uid = NULL,
                trashed_rev = 0, restored_rev = 0, restored_at = 0;
         UPDATE assets SET pushed_rev = 0;
         UPDATE signatures SET pushed_rev = 0;
         UPDATE favourites SET pushed_rev = 0;",
    )?;
    Ok(())
}
