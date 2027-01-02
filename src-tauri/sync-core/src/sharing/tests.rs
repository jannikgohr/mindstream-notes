use super::*;

fn preview(collection_type: &str, name: Option<&str>) -> InvitationPreview {
    InvitationPreview {
        uid: "invite_1".into(),
        username: "recipient".into(),
        sender_username: Some("sender".into()),
        collection_uid: "col_shared".into(),
        access_level: CollectionAccessLevel::ReadWrite,
        collection_type: collection_type.into(),
        collection_name: name.map(str::to_string),
    }
}

#[test]
fn invitation_to_a_shared_folder_is_shown_with_its_name() {
    let share = incoming_share(&preview(COLLECTION_TYPE_SHARED, Some("Trip plans")))
        .expect("an invitation to a shared folder");

    assert_eq!(
        share,
        IncomingShare {
            invitation_id: "invite_1".into(),
            collection_uid: "col_shared".into(),
            name: Some("Trip plans".into()),
            sender_username: Some("sender".into()),
            access_level: ShareAccessLevel::ReadWrite,
            sender_key: None,
        }
    );
}

/// Only a shared folder is ever shared by this app. An invitation to any
/// other kind of collection was made by something else, and showing it as a
/// folder to accept would let that something put a collection of its own
/// choosing among the user's.
#[test]
fn invitation_to_another_kind_of_collection_is_not_a_share() {
    for other in [
        "mindstream.vault",
        "mindstream.share_manifest",
        "mindstream.notes",
        "etebase.vcard",
        "",
    ] {
        assert_eq!(incoming_share(&preview(other, Some("Looks fine"))), None);
    }
    let vaults_id = InvitationPreview {
        collection_uid: "vault".into(),
        ..preview(COLLECTION_TYPE_SHARED, Some("Looks fine"))
    };
    assert_eq!(incoming_share(&vaults_id), None);
}

#[test]
fn invitation_without_a_usable_name_is_shown_without_one() {
    for name in [None, Some(""), Some("   ")] {
        let share = incoming_share(&preview(COLLECTION_TYPE_SHARED, name)).unwrap();
        assert_eq!(share.name, None, "{name:?}");
    }
    let padded = incoming_share(&preview(COLLECTION_TYPE_SHARED, Some("  Recipes ")));
    assert_eq!(padded.unwrap().name.as_deref(), Some("Recipes"));
}

#[test]
fn share_access_level_db_mapping_round_trips() {
    // Misrouting these strings silently downgrades or elevates a share's
    // permission (read_only recipients that can't push, read_write ones
    // locked out of editing), so pin the exact db spelling and the round
    // trip both ways.
    for (level, db) in [
        (ShareAccessLevel::ReadOnly, "read_only"),
        (ShareAccessLevel::ReadWrite, "read_write"),
        (ShareAccessLevel::Admin, "admin"),
    ] {
        assert_eq!(share_access_level_to_db(level), db);
        assert_eq!(share_access_level_from_db(db), Some(level));
    }
    assert_eq!(share_access_level_from_db("editor"), None);
    assert_eq!(share_access_level_from_db(""), None);
}

#[test]
fn share_access_level_collection_access_round_trips() {
    for level in [
        ShareAccessLevel::ReadOnly,
        ShareAccessLevel::ReadWrite,
        ShareAccessLevel::Admin,
    ] {
        let collection: CollectionAccessLevel = level.into();
        assert_eq!(ShareAccessLevel::from(collection), level);
    }
}

#[test]
fn rehome_folder_subtree_stamps_detaches_and_tombstones() {
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        Ok(())
    })
    .unwrap();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev)
             VALUES ('root', NULL, 'Root', 0, 1, 1, 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            conn,
            "collections",
            "root",
            "vault_root",
            "etag",
        );
        conn.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev)
             VALUES ('child', 'root', 'Child', 0, 1, 1, 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            conn,
            "collections",
            "child",
            "vault_child",
            "etag",
        );
        conn.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 pushed_rev)
             VALUES ('n1', 'child', 'N1', '', 0, 1, 1, 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            conn, "notes", "n1", "vault_n1", "etag",
        );
        // n2 was never pushed (no etebase_uid) — it must still get stamped
        // but queue no tombstone.
        conn.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 pushed_rev)
             VALUES ('n2', 'root', 'N2', '', 0, 1, 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                 pushed_rev, content_hash)
             VALUES ('a1', 'n1', 'image/png', x'00', 1, 1, 1, 1, 'hash_' || 'a1')",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            conn, "assets", "a1", "vault_a1", "etag",
        );
        Ok::<(), AppError>(())
    })
    .unwrap();

    db.with_conn(|conn| rehome_folder_subtree(conn, "root", Some("scope_1")))
        .unwrap();

    db.with_conn(|conn| {
        for (table, id) in [
            ("collections", "root"),
            ("collections", "child"),
            ("notes", "n1"),
            ("notes", "n2"),
            ("assets", "a1"),
        ] {
            let (scope, uid, dirty): (Option<String>, Option<String>, i64) = conn.query_row(
                &format!(
                    "SELECT NULLIF(space_id, 'vault'), {}, rev > pushed_rev FROM {table} WHERE id = ?1",
                    mindstream_storage_core::sync_items::live_uid_sql(
                        mindstream_storage_core::sync_items::kind_of(table),
                        &format!("{table}.id")
                    )
                ),
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!(scope.as_deref(), Some("scope_1"), "{table} {id} scope");
            assert!(uid.is_none(), "{table} {id} etebase_uid must be detached");
            assert_eq!(dirty, 1, "{table} {id} must be dirty");
        }

        // Only the four already-pushed rows get a tombstone, all routed to
        // the vault (space_id NULL) so the old vault items are deleted.
        let mut stmt = conn
            .prepare(
                "SELECT uid, NULLIF(space_id, 'vault') FROM sync_items
                  WHERE state = 'retiring' ORDER BY uid",
            )?;
        let rows: Vec<(String, Option<String>)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let uids: Vec<&str> = rows.iter().map(|(u, _)| u.as_str()).collect();
        assert_eq!(uids, ["vault_a1", "vault_child", "vault_n1", "vault_root"]);
        assert!(
            rows.iter().all(|(_, scope)| scope.is_none()),
            "migration tombstones must route to the vault collection"
        );
        Ok::<(), AppError>(())
    })
    .unwrap();
}

