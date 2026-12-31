//! Batch operations for mixed file-tree selections.

use std::collections::HashSet;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::collections;
use crate::error::{AppError, AppResult};
use crate::notes;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum TreeItemRef {
    Note { id: String },
    Folder { id: String },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct BatchCounts {
    pub notes: usize,
    pub folders: usize,
}

pub fn move_many_items(
    conn: &mut Connection,
    items: Vec<TreeItemRef>,
    target_collection_id: Option<String>,
) -> AppResult<BatchCounts> {
    let tx = conn.transaction()?;
    let items = normalize_items(&tx, items)?;
    validate_target(&tx, target_collection_id.as_deref())?;
    crate::move_rules::ensure_move_allowed(&tx, &items, target_collection_id.as_deref())?;

    let now = crate::time::now_ms();
    let mut counts = BatchCounts {
        notes: 0,
        folders: 0,
    };
    for item in items {
        match item {
            TreeItemRef::Note { id } => {
                move_note(&tx, &id, target_collection_id.as_deref(), now)?;
                counts.notes += 1;
            }
            TreeItemRef::Folder { id } => {
                move_folder(&tx, &id, target_collection_id.as_deref(), now)?;
                counts.folders += 1;
            }
        }
    }
    tx.commit()?;
    Ok(counts)
}

/// Put items in the trash where they are. What is in a trashed folder goes
/// with it.
pub fn trash_many_items(conn: &mut Connection, items: Vec<TreeItemRef>) -> AppResult<BatchCounts> {
    let tx = conn.transaction()?;
    let items = normalize_items(&tx, items)?;
    for item in &items {
        match item {
            TreeItemRef::Note { id } => crate::sharing::ensure_note_writable(&tx, id)?,
            TreeItemRef::Folder { id } => crate::sharing::ensure_subtree_writable(&tx, id)?,
        }
    }
    let now = crate::time::now_ms();
    let mut counts = BatchCounts {
        notes: 0,
        folders: 0,
    };
    for item in items {
        match item {
            TreeItemRef::Note { id } => {
                trash_row(&tx, "notes", &id, now)?;
                counts.notes += 1;
            }
            TreeItemRef::Folder { id } => {
                trash_row(&tx, "collections", &id, now)?;
                counts.folders += 1;
            }
        }
    }
    tx.commit()?;
    Ok(counts)
}

/// Mark the row `id` of `table` as trashed. A row already in the trash keeps
/// the time it went there, which the retention sweep counts from. That time is
/// no earlier than the last sync, as this device's clock may be behind.
pub fn trash_row(conn: &Connection, table: &str, id: &str, now: i64) -> AppResult<()> {
    let was_trashed: bool = conn.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id = ?1 AND trashed_at IS NOT NULL)"),
        params![id],
        |r| r.get(0),
    )?;
    let changed = conn.execute(
        &format!(
            "UPDATE {table}
                SET trashed_at = COALESCE(trashed_at, MAX(?1, IFNULL(
                        (SELECT synced_at FROM trash_retention), 0))),
                    modified = ?1, rev = rev + 1
              WHERE id = ?2"
        ),
        params![now, id],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("{table} {id}")));
    }
    crate::moves::moved(conn, table, id)?;
    if table == "collections" && !was_trashed {
        crate::restored::trashed(conn, id)?;
    }
    Ok(())
}

/// Take items out of the trash. Each stays in its folder, or goes to the top
/// of its space when that folder is gone, in the trash, or in another space.
/// No item changes space. A selected folder is restored before what was
/// selected in it, so that stays in it.
pub fn restore_many_items(
    conn: &mut Connection,
    items: Vec<TreeItemRef>,
) -> AppResult<BatchCounts> {
    let tx = conn.transaction()?;
    let mut seen = HashSet::new();
    let depth = |item: &TreeItemRef| -> AppResult<(bool, usize)> {
        let (note, folder) = match item {
            TreeItemRef::Note { id } => (true, note_parent(&tx, id)?),
            TreeItemRef::Folder { id } => (false, Some(id.clone())),
        };
        let mut depth = 0;
        let mut current = folder;
        let mut up = HashSet::new();
        while let Some(id) = current {
            if !up.insert(id.clone()) {
                break;
            }
            depth += 1;
            current = collection_parent(&tx, &id)?;
        }
        Ok((note, depth))
    };
    let mut keyed = Vec::new();
    for item in items.into_iter().filter(|item| seen.insert(item.clone())) {
        keyed.push((depth(&item)?, item));
    }
    keyed.sort_by_key(|(key, _)| *key);
    let items: Vec<_> = keyed.into_iter().map(|(_, item)| item).collect();
    for item in &items {
        match item {
            TreeItemRef::Note { id } => crate::sharing::ensure_note_writable(&tx, id)?,
            TreeItemRef::Folder { id } => crate::sharing::ensure_subtree_writable(&tx, id)?,
        }
    }

    let now = crate::time::now_ms();
    let mut counts = BatchCounts {
        notes: 0,
        folders: 0,
    };
    for item in items {
        match item {
            TreeItemRef::Note { id } => {
                restore_row(&tx, "notes", &id, now)?;
                counts.notes += 1;
            }
            TreeItemRef::Folder { id } => {
                restore_row(&tx, "collections", &id, now)?;
                counts.folders += 1;
            }
        }
    }
    tx.commit()?;
    Ok(counts)
}

