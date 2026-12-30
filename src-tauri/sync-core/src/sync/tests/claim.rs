//! Which space may write a row, and how both ends of a move take it over.

use super::fixtures::{remote_folder, remote_note};
use super::*;
use mindstream_storage_core::moves::MoveKey;

const VAULT: &str = "vault_uid";

/// A device with a vault and three shared folders: `F` it shares, `G`
/// shared with it, and `R` shared with it read-only.
fn device() -> Db {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "UPDATE spaces SET collection_uid = ?1 WHERE id = 'vault'",
            params![VAULT],
        )?;
        for (scope, role, mine) in [
            ("F", "admin", true),
            ("G", "read_write", false),
            ("R", "read_only", false),
        ] {
            spaces::share_for_tests(c, scope, Some(role), None, mine)?;
            c.execute(
                "INSERT INTO collections (id, name, created, modified, space_id, anchor, pushed_rev)
             VALUES (?1, ?1, 1, 1, ?1, 1, 1)",
                params![scope],
            )?;
        }
        Ok(())
    })
    .unwrap();
    db
}

fn key(moved_at: i64) -> MoveKey {
    MoveKey {
        moved_at,
        ..MoveKey::default()
    }
}

fn carry(moved_at: i64, depth: i64, carried_at: i64) -> MoveKey {
    MoveKey {
        moved_at,
        carry_gen: 1,
        carry_depth: depth,
        carried_at,
    }
}

/// A note in `scope` (the vault when `None`), under its top folder.
fn note(db: &Db, id: &str, scope: Option<&str>, uid: Option<&str>, dirty: bool, order: MoveKey) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, created, modified, space_id,
                 pushed_rev, moved_at, carry_gen, carry_depth, carried_at)
             VALUES (?1, ?2, ?1, 1, 1000, ?8, 1 - ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                scope,
                dirty,
                order.moved_at,
                order.carry_gen,
                order.carry_depth,
                order.carried_at,
                spaces::id(scope)
            ],
        )?;
        if let Some(uid) = uid {
            mindstream_storage_core::sync_items::live_for_tests(c, "notes", id, uid, "etag");
        }
        Ok(())
    })
    .unwrap();
}

/// This device moves the note `id` to `to`, with `order`, and has not sent
/// it yet: the item it leaves is queued for deletion.
fn move_here(db: &Db, id: &str, to: Option<&str>, order: MoveKey) {
    db.with_conn(|c| {
        mindstream_storage_core::sharing::rehome_note_subtree(c, id, to)?;
        c.execute(
            "UPDATE notes SET parent_collection_id = ?2, moved_at = ?3, carry_gen = ?4,
                    carry_depth = ?5, carried_at = ?6
              WHERE id = ?1",
            params![
                id,
                to,
                order.moved_at,
                order.carry_gen,
                order.carry_depth,
                order.carried_at
            ],
        )?;
        Ok(())
    })
    .unwrap();
}

fn at(space: &str, uid: &str) -> Link {
    Link {
        space: space.into(),
        uid: uid.into(),
    }
}

fn moved_to(space: &str, uid: &str, order: MoveKey) -> Fate {
    Fate {
        came_from: None,
        moved_to: Some(at(space, uid)),
        order: Some(order),
        row: None,
    }
}

fn deleted(db: &Db, uid: &str, scope: Option<&str>, fate: &Fate) {
    db.with_conn(|c| apply_remote_delete(c, "notes", uid, scope, fate))
        .unwrap();
}

/// The note `id` as the item `uid` of `scope` has it, come from `from`.
fn item(id: &str, scope: Option<&str>, from: Option<Link>, order: MoveKey) -> NotePayload {
    let mut payload = remote_note(id, scope, None);
    payload.came_from = from;
    payload.order = order;
    payload.body = format!("{id} from {}", scope.unwrap_or("the vault"));
    payload
}

fn pull(db: &Db, payload: &NotePayload, uid: &str, scope: Option<&str>) -> bool {
    let writable = scope != Some("R");
    matches!(
        claim_note(db, payload, uid, "etag_new", scope, writable).unwrap(),
        Pulled::Done(_)
    )
}

/// Where the note is: its space, its item, and its claim.
fn state(db: &Db, id: &str) -> Option<(Option<String>, Option<String>, String)> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT NULLIF(space_id, 'vault'), (SELECT uid FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), claim FROM notes WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?)
    })
    .unwrap()
}

fn home(
    scope: Option<&str>,
    uid: Option<&str>,
) -> Option<(Option<String>, Option<String>, String)> {
    Some((
        scope.map(str::to_string),
        uid.map(str::to_string),
        "home".to_string(),
    ))
}

/// The deletes queued here, as (space, item, row, deleted at).
type Queued = (Option<String>, String, Option<String>, Option<i64>);

fn queued(db: &Db) -> Vec<Queued> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT NULLIF(space_id, 'vault'), uid, row_id, deleted_at FROM sync_items WHERE state = 'retiring' AND kind = 'note' ORDER BY uid",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

// ---------- both ends ----------

/// The attack the rule is for: someone who can write to a folder shared
/// with you puts an item there that names one of your notes and says it
/// came from it.
#[test]
fn an_item_that_only_says_it_came_from_a_row_takes_nothing() {
    let db = device();
    note(&db, "mine", None, Some("uid_v"), false, key(10));
    note(&db, "mine_edited", None, Some("uid_e"), true, key(10));
    let forged = |id: &str, uid: &str| item(id, Some("G"), Some(at(VAULT, uid)), key(99));

    assert!(!pull(&db, &forged("mine", "uid_v"), "forged_1", Some("G")));
    assert!(!pull(
        &db,
        &forged("mine_edited", "uid_e"),
        "forged_2",
        Some("G")
    ));
    assert_eq!(state(&db, "mine"), home(None, Some("uid_v")));
    assert_eq!(state(&db, "mine_edited"), home(None, Some("uid_e")));

    // Nor when the vault let the note go for another item.
    deleted(&db, "uid_e", None, &moved_to("F", "real", key(20)));
    assert!(!pull(
        &db,
        &forged("mine_edited", "uid_e"),
        "forged_2",
        Some("G")
    ));
    // The item the delete names, which names the delete, takes it.
    let real = item("mine_edited", Some("F"), Some(at(VAULT, "uid_e")), key(20));
    assert!(pull(&db, &real, "real", Some("F")));
    assert_eq!(state(&db, "mine_edited"), home(Some("F"), Some("real")));
}

/// This device moved a vault note into `F` and has not sent it. A member of
/// `F` who knows the note's id and its vault item writes an item there that
/// says it came from that item: the delete of the vault item stays queued,
/// as only the vault's own delete can say the move went up elsewhere, and
/// the item waits for that.
#[test]
fn an_item_of_the_space_a_move_goes_to_does_not_drop_its_queued_delete() {
    let db = device();
    note(&db, "mine", None, Some("uid_v"), true, key(10));
    move_here(&db, "mine", Some("F"), key(20));
    let forged = item("mine", Some("F"), Some(at(VAULT, "uid_v")), key(30));
    assert!(!pull(&db, &forged, "forged", Some("F")));
    let left: Vec<String> = queued(&db).into_iter().map(|q| q.1).collect();
    assert_eq!(left, vec!["uid_v".to_string()]);
}

#[test]
fn a_clean_note_whose_item_moved_waits_and_its_attachments_go_ahead() {
    let db = device();
    note(&db, "n", None, Some("uid_v"), false, key(10));
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, content_hash, created,
                 modified, pushed_rev)
             VALUES ('img', 'n', 'image/png', x'00', 1, 'h', 1, 1, 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "assets", "img", "uid_img", "etag");
        mindstream_storage_core::assets::add_ref(c, "img", "n")?;
        Ok(())
    })
    .unwrap();
    let moved = item("n", Some("F"), Some(at(VAULT, "uid_v")), key(20));
    // Pulled before the vault: held until the delete is seen.
    assert!(!pull(&db, &moved, "uid_f", Some("F")));

    deleted(&db, "uid_v", None, &moved_to("F", "uid_f", key(20)));
    assert_eq!(state(&db, "n").unwrap().2, "awaiting");
    // Where the attachment is, with its item there.
    let image = || -> Vec<(String, Option<String>)> {
        db.with_conn(|c| {
            let mut stmt = c.prepare(&format!(
                "SELECT space_id, {} FROM assets a WHERE id = 'img' ORDER BY space_id",
                sync_items::asset_live_uid_sql("a")
            ))?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap()
    };
    assert_eq!(
        image(),
        vec![("F".into(), None), ("vault".into(), Some("uid_img".into()))],
        "the attachment goes ahead, and stays for the note while it waits"
    );
    // The mover's device let go of the vault's item. The note still shows
    // the attachment here while it waits.
    db.with_conn(|c| apply_remote_delete(c, "assets", "uid_img", None, &for_good("img")))
        .unwrap();
    assert_eq!(
        image(),
        vec![("F".into(), None), ("vault".into(), None)],
        "a waiting note keeps what it shows"
    );
    assert!(pull(&db, &moved, "uid_f", Some("F")));
    assert_eq!(state(&db, "n"), home(Some("F"), Some("uid_f")));
    assert_eq!(image(), vec![("F".into(), None)], "nothing is left behind");
    let left: bool = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM sync_items WHERE uid = 'uid_img')",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(!left, "the vault's item went with the mover's delete");

    // Not coming after all: a clean note that waited out goes.
    note(&db, "lost", None, Some("uid_l"), false, key(10));
    deleted(&db, "uid_l", None, &moved_to("F", "uid_fl", key(20)));
    for _ in 0..4 {
        db.with_conn_mut(|c| finish_waiting(c, true)).unwrap();
    }
    assert_eq!(state(&db, "lost"), None);
}

