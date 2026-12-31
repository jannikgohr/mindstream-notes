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

/// A tag added between reading a note and reading its tags made the push
/// derive an insertion of its own for a tag that has one. Removing the tag
/// later then left the other insertion, and the tag came back.
#[test]
fn a_note_is_read_together_with_its_tags() {
    let db = open_memory_for_tests();
    super::quarantine::new_note(&db, "n");
    mindstream_storage_core::db::cut_in::after(1, |c| {
        retag(c, "n", &["late"]);
    });
    let read = load_unpushed_notes(&db, None).unwrap().pop().unwrap();
    assert!(read.tags.is_empty());
    assert_eq!(read.tags_state, tags_crdt::init(&[]));

    let next = load_unpushed_notes(&db, None).unwrap().pop().unwrap();
    assert_eq!(next.tags, ["late"]);
    assert!(next.rev > read.rev);
}

fn retag(c: &mut Connection, id: &str, tags: &[&str]) {
    mindstream_storage_core::notes::update(
        c,
        mindstream_storage_core::notes::UpdateNote {
            id: id.into(),
            title: None,
            body: None,
            parent_collection_id: None,
            position: None,
            tags: Some(tags.iter().map(|tag| tag.to_string()).collect()),
            yrs_state: None,
            base_revision: None,
            payload_schema: None,
        },
    )
    .unwrap();
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn push_preserves_keys_with_a_current_stale_missing_or_unreadable_cache() {
    let url = std::env::var("MINDSTREAM_TEST_SERVER_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:13735".into());
    let username = format!("push-{}", uuid::Uuid::new_v4());
    let account = Account::signup_key(
        crate::server::client_for(&url, "push-cache-test").unwrap(),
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

        let mut delta = SyncDelta {
            room_keys: learned,
            ..SyncDelta::default()
        };
        let seal = if mode == "unreadable" {
            &wrong_seal
        } else {
            &seal
        };
        push_notes(&db, &im, &mut delta, None, &Sources::default(), Some(seal)).unwrap();
        assert_eq!(delta.report.notes_pushed, 1, "{mode}");
        let pushed = im.fetch(item.uid(), None).unwrap();
        let actual: NotePayload = rmp_serde::from_slice(&pushed.content().unwrap()).unwrap();
        assert_eq!(actual.crypto_key, payload.crypto_key, "{mode}");
        assert_eq!(actual.body, "new body", "{mode}");
        let kept =
            db.with_conn(|c| room_keys::load_revision(c, seal, mode, pushed.uid(), pushed.etag()));
        assert_eq!(kept.unwrap(), Some(payload.crypto_key.clone()), "{mode}");
        if mode == "current" {
            // A writer changes the item between this push's fetch and its
            // transaction. The push takes that revision in and goes up
            // again, with this device's edit and the room key.
            db.with_conn(|c| {
                c.execute(
                    "UPDATE notes SET body = 'local conflict edit', rev = rev + 1 WHERE id = ?1",
                    params![mode],
                )?;
                Ok(())
            })
            .unwrap();
            let mut remote = pushed;
            remote
                .set_content(&rmp_serde::to_vec_named(&payload).unwrap())
                .unwrap();
            let collection = cm.fetch(collection.uid(), None).unwrap();
            let other = cm.item_manager(&collection).unwrap();
            before_next_commit(move || other.batch([&remote].into_iter(), None).unwrap());
            let mut delta = SyncDelta::default();
            push_notes(&db, &im, &mut delta, None, &Sources::default(), Some(seal)).unwrap();
            assert_eq!(delta.report.conflicts_resolved, 1);
            let merged = im.fetch(item.uid(), None).unwrap();
            let merged: NotePayload = rmp_serde::from_slice(&merged.content().unwrap()).unwrap();
            assert_eq!(merged.body, "local conflict edit");
            assert_eq!(merged.crypto_key, payload.crypto_key);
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

    drain_retiring(&db, &im, "note", None, &mut Room::default()).unwrap();
    let gone = im.fetch(confirmed.uid(), None).unwrap();
    assert!(gone.is_deleted());
    assert!(!im.fetch(unconfirmed.uid(), None).unwrap().is_deleted());
    assert_eq!(queued(&db), [unconfirmed.uid().to_string()]);

    drain_retiring(&db, &im, "note", None, &mut Room::default()).unwrap();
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
        &mut SyncDelta::default(),
        None,
        &Sources::default(),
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
    drain_retiring(&db, &im, "note", None, &mut Room::default()).unwrap();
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

/// A newer app's version comes in with its note and goes back out with it,
/// each later revision's content is stored as it came, and a note without
/// one goes out in the bytes of an app that does not know the field.
#[test]
fn a_notes_version_comes_in_and_goes_back_out() {
    let db = open_memory_for_tests();
    let mut newer = remote_note("newer", None, None);
    newer.payload_schema = Some(4);
    // Neither a Yjs update nor anything else this app reads.
    let revision = |newer: &mut NotePayload, body: &str, bytes: &[u8]| {
        newer.body = body.into();
        newer.yrs_state = bytes.to_vec();
        newer.plugin_data_state = bytes.to_vec();
    };
    revision(&mut newer, "first", &[9, 9, 9]);
    apply_note_payload(&db, &newer, "uid_newer", "e1", None, true).unwrap();
    revision(&mut newer, "edited there", &[8, 8]);
    apply_note_payload(&db, &newer, "uid_newer", "e2", None, true).unwrap();
    let stored = |db: &Db| -> (String, Vec<u8>, Vec<u8>, bool) {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT title, yrs_state, plugin_data_state, rev > pushed_rev
                   FROM notes WHERE id = 'newer'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        })
        .unwrap()
    };
    assert_eq!(
        stored(&db),
        ("Remote Title".into(), vec![8, 8], vec![8, 8], false)
    );
    apply_note_payload(
        &db,
        &remote_note("classic", None, None),
        "uid_c",
        "e1",
        None,
        true,
    )
    .unwrap();
    db.with_conn(|c| Ok(c.execute("UPDATE notes SET title = 'renamed here'", [])?))
        .unwrap();

    let notes = load_unpushed_notes(&db, None).unwrap();
    let pushed = |id: &str| notes.iter().find(|n| n.id == id).unwrap();
    assert_eq!(pushed("newer").body, "edited there");
    assert_eq!(pushed("newer").payload_schema, Some(4));
    assert_eq!(pushed("classic").payload_schema, None);

    let keys = |payload: &NotePayload| -> Vec<String> {
        let bytes = rmp_serde::to_vec_named(payload).unwrap();
        let value: rmpv::Value = rmp_serde::from_slice(&bytes).unwrap();
        value
            .as_map()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str().unwrap().to_string())
            .collect()
    };
    assert!(!keys(&remote_note("classic", None, None)).contains(&"payload_schema".to_string()));
    assert!(keys(&newer).contains(&"payload_schema".to_string()));

    // A later revision over the rename here: the name stays, the content
    // is the pulled one.
    revision(&mut newer, "again", &[5]);
    apply_note_payload(&db, &newer, "uid_newer", "e3", None, true).unwrap();
    assert_eq!(stored(&db), ("renamed here".into(), vec![5], vec![5], true));

    // A plugin document whose body moved on: nothing here edited it, so
    // the rename makes no conflict copy.
    let mut board = remote_note("board", None, None);
    board.note_kind = "plugin.com.example.board".into();
    board.payload_schema = Some(4);
    revision(&mut board, "board one", &[4, 4]);
    apply_note_payload(&db, &board, "uid_board", "e1", None, true).unwrap();
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE notes SET title = 'board here' WHERE id = 'board'",
            [],
        )?)
    })
    .unwrap();
    revision(&mut board, "board two", &[3]);
    apply_note_payload(&db, &board, "uid_board", "e2", None, true).unwrap();
    let count: i64 = db
        .with_conn(|c| Ok(c.query_row("SELECT count(*) FROM notes", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(count, 3, "no conflict copy");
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
    let later = |colour: &str| write_as_later_version(&im, &uids, colour);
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

    // The later version writes them again between this push's fetch and
    // its transaction. The push takes those revisions in and keeps both:
    // this version's edit, the later version's fields.
    edit("third");
    let (other, owned) = (vault_items(&first, &account), uids.clone());
    before_next_commit(move || write_as_later_version(&other, &owned, "blue"));
    sync(&second, &account, &username).unwrap();
    for uid in &uids {
        let (content, meta) = on_server(uid);
        assert_eq!(field(&content, "colour"), Some("blue".into()), "{uid}");
        assert_eq!(field(&meta, "colour"), Some("blue".into()), "{uid}");
    }
    let (folder, _) = on_server(&uids[1]);
    assert_eq!(field(&folder, "name"), Some("third".into()));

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

/// Write `uids` again as a later version of the app does, with fields this
/// one does not know in their content and their metadata.
fn write_as_later_version(im: &ItemManager, uids: &[String], colour: &str) {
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

    let mut delta = SyncDelta::default();
    push_notes(&db, &im, &mut delta, None, &Sources::default(), None).unwrap();
    assert_eq!(delta.report.notes_pushed, 2);
    delta.notes_pulled_ids.sort();
    assert_eq!(delta.notes_pulled_ids, ["n", "plain"].map(String::from));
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

    // The row took the other edit in before it went up, as a pull does.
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

    let mut delta = SyncDelta::default();
    push_folders(&here, &im, &mut delta, None, &Sources::default()).unwrap();
    assert_eq!(delta.report.folders_pushed, 1);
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
                        payload_schema: None,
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
/// pull as a pull would, and goes up again from the row: the other device's
/// move and trash stand.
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

    let mut delta = SyncDelta::default();
    push_notes(&here, &im, &mut delta, None, &Sources::default(), None).unwrap();
    let report = &delta.report;
    assert_eq!(
        (
            report.notes_pulled,
            report.notes_pushed,
            report.conflicts_resolved
        ),
        (3, 3, 3)
    );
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

    // The moving device takes that push in on its next sync, and its move
    // and trash still stand.
    sync(&there, &account, &username).unwrap();
    let row = |id: &str| -> (Option<String>, bool, String, String) {
        there
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT parent_collection_id, trashed_at IS NOT NULL, title, body FROM notes
                     WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )?)
            })
            .unwrap()
    };
    assert_eq!(row("renamed").2, "renamed");
    assert_eq!(
        (row("moved").0.as_deref(), row("trashed").1),
        (Some("b"), true)
    );
    assert_eq!(row("moved").3, "edited here");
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

