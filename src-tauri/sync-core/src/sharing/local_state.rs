//! The SQLite side of sharing: stamping local rows with their scope,
//! re-homing subtrees into a scope, and reading back share state.

use super::*;

/// Record the space of a folder this account has just shared, and mark the
/// local root folder as its top. `scope` is the uid of the shared
/// collection. Whoever shares a folder is its admin.
pub(super) fn record_outgoing_share(
    conn: &Connection,
    collection_id: &str,
    scope: &str,
    owner: Option<&str>,
) -> AppResult<()> {
    let now = mindstream_storage_core::time::now_ms();
    let role_db = share_access_level_to_db(ShareAccessLevel::Admin);
    mindstream_storage_core::spaces::add_shared(conn, scope)?;
    conn.execute(
        "UPDATE spaces SET role = ?2, owner = ?3, shared_by_me = 1 WHERE id = ?1",
        params![scope, role_db, owner],
    )?;
    conn.execute(
        "UPDATE collections SET space_id = ?1, anchor = 1, modified = ?2 WHERE id = ?3",
        params![scope, now, collection_id],
    )?;
    Ok(())
}

/// Move a folder into its shared collection on this device: stamp every
/// folder, note and attachment under it with the scope and detach it from
/// where it was, so the next sync creates it there. `created` says the
/// collection was made just now, which is when the folder's root is marked
/// as shared by this account.
///
/// A folder that was shared already is in its collection, and what was
/// added to it since inherited the scope as it was added. There is nothing
/// to move then, and moving it anyway would delete and recreate every item
/// for every member.
pub(super) fn move_into_space(
    conn: &Connection,
    collection_id: &str,
    scope: &str,
    created: bool,
    owner: Option<&str>,
) -> AppResult<()> {
    mindstream_storage_core::spaces::add_shared(conn, scope)?;
    if created || subtree_outside_scope(conn, collection_id, scope)? {
        rehome_folder_subtree(conn, collection_id, Some(scope))?;
    }
    if created {
        record_outgoing_share(conn, collection_id, scope, owner)?;
    }
    Ok(())
}

/// Whether anything under a folder, the folder included, is tagged with
/// something other than `scope`. Rows added to a shared folder inherit its
/// scope as they are added, so this is false for a folder that has been
/// shared all along, and inviting someone else then has nothing to move.
/// A folder inside that is the top of a share of its own does not count, with
/// what is in it: a move leaves it where it is.
pub(super) fn subtree_outside_scope(
    conn: &Connection,
    root_folder_id: &str,
    scope: &str,
) -> AppResult<bool> {
    Ok(conn.query_row(
        "WITH RECURSIVE subtree(id) AS (
            SELECT ?1
            UNION ALL
            SELECT c.id FROM collections c JOIN subtree s ON c.parent_collection_id = s.id
             WHERE c.anchor = 0
        )
        SELECT EXISTS(
            SELECT 1 FROM collections
             WHERE id IN (SELECT id FROM subtree) AND space_id != ?2
        ) OR EXISTS(
            SELECT 1 FROM notes
             WHERE parent_collection_id IN (SELECT id FROM subtree)
               AND space_id != ?2
        )",
        params![root_folder_id, scope],
        |row| row.get(0),
    )?)
}

/// Reverse a share on the owner's side, locally: re-home the folder's subtree
/// from its shared scope back into the vault (so the owner keeps the content as a
/// personal folder), and stop marking the folder as the top of a share. The caller
/// revokes the server-side scope collections separately. Pure DB mutation, so it
/// is unit-testable without a server.
pub(super) fn detach_owner_share(conn: &Connection, root_folder_id: &str) -> AppResult<()> {
    let now = mindstream_storage_core::time::now_ms();
    conn.execute(
        "UPDATE collections SET anchor = 0, modified = ?1 WHERE id = ?2",
        params![now, root_folder_id],
    )?;
    if collection_scope(conn, root_folder_id)?.is_some() {
        // Subtree home to the vault: retires the shared rows' items, moves
        // the subtree to the vault, and marks it for the vault push.
        rehome_folder_subtree(conn, root_folder_id, None)?;
    }
    Ok(())
}

