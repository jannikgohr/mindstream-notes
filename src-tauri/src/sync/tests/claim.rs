//! Which space may write a row, and how a row is let go.

use super::fixtures::{at, remote_folder, remote_note};
use super::*;
use mindstream_storage_core::placements::Placement;

/// A note row with the given home. `uid` is its item in that home, if it
/// has one.
fn note(conn: &Connection, id: &str, scope: Option<&str>, uid: Option<&str>, dirty: i64) {
    conn.execute(
        "INSERT INTO notes(id, title, body, position, created, modified,
                           share_scope_id, etebase_uid, etebase_etag, dirty)
         VALUES (?1, ?1, '', 0, 1, 1, ?2, ?3, 'etag', ?4)",
        params![id, scope, uid, dirty],
    )
    .unwrap();
}

fn claimable(db: &Db, id: &str, scope: Option<&str>) -> bool {
    db.with_conn(|c| may_claim(c, "notes", id, scope)).unwrap()
}

#[test]
fn row_that_does_not_exist_yet_is_anyones_to_create() {
    let db = open_memory_for_tests();
    assert!(claimable(&db, "new", None));
    assert!(claimable(&db, "new", Some("share_a")));
}

#[test]
fn item_may_write_a_row_of_its_own_space() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        note(c, "mine", None, Some("uid_v"), 0);
        note(c, "shared", Some("share_a"), Some("uid_a"), 0);
        // Not uploaded yet, and still its own space's.
        note(c, "draft", Some("share_a"), None, 1);
        Ok(())
    })
    .unwrap();

    assert!(claimable(&db, "mine", None));
    assert!(claimable(&db, "shared", Some("share_a")));
    assert!(claimable(&db, "draft", Some("share_a")));
}

/// The attack this rule exists for: someone who can write to a folder
/// shared with you puts an item there that carries the id of one of your
/// own notes.
#[test]
fn item_in_a_shared_folder_cannot_take_over_a_note_of_the_vault() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        note(c, "mine", None, Some("uid_v"), 0);
        note(c, "mine_edited", None, Some("uid_v2"), 1);
        // New on this device and not uploaded yet. Still mine.
        note(c, "mine_new", None, None, 1);
        Ok(())
    })
    .unwrap();

    for id in ["mine", "mine_edited", "mine_new"] {
        assert!(!claimable(&db, id, Some("share_a")), "{id}");
    }
}

#[test]
fn item_cannot_take_over_a_row_of_another_shared_folder_or_pull_one_into_the_vault() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        note(c, "in_a", Some("share_a"), Some("uid_a"), 0);
        // Moved into share A on this device, waiting to be uploaded there.
        note(c, "to_a", Some("share_a"), None, 1);
        Ok(())
    })
    .unwrap();

    for id in ["in_a", "to_a"] {
        assert!(
            !claimable(&db, id, Some("share_b")),
            "{id} by another share"
        );
        assert!(!claimable(&db, id, None), "{id} by the vault");
    }
}

/// A note on its way into a shared folder, seen from a second device that
/// has unsent edits to it. The vault deletes its item, which lets the row
/// go, and only then may the shared folder take it.
#[test]
fn row_its_home_has_let_go_of_may_be_claimed_by_another_space() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        note(c, "moving", None, Some("uid_v"), 1);
        Ok(())
    })
    .unwrap();
    assert!(!claimable(&db, "moving", Some("share_a")));

    db.with_conn(|c| apply_remote_delete(c, "notes", "uid_v", None))
        .unwrap();

    assert!(claimable(&db, "moving", Some("share_a")));
    // It is still the vault's to keep, should nothing claim it.
    assert!(claimable(&db, "moving", None));
}

#[test]
fn deletion_lets_go_of_an_edited_row_and_removes_a_clean_one() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        note(c, "edited", None, Some("uid_edited"), 1);
        note(c, "clean", None, Some("uid_clean"), 0);
        for (id, owner) in [("img_edited", "edited"), ("img_clean", "clean")] {
            c.execute(
                "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created, modified,
                                    etebase_uid, dirty, content_hash)
                 VALUES (?1, ?2, 'image/png', x'00', 1, 1, 1, 'uid_' || ?1, 0, 'hash_' || ?1)",
                params![id, owner],
            )?;
        }
        apply_remote_delete(c, "notes", "uid_edited", None)?;
        apply_remote_delete(c, "notes", "uid_clean", None)?;

        // The note goes up again, and its image with it: a device that
        // pulled while the note was gone has passed the image over.
        let again: Vec<String> = c
            .prepare("SELECT id FROM assets WHERE dirty = 1")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(again, ["img_edited"]);

        let (uid, released, dirty): (Option<String>, i64, i64) = c.query_row(
            "SELECT etebase_uid, released, dirty FROM notes WHERE id = 'edited'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!((uid, released, dirty), (None, 1, 1));
        let clean: i64 = c.query_row("SELECT COUNT(*) FROM notes WHERE id = 'clean'", [], |r| {
            r.get(0)
        })?;
        assert_eq!(clean, 0);
        Ok(())
    })
    .unwrap();
}

/// An item's uid means something in its own collection only. A deletion
/// in one space must not reach a row of another that happens to carry the
/// same uid, which a hostile member could arrange.
#[test]
fn deletion_reaches_only_rows_of_the_space_it_came_from() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        note(c, "mine", None, Some("uid_same"), 0);
        note(c, "mine_edited", None, Some("uid_same_2"), 1);
        apply_remote_delete(c, "notes", "uid_same", Some("share_a"))?;
        apply_remote_delete(c, "notes", "uid_same_2", Some("share_a"))?;

        let rows: Vec<(String, Option<String>, i64)> = c
            .prepare("SELECT id, etebase_uid, released FROM notes ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(
            rows,
            vec![
                ("mine".to_string(), Some("uid_same".to_string()), 0),
                ("mine_edited".to_string(), Some("uid_same_2".to_string()), 0),
            ]
        );
        Ok(())
    })
    .unwrap();
}

/// Being put in a space on this device gives a row somewhere to go, so it
/// stops being up for grabs.
#[test]
fn moving_a_released_row_locally_takes_the_mark_off() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections(id, name, position, created, modified, dirty)
             VALUES ('folder', 'F', 0, 1, 1, 0)",
            [],
        )?;
        note(c, "moving", None, Some("uid_v"), 1);
        c.execute(
            "UPDATE notes SET parent_collection_id = 'folder' WHERE id = 'moving'",
            [],
        )?;
        apply_remote_delete(c, "notes", "uid_v", None)?;
        assert!(may_claim(c, "notes", "moving", Some("share_b"))?);

        crate::sharing::rehome_folder_subtree(c, "folder", Some("share_a"))?;

        assert!(!may_claim(c, "notes", "moving", Some("share_b"))?);
        assert!(may_claim(c, "notes", "moving", Some("share_a"))?);
        Ok(())
    })
    .unwrap();
}

