//! An item another device wrote that this one cannot read is set aside, and
//! the rest of its space syncs on. The tests that sync run against a
//! development sync server with open signup, like the push tests beside
//! them: MINDSTREAM_TEST_SERVER_URL selects it (defaults to
//! http://127.0.0.1:13735).

use super::fixtures::{remote_folder, remote_note};
use super::*;
use crate::sync::quarantine::{self as q, Remote, Unreadable};
use mindstream_storage_core::moves::MoveKey;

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
    // An item of a kind a later version added reads well enough: the pull
    // passes it over (`later_kinds`), whatever else its metadata holds.
    let later = fake(Ok(meta_of("ms-md-something-new")), Ok(note.clone()));
    assert_eq!(
        later_kinds::later_type(&later).as_deref(),
        Some("ms-md-something-new")
    );
    let raw = rmp_serde::to_vec_named(&std::collections::BTreeMap::from([
        ("type", "ms-md-something-new"),
        ("order", "soon"),
    ]))
    .unwrap();
    assert!(later_kinds::later_type(&fake(Ok(raw), Ok(note.clone()))).is_some());
    assert!(
        later_kinds::later_type(&fake(Ok(meta_of(ITEM_TYPE_NOTE)), Ok(note.clone()))).is_none()
    );
    // Metadata that names no type at all does not read.
    let untyped = rmp_serde::to_vec_named(&ItemMeta::default()).unwrap();
    assert!(later_kinds::later_type(&fake(Ok(untyped.clone()), Ok(note.clone()))).is_none());
    assert_eq!(
        why(&fake(Ok(untyped), Ok(note.clone()))),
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
        .with_conn(|c| mindstream_storage_core::sync_items::live(c, "note", "n"))
        .unwrap();
    assert_eq!(live, Some(("u-new".into(), "bad".into())));
    // It stays set aside until something reads or a push writes over it.
    assert_eq!(entries(&db).len(), 1);
}

pub(super) fn server_url() -> String {
    std::env::var("MINDSTREAM_TEST_SERVER_URL").unwrap_or_else(|_| "http://127.0.0.1:13735".into())
}

pub(super) fn sync(db: &Db, account: &Account, username: &str) -> Result<SyncDelta, String> {
    match run(db, account, Some(username), None, &|_| {}) {
        Ok(delta) => Ok(delta),
        Err(RunError::Unreachable(detail)) => panic!("server unreachable: {detail}"),
        Err(RunError::Failed(err)) => Err(err.to_string()),
    }
}

