//! Folder placement merges and remote deletes.

use super::fixtures::*;
use super::*;

#[test]
fn stale_vault_pull_does_not_undo_a_local_folder_rehome() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "new-scope")?;
        Ok(())
    })
    .unwrap();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, name, position, created, modified, pushed_rev)
             VALUES ('rehome', 'Renamed Offline', 0, 1, 1, 0)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "collections",
            "rehome",
            "old-vault-uid",
            "etag",
        );
        crate::sharing::rehome_folder_subtree(c, "rehome", Some("new-scope"))
    })
    .unwrap();

    let repaired = claim_folder(
        &db,
        remote_folder("rehome", None, "Original Name"),
        "old-vault-uid",
        "old-etag",
        None,
        true,
    )
    .unwrap();
    assert!(matches!(repaired, Pulled::Done(None)));
    db.with_conn(|c| {
        let state: (String, Option<String>, Option<String>, i64) = c.query_row(
            "SELECT name, NULLIF(space_id, 'vault'), (SELECT uid FROM sync_items WHERE kind = 'folder' AND row_id = collections.id AND state = 'live'), (rev > pushed_rev) FROM collections WHERE id = 'rehome'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        assert_eq!(
            state,
            ("Renamed Offline".into(), Some("new-scope".into()), None, 1)
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn apply_folder_keeps_local_metadata_when_dirty() {
    // An offline folder rename (dirty=1) must not revert to the remote's
    // older name on pull — mirrors the note metadata-preservation path.
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        Ok(())
    })
    .unwrap();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev)
             VALUES ('folder_r', NULL, 'Local Name', 0, 1, 1, 0)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "collections",
            "folder_r",
            "uid_r",
            "etag_old",
        );
        Ok(())
    })
    .unwrap();

    let remote = remote_folder("folder_r", None, "Remote Name");
    let repaired =
        apply_folder_payload(&db, remote, "uid_r", "etag_new", Some("scope_1"), true).unwrap();
    assert!(
        repaired.is_some(),
        "taken over by another space, it gets its parent from there"
    );

    let (name, dirty, scope): (String, i64, Option<String>) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT name, (rev > pushed_rev), NULLIF(space_id, 'vault') FROM collections WHERE id = 'folder_r'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap();
    assert_eq!(name, "Local Name", "offline rename is preserved");
    assert_eq!(dirty, 1, "row stays dirty so the rename pushes next sync");
    assert_eq!(
        scope.as_deref(),
        Some("scope_1"),
        "the folder is still re-homed into the scope"
    );
    let (created, modified): (i64, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT created, modified FROM collections WHERE id = 'folder_r'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(created, 1, "dirty folder keeps local created date");
    assert_eq!(modified, 1, "dirty folder keeps local modified date");
}

#[test]
fn apply_folder_takes_remote_metadata_when_clean() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev)
             VALUES ('folder_c', NULL, 'Old', 0, 1, 1, 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "collections",
            "folder_c",
            "uid_c",
            "etag_old",
        );
        Ok(())
    })
    .unwrap();

    let remote = remote_folder("folder_c", None, "Renamed Remotely");
    apply_folder_payload(&db, remote, "uid_c", "etag_new", None, true).unwrap();

    let (name, created, modified): (String, i64, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT name, created, modified FROM collections WHERE id = 'folder_c'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap();
    assert_eq!(
        name, "Renamed Remotely",
        "a clean folder takes remote metadata"
    );
    assert_eq!(created, at("2026-04-01T12:00:00Z"));
    assert_eq!(modified, at("2026-04-02T12:00:00Z"));
}

fn folder_trashed_at(db: &Db, id: &str) -> Option<i64> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT trashed_at FROM collections WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

#[test]
fn a_pulled_folder_brings_its_trash_and_its_restore() {
    let db = open_memory_for_tests();
    let mut remote = remote_folder("folder_t", None, "Binned");
    remote.trashed_at = Some(5_000);
    apply_folder_payload(&db, remote, "uid_t", "etag_1", None, true).unwrap();
    assert_eq!(folder_trashed_at(&db, "folder_t"), Some(5_000));

    let restored = remote_folder("folder_t", None, "Binned");
    apply_folder_payload(&db, restored, "uid_t", "etag_2", None, true).unwrap();
    assert_eq!(folder_trashed_at(&db, "folder_t"), None);
}