/// `there` syncs right before the next transaction a push sends.
fn sync_before_next_commit(there: Db, account: Account, username: String) {
    before_next_commit(move || {
        super::quarantine::sync(&there, &account, &username).unwrap();
    });
}

/// sync-3#13 on the transaction's conflict: the other device's revisions go
/// up between this push's fetch and its transaction. The push starts over,
/// takes them in as a pull would, and the move and trash stand.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_push_retried_after_a_conflict_keeps_a_later_move() {
    use super::quarantine::vault_items;
    let (account, username, here, there) = notes_changed_on_both("conflict-note-move");
    let im = vault_items(&here, &account);
    sync_before_next_commit(there, account, username);

    let mut delta = SyncDelta::default();
    push_notes(&here, &im, &mut delta, None, &Sources::default(), None).unwrap();
    let report = &delta.report;
    assert_eq!(
        (
            report.notes_pulled,
            report.notes_pushed,
            report.conflicts_resolved
        ),
        (3, 3, 3),
        "one transaction met them, the next pass took the three in"
    );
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

/// Two devices that have the folders `b` and `f`, synced.
fn folders_on_both(name: &str) -> (Account, String, Db, Db) {
    use super::quarantine::{signup, sync};
    let (account, username) = signup(name);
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
    (account, username, here, there)
}

fn change_folder(db: &Db, name: Option<&str>, parent: Option<&str>) {
    use mindstream_storage_core::collections::{update, UpdateCollection};
    db.with_conn(|c| {
        update(
            c,
            UpdateCollection {
                id: "f".into(),
                name: name.map(str::to_string),
                parent_collection_id: parent.map(|p| Some(p.to_string())),
                position: None,
            },
        )?;
        Ok(())
    })
    .unwrap();
}

