//! Applying a pulled drawing-asset item.
//!
//! An asset row carries an FK to its owning note, so an asset that
//! arrives before its note is reported as orphaned rather than dropped —
//! the caller then leaves the stoken where it is and retries next sync.

use super::*;

pub(in crate::sync) enum ApplyAssetOutcome {
    /// Row was written (insert or update). Carries the asset id so the
    /// caller can emit a `sync-completed` event listing what changed —
    /// open editors evict their cached blob URL and re-resolve so
    /// freshly-arrived bytes paint on the open canvas / image instead
    /// of staying broken until the user reopens the note.
    Applied(String),
    /// Asset references a note we don't have yet — keep the stoken at
    /// its previous value so the next sync retries.
    Orphaned,
    /// Delete tombstone or missing-content item — nothing to do, but no
    /// reason to pin the stoken.
    Skipped,
}

/// Apply a decoded asset payload to local SQLite. Split out from `apply_asset`
/// so reference reconciliation can be tested without constructing an Etebase
/// item.
pub(in crate::sync) fn apply_asset_payload(
    db: &Db,
    payload: &AssetPayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
) -> AppResult<ApplyAssetOutcome> {
    let space = spaces::id(scope);
    let content_hash = crate::assets::content_hash(&payload.bytes);
    let now = mindstream_storage_core::time::now_ms();
    let created = wire_time(payload.created).unwrap_or(now);
    let modified = wire_time(payload.modified).unwrap_or(now);

    db.with_conn_mut(|c| {
        let tx = c.transaction()?;

        // An item queued for deletion here is retired, as for a folder. Its
        // row waits to go up as a new item, and must not go back under this
        // one and lose its place in the next push.
        let retired: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_items
              WHERE kind = 'asset' AND uid = ?1 AND space_id = ?2 AND state = 'retiring')",
            params![uid, space],
            |r| r.get(0),
        )?;
        let owner = if retired {
            match came_back(&tx, payload, uid, scope)? {
                Some(owner) => owner,
                None => return Ok(ApplyAssetOutcome::Skipped),
            }
        } else {
            payload.owning_note_id.clone()
        };

        // FK gate: skip orphan assets rather than aborting the whole
        // pull. A pull applies every note it brings before any asset,
        // so an asset that gets here without its note belongs to a note
        // this device is not getting.
        //
        // The note has to be in the asset's own space. An attachment lives
        // where its note does, and an asset that names a note elsewhere is
        // somebody attaching things to a note that is not theirs. Unless
        // this device moved the note out of this space and it shows it: it
        // was added before the move was seen, and follows the note. Not
        // into a folder this account can only read, as with a move.
        let home: Option<(String, bool)> = tx
            .query_row(
                &format!(
                    "SELECT space_id, {} FROM notes n WHERE id = ?1",
                    mindstream_storage_core::spaces::read_only_sql("n.space_id")
                ),
                params![owner],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let follows = match &home {
            Some((home, _)) if home == space => false,
            Some((_, false)) => {
                left_space(&tx, &owner, scope)?
                    && crate::assets::shown_by(&tx, &owner)?.contains(&payload.id)
            }
            _ => false,
        };
        if home.as_ref().map(|(home, _)| home.as_str()) != Some(space) && !follows {
            log::debug!(
                "[sync] asset {} references missing note {}; deferring",
                payload.id,
                owner
            );
            tx.commit()?;
            return Ok(ApplyAssetOutcome::Orphaned);
        }

        // Two devices that each took the attachment into this space put up
        // an item each. Every device keeps the smaller uid and deletes the
        // other, so all of them end with the same one.
        let other: Option<(String, String)> = tx
            .query_row(
                "SELECT uid, etag FROM sync_items
                  WHERE kind = 'asset' AND row_id = ?1 AND space_id = ?2 AND state = 'live'
                    AND uid != ?3",
                params![payload.id, space, uid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((other, other_etag)) = &other {
            let (keep, lose, lose_etag) = if other.as_str() < uid {
                (other.as_str(), uid, etag)
            } else {
                (uid, other.as_str(), other_etag.as_str())
            };
            log::info!(
                "[sync] attachment {} has two items in its space; keeping {keep}",
                payload.id
            );
            tx.execute(
                "INSERT INTO sync_items (space_id, uid, kind, state, row_id, etag)
                 VALUES (?1, ?2, 'asset', 'retiring', ?3, ?4)
                 ON CONFLICT (space_id, uid) DO UPDATE SET
                    state = 'retiring', row_id = excluded.row_id, etag = excluded.etag",
                params![space, lose, payload.id, lose_etag],
            )?;
            if keep != uid {
                tx.commit()?;
                return Ok(ApplyAssetOutcome::Skipped);
            }
        }

        let exists = tx
            .query_row(
                "SELECT 1 FROM assets WHERE space_id = ?1 AND id = ?2",
                params![space, payload.id],
                |_| Ok(true),
            )
            .optional()?
            .is_some();

        if exists {
            // Asset rows are big blobs, not CRDTs — no merge to do.
            // Last-write-wins: take the remote bytes verbatim, and the row
            // is what the server has.
            tx.execute(
                &format!(
                    "UPDATE assets
                     SET owning_note_id = ?1, mime_type = ?2, bytes = ?3,
                         size = ?4, modified = ?5, {SYNCED}, content_hash = ?7,
                         unknown_fields = ?9
                     WHERE space_id = ?6 AND id = ?8"
                ),
                params![
                    owner,
                    payload.mime_type,
                    payload.bytes,
                    payload.size,
                    modified,
                    space,
                    content_hash,
                    payload.id,
                    unknown_column(&payload.unknown)?,
                ],
            )?;
        } else {
            tx.execute(
                "INSERT INTO assets(id, owning_note_id, mime_type, bytes,
                                    size, created, modified, rev, pushed_rev,
                                    space_id, content_hash, unknown_fields)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, 1, ?8, ?9, ?10)",
                params![
                    payload.id,
                    owner,
                    payload.mime_type,
                    payload.bytes,
                    payload.size,
                    created,
                    modified,
                    space,
                    content_hash,
                    unknown_column(&payload.unknown)?,
                ],
            )?;
        }
        if owner != payload.owning_note_id {
            // A device without the note it names would pass it over.
            tx.execute(
                "UPDATE assets SET rev = rev + 1 WHERE space_id = ?1 AND id = ?2",
                params![space, payload.id],
            )?;
        }
        sync_items::set_live(&tx, "asset", &payload.id, space, uid, etag)?;
        // Asset lifetime is driven by asset_refs, so a freshly pulled blob
        // needs a row or the next sweep would treat it as unreferenced and
        // delete what we just downloaded. The payload's owning note is
        // confirmed to exist by the FK gate above.
        crate::assets::add_ref(&tx, &payload.id, &owner)?;

        // Notes and assets live in separate remote collections. Notes are
        // normally pulled first, so every already-present body that names this
        // asset must gain its reference now. The LIKE probe avoids parsing
        // every note for every blob; register_body_refs performs the exact
        // parse and harmlessly rejects false candidates. A drawing, ink or PDF
        // names it in its state, which the probe cannot see.
        let candidate_notes = {
            let pattern = format!("%{}%", payload.id);
            let mut stmt = tx.prepare(
                "SELECT id, body FROM notes
                 WHERE (body LIKE ?1 OR note_kind IN ('ink', 'pdf', 'freeform')) AND space_id = ?2",
            )?;
            let rows = stmt.query_map(params![pattern, space], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (note_id, body) in candidate_notes {
            crate::assets::register_body_refs(&tx, &note_id, &body)?;
        }
        if follows {
            mindstream_storage_core::sharing::bring_shown_asset(&tx, &owner, space, &payload.id)?;
        }
        tx.commit()?;
        Ok(ApplyAssetOutcome::Applied(payload.id.clone()))
    })
}

/// Whether the attachment, whose item `uid` this device was to delete, went
/// with a note that was deleted here and is back since (`restored`). The
/// delete is dropped then. Returns the note it belongs to now: the one it
/// names, or one that shows it if that is not here.
fn came_back(
    conn: &Connection,
    payload: &AssetPayload,
    uid: &str,
    scope: Option<&str>,
) -> AppResult<Option<String>> {
    let space = spaces::id(scope);
    let Some(shows) = crate::assets::live_note_referencing_asset(conn, &payload.id, scope)? else {
        return Ok(None);
    };
    let home = crate::assets::note_space(conn, &payload.owning_note_id)?;
    let owner = if home.as_deref() == Some(space) {
        payload.owning_note_id.clone()
    } else {
        shows
    };
    // With an item or a row of its own left, it is another one's double.
    let dropped = conn.execute(
        "DELETE FROM sync_items
          WHERE kind = 'asset' AND uid = ?1 AND space_id = ?2 AND row_id = ?3
            AND NOT EXISTS(SELECT 1 FROM sync_items
                            WHERE kind = 'asset' AND row_id = ?3 AND space_id = ?2
                              AND state = 'live')
            AND NOT EXISTS(SELECT 1 FROM assets WHERE space_id = ?2 AND id = ?3)",
        params![uid, space, payload.id],
    )?;
    Ok((dropped > 0).then_some(owner))
}

/// Whether this device moved the note `id` out of the space `scope` and its
/// delete there waits to go up. The item of the note's new space cannot
/// vouch for it: whoever writes there names where it came from.
fn left_space(conn: &Connection, id: &str, scope: Option<&str>) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_items
                        WHERE kind = 'note' AND row_id = ?1 AND space_id = ?2
                          AND state = 'retiring' AND deleted_at IS NULL)",
        params![id, spaces::id(scope)],
        |r| r.get(0),
    )?)
}
