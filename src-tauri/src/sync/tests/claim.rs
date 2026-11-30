//! Which space may write a row, and how a row is let go.

use super::*;

/// A note row with the given home. `uid` is its item in that home, if it
/// has one.
fn note(conn: &Connection, id: &str, scope: Option<&str>, uid: Option<&str>, dirty: i64) {
    conn.execute(
        "INSERT INTO notes(id, title, body, position, created, modified,
                           share_scope_id, etebase_uid, etebase_etag, dirty)
         VALUES (?1, ?1, '', 0, 't', 't', ?2, ?3, 'etag', ?4)",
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
                                    etebase_uid, dirty)
                 VALUES (?1, ?2, 'image/png', x'00', 1, 't', 't', 'uid_' || ?1, 0)",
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
             VALUES ('folder', 'F', 0, 't', 't', 0)",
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
        schema: 1,
        id: id.into(),
        owning_note_id: note_id.into(),
        mime_type: "image/png".into(),
        bytes: vec![1, 2, 3],
        size: 3,
        created: "t".into(),
        modified: "t".into(),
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
         VALUES (?1, ?1, 0, 't', 't', ?1, ?1, ?2, 0)",
        params![scope, mine],
    )
    .unwrap();
}

#[test]
fn note_moved_to_two_spaces_makes_way_for_the_one_that_stands_first() {
    let db = open_memory_for_tests();
    db.with_conn_mut(|c| {
        shared_folder(c, "share_a", true);
        shared_folder(c, "share_b", true);
        shared_folder(c, "share_z", false);
        note(c, "in_vault", None, Some("uid_v"), 0);
        note(c, "in_a", Some("share_a"), Some("uid_a"), 0);
        note(c, "in_b", Some("share_b"), Some("uid_b"), 1);
        note(c, "in_theirs", Some("share_z"), Some("uid_z"), 0);
        c.execute(
            "UPDATE notes SET parent_collection_id = share_scope_id, body = 'mine'",
            [],
        )?;
        c.execute(
            "INSERT INTO note_tags(note_id, tag) VALUES ('in_b', 'kept')",
            [],
        )?;
        c.execute(
            "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created, modified,
                                etebase_uid, share_scope_id, dirty)
             VALUES ('img', 'in_b', 'image/png', x'00', 1, 't', 't', 'uid_img', 'share_b', 0)",
            [],
        )?;
        // Shown by the note, and by another note of that folder.
        note(c, "beside_b", Some("share_b"), Some("uid_beside"), 0);
        c.execute(
            "UPDATE notes SET body = '![](asset:mindstream/img)' WHERE id IN ('in_b', 'beside_b')",
            [],
        )?;
        c.execute(
            "INSERT INTO asset_refs(asset_id, note_id) VALUES ('img', 'in_b'), ('img', 'beside_b')",
            [],
        )?;

        // Nothing takes a note out of the vault, and a folder shared with
        // this account takes nothing out of one of its own.
        assert!(!make_way_for(c, "in_vault", Some("share_a"))?);
        assert!(!make_way_for(c, "in_a", Some("share_z"))?);
        // Of two folders of its own, the first by uid keeps the note.
        assert!(!make_way_for(c, "in_a", Some("share_b"))?);
        // A folder shared with this account is not its to tidy.
        assert!(!make_way_for(c, "in_theirs", None)?);

        assert!(make_way_for(c, "in_b", Some("share_a"))?);
        let gone: bool = c.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM notes WHERE id = 'in_b')",
            [],
            |r| r.get(0),
        )?;
        assert!(
            gone,
            "the item of the other folder finds no row and makes the note"
        );
        type Copy = (
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            i64,
        );
        let (copy, body, parent, scope, uid, dirty): Copy = c.query_row(
            "SELECT id, body, parent_collection_id, share_scope_id, etebase_uid, dirty
               FROM notes WHERE title LIKE 'in_b (conflict, %'",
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
            (
                body.starts_with("![](asset:mindstream/asset_"),
                parent.as_deref(),
                scope.as_deref(),
                uid,
                dirty
            ),
            (true, Some("share_b"), Some("share_b"), None, 1),
            "what it held stays where it was, as a note of its own"
        );
        // The image has the same id in the other folder, where the note
        // brings it. The copy shows one of its own.
        let (image, tag): (String, String) = c.query_row(
            "SELECT a.id, (SELECT tag FROM note_tags WHERE note_id = ?1)
               FROM assets a WHERE a.owning_note_id = ?1 AND a.dirty = 1",
            params![copy],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(tag, "kept");
        assert_eq!(body, format!("![](asset:mindstream/{image})"));
        let beside: (String, i64) = c.query_row(
            "SELECT body, dirty FROM notes WHERE id = 'beside_b'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(
            beside,
            (body.clone(), 1),
            "the other note shows the new one"
        );
        let left: i64 = c.query_row(
            "SELECT (SELECT COUNT(*) FROM assets WHERE id = 'img')
                  + (SELECT COUNT(*) FROM tombstones WHERE etebase_uid = 'uid_img') * 10",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(
            left, 10,
            "the old row is gone and its item is queued for deletion"
        );
        let queued: (Option<String>, Option<String>) = c.query_row(
            "SELECT share_scope_id, row_id FROM tombstones WHERE etebase_uid = 'uid_b'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(queued, (Some("share_b".into()), None));

        // The vault stands before any folder, and a note that is settled a
        // second time gets a second copy.
        note(c, "in_b", Some("share_b"), Some("uid_b2"), 0);
        assert!(make_way_for(c, "in_b", None)?);
        assert!(make_way_for(c, "in_a", None)?);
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
    db.with_conn(|c| {
        for (id, scope, uid) in [
            ("mine", None, "uid_f"),
            ("theirs", Some("share_a"), "uid_s"),
        ] {
            c.execute(
                "INSERT INTO collections(id, parent_collection_id, name, position, created,
                                         modified, etebase_uid, share_scope_id, share_id, dirty)
                 VALUES (?1, NULL, 'Team', 0, 't', 't', ?3, ?2, ?2, 0)",
                params![id, scope, uid],
            )?;
        }
        note(c, "edited", None, Some("uid_1"), 1);
        note(c, "shared_edit", Some("share_a"), Some("uid_3"), 1);
        c.execute(
            "UPDATE notes SET parent_collection_id = 'mine' WHERE id = 'edited'",
            [],
        )?;
        c.execute(
            "UPDATE notes SET parent_collection_id = 'theirs' WHERE id = 'shared_edit'",
            [],
        )?;

        apply_remote_delete(c, "collections", "uid_f", None)?;
        apply_remote_delete(c, "collections", "uid_s", Some("share_a"))?;

        // The user's own folder stays with the note in it, ready to go up
        // again or to be claimed by the space it moved to.
        let kept: (Option<String>, i64, i64) = c.query_row(
            "SELECT etebase_uid, released, dirty FROM collections WHERE id = 'mine'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(kept, (None, 1, 0), "not changed here: a claim renames it");
        // No space claimed it by the end of the pull, so it was a delete.
        reupload_unclaimed_folders(c)?;
        let dirty: i64 =
            c.query_row("SELECT dirty FROM collections WHERE id = 'mine'", [], |r| {
                r.get(0)
            })?;
        assert_eq!(dirty, 1, "it goes up again with the note in it");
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
                (true, "edited".into(), Some("mine".into()), None, 1),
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
        Ok(())
    })
    .unwrap();
}
