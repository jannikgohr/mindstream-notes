//! The batch operations of [`crate::tree_batch`] as the window runs them:
//! each answers with the rows of the file tree it changed, so that the window
//! does not read every note again to show one of them moved.

use rusqlite::{params, Connection};
use serde::Serialize;

use crate::collections::{self, Collection};
use crate::error::AppResult;
use crate::notes::{self, NoteSummary};
use crate::tree_batch::{self, BatchCounts, TreeItemRef};

#[derive(Debug, Clone, Serialize)]
pub struct TreeChange {
    #[serde(flatten)]
    pub counts: BatchCounts,
    /// The rows that differ, as `load_tree` gives them now. What is only
    /// inside a trashed or moved folder has not changed itself.
    pub changed: Changed,
    pub removed: Removed,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Changed {
    pub collections: Vec<Collection>,
    pub notes: Vec<NoteSummary>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Removed {
    pub collections: Vec<String>,
    pub notes: Vec<String>,
}

pub fn trash_many(conn: &mut Connection, items: Vec<TreeItemRef>) -> AppResult<TreeChange> {
    let counts = tree_batch::trash_many_items(conn, items.clone())?;
    changed(conn, counts, &items)
}

pub fn restore_many(conn: &mut Connection, items: Vec<TreeItemRef>) -> AppResult<TreeChange> {
    let counts = tree_batch::restore_many_items(conn, items.clone())?;
    changed(conn, counts, &items)
}

pub fn move_many(
    conn: &mut Connection,
    items: Vec<TreeItemRef>,
    target_collection_id: Option<String>,
) -> AppResult<TreeChange> {
    let was_in = spaces(conn, &items)?;
    let counts = tree_batch::move_many_items(conn, items.clone(), target_collection_id)?;
    let mut rows = items.clone();
    // A folder that goes to another space takes what is in it along, and
    // each of those rows says which space it is in.
    for ((item, before), after) in items.iter().zip(was_in).zip(spaces(conn, &items)?) {
        if let (TreeItemRef::Folder { id }, true) = (item, before != after) {
            rows.extend(inside(conn, id)?);
        }
    }
    changed(conn, counts, &rows)
}

pub fn purge_many(conn: &mut Connection, items: Vec<TreeItemRef>) -> AppResult<TreeChange> {
    let mut gone = items.clone();
    for item in &items {
        if let TreeItemRef::Folder { id } = item {
            gone.extend(inside(conn, id)?);
        }
    }
    let counts = tree_batch::purge_many_items(conn, items)?;
    let mut removed = Removed::default();
    for item in gone {
        match item {
            TreeItemRef::Note { id } => removed.notes.push(id),
            TreeItemRef::Folder { id } => removed.collections.push(id),
        }
    }
    Ok(TreeChange {
        counts,
        changed: Changed::default(),
        removed,
    })
}

fn changed(conn: &Connection, counts: BatchCounts, rows: &[TreeItemRef]) -> AppResult<TreeChange> {
    let mut changed = Changed::default();
    for row in rows {
        match row {
            TreeItemRef::Note { id } => changed.notes.push(notes::summary(conn, id)?),
            TreeItemRef::Folder { id } => changed.collections.push(collections::get(conn, id)?),
        }
    }
    Ok(TreeChange {
        counts,
        changed,
        removed: Removed::default(),
    })
}

/// The space each folder of `items` is in, `None` for a note.
fn spaces(conn: &Connection, items: &[TreeItemRef]) -> AppResult<Vec<Option<String>>> {
    items
        .iter()
        .map(|item| match item {
            TreeItemRef::Note { .. } => Ok(None),
            TreeItemRef::Folder { id } => Ok(Some(collections::get(conn, id)?.space_id)),
        })
        .collect()
}

/// Every folder and note in the folder `id`, at any depth.
fn inside(conn: &Connection, id: &str) -> AppResult<Vec<TreeItemRef>> {
    let mut stmt = conn.prepare(
        "WITH RECURSIVE inside(id) AS (
             SELECT ?1
             UNION
             SELECT c.id FROM collections c JOIN inside i ON c.parent_collection_id = i.id
         )
         SELECT id, 1 FROM inside WHERE id != ?1
         UNION ALL
         SELECT n.id, 0 FROM notes n JOIN inside i ON n.parent_collection_id = i.id",
    )?;
    let rows = stmt.query_map(params![id], |r| {
        let id = r.get(0)?;
        Ok(if r.get(1)? {
            TreeItemRef::Folder { id }
        } else {
            TreeItemRef::Note { id }
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests;
