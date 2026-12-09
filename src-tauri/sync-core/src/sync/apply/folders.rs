//! Applying a pulled folder item, plus the parent re-linking pass.
//!
//! Folder placement is last-write-wins on `modified`, with the local row
//! winning while it has changes to push. Parents that haven't been pulled yet are
//! left NULL and stitched back up by [`repair_folder_parents`] once the
//! whole batch has landed.

use super::*;
use mindstream_storage_core::moves::{read_key, MoveKey, KEY_COLUMNS};
use mindstream_storage_core::old_vault;

/// Apply a decoded folder payload if its space may write the row it names,
/// see [`crate::sync::claim`].
pub(in crate::sync) fn claim_folder(
    db: &Db,
    payload: FolderPayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_local_edits: bool,
) -> AppResult<Pulled<Option<FolderPayload>>> {
    claim_folder_in(db, payload, uid, etag, scope, None, preserve_local_edits)
}

/// The top folder of the share a pull brings, from its manifest, and
/// whether the share is this account's own (`scopes::owned_by`).
#[derive(Debug, Clone, Copy)]
pub(in crate::sync) struct ShareTop<'a> {
    pub(in crate::sync) id: &'a str,
    pub(in crate::sync) owned: bool,
}

/// [`claim_folder`] for a pull that knows the top folder `root` of the
/// share it pulls, before that folder is marked as its top.
pub(in crate::sync) fn claim_folder_in(
    db: &Db,
    payload: FolderPayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    root: Option<ShareTop<'_>>,
    preserve_local_edits: bool,
) -> AppResult<Pulled<Option<FolderPayload>>> {
    // Decided and written in one transaction: a move made here in between
    // would be written over by a decision that no longer holds.
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        let claim = may_write(
            &tx,
            "collections",
            &payload.id,
            uid,
            scope,
            payload.came_from.as_ref(),
            &payload.order,
            payload.modified,
            etag,
        )?;
        let claim = match claim {
            Claim::Reshared
                if !take_reshared(
                    &tx,
                    "collections",
                    &payload.id,
                    payload.parent_folder_id.as_deref(),
                    scope,
                )? =>
            {
                Claim::Refuse
            }
            claim => claim,
        };
        let pulled = match claim {
            Claim::Refuse => Pulled::Refused,
            // The move that left it stands. A folder has nothing to merge
            // but the fields this version does not know, which go with a
            // move and not with a delete for good.
            Claim::Retired => {
                tx.execute(
                    "UPDATE collections SET unknown_fields = ?3
                      WHERE id = ?2
                        AND EXISTS(SELECT 1 FROM sync_items
                                    WHERE kind = 'folder' AND uid = ?1 AND space_id = ?4
                                      AND row_id = ?2 AND state = 'retiring'
                                      AND deleted_at IS NULL)",
                    params![
                        uid,
                        payload.id,
                        unknown_column(&payload.unknown)?,
                        spaces::id(scope)
                    ],
                )?;
                tx.execute(
                    "UPDATE sync_items SET etag = ?3
                      WHERE kind = 'folder' AND uid = ?1 AND space_id = ?2
                        AND row_id = ?4 AND state = 'retiring'",
                    params![uid, spaces::id(scope), etag, payload.id],
                )?;
                Pulled::Done(None)
            }
            Claim::Write | Claim::Take | Claim::Reshared => {
                let id = payload.id.clone();
                let came_from = payload.came_from.clone();
                let reshared = claim == Claim::Reshared;
                let applied = apply_folder_at(
                    &tx,
                    payload,
                    uid,
                    etag,
                    scope,
                    root,
                    preserve_local_edits,
                    reshared,
                )?;
                arrived(&tx, "collections", &id, came_from.as_ref())?;
                Pulled::Done(applied)
            }
        };
        tx.commit()?;
        Ok(pulled)
    })
}

