//! Applying a pulled signature item. Signatures are user-global, so
//! there is no FK to orphan against — every item either writes a row or
//! is a delete.

use super::*;

/// Apply one pulled signature item to local SQLite. Returns `true` when a
/// row was inserted/updated (so the caller can bump the pulled counter),
/// `false` for deletes and missing-content items. No FK gate — signatures
/// are user-global, so there's nothing to orphan against.
pub(in crate::sync) fn apply_signature(db: &Db, item: &Item) -> AppResult<bool> {
    if item.is_deleted() {
        db.with_conn(|c| {
            if let Some(id) = sync_items::row_of(c, "signature", spaces::VAULT, item.uid())? {
                c.execute("DELETE FROM signatures WHERE id = ?1", params![id])?;
            }
            Ok(())
        })?;
        return Ok(false);
    }
    if item.is_missing_content() {
        return Ok(false);
    }
    let raw = item
        .content()
        .map_err(|e| AppError::InvalidArg(format!("signature content: {e}")))?;
    let payload: SignaturePayload = rmp_serde::from_slice(&raw)
        .map_err(|e| AppError::InvalidArg(format!("signature msgpack: {e}")))?;
    db.with_conn_mut(|c| apply_signature_payload(c, &payload, item.uid(), item.etag()))
}

/// Write a pulled signature. One whose item this device queued for deletion
/// stays deleted: the delete goes up with the next push.
pub(in crate::sync) fn apply_signature_payload(
    c: &mut Connection,
    payload: &SignaturePayload,
    uid: &str,
    etag: &str,
) -> AppResult<bool> {
    let now = mindstream_storage_core::time::now_ms();
    let created = wire_time(payload.created).unwrap_or(now);
    let modified = wire_time(payload.modified).unwrap_or(now);
    let tx = c.transaction()?;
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
            &format!("UPDATE signatures SET data = ?1, modified = ?2, {SYNCED} WHERE id = ?3"),
            params![payload.data, modified, payload.id],
        )?;
    } else {
        tx.execute(
            "INSERT INTO signatures(id, data, created, modified, rev, pushed_rev)
             VALUES (?1, ?2, ?3, ?4, 1, 1)",
            params![payload.id, payload.data, created, modified],
        )?;
    }
    sync_items::set_live(&tx, "signature", &payload.id, spaces::VAULT, uid, etag)?;
    tx.commit()?;
    Ok(true)
}
