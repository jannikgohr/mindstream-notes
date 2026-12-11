//! Applying a pulled note item — the one genuinely conflict-free merge
//! in the sync loop.
//!
//! The body is a Yjs document, so remote and local state are merged
//! rather than chosen between. Everything around it (title, placement,
//! trash, tags) is last-write-wins, except while the local
//! row has changes to push: then unpushed local edits win so a pull can't clobber
//! them before push gets a chance to send them.

use super::*;
use mindstream_storage_core::moves::{read_key, MoveKey, KEY_COLUMNS};
use mindstream_storage_core::old_vault::{self, Meeting};

/// Local note fields read before applying a pulled item: yrs_state and
/// note_kind drive the CRDT body merge, and the rest is the last-write-wins metadata we
/// must preserve when the row has changes to push so a pull can't clobber an
/// unpushed trash / move / rename change.
pub(in crate::sync) struct LocalNoteState {
    pub(super) yrs_state: Vec<u8>,
    /// The row has changes to push.
    pub(super) unsent: bool,
    pub(super) created: i64,
    pub(super) modified: i64,
    pub(super) parent_collection_id: Option<String>,
    pub(super) trashed_at: Option<i64>,
    pub(super) title: String,
    pub(super) body: String,
    pub(super) position: i64,
    pub(super) note_kind: String,
    pub(super) tags_state: Vec<u8>,
    pub(super) plugin_data_state: Vec<u8>,
    pub(super) scope: Option<String>,
    pub(super) order: MoveKey,
}

/// Apply a decoded note payload if its space may write the row it names,
/// see [`crate::sync::claim`].
pub(in crate::sync) fn claim_note(
    db: &Db,
    payload: &NotePayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_local_edits: bool,
) -> AppResult<Pulled<Option<String>>> {
    claim_note_then(db, payload, uid, etag, scope, preserve_local_edits, None)
}

/// [`claim_note`], keeping in the note's history what the pull changed when
/// `before` is given, in the same commit.
fn claim_note_then(
    db: &Db,
    payload: &NotePayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_local_edits: bool,
    before: Option<crate::history::BeforePull>,
) -> AppResult<Pulled<Option<String>>> {
    let write = |before| write_claimed(db, payload, uid, etag, scope, preserve_local_edits, before);
    let claimed = match before {
        Some(before) => write(Some(before)).or_else(|e| {
            // The version can be what fails the commit, on a full disk say.
            // The note does not wait for its history.
            log::warn!(
                "[sync] note {}: pull failed, retrying without history: {e}",
                payload.id
            );
            write(None)
        })?,
        None => write(None)?,
    };
    match claimed {
        None => Ok(Pulled::Refused),
        Some(None) => {
            absorb_retired_note(db, payload, uid, etag, scope)?;
            Ok(Pulled::Done(None))
        }
        Some(Some(written)) => Ok(Pulled::Done(written)),
    }
}

/// The transaction of [`claim_note_then`]: `None` when refused, `Some(None)`
/// when retired.
fn write_claimed(
    db: &Db,
    payload: &NotePayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_local_edits: bool,
    before: Option<crate::history::BeforePull>,
) -> AppResult<Option<Option<Option<String>>>> {
    // Decided and written under one lock: a move made here in between would
    // be written over by a decision that no longer holds. One commit, as a
    // first sync makes one per note and each waits on the disk.
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        let c = &tx;
        let claim = may_write(
            c,
            "notes",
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
                    c,
                    "notes",
                    &payload.id,
                    payload.parent_folder_id.as_deref(),
                    scope,
                )? =>
            {
                Claim::Refuse
            }
            claim => claim,
        };
        let claimed = match claim {
            Claim::Refuse => None,
            Claim::Retired => Some(None),
            Claim::Write | Claim::Take | Claim::Reshared => {
                let reshared = claim == Claim::Reshared;
                if reshared {
                    mindstream_storage_core::sharing::rehome_assets_for_notes(
                        c,
                        std::slice::from_ref(&payload.id),
                        scope,
                        true,
                    )?;
                }
                let home = Home {
                    uid: Some(uid),
                    etag: Some(etag),
                    scope,
                    reshared,
                };
                // History is a side record: failing to keep one never stops
                // the pull.
                let before = before.and_then(|before| {
                    before
                        .recheck(c, &payload.id)
                        .inspect_err(|e| log::warn!("[sync] history of {}: {e}", payload.id))
                        .ok()
                });
                let written = apply_at(c, payload, home, preserve_local_edits)?;
                arrived(c, "notes", &payload.id, payload.came_from.as_ref())?;
                if let (Some(_), Some(before)) = (&written, before) {
                    if let Err(e) = crate::history::after_pull(c, &payload.id, before) {
                        log::warn!("[sync] history after pull of {}: {e}", payload.id);
                    }
                }
                Some(Some(written))
            }
        };
        tx.commit()?;
        Ok(claimed)
    })
}

/// [`claim_note`] for an item a pull brought, keeping in the note's history
/// what it changed.
pub(in crate::sync) fn claim_pulled_note(
    db: &Db,
    payload: &NotePayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_local_edits: bool,
) -> AppResult<Pulled<Option<String>>> {
    let before = crate::history::before_pull(db, &payload.id)
        .inspect_err(|e| log::warn!("[sync] history before pull of {}: {e}", payload.id))
        .ok();
    claim_note_then(db, payload, uid, etag, scope, preserve_local_edits, before)
}

