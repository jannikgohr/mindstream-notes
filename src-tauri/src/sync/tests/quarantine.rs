//! An item another device wrote that this one cannot read is set aside, and
//! the rest of its space syncs on. The tests that sync run against a
//! development sync server with open signup, like the push tests beside
//! them: MINDSTREAM_TEST_SERVER_URL selects it (defaults to
//! http://127.0.0.1:13735).

use super::fixtures::{remote_folder, remote_note};
use super::*;
use crate::sync::quarantine::{self as q, Remote, Unreadable};

/// An item as a pull gets it, made up.
struct Fake {
    deleted: bool,
    meta: Result<Vec<u8>, String>,
    content: Result<Vec<u8>, String>,
}

impl Remote for Fake {
    fn uid(&self) -> &str {
        "uid"
    }
    fn etag(&self) -> &str {
        "etag"
    }
    fn is_deleted(&self) -> bool {
        self.deleted
    }
    fn is_missing_content(&self) -> bool {
        false
    }
    fn meta_raw(&self) -> Result<Vec<u8>, String> {
        self.meta.clone()
    }
    fn content(&self) -> Result<Vec<u8>, String> {
        self.content.clone()
    }
}

fn meta_of(item_type: &str) -> Vec<u8> {
    let meta = ItemMeta {
        item_type: Some(item_type.into()),
        ..Default::default()
    };
    rmp_serde::to_vec_named(&meta).unwrap()
}

fn fake(meta: Result<Vec<u8>, String>, content: Result<Vec<u8>, String>) -> Fake {
    Fake {
        deleted: false,
        meta,
        content,
    }
}

fn why(item: &Fake) -> Option<(Option<ItemKind>, Unreadable)> {
    q::read(item).err()
}

#[test]
fn each_step_that_fails_is_named() {
    let note = rmp_serde::to_vec_named(&remote_note("n", None, None)).unwrap();
    assert_eq!(
        why(&fake(Err("bad mac".into()), Ok(note.clone()))),
        Some((None, Unreadable::Meta))
    );
    assert_eq!(
        why(&fake(Ok(b"\xc1".to_vec()), Ok(note.clone()))),
        Some((None, Unreadable::Meta))
    );
    // A move's order of the wrong shape is a meta that does not read, not a
    // delete for good.
    let raw = rmp_serde::to_vec_named(&std::collections::BTreeMap::from([
        ("type", ITEM_TYPE_NOTE),
        ("order", "soon"),
    ]))
    .unwrap();
    assert_eq!(
        why(&Fake {
            deleted: true,
            meta: Ok(raw),
            content: Err("deleted".into()),
        }),
        Some((None, Unreadable::Meta))
    );
    assert_eq!(
        why(&fake(Ok(meta_of("ms-md-something-new")), Ok(note.clone()))),
        Some((None, Unreadable::Kind))
    );
    assert_eq!(
        why(&fake(Ok(meta_of(ITEM_TYPE_NOTE)), Err("bad chunk".into()))),
        Some((Some(ItemKind::Note), Unreadable::Content))
    );
    assert_eq!(
        why(&fake(
            Ok(meta_of(ITEM_TYPE_NOTE)),
            Ok(b"not a note".to_vec())
        )),
        Some((Some(ItemKind::Note), Unreadable::Payload))
    );
    // A note's payload is not a folder's.
    assert_eq!(
        why(&fake(Ok(meta_of(ITEM_TYPE_FOLDER)), Ok(note.clone()))),
        Some((Some(ItemKind::Folder), Unreadable::Payload))
    );
    assert!(why(&fake(Ok(meta_of(ITEM_TYPE_NOTE)), Ok(note))).is_none());
    let folder = rmp_serde::to_vec_named(&remote_folder("f", None, "F")).unwrap();
    assert!(why(&fake(Ok(meta_of(ITEM_TYPE_FOLDER)), Ok(folder))).is_none());
    // A delete needs no content.
    assert!(why(&Fake {
        deleted: true,
        meta: Ok(meta_of(ITEM_TYPE_NOTE)),
        content: Err("deleted".into()),
    })
    .is_none());
}

