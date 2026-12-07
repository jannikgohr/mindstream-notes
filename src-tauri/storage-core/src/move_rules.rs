//! Which local moves the store accepts. Every move path asks
//! [`ensure_move_allowed`] before it writes anything.
//!
//! The app's pickers and drag and drop ask the same questions in
//! `src/lib/stores/move-rules.ts`, plus one of their own: the UI keeps a move
//! inside the vault (with the folders you share) or inside one folder shared
//! with you. The store accepts moves between those, because sync applies a
//! member's linked moves between spaces. `move_rules/cases.json` holds the
//! cases both sides test against.
use crate::error::{AppError, AppResult};
use crate::tree_batch::{collection_is_under, TreeItemRef};
use rusqlite::{params, Connection};

fn refuse(reason: &'static str, message: &str) -> AppError {
    AppError::Refused {
        reason,
        message: message.into(),
    }
}

fn into_itself() -> AppError {
    refuse(
        "move_into_itself",
        "A folder can't be moved into itself or one of its descendants.",
    )
}

fn read_only() -> AppError {
    refuse("move_read_only", "This shared folder is read-only.")
}

/// Refuse a move of `items` into `target` (`None`: the top of the vault)
/// that would break the rules of spaces. A target that does not exist is left
/// to the caller, which reports it as not found.
pub fn ensure_move_allowed(
    conn: &Connection,
    items: &[TreeItemRef],
    target: Option<&str>,
) -> AppResult<()> {
    let target_is_received = match target {
        Some(id) => folder_is_in_received_space(conn, id)?,
        None => false,
    };
    for item in items {
        match item {
            TreeItemRef::Folder { id } => {
                if let Some(target) = target {
                    if target == id || collection_is_under(conn, target, id)? {
                        return Err(into_itself());
                    }
                }
                if is_received_share_top(conn, id)? {
                    return Err(refuse(
                        "move_share_top",
                        "Only its owner can move a shared folder.",
                    ));
                }
                writable(crate::sharing::ensure_subtree_writable(conn, id))?;
                // A share's top keeps a parent in another space on its
                // owner's devices only, so it can't sit in someone else's.
                if target_is_received && holds_share_top(conn, id)? {
                    return Err(refuse(
                        "move_nested_share",
                        "A folder you share can't go inside a folder shared with you.",
                    ));
                }
            }
            TreeItemRef::Note { id } => writable(crate::sharing::ensure_note_writable(conn, id))?,
        }
    }
    writable(crate::sharing::ensure_parent_writable(conn, target))
}

/// The read-only checks of [`crate::sharing`] say no with `InvalidArg`,
/// which the app does not show. A move refuses with a reason it shows.
fn writable(check: AppResult<()>) -> AppResult<()> {
    match check {
        Err(AppError::InvalidArg(_)) => Err(read_only()),
        other => other,
    }
}

fn folder_is_in_received_space(conn: &Connection, id: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM collections c JOIN spaces s ON s.id = c.space_id
                        WHERE c.id = ?1 AND s.kind = 'shared' AND s.shared_by_me = 0)",
        params![id],
        |r| r.get(0),
    )?)
}

fn is_received_share_top(conn: &Connection, id: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM collections c JOIN spaces s ON s.id = c.space_id
                        WHERE c.id = ?1 AND c.anchor = 1 AND s.shared_by_me = 0)",
        params![id],
        |r| r.get(0),
    )?)
}

/// Whether the folder `id` is the top of a share or has one inside it.
fn holds_share_top(conn: &Connection, id: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        "WITH RECURSIVE subtree(id) AS (
            SELECT ?1
            UNION
            SELECT c.id FROM collections c JOIN subtree s ON c.parent_collection_id = s.id
         ) SELECT EXISTS(SELECT 1 FROM collections c JOIN subtree s ON c.id = s.id
                          WHERE c.anchor = 1)",
        params![id],
        |r| r.get(0),
    )?)
}

#[cfg(test)]
mod tests;