fn insert_rehome_note(conn: &rusqlite::Connection, id: &str, folder: Option<&str>) {
    conn.execute(
        "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 pushed_rev)
             VALUES (?1, ?2, ?1, '', 0, 1, 1, 1)",
        params![id, folder],
    )
    .unwrap();
}

/// The attachment `id` of `space`: its owner, whether it needs pushing,
/// and its bytes.
fn asset_row(
    conn: &rusqlite::Connection,
    space: &str,
    id: &str,
) -> Option<(Option<String>, i64, Vec<u8>)> {
    conn.query_row(
        "SELECT owning_note_id, (rev > pushed_rev), bytes FROM assets WHERE space_id = ?1 AND id = ?2",
        params![space, id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .optional()
    .unwrap()
}

fn note_content(conn: &rusqlite::Connection, id: &str) -> (String, Option<Vec<u8>>) {
    conn.query_row(
        "SELECT body, yrs_state FROM notes WHERE id = ?1",
        params![id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .unwrap()
}

#[test]
fn a_note_moved_away_from_a_note_it_shares_an_attachment_with_keeps_the_id() {
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_x")?;
        Ok(())
    })
    .unwrap();
    db.with_conn(|conn| {
        insert_rehome_note(conn, "owner", None);
        insert_rehome_note(conn, "staying", None);
        let asset = crate::assets::store_deduped(conn, "owner", "image/png", b"shared")?;
        crate::assets::add_ref(conn, &asset.id, "staying")?;
        conn.execute(
            "UPDATE notes SET body = 'asset:mindstream/' || ?1 WHERE id IN ('owner', 'staying')",
            params![asset.id],
        )?;
        let before = note_content(conn, "owner");

        rehome_note_subtree(conn, "owner", Some("scope_x"))?;

        let original = asset_row(conn, "vault", &asset.id).unwrap();
        assert_eq!(original.0.as_deref(), Some("staying"));
        assert_eq!(original.1, 1, "re-anchored assets must be pushed again");
        assert_eq!(original.2, b"shared");
        let moved = asset_row(conn, "scope_x", &asset.id).unwrap();
        assert_eq!(moved.0.as_deref(), Some("owner"));
        assert_eq!(moved.2, b"shared");
        assert_eq!(
            note_content(conn, "owner"),
            before,
            "nothing in the note changes"
        );
        for note in ["owner", "staying"] {
            assert_eq!(
                crate::assets::load_for_note(conn, note, &asset.id)?.bytes,
                b"shared"
            );
        }
        Ok::<(), AppError>(())
    })
    .unwrap();
}

#[test]
fn moving_non_owner_across_scope_leaves_original_blob_unchanged() {
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_x")?;
        Ok(())
    })
    .unwrap();
    db.with_conn(|conn| {
        insert_rehome_note(conn, "owner", None);
        insert_rehome_note(conn, "moving", None);
        let asset = crate::assets::store_deduped(conn, "owner", "image/png", b"shared")?;
        crate::assets::add_ref(conn, &asset.id, "moving")?;
        conn.execute("UPDATE assets SET pushed_rev = rev", [])?;

        rehome_note_subtree(conn, "moving", Some("scope_x"))?;

        let original = asset_row(conn, "vault", &asset.id).unwrap();
        assert_eq!(original.0.as_deref(), Some("owner"));
        assert_eq!(original.1, 0, "the original asset is left as it was");
        assert_eq!(
            asset_row(conn, "scope_x", &asset.id).unwrap().0.as_deref(),
            Some("moving")
        );
        Ok::<(), AppError>(())
    })
    .unwrap();
}

