use super::super::load_cursor;
use super::*;
use crate::db::open_memory_for_tests;
use crate::sharing::ShareManifest;

/// What the folder `id` shows of its share: owner, role, share, by me.
fn shown(db: &Db, id: &str) -> (Option<String>, Option<String>, Option<String>, bool) {
    db.with_conn(|c| {
        let folder = mindstream_storage_core::collections::get(c, id)?;
        Ok((
            folder.shared_owner,
            folder.shared_role,
            folder.share_id,
            folder.shared_by_me,
        ))
    })
    .unwrap()
}

#[test]
fn discard_read_only_scope_edits_removes_local_rows_and_rewinds_stokens() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::share_for_tests(
            c,
            "scope_1",
            Some("read_only"),
            Some("alice"),
            false,
        )?;
        // As after a sign-out: no cursor, and what the device knew of the
        // server is still here.
        c.execute("UPDATE spaces SET stoken = NULL WHERE id = 'scope_1'", [])?;
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev, space_id)
             VALUES ('remote_folder', NULL, 'Local rename', 0, 1, 1, 0, 'scope_1')",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "collections",
            "remote_folder",
            "uid_folder",
            "etag",
        );
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev, space_id)
             VALUES ('local_folder', NULL, 'Bad local folder', 1, 1, 1, 0, 'scope_1')",
            [],
        )?;
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, pushed_rev, note_kind, tags_state,
                 space_id)
             VALUES ('remote_note', NULL, 'Local title', 'local body', 0, 1, 1, NULL, x'0102', 0,
                     'markdown', x'0304', 'scope_1')",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "notes",
            "remote_note",
            "uid_note",
            "etag_note",
        );
        c.execute(
            "INSERT INTO note_tags(note_id, tag) VALUES ('remote_note', 'local')",
            [],
        )?;
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 pushed_rev, note_kind, space_id)
             VALUES ('local_note', NULL, 'Bad local note', '', 1, 1, 1, 0, 'markdown', 'scope_1')",
            [],
        )?;
        c.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                 pushed_rev, space_id, content_hash)
             VALUES ('remote_asset', 'remote_note', 'text/plain', x'01', 1, 1, 1, 0, 'scope_1',
                     'hash_' || 'remote_asset')",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "assets",
            "remote_asset",
            "uid_asset",
            "etag",
        );
        c.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                 pushed_rev, space_id, content_hash)
             VALUES ('local_asset', 'local_note', 'text/plain', x'02', 1, 1, 1, 0, 'scope_1',
                     'hash_' || 'local_asset')",
            [],
        )?;
        for (kind, uid) in [
            ("folder", "uid_folder_delete"),
            ("note", "uid_note_delete"),
            ("asset", "uid_asset_delete"),
        ] {
            c.execute(
                "INSERT INTO sync_items (kind, uid, space_id, state)
             VALUES (?1, ?2, 'scope_1', 'retiring')",
                params![kind, uid],
            )?;
        }
        Ok(())
    })
    .unwrap();

    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET plugin_data_state = x'0506' WHERE id = 'remote_note'",
            [],
        )?;
        // Pulled from a newer app: the copy stays of its version.
        mindstream_storage_core::note_schema::write_pulled(c, ["remote_note"], || {
            Ok(c.execute(
                "UPDATE notes SET payload_schema = 3 WHERE id = 'remote_note'",
                [],
            )?)
        })?;
        // The pull has not listed what went up from here yet.
        c.execute("UPDATE sync_items SET pushed_etag = etag", [])?;
        Ok(())
    })
    .unwrap();
    let repair = discard_read_only_scope_edits(&db, "scope_1").unwrap();

    // Once the role is back, a pull must still fetch the rows reset here.
    let unfetched: i64 = db
        .with_conn(|c| {
            Ok(
                c.query_row("SELECT COUNT(pushed_etag) FROM sync_items", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(unfetched, 0);
    assert_eq!(repair.folders_discarded, 1);
    assert_eq!(repair.folders_reset, 1);
    // A member who could edit and now only reads keeps the notes with
    // unpushed changes in the vault, as one who loses the folder does.
    assert_eq!(repair.notes_kept, 1);
    assert_eq!(repair.notes_discarded, 0);
    assert_eq!(repair.notes_reset, 0);
    assert_eq!(repair.assets_discarded, 1);
    assert_eq!(repair.deletes_discarded, 3);
    type Kept = (String, String, Option<Vec<u8>>, Option<i64>);
    let kept: Vec<Kept> = db
        .with_conn(|c| {
            let mut stmt = c.prepare(
                "SELECT id, body, plugin_data_state, payload_schema FROM notes
                  WHERE space_id = 'vault' ORDER BY title",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap();
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert_eq!(kept[0].0, "local_note");
    assert_eq!(
        (kept[1].1.as_str(), kept[1].2.as_deref(), kept[1].3),
        ("local body", Some(&[5u8, 6][..]), Some(3))
    );
    let replaced = db.with_conn(crate::sync::take_replaced).unwrap();
    assert_eq!(replaced.len(), 1);
    assert_eq!(
        (replaced[0].old_id.as_str(), replaced[0].new_id.as_str()),
        ("remote_note", kept[1].0.as_str())
    );

    let remote_folder_dirty: bool = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT rev > pushed_rev FROM collections WHERE id = 'remote_folder'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(!remote_folder_dirty);

    let local_count: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT
                    (SELECT COUNT(*) FROM collections WHERE id = 'local_folder') +
                    (SELECT COUNT(*) FROM notes WHERE space_id = 'scope_1') +
                    (SELECT COUNT(*) FROM assets WHERE id = 'local_asset' AND space_id = 'scope_1') +
                    (SELECT COUNT(*) FROM sync_items WHERE state = 'retiring' AND space_id = 'scope_1')",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(local_count, 0);
    assert_eq!(load_cursor(&db, Some("scope_1")).unwrap(), None);
}

/// Another account signed in on this device: every row is marked unsent
/// (`forget_account`) and the space was never pulled under the new one.
/// None of it is an edit of this account, and none goes to its vault.
#[test]
fn discard_read_only_scope_edits_keeps_nothing_of_another_account() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::share_for_tests(
            c,
            "scope_1",
            Some("read_only"),
            Some("alice"),
            false,
        )?;
        c.execute(
            "INSERT INTO notes (id, title, body, position, created, modified, pushed_rev,
                                space_id)
             VALUES ('n', 'N', 'body', 0, 1, 1, 0, 'scope_1')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let repair = discard_read_only_scope_edits(&db, "scope_1").unwrap();
    assert_eq!((repair.notes_kept, repair.notes_discarded), (0, 1));
    let in_vault: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM notes WHERE space_id = 'vault'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(in_vault, 0);
}

#[test]
fn project_shared_root_marks_recipient_root_as_shared() {
    // A folder pulled from the scope carries only placement metadata; the
    // projection stamps the manifest's share membership so it lands in
    // "shared with me" rather than Home.
    // Any member may write the root's item, so a folder of the recipient's
    // own that it names as its parent is not followed.
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        c.execute(
            "INSERT INTO collections (id, name, position, created, modified, pushed_rev)
             VALUES ('mine', 'Mine', 0, 1, 1, 1)",
            [],
        )?;
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev, space_id)
             VALUES ('folder_root', 'mine', 'Shared', 0, 1, 1, 1, 'scope_1')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let place = || -> (Option<String>, bool) {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT parent_collection_id, rev > pushed_rev FROM collections
                  WHERE id = 'folder_root'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap()
    };

    // Syncing account ("bob") is not the scope owner ("alice") → recipient.
    project_shared_root(
        &db,
        "scope_1",
        "folder_root",
        Some("alice"),
        CollectionAccessLevel::ReadOnly,
        Some("bob"),
    )
    .unwrap();

    let (owner, role, share_id, by_me) = shown(&db, "folder_root");
    assert_eq!(owner.as_deref(), Some("alice"));
    assert_eq!(role.as_deref(), Some("read_only"));
    assert_eq!(share_id.as_deref(), Some("scope_1"));
    assert!(!by_me);
    assert_eq!(place(), (None, false));

    // The owner's own devices keep it where the owner filed it.
    db.with_conn(|c| {
        c.execute(
            "UPDATE collections SET parent_collection_id = 'mine' WHERE id = 'folder_root'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    project_shared_root(
        &db,
        "scope_1",
        "folder_root",
        Some("alice"),
        CollectionAccessLevel::Admin,
        Some("alice"),
    )
    .unwrap();
    assert_eq!(place().0.as_deref(), Some("mine"));

    // Never inside its own share, where it would sit in its own subtree.
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, name, position, created, modified, pushed_rev, space_id)
             VALUES ('inner', 'Inner', 0, 1, 1, 1, 'scope_1')",
            [],
        )?;
        c.execute(
            "UPDATE collections SET parent_collection_id = 'inner' WHERE id = 'folder_root'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    project_shared_root(
        &db,
        "scope_1",
        "folder_root",
        Some("alice"),
        CollectionAccessLevel::Admin,
        Some("alice"),
    )
    .unwrap();
    assert_eq!(place().0, None);
}

/// The manifest is written by whoever shares the folder, so the folder it
/// names as the root is a claim. A folder of that id that is not in the
/// share is somebody's own, and must not be marked as shared with them:
/// on a read-only share that would lock them out of their own folder.
#[test]
fn project_shared_root_leaves_a_folder_outside_the_share_alone() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev)
             VALUES ('my_folder', NULL, 'Mine', 0, 1, 1, 1)",
            [],
        )?;
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        mindstream_storage_core::spaces::add_shared(c, "scope_2")?;
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev, space_id)
             VALUES ('other_share', NULL, 'Theirs', 1, 1, 1, 1, 'scope_2')",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    for claimed_root in ["my_folder", "other_share"] {
        project_shared_root(
            &db,
            "scope_1",
            claimed_root,
            Some("mallory"),
            CollectionAccessLevel::ReadOnly,
            Some("bob"),
        )
        .unwrap();
    }

    for folder in ["my_folder", "other_share"] {
        assert_eq!(shown(&db, folder), (None, None, None, false), "{folder}");
    }
}

