//! Applying a pulled favourite. A favourite names a note by id and may
//! arrive before the note does, or for a note this device never gets, so it
//! is written whatever notes are here.

use super::*;

/// The favourite item `uid` was deleted on the server: the note was unmarked.
pub(in crate::sync) fn delete_favourite(c: &Connection, uid: &str) -> AppResult<()> {
    if let Some(id) = sync_items::row_of(c, "favourite", spaces::VAULT, uid)? {
        c.execute("DELETE FROM favourites WHERE id = ?1", params![id])?;
    }
    Ok(())
}

/// Write a pulled favourite. One whose item this device queued for deletion
/// stays unmarked: the delete goes up with the next push.
pub(in crate::sync) fn apply_favourite_payload(
    c: &Connection,
    payload: &FavouritePayload,
    uid: &str,
    etag: &str,
) -> AppResult<bool> {
    let created = wire_time(payload.created).unwrap_or_else(mindstream_storage_core::time::now_ms);
    let unknown = unknown_column(&payload.unknown)?;
    in_transaction(c, |tx| {
        let retiring: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_items
          WHERE space_id = 'vault' AND uid = ?1 AND state = 'retiring')",
            params![uid],
            |r| r.get(0),
        )?;
        if retiring {
            return Ok(false);
        }
        tx.execute(
            &format!(
                "INSERT INTO favourites(id, created, rev, pushed_rev, unknown_fields)
             VALUES (?1, ?2, 1, 1, ?3)
             ON CONFLICT(id) DO UPDATE SET
                 created = excluded.created, unknown_fields = excluded.unknown_fields, {SYNCED}"
            ),
            params![payload.id, created, unknown],
        )?;
        sync_items::set_live(tx, "favourite", &payload.id, spaces::VAULT, uid, etag)?;
        Ok(true)
    })
}