#[test]
fn moving_entire_folder_keeps_asset_id_and_unrelated_blobs() {
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_x")?;
        Ok(())
    })
    .unwrap();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO collections (id, name, position, created, modified, pushed_rev)
             VALUES ('moving_folder', 'Moving', 0, 1, 1, 1)",
            [],
        )?;
        insert_rehome_note(conn, "first", Some("moving_folder"));
        insert_rehome_note(conn, "second", Some("moving_folder"));
        insert_rehome_note(conn, "target_note", None);
        insert_rehome_note(conn, "unrelated_note", None);
        conn.execute(
            "UPDATE notes SET space_id = 'scope_x' WHERE id = 'target_note'",
            [],
        )?;
        let original = crate::assets::store_deduped(conn, "first", "image/png", b"shared")?;
        crate::assets::add_ref(conn, &original.id, "second")?;
        let duplicate = crate::assets::store_deduped(conn, "target_note", "image/png", b"shared")?;
        let unrelated =
            crate::assets::store_deduped(conn, "unrelated_note", "image/png", b"other")?;

        rehome_folder_subtree(conn, "moving_folder", Some("scope_x"))?;

        assert!(
            asset_row(conn, "vault", &original.id).is_none(),
            "nothing left behind"
        );
        assert_eq!(
            asset_row(conn, "scope_x", &original.id).unwrap().2,
            b"shared"
        );
        assert_eq!(
            asset_row(conn, "scope_x", &duplicate.id).unwrap().2,
            b"shared"
        );
        assert_eq!(asset_row(conn, "vault", &unrelated.id).unwrap().2, b"other");
        Ok::<(), AppError>(())
    })
    .unwrap();
}

#[test]
fn a_note_moved_there_and_back_keeps_its_history_and_shows_its_attachment() {
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_x")?;
        Ok(())
    })
    .unwrap();
    db.with_conn(|conn| {
        insert_rehome_note(conn, "creator", None);
        insert_rehome_note(conn, "moving", None);
        let original = crate::assets::store_deduped(conn, "creator", "image/png", b"shared")?;
        crate::assets::add_ref(conn, &original.id, "moving")?;
        let body = format!("![image](asset:mindstream/{})", original.id);
        let state = crate::sync::yrs_doc::init_with_markdown(&body);
        crate::history::capture(conn, "moving", "markdown", "edited", None, &body)?;
        conn.execute(
            "UPDATE notes SET body = ?1, yrs_state = ?2 WHERE id IN ('creator', 'moving')",
            params![body, state],
        )?;
        let history = |conn: &rusqlite::Connection| -> Vec<u8> {
            conn.query_row(
                "SELECT body FROM note_versions WHERE note_id = 'moving'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        let snapshot = history(conn);

        rehome_note_subtree(conn, "moving", Some("scope_x"))?;
        crate::assets::release_note_assets(conn, "creator")?;
        conn.execute("DELETE FROM notes WHERE id = 'creator'", [])?;
        assert!(asset_row(conn, "vault", &original.id).is_none());
        rehome_note_subtree(conn, "moving", None)?;

        assert_eq!(history(conn), snapshot);
        assert_eq!(note_content(conn, "moving"), (body, Some(state)));
        assert_eq!(
            crate::assets::load_for_note(conn, "moving", &original.id)?.bytes,
            b"shared"
        );
        assert!(asset_row(conn, "scope_x", &original.id).is_none());
        Ok::<(), AppError>(())
    })
    .unwrap();
}

#[test]
fn profile_lookup_error_is_friendly_for_missing_user() {
    let missing = etebase::error::Error::NotFound("User not found.".into());
    let AppError::Refused { reason, message } = profile_lookup_error("bob", &missing) else {
        panic!("expected Refused");
    };
    assert_eq!(reason, "user_not_found");
    assert!(message.contains("bob"), "{message}");
    assert!(message.contains("Check the spelling"), "{message}");
    assert!(
        !message.contains("User not found"),
        "the server's wording should not leak: {message}"
    );

    // Anything else is what any other server error would be.
    let unreachable = etebase::error::Error::Connection("network unreachable".into());
    let err = profile_lookup_error("bob", &unreachable);
    assert!(
        matches!(&err, AppError::Refused { reason, .. } if *reason == crate::server::REASON_UNREACHABLE),
        "{err:?}"
    );
    assert!(err.to_string().contains("network unreachable"), "{err}");
}

/// Purging a folder is decided on "the server says it is not there". An
/// outage or a session that ended must never read as that.
#[test]
fn only_a_definite_no_from_the_server_counts_as_gone() {
    use etebase::error::Error;

    assert!(fetch_says_gone(&Error::NotFound("gone".into())));
    assert!(fetch_says_gone(&Error::PermissionDenied("removed".into())));
    for outage in [
        Error::Connection("timed out".into()),
        Error::TemporaryServerError("503".into()),
        Error::ServerError("500".into()),
        Error::Unauthorized("session ended".into()),
        Error::Http("418".into()),
        Error::Generic("?".into()),
    ] {
        assert!(!fetch_says_gone(&outage), "{outage:?}");
    }
}

#[test]
fn share_manifest_names_the_root_and_nothing_else() {
    let manifest = build_share_manifest("coll_root");

    // It goes through the same JSON every member's device reads, and holds
    // no key material: a room's key comes from the note alone. Who owns the
    // folder is not in it: any admin can rewrite it, so the server says.
    let json = serde_json::to_value(&manifest).unwrap();
    assert_eq!(json, serde_json::json!({ "root_folder_id": "coll_root" }));
    let decoded: ShareManifest = serde_json::from_value(json).unwrap();
    assert_eq!(decoded, manifest);
}

fn insert_folder(conn: &rusqlite::Connection, id: &str, parent: Option<&str>, scope: Option<&str>) {
    conn.execute(
        "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 space_id, pushed_rev)
             VALUES (?1, ?2, ?1, 0, 1, 1, ?3, 1)",
        params![
            id,
            parent,
            mindstream_storage_core::spaces::for_tests(conn, scope)
        ],
    )
    .unwrap();
}

fn insert_note(conn: &rusqlite::Connection, id: &str, folder: &str, scope: Option<&str>) {
    conn.execute(
        "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 space_id, pushed_rev)
             VALUES (?1, ?2, ?1, '', 0, 1, 1, ?3, 1)",
        params![
            id,
            folder,
            mindstream_storage_core::spaces::for_tests(conn, scope)
        ],
    )
    .unwrap();
}

#[test]
fn sharing_a_folder_marks_its_root_as_shared_by_its_admin() {
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|conn| {
        insert_folder(conn, "root", None, None);
        record_outgoing_share(conn, "root", "col_shared", Some("alice"))?;

        let root = crate::collections::get(conn, "root")?;
        // The collection's uid is both the space of the rows and the share.
        assert_eq!(
            collection_scope(conn, "root")?.as_deref(),
            Some("col_shared")
        );
        assert_eq!(root.share_id.as_deref(), Some("col_shared"));
        assert_eq!(root.shared_role.as_deref(), Some("admin"));
        assert_eq!(root.shared_owner.as_deref(), Some("alice"));
        assert!(root.shared_by_me);
        assert!(is_share_anchor(conn, "root")?);
        Ok::<(), AppError>(())
    })
    .unwrap();
}

