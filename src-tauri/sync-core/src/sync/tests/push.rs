//! Opt-in checks against a running development sync server with open signup.
//! MINDSTREAM_TEST_SERVER_URL selects it (defaults to http://127.0.0.1:13735).

use super::fixtures::remote_note;
use super::*;

#[test]
fn dirty_notes_load_only_their_own_sorted_tags_in_the_requested_space() {
    let db = open_memory_for_tests();
    db.with_conn(|conn| {
        for (id, dirty, scope) in [
            ("vault", 1, None),
            ("shared", 1, Some("space")),
            ("clean", 0, None),
        ] {
            conn.execute(
                "INSERT INTO notes (id, title, body, position, created, modified, pushed_rev, space_id)
             VALUES (?1, 'N', '', 0, 1, 1, 1 - ?2, ?3)",
                params![id, dirty, spaces::for_tests(conn, scope)],
            )?;
            for tag in ["z", "a"] {
                conn.execute(
                    "INSERT INTO note_tags (note_id, tag) VALUES (?1, ?2)",
                    params![id, format!("{tag}-{id}")],
                )?;
            }
        }
        Ok(())
    })
    .unwrap();
    for (scope, id) in [(None, "vault"), (Some("space"), "shared")] {
        let notes = load_unpushed_notes(&db, scope).unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].id, id);
        assert_eq!(notes[0].tags, [format!("a-{id}"), format!("z-{id}")]);
        assert_eq!(tags_crdt::tags(&notes[0].tags_state), notes[0].tags);
    }
    assert!(load_unpushed_notes(&db, Some("empty")).unwrap().is_empty());
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn push_preserves_keys_with_a_current_stale_missing_or_unreadable_cache() {
    let url = std::env::var("MINDSTREAM_TEST_SERVER_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:13735".into());
    let username = format!("push-{}", uuid::Uuid::new_v4());
    let account = Account::signup_key(
        etebase::Client::new("push-cache-test", &url).unwrap(),
        &etebase::User::new(&username, "test@example.com"),
        &randombytes(32),
    )
    .unwrap();
    let cm = account.collection_manager().unwrap();
    let collection = cm
        .create(COLLECTION_TYPE_VAULT, &ItemMetadata::new(), b"")
        .unwrap();
    cm.upload(&collection, None).unwrap();
    let im = cm.item_manager(&collection).unwrap();
    let db = open_memory_for_tests();
    let seal = room_keys::Seal::from_session_secret(&[7; 32]).unwrap();
    let wrong_seal = room_keys::Seal::from_session_secret(&[8; 32]).unwrap();
    let mut meta = ItemMetadata::new();
    meta.set_item_type(Some(ITEM_TYPE_NOTE));

    for mode in [
        "current",
        "pulled",
        "stale",
        "missing",
        "unreadable",
        "legacy",
        "moved",
    ] {
        let mut payload = remote_note(mode, None, None);
        payload.crypto_key = vec![1; 32];
        payload.body = "old body".repeat(10000);
        let mut item = im
            .create(&meta, &rmp_serde::to_vec_named(&payload).unwrap())
            .unwrap();
        im.batch([&item].into_iter(), None).unwrap();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO notes (id, title, body, position, created, modified, pushed_rev)
             VALUES (?1, 'Local title', 'new body', 0, 1, 1, 0)",
                params![mode],
            )?;
            mindstream_storage_core::sync_items::live_for_tests(
                conn,
                "notes",
                mode,
                item.uid(),
                "etag",
            );
            Ok(())
        })
        .unwrap();

        let mut learned = room_keys::Learned::default();
        if mode != "missing" {
            learned.note(mode, &payload.crypto_key, item.uid(), item.etag());
            if mode != "pulled" {
                room_keys::keep(&db, Some(&seal), std::mem::take(&mut learned)).unwrap();
            }
        }
        if mode == "legacy" {
            db.with_conn(|conn| room_keys::store(conn, &seal, mode, &payload.crypto_key))
                .unwrap();
        }
        if mode == "stale" || mode == "moved" {
            payload.crypto_key = vec![2; 32];
            let bytes = rmp_serde::to_vec_named(&payload).unwrap();
            if mode == "moved" {
                item = im.create(&meta, &bytes).unwrap();
                db.with_conn(|conn| {
                    mindstream_storage_core::sync_items::live_for_tests(
                        conn,
                        "notes",
                        mode,
                        item.uid(),
                        item.etag(),
                    );
                    Ok(())
                })
                .unwrap();
            } else {
                item.set_content(&bytes).unwrap();
            }
            im.batch([&item].into_iter(), None).unwrap();
        }

        let mut report = SyncReport::default();
        push_notes(
            &db,
            &im,
            &mut report,
            None,
            &Sources::default(),
            &mut learned,
            Some(if mode == "unreadable" {
                &wrong_seal
            } else {
                &seal
            }),
        )
        .unwrap();
        assert_eq!(report.notes_pushed, 1, "{mode}");
        let pushed = im.fetch(item.uid(), None).unwrap();
        let actual: NotePayload = rmp_serde::from_slice(&pushed.content().unwrap()).unwrap();
        assert_eq!(actual.crypto_key, payload.crypto_key, "{mode}");
        assert_eq!(actual.body, "new body", "{mode}");
        assert_eq!(
            learned.for_revision(mode, pushed.uid(), pushed.etag()),
            Some(payload.crypto_key.as_slice()),
            "{mode}"
        );
        if mode == "current" {
            // A writer changed the item after our read. Retrying must ride
            // its revision while keeping our edit and the room key.
            let mut local = pushed.clone();
            let mut remote = pushed;
            let mut local_payload = actual;
            local_payload.body = "local conflict edit".into();
            local
                .set_content(&rmp_serde::to_vec_named(&local_payload).unwrap())
                .unwrap();
            let came_from = Some(Link {
                space: "S".into(),
                uid: "uid_s".into(),
            });
            ItemMeta {
                came_from: came_from.clone(),
                ..ItemMeta::of(&local)
            }
            .set_on(&mut local)
            .unwrap();
            remote
                .set_content(&rmp_serde::to_vec_named(&payload).unwrap())
                .unwrap();
            im.batch([&remote].into_iter(), None).unwrap();
            let mut conflicts = 0;
            transact_or_resolve(&im, std::slice::from_mut(&mut local), &mut conflicts).unwrap();
            assert_eq!(conflicts, 1);
            let merged = im.fetch(local.uid(), None).unwrap();
            assert_eq!(ItemMeta::of(&merged).came_from, came_from);
            let merged: NotePayload = rmp_serde::from_slice(&merged.content().unwrap()).unwrap();
            assert_eq!(merged.body, local_payload.body);
            assert_eq!(merged.crypto_key, local_payload.crypto_key);
        }
    }
}

