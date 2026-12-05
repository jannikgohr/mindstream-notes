//! Items of a kind a later version of the app added.
//!
//! A later version may put items of a new kind into a space: templates,
//! saved searches, settings. This version has nothing to do with them, so
//! a pull passes them over without a word, deleted ones included, and
//! never pushes or deletes one. Unlike an item that does not read
//! (`quarantine`), nothing is wrong with them.
//!
//! A space remembers the types it passed over. A version that knows one of
//! them pulls that space from the start once, which brings the items it
//! passed over before.

use super::*;

/// The type an item's metadata names when this version does not know it.
/// Only the type has to read: the rest is the later version's to define.
pub(super) fn later_type(item: &impl quarantine::Remote) -> Option<String> {
    #[derive(Deserialize)]
    struct Typed {
        #[serde(rename = "type")]
        item_type: Option<String>,
    }
    let raw = item.meta_raw().ok()?;
    let typed: Typed = rmp_serde::from_slice(&raw).ok()?;
    typed
        .item_type
        .filter(|t| ItemKind::from_item_type(Some(t)).is_none())
}

fn passed_over(conn: &Connection, space: &str) -> AppResult<Vec<String>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT passed_over FROM spaces WHERE id = ?1",
            params![space],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Ok(raw
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

/// Remember that a pull of `scope` passed over an item of `item_type`.
pub(super) fn pass_over(conn: &Connection, scope: Option<&str>, item_type: &str) -> AppResult<()> {
    let space = spaces::id(scope);
    let mut types = passed_over(conn, space)?;
    if types.iter().any(|t| t == item_type) {
        return Ok(());
    }
    types.push(item_type.to_string());
    let types = serde_json::to_string(&types)
        .map_err(|e| AppError::InvalidArg(format!("encode passed-over types: {e}")))?;
    conn.execute(
        "UPDATE spaces SET passed_over = ?2 WHERE id = ?1",
        params![space, types],
    )?;
    Ok(())
}

/// A pull of `scope` from the start meets again whatever is still there.
pub(super) fn forget(conn: &Connection, scope: Option<&str>) -> AppResult<()> {
    conn.execute(
        "UPDATE spaces SET passed_over = NULL WHERE id = ?1",
        params![spaces::id(scope)],
    )?;
    Ok(())
}

/// Pull every space from the start that passed over a type this version
/// knows, and visit every space to get there. Returns how many.
pub(super) fn known_now(conn: &Connection) -> AppResult<usize> {
    let mut stmt = conn.prepare("SELECT id FROM spaces WHERE passed_over IS NOT NULL")?;
    let spaces: Vec<String> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    drop(stmt);
    let mut found = 0;
    for space in spaces {
        let types = passed_over(conn, &space)?;
        if types
            .iter()
            .any(|t| ItemKind::from_item_type(Some(t)).is_some())
        {
            log::info!("[sync] {space}: this version knows items an earlier one passed over; pulling it from the start");
            conn.execute(
                "UPDATE spaces SET stoken = NULL, passed_over = NULL WHERE id = ?1",
                params![space],
            )?;
            found += 1;
        }
    }
    if found > 0 {
        forget_account_cursor(conn)?;
    }
    Ok(found)
}