pub(super) fn new_note(db: &Db, id: &str) {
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

pub(super) fn signup(name: &str) -> (Account, String) {
    let (account, username, _) = signup_with_key(name);
    (account, username)
}

/// [`signup`], with the key that signs a second client in.
pub(super) fn signup_with_key(name: &str) -> (Account, String, Vec<u8>) {
    let username = format!("{name}-{}", uuid::Uuid::new_v4());
    let key = randombytes(32);
    let account = Account::signup_key(
        crate::server::client_for(&server_url(), "quarantine-test").unwrap(),
        &etebase::User::new(&username, "test@example.com"),
        &key,
    )
    .unwrap();
    (account, username, key)
}

pub(super) fn vault_items(db: &Db, account: &Account) -> ItemManager {
    let vault = db.with_conn(spaces::vault_collection).unwrap().unwrap();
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
    // The item of a kind a later version added is not one of them.
    assert_eq!(delta.report.set_aside, 2);
    let mut reasons: Vec<(String, String)> = entries(&second)
        .into_iter()
        .map(|(_, uid, reason, _)| (uid, reason))
        .collect();
    reasons.sort();
    let mut expected = vec![
        (keyless.uid().to_string(), "key".to_string()),
        (no_meta.uid().to_string(), "meta".to_string()),
    ];
    expected.sort();
    assert_eq!(reasons, expected);

    // A page that fits one answer goes the same way as a first pull.
    let mut later = im.create(&note_meta(), b"anything").unwrap();
    etebase::test_helpers::set_encryption_key(&mut later, vec![7; 72]);
    im.batch([&later].into_iter(), None).unwrap();
    let delta = sync(&second, &account, &username).unwrap();
    assert_eq!(delta.report.set_aside, 1);
    assert_eq!(entries(&second).len(), 3);
    assert!(entries(&second)
        .iter()
        .all(|(_, uid, ..)| uid != unknown.uid()));

    // Nothing of a key that does not open can be put back.
    assert!(q::find_readable(&second, &account, None, keyless.uid())
        .unwrap()
        .is_none());
}

fn passed_over(db: &Db) -> Option<String> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT passed_over FROM spaces WHERE id = 'vault'",
            [],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn items_of_a_kind_this_build_does_not_know_wait_quietly_for_one_that_does() {
    let (account, username) = signup("later-kind");
    let first = open_memory_for_tests();
    for id in ["kept", "edited", "gone"] {
        new_note(&first, id);
    }
    sync(&first, &account, &username).unwrap();
    let live = |id: &str| {
        first
            .with_conn(|c| mindstream_storage_core::sync_items::live(c, "note", id))
            .unwrap()
            .unwrap()
    };
    let (kept_uid, kept_etag) = live("kept");

    // A build that does not know notes yet passes them over without a word
    // and sends nothing for them.
    let second = open_memory_for_tests();
    super::build_without(&[ITEM_TYPE_NOTE]);
    let delta = sync(&second, &account, &username).unwrap();
    assert_eq!(delta.report.set_aside, 0);
    assert!(entries(&second).is_empty());
    assert!(!has_note(&second, "kept"));
    assert_eq!(passed_over(&second).as_deref(), Some(r#"["ms-md-note"]"#));

    // An edit and a delete for good pass the same way.
    first
        .with_conn(|c| {
            c.execute(
                "UPDATE notes SET title = 'edited later' WHERE id = 'edited'",
                [],
            )?;
            mindstream_storage_core::notes::purge(c, "gone")?;
            Ok(())
        })
        .unwrap();
    sync(&first, &account, &username).unwrap();
    let delta = sync(&second, &account, &username).unwrap();
    assert_eq!(delta.report.set_aside, 0);
    assert!(entries(&second).is_empty());
    let item = vault_items(&first, &account)
        .fetch(&kept_uid, None)
        .unwrap();
    assert_eq!(
        item.etag(),
        kept_etag,
        "the build pushed over an item it does not know"
    );

    // A build that knows notes finds them, as they are now.
    super::build_without(&[]);
    sync(&second, &account, &username).unwrap();
    assert!(has_note(&second, "kept"));
    assert_eq!(
        note_title(&second, "edited").as_deref(),
        Some("edited later")
    );
    assert!(!has_note(&second, "gone"));
    assert_eq!(passed_over(&second), None);
    assert!(entries(&second).is_empty());
}

#[test]
fn a_build_that_knows_a_passed_over_kind_pulls_that_space_from_the_start() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO account (id, server_url, username, stoken) VALUES (1, 'u', 'n', 'acc')",
            [],
        )?;
        c.execute(
            "UPDATE spaces SET stoken = 'vault-cursor' WHERE id = 'vault'",
            [],
        )?;
        spaces::for_tests(c, Some("share"));
        c.execute(
            "UPDATE spaces SET stoken = 'share-cursor' WHERE id = 'share'",
            [],
        )?;
        later_kinds::pass_over(c, None, "ms-md-template")?;
        later_kinds::pass_over(c, None, "ms-md-template")?;
        later_kinds::pass_over(c, Some("share"), "ms-md-later")?;
        Ok(())
    })
    .unwrap();
    let state = || -> Vec<(String, Option<String>, Option<String>)> {
        db.with_conn(|c| {
            let mut stmt = c.prepare("SELECT id, stoken, passed_over FROM spaces ORDER BY id")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .unwrap()
    };
    let before = state();
    assert_eq!(before[1].2.as_deref(), Some(r#"["ms-md-template"]"#));

    // Neither type is known: nothing moves.
    assert_eq!(db.with_conn(later_kinds::known_now).unwrap(), 0);
    assert_eq!(state(), before);
    assert_eq!(load_account_cursor(&db).unwrap().as_deref(), Some("acc"));

    // A build that knows one of the vault's.
    db.with_conn(|c| {
        c.execute(
            "UPDATE spaces SET passed_over = '[\"ms-md-template\",\"ms-md-note\"]' WHERE id = 'vault'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(db.with_conn(later_kinds::known_now).unwrap(), 1);
    assert_eq!(
        state(),
        [before[0].clone(), ("vault".to_string(), None, None),]
    );
    assert_eq!(load_account_cursor(&db).unwrap(), None);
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
        .with_conn(|c| mindstream_storage_core::sync_items::live(c, "note", "plans"))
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
    let found = q::find_readable(&second, &account, None, &uid)
        .unwrap()
        .expect("a readable revision");
    assert_eq!(found.label.as_deref(), Some("plans"));
    assert!(!found.current);
    q::restore(&second, &account, None, &uid, &found.etag).unwrap();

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
fn a_move_queued_from_an_item_deleted_meanwhile_waits_for_its_rival() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        insert_note(c, "n", Some("share"), None);
        insert_note(c, "gone", None, None);
        mindstream_storage_core::sync_items::retiring_for_tests(
            c,
            "vault",
            "note",
            "u",
            Some("seen"),
            Some("n"),
        );
        c.execute(
            "INSERT INTO sync_items (space_id, uid, kind, state, row_id, etag, deleted_at)
             VALUES ('vault', 'v', 'note', 'retiring', 'gone', 'seen', 5)",
            [],
        )?;
        q::set_aside(c, None, "u", "x", Unreadable::Meta, None, true)?;
        q::set_aside(c, None, "v", "y", Unreadable::Meta, None, true)
    })
    .unwrap();
    // The move stays queued for the item the delete went with to meet it
    // (`claim::pending_source`). The delete for good has nothing left.
    let queued: Vec<String> = db
        .with_conn(|c| {
            let mut stmt = c.prepare("SELECT uid FROM sync_items ORDER BY uid")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .unwrap();
    assert_eq!(queued, ["u"]);
}

#[test]
fn a_move_that_would_go_on_from_an_unreadable_item_gives_way_to_it() {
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
        spaces::share_for_tests(c, "mine", Some("admin"), Some("me"), true)?;
        insert_note(c, "n", Some("mine"), None);
        // Queued to go on from the item the other move made, which has not
        // said it is this row and cannot: it does not read.
        mindstream_storage_core::sync_items::retiring_for_tests(
            c,
            "share",
            "note",
            "x",
            None,
            Some("n"),
        );
        q::set_aside(
            c,
            Some("share"),
            "x",
            "bad",
            Unreadable::Payload,
            None,
            false,
        )
    })
    .unwrap();

    q::arrive_where_awaited(&db).unwrap();

    assert_eq!(space_of(&db, "n").as_deref(), Some("share"));
    let live = db
        .with_conn(|c| mindstream_storage_core::sync_items::live(c, "note", "n"))
        .unwrap();
    assert_eq!(live, Some(("x".into(), "bad".into())));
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
        .with_conn(|c| mindstream_storage_core::sync_items::live(c, "note", "doomed"))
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
        .with_conn(|c| mindstream_storage_core::sync_items::live(c, "note", "kept"))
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
        .with_conn(|c| mindstream_storage_core::sync_items::live(c, "note", "pictured"))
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

    let found = q::find_readable(&first, &account, None, &uid)
        .unwrap()
        .unwrap();
    q::restore(&first, &account, None, &uid, &found.etag).unwrap();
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

/// A shared folder of `account`, with its top folder `root` on `db`.
pub(super) fn shared_space(db: &Db, account: &Account, username: &str, root: &str) -> String {
    use crate::sharing::{ShareManifest, COLLECTION_TYPE_SHARED};
    let manifest = ShareManifest {
        root_folder_id: root.into(),
    };
    let cm = account.collection_manager().unwrap();
    let space = cm
        .create(
            COLLECTION_TYPE_SHARED,
            &ItemMetadata::new(),
            &serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
    cm.upload(&space, None).unwrap();
    let scope = space.uid().to_string();
    db.with_conn(|conn| {
        spaces::share_for_tests(conn, &scope, Some("admin"), Some(username), true)?;
        conn.execute(
            "INSERT INTO collections (id, name, created, modified, pushed_rev, space_id, anchor)
             VALUES (?1, ?1, 1, 1, 0, ?2, 1)",
            params![root, scope],
        )?;
        Ok(())
    })
    .unwrap();
    scope
}

/// `owner` invites `member` to the shared folder `scope`, who accepts.
pub(super) fn join(
    owner: &Account,
    scope: &str,
    member: &Account,
    member_name: &str,
    access: CollectionAccessLevel,
) -> Collection {
    let cm = owner.collection_manager().unwrap();
    let collection = cm.fetch(scope, None).unwrap();
    let invitations = owner.invitation_manager().unwrap();
    let profile = invitations.fetch_user_profile(member_name).unwrap();
    invitations
        .invite(&collection, member_name, profile.pubkey(), access)
        .unwrap();
    let incoming = member.invitation_manager().unwrap();
    let invitation = incoming
        .list_incoming(None)
        .unwrap()
        .data()
        .first()
        .cloned()
        .unwrap();
    incoming.accept(&invitation).unwrap();
    collection
}

pub(super) fn space_of(db: &Db, id: &str) -> Option<String> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT space_id FROM notes WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?)
    })
    .unwrap()
}

pub(super) fn move_note(db: &Db, id: &str, folder: Option<&str>) {
    db.with_conn_mut(|c| {
        crate::tree_batch::move_many_items(
            c,
            vec![crate::tree_batch::TreeItemRef::Note { id: id.into() }],
            folder.map(str::to_string),
        )
    })
    .unwrap();
}

/// The live items the server has for the note `id`, as (space, uid).
pub(super) fn live_items_of(account: &Account, spaces: &[&str], id: &str) -> Vec<(String, String)> {
    let cm = account.collection_manager().unwrap();
    let mut found = Vec::new();
    for space in spaces {
        let im = cm.item_manager(&cm.fetch(space, None).unwrap()).unwrap();
        for item in im.list(None).unwrap().data() {
            if item.is_deleted() {
                continue;
            }
            let named = item
                .content()
                .ok()
                .and_then(|raw| NotePayload::pulled(&raw).ok())
                .is_some_and(|payload| payload.id == id);
            if named {
                found.push((space.to_string(), item.uid().to_string()));
            }
        }
    }
    found
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn two_moves_from_a_delete_that_does_not_read_end_in_one_place() {
    for second_is_later in [true, false] {
        let (account, username) = signup("quarantine-two-moves");
        let first = open_memory_for_tests();
        let a = shared_space(&first, &account, &username, "a-root");
        let b = shared_space(&first, &account, &username, "b-root");
        new_note(&first, "n");
        sync(&first, &account, &username).unwrap();
        // The second device moves the note too. The third has it and misses
        // both moves.
        let second = open_memory_for_tests();
        let third = open_memory_for_tests();
        for device in [&second, &third] {
            sync(device, &account, &username).unwrap();
            sync(device, &account, &username).unwrap();
            assert_eq!(space_of(device, "n").as_deref(), Some("vault"));
        }
        let from = first
            .with_conn(|c| mindstream_storage_core::sync_items::live(c, "note", "n"))
            .unwrap()
            .unwrap()
            .0;

        // Apart, one device moves the vault note into A and the other into
        // B. The order of the two moves, not of their syncs, says which is
        // later.
        move_note(&first, "n", Some("a-root"));
        move_note(&second, "n", Some("b-root"));
        let now = mindstream_storage_core::time::now_ms();
        let (first_at, second_at) = if second_is_later {
            (now - 2_000, now - 1_000)
        } else {
            (now - 1_000, now - 2_000)
        };
        for (db, at) in [(&first, first_at), (&second, second_at)] {
            db.with_conn(|c| {
                c.execute("UPDATE notes SET moved_at = ?1 WHERE id = 'n'", params![at])?;
                Ok(())
            })
            .unwrap();
        }

        // The first device's move goes up, and its delete of the vault item
        // stops reading.
        sync(&first, &account, &username).unwrap();
        let im = vault_items(&first, &account);
        let mut gone = im.fetch(&from, None).unwrap();
        assert!(gone.is_deleted());
        gone.set_meta_raw(b"\xc1").unwrap();
        im.batch([&gone].into_iter(), None).unwrap();

        for _ in 0..4 {
            sync(&second, &account, &username).unwrap();
            sync(&first, &account, &username).unwrap();
        }
        for _ in 0..4 {
            sync(&third, &account, &username).unwrap();
        }
        let fourth = open_memory_for_tests();
        sync(&fourth, &account, &username).unwrap();
        sync(&fourth, &account, &username).unwrap();

        let winner = if second_is_later { &b } else { &a };
        for (name, db) in [
            ("first", &first),
            ("second", &second),
            ("third", &third),
            ("fourth", &fourth),
        ] {
            assert_eq!(
                space_of(db, "n").as_ref(),
                Some(winner),
                "{name} has the note elsewhere (second later: {second_is_later})"
            );
        }
        let live = live_items_of(&account, &[&a, &b], "n");
        assert_eq!(
            live.iter().map(|(space, _)| space).collect::<Vec<_>>(),
            [winner],
            "the server has the note in {live:?} (second later: {second_is_later})"
        );
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_move_from_a_delete_no_item_follows_goes_up_one_sync_later() {
    let (account, username) = signup("quarantine-lone-move");
    let first = open_memory_for_tests();
    let a = shared_space(&first, &account, &username, "a-root");
    new_note(&first, "n");
    sync(&first, &account, &username).unwrap();
    let second = open_memory_for_tests();
    sync(&second, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();
    let from = first
        .with_conn(|c| mindstream_storage_core::sync_items::live(c, "note", "n"))
        .unwrap()
        .unwrap()
        .0;

    // The second device moves the note into A while the vault item is
    // deleted by a revision that does not read and that no item follows.
    move_note(&second, "n", Some("a-root"));
    let im = vault_items(&first, &account);
    let mut gone = im.fetch(&from, None).unwrap();
    gone.delete().unwrap();
    gone.set_meta_raw(b"\xc1").unwrap();
    im.batch([&gone].into_iter(), None).unwrap();

    // The sync that meets the delete may have listed its spaces before an
    // item that came from it was made, so the move waits one sync.
    sync(&second, &account, &username).unwrap();
    assert!(live_items_of(&account, &[&a], "n").is_empty());
    sync(&second, &account, &username).unwrap();
    assert_eq!(live_items_of(&account, &[&a], "n").len(), 1);
    assert_eq!(space_of(&second, "n").as_ref(), Some(&a));
}

/// A device that missed both moves, the first one's delete unreadable,
/// follows the second whichever of the two deletes it meets first, and
/// across syncs. Only a delete that came from the row's own item counts.
#[test]
fn a_row_that_missed_a_move_out_of_an_unreadable_delete_follows_the_next() {
    let setup = || {
        let db = open_memory_for_tests();
        db.with_conn(|c| {
            c.execute(
                "UPDATE spaces SET collection_uid = 'vault-uid' WHERE id = 'vault'",
                [],
            )?;
            spaces::share_for_tests(c, "a", Some("admin"), Some("me"), true)?;
            spaces::share_for_tests(c, "b", Some("admin"), Some("me"), true)?;
            insert_note(c, "n", None, None);
            mindstream_storage_core::sync_items::live_for_tests(c, "notes", "n", "u", "e");
            Ok(())
        })
        .unwrap();
        db
    };
    let unreadable = |c: &Connection| {
        q::set_aside(
            c,
            None,
            "u",
            "x",
            Unreadable::Meta,
            Some(ItemKind::Note),
            true,
        )
    };
    let fate = |from: &str| Fate {
        came_from: Some(Link {
            space: "vault-uid".into(),
            uid: from.into(),
        }),
        moved_to: Some(Link {
            space: "b".into(),
            uid: "b1".into(),
        }),
        order: Some(MoveKey {
            moved_at: 5,
            ..Default::default()
        }),
        row: Some("n".into()),
    };
    let claim_b1 = |db: &Db| {
        db.with_conn(|c| {
            may_write(
                c,
                "notes",
                "n",
                "b1",
                Some("b"),
                Some(&Link {
                    space: "a".into(),
                    uid: "a1".into(),
                }),
                &Default::default(),
                2,
                "etag",
            )
        })
        .unwrap()
    };
    for (from, unreadable_first, wanted) in [
        ("u", true, Claim::Write),
        ("u", false, Claim::Write),
        ("other", true, Claim::Refuse),
        ("other", false, Claim::Refuse),
    ] {
        let db = setup();
        db.with_conn(|c| {
            if unreadable_first {
                unreadable(c)?;
                apply_remote_delete(c, "notes", "a1", Some("a"), &fate(from))?;
            } else {
                apply_remote_delete(c, "notes", "a1", Some("a"), &fate(from))?;
                // A sync ends in between.
                forget_moves_seen(c, true)?;
                unreadable(c)?;
            }
            // The sync ends before B is pulled.
            forget_moves_seen(c, true)
        })
        .unwrap();
        assert_eq!(
            claim_b1(&db),
            wanted,
            "from {from}, unreadable first: {unreadable_first}"
        );
        if wanted == Claim::Refuse {
            assert_eq!(space_of(&db, "n").as_deref(), Some("vault"));
        }
    }
}