/// Apply a decoded folder payload without asking `may_write`, for tests of
/// the local-vs-remote metadata rules.
#[cfg(test)]
pub(in crate::sync) fn apply_folder_payload(
    db: &Db,
    payload: FolderPayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_local_edits: bool,
) -> AppResult<Option<FolderPayload>> {
    // One transaction, so a rename, move or delete made here cannot land
    // between reading the row and writing over it.
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        let applied = apply_folder_at(
            &tx,
            payload,
            uid,
            etag,
            scope,
            None,
            preserve_local_edits,
            false,
        )?;
        tx.commit()?;
        Ok(applied)
    })
}

#[allow(clippy::too_many_arguments)]
fn apply_folder_at(
    c: &Connection,
    payload: FolderPayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    root: Option<ShareTop<'_>>,
    preserve_local_edits: bool,
    reshared: bool,
) -> AppResult<Option<FolderPayload>> {
    let space = spaces::id(scope);
    // Whether the folder is the top of its share, and if so whether the
    // share is this account's own. Only the owner's devices keep a top
    // folder in a folder outside the share (`scopes::mark_top`).
    let top_owned: Option<bool> = match root {
        Some(top) if top.id == payload.id => Some(top.owned),
        _ => c
            .query_row(
                "SELECT s.shared_by_me FROM collections c JOIN spaces s ON s.id = c.space_id
                  WHERE c.id = ?1 AND c.space_id = ?2 AND c.anchor = 1",
                params![payload.id, space],
                |r| r.get(0),
            )
            .optional()?,
    };
    let now = mindstream_storage_core::time::now_ms();
    // The pulled revision's, whichever side's metadata stays.
    let unknown = unknown_column(&payload.unknown)?;

    // Folder metadata (parent / name / position / trash) is last-write-wins, not a
    // CRDT. When the local row has unpushed edits, a pull must NOT
    // overwrite that metadata with the remote's older copy — otherwise an
    // offline rename / move / reorder silently reverts. Mirrors the note
    // metadata-preservation path in `apply_note_payload`.
    type Existing = (bool, i64, i64, Option<String>, MoveKey);
    let existing: Option<(Existing, String, old_vault::Place)> = c
        .query_row(
            &format!(
                "SELECT rev > pushed_rev, created, modified, space_id, {KEY_COLUMNS},
                        name, parent_collection_id, position, trashed_at
                   FROM collections WHERE id = ?1"
            ),
            params![payload.id],
            |r| {
                Ok((
                    (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, read_key(r, 4)?),
                    r.get(8)?,
                    old_vault::Place {
                        parent: r.get(9)?,
                        position: r.get(10)?,
                        trashed_at: r.get(11)?,
                    },
                ))
            },
        )
        .optional()?;
    let (existing, local_version) = match existing {
        Some((row, name, place)) => (Some(row), Some((name, place))),
        None => (None, None),
    };
    // A row another space takes over lands where that space has it, as a
    // note does (`apply_note_payload`). Its old parent belongs to the space
    // it left. A name changed here is still kept.
    let changes_space = existing
        .as_ref()
        .is_some_and(|(_, _, _, local_space, _)| local_space.as_deref() != Some(space));
    // A copy the 0.4 import made takes the shared folder's name and place,
    // see `Claim::Reshared`.
    let unsent_here = preserve_local_edits && !reshared && matches!(existing, Some((true, ..)));
    // 0.5.x only, goes with the 0.4 import, as for notes (`apply_at`).
    let imported_unmet =
        unsent_here && mindstream_storage_core::old_vault::unmet(c, "folder", &payload.id)?;
    let server_later = imported_unmet
        && existing.as_ref().is_some_and(|(_, _, modified, ..)| {
            wire_time(payload.modified).is_some_and(|remote| remote > *modified)
        });
    let moved_here_later = existing
        .as_ref()
        .is_some_and(|(.., order)| order.is_later_than(&payload.order));
    let keep_local_meta = unsent_here && !(server_later && !moved_here_later);
    // What stays of this device's name and place, judged by what each side
    // changed since the import, as for notes (`apply_at`).
    let kept = match (&existing, local_version) {
        (Some((.., modified, _, order)), Some((name, place))) if imported_unmet => {
            old_vault::baseline(c, "folder", &payload.id)?.map(|base| {
                old_vault::kept_at_meeting(
                    &base,
                    &old_vault::Version {
                        name: &name,
                        place,
                        modified: *modified,
                        order: *order,
                    },
                    &old_vault::Version {
                        name: &payload.name,
                        place: old_vault::Place {
                            parent: payload.parent_folder_id.clone(),
                            position: payload.position,
                            trashed_at: payload.trashed_at,
                        },
                        modified: payload.modified,
                        order: payload.order,
                    },
                )
            })
        }
        _ => None,
    };
    let remote_created = wire_time(payload.created).unwrap_or(now);
    let remote_modified = wire_time(payload.modified).unwrap_or_else(|| {
        existing
            .as_ref()
            .map_or(now, |(_, _, modified, ..)| *modified)
    });
    // A time that cannot stand in a row still says the folder is trashed.
    let remote_trashed_at = payload.trashed_at.map(|at| wire_time(at).unwrap_or(now));
    // Where the row is is a move of it, and the later move stands even over
    // unsent changes here.
    let moved_later = existing
        .as_ref()
        .is_some_and(|(.., local)| payload.order.is_later_than(local));
    let (take_name, take_place, keep_local_meta) = match kept {
        Some(kept) => (!kept.name, !kept.place, kept.any()),
        None => (server_later, moved_later, keep_local_meta),
    };
    // The later of the two orders, unless the row changes space: then the
    // item's move is the one that stands.
    let order = match &existing {
        Some((.., local)) if !changes_space && preserve_local_edits => local.max(payload.order),
        _ => payload.order,
    };

    'write: {
        // A subfolder can arrive before its parent in the same pull:
        // `repair_folder_parents` links it once the parent is there.
        let resolved_parent = match top_owned {
            Some(false) => None,
            owned => resolve_parent_id(
                c,
                payload.parent_folder_id.as_deref(),
                space,
                owned.is_some(),
            )?,
        };
        match existing {
            Some(_) if keep_local_meta => {
                // Keep the local metadata; only (re)stamp the server identity
                // and scope, keeping it unsent so the next push reconciles. This
                // is what makes an offline rename survive a re-home: the row is
                // reclaimed into its scope without losing the local name.
                // An imported row keeps what it changed since the import and
                // takes the rest from the server. Both sides' changes make it
                // the later version.
                c.execute(
                    "UPDATE collections
                     SET rev = rev + 1, space_id = ?1,
                         name = CASE WHEN ?12 THEN ?13 ELSE name END,
                         created = CASE WHEN ?12 THEN ?14 ELSE created END,
                         modified = CASE WHEN ?17 THEN MAX(modified, ?15)
                                         WHEN ?12 THEN ?15 ELSE modified END,
                         anchor = CASE WHEN ?3 THEN 0 ELSE anchor END,
                         parent_collection_id =
                             CASE WHEN ?3 OR ?10 THEN ?4 ELSE parent_collection_id END,
                         position = CASE WHEN ?3 OR ?10 THEN ?16 ELSE position END,
                         trashed_at = CASE WHEN ?3 OR ?10 THEN ?5 ELSE trashed_at END,
                         moved_at = ?6, carry_gen = ?7, carry_depth = ?8, carried_at = ?9,
                         unknown_fields = ?11
                     WHERE id = ?2",
                    params![
                        space,
                        payload.id,
                        changes_space,
                        resolved_parent,
                        remote_trashed_at,
                        order.moved_at,
                        order.carry_gen,
                        order.carry_depth,
                        order.carried_at,
                        take_place,
                        unknown,
                        take_name,
                        payload.name,
                        remote_created,
                        remote_modified,
                        payload.position,
                        kept.is_some(),
                    ],
                )?;
                if imported_unmet && holds_nothing_new(c, &payload, space)? {
                    c.execute(
                        "UPDATE collections SET pushed_rev = rev WHERE id = ?1",
                        params![payload.id],
                    )?;
                }
            }
            Some(_) => {
                c.execute(
                    &format!(
                        "UPDATE collections
                         SET parent_collection_id = ?1, name = ?2, position = ?3,
                             created = ?4, modified = ?5, {SYNCED}, space_id = ?6,
                             anchor = CASE WHEN ?13 THEN 0 ELSE anchor END,
                             trashed_at = ?8, moved_at = ?9, carry_gen = ?10,
                             carry_depth = ?11, carried_at = ?12, unknown_fields = ?14
                         WHERE id = ?7"
                    ),
                    params![
                        resolved_parent,
                        payload.name,
                        payload.position,
                        remote_created,
                        remote_modified,
                        space,
                        payload.id,
                        remote_trashed_at,
                        order.moved_at,
                        order.carry_gen,
                        order.carry_depth,
                        order.carried_at,
                        changes_space,
                        unknown,
                    ],
                )?;
            }
            None => {
                c.execute(
                    "INSERT INTO collections (id, parent_collection_id, name, position,
                                               created, modified, rev, pushed_rev,
                                               space_id, trashed_at, moved_at, carry_gen,
                                               carry_depth, carried_at, unknown_fields)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, 1, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        payload.id,
                        resolved_parent,
                        payload.name,
                        payload.position,
                        remote_created,
                        remote_modified,
                        space,
                        remote_trashed_at,
                        order.moved_at,
                        order.carry_gen,
                        order.carry_depth,
                        order.carried_at,
                        unknown,
                    ],
                )?;
            }
        }
        sync_items::set_live(c, "folder", &payload.id, space, uid, etag)?;
        // Marked here, not only once the share's pull is over: a top folder
        // left unmarked would be carried into the space of its parent.
        if scope.is_some() && root.is_some_and(|top| top.id == payload.id) {
            c.execute(
                "UPDATE collections SET anchor = 1
                  WHERE id = ?1 AND space_id = ?2
                    AND NOT EXISTS(SELECT 1 FROM collections a
                                    WHERE a.space_id = ?2 AND a.anchor = 1)",
                params![payload.id, space],
            )?;
        }
        // A copy the 0.4 import made is not carried: what the shared folder
        // has comes by its own items, and the rest stays in the vault
        // (`old_vault::settle_share`).
        if changes_space && !reshared {
            let left = existing
                .as_ref()
                .and_then(|(_, _, _, left, _)| left.clone());
            // What was made in the folder and never went up has no item to
            // follow it with: subfolders, the notes in them and in the
            // folder itself, and their attachments. It goes where the
            // folder went, as carried by it. So does what this device moved
            // into it and has not sent yet. Not a row in the trash: being
            // trashed beats the carry.
            const UNPUSHED: &str = "WITH RECURSIVE moved(id, depth) AS (
                    SELECT ?2, 0
                    UNION ALL
                    SELECT c.id, m.depth + 1
                      FROM collections c JOIN moved m ON c.parent_collection_id = m.id
                     WHERE NOT EXISTS(SELECT 1 FROM sync_items s
                                       WHERE s.kind = 'folder' AND s.row_id = c.id
                                         AND s.state = 'live')
                       AND c.claim = 'home' AND c.trashed_at IS NULL
                       AND c.space_id = ?3
                ), unsent(id, depth) AS (
                    SELECT n.id, m.depth + 1
                      FROM notes n JOIN moved m ON m.id = n.parent_collection_id
                     WHERE NOT EXISTS(SELECT 1 FROM sync_items s
                                       WHERE s.kind = 'note' AND s.row_id = n.id
                                         AND s.state = 'live')
                       AND n.claim = 'home' AND n.trashed_at IS NULL
                       AND n.space_id = ?3
                )";
            let moved = params![space, payload.id, left];
            let rows = |sql: &str| -> AppResult<Vec<(String, i64)>> {
                let mut stmt = c.prepare(&format!("{UNPUSHED} SELECT id, depth FROM {sql}"))?;
                let rows = stmt.query_map(moved, |r| Ok((r.get(0)?, r.get(1)?)))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            };
            let notes = rows("unsent")?;
            let folders = rows("moved WHERE id != ?2")?;
            if !preserve_local_edits {
                // A folder this account can only read would drop them. They
                // were never sent, and stay in their own space.
                for (id, _) in &notes {
                    stay_behind(c, id)?;
                }
                break 'write;
            }
            let moving: Vec<String> = notes.iter().map(|(id, _)| id.clone()).collect();
            mindstream_storage_core::sharing::rehome_assets_for_notes(c, &moving, scope, true)?;
            for (table, rows) in [("notes", &notes), ("collections", &folders)] {
                for (id, depth) in rows {
                    mindstream_storage_core::moves::carried_row(c, table, id, *depth)?;
                    c.execute(
                        &format!("UPDATE {table} SET space_id = ?2, rev = rev + 1 WHERE id = ?1"),
                        params![id, space],
                    )?;
                }
            }
            for (table, kind) in [("collections", "folder"), ("notes", "note")] {
                mindstream_storage_core::sharing::take_back_left_items(c, table, kind)?;
            }
        }
    }

    // When we preserved local metadata, the local parent is authoritative —
    // return None so `repair_folder_parents` won't reattach it from the remote
    // payload (a folder moved to root offline must stay at root).
    if keep_local_meta && !changes_space && !moved_later {
        Ok(None)
    } else {
        Ok(Some(payload))
    }
}