#[test]
fn sharing_a_folder_takes_its_trashed_notes_along() {
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|conn| {
        insert_folder(conn, "root", None, None);
        insert_folder(conn, "binned", Some("root"), None);
        insert_note(conn, "trashed", "root", None);
        insert_note(conn, "in_binned", "binned", None);
        conn.execute_batch(
            "UPDATE notes SET trashed_at = 7 WHERE id = 'trashed';
             UPDATE collections SET trashed_at = 7 WHERE id = 'binned';",
        )?;
        move_into_space(conn, "root", "col_shared", true, Some("alice"))?;

        for (table, id) in [
            ("notes", "trashed"),
            ("notes", "in_binned"),
            ("collections", "binned"),
        ] {
            let (scope, trashed_at): (Option<String>, Option<i64>) = conn.query_row(
                &format!("SELECT NULLIF(space_id, 'vault'), trashed_at FROM {table} WHERE id = ?1"),
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(scope.as_deref(), Some("col_shared"), "{id} goes along");
            assert_eq!(
                trashed_at.is_some(),
                id != "in_binned",
                "{id} keeps its trash mark"
            );
        }
        Ok::<(), AppError>(())
    })
    .unwrap();
}

/// Inviting a second person to a folder must not move the folder again:
/// moving deletes and recreates every item for everyone already in it.
#[test]
fn folder_that_is_wholly_in_its_scope_has_nothing_to_move() {
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|conn| {
        insert_folder(conn, "root", None, Some("col_shared"));
        insert_folder(conn, "child", Some("root"), Some("col_shared"));
        insert_note(conn, "n1", "child", Some("col_shared"));
        // Something elsewhere in the tree does not count.
        insert_folder(conn, "elsewhere", None, None);
        insert_note(conn, "n_elsewhere", "elsewhere", None);
        assert!(!subtree_outside_scope(conn, "root", "col_shared")?);

        // A folder that has never been shared is outside any scope.
        assert!(subtree_outside_scope(conn, "elsewhere", "col_shared")?);

        // Nor does a folder inside that has a share of its own.
        insert_shared_root(conn, "inner", "col_inner", true);
        conn.execute(
            "UPDATE collections SET parent_collection_id = 'child' WHERE id = 'inner'",
            [],
        )?;
        insert_folder(conn, "in_inner", Some("inner"), Some("col_inner"));
        insert_note(conn, "n_inner", "inner", Some("col_inner"));
        assert!(!subtree_outside_scope(conn, "root", "col_shared")?);

        // One row under the root that missed the stamp is enough.
        insert_note(conn, "n_stray", "child", None);
        assert!(subtree_outside_scope(conn, "root", "col_shared")?);
        conn.execute("DELETE FROM notes WHERE id = 'n_stray'", [])?;
        insert_folder(conn, "stray", Some("child"), Some("another_share"));
        assert!(subtree_outside_scope(conn, "root", "col_shared")?);
        Ok::<(), AppError>(())
    })
    .unwrap();
}