/// An attachment lives where its note does. One that names a note in
/// another space is somebody attaching to a note that is not theirs.
#[test]
fn asset_is_not_attached_to_a_note_of_another_space() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        note(c, "mine", None, Some("uid_v"), 0);
        note(c, "shared", Some("share_a"), Some("uid_a"), 0);
        Ok(())
    })
    .unwrap();
    let asset = |id: &str, note_id: &str| AssetPayload {
        id: id.into(),
        owning_note_id: note_id.into(),
        mime_type: "image/png".into(),
        bytes: vec![1, 2, 3],
        size: 3,
        created: 1,
        modified: 1,
    };

    let foreign =
        apply_asset_payload(&db, &asset("a1", "mine"), "uid_a1", "etag", Some("share_a")).unwrap();
    assert!(matches!(foreign, ApplyAssetOutcome::Orphaned));
    let own = apply_asset_payload(
        &db,
        &asset("a2", "shared"),
        "uid_a2",
        "etag",
        Some("share_a"),
    )
    .unwrap();
    assert!(matches!(own, ApplyAssetOutcome::Applied(_)));
    let count: i64 = db
        .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM assets", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn cursor_waits_a_bounded_number_of_syncs_for_a_refused_item() {
    // A row that is moving is settled by the next sync. What is still
    // refused after the last wait is dropped.
    let mut waited = 0;
    let mut waits = 0;
    while let Some(count) = hold_again(waited) {
        waited = count;
        waits += 1;
        assert!(waits < 100, "the waiting never ends");
    }
    assert_eq!(waits, MAX_HOLDS - 1);
    assert_eq!(hold_again(MAX_HOLDS), None);
    assert_eq!(held_key("scope:abc"), "held:scope:abc");
}

/// A folder this account shares (`mine`) or one shared with it.
fn shared_folder(conn: &Connection, scope: &str, mine: bool) {
    conn.execute(
        "INSERT INTO collections(id, name, position, created, modified, share_scope_id,
                                 share_id, shared_by_me, dirty)
         VALUES (?1, ?1, 0, 1, 1, ?1, ?1, ?2, 0)",
        params![scope, mine],
    )
    .unwrap();
}

fn record(conn: &Connection, id: &str, scope: Option<&str>, at: i64) {
    let record = Placement {
        id: id.into(),
        scope: scope.map(str::to_string),
        moved_at: at,
        carried_at: 0,
        depth: 0,
        gen: 0,
        nonce: "n".into(),
        deleted: false,
        taken_from: Vec::new(),
        lost: Vec::new(),
    };
    take_placement(conn, &record, &format!("uid_record_{at}"), "etag").unwrap();
}

