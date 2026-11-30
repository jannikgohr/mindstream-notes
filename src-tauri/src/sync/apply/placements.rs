//! Applying a pulled placement record: where the account last moved a
//! note or folder to. One row has one record, and the later of two wins,
//! see `mindstream_storage_core::placements`.

use super::*;
use mindstream_storage_core::placements::Placement;

pub(in crate::sync) fn apply_placement(db: &Db, item: &Item) -> AppResult<()> {
    if item.is_deleted() {
        // Only a second item for one row is ever deleted. A record whose
        // item went all the same goes up again.
        return db.with_conn(|c| {
            c.execute(
                "UPDATE placements SET etebase_uid = NULL, etebase_etag = NULL, dirty = 1
                  WHERE etebase_uid = ?1",
                params![item.uid()],
            )?;
            Ok(())
        });
    }
    if item.is_missing_content() {
        return Ok(());
    }
    let raw = item
        .content()
        .map_err(|e| AppError::InvalidArg(format!("placement content: {e}")))?;
    let payload: PlacementPayload = rmp_serde::from_slice(&raw)
        .map_err(|e| AppError::InvalidArg(format!("placement msgpack: {e}")))?;
    let incoming = Placement {
        id: payload.id,
        scope: payload.scope,
        moves: payload.moves,
        moved_at: payload.moved_at,
        nonce: payload.nonce,
        taken_from: Vec::new(),
    };
    db.with_conn(|c| take_placement(c, &incoming, item.uid(), item.etag()))
}

/// Meet the record `incoming`, which is the item `uid`, with the one this
/// device has for the same row. The later one stays.
///
/// A row that is where the record that loses put it may be taken from
/// there by an item of the space that won, see `claim::follow_record`. The
/// device notes that with the record. Only then: a row that is anywhere
/// else was not put there by a move the record knows of.
///
/// Two devices that each wrote a first record for a row made two items,
/// and the one that holds the earlier record is deleted.
pub(in crate::sync) fn take_placement(
    conn: &Connection,
    incoming: &Placement,
    uid: &str,
    etag: &str,
) -> AppResult<()> {
    let home: Option<(Option<String>, &str)> = conn
        .query_row(
            "SELECT share_scope_id, 'notes' FROM notes WHERE id = ?1
             UNION ALL SELECT share_scope_id, 'collections' FROM collections WHERE id = ?1",
            params![incoming.id],
            |r| {
                Ok((
                    r.get(0)?,
                    if r.get::<_, String>(1)? == "notes" {
                        "notes"
                    } else {
                        "collections"
                    },
                ))
            },
        )
        .optional()?;
    // Where an item of the space `stays` names may take the row from, given
    // the record that lost to it, if one did.
    let sources = |stays: &Placement, loses: Option<&Placement>, known: &[Option<String>]| {
        let mut taken_from = known.to_vec();
        if let Some((home, table)) = &home {
            let put_there = loses.is_some_and(|loses| loses.scope == *home)
                || mindstream_storage_core::placements::rides_own_move(
                    conn,
                    table,
                    &incoming.id,
                    home.as_deref(),
                )?;
            if put_there && !taken_from.contains(home) {
                taken_from.push(home.clone());
            }
        }
        taken_from.retain(|scope| *scope != stays.scope);
        if taken_from.iter().any(|scope| !known.contains(scope)) {
            // The item that can take the row now may have been refused and
            // passed already. Asked for once: the same record pulled again
            // changes nothing.
            replay_space(conn, stays.scope.as_deref())?;
        }
        AppResult::Ok(mindstream_storage_core::placements::taken_from_column(
            &taken_from,
        ))
    };

    let Some(local) = mindstream_storage_core::placements::of(conn, &incoming.id)? else {
        let taken_from = sources(incoming, None, &[])?;
        conn.execute(
            "INSERT INTO placements
                (id, share_scope_id, moves, moved_at, nonce, etebase_uid, etebase_etag, dirty,
                 taken_from)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8)",
            params![
                incoming.id,
                incoming.scope,
                incoming.moves,
                incoming.moved_at,
                incoming.nonce,
                uid,
                etag,
                taken_from
            ],
        )?;
        return Ok(());
    };
    let held: Option<String> = conn.query_row(
        "SELECT etebase_uid FROM placements WHERE id = ?1",
        params![incoming.id],
        |r| r.get(0),
    )?;
    let other_item = held.as_deref().filter(|held| *held != uid);
    let retire =
        |uid: &str| mindstream_storage_core::tombstones::queue_tombstone(conn, "placement", uid);
    let ours_stays = local.is_later_than(incoming)
        || (!incoming.is_later_than(&local) && other_item.is_some_and(|held| held < uid));
    let (stays, loses) = if incoming.is_later_than(&local) {
        (incoming, &local)
    } else {
        (&local, incoming)
    };
    let taken_from = sources(stays, Some(loses), &local.taken_from)?;

    if ours_stays {
        match other_item {
            Some(_) => retire(uid)?,
            // Ours has no item yet, or this is an earlier revision of it.
            // It goes up over what the server has.
            None if local.is_later_than(incoming) => {
                conn.execute(
                    "UPDATE placements SET etebase_uid = ?2, etebase_etag = ?3, dirty = 1
                      WHERE id = ?1",
                    params![incoming.id, uid, etag],
                )?;
            }
            None => {}
        }
        conn.execute(
            "UPDATE placements SET taken_from = ?2 WHERE id = ?1",
            params![incoming.id, taken_from],
        )?;
        return Ok(());
    }
    if let Some(held) = other_item {
        retire(held)?;
    }
    conn.execute(
        "UPDATE placements
            SET share_scope_id = ?2, moves = ?3, moved_at = ?4, nonce = ?5,
                etebase_uid = ?6, etebase_etag = ?7, dirty = 0, taken_from = ?8, own = 0
          WHERE id = ?1",
        params![
            incoming.id,
            incoming.scope,
            incoming.moves,
            incoming.moved_at,
            incoming.nonce,
            uid,
            etag,
            taken_from
        ],
    )?;
    Ok(())
}