#[test]
fn purge_local_scope_removes_scoped_rows_and_cursors() {
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|conn| {
        mindstream_storage_core::spaces::share_for_tests(
            conn,
            "scope_x",
            Some("read_write"),
            None,
            false,
        )?;
        mindstream_storage_core::spaces::share_for_tests(
            conn,
            "scope_y",
            Some("read_write"),
            None,
            false,
        )?;
        conn.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 space_id, pushed_rev)
             VALUES ('c', NULL, 'C', 0, 1, 1, 'scope_x', 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 space_id, pushed_rev)
             VALUES ('n', 'c', 'N', '', 0, 1, 1, 'scope_x', 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                 space_id, pushed_rev, content_hash)
             VALUES ('a', 'n', 'text/plain', x'00', 1, 1, 1, 'scope_x', 1, 'hash_' || 'a')",
            [],
        )?;
        conn.execute(
            "INSERT INTO sync_items (kind, uid, space_id, state)
             VALUES ('note', 'u', 'scope_x', 'retiring')",
            [],
        )?;
        conn.execute("UPDATE spaces SET stoken = 's', holds = 1", [])?;
        Ok::<(), AppError>(())
    })
    .unwrap();

    purge_local_scope(&db, "scope_x").unwrap();

    db.with_conn(|conn| {
        let remaining: i64 = conn.query_row(
            "SELECT
                (SELECT COUNT(*) FROM collections WHERE space_id = 'scope_x') +
                (SELECT COUNT(*) FROM notes WHERE space_id = 'scope_x') +
                (SELECT COUNT(*) FROM assets WHERE space_id = 'scope_x') +
                (SELECT COUNT(*) FROM sync_items WHERE state = 'retiring' AND space_id = 'scope_x') +
                (SELECT COUNT(*) FROM spaces WHERE id = 'scope_x')",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(remaining, 0);
        // Another folder's space and cursor stay.
        let others: Option<String> =
            conn.query_row("SELECT stoken FROM spaces WHERE id = 'scope_y'", [], |r| {
                r.get(0)
            })?;
        assert_eq!(others.as_deref(), Some("s"));
        Ok::<(), AppError>(())
    })
    .unwrap();
}

