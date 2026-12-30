//! Local write checks. Sync apply deliberately bypasses these user-mutation guards.
use crate::error::{AppError, AppResult};
use rusqlite::{params, Connection, OptionalExtension};

pub fn ensure_collection_writable(conn: &Connection, id: &str) -> AppResult<()> {
    let denied: bool = conn.query_row(
        &format!(
            "WITH RECURSIVE ancestors(id, parent_collection_id, space_id) AS (
                SELECT id, parent_collection_id, space_id FROM collections WHERE id = ?1
                UNION
                SELECT c.id, c.parent_collection_id, c.space_id
                FROM collections c JOIN ancestors a ON a.parent_collection_id = c.id
            )
            SELECT EXISTS(SELECT 1 FROM ancestors a WHERE {})",
            crate::spaces::read_only_sql("a.space_id")
        ),
        params![id],
        |r| r.get(0),
    )?;
    if denied {
        return Err(AppError::InvalidArg(
            "This shared folder is read-only".into(),
        ));
    }
    Ok(())
}

pub fn ensure_parent_writable(conn: &Connection, parent: Option<&str>) -> AppResult<()> {
    if let Some(id) = parent {
        ensure_collection_writable(conn, id)?;
    }
    Ok(())
}

pub fn ensure_note_writable(conn: &Connection, id: &str) -> AppResult<()> {
    let row: Option<(Option<String>, bool)> = conn
        .query_row(
            &format!(
                "SELECT parent_collection_id, {} FROM notes n WHERE id = ?1",
                crate::spaces::read_only_sql("n.space_id")
            ),
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((parent, read_only)) = row else {
        return Ok(());
    };
    ensure_parent_writable(conn, parent.as_deref())?;
    if read_only {
        return Err(AppError::InvalidArg("This shared note is read-only".into()));
    }
    Ok(())
}

pub fn ensure_subtree_writable(conn: &Connection, id: &str) -> AppResult<()> {
    ensure_collection_writable(conn, id)?;
    let denied: bool = conn.query_row(
        &format!(
            "WITH RECURSIVE subtree(id) AS (
                SELECT id FROM collections WHERE id = ?1 UNION
                SELECT c.id FROM collections c JOIN subtree s ON c.parent_collection_id = s.id
            ) SELECT EXISTS(SELECT 1 FROM collections c JOIN subtree s ON c.id = s.id WHERE {})
                OR EXISTS(SELECT 1 FROM notes n JOIN subtree s ON n.parent_collection_id = s.id
                           WHERE {})",
            crate::spaces::read_only_sql("c.space_id"),
            crate::spaces::read_only_sql("n.space_id")
        ),
        params![id],
        |r| r.get(0),
    )?;
    if denied {
        return Err(AppError::InvalidArg(
            "This folder contains a read-only share".into(),
        ));
    }
    Ok(())
}

use std::collections::{HashMap, HashSet};

use crate::assets::Mentions;
/// Move the folder `root_folder_id` and what is under it into
/// `target_scope`, as the user's own move of the folder, which carries what
/// is in it (see [`crate::moves`]).
pub fn rehome_folder_subtree(
    conn: &Connection,
    root_folder_id: &str,
    target_scope: Option<&str>,
) -> AppResult<()> {
    crate::moves::carried(conn, root_folder_id, false)?;
    carry_folder_subtree(conn, root_folder_id, target_scope, false)?;
    crate::moves::moved(conn, "collections", root_folder_id)
}

