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
        moved_at: payload.moved_at,
        carried_at: payload.carried_at,
        depth: payload.depth,
        gen: payload.gen,
        nonce: payload.nonce,
        deleted: payload.deleted,
        taken_from: Vec::new(),
        lost: Vec::new(),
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
    let row: Option<(Option<String>, bool, bool)> = conn
        .query_row(
            "SELECT share_scope_id, etebase_uid IS NULL AND released = 0, dirty
               FROM notes WHERE id = ?1
             UNION ALL
             SELECT share_scope_id, etebase_uid IS NULL AND released = 0, dirty
               FROM collections WHERE id = ?1",
            params![incoming.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    // Where the row is, whether it was put there and has not gone up (not
    // one its space let go, which had an item), and whether it holds
    // changes that have not.
    let unsent = row.as_ref().is_some_and(|(_, unsent, _)| *unsent);
    let changed = row.as_ref().is_some_and(|(.., changed)| *changed);
    let home = row.map(|(home, ..)| home);
    // Where an item of the space `stays` names may take the row from, given
    // the record that lost to it, if one did.
    let sources = |stays: &Placement, loses: Option<&Placement>, known: &[Option<String>]| {
        let mut taken_from = known.to_vec();
        if let Some(home) = &home {
            let put_there = loses.is_some_and(|loses| loses.scope == *home);
            if put_there && !taken_from.contains(home) {
                taken_from.push(home.clone());
            }
        }
        taken_from.retain(|scope| *scope != stays.scope);
        let moved_on = loses.is_some_and(|loses| loses.scope != stays.scope);
        if !taken_from.is_empty()
            && (moved_on || taken_from.iter().any(|scope| !known.contains(scope)))
        {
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
                (id, share_scope_id, moved_at, nonce, etebase_uid, etebase_etag, dirty,
                 taken_from, carried_at, depth, gen, seen_gen, deleted)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8, ?9, ?10, ?10, ?11)",
            params![
                incoming.id,
                incoming.scope,
                incoming.moved_at,
                incoming.nonce,
                uid,
                etag,
                taken_from,
                incoming.carried_at,
                incoming.depth,
                incoming.gen,
                incoming.deleted
            ],
        )?;
        return Ok(());
    };
    let (held, held_etag, strays): (Option<String>, Option<String>, String) = conn.query_row(
        "SELECT etebase_uid, etebase_etag, strays FROM placements WHERE id = ?1",
        params![incoming.id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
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
    // What the server is known to have for the move that stays, and the
    // spaces that lost to it.
    let (seen_before, mut lost): (i64, Vec<Option<String>>) = (
        conn.query_row(
            "SELECT seen_gen FROM placements WHERE id = ?1",
            params![incoming.id],
            |r| r.get(0),
        )?,
        local.lost.clone(),
    );
    let seen_gen = match (
        local.moved_at == stays.moved_at,
        incoming.moved_at == stays.moved_at,
    ) {
        (true, true) => seen_before.max(incoming.gen),
        (true, false) => seen_before,
        (false, _) => incoming.gen,
    };
    if loses.scope != stays.scope && !lost.contains(&loses.scope) {
        lost.push(loses.scope.clone());
    }
    lost.retain(|scope| *scope != stays.scope);
    let lost = mindstream_storage_core::placements::taken_from_column(&lost);
    // A delete that wins: where a move it did not know of left the row,
    // see `claim::drop_rows_deleted_elsewhere`. The record this device held
    // did not know if it put the row somewhere it has not gone up from.
    // One from the server did not if it is not the revision last seen
    // here. Any other record that loses is where the row was before, and
    // was deleted from. Nothing is taken from anywhere for a delete.
    let mut strays: Vec<Option<String>> = serde_json::from_str(&strays).unwrap_or_default();
    let unknown = if incoming.is_later_than(&local) {
        // Or a carry that has an item of its own: whoever wrote the
        // delete had not seen it, or would have written to that item. Not
        // with changes here that have not gone up: those win over a delete.
        home.as_ref() == Some(&loses.scope)
            && (unsent || (other_item.is_some() && local.gen > 0 && !changed))
    } else {
        held.as_deref() != Some(uid) || held_etag.as_deref() != Some(etag)
    };
    if !stays.deleted {
        strays.clear();
    } else if unknown
        && !loses.deleted
        && loses.scope != stays.scope
        && !strays.contains(&loses.scope)
    {
        strays.push(loses.scope.clone());
    }
    let strays = mindstream_storage_core::placements::taken_from_column(&strays);
    let taken_from = if stays.deleted {
        "[]".to_string()
    } else {
        taken_from
    };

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
            "UPDATE placements SET taken_from = ?2, seen_gen = ?3, lost = ?4, strays = ?5
              WHERE id = ?1",
            params![incoming.id, taken_from, seen_gen, lost, strays],
        )?;
        return Ok(());
    }
    if let Some(held) = other_item {
        retire(held)?;
    }
    conn.execute(
        "UPDATE placements
            SET share_scope_id = ?2, moved_at = ?3, nonce = ?4,
                etebase_uid = ?5, etebase_etag = ?6, dirty = 0, taken_from = ?7,
                carried_at = ?8, depth = ?9, gen = ?10, seen_gen = ?11, lost = ?12,
                deleted = ?13, strays = ?14
          WHERE id = ?1",
        params![
            incoming.id,
            incoming.scope,
            incoming.moved_at,
            incoming.nonce,
            uid,
            etag,
            taken_from,
            incoming.carried_at,
            incoming.depth,
            incoming.gen,
            seen_gen,
            lost,
            incoming.deleted,
            strays
        ],
    )?;
    Ok(())
}