/// Whether the folder's row, as the pull of `payload` left it, would push
/// nothing the item lacks.
fn holds_nothing_new(c: &Connection, payload: &FolderPayload, space: &str) -> AppResult<bool> {
    type Row = (
        Option<String>,
        Option<String>,
        String,
        i64,
        (i64, i64, Option<i64>),
        MoveKey,
    );
    let row: Row = c.query_row(
        &format!(
            "SELECT space_id, parent_collection_id, name, position,
                    created, modified, trashed_at, {KEY_COLUMNS}
               FROM collections WHERE id = ?1"
        ),
        params![payload.id],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                (r.get(4)?, r.get(5)?, r.get(6)?),
                read_key(r, 7)?,
            ))
        },
    )?;
    Ok(row
        == (
            Some(space.to_string()),
            payload.parent_folder_id.clone(),
            payload.name.clone(),
            payload.position,
            (payload.created, payload.modified, payload.trashed_at),
            payload.order,
        ))
}

/// The folder a pulled row of the space `space` goes into: `parent`, when
/// this device has that folder in the same space. A parent that is not
/// there yet, or not at all, is `None`, and so is one in another space: a
/// pulled item says what is in its own space and nothing else, or a member
/// of a share could file rows into a folder of the vault and have
/// `follow_parent_space` take them there. Such a row stays in its space,
/// at the top of it.
///
/// Two exceptions. The top folder of a share (`top_of_share`) sits in a
/// folder of another space, where its owner filed it. And a folder this
/// device moved out of `space` and has not sent yet still takes what
/// arrives for it there: the move carries it along, as it would have had
/// the row been here when the move was made.
pub(in crate::sync) fn resolve_parent_id(
    conn: &Connection,
    parent: Option<&str>,
    space: &str,
    top_of_share: bool,
) -> rusqlite::Result<Option<String>> {
    let Some(p) = parent else {
        return Ok(None);
    };
    let found: Option<(String, bool)> = conn
        .query_row(
            "SELECT space_id,
                    EXISTS(SELECT 1 FROM sync_items
                            WHERE kind = 'folder' AND row_id = ?1 AND space_id = ?2
                              AND state = 'retiring' AND held = 0 AND deleted_at IS NULL)
               FROM collections WHERE id = ?1",
            params![p, space],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match found {
        Some((at, leaving)) if at == space || top_of_share || leaving => Ok(Some(p.to_string())),
        Some((at, _)) => {
            log::warn!("[sync] parent collection {p} is in {at}, not in {space}; not following it");
            Ok(None)
        }
        None => {
            log::warn!("[sync] parent collection {p} not present locally; orphaning to root");
            Ok(None)
        }
    }
}

/// A pulled row that was left without a folder because the one its item
/// names was not in its space yet.
#[derive(Debug)]
pub(crate) struct Unfiled {
    table: &'static str,
    id: String,
    parent: String,
}

impl Unfiled {
    /// The row `id` of `table` just pulled, if its item named `parent` and
    /// the row has no folder and nothing to send.
    pub(in crate::sync) fn of(
        db: &Db,
        table: &'static str,
        id: &str,
        parent: &Option<String>,
    ) -> AppResult<Option<Unfiled>> {
        let Some(parent) = parent else {
            return Ok(None);
        };
        let unfiled: bool = db.with_conn(|c| {
            Ok(c.query_row(
                &format!(
                    "SELECT EXISTS(SELECT 1 FROM {table}
                      WHERE id = ?1 AND parent_collection_id IS NULL AND rev = pushed_rev)"
                ),
                params![id],
                |r| r.get(0),
            )?)
        })?;
        Ok(unfiled.then(|| Unfiled {
            table,
            id: id.to_string(),
            parent: parent.clone(),
        }))
    }
}

