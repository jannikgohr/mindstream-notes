//! Applying a pulled note item — the one genuinely conflict-free merge
//! in the sync loop.
//!
//! The body is a Yjs document, so remote and local state are merged
//! rather than chosen between. Everything around it (title, placement,
//! trash, tags) is last-write-wins, except while the local
//! row has changes to push: then unpushed local edits win so a pull can't clobber
//! them before push gets a chance to send them.

use super::*;
use crate::history::BeforePull;
use mindstream_storage_core::moves::{read_key, MoveKey, KEY_COLUMNS};
use mindstream_storage_core::note_schema;
use std::collections::BTreeSet;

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
    pub(super) payload_schema: Option<u32>,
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
) -> AppResult<Pulled<Option<Written>>> {
    db.with_conn(|c| claim_note_then(c, payload, uid, etag, scope, preserve_local_edits, None))
}

/// [`claim_note`], keeping in the note's history what the pull changed when
/// `before` is given, in the same commit.
pub(in crate::sync) fn claim_note_then(
    conn: &Connection,
    payload: &NotePayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_local_edits: bool,
    before: Option<BeforePull>,
) -> AppResult<Pulled<Option<Written>>> {
    let write = |before| {
        write_claimed(
            conn,
            payload,
            uid,
            etag,
            scope,
            preserve_local_edits,
            before,
        )
    };
    let claimed = match before {
        // Part of a larger commit, that commit is given up and the note
        // comes here again on its own.
        Some(before) if !conn.is_autocommit() => write(Some(before))?,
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
            absorb_retired_note(conn, payload, uid, etag, scope)?;
            Ok(Pulled::Done(None))
        }
        Some(Some(written)) => Ok(Pulled::Done(Some(written))),
    }
}

/// The transaction of [`claim_note_then`]: `None` when refused, `Some(None)`
/// when retired.
fn write_claimed(
    conn: &Connection,
    payload: &NotePayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
    preserve_local_edits: bool,
    before: Option<BeforePull>,
) -> AppResult<Option<Option<Written>>> {
    let alone = conn.is_autocommit();
    // Decided and written under one lock: a move made here in between would
    // be written over by a decision that no longer holds.
    in_transaction(conn, |c| {
        let parent = payload.parent_folder_id.as_deref();
        restored_elsewhere(c, &payload.id, parent, payload.trashed_at.is_some())?;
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
        let claimed = match claim {
            Claim::Refuse => None,
            Claim::Retired => Some(None),
            Claim::Write | Claim::Take => {
                let home = Home {
                    uid: Some(uid),
                    etag: Some(etag),
                    scope,
                };
                // History is a side record: failing to keep one never stops
                // the pull.
                let clean = matches!(before, Some(BeforePull::Clean { .. }));
                let before = before.and_then(|before| {
                    before
                        .recheck(c, &payload.id)
                        .inspect_err(|e| log::warn!("[sync] history of {}: {e}", payload.id))
                        .ok()
                });
                // What changed or deleted it can be an item before it in the
                // same commit, which is no edit made here. On its own the
                // note is looked at again.
                if !alone
                    && matches!(before, Some(BeforePull::Edited { .. }))
                    && (clean || crate::assets::note_space(c, &payload.id)?.is_none())
                {
                    return Err(AppError::InvalidArg(format!(
                        "note {} changed since its history was read",
                        payload.id
                    )));
                }
                let written = apply_at(c, payload, home, preserve_local_edits)?;
                arrived(c, "notes", &payload.id, payload.came_from.as_ref())?;
                if let Some(before) = before.filter(|_| written.changed) {
                    match crate::history::after_pull(c, &payload.id, before) {
                        Ok(_) => {}
                        // It may have ended the transaction the note shares
                        // with others, and what follows would stand alone.
                        Err(e) if !alone => return Err(e),
                        Err(e) => {
                            log::warn!("[sync] history after pull of {}: {e}", payload.id);
                        }
                    }
                }
                Some(Some(written))
            }
        };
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
) -> AppResult<Pulled<Option<Written>>> {
    let before = history_before(db, payload);
    db.with_conn(|c| claim_note_then(c, payload, uid, etag, scope, preserve_local_edits, before))
}

/// What [`claim_note_then`] needs of the note's history, looked up off the
/// lock.
pub(in crate::sync) fn history_before(db: &Db, payload: &NotePayload) -> Option<BeforePull> {
    crate::history::before_pull(db, &payload.id)
        .inspect_err(|e| log::warn!("[sync] history before pull of {}: {e}", payload.id))
        .ok()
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
    };
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        let written = apply_at(&tx, payload, home, preserve_local_edits)?;
        tx.commit()?;
        Ok(Some(written.id))
    })
}