#[test]
fn a_folder_trashed_here_goes_up_and_survives_a_stale_pull() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev)
             VALUES ('folder_l', NULL, 'Binned', 0, 1, 1, 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "collections",
            "folder_l",
            "uid_l",
            "etag_old",
        );
        Ok(())
    })
    .unwrap();
    db.with_conn_mut(|c| {
        crate::tree_batch::trash_many_items(
            c,
            vec![crate::tree_batch::TreeItemRef::Folder {
                id: "folder_l".into(),
            }],
        )
    })
    .unwrap();
    let trashed = folder_trashed_at(&db, "folder_l");
    assert!(trashed.is_some());
    let dirty = load_unpushed_folders(&db, None).unwrap();
    assert_eq!(dirty.len(), 1);
    assert_eq!(dirty[0].trashed_at, trashed);

    let stale = remote_folder("folder_l", None, "Binned");
    apply_folder_payload(&db, stale, "uid_l", "etag_old", None, true).unwrap();
    assert_eq!(folder_trashed_at(&db, "folder_l"), trashed);
}

/// Trashing is a move, and the later move stands over a rename here that
/// has not gone up yet: the folder goes to the trash and keeps the name.
#[test]
fn a_later_trash_elsewhere_stands_over_an_unsent_rename() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 rev, pushed_rev, moved_at)
             VALUES ('folder_r', NULL, 'Renamed here', 0, 1, 9000, 2, 1, 10)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "collections",
            "folder_r",
            "uid_r",
            "etag_old",
        );
        Ok(())
    })
    .unwrap();
    let mut trashed = remote_folder("folder_r", None, "Old name");
    trashed.trashed_at = Some(5_000);
    trashed.order.moved_at = 30;
    apply_folder_payload(&db, trashed, "uid_r", "etag_new", None, true).unwrap();
    assert_eq!(folder_trashed_at(&db, "folder_r"), Some(5_000));
    let name: String = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT name FROM collections WHERE id = 'folder_r'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(name, "Renamed here");
}

#[test]
fn apply_remote_delete_removes_a_clean_row() {
    // No unpushed edits: a remote tombstone is a genuine delete.
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, pushed_rev, note_kind)
             VALUES ('n_clean', NULL, 'T', '', 0, 1, 1, NULL, NULL, 1, 'markdown')",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "notes",
            "n_clean",
            "uid_clean",
            "etag",
        );
        Ok(())
    })
    .unwrap();

    db.with_conn(|c| apply_remote_delete(c, "notes", "uid_clean", None, &Fate::for_good()))
        .unwrap();

    let count: i64 = db
        .with_conn(|c| {
            Ok(
                c.query_row("SELECT COUNT(*) FROM notes WHERE id = 'n_clean'", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(count, 0, "a clean row is a real delete and is removed");
}

#[test]
fn apply_remote_delete_detaches_a_dirty_row() {
    // Edit-wins-over-delete: an unpushed edit must survive a remote
    // tombstone, detached from the server identity but kept dirty.
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, pushed_rev, note_kind)
             VALUES ('n_dirty', NULL, 'Local edit', '', 0, 1, 1, NULL, NULL, 0, 'markdown')",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "notes",
            "n_dirty",
            "uid_dirty",
            "etag",
        );
        Ok(())
    })
    .unwrap();

    db.with_conn(|c| apply_remote_delete(c, "notes", "uid_dirty", None, &Fate::for_good()))
        .unwrap();

    let (uid, etag, dirty, title): (Option<String>, Option<String>, i64, String) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT uid FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), (SELECT etag FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), (rev > pushed_rev), title
                 FROM notes WHERE id = 'n_dirty'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        })
        .unwrap();
    assert!(uid.is_none(), "detached row drops its server uid");
    assert!(etag.is_none(), "detached row drops its etag");
    assert_eq!(dirty, 1, "row stays dirty so it re-homes on the next push");
    assert_eq!(
        title, "Local edit",
        "the unpushed edit is preserved, not destroyed"
    );
}

