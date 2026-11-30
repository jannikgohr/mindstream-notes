//! Batch operations for mixed file-tree selections.

use std::collections::HashSet;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::collections::{self, TRASH_ID};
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
    for item in &items {
        match item {
            TreeItemRef::Note { id } => crate::sharing::ensure_note_writable(&tx, id)?,
            TreeItemRef::Folder { id } => crate::sharing::ensure_subtree_writable(&tx, id)?,
        }
    }
    validate_target(&tx, target_collection_id.as_deref())?;
    crate::sharing::ensure_parent_writable(&tx, target_collection_id.as_deref())?;
    for item in &items {
        if let TreeItemRef::Folder { id } = item {
            validate_folder_move(&tx, id, target_collection_id.as_deref())?;
        }
    }

    let now = Utc::now().to_rfc3339();
    let mut counts = BatchCounts {
        notes: 0,
        folders: 0,
    };
    for item in items {
        match item {
            TreeItemRef::Note { id } => {
                move_note(&tx, &id, target_collection_id.as_deref(), &now)?;
                counts.notes += 1;
            }
            TreeItemRef::Folder { id } => {
                move_folder(&tx, &id, target_collection_id.as_deref(), &now)?;
                counts.folders += 1;
            }
        }
    }
    tx.commit()?;
    Ok(counts)
}

/// Take items out of the trash, each back into the folder it was in when it
/// went there. An item goes to the root instead when that folder is gone,
/// is in the trash itself, or can no longer be written to, and when it went
/// to the trash before the folder was recorded.
pub fn restore_many_items(
    conn: &mut Connection,
    items: Vec<TreeItemRef>,
) -> AppResult<BatchCounts> {
    let tx = conn.transaction()?;
    let items = normalize_items(&tx, items)?;
    for item in &items {
        match item {
            TreeItemRef::Note { id } => crate::sharing::ensure_note_writable(&tx, id)?,
            TreeItemRef::Folder { id } => {
                crate::sharing::ensure_subtree_writable(&tx, id)?;
                validate_folder_move(&tx, id, None)?;
            }
        }
    }

    let now = Utc::now().to_rfc3339();
    let mut counts = BatchCounts {
        notes: 0,
        folders: 0,
    };
    for item in items {
        match item {
            TreeItemRef::Note { id } => {
                let target = restore_target(&tx, trashed_from(&tx, "notes", &id)?, None)?;
                move_note(&tx, &id, target.as_deref(), &now)?;
                counts.notes += 1;
            }
            TreeItemRef::Folder { id } => {
                let target =
                    restore_target(&tx, trashed_from(&tx, "collections", &id)?, Some(&id))?;
                move_folder(&tx, &id, target.as_deref(), &now)?;
                counts.folders += 1;
            }
        }
    }
    tx.commit()?;
    Ok(counts)
}

/// Where an item was when it went to the trash. `None` for the root.
pub fn trashed_from(conn: &Connection, table: &str, id: &str) -> AppResult<Option<String>> {
    let sql = format!("SELECT trashed_from FROM {table} WHERE id = ?1");
    Ok(conn
        .query_row(&sql, params![id], |row| row.get::<_, Option<String>>(0))
        .optional()?
        .flatten())
}

/// The folder to restore into: `origin` when an item can still go there,
/// otherwise the root. `folder` is the folder being restored, if it is one.
pub fn restore_target(
    conn: &Connection,
    origin: Option<String>,
    folder: Option<&str>,
) -> AppResult<Option<String>> {
    let Some(origin) = origin else {
        return Ok(None);
    };
    let usable = validate_target(conn, Some(&origin)).is_ok()
        && !collection_is_under(conn, &origin, TRASH_ID)?
        && crate::sharing::ensure_parent_writable(conn, Some(&origin)).is_ok()
        && folder.is_none_or(|folder| validate_folder_move(conn, folder, Some(&origin)).is_ok());
    Ok(usable.then_some(origin))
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
    let mut counts = BatchCounts {
        notes: 0,
        folders: 0,
    };
    for item in items {
        match item {
            TreeItemRef::Note { id } => {
                notes::purge(&tx, &id)?;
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

pub fn validate_folder_move(
    conn: &Connection,
    folder_id: &str,
    target_collection_id: Option<&str>,
) -> AppResult<()> {
    if folder_id == TRASH_ID {
        return Err(AppError::InvalidArg(
            "the trash collection cannot be modified".into(),
        ));
    }
    let Some(target_id) = target_collection_id else {
        return Ok(());
    };
    if target_id == folder_id {
        return Err(AppError::InvalidArg(
            "cannot move a collection into itself".into(),
        ));
    }
    if collection_is_under(conn, target_id, folder_id)? {
        return Err(AppError::InvalidArg(
            "cannot move a collection into one of its descendants".into(),
        ));
    }
    Ok(())
}

pub fn move_note(
    conn: &Connection,
    id: &str,
    target_collection_id: Option<&str>,
    now: &str,
) -> AppResult<()> {
    let was_in = crate::placements::folder_of(conn, "notes", id)?;
    let changed = conn.execute(
        "UPDATE notes
         SET parent_collection_id = ?1, modified = ?2, dirty = 1
         WHERE id = ?3",
        params![target_collection_id, now, id],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("note {id}")));
    }
    collections::stamp_trashed_at_on_parent_change(
        conn,
        crate::collections::TrashTable::Notes,
        id,
        target_collection_id,
        now,
    )?;
    if !rehome_note_if_scope_changed(conn, id, target_collection_id)? {
        crate::placements::moved_within(conn, "notes", id, was_in.as_deref())?;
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
    now: &str,
) -> AppResult<()> {
    let was_in = crate::placements::folder_of(conn, "collections", id)?;
    let changed = conn.execute(
        "UPDATE collections
         SET parent_collection_id = ?1, modified = ?2, dirty = 1
         WHERE id = ?3",
        params![target_collection_id, now, id],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("collection {id}")));
    }
    collections::stamp_trashed_at_on_parent_change(
        conn,
        crate::collections::TrashTable::Collections,
        id,
        target_collection_id,
        now,
    )?;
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
            crate::placements::moved_within(conn, "collections", id, was_in.as_deref())?;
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