/// A queued delete goes to the server once, and one that no pulled item has
/// confirmed yet is not sent (`claim`).
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_retiring_item_is_deleted_once_and_an_unconfirmed_one_waits() {
    let url = std::env::var("MINDSTREAM_TEST_SERVER_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:13735".into());
    let account = Account::signup_key(
        etebase::Client::new_with_format("drain-test", &url, format::SPACE_FORMAT).unwrap(),
        &etebase::User::new(
            &format!("drain-{}", uuid::Uuid::new_v4()),
            "test@example.com",
        ),
        &randombytes(32),
    )
    .unwrap();
    let cm = account.collection_manager().unwrap();
    let collection = cm
        .create(COLLECTION_TYPE_VAULT, &ItemMetadata::new(), b"")
        .unwrap();
    cm.upload(&collection, None).unwrap();
    let im = cm.item_manager(&collection).unwrap();
    let mut meta = ItemMetadata::new();
    meta.set_item_type(Some(ITEM_TYPE_NOTE));
    let make = |id: &str| {
        let bytes = rmp_serde::to_vec_named(&remote_note(id, None, None)).unwrap();
        let item = im.create(&meta, &bytes).unwrap();
        im.batch([&item].into_iter(), None).unwrap();
        item
    };
    let confirmed = make("gone");
    let unconfirmed = make("moving");

    let db = open_memory_for_tests();
    db.with_conn(|c| {
        sync_items::retiring_for_tests(
            c,
            spaces::VAULT,
            "note",
            confirmed.uid(),
            Some(confirmed.etag()),
            Some("gone"),
        );
        sync_items::retiring_for_tests(
            c,
            spaces::VAULT,
            "note",
            unconfirmed.uid(),
            None,
            Some("moving"),
        );
        Ok(())
    })
    .unwrap();
    let queued = |db: &Db| -> Vec<String> {
        db.with_conn(|c| {
            let mut stmt = c.prepare("SELECT uid FROM sync_items WHERE state = 'retiring'")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .unwrap()
    };

    drain_retiring(&db, &im, "note", None).unwrap();
    let gone = im.fetch(confirmed.uid(), None).unwrap();
    assert!(gone.is_deleted());
    assert!(!im.fetch(unconfirmed.uid(), None).unwrap().is_deleted());
    assert_eq!(queued(&db), [unconfirmed.uid().to_string()]);

    drain_retiring(&db, &im, "note", None).unwrap();
    assert_eq!(
        im.fetch(confirmed.uid(), None).unwrap().etag(),
        gone.etag(),
        "the delete is not sent again"
    );
    assert!(!im.fetch(unconfirmed.uid(), None).unwrap().is_deleted());
    assert_eq!(queued(&db), [unconfirmed.uid().to_string()]);
}

/// A note that came from another item says so in every revision's
/// metadata, and its delete for good keeps it.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_delete_for_good_says_where_the_item_came_from() {
    let url = std::env::var("MINDSTREAM_TEST_SERVER_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:13735".into());
    let account = Account::signup_key(
        etebase::Client::new_with_format("came-from-test", &url, format::SPACE_FORMAT).unwrap(),
        &etebase::User::new(
            &format!("came-from-{}", uuid::Uuid::new_v4()),
            "test@example.com",
        ),
        &randombytes(32),
    )
    .unwrap();
    let cm = account.collection_manager().unwrap();
    let collection = cm
        .create(COLLECTION_TYPE_VAULT, &ItemMetadata::new(), b"")
        .unwrap();
    cm.upload(&collection, None).unwrap();
    let im = cm.item_manager(&collection).unwrap();
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "UPDATE spaces SET collection_uid = ?1 WHERE id = 'vault'",
            params![collection.uid()],
        )?;
        c.execute(
            "INSERT INTO notes (id, title, body, position, created, modified, pushed_rev,
                                from_space, from_uid)
             VALUES ('n', 'N', 'body', 0, 1, 1, 0, 'S', 'uid_s')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let came_from = Some(Link {
        space: "S".into(),
        uid: "uid_s".into(),
    });

    push_notes(
        &db,
        &im,
        &mut SyncReport::default(),
        None,
        &Sources::default(),
        &mut room_keys::Learned::default(),
        None,
    )
    .unwrap();
    let uid: String = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT uid FROM sync_items WHERE kind = 'note' AND row_id = 'n'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    let live = im.fetch(&uid, None).unwrap();
    assert_eq!(ItemMeta::of(&live).came_from, came_from);

    db.with_conn(|c| {
        c.execute(
            "UPDATE sync_items SET state = 'retiring', deleted_at = 5 WHERE row_id = 'n'",
            [],
        )?;
        c.execute("DELETE FROM notes WHERE id = 'n'", [])?;
        Ok(())
    })
    .unwrap();
    drain_retiring(&db, &im, "note", None).unwrap();
    let gone = im.fetch(&uid, None).unwrap();
    assert!(gone.is_deleted());
    let meta = ItemMeta::of(&gone);
    assert_eq!(meta.came_from, came_from);
    assert_eq!(meta.row.as_deref(), Some("n"));
}

/// `known`, a msgpack map, as a later version of the app writes it: with
/// fields this version has never heard of.
fn from_a_later_version(known: &[u8], colour: &str) -> Vec<u8> {
    let rmpv::Value::Map(mut map) = rmpv::decode::read_value(&mut &known[..]).unwrap() else {
        panic!("not a map");
    };
    map.retain(|(key, _)| !matches!(key.as_str(), Some("colour" | "icon")));
    map.push(("colour".into(), colour.into()));
    map.push((
        "icon".into(),
        rmpv::Value::Map(vec![("glyph".into(), rmpv::Value::Binary(vec![1, 2]))]),
    ));
    let mut out = Vec::new();
    rmpv::encode::write_value(&mut out, &rmpv::Value::Map(map)).unwrap();
    out
}

/// The field `key` of the msgpack map `raw`.
fn field(raw: &[u8], key: &str) -> Option<rmpv::Value> {
    let rmpv::Value::Map(map) = rmpv::decode::read_value(&mut &raw[..]).unwrap() else {
        panic!("not a map");
    };
    map.into_iter()
        .find(|(k, _)| k.as_str() == Some(key))
        .map(|(_, v)| v)
}

/// The msgpack map `raw` with `key` set to `value`.
fn with_field(raw: &[u8], key: &str, value: rmpv::Value) -> Vec<u8> {
    let rmpv::Value::Map(mut map) = rmpv::decode::read_value(&mut &raw[..]).unwrap() else {
        panic!("not a map");
    };
    match map.iter_mut().find(|(k, _)| k.as_str() == Some(key)) {
        Some((_, v)) => *v = value,
        None => map.push((key.into(), value)),
    }
    let mut out = Vec::new();
    rmpv::encode::write_value(&mut out, &rmpv::Value::Map(map)).unwrap();
    out
}