/// The item and space a note's row belongs to once a payload is applied.
struct Home<'a> {
    uid: Option<&'a str>,
    etag: Option<&'a str>,
    scope: Option<&'a str>,
}

/// A pulled revision of an item a move of this device starts from, and
/// that the move stands over (`claim::Claim::Retired`). Nothing goes under
/// the item: the queued delete would take it from under the row. What the
/// revision holds is taken into the note where the move put it, and the
/// delete now names that revision.
pub(in crate::sync) fn absorb_retired_note(
    conn: &Connection,
    payload: &NotePayload,
    uid: &str,
    etag: &str,
    scope: Option<&str>,
) -> AppResult<()> {
    let left_by: Option<Option<String>> = conn
        .query_row(
            "SELECT row_id FROM sync_items
              WHERE kind = 'note' AND uid = ?1 AND space_id = ?2 AND state = 'retiring'",
            params![uid, spaces::id(scope)],
            |r| r.get(0),
        )
        .optional()?;
    if left_by.flatten().as_deref() == Some(payload.id.as_str())
        && absorb_unseen_note(conn, payload, uid)?
    {
        conn.execute(
            "UPDATE sync_items SET etag = ?3
              WHERE kind = 'note' AND uid = ?1 AND space_id = ?2 AND state = 'retiring'",
            params![uid, spaces::id(scope), etag],
        )?;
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
    conn: &Connection,
    payload: &NotePayload,
    uid: &str,
) -> AppResult<bool> {
    let alone = conn.is_autocommit();
    in_transaction(conn, |c| {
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
        };
        let before = BeforePull::Edited { text: None }.recheck(c, &payload.id)?;
        apply_at(c, payload, home, true)?;
        // As with a pull, the note does not wait for its history.
        if let Err(e) = crate::history::after_pull(c, &payload.id, before) {
            if !alone {
                return Err(e);
            }
            log::warn!("[sync] history of the moved note {}: {e}", payload.id);
        }
        // What it shows from where it was comes along, as with the move.
        if let Some(left) = left {
            mindstream_storage_core::sharing::bring_shown_assets(c, &payload.id, &left)?;
        }
        Ok(true)
    })
}

/// The note an item was applied to, and whether that changed it.
pub(in crate::sync) struct Written {
    pub(in crate::sync) id: String,
    pub(in crate::sync) changed: bool,
}