#[test]
fn purge_subtree_rows_removes_root_and_descendants_even_without_scope() {
    // The reconciliation path for a broken / NULL-scope share: removal must
    // work off the collection id alone.
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev)
             VALUES ('root', NULL, 'Shared', 0, 1, 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev)
             VALUES ('child', 'root', 'Child', 0, 1, 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 pushed_rev)
             VALUES ('n1', 'child', 'N1', '', 0, 1, 1, 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            conn, "notes", "n1", "note_uid", "etag",
        );
        conn.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                 pushed_rev, content_hash)
             VALUES ('a1', 'n1', 'image/png', x'00', 1, 1, 1, 1, 'hash_' || 'a1')",
            [],
        )?;
        // An unrelated personal folder must survive.
        conn.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev)
             VALUES ('keep', NULL, 'Keep', 1, 1, 1, 1)",
            [],
        )?;
        Ok::<(), AppError>(())
    })
    .unwrap();

    db.with_conn(|conn| purge_subtree_rows(conn, "root"))
        .unwrap();

    db.with_conn(|conn| {
        let gone: i64 = conn.query_row(
            "SELECT
                (SELECT COUNT(*) FROM collections WHERE id IN ('root', 'child')) +
                (SELECT COUNT(*) FROM notes WHERE id = 'n1') +
                (SELECT COUNT(*) FROM assets WHERE id = 'a1') +
                (SELECT COUNT(*) FROM sync_items WHERE uid = 'note_uid')",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(gone, 0, "subtree rows + tombstone must be purged");
        let kept: i64 = conn.query_row(
            "SELECT COUNT(*) FROM collections WHERE id = 'keep'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(kept, 1, "unrelated personal folder must survive");
        Ok::<(), AppError>(())
    })
    .unwrap();
}

#[test]
fn detach_owner_share_rehomes_to_vault_and_clears_share_metadata() {
    // Stop-sharing's local half: an owner's shared_by_me root + subtree must
    // come back to the vault (dirty, tombstoned) and stop being a share.
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|conn| {
        mindstream_storage_core::spaces::share_for_tests(
            conn,
            "scope_1",
            Some("admin"),
            Some("alice"),
            true,
        )?;
        conn.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 space_id, anchor, pushed_rev)
             VALUES ('root', NULL, 'Shared', 0, 1, 1, 'scope_1', 1, 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            conn,
            "collections",
            "root",
            "scope_root_uid",
            "etag",
        );
        conn.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 space_id, pushed_rev)
             VALUES ('n1', 'root', 'N1', '', 0, 1, 1, 'scope_1', 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            conn,
            "notes",
            "n1",
            "scope_n1_uid",
            "etag",
        );
        Ok::<(), AppError>(())
    })
    .unwrap();

    db.with_conn(|conn| detach_owner_share(conn, "root"))
        .unwrap();

    db.with_conn(|conn| {
        let root = crate::collections::get(conn, "root")?;
        assert!(collection_scope(conn, "root")?.is_none(), "root back in the vault");
        assert!(root.share_id.is_none(), "share_id cleared");
        assert!(root.shared_role.is_none(), "shared_role cleared");
        assert!(root.shared_owner.is_none(), "shared_owner cleared");
        assert!(!root.shared_by_me, "shared_by_me cleared");

        // Subtree note is back on the vault and marked dirty for re-push.
        let (note_scope, note_dirty): (Option<String>, i64) = conn.query_row(
            "SELECT NULLIF(space_id, 'vault'), (rev > pushed_rev) FROM notes WHERE id = 'n1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert!(note_scope.is_none(), "note re-homed to vault");
        assert_eq!(note_dirty, 1, "note dirty for vault push");

        // The already-pushed rows queued a tombstone routed to their source
        // scope so the old scoped items are deleted.
        let tombstoned: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sync_items WHERE state = 'retiring' AND uid IN ('scope_root_uid', 'scope_n1_uid')",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(tombstoned, 2, "pushed rows tombstoned on detach");

        // The collection is deleted next. The rows still go up saying where
        // they came from, for a device that moved one of them meanwhile.
        forget_deleted_scope(conn, "scope_1")?;
        let from: (Option<String>, Option<String>) = conn.query_row(
            "SELECT from_space, from_uid FROM notes WHERE id = 'n1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(from, (Some("scope_1".into()), Some("scope_n1_uid".into())));
        let space: i64 =
            conn.query_row("SELECT COUNT(*) FROM spaces WHERE id = 'scope_1'", [], |r| r.get(0))?;
        assert_eq!(space, 0, "the space goes once nothing is in it");
        Ok::<(), AppError>(())
    })
    .unwrap();
}

#[test]
fn scopes_to_purge_flags_scopes_absent_from_live_set() {
    let local = vec!["a".to_string(), "b".to_string(), "c".to_string()];

    // b was revoked/removed (not in the live manifest set).
    let live: HashSet<String> = ["a", "c"].iter().map(|s| s.to_string()).collect();
    assert_eq!(scopes_to_purge(&local, &live), vec!["b"]);

    // All still live → nothing to purge.
    let all: HashSet<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
    assert!(scopes_to_purge(&local, &all).is_empty());

    // Nothing live (e.g. every share revoked) → purge all.
    assert_eq!(
        scopes_to_purge(&local, &HashSet::new()),
        vec!["a", "b", "c"]
    );
}

fn link_input(access_level: ShareAccessLevel) -> CreateShareLinkInput {
    CreateShareLinkInput {
        collection_id: "folder".into(),
        access_level,
        max_uses: None,
        expires_in_days: None,
        allow_signup: false,
    }
}

/// Whoever holds a link is a stranger until they use it. A stranger is not
/// handed the power to remove everyone else.
#[test]
fn invite_link_lets_people_view_or_edit_and_never_manage() {
    assert!(link_options(&link_input(ShareAccessLevel::ReadOnly)).is_ok());
    assert!(link_options(&link_input(ShareAccessLevel::ReadWrite)).is_ok());
    let AppError::InvalidArg(message) =
        link_options(&link_input(ShareAccessLevel::Admin)).unwrap_err()
    else {
        panic!("expected InvalidArg");
    };
    assert!(message.contains("not manage"), "{message}");
}

#[test]
fn link_is_only_good_on_the_server_that_made_it() {
    for (signed_in_to, link_server) in [
        ("https://notes.example.com", "https://notes.example.com/"),
        ("https://Notes.Example.com/", "https://notes.example.com"),
        (
            "https://notes.example.com:443/",
            "https://notes.example.com/",
        ),
        ("http://localhost:3735", "http://localhost:3735/"),
        ("https://example.com/notes", "https://example.com/notes/"),
    ] {
        assert!(
            same_server(signed_in_to, link_server),
            "{signed_in_to} / {link_server}"
        );
    }
    for (signed_in_to, link_server) in [
        ("https://notes.example.com/", "https://other.example.com/"),
        ("https://notes.example.com/", "http://notes.example.com/"),
        ("http://localhost:3735/", "http://localhost:3736/"),
        ("https://example.com/notes/", "https://example.com/other/"),
        ("https://example.com/", "https://example.com.evil.test/"),
        ("not a url", "https://example.com/"),
        ("", ""),
    ] {
        assert!(
            !same_server(signed_in_to, link_server),
            "{signed_in_to} / {link_server}"
        );
    }
}

#[test]
fn moving_a_folder_into_its_collection_marks_the_root_once() {
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|conn| {
        insert_folder(conn, "root", None, None);
        insert_note(conn, "n1", "root", None);

        move_into_space(conn, "root", "col_shared", true, Some("alice"))?;
        assert!(is_share_anchor(conn, "root")?);
        assert_eq!(note_scope(conn, "n1")?.as_deref(), Some("col_shared"));

        // Once the folder has synced, making a link or inviting someone
        // else must leave its rows attached where they are.
        mindstream_storage_core::sync_items::live_for_tests(conn, "notes", "n1", "uid_n1", "etag");
        conn.execute("UPDATE notes SET pushed_rev = rev WHERE id = 'n1'", [])?;
        mindstream_storage_core::sync_items::live_for_tests(conn, "collections", "root", "uid_root", "etag");
        conn.execute("UPDATE collections SET pushed_rev = rev WHERE id = 'root'", [])?;
        move_into_space(conn, "root", "col_shared", false, Some("alice"))?;
        let uid: Option<String> =
            conn.query_row("SELECT (SELECT uid FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live') FROM notes WHERE id = 'n1'", [], |r| {
                r.get(0)
            })?;
        assert_eq!(uid.as_deref(), Some("uid_n1"));
        let queued: i64 = conn.query_row("SELECT COUNT(*) FROM sync_items WHERE state = 'retiring'", [], |r| r.get(0))?;
        assert_eq!(queued, 0);
        Ok::<(), AppError>(())
    })
    .unwrap();
}