/// Two devices moved one note to two folders while apart. Each folder has
/// an item for it, and this device has the row in the folder that lost.
#[test]
fn item_takes_a_note_from_another_space_only_where_the_account_moved_it() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        shared_folder(c, "share_a", true);
        shared_folder(c, "share_b", true);
        note(c, "moved", Some("share_a"), Some("uid_a"), 0);
        c.execute(
            "UPDATE notes SET parent_collection_id = 'share_a', body = 'here' WHERE id = 'moved'",
            [],
        )?;
        c.execute(
            "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created, modified,
                                etebase_uid, share_scope_id, dirty, content_hash)
             VALUES ('img', 'moved', 'image/png', x'00', 1, 1, 1, 'uid_img', 'share_a', 0, 'hash_' || 'img')",
            [],
        )?;
        c.execute(
            "INSERT INTO asset_refs(asset_id, note_id) VALUES ('img', 'moved')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let from_b = |db: &Db| {
        let item = remote_note("moved", Some("share_b"), None);
        claim_note(db, &item, "uid_b", "etag_b", Some("share_b"), true).unwrap()
    };

    // An item alone says nothing, and neither does the record of this
    // device's own move into the folder the row is in.
    assert!(matches!(from_b(&db), Pulled::Refused));
    db.with_conn(|c| {
        record(c, "moved", Some("share_a"), 50);
        Ok(())
    })
    .unwrap();
    assert!(matches!(from_b(&db), Pulled::Refused));

    // The other device's move was the later one.
    db.with_conn(|c| {
        record(c, "moved", Some("share_b"), 60);
        // A note the account once moved to the same folder, and that
        // somebody else has moved on since.
        note(c, "moved_on", Some("share_c"), Some("uid_c"), 0);
        record(c, "moved_on", Some("share_b"), 60);
        Ok(())
    })
    .unwrap();
    // A folder this account can only read would drop what the row holds.
    // The row stays, to be kept as a new note where it is.
    db.with_conn(|c| Ok(c.execute("UPDATE notes SET dirty = 1 WHERE id = 'moved'", [])?))
        .unwrap();
    let read_only = remote_note("moved", Some("share_b"), None);
    let taken = claim_note(&db, &read_only, "uid_b", "etag_b", Some("share_b"), false).unwrap();
    assert!(matches!(taken, Pulled::Refused));
    db.with_conn(|c| Ok(c.execute("UPDATE notes SET dirty = 0 WHERE id = 'moved'", [])?))
        .unwrap();

    let forged = remote_note("moved_on", Some("share_b"), None);
    let taken = claim_note(&db, &forged, "uid_x", "etag", Some("share_b"), true).unwrap();
    assert!(
        matches!(taken, Pulled::Refused),
        "a record does not bring back a row that left on someone else's word"
    );
    assert!(matches!(from_b(&db), Pulled::Done(Some(_))));
    db.with_conn(|c| {
        type Row = (Option<String>, Option<String>, Option<String>, i64, i64);
        let row: Row = c.query_row(
            "SELECT share_scope_id, parent_collection_id, etebase_uid, dirty, released
               FROM notes WHERE id = 'moved'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        let taken_from: String = c.query_row(
            "SELECT taken_from FROM placements WHERE id = 'moved'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(taken_from, "[]", "once there, it is taken from nowhere");
        assert_eq!(
            row,
            (
                Some("share_b".into()),
                Some("share_b".into()),
                Some("uid_b".into()),
                // What it held in the other folder goes up to this one.
                1,
                0
            )
        );
        let left: (Option<String>, Option<String>) = c.query_row(
            "SELECT share_scope_id, row_id FROM tombstones WHERE etebase_uid = 'uid_a'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(left, (Some("share_a".into()), Some("moved".into())));
        // An image another device added before it heard of the move has an
        // item in the folder the note left, and nothing to move it.
        c.execute(
            "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created, modified,
                                etebase_uid, share_scope_id, dirty, content_hash)
             VALUES ('late', 'moved', 'image/png', x'00', 1, 1, 1, 'uid_late', 'share_a', 0, 'hash_' || 'late')",
            [],
        )?;
        // The same with nobody for owner: the note's row was deleted and
        // made again, and only shows it.
        c.execute(
            "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created, modified,
                                etebase_uid, share_scope_id, dirty, content_hash)
             VALUES ('shown', NULL, 'image/png', x'01', 1, 1, 1, 'uid_shown', 'share_a', 0, 'hash_' || 'shown')",
            [],
        )?;
        c.execute(
            "INSERT INTO asset_refs(asset_id, note_id) VALUES ('shown', 'moved')",
            [],
        )?;
        bring_attachments_along(c)?;
        let shown: (Option<String>, Option<String>) = c.query_row(
            "SELECT share_scope_id, owning_note_id FROM assets WHERE id = 'shown'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(shown, (Some("share_b".into()), Some("moved".into())));
        let late: (Option<String>, Option<String>, i64) = c.query_row(
            "SELECT share_scope_id, etebase_uid,
                    (SELECT COUNT(*) FROM tombstones WHERE etebase_uid = 'uid_late')
               FROM assets WHERE id = 'late'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(late, (Some("share_b".into()), None, 1));
        let image: (Option<String>, Option<String>, i64, i64) = c.query_row(
            "SELECT share_scope_id, etebase_uid, dirty,
                    (SELECT COUNT(*) FROM tombstones WHERE etebase_uid = 'uid_img')
               FROM assets WHERE id = 'img'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        assert_eq!(
            image,
            (Some("share_b".into()), None, 1, 1),
            "the attachment goes with the note"
        );
        Ok(())
    })
    .unwrap();
}

/// Two devices moved one folder to two shared folders, and the other one's
/// move was the later. This device follows.
#[test]
fn folder_the_account_moved_elsewhere_takes_what_is_in_it_along() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        shared_folder(c, "share_a", true);
        shared_folder(c, "share_b", true);
        for (id, parent, uid) in [("moved", "share_a", "uid_f"), ("inner", "moved", "uid_i")] {
            c.execute(
                "INSERT INTO collections(id, parent_collection_id, name, position, created,
                                         modified, etebase_uid, share_scope_id, dirty)
                 VALUES (?1, ?2, ?1, 0, 1, 1, ?3, 'share_a', 0)",
                params![id, parent, uid],
            )?;
        }
        // The other device had it and carried it to its folder.
        note(c, "kid", Some("share_a"), Some("uid_kid"), 0);
        // Made here after this device's move, so the other never saw it.
        note(c, "late", Some("share_a"), Some("uid_late"), 0);
        note(c, "beside", Some("share_a"), Some("uid_beside"), 0);
        // The other device moved this one on to a third folder afterwards.
        note(c, "moved_on", Some("share_a"), Some("uid_on"), 0);
        c.execute(
            "UPDATE notes SET parent_collection_id = 'inner'
              WHERE id IN ('kid', 'late', 'moved_on')",
            [],
        )?;
        // Carried by the other device too, and deleted there since.
        note(c, "gone", Some("share_a"), Some("uid_gone"), 0);
        c.execute(
            "UPDATE notes SET parent_collection_id = 'moved' WHERE id IN ('kid', 'gone')",
            [],
        )?;
        // This device's own move carried them all to the first folder.
        for id in ["moved", "inner", "kid", "gone", "late", "moved_on"] {
            record(c, id, Some("share_a"), 50);
        }
        for id in ["moved", "inner", "kid", "gone"] {
            record(c, id, Some("share_b"), 60);
        }
        record(c, "moved_on", Some("share_c"), 70);
        Ok(())
    })
    .unwrap();

    let item = remote_folder("moved", Some("share_b"), "moved");
    let taken = claim_folder(&db, item, "uid_fb", "etag", Some("share_b"), true).unwrap();
    assert!(matches!(taken, Pulled::Done(Some(_))));
    type Row = (String, Option<String>, Option<String>, i64);
    let rows = |c: &Connection| -> rusqlite::Result<Vec<Row>> {
        c.prepare(
            "SELECT id, share_scope_id, etebase_uid, released FROM collections
              WHERE id IN ('moved', 'inner')
             UNION ALL
             SELECT id, share_scope_id, etebase_uid, released FROM notes ORDER BY 1",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect()
    };
    let a = || Some("share_a".to_string());
    let b = || Some("share_b".to_string());
    db.with_conn(|c| {
        assert_eq!(
            rows(c)?,
            [
                ("beside".into(), a(), Some("uid_beside".into()), 0),
                // The other device sends items for these. They wait, and
                // what is under one that waits waits with it.
                ("gone".into(), a(), None, WAITS),
                ("inner".into(), a(), None, WAITS),
                ("kid".into(), a(), None, WAITS),
                ("late".into(), a(), None, WAITS),
                ("moved".into(), b(), Some("uid_fb".into()), 0),
                ("moved_on".into(), a(), Some("uid_on".into()), 0),
            ]
        );
        // Not for another folder whose move lost, and nothing sends them
        // meanwhile.
        assert!(!may_claim(c, "notes", "kid", Some("share_c"))?);
        assert!(may_claim(c, "notes", "kid", Some("share_b"))?);
        Ok(())
    })
    .unwrap();
    assert!(load_dirty_folders(&db, Some("share_a")).unwrap().is_empty());

    let kid = remote_note("kid", Some("moved"), None);
    let taken = claim_note(&db, &kid, "uid_kid_b", "etag", Some("share_b"), true).unwrap();
    assert!(matches!(taken, Pulled::Done(Some(_))));
    let inner = remote_folder("inner", Some("moved"), "inner");
    let taken = claim_folder(&db, inner, "uid_ib", "etag", Some("share_b"), true).unwrap();
    assert!(matches!(taken, Pulled::Done(Some(_))));
    // The subfolder's item let go of what is in it in turn, and the note
    // the other device never saw went along at once. No item comes for the
    // note it deleted. That one follows its folder once it has waited.
    db.with_conn_mut(|c| {
        for _ in 0..2 {
            carry_waited_out_rows(c)?;
        }
        assert_eq!(rows(c)?[1], ("gone".into(), a(), None, WAITS + 2));
        carry_waited_out_rows(c)?;
        assert_eq!(
            rows(c)?,
            [
                ("beside".into(), a(), Some("uid_beside".into()), 0),
                ("gone".into(), b(), None, 0),
                ("inner".into(), b(), Some("uid_ib".into()), 0),
                ("kid".into(), b(), Some("uid_kid_b".into()), 0),
                ("late".into(), b(), None, 0),
                ("moved".into(), b(), Some("uid_fb".into()), 0),
                ("moved_on".into(), a(), Some("uid_on".into()), 0),
            ]
        );
        let kid_parent: Option<String> = c.query_row(
            "SELECT parent_collection_id FROM notes WHERE id = 'kid'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(
            kid_parent.as_deref(),
            Some("moved"),
            "placed where its item has it"
        );
        let queued: Vec<String> = c
            .prepare(
                "SELECT etebase_uid FROM tombstones WHERE share_scope_id = 'share_a' ORDER BY 1",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(
            queued,
            ["uid_f", "uid_gone", "uid_i", "uid_kid", "uid_late"]
        );
        Ok(())
    })
    .unwrap();
}

/// A note made in the folder on the device whose move lost, right in the
/// folder that follows. The other device never saw it, so this one takes
/// it along at once.
#[test]
fn note_only_this_device_has_goes_with_the_followed_folder_at_once() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        shared_folder(c, "share_a", true);
        shared_folder(c, "share_b", true);
        c.execute(
            "INSERT INTO collections(id, parent_collection_id, name, position, created,
                                     modified, etebase_uid, share_scope_id, dirty)
             VALUES ('moved', 'share_a', 'moved', 0, 1, 1, 'uid_f', 'share_a', 0)",
            [],
        )?;
        note(c, "late", Some("share_a"), Some("uid_late"), 0);
        c.execute("UPDATE notes SET parent_collection_id = 'moved'", [])?;
        for id in ["moved", "late"] {
            record(c, id, Some("share_a"), 50);
        }
        record(c, "moved", Some("share_b"), 60);
        Ok(())
    })
    .unwrap();
    let item = remote_folder("moved", Some("share_b"), "moved");
    claim_folder(&db, item, "uid_fb", "etag", Some("share_b"), true).unwrap();
    db.with_conn(|c| {
        type Late = (
            Option<String>,
            Option<String>,
            i64,
            i64,
            Option<String>,
            i64,
        );
        let late: Late = c.query_row(
            "SELECT n.share_scope_id, n.etebase_uid, n.released, n.dirty, p.share_scope_id,
                    p.carried_at > 0
               FROM notes n JOIN placements p ON p.id = n.id WHERE n.id = 'late'",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )?;
        assert_eq!(
            late,
            (
                Some("share_b".into()),
                None,
                0,
                1,
                Some("share_b".into()),
                1
            )
        );
        Ok(())
    })
    .unwrap();
}