fn round_trip<T: Serialize + serde::de::DeserializeOwned>(known: &T) {
    let later = from_a_later_version(&rmp_serde::to_vec_named(known).unwrap(), "teal");
    let read: T = rmp_serde::from_slice(&later).unwrap();
    assert_eq!(
        rmp_serde::to_vec_named(&read).unwrap(),
        later,
        "{}",
        std::any::type_name::<T>()
    );
}

#[test]
fn fields_a_later_version_adds_go_back_out_as_they_came() {
    let mut note = remote_note("n", Some("p"), Some("2026-05-03T12:00:00Z"));
    note.crypto_key = vec![1, 2, 3];
    note.yrs_state = vec![9; 4];
    note.came_from = Some(Link {
        space: "s".into(),
        uid: "u".into(),
    });
    round_trip(&note);
    round_trip(&super::fixtures::remote_folder("f", None, "F"));
    round_trip(&AssetPayload {
        id: "a".into(),
        owning_note_id: "n".into(),
        mime_type: "image/png".into(),
        bytes: vec![1, 2],
        size: 2,
        created: 1,
        modified: 2,
        unknown: Default::default(),
    });
    round_trip(&SignaturePayload {
        id: "s".into(),
        data: "{}".into(),
        created: 1,
        modified: 2,
        unknown: Default::default(),
    });
    round_trip(&ItemMeta {
        item_type: Some(ITEM_TYPE_NOTE.into()),
        mtime: Some(7),
        came_from: note.came_from.clone(),
        ..Default::default()
    });
}