fn entries(db: &Db) -> Vec<(String, String, String, Option<String>)> {
    db.with_conn(|c| {
        let mut stmt =
            c.prepare("SELECT space_id, uid, reason, kind FROM quarantine ORDER BY space_id, uid")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
    .unwrap()
}

fn insert_note(conn: &Connection, id: &str, scope: Option<&str>, parent: Option<&str>) {
    conn.execute(
        "INSERT INTO notes (id, title, body, position, created, modified, pushed_rev, space_id,
             parent_collection_id)
         VALUES (?1, ?1, 'body', 0, 1, 1, 1, ?2, ?3)",
        params![id, spaces::for_tests(conn, scope), parent],
    )
    .unwrap();
}

#[test]
fn a_set_aside_item_is_shown_where_this_device_has_it() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        spaces::share_for_tests(c, "share", Some("read_only"), Some("ada"), false)?;
        c.execute(
            "INSERT INTO collections (id, name, created, modified, pushed_rev, space_id, anchor)
             VALUES ('top', 'Shared', 1, 1, 1, 'share', 1)",
            [],
        )?;
        insert_note(c, "mine", None, None);
        mindstream_storage_core::sync_items::live_for_tests(c, "notes", "mine", "u-mine", "e");
        insert_note(c, "theirs", Some("share"), Some("top"));
        c.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                 content_hash, space_id)
             VALUES ('pic', 'theirs', 'image/png', x'00', 1, 1, 1, 'h', 'share')",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "assets", "pic", "u-pic", "e");
        for (scope, uid) in [
            (None, "u-mine"),
            (Some("share"), "u-pic"),
            (Some("share"), "u-new"),
        ] {
            q::set_aside(c, scope, uid, "bad", Unreadable::Content, None, false)?;
        }
        Ok(())
    })
    .unwrap();

    let items = db.with_conn(q::list).unwrap();
    let by_uid = |uid: &str| items.iter().find(|item| item.uid == uid).unwrap();
    let mine = by_uid("u-mine");
    assert_eq!(mine.space, None);
    assert_eq!(mine.kind.as_deref(), Some("note"));
    assert_eq!(mine.note_id.as_deref(), Some("mine"));
    assert_eq!(mine.title.as_deref(), Some("mine"));
    assert!(mine.writable);
    let pic = by_uid("u-pic");
    assert_eq!(pic.kind.as_deref(), Some("asset"));
    assert_eq!(pic.note_id.as_deref(), Some("theirs"));
    assert_eq!(pic.space_top.as_deref(), Some("top"));
    assert!(!pic.writable, "a reader was offered to write");
    let new = by_uid("u-new");
    assert_eq!(
        (new.note_id.as_deref(), new.folder_id.as_deref()),
        (None, None)
    );
    assert_eq!(new.space_top.as_deref(), Some("top"));

    // Leaving the folder takes what was set aside in it along.
    db.with_conn(|c| {
        c.execute("DELETE FROM assets WHERE space_id = 'share'", [])?;
        c.execute("DELETE FROM notes WHERE space_id = 'share'", [])?;
        c.execute("DELETE FROM collections WHERE space_id = 'share'", [])?;
        spaces::remove_shared(c, "share")?;
        Ok(())
    })
    .unwrap();
    assert_eq!(entries(&db).len(), 1);
}

#[test]
fn an_item_that_came_from_a_delete_that_did_not_read_takes_the_row() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        spaces::share_for_tests(c, "share", Some("read_write"), Some("ada"), false)?;
        insert_note(c, "n", Some("share"), None);
        mindstream_storage_core::sync_items::live_for_tests(c, "notes", "n", "u-old", "e");
        Ok(())
    })
    .unwrap();
    let from = Link {
        space: "share".into(),
        uid: "u-old".into(),
    };
    let claim = |db: &Db| {
        db.with_conn(|c| {
            may_write(
                c,
                "notes",
                "n",
                "u-new",
                None,
                Some(&from),
                &Default::default(),
                2,
                "etag",
            )
        })
        .unwrap()
    };
    // Its delete has not come, or read: the row is not the item's to take.
    assert_eq!(claim(&db), Claim::Refuse);
    // An edit that did not read is no delete either.
    db.with_conn(|c| {
        q::set_aside(
            c,
            Some("share"),
            "u-old",
            "bad",
            Unreadable::Payload,
            None,
            false,
        )
    })
    .unwrap();
    assert_eq!(claim(&db), Claim::Refuse);
    db.with_conn(|c| {
        q::set_aside(
            c,
            Some("share"),
            "u-old",
            "bad",
            Unreadable::Meta,
            None,
            true,
        )
    })
    .unwrap();
    assert_eq!(claim(&db), Claim::Write);
    assert!(entries(&db).is_empty(), "the move is done");
}