/// Apply a decoded note payload without asking `may_write`, for tests of
/// the local-vs-remote metadata rules.
#[cfg(test)]
pub(in crate::sync) fn apply_note_payload(
    db: &Db,
    payload: &NotePayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_local_edits: bool,
) -> AppResult<Option<String>> {
    let home = Home {
        uid: Some(uid),
        etag: Some(etag),
        scope,
        reshared: false,
    };
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        let written = apply_at(&tx, payload, home, preserve_local_edits)?;
        tx.commit()?;
        Ok(written)
    })
}

/// The item and space a note's row belongs to once a payload is applied.
struct Home<'a> {
    uid: Option<&'a str>,
    etag: Option<&'a str>,
    scope: Option<&'a str>,
    /// The row is a copy the 0.4 import made of a shared folder's note,
    /// which this space takes, see `Claim::Reshared`.
    reshared: bool,
}

/// A pulled revision of an item a move of this device starts from, and
/// that the move stands over (`claim::Claim::Retired`). Nothing goes under
/// the item: the queued delete would take it from under the row. What the
/// revision holds is taken into the note where the move put it, and the
/// delete now names that revision.
pub(in crate::sync) fn absorb_retired_note(
    db: &Db,
    payload: &NotePayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
) -> AppResult<()> {
    let left_by: Option<Option<String>> = db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT row_id FROM sync_items
              WHERE kind = 'note' AND uid = ?1 AND space_id = ?2 AND state = 'retiring'",
            params![uid, spaces::id(scope)],
            |r| r.get(0),
        )
        .optional()?)
    })?;
    if left_by.flatten().as_deref() == Some(payload.id.as_str())
        && absorb_unseen_note(db, payload, uid)?
    {
        db.with_conn(|c| {
            c.execute(
                "UPDATE sync_items SET etag = ?3
                  WHERE kind = 'note' AND uid = ?1 AND space_id = ?2 AND state = 'retiring'",
                params![uid, spaces::id(scope), etag],
            )?;
            Ok(())
        })?;
    }
    Ok(())
}

/// Take the content of a revision this device never pulled into a note it
/// has moved to another space. The row stays where the move put it and goes
/// up from there with both sides' edits; what cannot merge becomes a
/// conflict copy. `uid` is the item the note left.
///
/// Returns whether there was such a row. A note that was deleted has none,
/// and neither has one a pull put back under the same item.
pub(in crate::sync) fn absorb_unseen_note(
    db: &Db,
    payload: &NotePayload,
    uid: &str,
) -> AppResult<bool> {
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        let c = &tx;
        let row_scope: Option<Option<String>> = c
            .query_row(
                "SELECT space_id FROM notes WHERE id = ?1",
                params![payload.id],
                |r| Ok(spaces::scope(r.get(0)?)),
            )
            .optional()?;
        let Some(row_scope) = row_scope else {
            return Ok(false);
        };
        let live = sync_items::live(c, "note", &payload.id)?;
        if live.as_ref().is_some_and(|(row_uid, _)| row_uid == uid) {
            return Ok(false);
        }
        c.execute(
            "UPDATE notes SET rev = rev + 1 WHERE id = ?1",
            params![payload.id],
        )?;
        // The space the revision came from: the item the note left there.
        let left: Option<String> = c
            .query_row(
                "SELECT space_id FROM sync_items
                  WHERE kind = 'note' AND uid = ?1 AND row_id = ?2 AND state = 'retiring'",
                params![uid, payload.id],
                |r| r.get(0),
            )
            .optional()?;
        let home = Home {
            uid: live.as_ref().map(|(uid, _)| uid.as_str()),
            etag: live.as_ref().map(|(_, etag)| etag.as_str()),
            scope: row_scope.as_deref(),
            reshared: false,
        };
        apply_at(c, payload, home, true)?;
        // What it shows from where it was comes along, as with the move.
        if let Some(left) = left {
            mindstream_storage_core::sharing::bring_shown_assets(c, &payload.id, &left)?;
        }
        tx.commit()?;
        Ok(true)
    })
}