fn apply_at(
    tx: &Connection,
    payload: &NotePayload,
    home: Home,
    preserve_local_edits: bool,
) -> AppResult<Written> {
    let Home { uid, etag, scope } = home;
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
                            plugin_data_state, payload_schema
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
                        payload_schema: r.get(17)?,
                    })
                },
            )
            .optional()?;
        let local_tags = if existing.is_some() {
            load_tags_for_note(tx, &payload.id)?
        } else {
            Vec::new()
        };
        let remote_authoritative = !preserve_local_edits;
        // Content of a version this app does not know is not read here: it
        // is stored as it came, and nothing here can have edited it.
        let opaque =
            !note_schema::is_known(&payload.note_kind, payload.payload_schema.map(i64::from));
        // Notes of two versions that don't merge: the pulled one is taken
        // whole, and unsent edits here go into a conflict copy.
        let version_changes = existing.as_ref().is_some_and(|local| {
            !note_schema::merges(
                &payload.note_kind,
                local.payload_schema.map(i64::from),
                payload.payload_schema.map(i64::from),
            )
        });
        // A state that does not decode cannot be compared or merged. One
        // here gives way to the pulled revision. One that came leaves the
        // content here as it is, and nothing goes up for it.
        let broken_here = !opaque
            && !version_changes
            && existing
                .as_ref()
                .is_some_and(|local| !yrs_doc::decodes(&local.yrs_state));
        let broken_there =
            !opaque && !version_changes && !broken_here && !yrs_doc::decodes(&payload.yrs_state);
        // This device already holds every update the pull brings, as when its
        // own earlier push comes back after a later save. There is nothing to
        // take: it keeps its state.
        let holds_remote = preserve_local_edits
            && !opaque
            && !version_changes
            && !broken_here
            && existing.as_ref().is_some_and(|local| {
                broken_there
                    || !local.yrs_state.is_empty()
                        && yrs_doc::contains_state(&local.yrs_state, &payload.yrs_state)
            });
        let apart = preserve_local_edits
            && !opaque
            && !version_changes
            && !broken_here
            && !broken_there
            && existing
                .as_ref()
                .is_some_and(|local| plugin_texts_apart(local, payload));
        // A Markdown note without a state has not been opened in an editor
        // yet, and its body is all there is of it. That body cannot be merged
        // with an editor's fragment.
        let mergeable = holds_remote
            || !version_changes
                && !broken_here
                && existing.as_ref().is_some_and(|local| {
                    let same_shape = !is_markdown(local)
                        || local.yrs_state.is_empty() == payload.yrs_state.is_empty();
                    same_shape && !apart
                });
        let unsent_here = preserve_local_edits && existing.as_ref().is_some_and(|l| l.unsent);
        let data_only = unsent_here
            && tx.query_row(
                "SELECT rev = data_rev FROM notes WHERE id = ?1",
                params![payload.id],
                |r| r.get(0),
            )?;
        // Unpushed edits that cannot be merged with the pulled state go into
        // a copy next to the note, which takes the remote version, instead of
        // being dropped. Plugin data merges and recognized text can be read
        // again, so a row that has only those to push has nothing to copy. A
        // text started apart cannot go up again either once it was sent and
        // written over.
        let conflict_copy = existing.as_ref().filter(|local| {
            preserve_local_edits
                && ((local.unsent && !data_only) || apart)
                && !mergeable
                && !(opaque && local.payload_schema == payload.payload_schema)
                // Across versions there is nothing to compare with: what is
                // here is kept, an emptied note too.
                && if version_changes {
                    true
                } else if is_markdown(local) {
                    !local.body.trim().is_empty() && local.body != payload.body
                } else if apart {
                    plugin_text(local) != yrs_doc::text(&payload.yrs_state)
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
        // A row whose only changes since it was sent are plugin data writes or
        // text recognized in handwriting has no metadata of its own to keep.
        // The pull leaves it the pulled metadata, so it stays such a row
        // (`data_rev`).
        let keep_local_meta = unsent_here && !data_only;
        // Where the row is is a move of it, and the later move stands even
        // over unsent changes here. Trashing is a move too.
        let moved_later = existing
            .as_ref()
            .is_some_and(|local| payload.order.is_later_than(&local.order));
        let keep_local_name = keep_local_meta;
        let keep_local_place = keep_local_meta && !changes_space && !moved_later;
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
            // Next to where the note is after the pull.
            let parent = if keep_local_place {
                &local.parent_collection_id
            } else {
                &remote_parent
            };
            keep_copy(
                tx,
                &payload.id,
                CopyPlace::Beside {
                    parent: parent.as_deref(),
                    scope,
                },
            )?;
        }
        let (merged_state, unsent_after) = match &existing {
            // View-only/read-only shares must discard any local state. Those
            // local edits should be impossible in the UI; if they appear, the
            // server copy is the only source we are allowed to keep.
            Some(_) if remote_authoritative || opaque => (payload.yrs_state.clone(), false),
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
            _ if opaque || version_changes || broken_here || broken_there => false,
            Some(local) if !local.yrs_state.is_empty() && mergeable => {
                !yrs_doc::contains_state(&payload.yrs_state, &local.yrs_state)
            }
            // No editor has opened it, so its body is all its text.
            Some(local) if local.yrs_state.is_empty() => local.body != payload.body,
            _ => true,
        };
        // A row this device sent whose CRDT still holds more than the
        // server's: another device's push wrote over the edit. It goes up
        // again. Its own push coming back holds nothing more, so this ends.
        let lost_on_server = preserve_local_edits
            && local_adds_content
            && existing
                .as_ref()
                .is_some_and(|local| !local.unsent && !local.yrs_state.is_empty() && mergeable);
        // A Markdown note's body is the rendering of its merged document,
        // whichever device's rendering came along: two devices' offline edits
        // both show, and a stale body an older app pushed is made whole.
        // Without a rendering (content this app does not know, or a note no
        // editor has opened) a row with unpushed content keeps its own body
        // through the pull-before-push cycle, or the next push would upload
        // the remote one although the state still holds the local edit. A row
        // with nothing to add takes the remote body. A local body cannot stand
        // next to a state it was not merged with.
        let local_body = unsent_here || lost_on_server;
        let markdown = payload.note_kind == crate::notes::NoteKind::Markdown.as_str()
            || existing.as_ref().is_some_and(is_markdown);
        // A plugin document is edited as its body, so its body is its text:
        // what a merge brought, here or in an older app's push, is in view,
        // and the next save does not delete it.
        let plugin_document = crate::notes::is_valid_plugin_note_kind(&payload.note_kind)
            || existing
                .as_ref()
                .is_some_and(|local| crate::notes::is_valid_plugin_note_kind(&local.note_kind));
        let body = (markdown && !opaque)
            .then(|| yrs_doc::markdown_body(&merged_state))
            .flatten()
            .or_else(|| {
                (plugin_document && !opaque)
                    .then(|| yrs_doc::text(&merged_state))
                    .flatten()
            })
            .unwrap_or_else(|| match &existing {
                Some(local) if holds_remote && broken_there => local.body.clone(),
                Some(local) if local_body && mergeable && local_adds_content => local.body.clone(),
                _ => payload.body.clone(),
            });
        // payload.crypto_key has no column here. `apply_note` hands it on
        // and the sync keeps it sealed in a table of its own, see
        // `room_keys`.
        let now = mindstream_storage_core::time::now_ms();
        let remote_created = wire_time(payload.created);
        let remote_modified = wire_time(payload.modified);
        let (final_created, final_modified) = match &existing {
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
            Some(local) if !remote_authoritative => {
                // Tags without a state are only in `note_tags`. Those the
                // server lacks start the way they do on every device, so a
                // removal there holds; one it shows already would only gain
                // a second insertion.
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
            Some(local) if !remote_authoritative && !opaque && !version_changes => {
                mindstream_storage_core::plugin_data::merge(
                    &local.plugin_data_state,
                    &payload.plugin_data_state,
                )
            }
            _ => payload.plugin_data_state.clone(),
        };
        // Keep it unsent when we preserved local metadata so the next push
        // sends it to the server; otherwise follow the body merge.
        let tags_need_push = final_tags != remote_tags;
        let plugin_data_needs_push = !mindstream_storage_core::plugin_data::same_entries(
            &final_plugin_data_state,
            &payload.plugin_data_state,
        );
        let final_plugin_data_state =
            (!final_plugin_data_state.is_empty()).then_some(final_plugin_data_state);
        // A row another space takes over may hold what that space's item
        // lacks: edits made where it was. Those go up, without its name and
        // place going with them.
        let brings_content = preserve_local_edits && changes_space && local_adds_content;
        // Two versions that merge make the newer one.
        let schema = match &existing {
            Some(local) if preserve_local_edits && mergeable => {
                local.payload_schema.max(payload.payload_schema)
            }
            _ => payload.payload_schema,
        };
        let final_unsent = keep_local_meta
            || (preserve_local_edits && schema != payload.payload_schema)
            || brings_content
            || lost_on_server
            || (preserve_local_edits && (tags_need_push || plugin_data_needs_push))
            || unsent_after;

        // Whether all that goes up is what a plugin or a recognizer wrote,
        // see `sync_items::EDITED`.
        let machine_only = data_only
            || (plugin_data_needs_push
                && !(keep_local_meta
                    || brings_content
                    || lost_on_server
                    || unsent_after
                    || tags_need_push));

        // The later of the two orders, unless the row changes space: then
        // the item's move is the one that stands.
        let order = match &existing {
            Some(local) if !changes_space && (!remote_authoritative || keep_local_place) => {
                local.order.max(payload.order)
            }
            _ => payload.order,
        };

        let exists = existing.is_some();
        // A Markdown note no editor has opened has no state, and keeps none.
        let stored_state = (!merged_state.is_empty()
            || final_note_kind != crate::notes::NoteKind::Markdown.as_str())
        .then_some(&merged_state);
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
        // A revision the row is already, as a pull from the start brings,
        // writes nothing: every write here moves `rev`, indexes the note
        // again and reloads it where it is open.
        let row_changed = if exists {
            note_schema::write_pulled(tx, [payload.id.as_str()], || {
                Ok(tx.execute(
                    "UPDATE notes
                 SET parent_collection_id = ?1, title = ?2, body = ?3, position = ?4,
                     created = ?5, modified = ?6, trashed_at = ?7, yrs_state = ?8,
                     rev = rev + 1,
                     pushed_rev = CASE WHEN ?9 THEN pushed_rev ELSE rev + 1 END,
                     note_kind = ?10, tags_state = ?11, space_id = ?12,
                     moved_at = ?14, carry_gen = ?15, carry_depth = ?16, carried_at = ?17,
                     unknown_fields = ?18, plugin_data_state = ?19,
                     data_rev = CASE WHEN ?20 THEN rev + 1 ELSE data_rev END,
                     payload_schema = ?21
                 WHERE id = ?13
                   AND NOT (parent_collection_id IS ?1 AND title IS ?2 AND body IS ?3
                            AND position IS ?4 AND created IS ?5 AND modified IS ?6
                            AND trashed_at IS ?7 AND yrs_state IS ?8
                            AND (rev > pushed_rev) IS ?9
                            AND note_kind IS ?10 AND tags_state IS ?11 AND space_id IS ?12
                            AND moved_at IS ?14 AND carry_gen IS ?15
                            AND carry_depth IS ?16 AND carried_at IS ?17
                            AND unknown_fields IS ?18 AND plugin_data_state IS ?19
                            AND payload_schema IS ?21)",
                    params![
                        final_parent,
                        final_title,
                        body,
                        final_position,
                        final_created,
                        final_modified,
                        final_trashed_at,
                        stored_state,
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
                        machine_only,
                        schema,
                    ],
                )? > 0)
            })?
        } else {
            tx.execute(
                "INSERT INTO notes (id, parent_collection_id, title, body, position,
                                    created, modified, trashed_at, yrs_state,
                                    rev, pushed_rev,
                                    note_kind, tags_state, space_id,
                                    moved_at, carry_gen, carry_depth, carried_at,
                                    unknown_fields, plugin_data_state, payload_schema)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1,
                         CASE WHEN ?10 THEN 0 ELSE 1 END, ?11, ?12, ?13,
                         ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
                params![
                    payload.id,
                    final_parent,
                    final_title,
                    body,
                    final_position,
                    final_created,
                    final_modified,
                    final_trashed_at,
                    stored_state,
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
                    schema,
                ],
            )?;
            true
        };

        if let (Some(uid), Some(etag)) = (uid, etag) {
            sync_items::set_live(tx, "note", &payload.id, spaces::id(scope), uid, etag)?;
        }

        // Refresh the query-friendly projection from the CRDT-visible tags.
        let tags_changed = local_tags.iter().collect::<BTreeSet<_>>()
            != final_tags.iter().collect::<BTreeSet<_>>();
        if tags_changed {
            tx.execute(
                "DELETE FROM note_tags WHERE note_id = ?1",
                params![payload.id],
            )?;
            let mut stmt = tx.prepare("INSERT INTO note_tags(note_id, tag) VALUES (?1, ?2)")?;
            for tag in &final_tags {
                stmt.execute(params![payload.id, tag])?;
            }
            drop(stmt);
        }

        // Asset and note collections are pulled independently. If the blob
        // arrived first, register this note's markdown/PDF references as soon
        // as its final body is available. Missing assets are skipped here and
        // reconciled by apply_asset_payload when their bytes arrive later.
        crate::assets::register_body_refs(tx, &payload.id, &body)?;
        Ok(Written {
            id: payload.id.clone(),
            changed: row_changed || tags_changed,
        })
    }
}

/// A plugin document's text, which its body mirrors. An older app could
/// leave the body behind it.
fn plugin_text(local: &LocalNoteState) -> Option<String> {
    crate::notes::is_valid_plugin_note_kind(&local.note_kind)
        .then(|| yrs_doc::text(&local.yrs_state))
        .flatten()
}

/// A plugin document's text that each side started on its own, as two
/// devices do that both save a note they pulled as a body alone. Merged, the
/// text would show twice, whatever the bodies say.
fn plugin_texts_apart(local: &LocalNoteState, payload: &NotePayload) -> bool {
    crate::notes::is_valid_plugin_note_kind(&local.note_kind)
        && !yrs_doc::contains_state(&payload.yrs_state, &local.yrs_state)
        && !yrs_doc::contains_state(&local.yrs_state, &payload.yrs_state)
        && !yrs_doc::share_history(&local.yrs_state, &payload.yrs_state)
}

fn is_markdown(local: &LocalNoteState) -> bool {
    local.note_kind == crate::notes::NoteKind::Markdown.as_str()
}