#[test]
fn a_row_waiting_for_an_item_that_did_not_read_goes_there() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        spaces::share_for_tests(c, "share", Some("read_write"), Some("ada"), false)?;
        c.execute(
            "INSERT INTO collections (id, name, created, modified, pushed_rev, space_id, anchor)
             VALUES ('top', 'Shared', 1, 1, 1, 'share', 1)",
            [],
        )?;
        c.execute(
            "UPDATE spaces SET collection_uid = 'vault-uid' WHERE id = 'vault'",
            [],
        )?;
        insert_note(c, "n", None, None);
        c.execute(
            "UPDATE notes SET claim = 'awaiting', from_space = 'vault-uid', from_uid = 'u-old',
                    awaits_space = 'share', awaits_uid = 'u-new'
              WHERE id = 'n'",
            [],
        )?;
        q::set_aside(
            c,
            Some("share"),
            "u-new",
            "bad",
            Unreadable::Payload,
            None,
            false,
        )
    })
    .unwrap();

    q::arrive_where_awaited(&db).unwrap();

    let (space, parent, claim, unsent): (String, Option<String>, String, bool) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT space_id, parent_collection_id, claim, rev > pushed_rev
                   FROM notes WHERE id = 'n'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        })
        .unwrap();
    assert_eq!(
        (space.as_str(), parent.as_deref(), claim.as_str()),
        ("share", Some("top"), "home")
    );
    assert!(!unsent, "arriving pushed the row over the item");
    let live = db
        .with_conn(|c| Ok(mindstream_storage_core::sync_items::live(c, "note", "n")?))
        .unwrap();
    assert_eq!(live, Some(("u-new".into(), "bad".into())));
    // It stays set aside until something reads or a push writes over it.
    assert_eq!(entries(&db).len(), 1);
}

fn server_url() -> String {
    std::env::var("MINDSTREAM_TEST_SERVER_URL").unwrap_or_else(|_| "http://127.0.0.1:13735".into())
}

fn sync(db: &Db, account: &Account, username: &str) -> Result<SyncDelta, String> {
    match run(db, account, &server_url(), Some(username), None) {
        Ok(delta) => Ok(delta),
        Err(RunError::Unreachable(detail)) => panic!("server unreachable: {detail}"),
        Err(RunError::Failed(err)) => Err(err.to_string()),
    }
}

fn new_note(db: &Db, id: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO notes (id, title, body, position, created, modified, pushed_rev)
             VALUES (?1, ?1, 'body', 0, 1, 1, 0)",
            params![id],
        )?;
        Ok(())
    })
    .unwrap();
}

fn has_note(db: &Db, id: &str) -> bool {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM notes WHERE id = ?1)",
            params![id],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