/// A move is followed one step: the item a row waits for moved on before
/// it came, so the row keeps its edit as a copy. In either order.
/// A vault folder with an unsent rename, moved to F and on to G before this
/// device synced: its id went with the item, so the folder goes here and
/// what is in it stays at the top, nothing under the folder's id goes up.
#[test]
fn a_folder_whose_awaited_item_moved_on_goes_and_leaves_what_it_held() {
    let db = device();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, name, created, modified, pushed_rev)
             VALUES ('d', 'renamed', 1, 1, 0)",
            [],
        )?;
        sync_items::live_for_tests(c, "collections", "d", "uid_d", "e");
        Ok(())
    })
    .unwrap();
    note(&db, "made_here", None, None, true, key(10));
    db.with_conn(|c| {
        c.execute("UPDATE notes SET parent_collection_id = 'd'", [])?;
        apply_remote_delete(
            c,
            "collections",
            "uid_d",
            None,
            &Fate {
                row: Some("d".into()),
                ..moved_to("F", "f_d", key(20))
            },
        )?;
        apply_remote_delete(
            c,
            "collections",
            "f_d",
            Some("F"),
            &Fate {
                row: Some("d".into()),
                ..moved_to("G", "g_d", key(30))
            },
        )
    })
    .unwrap();
    assert_eq!(folder_parent(&db, "d"), None);
    assert_eq!(note_parent(&db, "made_here"), Some(None));
}

#[test]
fn a_row_whose_awaited_item_moved_on_keeps_its_edit_as_a_copy() {
    for onward_first in [true, false] {
        let db = device();
        note(&db, "n", None, Some("uid_v"), true, key(10));
        let onward = Fate {
            row: Some("n".into()),
            ..moved_to("G", "uid_g", key(30))
        };
        if onward_first {
            // F is pulled first: the note went through it to G.
            deleted(&db, "uid_f", Some("F"), &onward);
        }
        deleted(&db, "uid_v", None, &moved_to("F", "uid_f", key(20)));
        if !onward_first {
            assert_eq!(state(&db, "n").unwrap().2, "awaiting");
            deleted(&db, "uid_f", Some("F"), &onward);
        }
        assert_eq!(state(&db, "n"), None, "{onward_first}");
        assert_eq!(replaced(&db).len(), 1);
        // The item where it went makes the note again, without the edit.
        let there = item("n", Some("G"), Some(at("F", "uid_f")), key(30));
        assert!(pull(&db, &there, "uid_g", Some("G")));
        assert_eq!(state(&db, "n"), home(Some("G"), Some("uid_g")));
    }
}

// ---------- which move stands ----------

#[test]
fn of_two_moves_made_apart_the_later_stands() {
    let db = device();
    // This device moved it to F at 20, another to G at 30.
    note(&db, "lost", None, Some("uid_l"), false, key(10));
    move_here(&db, "lost", Some("F"), key(20));
    deleted(&db, "uid_l", None, &moved_to("G", "g_l", key(30)));
    assert!(queued(&db).is_empty(), "this move is dropped");
    assert_eq!(state(&db, "lost").unwrap().2, "awaiting");
    let theirs = item("lost", Some("G"), Some(at(VAULT, "uid_l")), key(30));
    assert!(pull(&db, &theirs, "g_l", Some("G")));
    assert_eq!(state(&db, "lost"), home(Some("G"), Some("g_l")));

    // This device moved it at 40, the other at 30: this move goes on from
    // where the other one put the row.
    note(&db, "won", None, Some("uid_w"), false, key(10));
    move_here(&db, "won", Some("F"), key(40));
    deleted(&db, "uid_w", None, &moved_to("G", "g_w", key(30)));
    assert_eq!(
        queued(&db),
        vec![(Some("G".into()), "g_w".into(), Some("won".into()), None)]
    );
    assert_eq!(state(&db, "won"), home(Some("F"), None));
    // The other device's item is not written over the row; what it holds
    // is taken in.
    let theirs = item("won", Some("G"), Some(at(VAULT, "uid_w")), key(30));
    assert!(pull(&db, &theirs, "g_w", Some("G")));
    assert_eq!(state(&db, "won"), home(Some("F"), None));
}

/// The other device moved the row into a folder just shared with this
/// account, which this sync pulls after the vault. This device's later move
/// still goes on from the item there.
#[test]
fn a_later_move_goes_on_from_an_item_of_a_folder_not_pulled_yet() {
    let db = device();
    note(&db, "n", None, Some("uid_n"), false, key(10));
    move_here(&db, "n", Some("F"), key(40));
    deleted(&db, "uid_n", None, &moved_to("K", "k_n", key(30)));
    assert_eq!(
        queued(&db),
        vec![(Some("K".into()), "k_n".into(), Some("n".into()), None)]
    );
    assert_eq!(state(&db, "n"), home(Some("F"), None));
}

#[test]
fn a_move_made_knowing_of_another_is_later_whatever_the_clock_says() {
    let db = device();
    // The other device's clock is far ahead.
    let ahead = mindstream_storage_core::time::now_ms() + 3_600_000;
    note(&db, "n", Some("G"), Some("uid_g"), false, key(ahead));
    db.with_conn(|c| mindstream_storage_core::sharing::rehome_note_subtree(c, "n", None))
        .unwrap();
    let mine = db
        .with_conn(|c| mindstream_storage_core::moves::key_of(c, "notes", "n"))
        .unwrap()
        .unwrap();
    assert_eq!(mine.moved_at, ahead + 1);
}

#[test]
fn a_rows_own_move_beats_a_carry_that_did_not_know_of_it() {
    let db = device();
    // This device moved the note out of its folder on its own; the other
    // device moved the folder later and carried it along.
    note(&db, "n", None, Some("uid_v"), false, key(10));
    move_here(&db, "n", Some("F"), key(20));
    deleted(&db, "uid_v", None, &moved_to("G", "g_n", carry(10, 1, 50)));
    assert_eq!(state(&db, "n"), home(Some("F"), None));
    assert_eq!(queued(&db)[0].1, "g_n", "goes on from the carried copy");

    // The other way round: this device carried it, the other moved it.
    note(&db, "c", None, Some("uid_c"), false, key(10));
    move_here(&db, "c", Some("F"), carry(10, 1, 50));
    deleted(&db, "uid_c", None, &moved_to("G", "g_c", key(20)));
    assert_eq!(state(&db, "c").unwrap().2, "awaiting");
}

#[test]
fn of_two_carries_made_apart_the_nearer_folder_wins() {
    let db = device();
    // This device moved the note's own folder (depth 1) early; the other
    // moved a folder further up (depth 2) later.
    note(&db, "n", None, Some("uid_v"), false, key(10));
    move_here(&db, "n", Some("F"), carry(10, 1, 20));
    deleted(&db, "uid_v", None, &moved_to("G", "g_n", carry(10, 2, 90)));
    assert_eq!(state(&db, "n"), home(Some("F"), None));

    note(&db, "m", None, Some("uid_m"), false, key(10));
    move_here(&db, "m", Some("F"), carry(10, 2, 90));
    deleted(&db, "uid_m", None, &moved_to("G", "g_m", carry(10, 1, 20)));
    assert_eq!(state(&db, "m").unwrap().2, "awaiting");
}

#[test]
fn a_trash_beats_a_carry_that_did_not_know_of_it() {
    let db = device();
    // Carried into F here; trashed in the vault on another device since.
    note(&db, "n", None, Some("uid_v"), false, key(10));
    move_here(&db, "n", Some("F"), carry(10, 1, 50));
    let mut trashed = item("n", None, None, key(30));
    trashed.trashed_at = Some(30);
    assert!(pull(&db, &trashed, "uid_v", None));
    assert_eq!(state(&db, "n"), home(None, Some("uid_v")));
    assert!(queued(&db).is_empty());

    // An edit there that moved nothing does not undo the carry: it is
    // taken into the row, and the delete now names that revision.
    note(&db, "e", None, Some("uid_e"), false, key(10));
    move_here(&db, "e", Some("F"), carry(10, 1, 50));
    let edited = item("e", None, None, key(10));
    assert!(pull(&db, &edited, "uid_e", None));
    assert_eq!(state(&db, "e"), home(Some("F"), None));
    let seen: Option<String> = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT etag FROM sync_items WHERE state = 'retiring' AND uid = 'uid_e'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(seen.as_deref(), Some("etag_new"));
}

/// Trashing is a move, and the later move stands over a rename here that
/// has not gone up yet: the note goes to the trash and keeps the name.
#[test]
fn a_later_trash_elsewhere_stands_over_an_unsent_rename() {
    let db = device();
    note(&db, "n", None, Some("uid_n"), true, key(10));
    let mut trashed = item("n", None, None, key(30));
    trashed.trashed_at = Some(30);
    assert!(pull(&db, &trashed, "uid_n", None));
    let (title, trashed_at): (String, Option<i64>) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT title, trashed_at FROM notes WHERE id = 'n'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!((title.as_str(), trashed_at), ("n", Some(30)));
}