fn apply_at(
    tx: &Connection,
    payload: &NotePayload,
    home: Home,
    preserve_local_edits: bool,
) -> AppResult<Option<String>> {
    let Home {
        uid,
        etag,
        scope,
        reshared,
    } = home;
    // The pull's own say: the stored role catches up only after it.
    let writable = preserve_local_edits;
    {
        // Existing local row, if any. We need yrs_state and note_kind to merge
        // the body, plus the LWW metadata to preserve when the row is unsent.
        let existing: Option<LocalNoteState> = tx
            .query_row(
                &format!(
                    "SELECT yrs_state, rev > pushed_rev, created, modified,
                            parent_collection_id, trashed_at, title, body, position,
                            note_kind, tags_state, space_id, {KEY_COLUMNS},
                            plugin_data_state
                     FROM notes WHERE id = ?1"
                ),
                params![payload.id],
                |r| {
                    Ok(LocalNoteState {
                        yrs_state: r.get::<_, Option<Vec<u8>>>(0)?.unwrap_or_default(),
                        unsent: r.get(1)?,
                        created: r.get(2)?,
                        modified: r.get(3)?,
                        parent_collection_id: r.get(4)?,
                        trashed_at: r.get(5)?,
                        title: r.get(6)?,
                        body: r.get(7)?,
                        position: r.get(8)?,
                        note_kind: r.get(9)?,
                        tags_state: r.get::<_, Option<Vec<u8>>>(10)?.unwrap_or_default(),
                        scope: spaces::scope(r.get(11)?),
                        order: read_key(r, 12)?,
                        plugin_data_state: r.get::<_, Option<Vec<u8>>>(16)?.unwrap_or_default(),
                    })
                },
            )
            .optional()?;
        let local_tags = if existing.is_some() {
            load_tags_for_note(tx, &payload.id)?
        } else {
            Vec::new()
        };
        // 0.5.x only, goes with the 0.4 import: the import leaves every row
        // unsent, though it may hold just what another device sent first.
        let imported_unmet = preserve_local_edits
            && !reshared
            && existing.is_some()
            && mindstream_storage_core::old_vault::unmet(tx, "note", &payload.id)?;
        // What stays of this device's name and place, judged by what each
        // side changed since the import. A database imported without a
        // baseline goes by `server_later` below instead.
        let kept = match &existing {
            Some(local) if imported_unmet => {
                old_vault::baseline(tx, "note", &payload.id)?.map(|base| {
                    old_vault::kept_at_meeting(
                        &base,
                        &old_vault::Version {
                            name: &local.title,
                            place: old_vault::Place {
                                parent: local.parent_collection_id.clone(),
                                position: local.position,
                                trashed_at: local.trashed_at,
                            },
                            modified: local.modified,
                            order: local.order,
                        },
                        &old_vault::Version {
                            name: &payload.title,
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

        // 0.5.x only, goes with the 0.4 import: two devices that imported a
        // note saved only as its body hold two versions of it. The later one
        // keeps the id, which links name, and a different text in the other
        // becomes a conflict copy.
        // A copy this device made gives way to the same copy another device
        // made first, whatever was done to that one since, unless it was
        // edited here too.
        // A body-only note in a copy the import made of a shared folder
        // meets the shared folder's version the same way.
        let meeting = match &existing {
            Some(local)
                if reshared
                    && preserve_local_edits
                    && is_markdown(local)
                    && local.yrs_state.is_empty() =>
            {
                Some(Meeting::Import)
            }
            Some(_) if preserve_local_edits => {
                mindstream_storage_core::old_vault::first_meeting(tx, &payload.id)?
            }
            _ => None,
        };
        let import_meeting = match (&existing, meeting) {
            (Some(local), Some(Meeting::Import)) => Some((
                mindstream_storage_core::old_vault::local_keeps_id(
                    (local.modified, &local.body),
                    (payload.modified, &payload.body),
                ),
                local.body != payload.body,
            )),
            (Some(_), Some(Meeting::Copy)) => Some((false, false)),
            _ => None,
        };
        if let (Some(local), Some((local_wins, differ))) = (&existing, import_meeting) {
            if local_wins && differ {
                let remote = LocalNoteState {
                    yrs_state: payload.yrs_state.clone(),
                    unsent: false,
                    created: wire_time(payload.created).unwrap_or(local.created),
                    modified: wire_time(payload.modified).unwrap_or(local.modified),
                    parent_collection_id: resolve_parent_id(
                        tx,
                        payload.parent_folder_id.as_deref(),
                        spaces::id(scope),
                        false,
                    )?,
                    trashed_at: payload.trashed_at.and_then(wire_time),
                    title: payload.title.clone(),
                    body: payload.body.clone(),
                    position: payload.position,
                    note_kind: payload.note_kind.clone(),
                    tags_state: payload.tags_state.clone(),
                    plugin_data_state: payload.plugin_data_state.clone(),
                    scope: scope.map(str::to_string),
                    order: payload.order,
                };
                let tags = tags_crdt::tags(&payload.tags_state);
                let parent = remote.parent_collection_id.clone();
                keep_import_copy(tx, &payload.id, &remote, &tags, scope, parent.as_deref())?;
            }
            if local_wins {
                // The row stays as it is and goes up over the item, where
                // the shared folder has it when it takes the row.
                if reshared {
                    tx.execute(
                        "UPDATE notes SET space_id = ?2, parent_collection_id = ?3, rev = rev + 1
                          WHERE id = ?1",
                        params![
                            payload.id,
                            spaces::id(scope),
                            resolve_parent_id(
                                tx,
                                payload.parent_folder_id.as_deref(),
                                spaces::id(scope),
                                false
                            )?
                        ],
                    )?;
                }
                // Tags and plugin data the server's version holds go up
                // with the row instead of being written over. Tags the
                // import brought without a state are only in `note_tags`.
                let local_tags_state = if local.tags_state.is_empty() {
                    tags_crdt::init(&local_tags)
                } else {
                    local.tags_state.clone()
                };
                let tags_state = tags_crdt::merge(&local_tags_state, &payload.tags_state);
                let plugin_data_state = mindstream_storage_core::plugin_data::merge(
                    &local.plugin_data_state,
                    &payload.plugin_data_state,
                );
                tx.execute(
                    "UPDATE notes SET tags_state = ?2, plugin_data_state = ?3 WHERE id = ?1",
                    params![
                        payload.id,
                        tags_state,
                        (!plugin_data_state.is_empty()).then_some(plugin_data_state)
                    ],
                )?;
                tx.execute(
                    "DELETE FROM note_tags WHERE note_id = ?1",
                    params![payload.id],
                )?;
                for tag in tags_crdt::tags(&tags_state) {
                    tx.execute(
                        "INSERT INTO note_tags(note_id, tag) VALUES (?1, ?2)",
                        params![payload.id, tag],
                    )?;
                }
                if let Some(kept) = kept {
                    let parent = resolve_parent_id(
                        tx,
                        payload.parent_folder_id.as_deref(),
                        spaces::id(scope),
                        false,
                    )?;
                    let order = local.order.max(payload.order);
                    let now = mindstream_storage_core::time::now_ms();
                    tx.execute(
                        "UPDATE notes
                            SET title = CASE WHEN ?2 THEN title ELSE ?3 END,
                                note_kind = CASE WHEN ?2 THEN note_kind ELSE ?4 END,
                                parent_collection_id =
                                    CASE WHEN ?5 THEN parent_collection_id ELSE ?6 END,
                                position = CASE WHEN ?5 THEN position ELSE ?7 END,
                                trashed_at = CASE WHEN ?5 THEN trashed_at ELSE ?8 END,
                                moved_at = ?9, carry_gen = ?10, carry_depth = ?11,
                                carried_at = ?12
                          WHERE id = ?1",
                        params![
                            payload.id,
                            kept.name,
                            payload.title,
                            payload.note_kind,
                            kept.place,
                            parent,
                            payload.position,
                            payload.trashed_at.map(|at| wire_time(at).unwrap_or(now)),
                            order.moved_at,
                            order.carry_gen,
                            order.carry_depth,
                            order.carried_at,
                        ],
                    )?;
                }
                if let (Some(uid), Some(etag)) = (uid, etag) {
                    sync_items::set_live(tx, "note", &payload.id, spaces::id(scope), uid, etag)?;
                }
                return Ok(Some(payload.id.clone()));
            }
            if differ {
                let parent = if reshared {
                    resolve_parent_id(
                        tx,
                        payload.parent_folder_id.as_deref(),
                        spaces::id(scope),
                        false,
                    )?
                } else {
                    local.parent_collection_id.clone()
                };
                keep_import_copy(
                    tx,
                    &payload.id,
                    local,
                    &local_tags,
                    scope,
                    parent.as_deref(),
                )?;
            }
        }
        // A member who may only read keeps a different copy of their own at
        // the top of the vault.
        if let Some(local) = existing
            .as_ref()
            .filter(|_| reshared && !preserve_local_edits)
        {
            let differs = if local.yrs_state.is_empty() {
                local.body != payload.body
            } else {
                !yrs_doc::contains_state(&payload.yrs_state, &local.yrs_state)
            };
            if differs {
                keep_import_copy(tx, &payload.id, local, &local_tags, None, None)?;
            }
        }
        // Where the import's two versions met, the row takes the remote one.
        // A body-only note keeps this device's tags and plugin data in it,
        // which a 0.5 device may have added before its first sync.
        let import_lost = meeting == Some(Meeting::Import);
        let preserve_local_edits = preserve_local_edits && import_meeting.is_none();

        let remote_authoritative = !preserve_local_edits;
        // This device already holds every update the pull brings, as when its
        // own earlier push comes back after a later save. There is nothing to
        // take: it keeps its state.
        let holds_remote = preserve_local_edits
            && existing.as_ref().is_some_and(|local| {
                !local.yrs_state.is_empty()
                    && yrs_doc::contains_state(&local.yrs_state, &payload.yrs_state)
            });
        // A Markdown note without a state has not been opened in an editor
        // yet, and its body is all there is of it. That body cannot be merged
        // with an editor's fragment.
        let mergeable = holds_remote
            || existing.as_ref().is_some_and(|local| {
                let same_shape = !is_markdown(local)
                    || local.yrs_state.is_empty() == payload.yrs_state.is_empty();
                let both_edited = preserve_local_edits
                    && both_edited_plugin_document(local, local.unsent || reshared, payload);
                same_shape && !both_edited
            });
        // Unpushed edits that cannot be merged with the pulled state go into
        // a copy next to the note, which takes the remote version, instead of
        // being dropped.
        let conflict_copy = existing.as_ref().filter(|local| {
            preserve_local_edits
                && (local.unsent || reshared)
                && !mergeable
                && if is_markdown(local) {
                    !local.body.trim().is_empty() && local.body != payload.body
                } else {
                    local.yrs_state != payload.yrs_state
                        && !yrs_doc::contains_state(&payload.yrs_state, &local.yrs_state)
                }
        });
        // A row another space takes over lands where that space has it. Its
        // old folder belongs to the space it left.
        let changes_space = existing
            .as_ref()
            .is_some_and(|local| local.scope.as_deref() != scope);
        // Metadata (parent / trashed_at / title / position / note_kind) is last-write-wins, not a CRDT. When the local row has
        // unpushed changes, a pull must NOT overwrite that metadata
        // with the remote's older copy — otherwise a note trashed (or moved /
        // renamed) locally but not yet pushed silently reverts on the next
        // pull, e.g. the full re-pull triggered by a bad_stoken reset. Keep
        // the local metadata and keep it unsent so the next push reconciles the
        // server. The body above is still CRDT-merged regardless.
        // A copy the import made takes the shared folder's name and place.
        // A row whose only changes since it was sent are plugin data writes
        // has no metadata of its own to keep. The pull leaves it the pulled
        // metadata, so it stays such a row (`data_rev`).
        let unsent_here =
            preserve_local_edits && !reshared && existing.as_ref().is_some_and(|l| l.unsent);
        let data_only = unsent_here
            && tx.query_row(
                "SELECT rev = data_rev FROM notes WHERE id = ?1",
                params![payload.id],
                |r| r.get(0),
            )?;
        // What the import brought is a version of the row, not an edit to
        // it: a later version on the server stands, as for a body-only note.
        // A move made here since keeps the row where it put it, and the rest
        // still comes from the server.
        let server_later = imported_unmet
            && existing.as_ref().is_some_and(|local| {
                wire_time(payload.modified).is_some_and(|remote| remote > local.modified)
            });
        let moved_here_later = existing
            .as_ref()
            .is_some_and(|local| local.order.is_later_than(&payload.order));
        let keep_local_meta = unsent_here && !data_only && !(server_later && !moved_here_later);
        // Where the row is is a move of it, and the later move stands even
        // over unsent changes here. Trashing is a move too.
        let moved_later = existing
            .as_ref()
            .is_some_and(|local| payload.order.is_later_than(&local.order));
        let (keep_local_name, keep_local_place, keeps_local) = match kept {
            Some(kept) => (kept.name, kept.place && !changes_space, kept.any()),
            None => (
                keep_local_meta && !server_later,
                keep_local_meta && !changes_space && !moved_later,
                keep_local_meta,
            ),
        };
        let remote_parent = if !keep_local_place {
            resolve_parent_id(
                tx,
                payload.parent_folder_id.as_deref(),
                spaces::id(scope),
                false,
            )?
        } else {
            None
        };
        if let Some(local) = conflict_copy {
            let parent = if changes_space {
                &remote_parent
            } else {
                &local.parent_collection_id
            };
            if reshared {
                keep_import_copy(
                    tx,
                    &payload.id,
                    local,
                    &local_tags,
                    scope,
                    parent.as_deref(),
                )?;
            } else {
                keep_conflict_copy(tx, local, parent.as_deref(), &local_tags, scope)?;
            }
        }
        let (merged_state, unsent_after) = match &existing {
            // View-only/read-only shares must discard any local state. Those
            // local edits should be impossible in the UI; if they appear, the
            // server copy is the only source we are allowed to keep.
            Some(_) if remote_authoritative => (payload.yrs_state.clone(), false),
            // Nothing to take, so the bytes stay as they are. A state this
            // app cannot read would not survive a merge.
            Some(local) if holds_remote => (local.yrs_state.clone(), local.unsent),
            // CRDT merge: the common case.
            Some(local) if !local.yrs_state.is_empty() && mergeable => {
                let merged = yrs_doc::merge_remote(&local.yrs_state, &payload.yrs_state);
                // If we had unpushed local edits, the merge contains both sides —
                // keep it unsent so the next push uploads the merged state and
                // lets the *server* converge with anyone else's offline edits.
                (merged, local.unsent)
            }
            // No local state, or one `mergeable` rules out. Take the remote
            // bytes wholesale; unpushed edits went into the conflict copy.
            _ => (payload.yrs_state.clone(), false),
        };

        // Whether this device's CRDT holds edits the remote copy lacks. A
        // row with changes to push is not proof of that: another account
        // signing in sends every row again (`sync_items::forget_account`),
        // and a rename or a save that changed nothing adds no content either. Across
        // unmergeable states, or without a local state, there is nothing to
        // compare, so the local side is assumed to carry edits.
        let local_adds_content = match &existing {
            Some(local) if !local.yrs_state.is_empty() && mergeable => {
                !yrs_doc::contains_state(&payload.yrs_state, &local.yrs_state)
            }
            _ => true,
        };
        // A row this device sent whose CRDT still holds more than the
        // server's: another device's push wrote over the edit. It goes up
        // again. Its own push coming back holds nothing more, so this ends.
        // Not a plugin document: it is edited as its body, and its state
        // keeps what a merge hid from that body.
        let lost_on_server = preserve_local_edits
            && local_adds_content
            && existing.as_ref().is_some_and(|local| {
                !local.unsent
                    && !local.yrs_state.is_empty()
                    && mergeable
                    && !crate::notes::is_valid_plugin_note_kind(&local.note_kind)
            });
        // Both sides hold the same CRDT but different renderings of it. One
        // of them is the stale body a device pushed after merging edits it
        // could not render, the other an editor's later save of that state.
        // The stale one was rendered before some of the state's text existed,
        // so it holds less of it; the fuller rendering wins, and an editor's
        // repair is not undone by the pull that follows it. Timestamps cannot
        // tell them apart: a rename or a move also moves `modified`.
        let local_renders_more = existing.as_ref().is_some_and(|local| {
            !local_adds_content
                && mergeable
                && local.body != payload.body
                && yrs_doc::contains_state(&local.yrs_state, &payload.yrs_state)
                && {
                    let live = yrs_doc::live_strings(&payload.yrs_state);
                    rendered_share(&live, &local.body) > rendered_share(&live, &payload.body)
                }
        });
        // The remote ships the rendered markdown alongside the prosemirror
        // state — Rust can't render markdown from XmlFragment. If this row has unpushed local *content*, keep the local rendered
        // body through the pull-before-push cycle; otherwise the next push
        // would upload the stale remote body even though the merged Yjs state
        // still contains the local edit. An unsent row with nothing to add takes
        // the remote rendering: it is the rendering of the merged state, and
        // keeping the local one would push an older text over every device's
        // newer one (how a second device logging into a new server rolled a
        // note's body back by weeks).
        //
        // Still open: when BOTH sides carry edits, neither rendering matches
        // the merged state, and the local one is kept until an editor saves
        // the note again. That save leaves the states equal, and
        // `local_renders_more` keeps it through the next pull.
        // A local body cannot stand next to a state it was not merged with.
        // A copy the import made keeps its rendering of what it adds too,
        // though it takes the shared folder's name and place.
        let local_body = unsent_here || (reshared && preserve_local_edits) || lost_on_server;
        let body = if local_body && mergeable && (local_adds_content || local_renders_more) {
            existing
                .as_ref()
                .map(|local| local.body.clone())
                .unwrap_or_else(|| payload.body.clone())
        } else {
            payload.body.clone()
        };
        // payload.crypto_key has no column here. `apply_note` hands it on
        // and the sync keeps it sealed in a table of its own, see
        // `room_keys`.
        let now = mindstream_storage_core::time::now_ms();
        let remote_created = wire_time(payload.created);
        let remote_modified = wire_time(payload.modified);
        let (final_created, final_modified) = match &existing {
            // Both versions are in it, the body merged: it has the later
            // time of the two.
            Some(local) if kept.is_some() => {
                let remote = remote_modified.unwrap_or(local.modified);
                if local.modified > remote {
                    (local.created, local.modified)
                } else {
                    (remote_created.unwrap_or(local.created), remote)
                }
            }
            Some(local) if keep_local_name => (local.created, local.modified),
            Some(local) => (
                remote_created.unwrap_or(local.created),
                remote_modified.unwrap_or(local.modified),
            ),
            None => (
                remote_created.unwrap_or(now),
                remote_modified.unwrap_or(now),
            ),
        };

        // Pick each metadata field from local (when unsent) or remote. For the
        // remote parent, resolve_parent_id does the defensive nullification of
        // a dangling reference (see its doc) so one bad parent can't abort the
        // pull with a FOREIGN KEY violation; a kept-local parent is already a
        // valid local id, so it needs no resolving.
        let final_parent = if keep_local_place {
            existing
                .as_ref()
                .and_then(|l| l.parent_collection_id.clone())
        } else {
            remote_parent
        };
        let final_title = if keep_local_name {
            existing
                .as_ref()
                .map(|l| l.title.clone())
                .unwrap_or_default()
        } else {
            payload.title.clone()
        };
        let final_position = if keep_local_place {
            existing.as_ref().map_or(0, |l| l.position)
        } else {
            payload.position
        };
        // Whether it is in the trash goes with where it is, as its folder
        // does.
        let final_trashed_at = if keep_local_place {
            existing.as_ref().and_then(|l| l.trashed_at)
        } else {
            // A time that cannot stand in a row still says the note is
            // trashed.
            payload.trashed_at.map(|at| wire_time(at).unwrap_or(now))
        };
        let final_note_kind = if keep_local_name {
            existing
                .as_ref()
                .map(|l| l.note_kind.clone())
                .unwrap_or_default()
        } else {
            payload.note_kind.clone()
        };
        let remote_tags = tags_crdt::tags(&payload.tags_state);
        let (final_tags_state, final_tags) = match &existing {
            Some(local) if !remote_authoritative || import_lost => {
                // Tags the import brought without a state are only in
                // `note_tags`. Those the server lacks start the way they do
                // on every device, so a removal there holds; one it shows
                // already would only gain a second insertion.
                let local_state = if local.tags_state.is_empty() {
                    let missing: Vec<String> = local_tags
                        .iter()
                        .filter(|tag| !remote_tags.iter().any(|remote| remote == tag.trim()))
                        .cloned()
                        .collect();
                    tags_crdt::init(&missing)
                } else {
                    local.tags_state.clone()
                };
                let merged = tags_crdt::merge(&local_state, &payload.tags_state);
                let tags = tags_crdt::tags(&merged);
                (merged, tags)
            }
            _ => (payload.tags_state.clone(), remote_tags.clone()),
        };
        let final_plugin_data_state = match &existing {
            Some(local) if !remote_authoritative || import_lost => {
                mindstream_storage_core::plugin_data::merge(
                    &local.plugin_data_state,
                    &payload.plugin_data_state,
                )
            }
            _ => payload.plugin_data_state.clone(),
        };
        // Keep it unsent when we preserved local metadata so the next push
        // sends it to the server; otherwise follow the body merge.
        // After an import meeting, operations the server lacks go up even
        // when the lists match, or they would undo a removal made there.
        let tags_need_push = final_tags != remote_tags
            || (import_lost && !yrs_doc::contains_state(&payload.tags_state, &final_tags_state));
        let plugin_data_needs_push = !mindstream_storage_core::plugin_data::same_entries(
            &final_plugin_data_state,
            &payload.plugin_data_state,
        ) || (import_lost
            && !yrs_doc::contains_state(&payload.plugin_data_state, &final_plugin_data_state));
        let final_plugin_data_state =
            (!final_plugin_data_state.is_empty()).then_some(final_plugin_data_state);
        // A row another space takes over may hold what that space's item
        // lacks: edits made where it was. Those go up, without its name and
        // place going with them.
        let brings_content = preserve_local_edits && changes_space && local_adds_content;
        // A later time kept from this device's version goes up too.
        let keeps_time = kept.is_some()
            && (final_created, final_modified) != (payload.created, payload.modified);
        let final_unsent = keeps_local
            || keeps_time
            || brings_content
            || lost_on_server
            || ((preserve_local_edits || import_lost)
                && (tags_need_push || plugin_data_needs_push))
            || unsent_after;

        // The later of the two orders, unless the row changes space: then
        // the item's move is the one that stands.
        let order = match &existing {
            Some(local) if !changes_space && (!remote_authoritative || keep_local_place) => {
                local.order.max(payload.order)
            }
            _ => payload.order,
        };

        let exists = existing.is_some();
        // The pulled revision's, whichever side's metadata stays. A
        // conflict copy is a note of its own and starts without any.
        let unknown = unknown_column(&payload.unknown)?;
        // A note that comes into this space from another brings what it
        // shows along, as a move here would. Not into a folder this account
        // can only read: whoever moved it there put its attachments up.
        if changes_space && writable {
            mindstream_storage_core::sharing::rehome_assets_for_notes(
                tx,
                std::slice::from_ref(&payload.id),
                scope,
                true,
            )?;
        }
        if exists {
            tx.execute(
                "UPDATE notes
                 SET parent_collection_id = ?1, title = ?2, body = ?3, position = ?4,
                     created = ?5, modified = ?6, trashed_at = ?7, yrs_state = ?8,
                     rev = rev + 1,
                     pushed_rev = CASE WHEN ?9 THEN pushed_rev ELSE rev + 1 END,
                     note_kind = ?10, tags_state = ?11, space_id = ?12,
                     moved_at = ?14, carry_gen = ?15, carry_depth = ?16, carried_at = ?17,
                     unknown_fields = ?18, plugin_data_state = ?19,
                     data_rev = CASE WHEN ?20 THEN rev + 1 ELSE data_rev END
                 WHERE id = ?13",
                params![
                    final_parent,
                    final_title,
                    body,
                    final_position,
                    final_created,
                    final_modified,
                    final_trashed_at,
                    merged_state,
                    final_unsent,
                    final_note_kind,
                    final_tags_state,
                    spaces::id(scope),
                    payload.id,
                    order.moved_at,
                    order.carry_gen,
                    order.carry_depth,
                    order.carried_at,
                    unknown,
                    final_plugin_data_state,
                    data_only,
                ],
            )?;
        } else {
            tx.execute(
                "INSERT INTO notes (id, parent_collection_id, title, body, position,
                                    created, modified, trashed_at, yrs_state,
                                    rev, pushed_rev,
                                    note_kind, tags_state, space_id,
                                    moved_at, carry_gen, carry_depth, carried_at,
                                    unknown_fields, plugin_data_state)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1,
                         CASE WHEN ?10 THEN 0 ELSE 1 END, ?11, ?12, ?13,
                         ?14, ?15, ?16, ?17, ?18, ?19)",
                params![
                    payload.id,
                    final_parent,
                    final_title,
                    body,
                    final_position,
                    final_created,
                    final_modified,
                    final_trashed_at,
                    merged_state,
                    final_unsent,
                    final_note_kind,
                    final_tags_state,
                    spaces::id(scope),
                    order.moved_at,
                    order.carry_gen,
                    order.carry_depth,
                    order.carried_at,
                    unknown,
                    final_plugin_data_state,
                ],
            )?;
        }

        if let (Some(uid), Some(etag)) = (uid, etag) {
            sync_items::set_live(tx, "note", &payload.id, spaces::id(scope), uid, etag)?;
        }

        // Refresh the query-friendly projection from the CRDT-visible tags.
        tx.execute(
            "DELETE FROM note_tags WHERE note_id = ?1",
            params![payload.id],
        )?;
        let mut stmt = tx.prepare("INSERT INTO note_tags(note_id, tag) VALUES (?1, ?2)")?;
        for tag in &final_tags {
            stmt.execute(params![payload.id, tag])?;
        }
        drop(stmt);
        if imported_unmet && final_unsent && holds_nothing_new(tx, payload, scope)? {
            tx.execute(
                "UPDATE notes SET pushed_rev = rev WHERE id = ?1",
                params![payload.id],
            )?;
        }

        // Asset and note collections are pulled independently. If the blob
        // arrived first, register this note's markdown/PDF references as soon
        // as its final body is available. Missing assets are skipped here and
        // reconciled by apply_asset_payload when their bytes arrive later.
        crate::assets::register_body_refs(tx, &payload.id, &body)?;
        Ok(Some(payload.id.clone()))
    }
}

/// Whether the note's row, as the pull of `payload` left it, would push
/// nothing the item lacks.
fn holds_nothing_new(
    tx: &Connection,
    payload: &NotePayload,
    scope: Option<&str>,
) -> AppResult<bool> {
    type Row = (
        String,
        Option<String>,
        String,
        String,
        i64,
        (i64, i64, Option<i64>),
        String,
        [Vec<u8>; 3],
        MoveKey,
    );
    let row: Row = tx.query_row(
        &format!(
            "SELECT space_id, parent_collection_id, title, body, position,
                    created, modified, trashed_at, note_kind,
                    yrs_state, tags_state, plugin_data_state,
                    {KEY_COLUMNS}
               FROM notes WHERE id = ?1"
        ),
        params![payload.id],
        |r| {
            let bytes = |i: usize| -> rusqlite::Result<Vec<u8>> {
                Ok(r.get::<_, Option<Vec<u8>>>(i)?.unwrap_or_default())
            };
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                (r.get(5)?, r.get(6)?, r.get(7)?),
                r.get(8)?,
                [bytes(9)?, bytes(10)?, bytes(11)?],
                read_key(r, 12)?,
            ))
        },
    )?;
    let (space, parent, title, body, position, times, kind, [state, tags_state, data], order) = row;
    let tags = load_tags_for_note(tx, &payload.id)?;
    // What a push sends for tags the row has no state for.
    let tags_state = if tags_state.is_empty() {
        tags_crdt::init(&tags)
    } else {
        tags_state
    };
    Ok(space == spaces::id(scope)
        && parent == payload.parent_folder_id
        && title == payload.title
        && body == payload.body
        && position == payload.position
        && times == (payload.created, payload.modified, payload.trashed_at)
        && kind == payload.note_kind
        && order == payload.order
        && tags == tags_crdt::tags(&payload.tags_state)
        && yrs_doc::contains_state(&payload.yrs_state, &state)
        && yrs_doc::contains_state(&payload.tags_state, &tags_state)
        && yrs_doc::contains_state(&payload.plugin_data_state, &data))
}

/// Keep a local version of a note that cannot be merged with the pulled
/// one as a note of its own, next to it and marked as a conflict.
fn keep_conflict_copy(
    tx: &Connection,
    local: &LocalNoteState,
    parent: Option<&str>,
    tags: &[String],
    scope: Option<&str>,
) -> AppResult<()> {
    let id = format!("note_{}", uuid::Uuid::new_v4());
    let now = Utc::now();
    let title = format!(
        "{} (conflict, {}, {})",
        local.title,
        crate::device::name(),
        now.format("%Y-%m-%d")
    );
    let now = now.timestamp_millis();
    insert_copy(tx, &id, &title, (now, now), local, parent, tags, scope)?;
    Ok(())
}

/// Keep one of two imported versions of a note as its conflict copy. Every
/// device makes the same copy of the same version: its id comes from the
/// text and its title and times from the version.
fn keep_import_copy(
    tx: &Connection,
    note_id: &str,
    version: &LocalNoteState,
    tags: &[String],
    scope: Option<&str>,
    parent: Option<&str>,
) -> AppResult<()> {
    let id = mindstream_storage_core::old_vault::conflict_copy_id(note_id, &version.body);
    let date = chrono::DateTime::from_timestamp_millis(version.modified)
        .unwrap_or_default()
        .format("%Y-%m-%d");
    let title = format!("{} (conflict, {date})", version.title);
    let times = (version.created, version.modified);
    if insert_copy(tx, &id, &title, times, version, parent, tags, scope)? {
        // Another device may have made this copy first, and renamed it since.
        let rev: i64 = tx.query_row("SELECT rev FROM notes WHERE id = ?1", [&id], |r| r.get(0))?;
        mindstream_storage_core::old_vault::mark_body_only(tx, &id, Some(rev))?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn insert_copy(
    tx: &Connection,
    id: &str,
    title: &str,
    (created, modified): (i64, i64),
    local: &LocalNoteState,
    parent: Option<&str>,
    tags: &[String],
    scope: Option<&str>,
) -> AppResult<bool> {
    let state = (!local.yrs_state.is_empty()).then_some(&local.yrs_state);
    let inserted = tx.execute(
        "INSERT INTO notes (id, parent_collection_id, title, body, position, created,
                            modified, trashed_at, yrs_state,
                            note_kind, space_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT (id) DO NOTHING",
        params![
            id,
            parent,
            title,
            local.body,
            local.position,
            created,
            modified,
            local.trashed_at,
            state,
            local.note_kind,
            spaces::id(scope),
        ],
    )?;
    if inserted == 0 {
        return Ok(false);
    }
    let mut stmt = tx.prepare("INSERT INTO note_tags(note_id, tag) VALUES (?1, ?2)")?;
    for tag in tags {
        stmt.execute(params![id, tag])?;
    }
    crate::assets::register_body_refs(tx, id, &local.body)?;
    Ok(true)
}

/// A plugin document is edited as its body, and its state only mirrors the
/// body. A merge of two sides that both changed would show one body and hide
/// the other side's text in the state, so they cannot be merged.
fn both_edited_plugin_document(
    local: &LocalNoteState,
    edited: bool,
    payload: &NotePayload,
) -> bool {
    crate::notes::is_valid_plugin_note_kind(&local.note_kind)
        && edited
        && local.body != payload.body
        && !yrs_doc::contains_state(&payload.yrs_state, &local.yrs_state)
        && !yrs_doc::contains_state(&local.yrs_state, &payload.yrs_state)
}

fn is_markdown(local: &LocalNoteState) -> bool {
    local.note_kind == crate::notes::NoteKind::Markdown.as_str()
}

/// How many of the state's live strings (one per line, see
/// [`yrs_doc::live_strings`]) appear in `body`. Formatting and escaping can
/// keep a string from appearing verbatim, but they do so for every rendering
/// of the same state alike.
fn rendered_share(live: &str, body: &str) -> usize {
    live.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && body.contains(line))
        .count()
}
