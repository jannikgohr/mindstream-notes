//! The spaces this device syncs: the vault and each shared folder it holds.
//!
//! Every synced row names its space in `space_id`. The vault's id is
//! [`VAULT`], a shared folder's is the uid of its collection. Code that
//! carries a shared folder's scope as `Option<&str>`, `None` for the vault,
//! maps it with [`id`] where it meets SQL.

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::AppResult;

pub const VAULT: &str = "vault";

pub fn id(scope: Option<&str>) -> &str {
    scope.unwrap_or(VAULT)
}

pub fn scope(id: String) -> Option<String> {
    (id != VAULT).then_some(id)
}

/// Add the shared folder whose collection is `uid`, unless this device knows
/// it already.
pub fn add_shared(conn: &Connection, uid: &str) -> AppResult<()> {
    conn.execute(
        "INSERT INTO spaces (id, kind, collection_uid) VALUES (?1, 'shared', ?1)
         ON CONFLICT (id) DO NOTHING",
        params![uid],
    )?;
    Ok(())
}

/// Forget a shared folder. Its rows and the deletes queued for it have to be
/// gone or moved first: the schema refuses to leave them without a space.
pub fn remove_shared(conn: &Connection, id: &str) -> AppResult<()> {
    conn.execute("DELETE FROM moves_seen WHERE space_id = ?1", params![id])?;
    conn.execute("DELETE FROM quarantine WHERE space_id = ?1", params![id])?;
    conn.execute("DELETE FROM deleted_notes WHERE space_id = ?1", params![id])?;
    conn.execute(
        "DELETE FROM spaces WHERE id = ?1 AND kind = 'shared'",
        params![id],
    )?;
    Ok(())
}

/// The vault's collection, once this device has found or made it.
pub fn vault_collection(conn: &Connection) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT collection_uid FROM spaces WHERE id = ?1",
            params![VAULT],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
}

/// A condition on the space `id` names: someone else shares it with this
/// account to read only.
pub fn read_only_sql(id: &str) -> String {
    format!(
        "EXISTS(SELECT 1 FROM spaces ro WHERE ro.id = {id}
                 AND ro.role = 'read_only' AND ro.shared_by_me = 0)"
    )
}

/// Make `uid` a shared folder this device has, as a pull or a share would
/// have recorded it.
#[cfg(any(test, feature = "test-support"))]
pub fn share_for_tests(
    conn: &Connection,
    uid: &str,
    role: Option<&str>,
    owner: Option<&str>,
    by_me: bool,
) -> AppResult<()> {
    add_shared(conn, uid)?;
    conn.execute(
        "UPDATE spaces SET role = ?2, owner = ?3, shared_by_me = ?4 WHERE id = ?1",
        params![uid, role, owner, by_me],
    )?;
    Ok(())
}

/// The space id for `scope`, with a shared folder's space made if this
/// device does not have it yet.
#[cfg(any(test, feature = "test-support"))]
pub fn for_tests<'a>(conn: &Connection, scope: Option<&'a str>) -> &'a str {
    if let Some(uid) = scope {
        add_shared(conn, uid).unwrap();
    }
    id(scope)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        conn
    }

    fn note(conn: &Connection, id: &str, space: Option<&str>) -> rusqlite::Result<usize> {
        conn.execute(
            "INSERT INTO notes (id, created, modified, space_id) VALUES (?1, 1, 1, ?2)",
            params![id, space],
        )
    }

    #[test]
    fn a_row_needs_a_space_this_device_has() {
        let conn = db();
        assert!(note(&conn, "nowhere", None).is_err());
        assert!(note(&conn, "unknown", Some("not_a_space")).is_err());
        note(&conn, "in_vault", Some(VAULT)).unwrap();
        add_shared(&conn, "shared").unwrap();
        note(&conn, "in_shared", Some("shared")).unwrap();
    }

    #[test]
    fn a_shared_folder_never_becomes_the_vault() {
        let conn = db();
        assert!(add_shared(&conn, VAULT).is_err());
        let vault: (String, Option<String>) = conn
            .query_row(
                "SELECT kind, role FROM spaces WHERE id = ?1",
                [VAULT],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(vault, ("vault".to_string(), None));
    }

    #[test]
    fn a_space_goes_only_once_its_rows_have() {
        let conn = db();
        add_shared(&conn, "shared").unwrap();
        note(&conn, "n", Some("shared")).unwrap();
        conn.execute(
            "INSERT INTO sync_items (space_id, uid, kind, state)
             VALUES ('shared', 'gone', 'note', 'retiring')",
            [],
        )
        .unwrap();

        assert!(remove_shared(&conn, "shared").is_err());
        conn.execute("DELETE FROM notes", []).unwrap();
        assert!(remove_shared(&conn, "shared").is_err(), "a queued delete");
        conn.execute("DELETE FROM sync_items", []).unwrap();
        remove_shared(&conn, "shared").unwrap();

        remove_shared(&conn, VAULT).unwrap();
        let left: Vec<String> = conn
            .prepare("SELECT id FROM spaces")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(left, [VAULT], "the vault is never removed");
    }
}