/// Clear the trash mark on the row `id` of `table` and move it to the top of
/// its space if its folder would still hide it. See [`restore_many_items`].
pub fn restore_row(conn: &Connection, table: &str, id: &str, now: i64) -> AppResult<()> {
    let row: Option<(Option<String>, Option<String>, bool)> = conn
        .query_row(
            &format!(
                "SELECT parent_collection_id, space_id, {anchor} FROM {table} WHERE id = ?1",
                anchor = if table == "collections" {
                    "anchor = 1"
                } else {
                    "0"
                }
            ),
            params![id],
            |r| Ok((r.get(0)?, crate::spaces::scope(r.get(1)?), r.get(2)?)),
        )
        .optional()?;
    let Some((parent, scope, anchor)) = row else {
        return Err(AppError::NotFound(format!("{table} {id}")));
    };
    let stays = match parent.as_deref() {
        None => anchor || scope.is_none(),
        Some(parent) => {
            folder_scope(conn, parent)?.is_some_and(|parent_scope| anchor || parent_scope == scope)
                && !crate::trash::collection_is_trashed(conn, parent)?
                && crate::sharing::ensure_parent_writable(conn, Some(parent)).is_ok()
        }
    };
    let target = if stays {
        parent
    } else if anchor {
        None
    } else {
        top_of_space(conn, scope.as_deref())?
    };
    if let Some(top) = target.as_deref().filter(|_| !stays) {
        if crate::trash::collection_is_trashed(conn, top)? {
            return Err(AppError::InvalidArg(
                "restore the shared folder it is in first".into(),
            ));
        }
    }
    let restored = table == "collections" && crate::restored::in_trash(conn, table, id)?;
    let known = restored && crate::restored::in_known_trash(conn, table, id)?;
    conn.execute(
        &format!(
            "UPDATE {table} SET trashed_at = NULL, parent_collection_id = ?1, modified = ?2,
                    rev = rev + 1
              WHERE id = ?3"
        ),
        params![target, now, id],
    )?;
    crate::moves::moved(conn, table, id)?;
    if restored {
        crate::restored::mark(conn, id, known)?;
    }
    Ok(())
}

/// The space of the folder `id`, `None` if there is no such folder.
fn folder_scope(conn: &Connection, id: &str) -> AppResult<Option<Option<String>>> {
    Ok(conn
        .query_row(
            "SELECT space_id FROM collections WHERE id = ?1",
            params![id],
            |r| r.get(0).map(crate::spaces::scope),
        )
        .optional()?)
}