/// One device moved a folder to a shared folder, the other moved a note
/// out of that folder to the vault. Someone put that note there on purpose,
/// so that wins over the folder taking it along, even when the folder
/// moved later. A folder moved knowing of it takes the note along again.
#[test]
fn move_of_a_note_wins_over_a_folder_carrying_it_unless_the_folder_knew() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        shared_folder(c, "share_a", true);
        shared_folder(c, "share_b", true);
        c.execute(
            "INSERT INTO collections(id, parent_collection_id, name, position, created,
                                     modified, etebase_uid, share_scope_id, dirty)
             VALUES ('folder', 'share_b', 'folder', 0, 1, 1, 'uid_f', 'share_a', 0)",
            [],
        )?;
        note(c, "moved", Some("share_a"), Some("uid_moved"), 0);
        c.execute("UPDATE notes SET parent_collection_id = 'folder'", [])?;
        crate::sharing::rehome_folder_subtree(c, "folder", Some("share_b"))?;
        // Earlier than the folder's move, by any clock.
        record(c, "moved", None, 50);
        let held: (Option<String>, String) = c.query_row(
            "SELECT share_scope_id, taken_from FROM placements WHERE id = 'moved'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(held, (None, r#"["share_b"]"#.into()));
        Ok(())
    })
    .unwrap();

    // It was trashed where it was put, and arrives trashed.
    let item = remote_note("moved", None, Some("2026-05-03T12:00:00Z"));
    let pulled = claim_note(&db, &item, "uid_v", "etag", None, true).unwrap();
    assert!(matches!(pulled, Pulled::Done(Some(_))));
    let trashed: (Option<String>, Option<i64>) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT parent_collection_id, trashed_at FROM notes WHERE id = 'moved'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(trashed, (None, Some(at("2026-05-03T12:00:00Z"))));

    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET parent_collection_id = 'folder' WHERE id = 'moved'",
            [],
        )?;
        crate::sharing::rehome_folder_subtree(c, "folder", Some("share_a"))?;
        let carried: (Option<String>, i64, bool) = c.query_row(
            "SELECT share_scope_id, moved_at, carried_at > 0 FROM placements WHERE id = 'moved'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(carried, (Some("share_a".into()), 50, true));
        // The same move of the note, arriving again, no longer wins.
        record(c, "moved", None, 50);
        let scope: Option<String> = c.query_row(
            "SELECT share_scope_id FROM placements WHERE id = 'moved'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(scope.as_deref(), Some("share_a"));
        Ok(())
    })
    .unwrap();
}

/// A note filed in another folder of the vault on one device, while
/// another device moved the folder it used to be in into a shared folder
/// and carried the note off with it. The note stays where it was filed.
#[test]
fn note_filed_elsewhere_in_the_vault_does_not_leave_with_its_old_folder() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        shared_folder(c, "share_a", true);
        for id in ["old", "new"] {
            c.execute(
                "INSERT INTO collections(id, name, position, created, modified, etebase_uid, dirty)
                 VALUES (?1, ?1, 0, 1, 1, 'uid_' || ?1, 0)",
                params![id],
            )?;
        }
        note(c, "filed", None, Some("uid_filed"), 0);
        c.execute("UPDATE notes SET parent_collection_id = 'old'", [])?;
        Ok(())
    })
    .unwrap();
    let moved_to = |db: &Db, folder: &str| {
        db.with_conn(|c| {
            Ok(mindstream_storage_core::tree_batch::move_note(
                c,
                "filed",
                Some(folder),
                1,
            )?)
        })
        .unwrap();
    };
    let record_of = |db: &Db| -> Option<(Option<String>, i64)> {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT share_scope_id, carried_at FROM placements WHERE id = 'filed'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
        })
        .unwrap()
    };

    // Dropped where it already is: not a move.
    moved_to(&db, "old");
    assert_eq!(record_of(&db), None);
    moved_to(&db, "new");
    assert_eq!(record_of(&db), Some((None, 0)));

    db.with_conn(|c| {
        // The other device's carry into the shared folder loses to it, and
        // its delete of the vault item arrives with the row changed here.
        let carry = Placement {
            id: "filed".into(),
            scope: Some("share_a".into()),
            moved_at: 0,
            carried_at: i64::MAX / 2,
            depth: 1,
            gen: 1,
            nonce: "n".into(),
            deleted: false,
            taken_from: Vec::new(),
            lost: Vec::new(),
        };
        take_placement(c, &carry, "uid_carry", "etag")?;
        apply_remote_delete(c, "notes", "uid_filed", None)?;
        // The row was let go by the vault, and stays the vault's.
        assert!(!may_claim(c, "notes", "filed", Some("share_a"))?);
        assert!(may_claim(c, "notes", "filed", None)?);
        Ok(())
    })
    .unwrap();
    assert_eq!(record_of(&db), Some((None, 0)));
}

/// The same from the other device: it carried the note off, queued the
/// vault item for deletion, and then learns the note was filed elsewhere.
/// The vault item is kept and takes the note back.
#[test]
fn carry_that_lost_gives_the_note_back_to_the_item_it_was_about_to_delete() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        shared_folder(c, "share_a", true);
        c.execute(
            "INSERT INTO collections(id, name, position, created, modified, etebase_uid, dirty)
             VALUES ('old', 'old', 0, 1, 1, 'uid_old', 0)",
            [],
        )?;
        note(c, "filed", None, Some("uid_filed"), 0);
        c.execute("UPDATE notes SET parent_collection_id = 'old'", [])?;
        c.execute(
            "UPDATE collections SET parent_collection_id = 'share_a' WHERE id = 'old'",
            [],
        )?;
        crate::sharing::rehome_folder_subtree(c, "old", Some("share_a"))?;
        record(c, "filed", None, 50);
        Ok(())
    })
    .unwrap();

    let item = remote_note("filed", None, None);
    keep_item_and_claim(&db, &item);
    db.with_conn(|c| {
        let row: (Option<String>, Option<String>, i64) = c.query_row(
            "SELECT share_scope_id, etebase_uid,
                    (SELECT COUNT(*) FROM tombstones WHERE etebase_uid = 'uid_filed')
               FROM notes WHERE id = 'filed'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(row, (None, Some("uid_filed".into()), 0));
        Ok(())
    })
    .unwrap();
}