#[test]
fn a_delete_for_good_beats_a_carry_and_the_copy_goes_too() {
    let db = device();
    // Carried here, deleted for good on the other device later.
    note(&db, "n", None, Some("uid_v"), false, key(10));
    move_here(&db, "n", Some("F"), carry(10, 1, 50));
    deleted(
        &db,
        "uid_v",
        None,
        &Fate {
            came_from: None,
            moved_to: None,
            order: Some(key(2000)),
            row: None,
        },
    );
    assert_eq!(state(&db, "n"), None);
    assert!(queued(&db).is_empty());

    // Edited here after the delete: the edit wins and it stays.
    note(&db, "kept", None, Some("uid_k"), false, key(10));
    move_here(&db, "kept", Some("F"), carry(10, 1, 50));
    deleted(
        &db,
        "uid_k",
        None,
        &Fate {
            came_from: None,
            moved_to: None,
            order: Some(key(500)),
            row: None,
        },
    );
    assert_eq!(state(&db, "kept"), home(Some("F"), None));

    // Deleted here; the other device carried it to F without knowing. The
    // copy is deleted too, and its item makes nothing here.
    note(&db, "gone", None, Some("uid_g"), false, key(10));
    db.with_conn(|c| {
        mindstream_storage_core::moves::deleted(c, "notes", "gone")?;
        c.execute("DELETE FROM notes WHERE id = 'gone'", [])?;
        Ok(())
    })
    .unwrap();
    deleted(
        &db,
        "uid_g",
        None,
        &moved_to("F", "f_gone", carry(10, 1, 20)),
    );
    let deleted_at = queued(&db)
        .into_iter()
        .find(|(_, uid, ..)| uid == "f_gone")
        .and_then(|(scope, .., at)| (scope.as_deref() == Some("F")).then_some(at))
        .flatten();
    assert!(deleted_at.is_some(), "the copy is queued for deletion");
    let copy = item(
        "gone",
        Some("F"),
        Some(at(VAULT, "uid_g")),
        carry(10, 1, 20),
    );
    assert!(pull(&db, &copy, "f_gone", Some("F")));
    assert_eq!(state(&db, "gone"), None);
}

// ---------- shared folders ----------

#[test]
fn a_member_follows_a_note_the_owner_moves_between_two_folders_it_has() {
    let db = device();
    note(&db, "n", Some("G"), Some("uid_g"), true, key(10));
    deleted(&db, "uid_g", Some("G"), &moved_to("F", "uid_f", key(20)));
    let moved = item("n", Some("F"), Some(at("G", "uid_g")), key(20));
    assert!(pull(&db, &moved, "uid_f", Some("F")));
    assert_eq!(state(&db, "n"), home(Some("F"), Some("uid_f")));
}

/// The notes of `scope`, as (id, title).
fn notes_in(db: &Db, scope: Option<&str>) -> Vec<(String, String)> {
    db.with_conn(|c| {
        let mut stmt = c.prepare("SELECT id, title FROM notes WHERE space_id = ?1 ORDER BY id")?;
        let rows = stmt.query_map(params![spaces::id(scope)], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

fn replaced(db: &Db) -> Vec<(String, String)> {
    db.with_conn(take_replaced)
        .unwrap()
        .into_iter()
        .map(|r| (r.old_id, r.new_id))
        .collect()
}

fn for_good(row: &str) -> Fate {
    Fate {
        moved_to: None,
        came_from: None,
        order: Some(key(20)),
        row: Some(row.into()),
    }
}

#[test]
fn a_member_keeps_its_edit_of_a_note_the_owner_took_where_it_cannot_follow() {
    // To the owner's vault, which this device cannot see: a sync later it
    // keeps its edit as a conflict copy in G. Every
    // device with the same text makes the same one.
    let copies: Vec<Vec<(String, String)>> = (0..2)
        .map(|_| {
            let db = device();
            note(&db, "away", Some("G"), Some("uid_a"), true, key(10));
            deleted(
                &db,
                "uid_a",
                Some("G"),
                &moved_to("owner_vault", "x", key(20)),
            );
            assert_eq!(state(&db, "away").unwrap().2, "awaiting");
            // A folder shared after this sync listed the spaces is only
            // seen by the next: it waits that one.
            db.with_conn_mut(|c| finish_waiting(c, true)).unwrap();
            assert_eq!(state(&db, "away").unwrap().2, "awaiting");
            db.with_conn_mut(|c| finish_waiting(c, true)).unwrap();
            assert_eq!(state(&db, "away"), None);
            let kept = notes_in(&db, Some("G"));
            assert_eq!(kept.len(), 1, "one copy in G");
            assert_eq!(kept[0].1, "away (conflict, 1970-01-01)");
            assert_eq!(state(&db, &kept[0].0), home(Some("G"), None));
            assert_eq!(replaced(&db), vec![("away".to_string(), kept[0].0.clone())]);
            assert!(replaced(&db).is_empty(), "reported once");
            kept
        })
        .collect();
    assert_eq!(copies[0], copies[1]);

    // Carried on into F from there: a second step, not followed. The edit
    // is a copy, and the item makes the note again in F.
    let db = device();
    note(&db, "back", Some("G"), Some("uid_b"), true, key(10));
    deleted(
        &db,
        "uid_b",
        Some("G"),
        &moved_to("owner_vault", "y", key(20)),
    );
    let on = item("back", Some("F"), Some(at("owner_vault", "y")), key(30));
    assert!(!pull(&db, &on, "uid_fb", Some("F")));
    for _ in 0..2 {
        db.with_conn_mut(|c| finish_waiting(c, true)).unwrap();
    }
    assert_eq!(replaced(&db).len(), 1);
    assert!(pull(&db, &on, "uid_fb", Some("F")));
    assert_eq!(state(&db, "back"), home(Some("F"), Some("uid_fb")));

    // A folder shared since the last sync is pulled after the vault: the row
    // waits for it within the sync, and its item takes the row over.
    note(&db, "fresh", None, Some("uid_n"), true, key(10));
    deleted(&db, "uid_n", None, &moved_to("NEW", "uid_new", key(20)));
    db.with_conn(|c| spaces::share_for_tests(c, "NEW", Some("admin"), None, true))
        .unwrap();
    let shared = item("fresh", Some("NEW"), Some(at(VAULT, "uid_n")), key(20));
    assert!(pull(&db, &shared, "uid_new", Some("NEW")));
    assert_eq!(state(&db, "fresh"), home(Some("NEW"), Some("uid_new")));

    // While not every space could be pulled, one not seen yet may still be.
    note(&db, "later", None, Some("uid_l"), true, key(10));
    deleted(&db, "uid_l", None, &moved_to("UNSEEN", "uid_u", key(20)));
    db.with_conn_mut(|c| finish_waiting(c, false)).unwrap();
    assert_eq!(state(&db, "later").unwrap().2, "awaiting");
    db.with_conn_mut(|c| finish_waiting(c, true)).unwrap();
    assert_eq!(state(&db, "later"), None);
    assert_eq!(replaced(&db).len(), 1);

    // Into a folder it can only read: kept as a copy at once, and the item
    // there makes the note without the edit.
    note(&db, "ro", Some("G"), Some("uid_r"), true, key(10));
    deleted(&db, "uid_r", Some("G"), &moved_to("R", "uid_rr", key(20)));
    assert_eq!(state(&db, "ro"), None);
    assert_eq!(replaced(&db).len(), 1);
    let there = item("ro", Some("R"), Some(at("G", "uid_r")), key(20));
    assert!(pull(&db, &there, "uid_rr", Some("R")));
    assert_eq!(state(&db, "ro"), home(Some("R"), Some("uid_rr")));
}

#[test]
fn an_edit_wins_over_a_delete_and_keeps_the_id_in_every_space() {
    let db = device();
    for (id, scope) in [("v", None), ("f", Some("F")), ("g", Some("G"))] {
        let uid = format!("uid_{id}");
        note(&db, id, scope, Some(&uid), true, key(10));
        deleted(&db, &uid, scope, &for_good(id));
        // Home where it was, with no item: the push makes one under its id.
        assert_eq!(state(&db, id), home(scope, None), "{id}");
    }
    // Moved to F, then deleted for good there before this device saw it.
    note(&db, "m", Some("G"), Some("uid_m"), true, key(10));
    deleted(&db, "uid_m", Some("G"), &moved_to("F", "uid_fm", key(20)));
    assert_eq!(state(&db, "m").unwrap().2, "awaiting");
    deleted(&db, "uid_fm", Some("F"), &for_good("m"));
    assert_eq!(state(&db, "m"), home(Some("G"), None));
    assert!(replaced(&db).is_empty());

    // The device that deleted it takes the note back from the new item.
    let deleter = device();
    let back = item("g", Some("G"), None, key(10));
    assert!(pull(&deleter, &back, "uid_g2", Some("G")));
    assert_eq!(state(&deleter, "g"), home(Some("G"), Some("uid_g2")));
}

#[test]
fn a_vault_note_moved_where_this_device_cannot_follow_leaves_a_copy() {
    let db = device();
    note(&db, "v", None, Some("uid_v"), true, key(10));
    plant_version(&db, "v", 3);
    deleted(&db, "uid_v", None, &moved_to("R", "uid_rv", key(20)));
    assert_eq!(state(&db, "v"), None);
    let kept = notes_in(&db, None);
    assert_eq!(kept.len(), 1);
    assert_eq!(replaced(&db), vec![("v".to_string(), kept[0].0.clone())]);
    assert_eq!(
        version_of(&db, &kept[0].0),
        Some(3),
        "the copy keeps its version"
    );
}

/// As a pull of a newer app's note stores it.
fn plant_version(db: &Db, id: &str, version: i64) {
    db.with_conn(|c| {
        mindstream_storage_core::note_schema::write_pulled(c, [id], || {
            Ok(c.execute(
                "UPDATE notes SET payload_schema = ?2 WHERE id = ?1",
                params![id, version],
            )?)
        })
    })
    .unwrap();
}

fn version_of(db: &Db, id: &str) -> Option<i64> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT payload_schema FROM notes WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

#[test]
fn a_member_moves_a_note_out_of_a_shared_folder_and_the_owner_moved_it_first() {
    let db = device();
    // Into this account's vault, after the owner moved it on to F.
    note(&db, "n", Some("G"), Some("uid_g"), false, key(10));
    move_here(&db, "n", None, key(40));
    deleted(&db, "uid_g", Some("G"), &moved_to("F", "uid_f", key(20)));
    assert_eq!(
        queued(&db),
        vec![(Some("F".into()), "uid_f".into(), Some("n".into()), None)],
        "this later move goes on from F"
    );

    // The owner's move was later: the member's gives way.
    note(&db, "m", Some("G"), Some("uid_m"), false, key(10));
    move_here(&db, "m", None, key(15));
    deleted(&db, "uid_m", Some("G"), &moved_to("F", "uid_fm", key(20)));
    assert_eq!(state(&db, "m").unwrap().2, "awaiting");
}

#[test]
fn an_item_of_the_vault_that_came_from_where_a_move_here_starts_meets_it() {
    // The shared folder the row left is gone, so its delete cannot be read:
    // the vault, which only this account writes, says it instead.
    let db = device();
    note(&db, "n", Some("G"), Some("uid_g"), false, key(10));
    move_here(&db, "n", Some("F"), key(40));
    let theirs = item("n", None, Some(at("G", "uid_g")), carry(10, 1, 20));
    assert!(pull(&db, &theirs, "uid_v", None));
    assert_eq!(state(&db, "n"), home(Some("F"), None));
    assert_eq!(queued(&db)[0].1, "uid_v", "goes on from the vault's item");

    // In a shared folder the same item gets nothing.
    note(&db, "m", Some("G"), Some("uid_gm"), false, key(10));
    move_here(&db, "m", None, key(40));
    let forged = item("m", Some("F"), Some(at("G", "uid_gm")), key(99));
    assert!(!pull(&db, &forged, "f_m", Some("F")));
}

#[test]
fn a_move_that_went_up_without_this_device_hearing_back_is_its_own() {
    // The sync was cut after the server took the move.
    let db = device();
    note(&db, "n", None, Some("uid_v"), false, key(10));
    move_here(&db, "n", Some("F"), key(20));
    deleted(&db, "uid_v", None, &moved_to("F", "uid_f", key(20)));
    assert!(queued(&db).is_empty());
    let mine = item("n", Some("F"), Some(at(VAULT, "uid_v")), key(20));
    assert!(pull(&db, &mine, "uid_f", Some("F")));
    assert_eq!(state(&db, "n"), home(Some("F"), Some("uid_f")));

    // Or the new item comes first: the delete of the vault item stays
    // queued until the vault says the move went up.
    note(&db, "m", None, Some("uid_vm"), false, key(10));
    move_here(&db, "m", Some("F"), key(20));
    let mine = item("m", Some("F"), Some(at(VAULT, "uid_vm")), key(20));
    assert!(!pull(&db, &mine, "uid_fm", Some("F")));
    assert_eq!(queued(&db).len(), 1);
    deleted(&db, "uid_vm", None, &moved_to("F", "uid_fm", key(20)));
    assert!(queued(&db).is_empty());
    assert!(pull(&db, &mine, "uid_fm", Some("F")));
    assert_eq!(state(&db, "m"), home(Some("F"), Some("uid_fm")));
}

fn seen_of(db: &Db, uid: &str) -> Option<Option<String>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT etag FROM sync_items WHERE state = 'retiring' AND uid = ?1",
            params![uid],
            |r| r.get(0),
        )
        .optional()?)
    })
    .unwrap()
}