/// sync-3#5: a folder renamed here goes up in a transaction that fails
/// because another device moved the folder after this push fetched it. The
/// push starts over and takes the move in as a pull would.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_push_retried_after_a_conflict_keeps_a_later_move() {
    use super::quarantine::vault_items;
    let (account, username, here, there) = folders_on_both("conflict-folder-move");
    let im = vault_items(&here, &account);
    let uid = live_uid(&here, "folder", "f");
    change_folder(&here, Some("F here"), None);
    change_folder(&there, None, Some("b"));
    sync_before_next_commit(there, account, username);

    let mut delta = SyncDelta::default();
    push_folders(&here, &im, &mut delta, None, &Sources::default()).unwrap();
    assert_eq!(delta.report.conflicts_resolved, 1);
    let pushed: FolderPayload =
        rmp_serde::from_slice(&im.fetch(&uid, None).unwrap().content().unwrap()).unwrap();
    assert_eq!(
        (pushed.name.as_str(), pushed.parent_folder_id.as_deref()),
        ("F here", Some("b"))
    );
}

/// sync-3#21: another device rewrites the folder before every transaction
/// this push sends. The push stops after a few passes and leaves the rows,
/// and the notes that wait for them, for the next sync, which sends them.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_push_stops_starting_over_while_another_device_keeps_rewriting() {
    use super::quarantine::vault_items;
    use std::{cell::Cell, rc::Rc};
    let (account, username, here, there) = folders_on_both("rewritten-folder");
    let im = vault_items(&here, &account);
    let uid = live_uid(&here, "folder", "f");
    change_folder(&here, Some("F here"), None);
    // A new folder with a note in it goes up in the same pass, and the note
    // must not go up without it.
    here.with_conn(|c| {
        c.execute_batch(
            "INSERT INTO collections (id, name, created, modified) VALUES ('g', 'G', 1, 1);
             INSERT INTO notes (id, parent_collection_id, title, body, position, created,
                                modified, pushed_rev)
                 VALUES ('n', 'g', 'N', 'body', 0, 1, 1, 0);",
        )?;
        Ok(())
    })
    .unwrap();

    struct Other {
        db: Db,
        account: Account,
        username: String,
        rewrites: Rc<Cell<usize>>,
        on: Rc<Cell<bool>>,
    }
    fn rewrite_before_every_commit(other: Other) {
        before_next_commit(move || {
            if !other.on.get() {
                return;
            }
            let n = other.rewrites.get() + 1;
            other.rewrites.set(n);
            let position = i64::try_from(n).unwrap();
            other
                .db
                .with_conn(|c| {
                    c.execute(
                        "UPDATE collections SET position = ?1, rev = rev + 1 WHERE id = 'f'",
                        params![position],
                    )?;
                    Ok(())
                })
                .unwrap();
            super::quarantine::sync(&other.db, &other.account, &other.username).unwrap();
            rewrite_before_every_commit(other);
        });
    }
    let (rewrites, on) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(true)));
    rewrite_before_every_commit(Other {
        db: there,
        account,
        username,
        rewrites: rewrites.clone(),
        on: on.clone(),
    });

    let mut delta = SyncDelta::default();
    push_vault(&here, &im, &mut delta, &Sources::default(), None).unwrap();
    assert_eq!(
        (delta.report.folders_pushed, delta.report.notes_pushed),
        (0, 0)
    );
    assert_eq!(rewrites.get(), 2, "every other pass takes a rewrite in");
    let unsent: bool = here
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT rev > pushed_rev FROM collections WHERE id = 'f'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(unsent);

    on.set(false);
    let mut delta = SyncDelta::default();
    push_vault(&here, &im, &mut delta, &Sources::default(), None).unwrap();
    assert_eq!(
        (delta.report.folders_pushed, delta.report.notes_pushed),
        (2, 1)
    );
    let pushed: FolderPayload =
        rmp_serde::from_slice(&im.fetch(&uid, None).unwrap().content().unwrap()).unwrap();
    assert_eq!(pushed.name, "F here");
}

