//! Applying a pulled note item — the one genuinely conflict-free merge
//! in the sync loop.
//!
//! The body is a Yjs document, so remote and local state are merged
//! rather than chosen between. Everything around it (title, placement,
//! trash, favourite, tags) is last-write-wins, except while the local
//! row is dirty: then unpushed local edits win so a pull can't clobber
//! them before push gets a chance to send them.

use super::*;

/// Local note fields read before applying a pulled item: yrs_state + schema
/// drive the CRDT body merge, and the rest is the last-write-wins metadata we
/// must preserve when the row is locally dirty so a pull can't clobber an
/// unpushed trash / move / rename / favourite change.
pub(in crate::sync) struct LocalNoteState {
    pub(super) yrs_state: Vec<u8>,
    pub(super) dirty: i64,
    pub(super) schema: i64,
    pub(super) created: String,
    pub(super) modified: String,
    pub(super) parent_collection_id: Option<String>,
    pub(super) trashed_at: Option<String>,
    pub(super) title: String,
    pub(super) body: String,
    pub(super) position: i64,
    pub(super) favourite: i64,
    pub(super) note_kind: String,
    pub(super) tags_state: Vec<u8>,
    pub(super) share_scope_id: Option<String>,
}

/// A note that a pull wrote to its row.
pub(in crate::sync) struct AppliedNote {
    pub id: String,
    /// The key the note carries for its live room. Empty for a note from
    /// before there were any.
    pub room_key: Vec<u8>,
}

/// Apply one pulled note item. Returns the note when a row was
/// written (insert or update) so the caller can include it in the
/// `sync-completed` event payload — open editors merge the new
/// yrs_state into their live Y.Doc instead of going stale. Returns None
/// for deletes (no live editor to refresh) and missing-content items.
pub(in crate::sync) fn apply_note(
    db: &Db,
    item: &Item,
    scope: Option<&str>,
    preserve_dirty_local_edits: bool,
) -> AppResult<Pulled<Option<AppliedNote>>> {
    if item.is_deleted() {
        db.with_conn(|c| apply_remote_delete(c, "notes", item.uid(), scope))?;
        return Ok(Pulled::Done(None));
    }
    if item.is_missing_content() {
        return Ok(Pulled::Done(None));
    }
    let raw = item
        .content()
        .map_err(|e| AppError::InvalidArg(format!("note content: {e}")))?;
    let payload: NotePayload = rmp_serde::from_slice(&raw)
        .map_err(|e| AppError::InvalidArg(format!("note msgpack: {e}")))?;
    db.with_conn(|c| keep_item_the_record_names(c, "notes", &payload.id, item.uid(), scope))?;
    if absorb_retired_note(db, &payload, item.uid(), scope)? {
        return Ok(Pulled::Done(None));
    }
    let etag = item.etag().to_string();
    let written = claim_note(
        db,
        &payload,
        item.uid(),
        &etag,
        scope,
        preserve_dirty_local_edits,
    )?;
    Ok(match written {
        Pulled::Refused => Pulled::Refused,
        Pulled::Done(written) => Pulled::Done(written.map(|id| AppliedNote {
            id,
            room_key: payload.crypto_key,
        })),
    })
}

/// Apply a decoded note payload if its space may write the row it names,
/// see [`crate::sync::claim`].
pub(in crate::sync) fn claim_note(
    db: &Db,
    payload: &NotePayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_dirty_local_edits: bool,
) -> AppResult<Pulled<Option<String>>> {
    // A folder this account can only read takes what the server has and
    // drops what the row holds. A note that comes into one from another
    // space with unpushed changes is left to be kept as a new note where it
    // was, see `recover_unclaimed_notes`. The item creates it afterwards.
    let would_drop_edits = !preserve_dirty_local_edits
        && db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM notes
                  WHERE id = ?1 AND dirty = 1 AND share_scope_id IS NOT ?2)",
                params![payload.id, scope],
                |r| r.get::<_, bool>(0),
            )?)
        })?;
    if would_drop_edits {
        return Ok(Pulled::Refused);
    }
    db.with_conn(|c| follow_record(c, "notes", &payload.id, scope, preserve_dirty_local_edits))?;
    if !db.with_conn(|c| may_claim(c, "notes", &payload.id, scope))? {
        return Ok(Pulled::Refused);
    }
    let written = apply_note_payload(db, payload, uid, etag, scope, preserve_dirty_local_edits)?;
    db.with_conn(|c| {
        Ok(mindstream_storage_core::placements::arrived(
            c,
            &payload.id,
            scope,
        )?)
    })?;
    Ok(Pulled::Done(written))
}