#[test]
fn a_copy_is_deleted_only_once_its_item_says_it_is_the_row() {
    let db = device();
    note(&db, "gone", None, Some("uid_g"), false, key(10));
    db.with_conn(|c| {
        mindstream_storage_core::moves::deleted(c, "notes", "gone")?;
        c.execute("DELETE FROM notes WHERE id = 'gone'", [])?;
        Ok(())
    })
    .unwrap();
    // The delete where the row was names a copy; nothing is sent on that
    // word alone.
    deleted(
        &db,
        "uid_g",
        None,
        &moved_to("G", "victim", carry(10, 1, 20)),
    );
    assert_eq!(seen_of(&db, "victim"), Some(None));
    // An item of another row under that uid takes the delete with it.
    let other = item("someone_else", Some("G"), None, key(1));
    assert!(pull(&db, &other, "victim", Some("G")));
    assert_eq!(seen_of(&db, "victim"), None);
    assert!(state(&db, "someone_else").is_some());
}

#[test]
fn of_two_moves_into_one_space_the_later_places_the_row() {
    let db = device();
    db.with_conn(|c| {
        for folder in ["A", "B"] {
            c.execute(
                "INSERT INTO collections (id, parent_collection_id, name, created, modified, space_id,
                 pushed_rev)
             VALUES (?1, 'F', ?1, 1, 1, 'F', 1)",
                params![folder],
            )?;
        }
        Ok(())
    })
    .unwrap();
    let parent = |db: &Db, id: &str| -> Option<String> {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT parent_collection_id FROM notes WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )?)
        })
        .unwrap()
    };
    // This device put it in A at 20 and has not sent it; the other put it
    // in B, later or earlier.
    for (id, theirs, expect) in [("later", 30, "B"), ("earlier", 15, "A")] {
        note(
            &db,
            id,
            Some("F"),
            Some(&format!("uid_{id}")),
            true,
            key(20),
        );
        db.with_conn(|c| {
            c.execute(
                "UPDATE notes SET parent_collection_id = 'A' WHERE id = ?1",
                params![id],
            )?;
            Ok(())
        })
        .unwrap();
        let mut moved = item(id, Some("B"), None, key(theirs));
        moved.parent_folder_id = Some("B".into());
        assert!(pull(&db, &moved, &format!("uid_{id}"), Some("F")));
        assert_eq!(parent(&db, id).as_deref(), Some(expect), "{id}");
    }
}

/// A folder carried into `F` with a note in it, both changed after a later
/// delete for good took the folder's item: the device that carried it hears
/// of the delete after making the carry.
fn carried_folder_deleted() -> Db {
    let db = device();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, name, created, modified, pushed_rev, moved_at)
             VALUES ('q', 'Q', 1, 3000, 1, 10)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "collections", "q", "uid_q", "etag");
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, created, modified, pushed_rev, moved_at)
             VALUES ('inside', 'q', 'inside', 1, 1, 1, 10)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "notes", "inside", "uid_i", "etag");
        mindstream_storage_core::sharing::rehome_folder_subtree(c, "q", Some("F"))?;
        Ok(())
    })
    .unwrap();
    db.with_conn(|c| apply_remote_delete(c, "collections", "uid_q", None, &gone_for_good()))
        .unwrap();
    db
}

fn gone_for_good() -> Fate {
    Fate {
        came_from: None,
        moved_to: None,
        order: Some(key(2000)),
        row: None,
    }
}

/// Whether the folder `q` is here, and how many queued deletes name it.
fn folder_q(db: &Db) -> (bool, i64) {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM collections WHERE id = 'q'),
                    (SELECT count(*) FROM sync_items
                      WHERE kind = 'folder' AND state = 'retiring' AND row_id = 'q')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    })
    .unwrap()
}

fn note_parent(db: &Db, id: &str) -> Option<Option<String>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT parent_collection_id FROM notes WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?)
    })
    .unwrap()
}

/// The deleting device synced first.
#[test]
fn a_carried_folder_deleted_for_good_goes_at_once_even_when_changed_after() {
    let db = carried_folder_deleted();
    assert_eq!(folder_q(&db), (false, 0));
    assert_eq!(note_parent(&db, "inside"), Some(Some("F".into())));
    deleted(&db, "uid_i", None, &gone_for_good());
    assert_eq!(note_parent(&db, "inside"), None, "its own delete takes it");
}

#[test]
fn a_note_changed_after_its_carried_folder_was_deleted_stays_at_the_top() {
    let db = carried_folder_deleted();
    db.with_conn(|c| {
        c.execute("UPDATE notes SET modified = 3000 WHERE id = 'inside'", [])?;
        Ok(())
    })
    .unwrap();
    deleted(&db, "uid_i", None, &gone_for_good());
    assert_eq!(note_parent(&db, "inside"), Some(Some("F".into())));
    assert_eq!(folder_q(&db), (false, 0));
}

/// The device that kept a note in a folder another device deleted synced
/// first: the deleting device sends no delete of the note, and nothing goes
/// up for it. The note's item lives on with a folder nobody has.
#[test]
fn a_clean_note_whose_item_lives_on_stays_when_its_folder_is_deleted_for_good() {
    let db = device();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, created, modified,
                 space_id, pushed_rev)
             VALUES ('k', 'F', 'k', 1, 1, 'F', 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "collections", "k", "f_k", "e");
        Ok(())
    })
    .unwrap();
    note(&db, "kept", Some("F"), Some("f_n"), false, key(10));
    db.with_conn(|c| {
        c.execute("UPDATE notes SET parent_collection_id = 'k'", [])?;
        c.execute("UPDATE notes SET pushed_rev = rev", [])?;
        apply_remote_delete(c, "collections", "f_k", Some("F"), &for_good("k"))
    })
    .unwrap();
    assert_eq!(state(&db, "kept"), home(Some("F"), Some("f_n")));
    assert_eq!(note_parent(&db, "kept"), Some(Some("F".into())));
    let unsent: bool = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT rev > pushed_rev FROM notes WHERE id = 'kept'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(!unsent, "nothing goes up for it");
    let k: bool = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM collections WHERE id = 'k')",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(!k);
}

fn clean_rows(db: &Db) -> i64 {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT (SELECT count(*) FROM notes WHERE rev > pushed_rev)
                  + (SELECT count(*) FROM collections WHERE rev > pushed_rev)",
            [],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

fn folder_parent(db: &Db, id: &str) -> Option<Option<String>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT parent_collection_id FROM collections WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?)
    })
    .unwrap()
}