/// A shared root as a device holds it: received from someone, or shared by
/// this account.
fn insert_shared_root(conn: &rusqlite::Connection, id: &str, scope: &str, by_me: bool) {
    let role = if by_me { "admin" } else { "read_write" };
    mindstream_storage_core::spaces::share_for_tests(conn, scope, Some(role), None, by_me).unwrap();
    conn.execute(
        "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 space_id, anchor, pushed_rev)
             VALUES (?1, NULL, ?1, 0, 1, 1, ?2, 1, 1)",
        params![id, scope],
    )
    .unwrap();
}

fn folders_left(db: &Db) -> Vec<String> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare("SELECT id FROM collections ORDER BY id")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

#[test]
fn folder_the_server_names_as_lost_is_removed_and_the_others_stay() {
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|conn| {
        insert_shared_root(conn, "lost", "scope_lost", false);
        insert_note(conn, "n_lost", "lost", Some("scope_lost"));
        insert_shared_root(conn, "kept", "scope_kept", false);
        insert_note(conn, "n_kept", "kept", Some("scope_kept"));
        insert_folder(conn, "own", None, None);
        Ok(())
    })
    .unwrap();

    purge_lost_shares(
        &db,
        &["scope_lost".to_string(), "scope_unknown".to_string()],
    )
    .unwrap();

    assert_eq!(folders_left(&db), vec!["kept", "own"]);
    let notes: i64 = db
        .with_conn(|conn| Ok(conn.query_row("SELECT COUNT(*) FROM notes", [], |row| row.get(0))?))
        .unwrap();
    assert_eq!(notes, 1);
}

/// When the collection of a folder this account shares is gone, the folder
/// is still the owner's. Its rows come back through the vault, so nothing
/// of it is removed here.
#[test]
fn nothing_lost_removes_nothing() {
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|conn| {
        insert_shared_root(conn, "kept", "scope_kept", false);
        Ok(())
    })
    .unwrap();

    purge_lost_shares(&db, &[]).unwrap();

    assert_eq!(folders_left(&db), vec!["kept"]);
}

#[test]
fn a_folder_another_device_stopped_sharing_goes_back_to_the_vault() {
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|conn| {
        mindstream_storage_core::spaces::share_for_tests(
            conn,
            "scope_1",
            Some("admin"),
            Some("alice"),
            true,
        )?;
        conn.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 space_id, anchor, pushed_rev)
             VALUES ('root', NULL, 'Shared', 0, 1, 1, 'scope_1', 1, 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            conn,
            "collections",
            "root",
            "scope_root_uid",
            "etag",
        );
        conn.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 space_id, pushed_rev)
             VALUES ('n1', 'root', 'N1', 'unpushed edit', 0, 1, 1, 'scope_1', 0)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            conn,
            "notes",
            "n1",
            "scope_n1_uid",
            "etag",
        );
        conn.execute(
            "INSERT INTO sync_items (kind, uid, space_id, state)
             VALUES ('note', 'u', 'scope_1', 'retiring')",
            [],
        )?;
        Ok::<(), AppError>(())
    })
    .unwrap();

    purge_lost_shares(&db, &["scope_1".to_string()]).unwrap();

    db.with_conn(|conn| {
        let folder: (Option<String>, Option<String>, i64, String) = conn.query_row(
            "SELECT NULLIF(space_id, 'vault'), (SELECT uid FROM sync_items WHERE kind = 'folder' AND row_id = collections.id AND state = 'live'), anchor, claim FROM collections WHERE id = 'root'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        assert_eq!(folder, (None, None, 0, "home".to_string()));
        let spaces: i64 = conn.query_row("SELECT COUNT(*) FROM spaces", [], |r| r.get(0))?;
        assert_eq!(spaces, 1, "only the vault is left");
        let note: (String, Option<String>, Option<String>, i64, String) = conn.query_row(
            "SELECT body, NULLIF(space_id, 'vault'), (SELECT uid FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), (rev > pushed_rev), claim FROM notes WHERE id = 'n1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        assert_eq!(note, ("unpushed edit".into(), None, None, 1, "home".to_string()));
        let queued: i64 = conn.query_row("SELECT COUNT(*) FROM sync_items WHERE state = 'retiring'", [], |r| r.get(0))?;
        assert_eq!(queued, 0, "nothing is left on the server to delete");
        Ok::<(), AppError>(())
    })
    .unwrap();
}

/// This device stopped sharing the folder and never heard the answer. What is
/// in it goes up from here, except a note that waits for the space it moved to.
#[test]
fn what_waits_for_another_space_does_not_go_up_with_a_share_that_ended() {
    let db = crate::db::open_memory_for_tests();
    let unsent: Vec<String> = db
        .with_conn(|conn| {
            mindstream_storage_core::spaces::share_for_tests(
                conn,
                "scope_1",
                Some("admin"),
                Some("alice"),
                true,
            )?;
            conn.execute_batch(
                "INSERT INTO collections (id, name, created, modified, space_id, anchor, pushed_rev)
                 VALUES ('root', 'Shared', 1, 1, 'scope_1', 1, 1);
                 INSERT INTO notes (id, parent_collection_id, created, modified, space_id,
                                    pushed_rev, claim, awaits_space, awaits_uid)
                 VALUES ('here', 'root', 1, 1, 'scope_1', 1, 'home', NULL, NULL),
                        ('moved', 'root', 1, 1, 'scope_1', 1, 'awaiting', 'scope_2', 'u')",
            )?;
            ends_here(conn, "scope_1")
        })
        .and_then(|()| purge_lost_shares(&db, &["scope_1".to_string()]))
        .and_then(|()| {
            db.with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT id FROM collections WHERE rev > pushed_rev
                     UNION ALL SELECT id FROM notes WHERE rev > pushed_rev ORDER BY 1",
                )?;
                let rows = stmt.query_map([], |r| r.get(0))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            })
        })
        .unwrap();
    assert_eq!(unsent, ["here", "root"]);
}