/// Once every space has been pulled and what was held back has settled, a
/// row that came before its folder reached its space goes into it: a folder
/// a pull moved here from another space, as Stop Sharing moves the folders
/// of a share into the vault. The rule is still [`resolve_parent_id`]'s.
pub(in crate::sync) fn refile(db: &Db, unfiled: &[Unfiled]) -> AppResult<()> {
    if unfiled.is_empty() {
        return Ok(());
    }
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        for row in unfiled {
            let space: Option<String> = tx
                .query_row(
                    &format!(
                        "SELECT space_id FROM {} WHERE id = ?1 AND parent_collection_id IS NULL
                            AND rev = pushed_rev {}",
                        row.table,
                        if row.table == "collections" {
                            "AND anchor = 0"
                        } else {
                            ""
                        }
                    ),
                    params![row.id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(space) = space else {
                continue;
            };
            if resolve_parent_id(&tx, Some(&row.parent), &space, false)?.is_none()
                || row.parent == row.id
            {
                continue;
            }
            tx.execute(
                &format!(
                    "UPDATE {} SET parent_collection_id = ?1, {UNCHANGED}
                      WHERE id = ?2 AND parent_collection_id IS NULL AND rev = pushed_rev",
                    row.table
                ),
                params![row.parent, row.id],
            )?;
        }
        tx.commit()?;
        Ok(())
    })
}