/// Re-home a folder subtree into `target_scope` (`None` = the vault).
///
/// For every folder under `root_folder_id` (inclusive) and every note/asset
/// beneath them: retire the item it has (`sync_items`), which stays in the
/// space it is in, then stamp the target scope and mark the row so the next
/// sync creates it fresh in the target collection. This is the "one home"
/// model — a row lives only in its scope collection. Idempotent: rows
/// already at the target have no item and so retire none.
///
/// Callers must only invoke this when the scope actually changes; it always
/// detaches + repushes, which is wasted churn when source == target. Callers
/// must also skip folders that are themselves a share anchor (`anchor` set) —
/// a share root's scope is defined by the share, not by where it sits in the
/// owner's tree, so moving it around must not strip the scope.
///
/// Transient window: this is a detach-then-repush, so a *second* owner device
/// that syncs after the source delete lands but before the row becomes a
/// reachable member of the target scope briefly sees the subtree empty. It
/// self-heals once the device pulls the re-homed rows; no data is lost.
///
/// Refuses a shared target while a demo note is in the subtree, before
/// changing anything (see [`crate::demo_notes`]).
pub(crate) fn rehome_folder_subtree(
    conn: &Connection,
    root_folder_id: &str,
    target_scope: Option<&str>,
) -> AppResult<()> {
    mindstream_storage_core::sharing::rehome_folder_subtree(conn, root_folder_id, target_scope)
}

#[cfg(test)]
pub fn rehome_note_subtree(
    conn: &Connection,
    note_id: &str,
    target_scope: Option<&str>,
) -> AppResult<()> {
    mindstream_storage_core::sharing::rehome_note_subtree(conn, note_id, target_scope)
}

pub fn collection_scope(conn: &Connection, id: &str) -> AppResult<Option<String>> {
    mindstream_storage_core::sharing::collection_scope(conn, id)
}

/// The folder is inside a shared one.
const REASON_INSIDE_SHARE: &str = "inside_shared_folder";

/// The space a command that changes a share acts on, `None` for a folder
/// that is not shared. A share is changed at its top folder only: everything
/// in it has the same space, so from a folder inside the command would act
/// on the whole share while naming a part of it.
pub(super) fn scope_to_change(conn: &Connection, id: &str) -> AppResult<Option<String>> {
    let Some(scope) = collection_scope(conn, id)? else {
        return Ok(None);
    };
    if mindstream_storage_core::sharing::is_share_anchor(conn, id)? {
        return Ok(Some(scope));
    }
    let name = crate::collections::get(conn, id)?.name;
    let top: Option<String> = conn
        .query_row(
            "SELECT name FROM collections WHERE space_id = ?1 AND anchor = 1",
            params![scope],
            |r| r.get(0),
        )
        .optional()?;
    let (inside, whole) = match top {
        Some(top) => (format!("the shared folder \"{top}\""), format!("\"{top}\"")),
        None => ("a shared folder".into(), "that folder".into()),
    };
    Err(AppError::Refused {
        reason: REASON_INSIDE_SHARE,
        message: format!(
            "\"{name}\" is inside {inside}, which is shared as a whole. \
             Choose {whole}, or move \"{name}\" out of it first."
        ),
    })
}

#[cfg(test)]
pub fn note_scope(conn: &Connection, id: &str) -> AppResult<Option<String>> {
    mindstream_storage_core::sharing::note_scope(conn, id)
}

#[cfg(test)]
pub fn is_share_anchor(conn: &Connection, id: &str) -> AppResult<bool> {
    mindstream_storage_core::sharing::is_share_anchor(conn, id)
}

pub(super) fn local_share_state(
    conn: &Connection,
    collection_id: &str,
) -> AppResult<CollectionShareState> {
    conn.query_row(
        &format!(
            "SELECT {} FROM collections c {} WHERE c.id = ?1",
            mindstream_storage_core::collections::COLUMNS,
            mindstream_storage_core::collections::SPACE_JOIN
        ),
        params![collection_id],
        |row| {
            let role: Option<String> = row.get("shared_role")?;
            Ok(CollectionShareState {
                collection_id: row.get("id")?,
                share_id: row.get("share_id")?,
                shared_role: role.as_deref().and_then(share_access_level_from_db),
                shared_owner: row.get("shared_owner")?,
                shared_by_me: row.get::<_, i64>("shared_by_me")? != 0,
                members: Vec::new(),
                outgoing_invitations: Vec::new(),
            })
        },
    )
    .optional()?
    .ok_or_else(|| AppError::NotFound(format!("collection {collection_id}")))
}

pub(crate) fn share_access_level_to_db(value: ShareAccessLevel) -> &'static str {
    match value {
        ShareAccessLevel::ReadOnly => "read_only",
        ShareAccessLevel::ReadWrite => "read_write",
        ShareAccessLevel::Admin => "admin",
    }
}

pub(super) fn share_access_level_from_db(value: &str) -> Option<ShareAccessLevel> {
    match value {
        "read_only" => Some(ShareAccessLevel::ReadOnly),
        "read_write" => Some(ShareAccessLevel::ReadWrite),
        "admin" => Some(ShareAccessLevel::Admin),
        _ => None,
    }
}