#[test]
fn the_servers_owner_overrides_a_stale_stamp() {
    // A space stamped as this account's own, which the server says belongs
    // to someone else, follows the server.
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::share_for_tests(
            c,
            "scope_1",
            Some("admin"),
            Some("bob"),
            true,
        )?;
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev, space_id, anchor)
             VALUES ('folder_root', NULL, 'Shared', 0, 1, 1, 1, 'scope_1', 1)",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    project_shared_root(
        &db,
        "scope_1",
        "folder_root",
        Some("carol"),
        CollectionAccessLevel::ReadOnly,
        Some("bob"),
    )
    .unwrap();

    let (owner, role, _, by_me) = shown(&db, "folder_root");
    assert!(!by_me);
    assert_eq!(owner.as_deref(), Some("carol"));
    assert_eq!(role.as_deref(), Some("read_only"));
}

#[test]
fn project_shared_root_stamps_owner_second_device() {
    // The owner shares from device A1 (which stamps shared_by_me = 1) and
    // syncs the same scope on device A2, which pulls the root with
    // shared_by_me = 0. Because the server names the syncing account as the
    // owner, A2 must also be stamped shared_by_me = 1 so the folder stays in
    // Home with the shared-by-me badge instead of falling under
    // "shared with me".
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev, space_id)
             VALUES ('folder_root', NULL, 'Shared', 0, 1, 1, 1, 'scope_1')",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    project_shared_root(
        &db,
        "scope_1",
        "folder_root",
        Some("alice"),
        CollectionAccessLevel::Admin,
        Some("alice"),
    )
    .unwrap();

    let (owner, _, share_id, by_me) = shown(&db, "folder_root");
    assert!(by_me, "owner's other device is stamped shared_by_me");
    assert_eq!(owner.as_deref(), Some("alice"));
    assert_eq!(share_id.as_deref(), Some("scope_1"));
}

#[test]
fn a_manifest_naming_the_invitee_as_owner_does_not_make_the_folder_theirs() {
    // Alice shares with Bob as admin and writes Bob's name into the
    // manifest. Bob's device must still file the folder as shared with him:
    // the owner is the server's to say.
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev, space_id)
             VALUES ('folder_root', NULL, 'Shared', 0, 1, 1, 1, 'scope_1')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let manifest: ShareManifest = serde_json::from_value(serde_json::json!({
        "root_folder_id": "folder_root",
        "owner_username": "bob",
    }))
    .unwrap();

    project_shared_root(
        &db,
        "scope_1",
        &manifest.root_folder_id,
        Some("alice"),
        CollectionAccessLevel::Admin,
        Some("bob"),
    )
    .unwrap();

    let (owner, role, _, by_me) = shown(&db, "folder_root");
    assert!(!by_me, "a folder shared with bob is not bob's");
    assert_eq!(owner.as_deref(), Some("alice"));
    assert_eq!(role.as_deref(), Some("admin"));
}