fn note_title(db: &Db, id: &str) -> Option<String> {
    db.with_conn(|conn| {
        Ok(conn
            .query_row("SELECT title FROM notes WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?)
    })
    .unwrap()
}

fn signup(name: &str) -> (Account, String) {
    let username = format!("{name}-{}", uuid::Uuid::new_v4());
    let account = Account::signup_key(
        etebase::Client::new("quarantine-test", &server_url()).unwrap(),
        &etebase::User::new(&username, "test@example.com"),
        &randombytes(32),
    )
    .unwrap();
    (account, username)
}

fn vault_items(db: &Db, account: &Account) -> ItemManager {
    let vault = db
        .with_conn(|c| Ok(spaces::vault_collection(c)?))
        .unwrap()
        .unwrap();
    let cm = account.collection_manager().unwrap();
    cm.item_manager(&cm.fetch(&vault, None).unwrap()).unwrap()
}

fn note_meta() -> ItemMetadata {
    let mut meta = ItemMetadata::new();
    meta.set_item_type(Some(ITEM_TYPE_NOTE));
    meta
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_that_does_not_decode_does_not_stop_the_pull() {
    let (account, username) = signup("quarantine");

    // The first device sends a note, and something writes an item into the
    // vault that says it is a note and is not one.
    let first = open_memory_for_tests();
    new_note(&first, "good");
    sync(&first, &account, &username).unwrap();
    let im = vault_items(&first, &account);
    let mut bad = im.create(&note_meta(), b"not a note").unwrap();
    im.batch([&bad].into_iter(), None).unwrap();

    // A second device pulls everything, the item it cannot read included.
    let second = open_memory_for_tests();
    let delta = sync(&second, &account, &username).expect("one bad item stopped the pull");
    assert!(has_note(&second, "good"));
    assert_eq!(delta.report.set_aside, 1);
    assert_eq!(
        entries(&second),
        [(
            "vault".to_string(),
            bad.uid().to_string(),
            "payload".to_string(),
            Some("note".to_string())
        )]
    );

    // The cursor went past it: the next sync does not meet it again.
    let delta = sync(&second, &account, &username).unwrap();
    assert_eq!(delta.report.set_aside, 0);
    assert_eq!(entries(&second).len(), 1);

    // A later revision that reads is read.
    bad.set_content(
        &rmp_serde::to_vec_named(&super::fixtures::remote_note("fixed", None, None)).unwrap(),
    )
    .unwrap();
    im.batch([&bad].into_iter(), None).unwrap();
    sync(&second, &account, &username).unwrap();
    assert!(has_note(&second, "fixed"));
    assert!(entries(&second).is_empty());
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn every_kind_of_unreadable_item_is_set_aside() {
    let (account, username) = signup("quarantine-kinds");
    let first = open_memory_for_tests();
    new_note(&first, "good");
    sync(&first, &account, &username).unwrap();
    let im = vault_items(&first, &account);

    let mut keyless = im.create(&note_meta(), b"anything").unwrap();
    etebase::test_helpers::set_encryption_key(&mut keyless, vec![7; 72]);
    let mut no_meta = im.create(&note_meta(), b"anything").unwrap();
    no_meta.set_meta_raw(b"\xc1").unwrap();
    let mut unknown = ItemMetadata::new();
    unknown.set_item_type(Some("ms-md-from-the-future"));
    let unknown = im.create(&unknown, b"anything").unwrap();
    im.batch([&keyless, &no_meta, &unknown].into_iter(), None)
        .unwrap();

    let second = open_memory_for_tests();
    let delta = sync(&second, &account, &username).expect("an unreadable item stopped the pull");
    assert!(has_note(&second, "good"));
    assert_eq!(delta.report.set_aside, 3);
    let mut reasons: Vec<(String, String)> = entries(&second)
        .into_iter()
        .map(|(_, uid, reason, _)| (uid, reason))
        .collect();
    reasons.sort();
    let mut expected = vec![
        (keyless.uid().to_string(), "key".to_string()),
        (no_meta.uid().to_string(), "meta".to_string()),
        (unknown.uid().to_string(), "kind".to_string()),
    ];
    expected.sort();
    assert_eq!(reasons, expected);

    // A page that fits one answer goes the same way as a first pull.
    let mut later = im.create(&note_meta(), b"anything").unwrap();
    etebase::test_helpers::set_encryption_key(&mut later, vec![7; 72]);
    im.batch([&later].into_iter(), None).unwrap();
    let delta = sync(&second, &account, &username).unwrap();
    assert_eq!(delta.report.set_aside, 1);
    assert_eq!(entries(&second).len(), 4);

    // Nothing of a key that does not open can be put back.
    assert!(q::find_for_tests(&second, &account, None, keyless.uid())
        .unwrap()
        .is_none());
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_edit_that_does_not_read_is_recovered_from_history() {
    let (account, username) = signup("quarantine-recover");
    let first = open_memory_for_tests();
    new_note(&first, "plans");
    sync(&first, &account, &username).unwrap();
    let second = open_memory_for_tests();
    sync(&second, &account, &username).unwrap();

    // Someone writes over the note with something that does not read.
    let uid = first
        .with_conn(|c| {
            Ok(mindstream_storage_core::sync_items::live(
                c, "note", "plans",
            )?)
        })
        .unwrap()
        .unwrap()
        .0;
    let im = vault_items(&first, &account);
    let mut item = im.fetch(&uid, None).unwrap();
    item.set_content(b"garbage").unwrap();
    im.batch([&item].into_iter(), None).unwrap();

    // The second device keeps its copy and marks it.
    sync(&second, &account, &username).unwrap();
    assert_eq!(note_title(&second, "plans").as_deref(), Some("plans"));
    let listed = second.with_conn(q::list).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].note_id.as_deref(), Some("plans"));

    // The newest revision that reads is the one before.
    let found = q::find_for_tests(&second, &account, None, &uid)
        .unwrap()
        .expect("a readable revision");
    assert_eq!(found.label.as_deref(), Some("plans"));
    assert!(!found.current);
    q::restore_for_tests(&second, &account, None, &uid, &found.etag).unwrap();

    // Every device reads it again.
    sync(&first, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();
    assert!(entries(&first).is_empty() && entries(&second).is_empty());
    assert_eq!(note_title(&first, "plans").as_deref(), Some("plans"));

    // An edit here goes up over a revision that does not read, and ends it.
    let mut item = im.fetch(&uid, None).unwrap();
    item.set_content(b"garbage again").unwrap();
    im.batch([&item].into_iter(), None).unwrap();
    sync(&second, &account, &username).unwrap();
    assert_eq!(entries(&second).len(), 1);
    second
        .with_conn(|c| {
            c.execute("UPDATE notes SET title = 'mine' WHERE id = 'plans'", [])?;
            Ok(())
        })
        .unwrap();
    sync(&second, &account, &username).unwrap();
    assert!(entries(&second).is_empty());
    sync(&first, &account, &username).unwrap();
    assert_eq!(note_title(&first, "plans").as_deref(), Some("mine"));
    assert!(entries(&first).is_empty());
}

#[test]
fn a_queued_delete_goes_over_a_revision_that_does_not_read() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::sync_items::retiring_for_tests(
            c,
            "vault",
            "note",
            "u",
            Some("seen"),
            Some("n"),
        );
        q::set_aside(c, None, "u", "newer", Unreadable::Payload, None, false)
    })
    .unwrap();
    let etag: String = db
        .with_conn(|c| {
            Ok(
                c.query_row("SELECT etag FROM sync_items WHERE uid = 'u'", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(etag, "newer");
}

#[test]
fn a_queued_delete_still_unconfirmed_stays_so() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::sync_items::retiring_for_tests(
            c,
            "vault",
            "note",
            "u",
            None,
            Some("n"),
        );
        q::set_aside(c, None, "u", "newer", Unreadable::Payload, None, false)
    })
    .unwrap();
    let etag: Option<String> = db
        .with_conn(|c| {
            Ok(
                c.query_row("SELECT etag FROM sync_items WHERE uid = 'u'", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(etag, None);
}

#[test]
fn a_move_from_an_item_deleted_meanwhile_goes_on_as_a_new_item() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "UPDATE spaces SET collection_uid = 'vault-uid' WHERE id = 'vault'",
            [],
        )?;
        insert_note(c, "n", Some("share"), None);
        mindstream_storage_core::sync_items::retiring_for_tests(
            c,
            "vault",
            "note",
            "u",
            Some("seen"),
            Some("n"),
        );
        q::set_aside(c, None, "u", "gone", Unreadable::Meta, None, true)
    })
    .unwrap();
    let (from_space, from_uid, queued): (Option<String>, Option<String>, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT from_space, from_uid, (SELECT COUNT(*) FROM sync_items)
                   FROM notes WHERE id = 'n'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap();
    assert_eq!(
        (from_space.as_deref(), from_uid.as_deref(), queued),
        (Some("vault-uid"), Some("u"), 0)
    );
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_delete_goes_over_a_revision_whose_metadata_does_not_read() {
    let (account, username) = signup("quarantine-queued");
    let first = open_memory_for_tests();
    new_note(&first, "doomed");
    sync(&first, &account, &username).unwrap();
    let second = open_memory_for_tests();
    sync(&second, &account, &username).unwrap();

    // The first device deletes the note for good while something writes a
    // revision over it whose metadata does not read.
    let uid = first
        .with_conn(|c| {
            Ok(mindstream_storage_core::sync_items::live(
                c, "note", "doomed",
            )?)
        })
        .unwrap()
        .unwrap()
        .0;
    first
        .with_conn(|c| {
            mindstream_storage_core::sync_items::retire(c, "note", "doomed")?;
            c.execute("DELETE FROM notes WHERE id = 'doomed'", [])?;
            Ok(())
        })
        .unwrap();
    let im = vault_items(&first, &account);
    let mut item = im.fetch(&uid, None).unwrap();
    item.set_meta_raw(b"\xc1").unwrap();
    im.batch([&item].into_iter(), None).unwrap();

    sync(&first, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();
    assert!(
        !has_note(&second, "doomed"),
        "the delete went up without a type"
    );
    assert!(entries(&second).is_empty());
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_delete_that_does_not_read_keeps_the_note_until_it_is_edited_back() {
    let (account, username) = signup("quarantine-delete");
    let first = open_memory_for_tests();
    new_note(&first, "kept");
    sync(&first, &account, &username).unwrap();
    let second = open_memory_for_tests();
    sync(&second, &account, &username).unwrap();

    let uid = first
        .with_conn(|c| {
            Ok(mindstream_storage_core::sync_items::live(
                c, "note", "kept",
            )?)
        })
        .unwrap()
        .unwrap()
        .0;
    let im = vault_items(&first, &account);
    let mut item = im.fetch(&uid, None).unwrap();
    item.delete().unwrap();
    item.set_meta_raw(b"\xc1").unwrap();
    im.batch([&item].into_iter(), None).unwrap();

    sync(&second, &account, &username).unwrap();
    assert!(has_note(&second, "kept"));
    assert_eq!(entries(&second).len(), 1);

    // An edit goes up as a live note again, for every device.
    second
        .with_conn(|c| {
            c.execute("UPDATE notes SET title = 'edited' WHERE id = 'kept'", [])?;
            Ok(())
        })
        .unwrap();
    sync(&second, &account, &username).unwrap();
    assert!(entries(&second).is_empty());
    let third = open_memory_for_tests();
    sync(&third, &account, &username).unwrap();
    assert_eq!(note_title(&third, "kept").as_deref(), Some("edited"));
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn what_a_note_that_did_not_read_held_comes_when_it_reads_again() {
    let (account, username) = signup("quarantine-attachment");
    let first = open_memory_for_tests();
    new_note(&first, "pictured");
    first
        .with_conn(|c| {
            c.execute(
                "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                     content_hash, pushed_rev)
                 VALUES ('pic', 'pictured', 'image/png', x'0102', 2, 1, 1, 'h', 0)",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    sync(&first, &account, &username).unwrap();
    let uid = first
        .with_conn(|c| {
            Ok(mindstream_storage_core::sync_items::live(
                c, "note", "pictured",
            )?)
        })
        .unwrap()
        .unwrap()
        .0;
    let im = vault_items(&first, &account);
    let mut item = im.fetch(&uid, None).unwrap();
    item.set_content(b"garbage").unwrap();
    im.batch([&item].into_iter(), None).unwrap();

    // A new device has neither the note nor, for want of it, the picture.
    let fresh = open_memory_for_tests();
    sync(&fresh, &account, &username).unwrap();
    assert!(!has_note(&fresh, "pictured"));

    let found = q::find_for_tests(&first, &account, None, &uid)
        .unwrap()
        .unwrap();
    q::restore_for_tests(&first, &account, None, &uid, &found.etag).unwrap();
    sync(&fresh, &account, &username).unwrap();
    assert!(has_note(&fresh, "pictured"));
    let pictures: i64 = fresh
        .with_conn(|c| {
            Ok(
                c.query_row("SELECT COUNT(*) FROM assets WHERE id = 'pic'", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(pictures, 1, "the picture did not come with the note");
}