/// [`rehome_folder_subtree`] without the order of the moves, for sync,
/// which writes its own. `leave_trashed` leaves what is in the trash where
/// it is.
pub fn carry_folder_subtree(
    conn: &Connection,
    root_folder_id: &str,
    target_scope: Option<&str>,
    leave_trashed: bool,
) -> AppResult<()> {
    // A folder inside that is the top of a share of its own stays in its
    // space, with what is in it.
    let kept = |t: &str| {
        if leave_trashed {
            format!("AND {t}.trashed_at IS NULL")
        } else {
            String::new()
        }
    };
    let moving_cte = format!(
        "WITH RECURSIVE subtree(id) AS (
            SELECT ?1
            UNION ALL
            SELECT c.id FROM collections c JOIN subtree s ON c.parent_collection_id = s.id
             WHERE c.anchor = 0 {}
        ), folders(id) AS (
            SELECT id FROM subtree
        ), moving(id) AS (
            SELECT n.id FROM notes n JOIN subtree s ON s.id = n.parent_collection_id
             WHERE true {}
        )",
        kept("c"),
        kept("n")
    );
    let moving_sql = moving_cte.as_str();

    let target = crate::spaces::id(target_scope);
    let moving = params![root_folder_id, target];
    let moving_notes: Vec<String> = {
        let mut stmt = conn.prepare(&format!("{moving_sql} SELECT id FROM moving"))?;
        let rows = stmt.query_map(params![root_folder_id], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };

    // The items of what moves are deleted in the spaces they are in, and
    // the rows go up as new items in the target.
    for (kind, set) in [("folder", "folders"), ("note", "moving")] {
        conn.execute(
            &format!(
                "{moving_sql} UPDATE sync_items SET state = 'retiring'
                  WHERE kind = ?2 AND state = 'live' AND row_id IN (SELECT id FROM {set})"
            ),
            params![root_folder_id, kind],
        )?;
    }
    rehome_assets_for_notes(conn, &moving_notes, target_scope, true)?;
    conn.execute(
        &format!(
            "{moving_sql} UPDATE collections SET space_id = ?2, rev = rev + 1
              WHERE id IN (SELECT id FROM folders)"
        ),
        moving,
    )?;
    conn.execute(
        &format!(
            "{moving_sql} UPDATE notes SET space_id = ?2, rev = rev + 1
              WHERE id IN (SELECT id FROM moving)"
        ),
        moving,
    )?;
    for (table, kind) in [("collections", "folder"), ("notes", "note")] {
        take_back_left_items(conn, table, kind)?;
    }
    Ok(())
}

/// A row that comes back to a space whose item for it is still queued for
/// deletion, moved out and back before a sync, takes that item again.
pub fn take_back_left_items(conn: &Connection, table: &str, kind: &str) -> AppResult<()> {
    conn.execute(
        &format!(
            "UPDATE sync_items SET state = 'live'
              WHERE kind = ?1 AND state = 'retiring' AND deleted_at IS NULL
                AND etag IS NOT NULL
                AND EXISTS(SELECT 1 FROM {table} r
                            WHERE r.id = sync_items.row_id AND r.space_id = sync_items.space_id)
                AND NOT EXISTS(SELECT 1 FROM sync_items l
                                WHERE l.kind = ?1 AND l.row_id = sync_items.row_id
                                  AND l.state = 'live')"
        ),
        params![kind],
    )?;
    Ok(())
}

/// Re-home a single note (and its assets) into `target_scope` (`None` = the
/// vault). The note-level analogue of [`rehome_folder_subtree`], for a note that
/// crosses a share boundary without its folder moving (e.g. dragged out of a
/// shared folder into the vault). Same retire-in-current-scope-then-restamp
/// ordering; same caller contract (only invoke on an actual scope change).
pub fn rehome_note_subtree(
    conn: &Connection,
    note_id: &str,
    target_scope: Option<&str>,
) -> AppResult<()> {
    crate::sync_items::retire(conn, "note", note_id)?;
    let moving = [note_id.to_string()];
    rehome_assets_for_notes(conn, &moving, target_scope, true)?;
    conn.execute(
        "UPDATE notes SET space_id = ?2, rev = rev + 1 WHERE id = ?1",
        params![note_id, crate::spaces::id(target_scope)],
    )?;
    take_back_left_items(conn, "notes", "note")?;
    crate::moves::moved(conn, "notes", note_id)
}