#[test]
fn a_folder_taken_away_leaves_the_notes_with_unpushed_changes_in_the_trash() {
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|conn| {
        mindstream_storage_core::spaces::share_for_tests(conn, "scope_1", Some("read_write"), Some("alice"), false)?;
        conn.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 space_id, anchor, pushed_rev)
             VALUES ('root', NULL, 'Team', 0, 1, 1, 'scope_1', 1, 1)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(conn, "collections", "root", "scope_root_uid", "etag");
        for (id, body, uid, dirty) in [
            ("synced", "theirs", Some("uid_1"), 0),
            ("edited", "my edit", Some("uid_2"), 1),
            ("new", "my note", None, 1),
        ] {
            conn.execute(
                "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 space_id, pushed_rev)
             VALUES (?1, 'root', ?1, ?2, 0, 1, 1, 'scope_1', 1 - ?3)",
                params![id, body, dirty])?;
            if let Some(uid) = uid {
                mindstream_storage_core::sync_items::live_for_tests(conn, "notes", id, uid, "etag");
            }
        }
        Ok::<(), AppError>(())
    })
    .unwrap();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created, modified, space_id, content_hash)
             VALUES ('image', 'edited', 'image/png', X'01', 1, 1, 1, 'scope_1', 'hash_' || 'image'),
                    ('both', 'edited', 'image/png', X'02', 1, 1, 1, 'scope_1', 'hash_both')",
            [],
        )?;
        // The vault's own note with this image was deleted for good.
        conn.execute(
            "INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created, modified, space_id, content_hash, pushed_rev)
             VALUES ('both', NULL, 'image/png', X'02', 1, 1, 1, 'vault', 'hash_both', 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO asset_refs(asset_id, note_id) VALUES ('image', 'edited'), ('both', 'edited')",
            [],
        )?;
        Ok::<(), AppError>(())
    })
    .unwrap();

    purge_lost_shares(&db, &["scope_1".to_string()]).unwrap();

    let images_kept: i64 = db
        .with_conn(|conn| {
            Ok::<_, AppError>(conn.query_row(
                "SELECT count(*) FROM asset_refs r
                   JOIN notes n ON n.id = r.note_id
                   JOIN assets a ON a.id = r.asset_id AND a.owning_note_id = n.id
                  WHERE a.space_id = 'vault' AND a.rev > a.pushed_rev
                    AND n.title LIKE 'edited (unsynced%'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(
        images_kept, 2,
        "the kept note owns and references its images, and they go up"
    );

    type Kept = (
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        i64,
    );
    let kept: Vec<Kept> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT iif(trashed_at IS NULL, '', '!') || title, body, parent_collection_id, NULLIF(space_id, 'vault'), (SELECT uid FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), (rev > pushed_rev)
                   FROM notes ORDER BY title",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?;
            Ok::<_, AppError>(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap();
    assert_eq!(
        kept,
        [
            (
                "!edited (unsynced, from Team)".into(),
                "my edit".into(),
                None,
                None,
                None,
                1
            ),
            (
                "!new (unsynced, from Team)".into(),
                "my note".into(),
                None,
                None,
                None,
                1
            ),
        ]
    );
}

/// What a plugin wrote by itself is no change of the member's, so the note
/// goes with the folder it was in.
#[test]
fn a_folder_taken_away_leaves_no_copy_of_a_note_only_a_plugin_wrote_to() {
    use mindstream_storage_core::plugin_data;
    let db = crate::db::open_memory_for_tests();
    db.with_conn(|conn| {
        insert_shared_root(conn, "root", "scope_1", false);
        for id in ["scored", "edited"] {
            insert_note(conn, id, "root", Some("scope_1"));
            mindstream_storage_core::sync_items::live_for_tests(conn, "notes", id, id, "etag");
        }
        Ok(())
    })
    .unwrap();
    for id in ["scored", "edited"] {
        let writes = [("score".to_string(), Some("3".to_string()))];
        let outcome = db
            .with_conn_mut(|c| plugin_data::write(c, "com.example.p", id, &writes))
            .unwrap();
        assert_eq!(outcome, plugin_data::WriteOutcome::Written);
    }
    db.with_conn(|conn| {
        conn.execute("UPDATE notes SET body = 'mine' WHERE id = 'edited'", [])?;
        Ok(())
    })
    .unwrap();

    purge_lost_shares(&db, &["scope_1".to_string()]).unwrap();

    let left: Vec<String> = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT body FROM notes")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .unwrap();
    assert_eq!(left, ["mine"]);
}