/// Apply a decoded note payload to local SQLite. Split out from `apply_note`
/// so the local-vs-remote metadata logic can be unit-tested without
/// constructing an etebase `Item`.
pub(in crate::sync) fn apply_note_payload(
    db: &Db,
    payload: &NotePayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_dirty_local_edits: bool,
) -> AppResult<Option<String>> {
    let home = Home {
        uid: Some(uid),
        etag: Some(etag),
        scope,
    };
    db.with_conn_mut(|c| apply_at(c, payload, home, preserve_dirty_local_edits))
}

/// The item and space a note's row belongs to once a payload is applied.
struct Home<'a> {
    uid: Option<&'a str>,
    etag: Option<&'a str>,
    scope: Option<&'a str>,
}

/// A pulled revision of an item this device has queued for deletion. The
/// item is retired, and no row goes under it: the queued delete would take
/// the item from under the row, and the next push would go into a deleted
/// item. That happened to a note moved out of a space and back in before a
/// sync. Where the note the item was still exists, the revision's content
/// is taken into it, as the delete step would take it. Returns whether the
/// item is retired.
pub(in crate::sync) fn absorb_retired_note(
    db: &Db,
    payload: &NotePayload,
    uid: &str,
    scope: Option<&str>,
) -> AppResult<bool> {
    let retired: Option<Option<String>> = db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT row_id FROM tombstones
              WHERE kind = 'note' AND etebase_uid = ?1 AND share_scope_id IS ?2",
            params![uid, scope],
            |r| r.get(0),
        )
        .optional()?)
    })?;
    let Some(left_by) = retired else {
        return Ok(false);
    };
    if left_by.as_deref() == Some(payload.id.as_str()) {
        absorb_unseen_note(db, payload, uid)?;
    }
    Ok(true)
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
        type Row = (Option<String>, Option<String>, Option<String>);
        let row: Option<Row> = c
            .query_row(
                "SELECT etebase_uid, etebase_etag, share_scope_id FROM notes WHERE id = ?1",
                params![payload.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((row_uid, row_etag, row_scope)) = row else {
            return Ok(false);
        };
        if row_uid.as_deref() == Some(uid) {
            return Ok(false);
        }
        c.execute(
            "UPDATE notes SET dirty = 1 WHERE id = ?1",
            params![payload.id],
        )?;
        let home = Home {
            uid: row_uid.as_deref(),
            etag: row_etag.as_deref(),
            scope: row_scope.as_deref(),
        };
        apply_at(c, payload, home, true)?;
        Ok(true)
    })
}