/// Give the space `target_scope` the attachments that the notes
/// `moving_notes` show or made, under the same ids, before the notes move
/// there from the space each is in now, see [`carry_attachment`]. Nothing in
/// the notes changes. A note that waits for its new space to send it
/// (`sync::claim`) does not `leave` yet, and keeps showing what it has where
/// it is.
pub fn rehome_assets_for_notes(
    conn: &Connection,
    moving_notes: &[String],
    target_scope: Option<&str>,
    leave: bool,
) -> AppResult<()> {
    if moving_notes.is_empty() {
        return Ok(());
    }
    let target = crate::spaces::id(target_scope);
    let moving: HashSet<&str> = moving_notes.iter().map(String::as_str).collect();
    let mut attached = std::collections::BTreeMap::<(String, String), String>::new();
    for note_id in moving_notes {
        let mut stmt = conn.prepare(
            "SELECT a.space_id, a.id FROM assets a JOIN notes n ON n.id = ?1
              WHERE a.space_id = n.space_id AND a.space_id != ?2
                AND (a.owning_note_id = n.id
                     OR a.id IN (SELECT asset_id FROM asset_refs WHERE note_id = n.id))",
        )?;
        let rows = stmt.query_map(params![note_id, target], |r| Ok((r.get(0)?, r.get(1)?)))?;
        for key in rows {
            attached.entry(key?).or_insert_with(|| note_id.clone());
        }
    }
    let mut wanted = HashMap::<&str, HashSet<String>>::new();
    for (space, id) in attached.keys() {
        wanted.entry(space).or_default().insert(id.clone());
    }
    let mut mentions = HashMap::new();
    for (space, ids) in wanted {
        mentions.insert(space, Mentions::read(conn, space, ids, false)?);
    }
    for ((space, id), mover) in &attached {
        let mentions = &mentions[space.as_str()];
        carry_attachment(conn, mentions, id, target, mover, &moving, leave)?;
    }
    take_back_left_assets(conn)
}

/// The one rule for an attachment crossing spaces: the notes `leaving`, of
/// which `mover` shows or made the attachment `id`, go or went from the
/// space `mentions` is of to `target`, and it comes along under the same id.
///
/// One the target has already stays as it is. Otherwise it is copied there.
/// When the notes `leave`, one no other note in its space shows does not stay
/// behind: it moves, or goes if the target had it. Where it stays and its
/// owner left, a note that stays owns it, so the item it goes up as names a
/// note of its space.
pub fn carry_attachment(
    conn: &Connection,
    mentions: &Mentions,
    id: &str,
    target: &str,
    mover: &str,
    leaving: &HashSet<&str>,
    leave: bool,
) -> AppResult<()> {
    let now = crate::time::now_ms();
    let space = mentions.space();
    // A note there that shows it now comes first, with a reference row so
    // the sweep sees its claim: a link only its live CRDT holds, or a
    // drawing's file, has none yet. A reference row alone still keeps it.
    let staying = match mentions.first_showing(conn, id, |note| leaving.contains(note))? {
        Some(note) => {
            crate::assets::add_ref(conn, id, &note)?;
            Some(note)
        }
        None => {
            let mut stmt = conn.prepare(
                "SELECT r.note_id FROM asset_refs r JOIN notes n ON n.id = r.note_id
                  WHERE r.asset_id = ?1 AND n.space_id = ?2 ORDER BY r.note_id",
            )?;
            let rows = stmt.query_map(params![id, space], |r| r.get::<_, String>(0))?;
            let mut staying = None;
            for note in rows {
                let note = note?;
                if !leaving.contains(note.as_str()) {
                    staying = Some(note);
                    break;
                }
            }
            staying
        }
    };
    let in_target: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM assets WHERE space_id = ?1 AND id = ?2)",
        params![target, id],
        |r| r.get(0),
    )?;
    if leave && staying.is_none() {
        if in_target {
            crate::assets::delete_asset(conn, space, id)?;
        } else {
            crate::sync_items::retire_asset(conn, space, id)?;
            conn.execute(
                "UPDATE assets SET space_id = ?3, owning_note_id = ?4, modified = ?5,
                        rev = rev + 1
                  WHERE space_id = ?1 AND id = ?2",
                params![space, id, target, mover, now],
            )?;
        }
        return Ok(());
    }
    if !in_target {
        conn.execute(
            "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created,
                                modified, space_id, content_hash, unknown_fields)
             SELECT id, ?3, mime_type, bytes, size, created, ?4, ?5, content_hash,
                    unknown_fields
               FROM assets WHERE space_id = ?1 AND id = ?2",
            params![space, id, mover, now, target],
        )?;
    }
    let owner: Option<String> = conn.query_row(
        "SELECT owning_note_id FROM assets WHERE space_id = ?1 AND id = ?2",
        params![space, id],
        |r| r.get(0),
    )?;
    if let Some(staying) = staying {
        let gone = match owner.as_deref() {
            None => true,
            Some(owner) => leave && leaving.contains(owner) || !note_in(conn, owner, space)?,
        };
        if gone {
            conn.execute(
                "UPDATE assets SET owning_note_id = ?3, modified = ?4, rev = rev + 1
                  WHERE space_id = ?1 AND id = ?2",
                params![space, id, staying, now],
            )?;
        }
    }
    Ok(())
}

