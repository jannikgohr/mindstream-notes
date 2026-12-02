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

use std::collections::HashSet;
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
    rehome_assets_for_notes(conn, &moving_notes, target_scope)?;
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
    conn.execute(
        "UPDATE notes SET space_id = ?2, rev = rev + 1 WHERE id = ?1",
        params![note_id, crate::spaces::id(target_scope)],
    )?;
    rehome_assets_for_notes(conn, &[note_id.to_string()], target_scope)?;
    take_back_left_items(conn, "notes", "note")?;
    crate::moves::moved(conn, "notes", note_id)
}

#[derive(Debug)]
pub struct RehomeAsset {
    id: String,
    owner: Option<String>,
    mime_type: String,
    bytes: Vec<u8>,
    size: i64,
    created: i64,
    space_id: String,
    content_hash: String,
}

/// Put every asset referenced by `moving_notes` in the same scope as those
/// notes. A blob referenced only by moving notes keeps its id. A blob shared
/// with stationary notes is copied into the target scope and only the moving
/// notes are rewritten to the new id.
pub fn rehome_assets_for_notes(
    conn: &Connection,
    moving_notes: &[String],
    target_scope: Option<&str>,
) -> AppResult<()> {
    if moving_notes.is_empty() {
        return Ok(());
    }
    let moving: HashSet<&str> = moving_notes.iter().map(String::as_str).collect();
    let mut asset_ids = HashSet::new();
    for note_id in moving_notes {
        let mut stmt = conn.prepare(
            "SELECT asset_id FROM asset_refs WHERE note_id = ?1
             UNION SELECT id FROM assets WHERE owning_note_id = ?1",
        )?;
        let rows = stmt.query_map(params![note_id], |r| r.get::<_, String>(0))?;
        for row in rows {
            asset_ids.insert(row?);
        }
    }
    for asset_id in asset_ids {
        let asset = conn.query_row(
            "SELECT id, owning_note_id, mime_type, bytes, size, created,
                    space_id, content_hash
               FROM assets WHERE id = ?1",
            params![asset_id],
            |r| {
                Ok(RehomeAsset {
                    id: r.get(0)?,
                    owner: r.get(1)?,
                    mime_type: r.get(2)?,
                    bytes: r.get(3)?,
                    size: r.get(4)?,
                    created: r.get(5)?,
                    space_id: r.get(6)?,
                    content_hash: r.get(7)?,
                })
            },
        )?;
        if asset.space_id == crate::spaces::id(target_scope) {
            continue;
        }
        let mut refs: Vec<String> = {
            let mut stmt = conn.prepare("SELECT note_id FROM asset_refs WHERE asset_id = ?1")?;
            let rows = stmt.query_map(params![asset.id], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        // Older sync payloads may have only the creator anchor.
        if refs.is_empty() {
            if let Some(owner) = asset.owner.as_ref() {
                crate::assets::add_ref(conn, &asset.id, owner)?;
                refs.push(owner.clone());
            }
        }
        let moving_refs: Vec<&String> = refs
            .iter()
            .filter(|id| moving.contains(id.as_str()))
            .collect();
        if moving_refs.is_empty() {
            continue;
        }
        let stationary: Vec<&String> = refs
            .iter()
            .filter(|id| !moving.contains(id.as_str()))
            .collect();
        let now = crate::time::now_ms();

        if stationary.is_empty() {
            // Keep existing ids stable, including identical destination blobs.
            crate::sync_items::retire(conn, "asset", &asset.id)?;
            conn.execute(
                "UPDATE assets SET owning_note_id = ?1, space_id = ?2,
                        modified = ?3, rev = rev + 1, claim = 'home' WHERE id = ?4",
                params![
                    moving_refs[0],
                    crate::spaces::id(target_scope),
                    now,
                    asset.id
                ],
            )?;
            continue;
        }

        let target_id = match find_asset_in_scope(conn, target_scope, &asset.content_hash)? {
            Some(id) => id,
            None => {
                let id = format!("asset_{}", uuid::Uuid::new_v4());
                conn.execute(
                    "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created,
                                        modified, space_id, content_hash)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params![
                        id,
                        moving_refs[0],
                        asset.mime_type,
                        asset.bytes,
                        asset.size,
                        asset.created,
                        now,
                        crate::spaces::id(target_scope),
                        asset.content_hash
                    ],
                )?;
                id
            }
        };
        for note_id in moving_refs {
            rewrite_note_asset_id(conn, note_id, &asset.id, &target_id)?;
            record_asset_remap(conn, note_id, &asset.id, &target_id)?;
            conn.execute(
                "DELETE FROM asset_refs WHERE asset_id = ?1 AND note_id = ?2",
                params![asset.id, note_id],
            )?;
            crate::assets::add_ref(conn, &target_id, note_id)?;
        }
        if asset.owner.as_deref().is_none_or(|id| moving.contains(id)) {
            conn.execute(
                "UPDATE assets SET owning_note_id = ?1, modified = ?2, rev = rev + 1 WHERE id = ?3",
                params![stationary[0], now, asset.id],
            )?;
        }
    }
    take_back_left_items(conn, "assets", "asset")
}

pub fn record_asset_remap(
    conn: &Connection,
    note_id: &str,
    old_id: &str,
    new_id: &str,
) -> AppResult<()> {
    // Carry older aliases forward before the old destination is deleted.
    conn.execute(
        "UPDATE asset_id_remaps SET new_asset_id = ?1
          WHERE note_id = ?2 AND new_asset_id = ?3",
        params![new_id, note_id, old_id],
    )?;
    conn.execute(
        "INSERT INTO asset_id_remaps(note_id, old_asset_id, new_asset_id)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(note_id, old_asset_id)
         DO UPDATE SET new_asset_id = excluded.new_asset_id",
        params![note_id, old_id, new_id],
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

pub fn rewrite_note_asset_id(
    conn: &Connection,
    note_id: &str,
    old_id: &str,
    new_id: &str,
) -> AppResult<()> {
    let (body, state): (String, Option<Vec<u8>>) = conn.query_row(
        "SELECT body, yrs_state FROM notes WHERE id = ?1",
        params![note_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let rewritten_body = body.replace(old_id, new_id);
    let rewritten_state =
        state.map(|bytes| crate::yrs_doc::replace_asset_id(&bytes, old_id, new_id));
    conn.execute(
        "UPDATE notes SET body = ?1, yrs_state = ?2, rev = rev + 1 WHERE id = ?3",
        params![rewritten_body, rewritten_state, note_id],
    )?;
    crate::history::rewrite_asset_id_in_snapshots(conn, note_id, old_id, new_id)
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