/// After all folders in this pull have been applied, walk the buffered
/// payloads and reattach any row we had to nullify because its parent
/// wasn't yet known. We only touch rows whose parent is currently NULL
/// to avoid clobbering a user-initiated move that ran concurrently —
/// since folder upserts in this pull set parent to NULL only when the
/// parent was missing at apply time, NULL here unambiguously means
/// "we orphaned this one".
pub(in crate::sync) fn repair_folder_parents(db: &Db, applied: &[FolderPayload]) -> AppResult<()> {
    if applied.is_empty() {
        return Ok(());
    }
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        for p in applied {
            let space: Option<String> = tx
                .query_row(
                    "SELECT space_id FROM collections
                      WHERE id = ?1 AND parent_collection_id IS NULL AND anchor = 0",
                    params![p.id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(space) = space else {
                continue;
            };
            let Some(parent) =
                resolve_parent_id(&tx, p.parent_folder_id.as_deref(), &space, false)?
            else {
                continue;
            };
            tx.execute(
                &format!(
                    "UPDATE collections SET parent_collection_id = ?1, {UNCHANGED}
                     WHERE id = ?2 AND parent_collection_id IS NULL"
                ),
                params![parent, p.id],
            )?;
        }
        tx.commit()?;
        Ok(())
    })
}