#[test]
fn a_folder_another_space_takes_over_brings_its_unpushed_notes_along() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        Ok(())
    })
    .unwrap();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, name, position, created, modified, space_id, pushed_rev)
             VALUES ('shared', 'Shared', 0, 1, 1, 'scope_1', 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "collections",
            "shared",
            "uid_root",
            "etag",
        );
        // A subfolder another device moved out of the shared folder, waiting
        // for its item there because of the new note in it.
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 space_id, claim, pushed_rev)
             VALUES ('sub', 'shared', 'Sub', 0, 1, 1, 'scope_1', 'awaiting', 1)",
            [],
        )?;
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 space_id, pushed_rev)
             VALUES ('new', 'sub', 'New', 'made offline', 0, 1, 1, 'scope_1', 0)",
            [],
        )?;
        // And a folder made inside it offline, with a note of its own.
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 space_id, pushed_rev)
             VALUES ('inner', 'sub', 'Inner', 0, 1, 1, 'scope_1', 0)",
            [],
        )?;
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 space_id, pushed_rev)
             VALUES ('deep', 'inner', 'Deep', 'made offline', 0, 1, 1, 'scope_1', 0)",
            [],
        )?;
        // One trashed here stays where it was trashed.
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 space_id, pushed_rev, trashed_at)
             VALUES ('binned', 'sub', 'Binned', '', 0, 1, 1, 'scope_1', 0, 5)",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    apply_folder_payload(
        &db,
        remote_folder("sub", None, "Renamed by the mover"),
        "uid_vault",
        "etag",
        None,
        true,
    )
    .unwrap();

    db.with_conn(|c| {
        let folder: (Option<String>, Option<String>, String) = c.query_row(
            "SELECT parent_collection_id, NULLIF(space_id, 'vault'), name FROM collections
              WHERE id = 'sub'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(
            folder,
            (None, None, "Renamed by the mover".into()),
            "at the vault's top, where it was moved, under its new name"
        );
        let note: (Option<String>, Option<String>, i64) = c.query_row(
            "SELECT parent_collection_id, NULLIF(space_id, 'vault'), (rev > pushed_rev) FROM notes WHERE id = 'new'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(
            note,
            (Some("sub".into()), None, 1),
            "still in its folder, and no longer shared"
        );
        let shared: i64 = c.query_row(
            "SELECT (SELECT COUNT(*) FROM notes WHERE space_id != 'vault' AND id != 'binned')
                  + (SELECT COUNT(*) FROM collections
                      WHERE space_id != 'vault' AND id != 'shared')",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(shared, 0, "the folder made inside it and its note follow");
        let binned: Option<String> = c.query_row(
            "SELECT NULLIF(space_id, 'vault') FROM notes WHERE id = 'binned'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(
            binned.as_deref(),
            Some("scope_1"),
            "a trashed note is not carried"
        );
        Ok(())
    })
    .unwrap();
}

/// The top of a shared folder that the vault's item takes back, after a move
/// of it there won over the share, is a vault folder again.
#[test]
fn a_shared_folder_the_vault_takes_back_is_no_longer_its_top() {
    let db = open_memory_for_tests();
    for dirty in [0, 1] {
        db.with_conn(|c| {
            spaces::share_for_tests(c, "shared", Some("admin"), Some("ada"), true)?;
            c.execute(
                "INSERT INTO collections (id, name, position, created, modified, space_id, anchor, pushed_rev)
             VALUES ('top', 'Top', 0, 1, 1, 'shared', 1, 1 - ?1)",
                params![dirty],
            )?;
            Ok(())
        })
        .unwrap();

        apply_folder_payload(
            &db,
            remote_folder("top", None, "Top"),
            "vault_uid",
            "etag",
            None,
            true,
        )
        .unwrap();

        db.with_conn(|c| {
            let state: (String, i64) = c.query_row(
                "SELECT space_id, anchor FROM collections WHERE id = 'top'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(state, ("vault".into(), 0), "dirty {dirty}");
            c.execute("DELETE FROM collections", [])?;
            Ok(())
        })
        .unwrap();
    }
}

fn pulled_once(db: &Db, id: &str, uid: &str) {
    apply_folder_payload(
        db,
        remote_folder(id, None, "Pulled"),
        uid,
        "etag_1",
        None,
        true,
    )
    .unwrap();
}

#[test]
fn a_rename_while_a_pull_applies_the_folder_goes_up() {
    let db = open_memory_for_tests();
    pulled_once(&db, "folder_r", "uid_r");
    crate::db::cut_in::after(1, |c| {
        let rename = mindstream_storage_core::collections::UpdateCollection {
            id: "folder_r".into(),
            name: Some("Renamed Here".into()),
            parent_collection_id: None,
            position: None,
        };
        mindstream_storage_core::collections::update(c, rename).unwrap();
    });
    let mut remote = remote_folder("folder_r", None, "Renamed Remotely");
    remote.modified = at("2026-04-03T12:00:00Z");
    apply_folder_payload(&db, remote, "uid_r", "etag_2", None, true).unwrap();

    let (name, unsent): (String, bool) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT name, rev > pushed_rev FROM collections WHERE id = 'folder_r'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!((name.as_str(), unsent), ("Renamed Here", true));
}

/// A pull lets others in between two commits, and ends with the folders whose
/// parent came after them.
#[test]
fn a_folder_changed_before_its_pull_ends_keeps_what_was_done_to_it() {
    let db = open_memory_for_tests();
    let pull = |payload: FolderPayload| {
        let uid = format!("uid_{}", payload.id);
        apply_folder_payload(&db, payload, &uid, "etag_1", None, true)
            .unwrap()
            .unwrap()
    };
    let change = |id: &str, name: Option<&str>, parent: Option<Option<String>>| {
        let change = mindstream_storage_core::collections::UpdateCollection {
            id: id.into(),
            name: name.map(str::to_string),
            parent_collection_id: parent,
            position: None,
        };
        db.with_conn(|c| mindstream_storage_core::collections::update(c, change))
            .unwrap();
    };
    let early = pull(remote_folder("early", Some("parent"), "Early"));
    let parent = pull(remote_folder("parent", None, "Parent"));
    let placed = pull(remote_folder("placed", Some("parent"), "Placed"));
    change("early", Some("Renamed"), None);
    change("placed", None, Some(None));

    repair_folder_parents(&db, &[early, parent, placed]).unwrap();

    let folder = |id: &str| {
        db.with_conn(|c| mindstream_storage_core::collections::get(c, id))
            .unwrap()
    };
    assert_eq!(
        folder("early").parent_collection_id.as_deref(),
        Some("parent")
    );
    assert_eq!(folder("early").name, "Renamed");
    assert_eq!(folder("placed").parent_collection_id, None);
}

#[test]
fn a_delete_while_a_pull_applies_the_folder_stays_queued() {
    let db = open_memory_for_tests();
    pulled_once(&db, "folder_d", "uid_d");
    crate::db::cut_in::after(1, |c| {
        mindstream_storage_core::collections::delete(c, "folder_d").unwrap();
    });
    let mut remote = remote_folder("folder_d", None, "Renamed Remotely");
    remote.modified = at("2026-04-03T12:00:00Z");
    apply_folder_payload(&db, remote, "uid_d", "etag_2", None, true).unwrap();

    let (rows, state): (i64, String) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT COUNT(*) FROM collections WHERE id = 'folder_d'), state
                   FROM sync_items WHERE uid = 'uid_d'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!((rows, state.as_str()), (0, "retiring"));
}

/// The top folder of a share names a folder of the recipient's vault. It is
/// marked as the top when it is applied, so nothing carries it into the
/// vault before the share's pull is over, and only the owner's devices keep
/// it in a folder outside the share.
#[test]
fn a_shared_top_folder_is_marked_as_it_lands() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope")?;
        c.execute(
            "INSERT INTO collections (id, name, position, created, modified, pushed_rev)
             VALUES ('mine', 'Mine', 0, 1, 1, 1)",
            [],
        )?;
        // Moved out of the share here, and not sent yet.
        c.execute(
            "INSERT INTO sync_items (space_id, uid, kind, state, row_id, etag)
             VALUES ('scope', 'u-mine', 'folder', 'retiring', 'mine', 'e')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let place = || -> (String, bool, Option<String>) {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT space_id, anchor, parent_collection_id FROM collections WHERE id = 'top'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap()
    };
    for owned in [false, true] {
        db.with_conn(|c| {
            let top = remote_folder("top", Some("mine"), "Top");
            let root = Some(ShareTop { id: "top", owned });
            claim_folder_in(c, top, "u-top", "e", Some("scope"), root, true)
        })
        .unwrap();
        db.with_conn_mut(follow_parent_space).unwrap();
        let parent = owned.then(|| "mine".to_string());
        assert_eq!(place(), ("scope".into(), true, parent), "owned: {owned}");
    }
}