/// A vault folder `p` holds a subfolder the deleting device never knew of,
/// with a note in it, and the top of the share `F`, with a note of `F`.
/// What the delete did not name stays, at the top; what it named goes, the
/// note of `F` too.
#[test]
fn a_folder_deleted_for_good_leaves_what_its_delete_did_not_name_at_the_top() {
    let db = device();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, created, modified, pushed_rev)
             VALUES ('p', NULL, 'p', 1, 1, 1), ('s', 'p', 's', 1, 1, 1)",
            [],
        )?;
        sync_items::live_for_tests(c, "collections", "p", "uid_p", "e");
        sync_items::live_for_tests(c, "collections", "s", "uid_s", "e");
        c.execute(
            "UPDATE collections SET parent_collection_id = 'p' WHERE id = 'F'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    note(&db, "n", None, Some("uid_n"), false, key(10));
    note(&db, "shared", Some("F"), Some("f_n"), false, key(10));
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET parent_collection_id = 's' WHERE id = 'n'",
            [],
        )?;
        c.execute("UPDATE notes SET pushed_rev = rev", [])?;
        c.execute("UPDATE collections SET pushed_rev = rev", [])?;
        apply_remote_delete(c, "collections", "uid_p", None, &for_good("p"))?;
        apply_remote_delete(c, "notes", "f_n", Some("F"), &for_good("shared"))
    })
    .unwrap();
    assert_eq!(folder_parent(&db, "p"), None);
    assert_eq!(folder_parent(&db, "s"), Some(None));
    assert_eq!(folder_parent(&db, "F"), Some(None));
    assert_eq!(note_parent(&db, "n"), Some(Some("s".into())));
    assert_eq!(state(&db, "shared"), None, "its own delete takes it");
    assert_eq!(clean_rows(&db), 0, "nothing goes up");
}

/// The top of a share has no top to go to: deleted for good, it goes up
/// again while it holds unsent changes, as before.
#[test]
fn the_top_of_a_share_deleted_for_good_stays_while_it_holds_unsent_changes() {
    let db = device();
    db.with_conn(|c| {
        sync_items::live_for_tests(c, "collections", "G", "uid_g", "e");
        Ok(())
    })
    .unwrap();
    note(&db, "edited", Some("G"), Some("g_e"), true, key(10));
    db.with_conn(|c| apply_remote_delete(c, "collections", "uid_g", Some("G"), &for_good("G")))
        .unwrap();
    assert_eq!(folder_parent(&db, "G"), Some(None));
    assert_eq!(note_parent(&db, "edited"), Some(Some("G".into())));
    deleted(&db, "g_e", Some("G"), &for_good("edited"));
    assert_eq!(
        state(&db, "edited"),
        home(Some("G"), None),
        "the edit keeps its id"
    );
    assert!(replaced(&db).is_empty());
}

#[test]
fn a_copy_made_again_here_and_changed_after_the_delete_stays() {
    let db = device();
    note(&db, "kept", None, Some("uid_k"), false, key(10));
    db.with_conn(|c| {
        mindstream_storage_core::moves::deleted(c, "notes", "kept")?;
        c.execute("DELETE FROM notes WHERE id = 'kept'", [])?;
        Ok(())
    })
    .unwrap();
    // The other device's copy came first, changed after the delete.
    let mut copy = item(
        "kept",
        Some("F"),
        Some(at(VAULT, "uid_k")),
        carry(10, 1, 20),
    );
    copy.modified = i64::MAX / 2;
    assert!(pull(&db, &copy, "f_kept", Some("F")));
    deleted(
        &db,
        "uid_k",
        None,
        &moved_to("F", "f_kept", carry(10, 1, 20)),
    );
    assert_eq!(state(&db, "kept"), home(Some("F"), Some("f_kept")));
    assert!(queued(&db).is_empty());
}

#[test]
fn a_row_moved_out_and_back_while_signed_out_keeps_its_item() {
    let db = device();
    note(&db, "n", None, None, true, key(10));
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET from_space = ?1, from_uid = 'uid_v' WHERE id = 'n'",
            params![VAULT],
        )?;
        mindstream_storage_core::sharing::rehome_note_subtree(c, "n", Some("F"))?;
        mindstream_storage_core::sharing::rehome_note_subtree(c, "n", None)?;
        Ok(())
    })
    .unwrap();
    let there = item("n", None, None, key(10));
    assert!(pull(&db, &there, "uid_v", None));
    assert_eq!(state(&db, "n"), home(None, Some("uid_v")));
    assert!(queued(&db).is_empty());
}

#[test]
fn a_folder_copy_goes_at_once_and_what_was_in_it_with_its_own_delete() {
    let db = device();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, name, created, modified, pushed_rev, moved_at)
             VALUES ('q', 'Q', 1, 1, 1, 10)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "collections", "q", "uid_q", "etag");
        mindstream_storage_core::moves::deleted(c, "collections", "q")?;
        c.execute("DELETE FROM collections WHERE id = 'q'", [])?;
        // The other device's copy and a note in it came first.
        c.execute(
            "INSERT INTO collections (id, name, created, modified, space_id, pushed_rev)
             VALUES ('q', 'Q', 1, 1, 'F', 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "collections", "q", "f_q", "etag_f");
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, created, modified, space_id, pushed_rev)
             VALUES ('inside', 'q', 'inside', 1, 1, 'F', 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "notes", "inside", "f_i", "etag");
        Ok(())
    })
    .unwrap();
    let carried = Fate {
        row: Some("q".into()),
        ..moved_to("F", "f_q", carry(10, 1, 20))
    };
    db.with_conn(|c| apply_remote_delete(c, "collections", "uid_q", None, &carried))
        .unwrap();
    assert_eq!(note_parent(&db, "inside"), Some(Some("F".into())));
    deleted(
        &db,
        "f_i",
        Some("F"),
        &Fate {
            came_from: None,
            moved_to: None,
            order: Some(key(2000)),
            row: Some("inside".into()),
        },
    );
    let (left, queued_q): (i64, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT count(*) FROM collections WHERE id = 'q'),
                        (SELECT count(*) FROM sync_items
                          WHERE state = 'retiring' AND uid = 'f_q' AND etag = 'etag_f')",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(
        (left, queued_q),
        (0, 1),
        "the copy goes and its item with it"
    );
    assert_eq!(note_parent(&db, "inside"), None);
}

/// A folder deleted for good offline and then put back by a backup merge
/// has its old item queued for deletion in its own space.
#[test]
fn a_restored_folder_takes_nothing_from_its_old_item() {
    let db = device();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, name, created, modified, pushed_rev)
             VALUES ('r', 'R', 1, 1, 1)",
            [],
        )?;
        sync_items::live_for_tests(c, "collections", "r", "uid_r", "etag");
        mindstream_storage_core::collections::delete(c, "r")?;
        c.execute(
            "INSERT INTO collections (id, name, created, modified, unknown_fields)
             VALUES ('r', 'R', 1, 1, ?1)",
            params![rmp_serde::to_vec_named(&Unknown::from([(
                "colour".to_string(),
                rmpv::Value::from("teal")
            )]))
            .unwrap()],
        )?;
        Ok(())
    })
    .unwrap();
    // A revision of the old item that comes now gives the folder nothing.
    let stale = FolderPayload {
        modified: 1,
        ..remote_folder("r", None, "R")
    };
    claim_folder(&db, stale, "uid_r", "etag_new", None, true).unwrap();
    let (left, kept): (i64, Option<Vec<u8>>) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT count(*), max(unknown_fields) FROM collections WHERE id = 'r'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(left, 1);
    assert_eq!(unknown_from_column(kept).len(), 1);
}

#[test]
fn a_note_moved_out_and_back_in_two_syncs_goes_back_from_its_confirmed_item() {
    let db = device();
    // Moved out of F into the vault and sent; then moved back to F.
    note(&db, "n", None, Some("uid_v"), false, key(20));
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET from_space = 'F', from_uid = 'uid_f' WHERE id = 'n'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    move_here(&db, "n", Some("F"), key(30));
    // The pull brings this device's own first move back.
    deleted(&db, "uid_f", Some("F"), &moved_to(VAULT, "uid_v", key(20)));
    assert_eq!(seen_of(&db, "uid_v"), Some(Some("etag".into())));
    assert_eq!(state(&db, "n"), home(Some("F"), None));
}

#[test]
fn cursor_waits_a_bounded_number_of_syncs_for_a_refused_item() {
    let mut held = 0;
    let mut waits = 0;
    while let Some(next) = hold_again(held) {
        held = next;
        waits += 1;
    }
    assert_eq!(waits, MAX_HOLDS - 1);
}

// ---------- orders as pulled ----------

fn sent<T: Serialize>(value: &T) -> Vec<u8> {
    rmp_serde::to_vec_named(value).unwrap()
}

