//! The signed-in session the engine acts for, and what a sign-out leaves
//! behind on the device.

use etebase::Account;
use mindstream_storage_core::trash_retention;

use crate::db::Db;
use crate::error::AppResult;

/// What a request on behalf of the signed-in account needs. The app and the
/// browser each keep the session their own way and hand it in.
#[derive(Clone, Copy)]
pub struct Session<'a> {
    pub db: &'a Db,
    pub account: &'a Account,
    /// The server the account is on. Keys are remembered per server.
    pub server_url: &'a str,
    pub username: &'a str,
}

/// Wipe the server-bound state a sign-out leaves stale, so the next login
/// works whether it is to the same account or another.
///
/// What gets cleared: every space's pull cursor and the account's cursor,
/// tied to whichever server we were just on (surviving a logout, they
/// produced the original `bad_stoken` error on signing in to a different
/// server), the moves a pull saw, the items it could not read (a pull from
/// the start finds them again), and the room keys sealed for the session.
///
/// What stays: what this device knows of the server's items
/// (`sync_items`), queued deletes included, the vault's collection, the
/// shared folders' spaces, and which account the database synced with. A
/// move this device made and has not sent starts from such an item, and
/// one another device made meanwhile is only known by it (`sync::claim`).
/// Signing back in to the same account carries on from there and sends
/// only what changed. Another account signing in drops all of it, see
/// `sync::changes::sign_in`.
pub fn reset_sync_cursors(db: &Db) -> AppResult<()> {
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        tx.execute("UPDATE spaces SET stoken = NULL, holds = 0", [])?;
        tx.execute("UPDATE account SET stoken = NULL", [])?;
        tx.execute("DELETE FROM moves_seen", [])?;
        tx.execute("DELETE FROM quarantine", [])?;
        // What the user sets while signed out counts at the next sign-in.
        trash_retention::signed_out(&tx)?;
        // The room keys kept here were sealed for the session that is
        // ending. Nothing can open them once its secret is gone, and the
        // next sign-in brings them again.
        crate::sync::room_keys::forget_all(&tx)?;
        tx.commit()?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_memory_for_tests;

    /// Seed the DB to look like a device that successfully synced
    /// against a previous server: cursors, tombstones, and per-row
    /// etebase_uid/etag on a note, a collection, and an asset.
    fn seed_synced_state(db: &Db) {
        db.with_conn_mut(|c| {
            let tx = c.transaction().unwrap();
            tx.execute(
                "UPDATE spaces SET collection_uid = 'old-vault', stoken = 'old-stoken', holds = 1
                  WHERE id = 'vault'",
                [],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO account (id, server_url, username, stoken)
                 VALUES (1, 'https://old.example', 'ada', 'old-account-stoken')",
                [],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO sync_items (space_id, uid, kind, state)
                 VALUES ('vault', 'old-dead-note', 'note', 'retiring')",
                [],
            )
            .unwrap();
            tx.execute_batch(
                "INSERT INTO notes (id, title, body, created, modified, pushed_rev)
                 VALUES ('n1', 'Note', '', 1, 1, 1);
                 INSERT INTO collections (id, name, parent_collection_id, created, modified,
                                          pushed_rev)
                 VALUES ('c1', 'Folder', NULL, 1, 1, 1);
                 INSERT INTO assets (id, owning_note_id, mime_type, bytes, size,
                                     created, modified, content_hash, pushed_rev)
                 VALUES ('a1', 'n1', 'image/png', X'89504E47', 4, 1, 1, 'hash_a1', 1);",
            )
            .unwrap();
            for (table, id) in [("notes", "n1"), ("collections", "c1"), ("assets", "a1")] {
                mindstream_storage_core::sync_items::live_for_tests(
                    &tx,
                    table,
                    id,
                    &format!("old-{id}-uid"),
                    &format!("old-{id}-etag"),
                );
            }
            tx.commit().unwrap();
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn reset_sync_cursors_keeps_what_the_device_knows_of_the_servers_items() {
        let db = open_memory_for_tests();
        seed_synced_state(&db);
        // A room key this device kept for the session that is ending.
        let seal = crate::sync::room_keys::Seal::from_session_secret(&[3; 32]).unwrap();
        db.with_conn(|c| {
            assert_eq!(crate::sync::room_keys::store(c, &seal, "n1", &[8; 32])?, 1);
            mindstream_storage_core::spaces::share_for_tests(
                c,
                "scope",
                Some("read_write"),
                Some("bo"),
                false,
            )?;
            c.execute(
                "UPDATE spaces SET stoken = 'scope-stoken' WHERE id = 'scope'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let items = |db: &Db| -> Vec<(String, String, String)> {
            db.with_conn(|c| {
                let mut stmt =
                    c.prepare("SELECT space_id, uid, state FROM sync_items ORDER BY uid")?;
                let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            })
            .unwrap()
        };
        let before = items(&db);
        assert_eq!(before.len(), 4);

        reset_sync_cursors(&db).unwrap();

        assert_eq!(items(&db), before, "a sign-out keeps every item");
        db.with_conn(|c| {
            let room_keys: i64 = c.query_row("SELECT COUNT(*) FROM room_keys", [], |r| r.get(0))?;
            assert_eq!(room_keys, 0, "kept room keys go at sign-out");
            // Every cursor goes; the vault's collection, the shared
            // folder's space and who the account was stay.
            let cursors: Vec<(String, Option<String>, Option<String>, i64)> = {
                let mut stmt =
                    c.prepare("SELECT id, collection_uid, stoken, holds FROM spaces ORDER BY id")?;
                let rows =
                    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            assert_eq!(
                cursors,
                [
                    ("scope".into(), Some("scope".into()), None, 0),
                    ("vault".into(), Some("old-vault".into()), None, 0)
                ]
            );
            let account: (String, Option<String>) =
                c.query_row("SELECT username, stoken FROM account", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
            assert_eq!(account, ("ada".into(), None));
            let unsent: i64 = c.query_row(
                "SELECT (SELECT COUNT(*) FROM notes WHERE rev > pushed_rev)
                      + (SELECT COUNT(*) FROM collections WHERE rev > pushed_rev)
                      + (SELECT COUNT(*) FROM assets WHERE rev > pushed_rev)",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(unsent, 0, "nothing goes up again for a sign-out");
            Ok(())
        })
        .unwrap();
    }
}