fn keep_item_and_claim(db: &Db, item: &NotePayload) {
    db.with_conn(|c| keep_item_the_record_names(c, "notes", &item.id, "uid_filed", None))
        .unwrap();
    assert!(!absorb_retired_note(db, item, "uid_filed", None).unwrap());
    let pulled = claim_note(db, item, "uid_filed", "etag", None, true).unwrap();
    assert!(matches!(pulled, Pulled::Done(Some(_))));
}

/// One device moved a folder, another the folder that one is in. What is
/// in the inner folder goes where the inner folder went: its move was made
/// on purpose and wins, and the rows in it must not be parted from it.
#[test]
fn carry_by_the_nearer_folder_wins_over_a_later_one_from_further_up() {
    let carry = |gen: i64, depth: i64, at: i64, moved_at: i64| Placement {
        id: "row".into(),
        scope: None,
        moved_at,
        carried_at: at,
        depth,
        gen,
        nonce: "n".into(),
        deleted: false,
        taken_from: Vec::new(),
        lost: Vec::new(),
    };
    let inner = carry(1, 1, 50, 0);
    let outer = carry(1, 2, 60, 0);
    assert!(inner.is_later_than(&outer));
    // Two moves of the same folder go by the later.
    assert!(carry(1, 1, 60, 0).is_later_than(&inner));
    // The outer folder moved by a device that had synced the inner one's
    // move takes the row along, further up as it is.
    assert!(carry(2, 2, 60, 0).is_later_than(&inner));
    // A move of the row itself wins over all of them, and loses to a carry
    // by a device that knew of it.
    let own = carry(0, 0, 0, 40);
    assert!(own.is_later_than(&inner) && own.is_later_than(&carry(2, 2, 60, 0)));
    assert!(carry(1, 2, 70, 40).is_later_than(&own));
}

/// A folder is moved into another and that is synced. Moving the outer
/// folder afterwards takes along what is in the inner one.
#[test]
fn folder_moved_after_one_inside_it_was_takes_that_ones_contents_along() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        shared_folder(c, "share_a", true);
        shared_folder(c, "share_b", true);
        for (id, parent) in [("outer", "share_a"), ("inner", "outer")] {
            c.execute(
                "INSERT INTO collections(id, parent_collection_id, name, position, created,
                                         modified, etebase_uid, share_scope_id, dirty)
                 VALUES (?1, ?2, ?1, 0, 1, 1, 'uid_' || ?1, 'share_a', 0)",
                params![id, parent],
            )?;
        }
        note(c, "kept", None, Some("uid_kept"), 0);
        c.execute("UPDATE notes SET parent_collection_id = 'inner'", [])?;
        // The inner folder's move carried the note, one folder up, and the
        // server has that.
        crate::sharing::rehome_note_subtree(c, "kept", Some("share_a"))?;
        c.execute("DELETE FROM placements", [])?;
        let synced = Placement {
            id: "kept".into(),
            scope: Some("share_a".into()),
            moved_at: 0,
            carried_at: 50,
            depth: 1,
            gen: 1,
            nonce: "n".into(),
            deleted: false,
            taken_from: Vec::new(),
            lost: Vec::new(),
        };
        take_placement(c, &synced, "uid_record", "etag")?;

        crate::sharing::rehome_folder_subtree(c, "outer", Some("share_b"))?;
        let after = mindstream_storage_core::placements::of(c, "kept")?.unwrap();
        assert_eq!((after.scope.as_deref(), after.depth), (Some("share_b"), 2));
        assert!(after.is_later_than(&synced));
        Ok(())
    })
    .unwrap();
}

/// A note filed into a folder on one device while another moved the folder
/// into a shared folder without knowing. Its record of being filed there
/// beat the folder's carry, so it is still in the vault, inside a folder
/// that is not. It goes where its folder is. One in the trash stays in its
/// space and goes to its top.
#[test]
fn note_in_a_folder_of_another_space_follows_the_folder() {
    let db = open_memory_for_tests();
    db.with_conn_mut(|c| {
        shared_folder(c, "share_a", true);
        c.execute(
            "INSERT INTO collections(id, parent_collection_id, name, position, created,
                                     modified, etebase_uid, share_scope_id, dirty)
             VALUES ('folder', 'share_a', 'folder', 0, 1, 1, 'uid_f', 'share_a', 0)",
            [],
        )?;
        note(c, "filed", None, Some("uid_filed"), 0);
        note(c, "beside", None, Some("uid_beside"), 0);
        note(c, "binned", None, Some("uid_binned"), 0);
        c.execute(
            "UPDATE notes SET parent_collection_id = 'folder' WHERE id IN ('filed', 'binned')",
            [],
        )?;
        c.execute("UPDATE notes SET trashed_at = 5 WHERE id = 'binned'", [])?;
        record(c, "filed", None, 50);
        record(c, "binned", None, 50);

        follow_parent_space(c)?;
        type Row = (Option<String>, Option<String>, i64, i64);
        let filed: Row = c.query_row(
            "SELECT share_scope_id, etebase_uid, dirty,
                    (SELECT COUNT(*) FROM tombstones WHERE etebase_uid = 'uid_filed')
               FROM notes WHERE id = 'filed'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        assert_eq!(filed, (Some("share_a".into()), None, 1, 1));
        // As a carry made knowing of the filing, which it comes after.
        let after = mindstream_storage_core::placements::of(c, "filed")?.unwrap();
        assert_eq!(
            (after.scope.as_deref(), after.moved_at, after.gen),
            (Some("share_a"), 50, 1)
        );
        let beside: Option<String> = c.query_row(
            "SELECT share_scope_id FROM notes WHERE id = 'beside'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(beside, None);
        let binned: (Option<String>, Option<String>, Option<String>, i64) = c.query_row(
            "SELECT share_scope_id, etebase_uid, parent_collection_id, dirty
               FROM notes WHERE id = 'binned'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        assert_eq!(binned, (None, Some("uid_binned".into()), None, 1));
        Ok(())
    })
    .unwrap();
}

/// A folder that follows its parent's space leaves what is in the trash
/// behind, at the top of its own space: the trash beats the carry.
#[test]
fn a_following_folder_leaves_its_trashed_notes_behind() {
    let db = open_memory_for_tests();
    db.with_conn_mut(|c| {
        shared_folder(c, "share_a", true);
        c.execute(
            "INSERT INTO collections(id, parent_collection_id, name, position, created,
                                     modified, etebase_uid, dirty)
             VALUES ('folder', 'share_a', 'folder', 0, 1, 1, 'uid_f', 0)",
            [],
        )?;
        note(c, "kept", None, Some("uid_kept"), 0);
        note(c, "binned", None, Some("uid_binned"), 0);
        c.execute(
            "UPDATE notes SET parent_collection_id = 'folder' WHERE id IN ('kept', 'binned')",
            [],
        )?;
        c.execute("UPDATE notes SET trashed_at = 5 WHERE id = 'binned'", [])?;

        follow_parent_space(c)?;
        let row = |id: &str| -> rusqlite::Result<(Option<String>, Option<String>)> {
            c.query_row(
                "SELECT share_scope_id, parent_collection_id FROM notes WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
        };
        assert_eq!(
            row("kept")?,
            (Some("share_a".into()), Some("folder".into()))
        );
        assert_eq!(row("binned")?, (None, None));
        Ok(())
    })
    .unwrap();
}

#[test]
fn later_of_two_records_for_a_row_stays() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        type Held = (Option<String>, i64, Option<String>, i64);
        let held = |c: &Connection, id: &str| -> rusqlite::Result<Held> {
            c.query_row(
                "SELECT share_scope_id, moved_at, etebase_uid, dirty FROM placements
                  WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
        };
        record(c, "row", Some("share_a"), 50);
        record(c, "row", Some("share_b"), 60);
        record(c, "row", None, 40);
        assert_eq!(
            held(c, "row")?,
            (Some("share_b".into()), 60, Some("uid_record_60".into()), 0)
        );
        let retired: Vec<String> = c
            .prepare("SELECT etebase_uid FROM tombstones WHERE kind = 'placement' ORDER BY 1")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(
            retired,
            ["uid_record_40", "uid_record_50"],
            "one row keeps one item"
        );

        // A device whose clock is far ahead moved it. A move made here
        // knowing of that one is still the later of the two, and goes up
        // over the item the record has.
        let ahead = i64::MAX / 2;
        record(c, "row", None, ahead);
        mindstream_storage_core::placements::moved(c, "row", Some("share_a"))?;
        assert_eq!(
            held(c, "row")?,
            (
                Some("share_a".into()),
                ahead + 1,
                Some(format!("uid_record_{ahead}")),
                1
            )
        );
        // Its own earlier revision, pulled before the push, changes nothing.
        record(c, "row", None, ahead);
        assert_eq!(held(c, "row")?.0, Some("share_a".into()));
        assert_eq!(held(c, "row")?.3, 1);
        Ok(())
    })
    .unwrap();
}