#[test]
fn a_pulled_order_from_far_ahead_leaves_later_moves_working() {
    let db = device();
    let ahead = MoveKey {
        moved_at: i64::MAX,
        carry_gen: i64::MAX,
        carry_depth: i64::MAX,
        carried_at: i64::MAX,
    };
    assert!(pull(
        &db,
        &NotePayload::pulled(&sent(&item("n", Some("G"), None, ahead))).unwrap(),
        "uid_n",
        Some("G")
    ));
    let folder = FolderPayload {
        order: ahead,
        ..remote_folder("f", Some("G"), "f")
    };
    claim_folder(
        &db,
        FolderPayload::pulled(&sent(&folder)).unwrap(),
        "uid_f",
        "etag",
        Some("G"),
        true,
    )
    .unwrap();

    let now = mindstream_storage_core::time::now_ms();
    db.with_conn(|c| {
        for (table, id) in [("notes", "n"), ("collections", "f")] {
            mindstream_storage_core::moves::carried_row(c, table, id, 1)?;
            mindstream_storage_core::moves::moved(c, table, id)?;
            mindstream_storage_core::tree_batch::trash_row(c, table, id, now)?;
            mindstream_storage_core::tree_batch::restore_row(c, table, id, now)?;
            mindstream_storage_core::moves::deleted(c, table, id)?;
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_pulled_order_below_zero_does_not_stop_the_pull() {
    let db = device();
    let below = MoveKey {
        moved_at: -5,
        carry_gen: -1,
        carry_depth: -1,
        carried_at: -5,
    };
    assert!(pull(
        &db,
        &NotePayload::pulled(&sent(&item("n", Some("G"), None, below))).unwrap(),
        "uid_n",
        Some("G")
    ));
    let folder = FolderPayload {
        order: below,
        ..remote_folder("f", Some("G"), "f")
    };
    claim_folder(
        &db,
        FolderPayload::pulled(&sent(&folder)).unwrap(),
        "uid_f",
        "etag",
        Some("G"),
        true,
    )
    .unwrap();
}

/// A deleted revision's metadata says where its item came from, and one
/// written before that field still reads.
#[test]
fn deleted_item_meta_round_trips_with_and_without_came_from() {
    let meta = ItemMeta {
        item_type: Some(ITEM_TYPE_NOTE.into()),
        order: Some(key(20)),
        row: Some("n".into()),
        came_from: Some(at("F", "uid_f")),
        ..ItemMeta::default()
    };
    let raw = rmp_serde::to_vec_named(&meta).unwrap();
    let read: ItemMeta = rmp_serde::from_slice(&raw).unwrap();
    assert_eq!(read.came_from, Some(at("F", "uid_f")));
    assert_eq!(read.row.as_deref(), Some("n"));

    let old = ItemMeta {
        came_from: None,
        ..meta
    };
    let raw = rmp_serde::to_vec_named(&old).unwrap();
    let read: ItemMeta = rmp_serde::from_slice(&raw).unwrap();
    assert_eq!(read.came_from, None);
    assert_eq!(read.order, Some(key(20)));
    assert_eq!(read.row.as_deref(), Some("n"));
}

/// A folder that waited to go to a folder that has since become read-only
/// here leaves behind the notes in it that were never sent. Nobody else has
/// their ids, so they keep them, at the top of their own space.
#[test]
fn a_note_never_sent_stays_with_its_id_when_its_folder_goes_where_it_cannot() {
    let db = device();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, created, modified,
                 space_id, pushed_rev, claim, from_space, from_uid, awaits_space, awaits_uid)
             VALUES ('k', 'G', 'k', 1, 1, 'G', 1, 'awaiting', 'G', 'uid_k', 'R', 'uid_rk')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    note(&db, "u", Some("G"), None, true, key(10));
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET parent_collection_id = 'k' WHERE id = 'u'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let folder = FolderPayload {
        came_from: Some(at("G", "uid_k")),
        ..remote_folder("k", Some("R"), "k")
    };
    claim_folder(&db, folder, "uid_rk", "etag", Some("R"), false).unwrap();
    let parent: Option<String> = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT parent_collection_id FROM notes WHERE id = 'u'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(state(&db, "u"), home(Some("G"), None));
    assert_eq!(parent.as_deref(), Some("G"));
    assert!(replaced(&db).is_empty());
}

/// Deleting a folder sends a delete for good for it and for each note in
/// it. A member's edited note keeps its id, at the top of the share; the
/// folder stays deleted.
#[test]
fn a_member_keeps_its_edited_note_of_a_deleted_folder_at_the_top() {
    for folder_first in [true, false] {
        let db = device();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO collections (id, parent_collection_id, name, created, modified,
                     space_id, pushed_rev)
                 VALUES ('k', 'G', 'k', 1, 1, 'G', 1)",
                [],
            )?;
            mindstream_storage_core::sync_items::live_for_tests(
                c,
                "collections",
                "k",
                "uid_k",
                "e",
            );
            Ok(())
        })
        .unwrap();
        note(&db, "edited", Some("G"), Some("uid_e"), true, key(10));
        note(&db, "clean", Some("G"), Some("uid_c"), false, key(10));
        db.with_conn(|c| {
            c.execute("UPDATE notes SET parent_collection_id = 'k'", [])?;
            c.execute("UPDATE notes SET pushed_rev = rev WHERE id = 'clean'", [])?;
            if folder_first {
                apply_remote_delete(c, "collections", "uid_k", Some("G"), &for_good("k"))?;
            }
            apply_remote_delete(c, "notes", "uid_e", Some("G"), &for_good("edited"))?;
            apply_remote_delete(c, "notes", "uid_c", Some("G"), &for_good("clean"))?;
            if !folder_first {
                apply_remote_delete(c, "collections", "uid_k", Some("G"), &for_good("k"))?;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(
            state(&db, "edited"),
            home(Some("G"), None),
            "{folder_first}"
        );
        assert_eq!(note_parent(&db, "edited"), Some(Some("G".into())));
        assert_eq!(state(&db, "clean"), None);
        let folder: bool = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM collections WHERE id = 'k')",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(!folder, "{folder_first}");
        assert!(notes_in(&db, None).is_empty(), "nothing went to the vault");
        assert!(replaced(&db).is_empty());
    }
}

/// Two devices kept the same text of a drawing as a copy, with different
/// strokes: the second takes its strokes into the copy the first made.
#[test]
fn a_copy_made_elsewhere_takes_in_what_this_device_holds_beyond_its_text() {
    use mindstream_storage_core::yrs_doc;
    let db = device();
    // Both grew from the note's state, as two devices that synced it.
    let base = yrs_doc::editor_state_for_tests("base");
    let theirs = yrs_doc::append_editor_block_for_tests(&base, 7, "theirs", None);
    let ours = yrs_doc::append_editor_block_for_tests(&base, 8, "ours", None);
    note(&db, "d", Some("G"), Some("uid_d"), true, key(10));
    let copy = mindstream_storage_core::notes::copy_id("d", "");
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET yrs_state = ?1 WHERE id = 'd'",
            params![ours],
        )?;
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, created, modified, space_id,
                 pushed_rev, yrs_state)
             VALUES (?1, 'G', 'd (conflict)', 1, 1000, 'G', 1, ?2)",
            params![copy, theirs],
        )?;
        Ok(())
    })
    .unwrap();
    deleted(&db, "uid_d", Some("G"), &moved_to("R", "uid_rd", key(20)));
    let state: Vec<u8> = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT yrs_state FROM notes WHERE id = ?1",
                params![copy],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(yrs_doc::contains_state(&state, &ours));
    assert!(yrs_doc::contains_state(&state, &theirs));
}

/// Another device kept the same text as a copy, and this device renamed and
/// tagged the note later: the copy takes the later name and both tags.
#[test]
fn a_copy_made_elsewhere_takes_a_later_rename_and_the_tags() {
    let db = device();
    note(&db, "d", Some("G"), Some("uid_d"), true, key(10));
    let copy = mindstream_storage_core::notes::copy_id("d", "");
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET title = 'Renamed', modified = 2000 WHERE id = 'd'",
            [],
        )?;
        c.execute(
            "INSERT INTO note_tags(note_id, tag) VALUES ('d', 'here')",
            [],
        )?;
        c.execute(
            "INSERT INTO note_versions (id, note_id, created, note_kind, body, size)
             VALUES ('v', 'd', 1, 'markdown', x'00', 1)",
            [],
        )?;
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, created, modified, space_id,
                 pushed_rev, tags_state)
             VALUES (?1, 'G', 'd (conflict, 1970-01-01)', 1, 1000, 'G', 1, ?2)",
            params![copy, crate::sync::tags_crdt::init(&["there".into()])],
        )?;
        c.execute(
            "INSERT INTO note_tags(note_id, tag) VALUES (?1, 'there')",
            params![copy],
        )?;
        Ok(())
    })
    .unwrap();
    deleted(&db, "uid_d", Some("G"), &moved_to("R", "uid_rd", key(20)));

    assert_eq!(
        notes_in(&db, Some("G")),
        [(copy.clone(), "Renamed (conflict, 1970-01-01)".to_string())]
    );
    let tags = db
        .with_conn(|c| crate::sync::local_rows::load_tags_for_note(c, &copy))
        .unwrap();
    assert_eq!(tags, ["here", "there"]);
    let history: String = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT note_id FROM note_versions WHERE id = 'v'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(history, copy, "the copy takes the note's history");
    // An earlier name here does not undo the other device's.
    let db = device();
    note(&db, "d", Some("G"), Some("uid_d"), true, key(10));
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, created, modified, space_id,
                 pushed_rev)
             VALUES (?1, 'G', 'Theirs (conflict, 1970-01-01)', 1, 5000, 'G', 1)",
            params![copy],
        )?;
        Ok(())
    })
    .unwrap();
    deleted(&db, "uid_d", Some("G"), &moved_to("R", "uid_rd", key(20)));
    assert_eq!(
        notes_in(&db, Some("G")),
        [(copy, "Theirs (conflict, 1970-01-01)".to_string())]
    );
}

/// Two devices drew on a blank drawing before either synced, and both kept
/// it as the same copy: the strokes of both are in it, though each started
/// its own.
#[test]
fn a_copy_of_a_drawing_takes_strokes_started_apart() {
    use mindstream_storage_core::yrs_doc;
    use yrs::{Map, ReadTxn, StateVector, Transact};
    let drawn = |key: &str| {
        let doc = yrs::Doc::new();
        let elements = doc.get_or_insert_map("excalidraw:elements");
        elements.insert(&mut doc.transact_mut(), key, "stroke");
        let state = doc
            .transact()
            .encode_state_as_update_v1(&StateVector::default());
        state
    };
    let (theirs, ours) = (drawn("theirs"), drawn("ours"));
    let db = device();
    note(&db, "d", Some("G"), Some("uid_d"), true, key(10));
    let copy = mindstream_storage_core::notes::copy_id("d", "");
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET yrs_state = ?1, note_kind = 'freeform' WHERE id = 'd'",
            params![ours],
        )?;
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, created, modified, space_id,
                 pushed_rev, yrs_state, note_kind)
             VALUES (?1, 'G', 'd (conflict)', 1, 1000, 'G', 1, ?2, 'freeform')",
            params![copy, theirs],
        )?;
        Ok(())
    })
    .unwrap();
    deleted(&db, "uid_d", Some("G"), &moved_to("R", "uid_rd", key(20)));
    let state: Vec<u8> = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT yrs_state FROM notes WHERE id = ?1",
                params![copy],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(yrs_doc::contains_state(&state, &ours));
    assert!(yrs_doc::contains_state(&state, &theirs));
}