/// Copy into the space of the note `note_id` what it shows now and the
/// space `from`, which it left, has, as [`carry_attachment`] does for a note
/// that waits: `from` keeps its own until the device that put it up there
/// learns of the move and lets it go. For a revision of the note that came
/// from `from` after the note had left it.
pub fn bring_shown_assets(conn: &Connection, note_id: &str, from: &str) -> AppResult<()> {
    bring_assets(conn, note_id, from, crate::assets::shown_by(conn, note_id)?)?;
    take_back_left_assets(conn)
}

/// [`bring_shown_assets`] for the one attachment `id`, as its bytes reach
/// `from` after the note left.
pub fn bring_shown_asset(conn: &Connection, note_id: &str, from: &str, id: &str) -> AppResult<()> {
    bring_assets(conn, note_id, from, HashSet::from([id.to_string()]))
}

/// Text of the note `source_id` goes into the note `note_id`. Copy into its
/// space the attachments `text` shows, but only those the source shows too:
/// what else a text names says nothing about where it came from. One that has
/// yet to arrive is written down, as for a note made from another. Returns
/// whether the note waits for one.
pub fn bring_inserted_assets(
    conn: &Connection,
    note_id: &str,
    source_id: &str,
    text: &str,
) -> AppResult<bool> {
    let tx = conn.unchecked_transaction()?;
    let spaces = (
        crate::assets::note_space(&tx, source_id)?,
        crate::assets::note_space(&tx, note_id)?,
    );
    if let (Some(from), Some(to)) = spaces {
        if from != to {
            ensure_note_writable(&tx, note_id)?;
            let mut ids = crate::assets::shown_in(text, None);
            let shown = crate::assets::shown_by(&tx, source_id)?;
            ids.retain(|id| shown.contains(id));
            bring_assets(&tx, note_id, &from, ids.clone())?;
            take_back_left_assets(&tx)?;
            await_assets(&tx, note_id, source_id, &from, ids)?;
        }
    }
    let waits = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM awaited_assets WHERE note_id = ?1)",
        params![note_id],
        |r| r.get(0),
    )?;
    tx.commit()?;
    Ok(waits)
}

/// The note `note_id` got the attachments `ids` from the note `source_id` of
/// the space `from`. Write down which of them neither space has here:
/// [`bring_awaited_asset`] copies them.
pub fn await_assets(
    conn: &Connection,
    note_id: &str,
    source_id: &str,
    from: &str,
    ids: HashSet<String>,
) -> AppResult<()> {
    let mut stmt = conn.prepare(
        "INSERT OR IGNORE INTO awaited_assets (note_id, asset_id, source_id, from_space)
         SELECT n.id, ?2, ?3, ?4 FROM notes n
          WHERE n.id = ?1
            AND NOT EXISTS(SELECT 1 FROM assets a
                            WHERE a.id = ?2 AND a.space_id IN (n.space_id, ?4))",
    )?;
    for asset_id in ids {
        stmt.execute(params![note_id, asset_id, source_id, from])?;
    }
    Ok(())
}