/// A folder's move is a move of everything in it.
#[test]
fn move_of_a_folder_is_written_down_for_every_row_it_takes_along() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections(id, name, position, created, modified, share_scope_id, dirty)
             VALUES ('folder', 'folder', 0, 1, 1, 'share_a', 0)",
            [],
        )?;
        note(c, "rider", Some("share_a"), Some("uid_r"), 0);
        note(c, "placed", Some("share_a"), Some("uid_p"), 0);
        c.execute("UPDATE notes SET parent_collection_id = 'folder'", [])?;
        record(c, "placed", Some("share_a"), 50);

        crate::sharing::rehome_folder_subtree(c, "folder", None)?;
        let records: Vec<(String, Option<String>, i64, i64)> = c
            .prepare("SELECT id, share_scope_id, moved_at + carried_at > 50, dirty FROM placements ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(
            records,
            [
                ("folder".into(), None, 1, 1),
                ("placed".into(), None, 1, 1),
                ("rider".into(), None, 1, 1)
            ]
        );
        Ok(())
    })
    .unwrap();
}

/// A member edited a note offline that its owner meanwhile took out of the
/// folder. The edit is kept, as a note of its own.
#[test]
fn note_deleted_from_a_shared_folder_under_unpushed_changes_comes_back_as_a_new_one() {
    let db = open_memory_for_tests();
    let ids = |c: &Connection| -> rusqlite::Result<Vec<(String, i64)>> {
        c.prepare("SELECT id, released FROM notes ORDER BY title")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    };
    db.with_conn_mut(|c| {
        shared_folder(c, "share_a", false);
        note(c, "edited", Some("share_a"), Some("uid_e"), 1);
        note(c, "moved_by_me", Some("share_a"), Some("uid_m"), 1);
        note(c, "mine", None, Some("uid_v"), 1);
        c.execute(
            "UPDATE notes SET body = '![](asset:mindstream/img)' WHERE id = 'edited'",
            [],
        )?;
        c.execute(
            "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created, modified,
                                etebase_uid, share_scope_id, dirty, content_hash)
             VALUES ('img', 'edited', 'image/png', x'00', 1, 1, 1, 'uid_img', 'share_a', 0, 'hash_' || 'img')",
            [],
        )?;
        c.execute(
            "INSERT INTO asset_refs(asset_id, note_id) VALUES ('img', 'edited')",
            [],
        )?;
        // This device moved it into the folder, and another moved it out
        // again later. The vault's item takes it from here.
        record(c, "moved_by_me", Some("share_a"), 40);
        record(c, "moved_by_me", None, 50);
        // An old record of a move to somewhere else says nothing about
        // where the note is going now.
        record(c, "edited", Some("share_b"), 50);
        for (uid, scope) in [
            ("uid_e", Some("share_a")),
            ("uid_m", Some("share_a")),
            ("uid_v", None),
        ] {
            apply_remote_delete(c, "notes", uid, scope)?;
        }

        // The first sync only waits: the delete may be half of a move whose
        // other half this device has not pulled yet.
        recover_unclaimed_notes(c)?;
        assert_eq!(
            ids(c)?,
            [
                ("edited".into(), 2),
                ("mine".into(), 1),
                ("moved_by_me".into(), 1)
            ]
        );
        Ok(())
    })
    .unwrap();
    let going_up: Vec<String> = load_dirty_notes(&db, Some("share_a"))
        .unwrap()
        .into_iter()
        .map(|row| row.id)
        .collect();
    assert_eq!(
        going_up,
        ["moved_by_me"],
        "a note that waits does not go up"
    );

    db.with_conn_mut(|c| {
        // A folder took a waiting note along into the vault meanwhile.
        note(c, "taken_along", None, None, 1);
        c.execute("UPDATE notes SET released = 2 WHERE id = 'taken_along'", [])?;
        recover_unclaimed_notes(c)?;
        let after: Vec<(String, i64)> = ids(c)?
            .into_iter()
            .filter(|(id, _)| id != "taken_along")
            .collect();
        let goes_up: i64 = c.query_row(
            "SELECT released FROM notes WHERE id = 'taken_along'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(goes_up, 1);
        assert_eq!(after[1..], [("mine".into(), 1), ("moved_by_me".into(), 1)]);
        let (new, released) = &after[0];
        assert!(new != "edited" && *released == 0, "{after:?}");
        let (body, image, old_image): (String, String, i64) = c.query_row(
            "SELECT n.body, a.id,
                    (SELECT COUNT(*) FROM assets WHERE id = 'img')
                      + (SELECT COUNT(*) FROM tombstones WHERE etebase_uid = 'uid_img') * 10
               FROM notes n JOIN assets a ON a.owning_note_id = n.id WHERE n.id = ?1",
            params![new],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(body, format!("![](asset:mindstream/{image})"));
        assert_eq!(old_image, 10, "the image under its old id goes");
        Ok(())
    })
    .unwrap();
}

/// A member of two folders has the note in the first when its owner
/// settles it into the second. The member cannot make way, gives up on the
/// second folder's item, and has to come back for it once the first lets
/// the note go.
#[test]
fn space_whose_item_was_given_up_on_is_pulled_again_once_the_note_is_free() {
    let db = open_memory_for_tests();
    let second = crate::sharing::scope_stoken_key("share_h");
    db.with_conn(|c| {
        note(c, "moved", Some("share_g"), Some("uid_g"), 0);
        note(c, "other", Some("share_g"), Some("uid_other"), 0);
        for (kind, cursor) in [(second.as_str(), "past the item"), (KIND_ACCOUNT, "now")] {
            c.execute(
                "INSERT INTO sync_state (kind, stoken) VALUES (?1, ?2)",
                params![kind, cursor],
            )?;
        }
        note_passed_over(c, &second, &["moved".to_string()])?;
        let state = |c: &Connection| -> rusqlite::Result<Vec<(String, Option<String>)>> {
            c.prepare("SELECT kind, stoken FROM sync_state ORDER BY kind")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        };
        let before = state(c)?;

        // Another note of the first folder going changes nothing.
        apply_remote_delete(c, "notes", "uid_other", Some("share_g"))?;
        assert_eq!(state(c)?, before);

        apply_remote_delete(c, "notes", "uid_g", Some("share_g"))?;
        // Not before the pulls are over: one of them may be this space's,
        // and it saves the cursor it reached when it ends.
        assert_eq!(state(c)?.len(), before.len());
        // A space this device no longer has is not waited for.
        replay_space(c, Some("gone"))?;
        replay_requested_spaces(c)?;
        assert_eq!(
            state(c)?,
            [
                // Held, so the account's cursor is not saved over the gap.
                (held_key(&second), Some("0".to_string())),
                // From the start, and no account cursor: the next sync
                // asks about every space and so visits this one.
                (second.clone(), None),
            ]
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_deleted_folder_does_not_take_notes_with_unpushed_changes_with_it() {
    let db = open_memory_for_tests();
    db.with_conn_mut(|c| {
        shared_folder(c, "Team", false);
        shared_folder(c, "share_b", false);
        for (id, parent, scope, uid) in [
            ("mine", None, None, "uid_f"),
            ("gone", Some("Team"), Some("Team"), "uid_g"),
            ("moved", Some("Team"), Some("Team"), "uid_m"),
        ] {
            c.execute(
                "INSERT INTO collections(id, parent_collection_id, name, position, created,
                                         modified, etebase_uid, share_scope_id, dirty)
                 VALUES (?1, ?2, ?1, 0, 1, 1, ?4, ?3, 0)",
                params![id, parent, scope, uid],
            )?;
        }
        for (id, folder, scope, uid) in [
            ("edited", "mine", None, "uid_1"),
            ("shared_edit", "gone", Some("Team"), "uid_2"),
            ("moved_edit", "moved", Some("Team"), "uid_3"),
        ] {
            note(c, id, scope, Some(uid), 1);
            c.execute(
                "UPDATE notes SET parent_collection_id = ?2 WHERE id = ?1",
                params![id, folder],
            )?;
        }

        apply_remote_delete(c, "collections", "uid_f", None)?;
        for uid in ["uid_g", "uid_m"] {
            apply_remote_delete(c, "collections", uid, Some("Team"))?;
        }
        apply_remote_delete(c, "notes", "uid_3", Some("Team"))?;

        // Each stays with the note in it, ready to be claimed by the space
        // it moved to.
        let kept = |c: &Connection, id: &str| -> rusqlite::Result<(Option<String>, i64, i64)> {
            c.query_row(
                "SELECT etebase_uid, released, dirty FROM collections WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
        };
        for id in ["mine", "gone", "moved"] {
            assert_eq!(kept(c, id)?, (None, 1, 0), "{id}: a claim renames it");
        }
        Ok(())
    })
    .unwrap();

    // The owner moved one folder to another one this account can write.
    let item = remote_folder("moved", Some("share_b"), "moved");
    let taken = claim_folder(&db, item, "uid_mb", "etag", Some("share_b"), true).unwrap();
    assert!(matches!(taken, Pulled::Done(Some(_))));
    let item = remote_note("moved_edit", Some("moved"), None);
    let taken = claim_note(&db, &item, "uid_3b", "etag", Some("share_b"), true).unwrap();
    assert!(matches!(taken, Pulled::Done(Some(_))));

    db.with_conn_mut(|c| {
        // No space claimed the others by the end of the pull, so they were
        // deleted. The user's own goes up again with the note in it. The
        // one shared with this account waits a sync, in case its item in
        // another space is still on its way.
        keep_notes_of_unclaimed_folders(c)?;
        reupload_unclaimed_folders(c)?;
        let state = |c: &Connection, id: &str| -> rusqlite::Result<(i64, i64)> {
            c.query_row(
                "SELECT released, dirty FROM collections WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
        };
        assert_eq!(state(c, "mine")?, (1, 1));
        assert_eq!(state(c, "gone")?, (2, 0));
        assert_eq!(state(c, "moved")?, (0, 0));
        // What is made or renamed in it meanwhile waits with it.
        c.execute(
            "INSERT INTO collections(id, parent_collection_id, name, position, created,
                                     modified, share_scope_id, dirty)
             VALUES ('sub', 'gone', 'sub', 0, 1, 1, 'Team', 1)",
            [],
        )?;
        note(c, "deep", Some("Team"), None, 1);
        c.execute(
            "UPDATE notes SET parent_collection_id = 'sub' WHERE id = 'deep'",
            [],
        )?;
        c.execute("UPDATE collections SET dirty = 1 WHERE id = 'gone'", [])?;
        Ok(())
    })
    .unwrap();
    assert!(load_dirty_folders(&db, Some("Team")).unwrap().is_empty());
    assert!(load_dirty_notes(&db, Some("Team")).unwrap().is_empty());
    db.with_conn_mut(|c| {
        keep_notes_of_unclaimed_folders(c)?;

        let mut stmt = c.prepare(
            "SELECT id = title, title, parent_collection_id, share_scope_id, dirty
               FROM notes ORDER BY title",
        )?;
        type Left = (bool, String, Option<String>, Option<String>, i64);
        let left: Vec<Left> = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(
            left,
            [
                (false, "deep (unsynced, from Team)".into(), None, None, 1),
                (true, "edited".into(), Some("mine".into()), None, 1),
                // With its folder, and what was changed here goes up there.
                (
                    true,
                    "moved_edit".into(),
                    Some("moved".into()),
                    Some("share_b".into()),
                    1
                ),
                // Out of the folder shared with this account, which is
                // gone, as a note of the member's own.
                (
                    false,
                    "shared_edit (unsynced, from Team)".into(),
                    None,
                    None,
                    1
                ),
            ]
        );
        let gone: i64 = c.query_row(
            "SELECT COUNT(*) FROM collections WHERE id = 'gone'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(gone, 0);
        Ok(())
    })
    .unwrap();
}

/// One device deleted notes and a folder for good. Another, not knowing,
/// moved the folder they were in to a shared folder and carried them off.
#[test]
fn row_deleted_for_good_stays_deleted_when_a_folder_carried_it_off() {
    const DELETED_AT: i64 = 1_780_000_000_000;
    let db = open_memory_for_tests();
    db.with_conn_mut(|c| {
        shared_folder(c, "share_a", true);
        for (id, parent) in [("folder", None), ("empty", Some("folder"))] {
            c.execute(
                "INSERT INTO collections(id, parent_collection_id, name, position, created,
                                         modified, etebase_uid, dirty)
                 VALUES (?1, ?2, ?1, 0, 1, 1, 'uid_' || ?1, 0)",
                params![id, parent],
            )?;
        }
        for (id, modified) in [
            ("gone", 1_577_836_800_000_i64),
            ("edited", 32_472_144_000_000),
        ] {
            note(c, id, None, Some(&format!("uid_{id}")), 0);
            c.execute(
                "UPDATE notes SET parent_collection_id = 'folder', modified = ?2 WHERE id = ?1",
                params![id, modified],
            )?;
        }
        crate::sharing::rehome_folder_subtree(c, "folder", Some("share_a"))?;
        // Filed in the shared folder long ago, as every device knows, and
        // changed here since. The delete wins nothing over that.
        note(c, "known", Some("share_a"), Some("uid_known"), 1);
        record(c, "known", Some("share_a"), 50);

        // Carried there and sent, with a record item of its own: the
        // device that deleted it made a second item, so it had seen neither.
        note(c, "twice", Some("share_a"), Some("uid_twice"), 0);
        c.execute(
            "UPDATE notes SET modified = 1577836800000 WHERE id = 'twice'",
            [],
        )?;
        let carry = Placement {
            id: "twice".into(),
            scope: Some("share_a".into()),
            moved_at: 0,
            carried_at: 1,
            depth: 1,
            gen: 1,
            nonce: "n".into(),
            deleted: false,
            taken_from: Vec::new(),
            lost: Vec::new(),
        };
        take_placement(c, &carry, "uid_carry_twice", "etag")?;

        // Deleted in the shared folder before, and kept by a change here:
        // its space let it go, which is not a move this device made.
        note(c, "let_go", Some("share_a"), None, 1);
        c.execute("UPDATE notes SET released = 1 WHERE id = 'let_go'", [])?;
        let before = Placement {
            id: "let_go".into(),
            scope: Some("share_a".into()),
            moved_at: 60,
            carried_at: 0,
            depth: 0,
            gen: 0,
            nonce: "n".into(),
            deleted: true,
            taken_from: Vec::new(),
            lost: Vec::new(),
        };
        take_placement(c, &before, "uid_record_let_go", "etag")?;

        for id in ["gone", "edited", "empty", "known", "twice", "let_go"] {
            let deleted = Placement {
                id: id.into(),
                scope: None,
                moved_at: DELETED_AT,
                carried_at: 0,
                depth: 0,
                gen: 0,
                nonce: "n".into(),
                deleted: true,
                taken_from: Vec::new(),
                lost: Vec::new(),
            };
            take_placement(c, &deleted, &format!("uid_record_{id}"), "etag")?;
        }
        // One of the copies went up before the delete was heard of.
        c.execute(
            "UPDATE notes SET etebase_uid = 'uid_gone_a', dirty = 0 WHERE id = 'gone'",
            [],
        )?;
        drop_rows_deleted_elsewhere(c)?;

        let left: Vec<String> = c
            .prepare(
                "SELECT id FROM notes
                 UNION ALL SELECT id FROM collections WHERE id IN ('folder', 'empty')
                 ORDER BY 1",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        // Changed after the delete, by its date: the edit wins.
        assert_eq!(left, ["edited", "folder", "known", "let_go"]);
        let retired: i64 = c.query_row(
            "SELECT COUNT(*) FROM tombstones
              WHERE etebase_uid = 'uid_gone_a' AND share_scope_id = 'share_a'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(retired, 1, "the copy in the shared folder is deleted too");
        let taking: i64 = c.query_row(
            "SELECT COUNT(*) FROM placements WHERE taken_from != '[]'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(taking, 0);
        // It stays as a carry made knowing of the delete, which that wins.
        let stays = mindstream_storage_core::placements::of(c, "edited")?.unwrap();
        assert_eq!(
            (
                stays.scope.as_deref(),
                stays.deleted,
                stays.moved_at,
                stays.gen
            ),
            (Some("share_a"), false, DELETED_AT, 1)
        );
        drop_rows_deleted_elsewhere(c)?;
        let still: i64 = c.query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))?;
        assert_eq!(still, 3);
        Ok(())
    })
    .unwrap();
}

#[test]
fn trash_and_delete_for_good_are_written_down() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        note(c, "synced", None, Some("uid_s"), 0);
        note(c, "local", None, None, 1);
        let record = |c: &Connection, id: &str| -> AppResult<Option<(Option<String>, bool)>> {
            Ok(mindstream_storage_core::placements::of(c, id)?.map(|r| (r.scope, r.deleted)))
        };
        mindstream_storage_core::notes::trash(c, "synced")?;
        assert_eq!(record(c, "synced")?, Some((None, false)));
        // A folder move that lost to the trash left a copy in a shared
        // folder, and this device gave up on its item. The delete is to
        // drop it, so that folder is pulled again.
        c.execute(
            "UPDATE placements SET lost = '[\"share_b\"]' WHERE id = 'synced'",
            [],
        )?;
        note_passed_over(c, "scope:share_b", &["synced".into()])?;
        mindstream_storage_core::notes::purge(c, "synced")?;
        assert_eq!(record(c, "synced")?, Some((None, true)));
        let strays: String = c.query_row(
            "SELECT strays FROM placements WHERE id = 'synced'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(strays, "[\"share_b\"]");
        // No other device has this one, so there is nothing to tell them.
        mindstream_storage_core::notes::purge(c, "local")?;
        assert_eq!(record(c, "local")?, None);
        // A note trashed in a shared folder stays in it, and its record
        // names that folder.
        shared_folder(c, "share_a", true);
        note(c, "shared", Some("share_a"), Some("uid_sh"), 0);
        c.execute(
            "UPDATE notes SET parent_collection_id = 'share_a' WHERE id = 'shared'",
            [],
        )?;
        mindstream_storage_core::notes::trash(c, "shared")?;
        let scope: Option<String> = c.query_row(
            "SELECT share_scope_id FROM notes WHERE id = 'shared'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(scope.as_deref(), Some("share_a"));
        assert_eq!(record(c, "shared")?, Some((Some("share_a".into()), false)));
        Ok(())
    })
    .unwrap();
    db.with_conn_mut(|c| {
        drop_rows_deleted_elsewhere(c)?;
        let asked: Vec<String> = c
            .prepare("SELECT kind FROM sync_state WHERE kind LIKE '%share_b' ORDER BY kind")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(asked, ["replay:scope:share_b"]);
        Ok(())
    })
    .unwrap();
}