/// A copy of another version made elsewhere from the same text is not
/// added to: this device's note becomes a copy of its own.
#[test]
fn a_copy_of_a_newer_version_made_elsewhere_is_left_as_it_came() {
    use mindstream_storage_core::yrs_doc;
    let db = device();
    let theirs = yrs_doc::init_with_markdown("theirs");
    let ours = yrs_doc::init_with_markdown("ours");
    note(&db, "d", Some("G"), Some("uid_d"), true, key(10));
    let copy = mindstream_storage_core::notes::copy_id("d", "");
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET yrs_state = ?1 WHERE id = 'd'",
            params![ours],
        )?;
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, created, modified, space_id,
                 pushed_rev, yrs_state, payload_schema)
             VALUES (?1, 'G', 'd (conflict)', 1, 1000, 'G', 1, ?2, 3)",
            params![copy, theirs],
        )?;
        Ok(())
    })
    .unwrap();
    deleted(&db, "uid_d", Some("G"), &moved_to("R", "uid_rd", key(20)));
    let state: Vec<u8> = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT yrs_state FROM notes WHERE id = ?1",
                params![copy],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(state, theirs);
    let kept = replaced(&db);
    assert_eq!(kept.len(), 1);
    assert_ne!(kept[0].1, copy);
    let (state, version): (Vec<u8>, Option<i64>) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT yrs_state, payload_schema FROM notes WHERE id = ?1",
                params![kept[0].1],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!((state, version), (ours, None));
}

/// A note that waited for a space it could see had its attachments go
/// ahead there. When the wait runs out, its copy has them in its own space.
#[test]
fn a_copy_takes_the_attachments_that_went_ahead() {
    let db = device();
    note(&db, "a", Some("G"), Some("uid_a"), true, key(10));
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                 space_id, content_hash)
             VALUES ('x', 'a', 'image/png', x'00', 1, 1, 1, 'G', 'h')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    deleted(&db, "uid_a", Some("G"), &moved_to("F", "uid_fa", key(20)));
    assert_eq!(state(&db, "a").unwrap().2, "awaiting");
    for _ in 0..4 {
        db.with_conn_mut(|c| finish_waiting(c, true)).unwrap();
    }
    let copy = notes_in(&db, Some("G")).remove(0).0;
    let rows: Vec<(String, String, Option<String>)> = db
        .with_conn(|c| {
            let mut stmt =
                c.prepare("SELECT space_id, id, owning_note_id FROM assets ORDER BY space_id")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap();
    assert_eq!(
        rows,
        vec![
            ("F".to_string(), "x".to_string(), None),
            ("G".to_string(), "x".to_string(), Some(copy.clone())),
        ]
    );
    let shown = db
        .with_conn(|c| crate::assets::load_for_note(c, &copy, "x"))
        .unwrap();
    assert_eq!(shown.bytes, vec![0]);
}

/// A folder moved where a member cannot follow sends its changed notes to
/// the member's vault. One the member made there and never sent keeps its id.
#[test]
fn a_never_sent_note_keeps_its_id_when_its_folder_is_moved_out_of_reach() {
    let db = device();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, created, modified,
                 space_id, pushed_rev)
             VALUES ('k', 'G', 'k', 1, 1, 'G', 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "collections", "k", "uid_k", "e");
        Ok(())
    })
    .unwrap();
    note(&db, "fresh", Some("G"), None, true, key(10));
    note(&db, "sent", Some("G"), Some("uid_s"), true, key(10));
    // Waits for where another move took it: no item here, and sent.
    note(&db, "waits", Some("G"), None, true, key(10));
    db.with_conn(|c| {
        c.execute("UPDATE notes SET parent_collection_id = 'k'", [])?;
        c.execute("UPDATE notes SET claim = 'awaiting' WHERE id = 'waits'", [])?;
        apply_remote_delete(
            c,
            "collections",
            "uid_k",
            Some("G"),
            &moved_to("R", "uid_rk", key(20)),
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(state(&db, "fresh"), home(None, None));
    assert_eq!(state(&db, "sent"), None);
    assert_eq!(state(&db, "waits"), None);
    let kept: Vec<String> = replaced(&db).into_iter().map(|(old, _)| old).collect();
    assert_eq!(kept, ["sent", "waits"]);
}

/// A copy of the same text that someone moved to another folder since is
/// not added to: this device's leftover becomes a copy of its own here.
#[test]
fn a_copy_moved_elsewhere_is_not_added_to() {
    let db = device();
    note(&db, "d", Some("G"), Some("uid_d"), true, key(10));
    let first = mindstream_storage_core::notes::copy_id("d", "");
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, created, modified, space_id)
             VALUES (?1, 'F', 'd (conflict)', 1, 1000, 'F')",
            params![first],
        )?;
        Ok(())
    })
    .unwrap();
    deleted(&db, "uid_d", Some("G"), &moved_to("R", "uid_rd", key(20)));
    let kept = notes_in(&db, Some("G"));
    assert_eq!(kept.len(), 1);
    assert_ne!(kept[0].0, first);
    assert_eq!(notes_in(&db, Some("F")).len(), 1);
}

/// The delete for good the deleting device sends, read back as a pull
/// reads it (`drain_retiring_absorbing`).
fn deleted_for_good(row: &str, at: i64) -> Fate {
    let meta = ItemMeta {
        item_type: Some(ITEM_TYPE_NOTE.into()),
        order: Some(key(at)),
        row: Some(row.into()),
        ..ItemMeta::default()
    };
    let raw = rmp_serde::to_vec_named(&meta).unwrap();
    Fate::of(&rmp_serde::from_slice(&raw).unwrap())
}

fn deleted_notes(db: &Db) -> Vec<(String, String)> {
    db.with_conn(|c| {
        let mut stmt = c.prepare("SELECT id, space_id FROM deleted_notes ORDER BY id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

#[test]
fn another_device_of_the_space_records_a_note_deleted_for_good() {
    let db = device();
    note(&db, "n", Some("G"), Some("uid_n"), false, key(10));
    deleted(&db, "uid_n", Some("G"), &deleted_for_good("n", 500));
    assert_eq!(state(&db, "n"), None);
    assert_eq!(deleted_notes(&db), vec![("n".into(), "G".into())]);
}

#[test]
fn a_device_that_joins_later_records_a_note_it_never_had() {
    // A first pull lists the space's deleted items too.
    let db = device();
    deleted(&db, "uid_n", Some("G"), &deleted_for_good("n", 500));
    assert_eq!(deleted_notes(&db), vec![("n".into(), "G".into())]);
}

#[test]
fn a_note_moved_out_of_reach_is_not_recorded_as_deleted() {
    let db = device();
    note(&db, "n", Some("G"), Some("uid_n"), false, key(10));
    let fate = Fate {
        row: Some("n".into()),
        ..moved_to("unseen", "uid_x", key(500))
    };
    deleted(&db, "uid_n", Some("G"), &fate);
    assert!(deleted_notes(&db).is_empty());
}

#[test]
fn a_note_an_unsent_edit_keeps_is_not_deleted() {
    let db = device();
    note(&db, "n", Some("G"), Some("uid_n"), true, key(10));
    deleted(&db, "uid_n", Some("G"), &deleted_for_good("n", 500));
    assert!(state(&db, "n").is_some());
    assert!(deleted_notes(&db).is_empty());
}

/// A plugin's data on the note `id`, as a job or a note event writes it.
fn plugin_write(db: &Db, id: &str) {
    use mindstream_storage_core::plugin_data;
    let writes = [("score".to_string(), Some("3".to_string()))];
    let outcome = db
        .with_conn_mut(|c| plugin_data::write(c, "com.example.p", id, &writes))
        .unwrap();
    assert_eq!(outcome, plugin_data::WriteOutcome::Written);
}

/// The folder `id` at the top of the share `scope`, as the item `id`.
fn folder_in(db: &Db, id: &str, scope: &str) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, created, modified,
                 space_id, pushed_rev)
             VALUES (?1, ?2, ?1, 1, 1, ?2, 1)",
            params![id, scope],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "collections", id, id, "etag");
        Ok(())
    })
    .unwrap();
}

/// The note `id` is in the folder `folder`, here and on the server.
fn file_synced(db: &Db, id: &str, folder: &str) {
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET parent_collection_id = ?2, rev = rev + 1, pushed_rev = rev + 1
              WHERE id = ?1",
            params![id, folder],
        )?;
        Ok(())
    })
    .unwrap();
}

