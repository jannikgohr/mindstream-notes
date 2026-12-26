//! Applying a pulled signature item. Signatures are user-global, so
//! there is no FK to orphan against — every item either writes a row or
//! is a delete.

use super::*;

/// The signature item `uid` was deleted on the server.
pub(in crate::sync) fn delete_signature(c: &Connection, uid: &str) -> AppResult<()> {
    if let Some(id) = sync_items::row_of(c, "signature", spaces::VAULT, uid)? {
        c.execute("DELETE FROM signatures WHERE id = ?1", params![id])?;
    }
    Ok(())
}

/// Write a pulled signature. One whose item this device queued for deletion
/// stays deleted: the delete goes up with the next push.
pub(in crate::sync) fn apply_signature_payload(
    c: &Connection,
    payload: &SignaturePayload,
    uid: &str,
    etag: &str,
) -> AppResult<bool> {
    let now = mindstream_storage_core::time::now_ms();
    let created = wire_time(payload.created).unwrap_or(now);
    let modified = wire_time(payload.modified).unwrap_or(now);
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
        let exists = tx
            .query_row(
                "SELECT 1 FROM signatures WHERE id = ?1",
                params![payload.id],
                |_| Ok(true),
            )
            .optional()?
            .is_some();
        if exists {
            // Geometry blob, not a CRDT — last-write-wins on the remote copy.
            tx.execute(
                &format!(
                    "UPDATE signatures SET data = ?1, modified = ?2, unknown_fields = ?4, {SYNCED}
                  WHERE id = ?3"
                ),
                params![payload.data, modified, payload.id, unknown],
            )?;
        } else {
            tx.execute(
            "INSERT INTO signatures(id, data, created, modified, rev, pushed_rev, unknown_fields)
             VALUES (?1, ?2, ?3, ?4, 1, 1, ?5)",
            params![payload.id, payload.data, created, modified, unknown],
        )?;
        }
        sync_items::set_live(tx, "signature", &payload.id, spaces::VAULT, uid, etag)?;
        Ok(true)
    })
}