/// 1211-md#4: a plugin document edited on two devices. The phone's edit goes
/// up after the desktop's pull, and the desktop's push meets it. The push
/// takes it in as a pull would: the texts merge, and the body that goes up
/// shows both edits.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_push_over_a_plugin_document_edit_keeps_both_edits_in_view() {
    use super::apply_notes::{create_note_of_kind, save_body};
    use super::quarantine::{signup, sync, vault_items};
    let (account, username) = signup("plugin-document-push");
    let desktop = open_memory_for_tests();
    let id = create_note_of_kind(&desktop, "plugin.acme.board.doc");
    save_body(&desktop, &id, "base");
    sync(&desktop, &account, &username).unwrap();
    let phone = open_memory_for_tests();
    sync(&phone, &account, &username).unwrap();
    save_body(&phone, &id, "base\nfrom phone");
    save_body(&desktop, &id, "from desktop\nbase");
    sync(&phone, &account, &username).unwrap();

    let im = vault_items(&desktop, &account);
    push_notes(
        &desktop,
        &im,
        &mut SyncDelta::default(),
        None,
        &Sources::default(),
        None,
    )
    .unwrap();
    sync(&phone, &account, &username).unwrap();
    let bodies = |db: &Db| -> Vec<(String, String)> {
        db.with_conn(|c| {
            let mut stmt = c.prepare("SELECT id, body FROM notes ORDER BY created")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap()
    };
    let on_phone = bodies(&phone);
    assert_eq!(
        on_phone,
        [(id.clone(), "from desktop\nbase\nfrom phone".to_string())]
    );
    assert_eq!(bodies(&desktop), on_phone);
}

/// Put the plugin document `id` up as 0.5.0 and 0.5.1 do: its body without
/// a state. Over `item` when given, as its next revision.
fn put_up_body_only(im: &ItemManager, id: &str, body: &str, item: Option<Item>) -> Item {
    let mut payload = super::fixtures::remote_note(id, None, None);
    payload.note_kind = "plugin.acme.board.doc".into();
    payload.body = body.into();
    let bytes = rmp_serde::to_vec_named(&payload).unwrap();
    let item = match item {
        Some(mut item) => {
            item.set_content(&bytes).unwrap();
            item
        }
        None => {
            let mut meta = ItemMetadata::new();
            meta.set_item_type(Some(ITEM_TYPE_NOTE));
            im.create(&meta, &bytes).unwrap()
        }
    };
    im.batch([&item].into_iter(), None).unwrap();
    im.fetch(item.uid(), None).unwrap()
}

/// Every note's (body, text of its state), by body.
fn documents(db: &Db) -> Vec<(String, String)> {
    db.with_conn(|c| {
        let mut stmt = c.prepare("SELECT body, yrs_state FROM notes ORDER BY body")?;
        let rows = stmt.query_map([], |r| {
            let state: Option<Vec<u8>> = r.get(1)?;
            Ok((r.get(0)?, yrs_doc::to_markdown(&state.unwrap_or_default())))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

/// Two devices, each holding the plugin document `doc` as an older app put
/// it up, body `base` and no state.
fn body_only_on_two_devices(name: &str) -> (Account, String, Db, Db, Item) {
    use super::quarantine::{signup, sync, vault_items};
    let (account, username) = signup(name);
    let desktop = open_memory_for_tests();
    sync(&desktop, &account, &username).unwrap();
    let item = put_up_body_only(&vault_items(&desktop, &account), "doc", "base", None);
    let phone = open_memory_for_tests();
    for db in [&desktop, &phone] {
        sync(db, &account, &username).unwrap();
        assert_eq!(documents(db), [("base".into(), String::new())]);
    }
    (account, username, desktop, phone, item)
}

/// A plugin document that two devices pulled as a body alone, then both
/// edited apart: each seeds the same history from the body, so both edits
/// merge into one note on every device.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_body_only_plugin_document_edited_on_two_devices_merges() {
    use super::apply_notes::save_body;
    use super::quarantine::sync;
    let (account, username, desktop, phone, _) = body_only_on_two_devices("seed-merge");
    save_body(&phone, "doc", "base\nfrom phone");
    save_body(&desktop, "doc", "from desktop\nbase");
    for db in [&phone, &desktop, &phone] {
        sync(db, &account, &username).unwrap();
    }
    let both = "from desktop\nbase\nfrom phone".to_string();
    assert_eq!(documents(&phone), [(both.clone(), both)]);
    assert_eq!(documents(&desktop), documents(&phone));
}

/// The same, but each device holds another body-only revision: the texts
/// started apart, and the desktop's goes into a copy.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn body_only_plugin_documents_of_two_bodies_stay_apart_and_copy() {
    use super::apply_notes::save_body;
    use super::quarantine::{sync, vault_items};
    let (account, username, desktop, phone, item) = body_only_on_two_devices("seed-apart");
    put_up_body_only(&vault_items(&phone, &account), "doc", "base v2", Some(item));
    sync(&phone, &account, &username).unwrap();
    save_body(&phone, "doc", "base v2\nfrom phone");
    save_body(&desktop, "doc", "base\nfrom desktop");
    for db in [&phone, &desktop, &phone] {
        sync(db, &account, &username).unwrap();
    }
    let both = |body: &str| (body.to_string(), body.to_string());
    assert_eq!(
        documents(&phone),
        [both("base\nfrom desktop"), both("base v2\nfrom phone")]
    );
    assert_eq!(documents(&desktop), documents(&phone));
}

/// Texts 0.5.0 and 0.5.1 seeded at random on two devices started apart.
/// The desktop's push meets the phone's: the desktop's text goes into a
/// copy, and no device shows a text twice.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_push_over_a_plugin_document_started_apart_copies_it() {
    use super::quarantine::sync;
    let (account, username, desktop, phone, _) = body_only_on_two_devices("plugin-document-apart");
    // A save as those versions made it: a history of a random client.
    let save_as_0_5_1 = |db: &Db, body: &str| {
        let state = yrs_doc::apply_local_edit(&yrs_doc::init_with_markdown("base"), "base", body);
        db.with_conn(|c| {
            c.execute(
                "UPDATE notes SET body = ?1, yrs_state = ?2 WHERE id = 'doc'",
                params![body, state],
            )?;
            Ok(())
        })
        .unwrap();
    };
    save_as_0_5_1(&phone, "base\nfrom phone");
    save_as_0_5_1(&desktop, "base\nfrom desktop");
    for db in [&phone, &desktop, &phone] {
        sync(db, &account, &username).unwrap();
    }
    let both = |body: &str| (body.to_string(), body.to_string());
    assert_eq!(
        documents(&phone),
        [both("base\nfrom desktop"), both("base\nfrom phone")]
    );
    assert_eq!(documents(&desktop), documents(&phone));
}

/// A plugin document made here with a body goes up with its text history.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_plugin_document_made_with_a_body_goes_up_with_its_history() {
    use super::quarantine::{signup, sync, vault_items};
    let (account, username) = signup("seed-create");
    let desktop = open_memory_for_tests();
    let id = desktop
        .with_conn(|c| {
            Ok(crate::notes::create(
                c,
                crate::notes::CreateNote {
                    title: Some("Plan".into()),
                    body: Some("base".into()),
                    parent_collection_id: None,
                    note_kind: Some("plugin.acme.board.doc".parse().unwrap()),
                    tags: Vec::new(),
                    plugin_data: None,
                    folio: false,
                },
            )?
            .summary
            .id)
        })
        .unwrap();
    sync(&desktop, &account, &username).unwrap();
    let uid = live_uid(&desktop, "note", &id);
    let pushed: NotePayload = rmp_serde::from_slice(
        &vault_items(&desktop, &account)
            .fetch(&uid, None)
            .unwrap()
            .content()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(pushed.yrs_state, yrs_doc::seed(&id, "base"));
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

    let mut delta = SyncDelta::default();
    push_assets(&here, &im, &mut delta, None).unwrap();
    push_signatures(&here, &im, &mut delta).unwrap();
    let report = &delta.report;
    assert_eq!((report.assets_pushed, report.signatures_pushed), (0, 0));
    assert_eq!(delta.assets_pulled_ids, ["a"]);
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

/// 1212-push#1: a note edited here with a new image, which another device
/// deletes for good between this sync's pull and its push. The note waits for
/// the next pull, and the image with it: sent ahead, it would name a note no
/// other device has.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_attachment_waits_with_its_note() {
    use super::quarantine::{new_note, signup, sync};
    let (account, username) = signup("waiting-image");
    let here = open_memory_for_tests();
    new_note(&here, "n");
    sync(&here, &account, &username).unwrap();
    let there = open_memory_for_tests();
    sync(&there, &account, &username).unwrap();

    edit_note(&here, "n", None, Some("![](asset:mindstream/pic)"));
    here.with_conn(|c| {
        c.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                                 content_hash)
             VALUES ('pic', 'n', 'image/png', x'0102', 2, 1, 1, ?1)",
            params![crate::assets::content_hash(&[1, 2])],
        )?;
        // Goes up before the note, for the other device to come in on.
        c.execute(
            "INSERT INTO collections (id, name, created, modified) VALUES ('f', 'F', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    there
        .with_conn(|c| mindstream_storage_core::notes::purge(c, "n"))
        .unwrap();
    let there = std::rc::Rc::new(there);
    let account = std::rc::Rc::new(account);
    before_next_commit({
        let (there, account, username) = (there.clone(), account.clone(), username.clone());
        move || {
            sync(&there, &account, &username).unwrap();
        }
    });

    let report = sync(&here, &account, &username).unwrap().report;
    assert_eq!(
        (
            report.folders_pushed,
            report.notes_pushed,
            report.assets_pushed
        ),
        (1, 0, 0)
    );
    sync(&there, &account, &username).unwrap();

    // The edit wins over the delete, and both devices end with the image.
    let report = sync(&here, &account, &username).unwrap().report;
    assert_eq!((report.notes_pushed, report.assets_pushed), (1, 1));
    sync(&there, &account, &username).unwrap();
    for db in [&here, &*there] {
        let (notes, images): (i64, i64) = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT (SELECT COUNT(*) FROM notes), (SELECT COUNT(*) FROM assets)",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap();
        assert_eq!((notes, images), (1, 1));
    }
}

/// Signing in again fetches every note for its room key. A row that is that
/// revision already is not written, so nothing is indexed or reloaded.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_revision_the_row_already_is_writes_nothing() {
    use super::quarantine::signup;
    use mindstream_storage_core::{plugin_data, yrs_doc};
    let (account, username) = signup("same-revision");
    let seal = room_keys::Seal::from_session_secret(&[9; 32]).unwrap();
    let sync = |db: &Db| -> Vec<String> {
        let mut delta = run(db, &account, Some(&username), Some(&seal), &|_| {})
            .unwrap_or_else(|_| panic!("the sync failed"));
        room_keys::keep(db, Some(&seal), std::mem::take(&mut delta.room_keys)).unwrap();
        delta.notes_pulled_ids
    };
    let revs = |db: &Db| -> Vec<(String, i64, i64)> {
        db.with_conn(|c| {
            let mut stmt = c.prepare("SELECT id, rev, pushed_rev FROM notes ORDER BY id")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .unwrap()
    };

    let first = open_memory_for_tests();
    first
        .with_conn_mut(|c| {
            c.execute(
                "INSERT INTO collections (id, name, position, created, modified, pushed_rev)
                 VALUES ('f', 'F', 0, 1, 1, 0)",
                [],
            )?;
            for (id, kind, state) in [
                ("bare", "markdown", None),
                (
                    "rich",
                    "markdown",
                    Some(yrs_doc::init_with_markdown("rich")),
                ),
                ("drawing", "freeform", Some(yrs_doc::init_with_markdown(""))),
                (
                    "document",
                    "plugin.acme.board.doc",
                    Some(yrs_doc::init_with_markdown("document")),
                ),
            ] {
                c.execute(
                    "INSERT INTO notes (id, parent_collection_id, title, body, position, created,
                         modified, pushed_rev, note_kind, yrs_state)
                     VALUES (?1, 'f', ?1, ?1, 0, 1, 1, 0, ?2, ?3)",
                    params![id, kind, state],
                )?;
                c.execute(
                    "INSERT INTO note_tags (note_id, tag) VALUES (?1, 'b'), (?1, 'a')",
                    params![id],
                )?;
            }
            plugin_data::write(c, "acme", "rich", &[("day".into(), Some("1".into()))])?;
            Ok(())
        })
        .unwrap();
    sync(&first);
    let second = open_memory_for_tests();
    assert_eq!(sync(&second).len(), 4);

    for (name, db) in [("pushed", &first), ("pulled", &second)] {
        sync(db);
        let before = revs(db);
        crate::session::reset_sync_cursors(db).unwrap();
        tests::take_content_pulled();
        let written = sync(db);
        assert_eq!(tests::take_content_pulled(), 5, "{name}: the pull fetched");
        assert_eq!(written, Vec::<String>::new(), "{name}");
        assert_eq!(revs(db), before, "{name}");
        let keys: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM room_keys", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(keys, 4, "{name}: the keys came");
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_pull_downloads_nothing_this_device_already_holds() {
    use super::quarantine::{new_note, signup};
    let (account, username) = signup("own-push");
    let seal = room_keys::Seal::from_session_secret(&[9; 32]).unwrap();
    // As `run_session` does, room keys included.
    let sync = |db: &Db, account: &Account, username: &str| -> Result<(), String> {
        let mut delta =
            run(db, account, Some(username), Some(&seal), &|_| {}).map_err(|e| match e {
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
        let revs = |db: &Db| -> i64 {
            db.with_conn(|c| Ok(c.query_row("SELECT SUM(rev) FROM notes", [], |r| r.get(0))?))
                .unwrap()
        };
        let before = revs(&first);
        // On the rows, so a restart in between loses none of them.
        let marked = |db: &Db| -> i64 {
            db.with_conn(|c| {
                Ok(
                    c.query_row("SELECT COUNT(pushed_etag) FROM sync_items", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap()
        };
        assert_eq!(marked(&first), count + 2);
        sync(&first, &account, &username).unwrap();
        assert_eq!(marked(&first), 0);
        assert_eq!(
            (tests::take_content_pulled(), revs(&first) - before),
            (0, 0),
            "the pull after a push of {count} notes brought what it sent"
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
        let Ok(mut delta) = run(db, &account, Some(&username), Some(&seal), &|_| {}) else {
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

    // Nor do they count when the space is pulled from the start.
    first
        .with_conn(|c| {
            c.execute("UPDATE spaces SET stoken = NULL", [])?;
            c.execute("UPDATE account SET stoken = NULL", [])?;
            Ok(())
        })
        .unwrap();
    assert_eq!(sync(&first), (0, 0), "from the start");

    // Both devices delete the same note without knowing of each other.
    new_note(&first, "both");
    sync(&first);
    sync(&first);
    assert_eq!(sync(&second), (1, 0), "a new note");
    for db in [&first, &second] {
        db.with_conn(|c| mindstream_storage_core::notes::purge(c, "both"))
            .unwrap();
    }
    sync(&first);
    assert_eq!(sync(&second), (0, 0), "it was gone here already");
}

/// A note the owner takes out of a shared folder is gone for a member, who
/// never sees where it went. It counts as pulled.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_that_leaves_a_shared_folder_counts_for_its_members() {
    use super::quarantine::{join, move_note, new_note, shared_space, signup, sync};
    let (owner, owner_name) = signup("leaves-owner");
    let (member, member_name) = signup("leaves-member");
    let first = open_memory_for_tests();
    let scope = shared_space(&first, &owner, &owner_name, "top");
    new_note(&first, "n");
    move_note(&first, "n", Some("top"));
    sync(&first, &owner, &owner_name).unwrap();
    join(
        &owner,
        &scope,
        &member,
        &member_name,
        CollectionAccessLevel::ReadWrite,
    );
    let theirs = open_memory_for_tests();
    sync(&theirs, &member, &member_name).unwrap();
    sync(&theirs, &member, &member_name).unwrap();

    move_note(&first, "n", None);
    sync(&first, &owner, &owner_name).unwrap();
    let delta = sync(&theirs, &member, &member_name).unwrap();
    assert_eq!(delta.report.notes_pulled, 1);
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

/// Two devices that keep the same unsent text of a note as a copy make one
/// copy, under one item. The second device to push finds the first one's
/// item and takes it in.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn two_devices_keeping_the_same_leftover_put_up_one_copy() {
    use super::quarantine::{new_note, signup, sync, vault_items};
    let (account, username) = signup("same-copy");
    let first = open_memory_for_tests();
    new_note(&first, "n");
    sync(&first, &account, &username).unwrap();
    let devices = [open_memory_for_tests(), open_memory_for_tests()];
    for device in &devices {
        sync(device, &account, &username).unwrap();
    }

    // One device edits the note in an editor. The other two change its text
    // alike, with no editor, so neither can merge the edit.
    first
        .with_conn(|c| {
            c.execute(
                "UPDATE notes SET body = 'Edited', yrs_state = ?1, rev = rev + 1",
                params![yrs_doc::editor_state_for_tests("Edited")],
            )?;
            Ok(())
        })
        .unwrap();
    sync(&first, &account, &username).unwrap();
    for device in &devices {
        device
            .with_conn(|c| {
                c.execute("UPDATE notes SET body = 'Kept', rev = rev + 1", [])?;
                Ok(())
            })
            .unwrap();
        sync(device, &account, &username).unwrap();
    }
    for device in devices.iter().chain([&first]) {
        sync(device, &account, &username).unwrap();
    }

    let copy = mindstream_storage_core::notes::copy_id("n", "Kept");
    let ids: Vec<String> = vault_items(&first, &account)
        .list(None)
        .unwrap()
        .data()
        .iter()
        .filter(|item| !item.is_deleted())
        .filter_map(|item| NotePayload::pulled(&item.content().ok()?).ok())
        .map(|note| note.id)
        .collect();
    assert_eq!(ids.iter().filter(|id| **id == copy).count(), 1, "{ids:?}");
    assert_eq!(ids.len(), 2, "{ids:?}");
    for device in devices.iter().chain([&first]) {
        let notes: Vec<(String, bool)> = device
            .with_conn(|c| {
                let mut stmt =
                    c.prepare("SELECT id, rev > pushed_rev FROM notes ORDER BY id = 'n'")?;
                let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .unwrap();
        assert_eq!(
            notes,
            [(copy.clone(), false), ("n".to_string(), false)],
            "every device has the note and the one copy, sent"
        );
    }
}

/// Run `change` right before every transaction a push sends, while `on`.
pub(super) fn before_every_commit(
    on: std::rc::Rc<std::cell::Cell<bool>>,
    change: std::rc::Rc<dyn Fn()>,
) {
    before_next_commit(move || {
        if !on.get() {
            return;
        }
        change();
        before_every_commit(on, change);
    });
}

fn edit_note(db: &Db, id: &str, title: Option<String>, body: Option<&str>) {
    db.with_conn_mut(|c| {
        mindstream_storage_core::notes::update(
            c,
            mindstream_storage_core::notes::UpdateNote {
                id: id.into(),
                title,
                body: body.map(str::to_string),
                parent_collection_id: None,
                position: None,
                tags: None,
                yrs_state: None,
                base_revision: None,
                payload_schema: None,
            },
        )
    })
    .unwrap();
}

fn unsent_notes(db: &Db) -> Vec<String> {
    db.with_conn(|c| {
        let mut stmt = c.prepare("SELECT id FROM notes WHERE rev > pushed_rev ORDER BY id")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

/// 1212-conf#0: another device rewrites one note right before every
/// transaction this push sends. That note waits for the next sync, and
/// every other note of the batch goes up in this one.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_another_device_keeps_rewriting_holds_back_only_itself() {
    use super::quarantine::{new_note, signup, sync, vault_items};
    use std::{cell::Cell, rc::Rc};
    let (account, username) = signup("hot-note");
    let account = Rc::new(account);
    let here = open_memory_for_tests();
    let calm: Vec<String> = (0..20).map(|n| format!("n{n:02}")).collect();
    for id in calm.iter().map(String::as_str).chain(["hot"]) {
        new_note(&here, id);
    }
    sync(&here, &account, &username).unwrap();
    let there = open_memory_for_tests();
    sync(&there, &account, &username).unwrap();
    for id in calm.iter().map(String::as_str).chain(["hot"]) {
        edit_note(&here, id, None, Some("edited here"));
    }

    let (on, rewrites) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(0)));
    let (other, count) = (account.clone(), rewrites.clone());
    let other_name = username.clone();
    before_every_commit(
        on.clone(),
        Rc::new(move || {
            count.set(count.get() + 1);
            edit_note(&there, "hot", Some(format!("there {}", count.get())), None);
            sync(&there, &other, &other_name).unwrap();
        }),
    );
    let delta = sync(&here, &account, &username).unwrap();
    assert!(rewrites.get() >= 2, "the hot note met every attempt");
    assert_eq!(delta.report.notes_pushed, calm.len());
    assert_eq!(unsent_notes(&here), ["hot"]);
    let im = vault_items(&here, &account);
    let body = |id: &str| -> String {
        let uid = live_uid(&here, "note", id);
        let payload: NotePayload =
            rmp_serde::from_slice(&im.fetch(&uid, None).unwrap().content().unwrap()).unwrap();
        payload.body
    };
    for id in &calm {
        assert_eq!(body(id), "edited here", "{id}");
    }

    on.set(false);
    sync(&here, &account, &username).unwrap();
    assert!(unsent_notes(&here).is_empty());
    assert_eq!(body("hot"), "edited here");
}

/// 1212-conf#1: another device rewrites a note this one deleted for good,
/// between the fetch of the queued delete and its transaction. The sync
/// does not fail: the delete goes again, and stands on both devices.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_queued_delete_that_meets_a_newer_revision_goes_again() {
    use super::quarantine::{new_note, signup, sync, vault_items};
    let (account, username) = signup("hot-delete");
    let account = std::rc::Rc::new(account);
    let here = open_memory_for_tests();
    new_note(&here, "n");
    sync(&here, &account, &username).unwrap();
    let there = std::rc::Rc::new(open_memory_for_tests());
    sync(&there, &account, &username).unwrap();
    let uid = live_uid(&here, "note", "n");
    here.with_conn(|c| mindstream_storage_core::notes::purge(c, "n"))
        .unwrap();

    let (other, other_name) = (account.clone(), username.clone());
    let device = there.clone();
    before_next_commit(move || {
        edit_note(&device, "n", Some("there".into()), None);
        sync(&device, &other, &other_name).unwrap();
    });
    sync(&here, &account, &username).expect("a conflict is not a failed sync");
    assert!(vault_items(&here, &account)
        .fetch(&uid, None)
        .unwrap()
        .is_deleted());
    sync(&there, &account, &username).unwrap();
    let left: i64 = there
        .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(left, 0, "deleted for good stays deleted");
}

/// Another device rewrites an item of one space right before every
/// transaction a push sends: a folder of a shared folder, whose batch goes
/// up whole, or a note of the vault this device deleted for good. Only that
/// space's push waits. The other spaces' go up in the same sync.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_item_that_keeps_changing_holds_back_no_other_space() {
    use super::quarantine::{new_note, shared_space, signup, sync};
    use std::{cell::Cell, rc::Rc};
    for hot_in_vault in [false, true] {
        let (account, username) = signup("hot-space");
        let account = Rc::new(account);
        let here = open_memory_for_tests();
        let a = shared_space(&here, &account, &username, "a-root");
        let b = shared_space(&here, &account, &username, "b-root");
        new_note(&here, "gone");
        here.with_conn(|c| {
            c.execute(
                "INSERT INTO collections (id, name, created, modified, pushed_rev, space_id,
                                          parent_collection_id)
                 VALUES ('af', 'AF', 1, 1, 0, ?1, 'a-root')",
                params![a],
            )?;
            Ok(())
        })
        .unwrap();
        sync(&here, &account, &username).unwrap();
        let there = open_memory_for_tests();
        sync(&there, &account, &username).unwrap();
        sync(&there, &account, &username).unwrap();

        // Here: a new note in the vault and in `b`, and either the folder in
        // `a` renamed or the vault's note deleted for good.
        new_note(&here, "v-note");
        here.with_conn(|c| {
            c.execute(
                "INSERT INTO notes (id, title, body, position, created, modified, pushed_rev,
                                    space_id, parent_collection_id)
                 VALUES ('b-note', 'B', 'body', 0, 1, 1, 0, ?1, 'b-root')",
                params![b],
            )?;
            if hot_in_vault {
                mindstream_storage_core::notes::purge(c, "gone")?;
            } else {
                c.execute(
                    "UPDATE collections SET name = 'AF here', rev = rev + 1 WHERE id = 'af'",
                    [],
                )?;
            }
            Ok(())
        })
        .unwrap();

        let (on, rewrites) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(0)));
        let (other, count) = (account.clone(), rewrites.clone());
        let other_name = username.clone();
        before_every_commit(
            on.clone(),
            Rc::new(move || {
                count.set(count.get() + 1);
                let n = i64::from(count.get());
                there
                    .with_conn(|c| {
                        if hot_in_vault {
                            c.execute(
                                "UPDATE notes SET title = ?1, rev = rev + 1 WHERE id = 'gone'",
                                params![format!("there {n}")],
                            )?;
                        } else {
                            c.execute(
                                "UPDATE collections SET position = ?1, rev = rev + 1
                                  WHERE id = 'af'",
                                params![n],
                            )?;
                        }
                        Ok(())
                    })
                    .unwrap();
                sync(&there, &other, &other_name).unwrap();
            }),
        );
        sync(&here, &account, &username).unwrap();
        on.set(false);
        assert!(rewrites.get() >= 2, "the item met every attempt");

        assert_eq!(unsent_notes(&here), Vec::<String>::new(), "{hot_in_vault}");
        let (folder_unsent, delete_queued): (bool, bool) = here
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT (SELECT rev > pushed_rev FROM collections WHERE id = 'af'),
                            EXISTS(SELECT 1 FROM sync_items
                                    WHERE row_id = 'gone' AND state = 'retiring')",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap();
        assert_eq!(
            (folder_unsent, delete_queued),
            (!hot_in_vault, hot_in_vault),
            "only the hot item waits"
        );
    }
}

/// The server takes a delete whatever the plan, and a move out of a space at
/// all, only while the deleted item's metadata is small. So a delete leaves
/// the name out.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_with_a_very_long_title_moves_and_is_deleted() {
    use super::quarantine::{live_items_of, move_note, new_note, shared_space, signup, sync};
    let (account, username) = signup("long-title");
    let db = open_memory_for_tests();
    let share = shared_space(&db, &account, &username, "s-root");
    new_note(&db, "n");
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET title = ?1 WHERE id = 'n'",
            params!["t".repeat(20 * 1024)],
        )?;
        Ok(())
    })
    .unwrap();
    sync(&db, &account, &username).unwrap();
    let vault = db.with_conn(spaces::vault_collection).unwrap().unwrap();
    let from = live_items_of(&account, &[&vault], "n").remove(0).1;

    move_note(&db, "n", Some("s-root"));
    sync(&db, &account, &username).unwrap();
    let live = live_items_of(&account, &[&vault, &share], "n");
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].0, share);

    db.with_conn(|c| mindstream_storage_core::notes::purge(c, "n"))
        .unwrap();
    sync(&db, &account, &username).unwrap();
    assert!(live_items_of(&account, &[&vault, &share], "n").is_empty());

    let cm = account.collection_manager().unwrap();
    for (space, uid) in [(&vault, &from), (&share, &live[0].1)] {
        let im = cm.item_manager(&cm.fetch(space, None).unwrap()).unwrap();
        let gone = im.fetch(uid, None).unwrap();
        assert!(gone.is_deleted());
        let meta = ItemMeta::of(&gone);
        assert_eq!(meta.name, None);
        assert_eq!(meta.row.as_deref(), Some("n"));
    }
}

/// A note without tags keeps no tags state when it goes up, and one tagged
/// by a program that writes no state gets it with its receipt. From either,
/// two devices that both change the tags before one of them syncs end with
/// both changes, and with no tag twice.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn tags_changed_on_two_devices_after_a_first_upload_both_stand() {
    use super::quarantine::{new_note, signup, sync};
    let retag = |db: &Db, id: &str, tags: &[&str]| {
        db.with_conn_mut(|c| {
            retag(c, id, tags);
            Ok(())
        })
        .unwrap();
    };
    let tag_of = |db: &Db, id: &str| db.with_conn(|c| load_tags_for_note(c, id)).unwrap();
    // How often each tag is in the state, seen or not.
    let insertions = |db: &Db, id: &str| -> Vec<String> {
        use yrs::{updates::decoder::Decode, Array, Doc, Transact, Update};
        let state: Vec<u8> = db
            .with_conn(|c| {
                Ok(
                    c.query_row("SELECT tags_state FROM notes WHERE id = ?1", [id], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        let doc = Doc::new();
        let list = doc.get_or_insert_array("tags");
        let mut txn = doc.transact_mut();
        txn.apply_update(Update::decode_v1(&state).unwrap())
            .unwrap();
        let mut all: Vec<String> = list.iter(&txn).map(|tag| tag.to_string(&txn)).collect();
        all.sort();
        all
    };

    let (account, username) = signup("tags-on-two");
    let here = std::rc::Rc::new(open_memory_for_tests());
    let notes = ["plain", "tagged", "sent-plain", "sent-tagged"];
    for id in notes {
        new_note(&here, id);
    }
    here.with_conn(|c| {
        c.execute_batch(
            "INSERT INTO note_tags (note_id, tag)
             SELECT n.id, t.tag FROM notes n, (SELECT 'drop' tag UNION SELECT 'keep') t
              WHERE n.id LIKE '%tagged'",
        )?;
        Ok(())
    })
    .unwrap();
    // While they are on their way.
    let db = here.clone();
    before_next_commit(move || {
        retag(&db, "sent-plain", &["sent"]);
        retag(&db, "sent-tagged", &["keep", "sent"]);
    });
    sync(&here, &account, &username).unwrap();
    assert_eq!(unsent_notes(&here), ["sent-plain", "sent-tagged"]);

    let there = open_memory_for_tests();
    sync(&there, &account, &username).unwrap();
    assert_eq!(tag_of(&there, "sent-tagged"), ["drop", "keep"]);
    for (id, tags) in [
        ("plain", &["there"][..]),
        ("tagged", &["keep", "there"]),
        ("sent-plain", &["there"]),
        ("sent-tagged", &["drop", "keep", "there"]),
    ] {
        retag(&there, id, tags);
    }
    sync(&there, &account, &username).unwrap();
    // The other device's tags are up before this one gives its note a state.
    retag(&here, "plain", &["here"]);
    retag(&here, "tagged", &["drop", "here", "keep"]);
    for db in [&here, &there, &here] {
        sync(db, &account, &username).unwrap();
    }

    for db in [&here, &there] {
        for (id, tags) in [
            ("plain", &["here", "there"][..]),
            ("tagged", &["here", "keep", "there"]),
            ("sent-plain", &["sent", "there"]),
            ("sent-tagged", &["keep", "sent", "there"]),
        ] {
            assert_eq!(tag_of(db, id), tags, "{id}");
            assert_eq!(insertions(db, id), tags, "{id}");
        }
        assert!(unsent_notes(db).is_empty());
    }
}