/// A plugin wrote to notes nobody edited here. None of them is brought back
/// or copied for that: they go as another device left them.
#[test]
fn an_unsent_plugin_write_alone_keeps_no_note() {
    let db = device();
    for id in ["gone", "away", "ro", "on"] {
        note(&db, id, Some("G"), Some(id), false, key(10));
        plugin_write(&db, id);
    }
    deleted(&db, "gone", Some("G"), &deleted_for_good("gone", 500));
    assert_eq!(state(&db, "gone"), None);
    assert_eq!(deleted_notes(&db), vec![("gone".into(), "G".into())]);

    // Moved where this device cannot follow, at once or a sync later.
    deleted(&db, "ro", Some("G"), &moved_to("R", "x", key(20)));
    deleted(&db, "away", Some("G"), &moved_to("elsewhere", "x", key(20)));
    for _ in 0..2 {
        db.with_conn_mut(|c| finish_waiting(c, true)).unwrap();
    }
    assert_eq!((state(&db, "ro"), state(&db, "away")), (None, None));

    // Moved on, then deleted for good before the item it waits for came.
    deleted(&db, "on", Some("G"), &moved_to("F", "uid_f", key(20)));
    assert_eq!(state(&db, "on").unwrap().2, "awaiting");
    deleted(&db, "uid_f", Some("F"), &deleted_for_good("on", 500));
    assert_eq!(notes_in(&db, Some("G")), []);
    assert!(replaced(&db).is_empty());

    // Its folder goes first, which puts it at the top.
    folder_in(&db, "sub", "G");
    note(&db, "in", Some("G"), Some("uid_in"), false, key(10));
    file_synced(&db, "in", "sub");
    plugin_write(&db, "in");
    db.with_conn(|c| apply_remote_delete(c, "collections", "sub", Some("G"), &for_good("sub")))
        .unwrap();
    assert_eq!(note_parent(&db, "in"), Some(Some("G".into())));
    deleted(&db, "uid_in", Some("G"), &deleted_for_good("in", 500));
    assert_eq!(state(&db, "in"), None);

    // Nor does the top of a share come back for it.
    note(&db, "last", Some("F"), Some("uid_last"), false, key(10));
    plugin_write(&db, "last");
    db.with_conn(|c| {
        mindstream_storage_core::sync_items::live_for_tests(c, "collections", "F", "F", "etag");
        apply_remote_delete(c, "collections", "F", Some("F"), &for_good("F"))
    })
    .unwrap();
    let top: i64 = db
        .with_conn(|c| {
            Ok(
                c.query_row("SELECT COUNT(*) FROM collections WHERE id = 'F'", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!((top, state(&db, "last")), (0, None));

    // An edit counts, whichever of the two came first.
    for (id, first) in [("before", true), ("after", false)] {
        note(&db, id, Some("G"), Some(id), false, key(10));
        if first {
            plugin_write(&db, id);
        }
        db.with_conn(|c| {
            c.execute("UPDATE notes SET body = 'mine' WHERE id = ?1", params![id])?;
            Ok(())
        })
        .unwrap();
        if !first {
            plugin_write(&db, id);
        }
        deleted(&db, id, Some("G"), &deleted_for_good(id, 500));
        assert_eq!(state(&db, id), home(Some("G"), None), "{id}");
    }
}

/// The data still follows a note that moves where this device can go, also
/// when the folder it was in went where it cannot.
#[test]
fn an_unsent_plugin_write_follows_the_note() {
    use mindstream_storage_core::plugin_data;
    let db = device();
    for scope in ["F", "G"] {
        let (sub, id) = (format!("sub-{scope}"), format!("in-{scope}"));
        folder_in(&db, &sub, scope);
        note(&db, &id, Some(scope), Some(&id), false, key(10));
        file_synced(&db, &id, &sub);
        plugin_write(&db, &id);
        let to = moved_to("R", "uid_rs", key(20));
        db.with_conn(|c| apply_remote_delete(c, "collections", &sub, Some(scope), &to))
            .unwrap();
        assert_eq!(state(&db, &id), home(Some(scope), Some(&id)));
    }

    note(&db, "n", Some("G"), Some("uid_n"), false, key(10));
    plugin_write(&db, "n");
    deleted(&db, "uid_n", Some("G"), &moved_to("F", "uid_f", key(20)));
    let there = item("n", Some("F"), Some(at("G", "uid_n")), key(20));
    assert!(pull(&db, &there, "uid_f", Some("F")));
    assert_eq!(state(&db, "n"), home(Some("F"), Some("uid_f")));
    let subject = db
        .with_conn(|c| plugin_data::subject(c, "com.example.p", "n"))
        .unwrap()
        .unwrap();
    assert_eq!(subject.entries["score"], "3");
}

/// The note `row` moved out of the space at `at`, to a space this device
/// cannot see.
fn moved_out(row: &str, at: i64) -> Fate {
    Fate {
        row: Some(row.into()),
        ..moved_to("unseen", "uid_x", key(at))
    }
}

#[test]
fn a_note_revived_and_then_moved_out_is_not_deleted_for_a_device_that_joins_later() {
    // The first pull lists the old item's delete for good, then the delete
    // of the item the revived note had, which moved it out.
    let db = device();
    deleted(&db, "uid_n", Some("G"), &deleted_for_good("n", 500));
    deleted(&db, "uid_n2", Some("G"), &moved_out("n", 600));
    assert!(deleted_notes(&db).is_empty());
}

#[test]
fn a_move_from_before_a_delete_for_good_leaves_the_record() {
    let db = device();
    deleted(&db, "uid_n", Some("G"), &deleted_for_good("n", 500));
    deleted(&db, "uid_old", Some("G"), &moved_out("n", 400));
    assert_eq!(deleted_notes(&db), vec![("n".into(), "G".into())]);
}

#[test]
fn a_note_that_comes_back_is_no_longer_recorded_as_deleted() {
    let db = device();
    deleted(&db, "uid_n", Some("G"), &deleted_for_good("n", 500));
    note(&db, "n", Some("G"), Some("uid_n2"), false, key(600));
    assert!(deleted_notes(&db).is_empty());
}

#[test]
fn a_delete_for_good_from_time_zero_is_recorded_without_failing_the_pull() {
    let db = device();
    deleted(&db, "uid_n", Some("G"), &deleted_for_good("n", 0));
    assert_eq!(deleted_notes(&db), vec![("n".into(), "G".into())]);
}

/// A folder this device moved, edited where it was by a later version: the
/// move stands, and the fields that version added go with the folder.
#[test]
fn a_moved_folder_takes_the_fields_of_an_edit_its_move_stands_over() {
    let db = device();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, name, created, modified, pushed_rev)
             VALUES ('v', 'V', 1, 1, 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "collections", "v", "uid_v", "etag");
        mindstream_storage_core::sharing::rehome_folder_subtree(c, "v", Some("F"))?;
        Ok(())
    })
    .unwrap();
    let unknown = Unknown::from([("colour".to_string(), rmpv::Value::from("teal"))]);
    let edited = FolderPayload {
        unknown: unknown.clone(),
        ..remote_folder("v", None, "renamed there")
    };
    claim_folder(&db, edited, "uid_v", "etag_new", None, true).unwrap();

    let (space, name, stored): (String, String, Option<Vec<u8>>) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT space_id, name, unknown_fields FROM collections WHERE id = 'v'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap();
    assert_eq!((space.as_str(), name.as_str()), ("F", "V"));
    assert_eq!(unknown_from_column(stored), unknown);
}

/// What went along with a moved folder is in it again, once, whichever of the
/// deletes comes first.
#[test]
fn a_moved_folder_gets_back_what_went_along_in_either_order() {
    for folder_first in [true, false] {
        let db = device();
        db.with_conn(|c| {
            for (id, parent) in [("v", None), ("s", Some("v"))] {
                c.execute(
                    "INSERT INTO collections (id, parent_collection_id, name, created, modified,
                         pushed_rev)
                     VALUES (?1, ?2, ?1, 1, 1, 1)",
                    params![id, parent],
                )?;
                let uid = format!("old_{id}");
                mindstream_storage_core::sync_items::live_for_tests(
                    c,
                    "collections",
                    id,
                    &uid,
                    "etag",
                );
            }
            Ok(())
        })
        .unwrap();
        for (id, parent) in [("n", "v"), ("m", "s")] {
            note(&db, id, None, Some(&format!("old_{id}")), false, key(10));
            file_synced(&db, id, parent);
        }
        let mut deletes = vec![
            ("collections", "v"),
            ("collections", "s"),
            ("notes", "n"),
            ("notes", "m"),
        ];
        if !folder_first {
            deletes.reverse();
        }
        for (table, id) in deletes {
            let fate = Fate {
                row: Some(id.into()),
                ..moved_to("F", &format!("new_{id}"), key(20))
            };
            db.with_conn(|c| apply_remote_delete(c, table, &format!("old_{id}"), None, &fate))
                .unwrap();
        }
        let left: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(left, 2, "folder first: {folder_first}");

        let from = |id: &str| Some(at(VAULT, &format!("old_{id}")));
        for (id, parent) in [("v", "F"), ("s", "v")] {
            let mut payload = remote_folder(id, Some(parent), id);
            (payload.came_from, payload.order) = (from(id), key(20));
            claim_folder(&db, payload, &format!("new_{id}"), "etag", Some("F"), true).unwrap();
        }
        for (id, parent) in [("n", "v"), ("m", "s")] {
            let mut payload = item(id, Some("F"), from(id), key(20));
            payload.parent_folder_id = Some(parent.into());
            assert!(pull(&db, &payload, &format!("new_{id}"), Some("F")));
        }
        db.with_conn_mut(follow_parent_space).unwrap();
        db.with_conn_mut(|c| finish_waiting(c, true)).unwrap();

        let rows: Vec<String> = db
            .with_conn(|c| {
                let mut stmt = c.prepare(
                    "SELECT id || ' in ' || parent_collection_id || ' of ' || space_id
                       FROM collections WHERE id IN ('v', 's')
                     UNION ALL
                     SELECT id || ' in ' || parent_collection_id || ' of ' || space_id FROM notes
                      ORDER BY 1",
                )?;
                let rows = stmt.query_map([], |r| r.get(0))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            })
            .unwrap();
        assert_eq!(
            rows,
            ["m in s of F", "n in v of F", "s in v of F", "v in F of F"],
            "folder first: {folder_first}"
        );
        assert!(queued(&db).is_empty());
    }
}