/// The folder at the top of a space: the shared folder itself, or the root
/// (`None`) for the vault.
pub fn top_of_space(conn: &Connection, scope: Option<&str>) -> AppResult<Option<String>> {
    let Some(scope) = scope else {
        return Ok(None);
    };
    Ok(conn
        .query_row(
            "SELECT id FROM collections WHERE space_id = ?1 AND anchor = 1",
            params![scope],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn purge_many_items(conn: &mut Connection, items: Vec<TreeItemRef>) -> AppResult<BatchCounts> {
    let tx = conn.transaction()?;
    let items = normalize_items(&tx, items)?;
    for item in &items {
        match item {
            TreeItemRef::Note { id } => crate::sharing::ensure_note_writable(&tx, id)?,
            TreeItemRef::Folder { id } => crate::sharing::ensure_subtree_writable(&tx, id)?,
        }
    }
    let note_ids: Vec<String> = items
        .iter()
        .filter_map(|item| match item {
            TreeItemRef::Note { id } => Some(id.clone()),
            TreeItemRef::Folder { .. } => None,
        })
        .collect();
    let mut purge = notes::Purge::of(&tx, &note_ids)?;
    let mut counts = BatchCounts {
        notes: 0,
        folders: 0,
    };
    for item in items {
        match item {
            TreeItemRef::Note { id } => {
                purge.note(&tx, &id)?;
                counts.notes += 1;
            }
            TreeItemRef::Folder { id } => {
                collections::delete(&tx, &id)?;
                counts.folders += 1;
            }
        }
    }
    tx.commit()?;
    Ok(counts)
}

pub fn validate_target(conn: &Connection, target_collection_id: Option<&str>) -> AppResult<()> {
    let Some(target_id) = target_collection_id else {
        return Ok(());
    };
    let exists = conn
        .query_row(
            "SELECT 1 FROM collections WHERE id = ?1",
            params![target_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if exists {
        Ok(())
    } else {
        Err(AppError::NotFound(format!("collection {target_id}")))
    }
}

pub fn move_note(
    conn: &Connection,
    id: &str,
    target_collection_id: Option<&str>,
    now: i64,
) -> AppResult<()> {
    let was_in = crate::moves::folder_of(conn, "notes", id)?;
    let changed = conn.execute(
        "UPDATE notes
         SET parent_collection_id = ?1, modified = ?2, rev = rev + 1
         WHERE id = ?3",
        params![target_collection_id, now, id],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("note {id}")));
    }
    if !rehome_note_if_scope_changed(conn, id, target_collection_id)? {
        crate::moves::moved_within(conn, "notes", id, was_in.as_deref())?;
    }
    Ok(())
}

/// Re-home a note (and its assets) when a batch move crosses a share-scope
/// boundary. Mirrors the single-note path in `notes::update` — the batch path
/// writes its own reparent SQL, so it needs the same scope-follow logic.
pub fn rehome_note_if_scope_changed(
    conn: &Connection,
    id: &str,
    target_collection_id: Option<&str>,
) -> AppResult<bool> {
    let new_scope = match target_collection_id {
        Some(parent) => crate::sharing::collection_scope(conn, parent)?,
        None => None,
    };
    let old_scope = crate::sharing::note_scope(conn, id)?;
    if new_scope != old_scope {
        crate::sharing::rehome_note_subtree(conn, id, new_scope.as_deref())?;
    }
    Ok(new_scope != old_scope)
}

pub fn move_folder(
    conn: &Connection,
    id: &str,
    target_collection_id: Option<&str>,
    now: i64,
) -> AppResult<()> {
    let was_in = crate::moves::folder_of(conn, "collections", id)?;
    crate::restored::moving(conn, id)?;
    let changed = conn.execute(
        "UPDATE collections
         SET parent_collection_id = ?1, modified = ?2, rev = rev + 1
         WHERE id = ?3",
        params![target_collection_id, now, id],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("collection {id}")));
    }
    // Follow the destination's scope, unless this folder is itself a share
    // anchor (its scope is fixed by the share). Mirrors `collections::update`.
    if !crate::sharing::is_share_anchor(conn, id)? {
        let new_scope = match target_collection_id {
            Some(parent) => crate::sharing::collection_scope(conn, parent)?,
            None => None,
        };
        let old_scope = crate::sharing::collection_scope(conn, id)?;
        if new_scope != old_scope {
            crate::sharing::rehome_folder_subtree(conn, id, new_scope.as_deref())?;
        } else {
            crate::moves::moved_within(conn, "collections", id, was_in.as_deref())?;
        }
    }
    Ok(())
}

pub fn normalize_items(conn: &Connection, items: Vec<TreeItemRef>) -> AppResult<Vec<TreeItemRef>> {
    let selected_folders: HashSet<String> = items
        .iter()
        .filter_map(|item| match item {
            TreeItemRef::Folder { id } => Some(id.clone()),
            TreeItemRef::Note { .. } => None,
        })
        .collect();
    let mut seen = HashSet::new();
    let mut normalized = Vec::new();

    for item in items {
        let key = match &item {
            TreeItemRef::Note { id } => format!("n:{id}"),
            TreeItemRef::Folder { id } => format!("f:{id}"),
        };
        if !seen.insert(key) {
            continue;
        }
        if item_is_covered_by_selected_folder(conn, &item, &selected_folders)? {
            continue;
        }
        normalized.push(item);
    }

    Ok(normalized)
}

pub fn item_is_covered_by_selected_folder(
    conn: &Connection,
    item: &TreeItemRef,
    selected_folders: &HashSet<String>,
) -> AppResult<bool> {
    match item {
        TreeItemRef::Folder { id } => {
            let Some(parent) = collection_parent(conn, id)? else {
                return Ok(false);
            };
            collection_or_ancestor_is_selected(conn, &parent, selected_folders)
        }
        TreeItemRef::Note { id } => {
            let Some(parent) = note_parent(conn, id)? else {
                return Ok(false);
            };
            collection_or_ancestor_is_selected(conn, &parent, selected_folders)
        }
    }
}

pub fn collection_or_ancestor_is_selected(
    conn: &Connection,
    collection_id: &str,
    selected_folders: &HashSet<String>,
) -> AppResult<bool> {
    let mut current = Some(collection_id.to_string());
    let mut seen = HashSet::new();
    while let Some(id) = current {
        if !seen.insert(id.clone()) {
            return Ok(false);
        }
        if selected_folders.contains(&id) {
            return Ok(true);
        }
        current = collection_parent(conn, &id)?;
    }
    Ok(false)
}

pub fn collection_is_under(
    conn: &Connection,
    collection_id: &str,
    ancestor_id: &str,
) -> AppResult<bool> {
    let mut current = Some(collection_id.to_string());
    let mut seen = HashSet::new();
    while let Some(id) = current {
        if !seen.insert(id.clone()) {
            return Ok(false);
        }
        if id == ancestor_id {
            return Ok(true);
        }
        current = collection_parent(conn, &id)?;
    }
    Ok(false)
}

pub fn collection_parent(conn: &Connection, collection_id: &str) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT parent_collection_id FROM collections WHERE id = ?1",
            params![collection_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

pub fn note_parent(conn: &Connection, note_id: &str) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT parent_collection_id FROM notes WHERE id = ?1",
            params![note_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}