fn apply_at(
    c: &mut Connection,
    payload: &NotePayload,
    home: Home,
    preserve_dirty_local_edits: bool,
) -> AppResult<Option<String>> {
    let Home { uid, etag, scope } = home;
    {
        let tx = c.transaction()?;

        // Existing local row, if any. We need yrs_state + schema to merge the
        // body, plus the LWW metadata to preserve when the row is dirty.
        let existing: Option<LocalNoteState> = tx
            .query_row(
                "SELECT yrs_state, dirty, payload_schema, created, modified,
                        parent_collection_id, trashed_at, title, body, position,
                        favourite, note_kind, tags_state, share_scope_id
                 FROM notes WHERE id = ?1",
                params![payload.id],
                |r| {
                    Ok(LocalNoteState {
                        yrs_state: r.get::<_, Option<Vec<u8>>>(0)?.unwrap_or_default(),
                        dirty: r.get(1)?,
                        schema: r.get(2)?,
                        created: r.get(3)?,
                        modified: r.get(4)?,
                        parent_collection_id: r.get(5)?,
                        trashed_at: r.get(6)?,
                        title: r.get(7)?,
                        body: r.get(8)?,
                        position: r.get(9)?,
                        favourite: r.get(10)?,
                        note_kind: r.get(11)?,
                        tags_state: r.get::<_, Option<Vec<u8>>>(12)?.unwrap_or_default(),
                        share_scope_id: r.get(13)?,
                    })
                },
            )
            .optional()?;
        let local_tags = if existing.is_some() {
            load_tags_for_note(&tx, &payload.id)?
        } else {
            Vec::new()
        };

        let incoming_schema = payload.schema as i64;
        let remote_authoritative = !preserve_dirty_local_edits;
        // This device already holds every update the pull brings, as when its
        // own earlier push comes back after a later body-only save. There is
        // nothing to take: it keeps its state and the schema that names it. A
        // newer app's schema is never lowered this way.
        let holds_remote = preserve_dirty_local_edits
            && incoming_schema <= PAYLOAD_SCHEMA as i64
            && existing.as_ref().is_some_and(|local| {
                !local.yrs_state.is_empty()
                    && yrs_doc::contains_state(&local.yrs_state, &payload.yrs_state)
            });
        let stored_schema = match &existing {
            Some(local) if holds_remote => local.schema,
            _ => incoming_schema,
        };
        // The schema names the shape of a Markdown note's state. Other kinds
        // keep one shape whatever the number says (a body-only save stamps 1,
        // a push 2). A newer app's state is never merged: this app cannot
        // read it, and a merge would write it back as an empty document.
        let mergeable = holds_remote
            || existing.as_ref().is_some_and(|local| {
                let known = local.schema.max(incoming_schema) <= PAYLOAD_SCHEMA as i64;
                let same_shape = known && (local.schema == incoming_schema || !is_markdown(local));
                let both_edited =
                    preserve_dirty_local_edits && both_edited_plugin_document(local, payload);
                same_shape && !both_edited
            });
        // Unpushed edits that cannot be merged with the pulled state go into
        // a copy next to the note, which takes the remote version, instead of
        // being dropped.
        let conflict_copy = existing.as_ref().filter(|local| {
            preserve_dirty_local_edits
                && local.dirty != 0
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
            .is_some_and(|local| local.share_scope_id.as_deref() != scope);
        // Metadata (parent / trashed_at / title / position / favourite /
        // note_kind) is last-write-wins, not a CRDT. When the local row has
        // unpushed changes (dirty), a pull must NOT overwrite that metadata
        // with the remote's older copy — otherwise a note trashed (or moved /
        // renamed) locally but not yet pushed silently reverts on the next
        // pull, e.g. the full re-pull triggered by a bad_stoken reset. Keep
        // the local metadata and force dirty=1 so the next push reconciles the
        // server. The body above is still CRDT-merged regardless.
        let keep_local_meta =
            preserve_dirty_local_edits && existing.as_ref().is_some_and(|l| l.dirty != 0);
        let remote_parent = if changes_space || !keep_local_meta {
            resolve_parent_id(&tx, payload.parent_folder_id.as_deref())?
        } else {
            None
        };
        if let Some(local) = conflict_copy {
            let parent = if changes_space {
                &remote_parent
            } else {
                &local.parent_collection_id
            };
            keep_conflict_copy(&tx, local, parent.as_deref(), &local_tags, scope)?;
        }
        let (merged_state, dirty_after) = match &existing {
            // View-only/read-only shares must discard any local state. Those
            // local edits should be impossible in the UI; if they appear, the
            // server copy is the only source we are allowed to keep.
            Some(_) if remote_authoritative => (payload.yrs_state.clone(), 0),
            // Nothing to take, so the bytes stay as they are. A state this
            // app cannot read would not survive a merge.
            Some(local) if holds_remote => (local.yrs_state.clone(), local.dirty),
            // CRDT merge: the common case.
            Some(local) if !local.yrs_state.is_empty() && mergeable => {
                let merged = yrs_doc::merge_remote(&local.yrs_state, &payload.yrs_state);
                // If we had unpushed local edits, the merge contains both sides —
                // keep dirty=1 so the next push uploads the merged state and lets
                // the *server* converge with anyone else's offline edits.
                (merged, local.dirty)
            }
            // No local state, or one `mergeable` rules out. Take the remote
            // bytes wholesale; unpushed edits went into the conflict copy.
            _ => (payload.yrs_state.clone(), 0),
        };

        // Whether this device's CRDT holds edits the remote copy lacks. A
        // dirty row is not proof of that: a server switch dirties every row
        // (`auth::reset_sync_cursors`), and a row dirtied by a rename or a
        // save that changed nothing has no content of its own either. Across
        // unmergeable states, or without a local state, there is nothing to
        // compare, so the local side is assumed to carry edits.
        let local_adds_content = match &existing {
            Some(local) if !local.yrs_state.is_empty() && mergeable => {
                !yrs_doc::contains_state(&payload.yrs_state, &local.yrs_state)
            }
            _ => true,
        };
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
        // For v2 payloads the remote ships the rendered markdown alongside
        // the prosemirror state — Rust can't render markdown from XmlFragment.
        // If this row has unpushed local *content*, keep the local rendered
        // body through the pull-before-push cycle; otherwise the next push
        // would upload the stale remote body even though the merged Yjs state
        // still contains the local edit. A dirty row with nothing to add takes
        // the remote rendering: it is the rendering of the merged state, and
        // keeping the local one would push an older text over every device's
        // newer one (how a second device logging into a new server rolled a
        // note's body back by weeks). For v1 we still have the Rust-side
        // Y.Text → markdown helper.
        //
        // Still open: when BOTH sides carry edits, neither rendering matches
        // the merged state, and the local one is kept until an editor saves
        // the note again. That save leaves the states equal, and
        // `local_renders_more` keeps it through the next pull.
        // A local body cannot stand next to a state it was not merged with.
        let body = if payload.schema >= 2 {
            if keep_local_meta && mergeable && (local_adds_content || local_renders_more) {
                existing
                    .as_ref()
                    .map(|local| local.body.clone())
                    .unwrap_or_else(|| payload.body.clone())
            } else {
                payload.body.clone()
            }
        } else {
            match &existing {
                // The state kept is this device's editor state, which has
                // no legacy text to render.
                Some(local) if holds_remote && local.schema >= 2 => local.body.clone(),
                _ => yrs_doc::to_markdown(&merged_state),
            }
        };
        // payload.crypto_key has no column here. `apply_note` hands it on
        // and the sync keeps it sealed in a table of its own, see
        // `room_keys`.
        let now = Utc::now().to_rfc3339();
        let final_created = if keep_local_meta {
            existing
                .as_ref()
                .map(|l| l.created.clone())
                .unwrap_or_else(|| {
                    payload
                        .created
                        .clone()
                        .filter(|value| !value.is_empty())
                        .unwrap_or_else(|| now.clone())
                })
        } else {
            payload
                .created
                .clone()
                .filter(|value| !value.is_empty())
                .or_else(|| existing.as_ref().map(|l| l.created.clone()))
                .unwrap_or_else(|| now.clone())
        };
        let final_modified = if keep_local_meta {
            existing
                .as_ref()
                .map(|l| l.modified.clone())
                .unwrap_or_else(|| {
                    payload
                        .modified
                        .clone()
                        .filter(|value| !value.is_empty())
                        .unwrap_or_else(|| now.clone())
                })
        } else {
            payload
                .modified
                .clone()
                .filter(|value| !value.is_empty())
                .or_else(|| existing.as_ref().map(|l| l.modified.clone()))
                .unwrap_or_else(|| now.clone())
        };

        // Pick each metadata field from local (when dirty) or remote. For the
        // remote parent, resolve_parent_id does the defensive nullification of
        // a dangling reference (see its doc) so one bad parent can't abort the
        // pull with a FOREIGN KEY violation; a kept-local parent is already a
        // valid local id, so it needs no resolving.
        let final_parent = if keep_local_meta && !changes_space {
            existing
                .as_ref()
                .and_then(|l| l.parent_collection_id.clone())
        } else {
            remote_parent
        };
        let final_title = if keep_local_meta {
            existing
                .as_ref()
                .map(|l| l.title.clone())
                .unwrap_or_default()
        } else {
            payload.title.clone()
        };
        let final_position = if keep_local_meta {
            existing.as_ref().map_or(0, |l| l.position)
        } else {
            payload.position
        };
        // Whether it is in the trash goes with where it is: a note that
        // lands in the trash of the space taking it over is trashed.
        let final_trashed_at = if keep_local_meta && !changes_space {
            existing.as_ref().and_then(|l| l.trashed_at.clone())
        } else {
            payload.trashed_at.clone()
        };
        let final_favourite = if keep_local_meta {
            existing.as_ref().map_or(0, |l| l.favourite)
        } else {
            payload.favourite as i64
        };
        let final_note_kind = if keep_local_meta {
            existing
                .as_ref()
                .map(|l| l.note_kind.clone())
                .unwrap_or_default()
        } else {
            payload.note_kind.clone()
        };
        let (final_tags_state, final_tags) = if remote_authoritative {
            tags_crdt::merge_or_resolve(&[], &[], &payload.tags_state, &payload.tags, false)
        } else {
            match &existing {
                Some(local) => tags_crdt::merge_or_resolve(
                    &local.tags_state,
                    &local_tags,
                    &payload.tags_state,
                    &payload.tags,
                    keep_local_meta,
                ),
                None => {
                    tags_crdt::merge_or_resolve(&[], &[], &payload.tags_state, &payload.tags, false)
                }
            }
        };
        // Keep dirty=1 when we preserved local metadata so the next push sends
        // it to the server; otherwise follow the body-merge's dirty decision.
        let tags_need_push = payload.tags_state.is_empty() || final_tags != payload.tags;
        // A row another space takes over may hold what that space's item
        // lacks: edits made where it was. Those go up, without its name and
        // place going with them.
        let brings_content = preserve_dirty_local_edits && changes_space && local_adds_content;
        let final_dirty = if keep_local_meta
            || brings_content
            || (preserve_dirty_local_edits && tags_need_push)
        {
            1
        } else {
            dirty_after
        };

        let exists = existing.is_some();
        if exists {
            tx.execute(
                "UPDATE notes
                 SET parent_collection_id = ?1, title = ?2, body = ?3, position = ?4,
                     created = ?5, modified = ?6, trashed_at = ?7, yrs_state = ?8,
                     etebase_uid = ?9, etebase_etag = ?10, dirty = ?11,
                     payload_schema = ?12, favourite = ?13, note_kind = ?14,
                     tags_state = ?15, share_scope_id = ?16,
                     released = CASE WHEN ?9 IS NULL THEN released ELSE 0 END
                 WHERE id = ?17",
                params![
                    final_parent,
                    final_title,
                    body,
                    final_position,
                    final_created,
                    final_modified,
                    final_trashed_at,
                    merged_state,
                    uid,
                    etag,
                    final_dirty,
                    stored_schema,
                    final_favourite,
                    final_note_kind,
                    final_tags_state,
                    scope,
                    payload.id,
                ],
            )?;
        } else {
            tx.execute(
                "INSERT INTO notes (id, parent_collection_id, title, body, position,
                                    created, modified, trashed_at, yrs_state,
                                    etebase_uid, etebase_etag, dirty,
                                    payload_schema, favourite, note_kind, tags_state,
                                    share_scope_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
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
                    uid,
                    etag,
                    final_dirty,
                    stored_schema,
                    final_favourite,
                    final_note_kind,
                    final_tags_state,
                    scope,
                ],
            )?;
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

        // Asset and note collections are pulled independently. If the blob
        // arrived first, register this note's markdown/PDF references as soon
        // as its final body is available. Missing assets are skipped here and
        // reconciled by apply_asset_payload when their bytes arrive later.
        crate::assets::register_body_refs(&tx, &payload.id, &body)?;

        tx.commit()?;
        Ok(Some(payload.id.clone()))
    }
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
        auth::device_name(),
        now.format("%Y-%m-%d")
    );
    let now = now.to_rfc3339();
    // A body-only save keeps the editor's old fragment next to its text (see
    // `yrs_doc::apply_local_edit`), and the copy's first push receipt marks it
    // schema 2, so the editor would open that fragment. Without a state it
    // seeds from the body, which holds the edit.
    let state = (!is_markdown(local) || local.schema >= 2).then_some(&local.yrs_state);
    tx.execute(
        "INSERT INTO notes (id, parent_collection_id, title, body, position, created,
                            modified, trashed_at, yrs_state, dirty, payload_schema,
                            favourite, note_kind, share_scope_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?8, 1, ?9, ?10, ?11, ?12)",
        params![
            id,
            parent,
            title,
            local.body,
            local.position,
            now,
            local.trashed_at,
            state,
            local.schema,
            local.favourite,
            local.note_kind,
            scope,
        ],
    )?;
    let mut stmt = tx.prepare("INSERT INTO note_tags(note_id, tag) VALUES (?1, ?2)")?;
    for tag in tags {
        stmt.execute(params![id, tag])?;
    }
    crate::assets::register_body_refs(tx, &id, &local.body)?;
    Ok(())
}

/// A plugin document is edited as its body, and its state only mirrors the
/// body. A merge of two sides that both changed would show one body and hide
/// the other side's text in the state, so they cannot be merged.
fn both_edited_plugin_document(local: &LocalNoteState, payload: &NotePayload) -> bool {
    crate::notes::is_valid_plugin_note_kind(&local.note_kind)
        && local.dirty != 0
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