/// The attachment `id` reached the space `from`: copy it into the space of
/// each note that waits for it ([`await_assets`]), unless this account can
/// only read there or the note no longer shows it. Only what was written down
/// here counts. A note that merely names an attachment may be another
/// member's, asking for a file of a space they cannot see.
pub fn bring_awaited_asset(conn: &Connection, from: &str, id: &str) -> AppResult<()> {
    let waiting: Vec<(String, bool)> = conn
        .prepare_cached(&format!(
            "SELECT n.id, NOT {} FROM awaited_assets w JOIN notes n ON n.id = w.note_id
              WHERE w.asset_id = ?1 AND w.from_space = ?2",
            crate::spaces::read_only_sql("n.space_id")
        ))?
        .query_map(params![id, from], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (note_id, writable) in waiting {
        if writable && crate::assets::shown_by(conn, &note_id)?.contains(id) {
            bring_shown_asset(conn, &note_id, from, id)?;
        }
        conn.execute(
            "DELETE FROM awaited_assets WHERE note_id = ?1 AND asset_id = ?2",
            params![note_id, id],
        )?;
    }
    Ok(())
}

fn bring_assets(
    conn: &Connection,
    note_id: &str,
    from: &str,
    ids: HashSet<String>,
) -> AppResult<()> {
    let space: Option<String> = conn
        .query_row(
            "SELECT space_id FROM notes WHERE id = ?1 AND space_id != ?2",
            params![note_id, from],
            |r| r.get(0),
        )
        .optional()?;
    let Some(space) = space else {
        return Ok(());
    };
    let mut held = HashSet::new();
    let mut has = conn.prepare("SELECT 1 FROM assets WHERE space_id = ?1 AND id = ?2")?;
    for id in ids {
        if has.exists(params![from, id])? {
            held.insert(id);
        }
    }
    let leaving = HashSet::from([note_id]);
    let mentions = Mentions::read(conn, from, held.clone(), false)?;
    for id in &held {
        carry_attachment(conn, &mentions, id, &space, note_id, &leaving, false)?;
        crate::assets::add_ref(conn, id, note_id)?;
    }
    Ok(())
}

fn note_in(conn: &Connection, id: &str, space: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM notes WHERE id = ?1 AND space_id = ?2)",
        params![id, space],
        |r| r.get(0),
    )?)
}

/// [`take_back_left_items`] for attachments, whose items are per space.
fn take_back_left_assets(conn: &Connection) -> AppResult<()> {
    conn.execute(
        "UPDATE sync_items SET state = 'live'
          WHERE kind = 'asset' AND state = 'retiring' AND deleted_at IS NULL
            AND etag IS NOT NULL
            AND EXISTS(SELECT 1 FROM assets a
                        WHERE a.id = sync_items.row_id AND a.space_id = sync_items.space_id)
            -- Of two items for one attachment, the one a pull kept.
            AND sync_items.uid = (SELECT MIN(o.uid) FROM sync_items o
                                   WHERE o.kind = 'asset' AND o.state = 'retiring'
                                     AND o.deleted_at IS NULL AND o.etag IS NOT NULL
                                     AND o.row_id = sync_items.row_id
                                     AND o.space_id = sync_items.space_id)
            AND NOT EXISTS(SELECT 1 FROM sync_items l
                            WHERE l.kind = 'asset' AND l.row_id = sync_items.row_id
                              AND l.space_id = sync_items.space_id AND l.state = 'live')",
        [],
    )?;
    Ok(())
}

pub fn find_asset_in_scope(
    conn: &Connection,
    scope: Option<&str>,
    hash: &str,
) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT id FROM assets WHERE space_id = ?1 AND content_hash = ?2 LIMIT 1",
            params![crate::spaces::id(scope), hash],
            |r| r.get(0),
        )
        .optional()?)
}

/// The share scope a folder currently belongs to (`None` = the vault). Used to
/// inherit a parent's scope on create and to detect scope changes on move.
pub fn collection_scope(conn: &Connection, id: &str) -> AppResult<Option<String>> {
    space_of(conn, "collections", id)
}

/// The share scope a note currently belongs to (`None` = the vault). Mirror of
/// [`collection_scope`] for the note move + asset-inherit paths.
pub fn note_scope(conn: &Connection, id: &str) -> AppResult<Option<String>> {
    space_of(conn, "notes", id)
}

fn space_of(conn: &Connection, table: &str, id: &str) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            &format!("SELECT space_id FROM {table} WHERE id = ?1"),
            params![id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .and_then(crate::spaces::scope))
}

/// Whether a folder is the top of a shared folder, whose space is fixed by
/// the share and not inherited from its parent. Callers use this to leave a
/// share's root in its space when it is moved.
pub fn is_share_anchor(conn: &Connection, id: &str) -> AppResult<bool> {
    Ok(conn
        .query_row(
            "SELECT anchor = 1 FROM collections WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(false))
}