#[test]
fn a_pulled_row_keeps_what_it_does_not_know_through_an_edit() {
    let db = open_memory_for_tests();
    let unknown = Unknown::from([("colour".to_string(), rmpv::Value::from("teal"))]);
    let mut folder = super::fixtures::remote_folder("f", None, "F");
    folder.unknown = unknown.clone();
    apply_folder_payload(&db, folder, "uid_f", "e1", None, true).unwrap();
    let mut note = remote_note("n", Some("f"), None);
    note.unknown = unknown.clone();
    apply_note_payload(&db, &note, "uid_n", "e1", None, true).unwrap();
    let asset = AssetPayload {
        id: "a".into(),
        owning_note_id: "n".into(),
        mime_type: "image/png".into(),
        bytes: vec![1, 2],
        size: 2,
        created: 1,
        modified: 2,
        unknown: unknown.clone(),
    };
    apply_asset_payload(&db, &asset, "uid_a", "e1", None).unwrap();
    let signature = SignaturePayload {
        id: "s".into(),
        data: "{}".into(),
        created: 1,
        modified: 2,
        unknown: unknown.clone(),
    };
    db.with_conn_mut(|c| apply_signature_payload(c, &signature, "uid_s", "e1"))
        .unwrap();

    db.with_conn(|c| {
        c.execute_batch(
            "UPDATE collections SET name = 'F2';
             UPDATE notes SET title = 'N2';
             UPDATE assets SET modified = 3;
             UPDATE signatures SET data = '{\"x\":1}';",
        )?;
        Ok(())
    })
    .unwrap();

    let folders = load_unpushed_folders(&db, None).unwrap();
    assert_eq!(
        (folders[0].name.as_str(), &folders[0].unknown),
        ("F2", &unknown)
    );
    let notes = load_unpushed_notes(&db, None).unwrap();
    assert_eq!(
        (notes[0].title.as_str(), &notes[0].unknown),
        ("N2", &unknown)
    );
    let assets = load_unpushed_assets(&db, None).unwrap();
    assert_eq!((assets[0].modified, &assets[0].unknown), (3, &unknown));
    let signatures = load_unpushed_signatures(&db).unwrap();
    assert_eq!(&signatures[0].unknown, &unknown);
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn fields_a_later_version_adds_survive_a_pull_an_edit_and_a_push() {
    use super::quarantine::{new_note, signup, sync, vault_items};
    let (account, username) = signup("later-fields");
    let first = open_memory_for_tests();
    new_note(&first, "n");
    first
        .with_conn(|c| {
            c.execute_batch(
                "INSERT INTO collections (id, name, created, modified) VALUES ('f', 'F', 1, 1);
                 INSERT INTO signatures (id, data, created, modified) VALUES ('s', '{}', 1, 1);",
            )?;
            Ok(())
        })
        .unwrap();
    sync(&first, &account, &username).unwrap();
    let im = vault_items(&first, &account);
    let uid = |kind: &str, id: &str| {
        first
            .with_conn(|c| mindstream_storage_core::sync_items::live(c, kind, id))
            .unwrap()
            .unwrap()
            .0
    };
    let uids = [uid("note", "n"), uid("folder", "f"), uid("signature", "s")];

    // A later version writes every item with fields this one does not know,
    // in its content and in its metadata.
    let later = |colour: &str| {
        let items: Vec<Item> = uids
            .iter()
            .map(|uid| {
                let mut item = im.fetch(uid, None).unwrap();
                let content = from_a_later_version(&item.content().unwrap(), colour);
                let meta = from_a_later_version(&item.meta_raw().unwrap(), colour);
                item.set_content(&content).unwrap();
                item.set_meta_raw(&meta).unwrap();
                item
            })
            .collect();
        im.batch(items.iter(), None).unwrap();
    };
    later("teal");

    // This version pulls them, changes each and sends it back.
    let second = open_memory_for_tests();
    sync(&second, &account, &username).unwrap();
    let edit = |title: &str| {
        second
            .with_conn(|c| {
                c.execute("UPDATE notes SET title = ?1", params![title])?;
                c.execute("UPDATE collections SET name = ?1", params![title])?;
                c.execute(
                    "UPDATE signatures SET data = ?1",
                    params![format!("{{\"t\":\"{title}\"}}")],
                )?;
                Ok(())
            })
            .unwrap()
    };
    edit("edited");
    sync(&second, &account, &username).unwrap();
    let on_server = |uid: &str| {
        let item = im.fetch(uid, None).unwrap();
        (item.content().unwrap(), item.meta_raw().unwrap())
    };
    for uid in &uids {
        let (content, meta) = on_server(uid);
        for raw in [&content, &meta] {
            assert_eq!(field(raw, "colour"), Some("teal".into()), "{uid}");
            assert!(field(raw, "icon").is_some(), "{uid}");
        }
    }
    let (note, meta) = on_server(&uids[0]);
    assert_eq!(field(&note, "title"), Some("edited".into()));
    assert_eq!(field(&meta, "name"), Some("edited".into()));

    // Both change them again. The pull merges the later version's fields
    // into the edited rows, and the push keeps both.
    later("red");
    edit("again");
    sync(&second, &account, &username).unwrap();
    for uid in &uids {
        let (content, meta) = on_server(uid);
        assert_eq!(field(&content, "colour"), Some("red".into()), "{uid}");
        assert_eq!(field(&meta, "colour"), Some("red".into()), "{uid}");
    }
    let (folder, _) = on_server(&uids[1]);
    assert_eq!(field(&folder, "name"), Some("again".into()));

    // A push that meets a revision it has not seen is merged onto it: this
    // version's edit, the later version's fields.
    let mut stale: Vec<Item> = uids
        .iter()
        .map(|uid| {
            let mut item = im.fetch(uid, None).unwrap();
            let content = with_field(&item.content().unwrap(), "position", 9.into());
            item.set_content(&content).unwrap();
            item
        })
        .collect();
    later("blue");
    let mut conflicts = 0;
    transact_or_resolve(&im, &mut stale, &mut conflicts).unwrap();
    assert_eq!(conflicts, 1);
    for uid in &uids {
        let (content, meta) = on_server(uid);
        assert_eq!(field(&content, "colour"), Some("blue".into()), "{uid}");
        assert_eq!(field(&meta, "colour"), Some("blue".into()), "{uid}");
    }
    let (folder, _) = on_server(&uids[1]);
    assert_eq!(field(&folder, "position"), Some(9.into()));

    // A delete keeps them too.
    second
        .with_conn(|c| mindstream_storage_core::notes::purge(c, "n"))
        .unwrap();
    sync(&second, &account, &username).unwrap();
    let gone = im.fetch(&uids[0], None).unwrap();
    assert!(gone.is_deleted());
    assert_eq!(
        field(&gone.meta_raw().unwrap(), "colour"),
        Some("blue".into())
    );
}

/// Another device put a revision up after this device's pull. This push
/// builds on that revision, which it never merged, and must not drop it.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_push_keeps_a_revision_put_up_after_the_pull() {
    let url = std::env::var("MINDSTREAM_TEST_SERVER_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:13735".into());
    let account = Account::signup_key(
        etebase::Client::new_with_format("unseen-test", &url, format::SPACE_FORMAT).unwrap(),
        &etebase::User::new(
            &format!("unseen-{}", uuid::Uuid::new_v4()),
            "test@example.com",
        ),
        &randombytes(32),
    )
    .unwrap();
    let cm = account.collection_manager().unwrap();
    let collection = cm
        .create(COLLECTION_TYPE_VAULT, &ItemMetadata::new(), b"")
        .unwrap();
    cm.upload(&collection, None).unwrap();
    let im = cm.item_manager(&collection).unwrap();
    let mut meta = ItemMetadata::new();
    meta.set_item_type(Some(ITEM_TYPE_NOTE));

    let base = yrs_doc::editor_state_for_tests("BASE");
    let mut payload = remote_note("n", None, None);
    payload.crypto_key = vec![1; 32];
    payload.yrs_state = base.clone();
    payload.body = "BASE".into();
    let mut item = im
        .create(&meta, &rmp_serde::to_vec_named(&payload).unwrap())
        .unwrap();
    let mut plain_payload = remote_note("plain", None, None);
    plain_payload.crypto_key = vec![1; 32];
    plain_payload.body = "PLAIN".into();
    let mut plain = im
        .create(&meta, &rmp_serde::to_vec_named(&plain_payload).unwrap())
        .unwrap();
    im.batch([&item, &plain].into_iter(), None).unwrap();

    // This device pulled those revisions, then edited the notes.
    let db = open_memory_for_tests();
    let here = yrs_doc::append_editor_block_for_tests(&base, 501, "HERE", None);
    let data = |key: &str| {
        yrs_doc::write_plugin_data(&[], "com.example.p", &[(key.into(), Some("1".into()))]).unwrap()
    };
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO notes (id, title, body, position, created, modified, yrs_state, pushed_rev,
                                plugin_data_state)
             VALUES ('n', 'N', 'BASE\n\nHERE', 0, 1, 1, ?1, 0, ?2)",
            params![here, data("here")],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            conn,
            "notes",
            "n",
            item.uid(),
            item.etag(),
        );
        conn.execute(
            "INSERT INTO notes (id, title, body, position, created, modified, pushed_rev)
             VALUES ('plain', 'P', 'PLAIN HERE', 0, 1, 1, 0)",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            conn,
            "notes",
            "plain",
            plain.uid(),
            plain.etag(),
        );
        Ok(())
    })
    .unwrap();

    // Another device puts its edits up before this device pushes.
    payload.yrs_state = yrs_doc::append_editor_block_for_tests(&base, 502, "THERE", None);
    payload.body = "BASE\n\nTHERE".into();
    payload.plugin_data_state = data("there");
    // A later version wrote it, with a field this one does not know.
    item.set_content(&from_a_later_version(
        &rmp_serde::to_vec_named(&payload).unwrap(),
        "blue",
    ))
    .unwrap();
    plain_payload.body = "PLAIN THERE".into();
    plain
        .set_content(&rmp_serde::to_vec_named(&plain_payload).unwrap())
        .unwrap();
    im.batch([&item, &plain].into_iter(), None).unwrap();

    let mut report = SyncReport::default();
    let mut learned = room_keys::Learned::default();
    push_notes(
        &db,
        &im,
        &mut report,
        None,
        &Sources::default(),
        &mut learned,
        None,
    )
    .unwrap();
    assert_eq!(report.notes_pushed, 2);
    let pushed = im.fetch(item.uid(), None).unwrap().content().unwrap();
    assert_eq!(field(&pushed, "colour"), Some("blue".into()));
    let pushed: NotePayload = rmp_serde::from_slice(&pushed).unwrap();
    let text = yrs_doc::live_strings(&pushed.yrs_state);
    assert!(text.contains("HERE") && text.contains("THERE"), "{text}");
    let keys: Vec<_> = yrs_doc::plugin_data(&pushed.plugin_data_state, "com.example.p")
        .into_keys()
        .collect();
    assert_eq!(keys, ["here", "there"]);

    // A note saved only as its body still has no editor state.
    let plain = im.fetch(plain.uid(), None).unwrap();
    let plain: NotePayload = rmp_serde::from_slice(&plain.content().unwrap()).unwrap();
    assert!(plain.yrs_state.is_empty());
    assert_eq!(plain.body, "PLAIN HERE");

    // The row did not take the other edit in when it went up. The next
    // pull brings it, though this device put that revision up itself.
    let seal = room_keys::Seal::from_session_secret(&[7; 32]).unwrap();
    room_keys::keep(&db, Some(&seal), learned).unwrap();
    let vault = SpacePull {
        scope: None,
        preserve_local_edits: true,
        root: None,
        seal: Some(&seal),
    };
    pull::pull_space(&db, &im, &vault, &mut SyncDelta::default()).unwrap();
    let state: Vec<u8> = db
        .with_conn(|c| {
            Ok(
                c.query_row("SELECT yrs_state FROM notes WHERE id = 'n'", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    let text = yrs_doc::live_strings(&state);
    assert!(text.contains("HERE") && text.contains("THERE"), "{text}");
}

/// The uid of the item the row `id` of `kind` is.
fn live_uid(db: &Db, kind: &str, id: &str) -> String {
    db.with_conn(|c| mindstream_storage_core::sync_items::live(c, kind, id))
        .unwrap()
        .unwrap()
        .0
}

/// Put `uid` up again as a later version of the app writes it, with a
/// field this one does not know, and with `change` made to its payload.
fn rewrite_as_later_version(im: &ItemManager, uid: &str, change: impl Fn(&[u8]) -> Vec<u8>) {
    let mut item = im.fetch(uid, None).unwrap();
    let content = from_a_later_version(&change(&item.content().unwrap()), "blue");
    item.set_content(&content).unwrap();
    im.batch([&item].into_iter(), None).unwrap();
}

/// Another device moved a folder after this device's pull, and a later
/// version wrote it. This device's rename goes up onto that revision as a
/// pull of it would have left the row: the later move stands, and so do the
/// fields this version does not know.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_push_keeps_a_move_put_up_after_the_pull() {
    use super::quarantine::{signup, sync, vault_items};
    use mindstream_storage_core::collections::{update, UpdateCollection};
    let (account, username) = signup("unseen-folder");
    let here = open_memory_for_tests();
    here.with_conn(|c| {
        c.execute_batch(
            "INSERT INTO collections (id, name, created, modified) VALUES ('a', 'A', 1, 1);
             INSERT INTO collections (id, name, created, modified) VALUES ('b', 'B', 1, 1);
             INSERT INTO collections (id, parent_collection_id, name, created, modified)
                 VALUES ('f', 'a', 'F', 1, 1);
             INSERT INTO collections (id, parent_collection_id, name, created, modified)
                 VALUES ('g', 'a', 'G', 1, 1);",
        )?;
        Ok(())
    })
    .unwrap();
    sync(&here, &account, &username).unwrap();
    let there = open_memory_for_tests();
    sync(&there, &account, &username).unwrap();
    let change = |db: &Db, id: &str, name: Option<&str>, parent: Option<&str>| {
        db.with_conn(|c| {
            update(
                c,
                UpdateCollection {
                    id: id.into(),
                    name: name.map(str::to_string),
                    parent_collection_id: parent.map(|p| Some(p.to_string())),
                    position: None,
                },
            )?;
            Ok(())
        })
        .unwrap();
    };

    // This device renames the folders. Before it pushes, the other moves
    // them, one into a folder it makes, and a later version writes the
    // first.
    change(&here, "f", Some("F here"), None);
    change(&here, "g", Some("G here"), None);
    change(&there, "f", None, Some("b"));
    there
        .with_conn(|c| {
            c.execute(
                "INSERT INTO collections (id, name, created, modified) VALUES ('c', 'C', 1, 1)",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    change(&there, "g", None, Some("c"));
    sync(&there, &account, &username).unwrap();
    let im = vault_items(&here, &account);
    let uid = live_uid(&here, "folder", "f");
    rewrite_as_later_version(&im, &uid, |content| content.to_vec());

    let mut report = SyncReport::default();
    push_folders(&here, &im, &mut report, None, &Sources::default()).unwrap();
    assert_eq!(report.folders_pushed, 1);
    let pushed = im.fetch(&uid, None).unwrap().content().unwrap();
    assert_eq!(field(&pushed, "colour"), Some("blue".into()));
    let pushed: FolderPayload = rmp_serde::from_slice(&pushed).unwrap();
    assert_eq!(
        (pushed.name.as_str(), pushed.parent_folder_id.as_deref()),
        ("F here", Some("b"))
    );
    let parent: Option<String> = here
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT parent_collection_id FROM collections WHERE id = 'f'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(parent.as_deref(), Some("b"));

    // The folder it moved the other into is not here yet. That one waits
    // for the next pull, which brings both.
    let g = live_uid(&here, "folder", "g");
    let on_server = |uid: &str| -> FolderPayload {
        rmp_serde::from_slice(&im.fetch(uid, None).unwrap().content().unwrap()).unwrap()
    };
    assert_eq!(on_server(&g).parent_folder_id.as_deref(), Some("c"));
    sync(&here, &account, &username).unwrap();
    let g = on_server(&g);
    assert_eq!(
        (g.name.as_str(), g.parent_folder_id.as_deref()),
        ("G here", Some("c"))
    );
}

/// Three notes this device and another both had. The other moves one into a
/// folder, trashes one and renames one; this device edits the text of all
/// three. What a pull here would leave of the other's changes, see
/// docs/internal/limitations.md: the later move places the row and brings
/// its trash state, while an unsent body edit keeps the local name.
fn notes_changed_on_both(name: &str) -> (Account, String, Db, Db) {
    use super::quarantine::{new_note, signup, sync};
    let (account, username) = signup(name);
    let here = open_memory_for_tests();
    for id in ["moved", "trashed", "renamed"] {
        new_note(&here, id);
    }
    here.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, name, created, modified) VALUES ('b', 'B', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    sync(&here, &account, &username).unwrap();
    let there = open_memory_for_tests();
    sync(&there, &account, &username).unwrap();
    let update =
        |db: &Db, id: &str, title: Option<&str>, body: Option<&str>, parent: Option<&str>| {
            db.with_conn_mut(|c| {
                mindstream_storage_core::notes::update(
                    c,
                    mindstream_storage_core::notes::UpdateNote {
                        id: id.into(),
                        title: title.map(str::to_string),
                        body: body.map(str::to_string),
                        parent_collection_id: parent.map(|p| Some(p.to_string())),
                        position: None,
                        tags: None,
                        yrs_state: None,
                        base_revision: None,
                    },
                )
            })
            .unwrap();
        };
    for id in ["moved", "trashed", "renamed"] {
        update(&here, id, None, Some("edited here"), None);
    }
    update(&there, "moved", None, None, Some("b"));
    there
        .with_conn(|c| mindstream_storage_core::notes::trash(c, "trashed"))
        .unwrap();
    update(&there, "renamed", Some("renamed there"), None, None);
    (account, username, here, there)
}

/// What the server holds of the notes from [`notes_changed_on_both`]: the
/// moved note's folder, whether the trashed one is in the trash, the
/// renamed one's name, and each body.
fn notes_on_server(im: &ItemManager, here: &Db) -> (Option<String>, bool, String, [String; 3]) {
    let payload = |id: &str| -> NotePayload {
        let uid = live_uid(here, "note", id);
        rmp_serde::from_slice(&im.fetch(&uid, None).unwrap().content().unwrap()).unwrap()
    };
    let (moved, trashed, renamed) = (payload("moved"), payload("trashed"), payload("renamed"));
    (
        moved.parent_folder_id,
        trashed.trashed_at.is_some(),
        renamed.title,
        [moved.body, trashed.body, renamed.body],
    )
}

/// sync-3#13: the push takes in a note revision put up after this device's
/// pull (`unseen` in `push_notes`) as a pull would. Known failure: it merges
/// the text and sends this device's folder and trash state, so the other
/// device's move and trash are undone on the server.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_push_keeps_a_move_put_up_after_the_pull() {
    use super::quarantine::{sync, vault_items};
    let (account, username, here, there) = notes_changed_on_both("unseen-note-move");
    sync(&there, &account, &username).unwrap();
    let im = vault_items(&here, &account);
    let (folder, in_trash, name, _) = notes_on_server(&im, &here);
    assert_eq!(
        (folder.as_deref(), in_trash, name.as_str()),
        (Some("b"), true, "renamed there")
    );

    let mut report = SyncReport::default();
    push_notes(
        &here,
        &im,
        &mut report,
        None,
        &Sources::default(),
        &mut room_keys::Learned::default(),
        None,
    )
    .unwrap();
    assert_eq!((report.notes_pushed, report.conflicts_resolved), (3, 3));
    let (folder, in_trash, name, bodies) = notes_on_server(&im, &here);
    assert_eq!(
        bodies,
        ["edited here", "edited here", "edited here"].map(String::from)
    );
    assert_eq!(name, "renamed", "an unsent body edit keeps the local name");
    assert_eq!(
        (folder.as_deref(), in_trash),
        (Some("b"), true),
        "the other device's later move and trash stand"
    );
}

/// The device that moved and trashed the notes takes the push of
/// [`a_note_push_keeps_a_move_put_up_after_the_pull`] in on its next sync:
/// what it lost there, it loses here too.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_push_over_an_unseen_move_undoes_it_on_the_moving_device() {
    use super::quarantine::{sync, vault_items};
    let (account, username, here, there) = notes_changed_on_both("unseen-note-move-back");
    sync(&there, &account, &username).unwrap();
    let im = vault_items(&here, &account);
    push_notes(
        &here,
        &im,
        &mut SyncReport::default(),
        None,
        &Sources::default(),
        &mut room_keys::Learned::default(),
        None,
    )
    .unwrap();
    sync(&there, &account, &username).unwrap();
    let row = |id: &str| -> (Option<String>, bool, String) {
        there
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT parent_collection_id, trashed_at IS NOT NULL, title FROM notes
                     WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .unwrap()
    };
    assert_eq!(row("renamed").2, "renamed");
    assert_eq!(
        (row("moved").0.as_deref(), row("trashed").1),
        (Some("b"), true),
        "the move and trash made here stand"
    );
}

/// Control for the tests above: the same notes taken in by a pull before
/// the push keep the other device's move and trash, and the local name.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_pull_before_the_push_keeps_a_move_and_the_local_name() {
    use super::quarantine::{sync, vault_items};
    let (account, username, here, there) = notes_changed_on_both("pulled-note-move");
    sync(&there, &account, &username).unwrap();
    sync(&here, &account, &username).unwrap();
    let im = vault_items(&here, &account);
    let (folder, in_trash, name, bodies) = notes_on_server(&im, &here);
    assert_eq!(
        bodies,
        ["edited here", "edited here", "edited here"].map(String::from)
    );
    assert_eq!(
        (folder.as_deref(), in_trash, name.as_str()),
        (Some("b"), true, "renamed")
    );
}

/// sync-3#13 on the transaction's retry: the revision went up after the
/// push fetched the note, the transaction fails with a conflict and
/// `transact_or_resolve` merges onto the server's revision. Known failure,
/// as in [`a_note_push_keeps_a_move_put_up_after_the_pull`].
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_push_retried_after_a_conflict_keeps_a_later_move() {
    use super::quarantine::{sync, vault_items};
    let (account, username, here, there) = notes_changed_on_both("conflict-note-move");
    let im = vault_items(&here, &account);
    // What this device's push fetched and built, before the other device's
    // revisions went up: the pulled revision with this device's text.
    let mut stale: Vec<Item> = ["moved", "trashed", "renamed"]
        .iter()
        .map(|id| {
            let mut item = im.fetch(&live_uid(&here, "note", id), None).unwrap();
            let content = with_field(&item.content().unwrap(), "body", "edited here".into());
            item.set_content(&content).unwrap();
            item
        })
        .collect();
    sync(&there, &account, &username).unwrap();
    let (folder, in_trash, name, _) = notes_on_server(&im, &here);
    assert_eq!(
        (folder.as_deref(), in_trash, name.as_str()),
        (Some("b"), true, "renamed there")
    );

    let mut conflicts = 0;
    transact_or_resolve(&im, &mut stale, &mut conflicts).unwrap();
    assert_eq!(conflicts, 1);
    let (folder, in_trash, name, bodies) = notes_on_server(&im, &here);
    assert_eq!(
        bodies,
        ["edited here", "edited here", "edited here"].map(String::from)
    );
    assert_eq!(name, "renamed", "an unsent body edit keeps the local name");
    assert_eq!(
        (folder.as_deref(), in_trash),
        (Some("b"), true),
        "the other device's later move and trash stand"
    );
}

/// sync-3#5: a folder renamed here goes up in a transaction that fails
/// because another device moved the folder after this push fetched it. The
/// retry rides the server's etag with this device's payload. A pull would
/// let the later move place the folder.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_push_retried_after_a_conflict_keeps_a_later_move() {
    use super::quarantine::{signup, sync, vault_items};
    use mindstream_storage_core::collections::{update, UpdateCollection};
    let (account, username) = signup("conflict-folder-move");
    let here = open_memory_for_tests();
    here.with_conn(|c| {
        c.execute_batch(
            "INSERT INTO collections (id, name, created, modified) VALUES ('b', 'B', 1, 1);
             INSERT INTO collections (id, name, created, modified) VALUES ('f', 'F', 1, 1);",
        )?;
        Ok(())
    })
    .unwrap();
    sync(&here, &account, &username).unwrap();
    let there = open_memory_for_tests();
    sync(&there, &account, &username).unwrap();
    let im = vault_items(&here, &account);
    let uid = live_uid(&here, "folder", "f");
    let mut stale = vec![im.fetch(&uid, None).unwrap()];
    let content = with_field(&stale[0].content().unwrap(), "name", "F here".into());
    stale[0].set_content(&content).unwrap();
    there
        .with_conn(|c| {
            update(
                c,
                UpdateCollection {
                    id: "f".into(),
                    name: None,
                    parent_collection_id: Some(Some("b".into())),
                    position: None,
                },
            )?;
            Ok(())
        })
        .unwrap();
    sync(&there, &account, &username).unwrap();

    let mut conflicts = 0;
    transact_or_resolve(&im, &mut stale, &mut conflicts).unwrap();
    assert_eq!(conflicts, 1);
    let pushed: FolderPayload =
        rmp_serde::from_slice(&im.fetch(&uid, None).unwrap().content().unwrap()).unwrap();
    assert_eq!(
        (pushed.name.as_str(), pushed.parent_folder_id.as_deref()),
        ("F here", Some("b"))
    );
}

/// An attachment and a signature changed here and, after this device's
/// pull, by a later version on another device. A pull of that revision
/// takes it whole, so the push leaves it standing.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_attachment_or_signature_push_keeps_a_revision_put_up_after_the_pull() {
    use super::quarantine::{new_note, signup, sync, vault_items};
    let (account, username) = signup("unseen-asset");
    let here = open_memory_for_tests();
    new_note(&here, "n");
    here.with_conn(|c| {
        c.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                                 content_hash)
             VALUES ('a', 'n', 'image/png', x'00', 1, 1, 1, ?1)",
            params![crate::assets::content_hash(&[0])],
        )?;
        c.execute(
            "INSERT INTO signatures (id, data, created, modified)
             VALUES ('s', '{}', 1, 1), ('t', '{}', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    sync(&here, &account, &username).unwrap();

    here.with_conn(|c| {
        c.execute_batch(
            "UPDATE assets SET modified = 3;
             UPDATE signatures SET data = '{\"here\":1}', modified = 3;",
        )?;
        Ok(())
    })
    .unwrap();
    let im = vault_items(&here, &account);
    let uids = [
        live_uid(&here, "asset", "a"),
        live_uid(&here, "signature", "s"),
    ];
    rewrite_as_later_version(&im, &uids[0], |content| {
        with_field(content, "modified", 1_800_000_000_000_i64.into())
    });
    rewrite_as_later_version(&im, &uids[1], |content| {
        with_field(content, "data", "{\"there\":1}".into())
    });
    // The other device deleted the second signature.
    let deleted = live_uid(&here, "signature", "t");
    let mut item = im.fetch(&deleted, None).unwrap();
    item.delete().unwrap();
    im.batch([&item].into_iter(), None).unwrap();

    let mut report = SyncReport::default();
    let mut pulled = Vec::new();
    push_assets(&here, &im, &mut report, None, &mut pulled).unwrap();
    push_signatures(&here, &im, &mut report).unwrap();
    assert_eq!((report.assets_pushed, report.signatures_pushed), (0, 0));
    assert_eq!(pulled, ["a"]);
    for uid in &uids {
        let content = im.fetch(uid, None).unwrap().content().unwrap();
        assert_eq!(field(&content, "colour"), Some("blue".into()), "{uid}");
    }
    assert!(im.fetch(&deleted, None).unwrap().is_deleted());
    let (modified, data, unsent): (i64, String, bool) = here
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT a.modified, s.data,
                        a.rev > a.pushed_rev OR s.rev > s.pushed_rev
                   FROM assets a, signatures s WHERE s.id = 's'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap();
    assert_eq!(
        (modified, data.as_str(), unsent),
        (1_800_000_000_000, "{\"there\":1}", false)
    );
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_pull_downloads_nothing_this_device_already_holds() {
    use super::quarantine::{new_note, signup};
    let (account, username) = signup("own-push");
    let seal = room_keys::Seal::from_session_secret(&[9; 32]).unwrap();
    // As `run_session` does, room keys included.
    let sync = |db: &Db, account: &Account, username: &str| -> Result<(), String> {
        let mut delta = run(db, account, Some(username), Some(&seal)).map_err(|e| match e {
            RunError::Unreachable(detail) => detail,
            RunError::Failed(err) => err.to_string(),
        })?;
        room_keys::keep(db, Some(&seal), std::mem::take(&mut delta.room_keys)).unwrap();
        Ok(())
    };
    let first = open_memory_for_tests();
    // More than one page of changes, and one that fits a page.
    for count in [520, 2] {
        for i in 0..count {
            new_note(&first, &format!("n{count}-{i}"));
        }
        first
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created,
                         modified, content_hash, pushed_rev)
                     VALUES (?1, ?2, 'image/png', x'0102', 2, 1, 1, 'h', 0)",
                    params![format!("pic{count}"), format!("n{count}-0")],
                )?;
                c.execute(
                    "INSERT INTO collections (id, name, position, created, modified, pushed_rev)
                     VALUES (?1, ?1, 0, 1, 1, 0)",
                    params![format!("f{count}")],
                )?;
                Ok(())
            })
            .unwrap();
        sync(&first, &account, &username).unwrap();
        tests::take_content_pulled();
        sync(&first, &account, &username).unwrap();
        assert_eq!(
            tests::take_content_pulled(),
            0,
            "the pull after a push of {count} notes downloaded what it sent"
        );
    }

    // A note whose room key is gone, as after signing out and in again,
    // comes again for its key.
    new_note(&first, "keyless");
    sync(&first, &account, &username).unwrap();
    first
        .with_conn(|c| {
            c.execute("DELETE FROM room_keys WHERE note_id = 'keyless'", [])?;
            Ok(())
        })
        .unwrap();
    tests::take_content_pulled();
    sync(&first, &account, &username).unwrap();
    assert_eq!(tests::take_content_pulled(), 1);
    let kept: bool = first
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM room_keys WHERE note_id = 'keyless')",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(kept);

    // What another device changes still comes, and only that.
    let second = open_memory_for_tests();
    sync(&second, &account, &username).unwrap();
    second
        .with_conn(|c| {
            c.execute("UPDATE notes SET title = 'edited' WHERE id = 'n2-1'", [])?;
            Ok(())
        })
        .unwrap();
    sync(&second, &account, &username).unwrap();
    tests::take_content_pulled();
    sync(&first, &account, &username).unwrap();
    assert_eq!(tests::take_content_pulled(), 1);
    let title: String = first
        .with_conn(|c| {
            Ok(
                c.query_row("SELECT title FROM notes WHERE id = 'n2-1'", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(title, "edited");

    // A note put into a folder that another device then deletes, not
    // knowing the note: the delete takes the row here, and the pull
    // brings the note back.
    new_note(&first, "in-f");
    first
        .with_conn(|c| {
            c.execute(
                "INSERT INTO collections (id, name, position, created, modified, pushed_rev)
                 VALUES ('f', 'F', 0, 1, 1, 0)",
                [],
            )?;
            c.execute(
                "INSERT INTO collections (id, parent_collection_id, name, position, created,
                     modified, pushed_rev)
                 VALUES ('sub', 'f', 'Sub', 0, 1, 1, 0)",
                [],
            )?;
            c.execute(
                "UPDATE notes SET parent_collection_id = 'f' WHERE id = 'in-f'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    sync(&first, &account, &username).unwrap();
    let im = super::quarantine::vault_items(&first, &account);
    let mut folder = im.fetch(&live_uid(&first, "folder", "f"), None).unwrap();
    folder.delete().unwrap();
    im.batch([&folder].into_iter(), None).unwrap();
    sync(&first, &account, &username).unwrap();
    let kept: (i64, i64) = first
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT COUNT(*) FROM notes WHERE id = 'in-f'),
                        (SELECT COUNT(*) FROM collections WHERE id = 'sub')",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(
        kept,
        (1, 1),
        "a note or folder went with a folder it was never in on the server's side"
    );
}

/// A device shares a folder of its vault: each row in it moves, as a delete
/// in the vault and a new item in the share. The next pull lists the
/// device's own deletes again and counts none of them, and another device
/// counts each row that moved once.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_pull_counts_a_moved_row_once_and_its_own_deletes_not_at_all() {
    use super::quarantine::{move_note, new_note, signup};
    use crate::sharing::{ShareManifest, COLLECTION_TYPE_SHARED};
    let (account, username) = signup("pull-counts");
    let seal = room_keys::Seal::from_session_secret(&[9; 32]).unwrap();
    let sync = |db: &Db| {
        let Ok(mut delta) = run(db, &account, Some(&username), Some(&seal)) else {
            panic!("sync failed");
        };
        room_keys::keep(db, Some(&seal), std::mem::take(&mut delta.room_keys)).unwrap();
        (delta.report.notes_pulled, delta.report.folders_pulled)
    };
    let first = open_memory_for_tests();
    first
        .with_conn(|c| {
            c.execute(
                "INSERT INTO collections (id, name, position, created, modified, pushed_rev)
                 VALUES ('f', 'F', 0, 1, 1, 0)",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    for id in ["n1", "n2"] {
        new_note(&first, id);
        move_note(&first, id, Some("f"));
    }
    sync(&first);
    sync(&first);
    let second = open_memory_for_tests();
    sync(&second);
    assert_eq!(sync(&second), (0, 0));

    let cm = account.collection_manager().unwrap();
    let manifest = ShareManifest {
        root_folder_id: "f".into(),
    };
    let space = cm
        .create(
            COLLECTION_TYPE_SHARED,
            &ItemMetadata::new(),
            &serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
    cm.upload(&space, None).unwrap();
    first
        .with_conn(|c| {
            spaces::share_for_tests(c, space.uid(), Some("admin"), Some(&username), true)?;
            crate::sharing::rehome_folder_subtree(c, "f", Some(space.uid()))?;
            c.execute("UPDATE collections SET anchor = 1 WHERE id = 'f'", [])?;
            Ok(())
        })
        .unwrap();
    sync(&first);
    assert_eq!(sync(&first), (0, 0), "the sharing device");
    assert_eq!(sync(&second), (2, 1), "the other device");

    // A delete for good still counts where it takes a row.
    first
        .with_conn(|c| mindstream_storage_core::notes::purge(c, "n2"))
        .unwrap();
    sync(&first);
    assert_eq!(sync(&first), (0, 0), "the deleting device");
    assert_eq!(sync(&second), (1, 0), "the other device");

    // So does one that takes a folder and the notes in it.
    first
        .with_conn_mut(|c| {
            mindstream_storage_core::tree_batch::purge_many_items(
                c,
                vec![mindstream_storage_core::tree_batch::TreeItemRef::Folder { id: "f".into() }],
            )
        })
        .unwrap();
    sync(&first);
    assert_eq!(sync(&first), (0, 0), "the deleting device");
    assert_eq!(sync(&second), (1, 1), "the other device");
}

/// Another device deleted a note and, before it, the note's attachment. The
/// note goes first here too, or the attachment's delete finds a note that
/// still shows it and keeps it to send again.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_pull_deletes_a_note_before_its_attachments() {
    use super::quarantine::{new_note, signup, sync, vault_items};
    let (account, username) = signup("delete-order");
    let db = open_memory_for_tests();
    new_note(&db, "pictured");
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET body = '![](asset:mindstream/pic)' WHERE id = 'pictured'",
            [],
        )?;
        c.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                 content_hash, pushed_rev)
             VALUES ('pic', 'pictured', 'image/png', x'0102', 2, 1, 1, 'h', 0)",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    sync(&db, &account, &username).unwrap();
    sync(&db, &account, &username).unwrap();

    let im = vault_items(&db, &account);
    for (kind, id) in [("asset", "pic"), ("note", "pictured")] {
        let mut item = im.fetch(&live_uid(&db, kind, id), None).unwrap();
        item.delete().unwrap();
        im.batch([&item].into_iter(), None).unwrap();
    }
    sync(&db, &account, &username).unwrap();
    let left: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT COUNT(*) FROM notes WHERE id = 'pictured')
                      + (SELECT COUNT(*) FROM assets WHERE id = 'pic')",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(left, 0);
}

/// Another device moved a subfolder out of a folder and then deleted the
/// folder. The move is applied first here too, or the delete takes the
/// subfolder's notes along, and nothing brings them back.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_pull_moves_a_subfolder_out_before_its_old_parent_goes() {
    use super::quarantine::{new_note, signup, sync, vault_items};
    let (account, username) = signup("move-then-delete");
    let db = open_memory_for_tests();
    new_note(&db, "kept");
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created,
                 modified, pushed_rev)
             VALUES ('p', NULL, 'P', 0, 1, 1, 0), ('s', 'p', 'S', 0, 1, 1, 0)",
            [],
        )?;
        c.execute(
            "UPDATE notes SET parent_collection_id = 's' WHERE id = 'kept'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    sync(&db, &account, &username).unwrap();
    sync(&db, &account, &username).unwrap();

    let im = vault_items(&db, &account);
    let mut sub = im.fetch(&live_uid(&db, "folder", "s"), None).unwrap();
    let mut payload: FolderPayload = rmp_serde::from_slice(&sub.content().unwrap()).unwrap();
    payload.parent_folder_id = None;
    payload.modified = 2;
    sub.set_content(&rmp_serde::to_vec_named(&payload).unwrap())
        .unwrap();
    im.batch([&sub].into_iter(), None).unwrap();
    let mut parent = im.fetch(&live_uid(&db, "folder", "p"), None).unwrap();
    parent.delete().unwrap();
    im.batch([&parent].into_iter(), None).unwrap();

    sync(&db, &account, &username).unwrap();
    let kept: (Option<String>, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT parent_collection_id FROM collections WHERE id = 's'),
                        (SELECT COUNT(*) FROM notes WHERE id = 'kept' AND parent_collection_id = 's')",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(kept, (None, 1));
}
