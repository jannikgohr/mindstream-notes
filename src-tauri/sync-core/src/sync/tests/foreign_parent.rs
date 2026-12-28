//! A pulled item names a folder only in its own space. The tests sync
//! against a development sync server with open signup, like the quarantine
//! tests whose helpers they use: MINDSTREAM_TEST_SERVER_URL selects it.

use super::fixtures::{remote_folder, remote_note};
use super::quarantine::{live_items_of, move_note, new_note, shared_space, signup, sync};
use super::*;

fn new_folder(db: &Db, id: &str, parent: Option<&str>) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO collections (id, name, parent_collection_id, created, modified, pushed_rev)
             VALUES (?1, ?1, ?2, 1, 1, 0)",
            params![id, parent],
        )?;
        Ok(())
    })
    .unwrap();
}

/// Where the row `id` of `table` is: its space and its folder.
fn place(db: &Db, table: &str, id: &str) -> Option<(String, Option<String>)> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT space_id, parent_collection_id FROM {table} WHERE id = ?1"),
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
    })
    .unwrap()
}

fn attachment_spaces(db: &Db, id: &str) -> Vec<String> {
    db.with_conn(|c| {
        let mut stmt = c.prepare("SELECT space_id FROM assets WHERE id = ?1 ORDER BY space_id")?;
        let rows = stmt.query_map(params![id], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
    .unwrap()
}

fn unsent(db: &Db, table: &str, id: &str) -> bool {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT rev > pushed_rev FROM {table} WHERE id = ?1"),
            params![id],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

/// Write an item into the space `space` as any member with write access
/// could.
fn put(account: &Account, space: &str, kind: &str, content: Vec<u8>) {
    let cm = account.collection_manager().unwrap();
    let im = cm.item_manager(&cm.fetch(space, None).unwrap()).unwrap();
    let mut meta = ItemMetadata::new();
    meta.set_item_type(Some(kind));
    let item = im.create(&meta, &content).unwrap();
    im.batch([&item].into_iter(), None).unwrap();
}

/// The live items of `space` and what each says it is.
fn live_rows(account: &Account, space: &str) -> Vec<(String, String, Option<String>)> {
    let cm = account.collection_manager().unwrap();
    let im = cm.item_manager(&cm.fetch(space, None).unwrap()).unwrap();
    let mut rows = Vec::new();
    for item in im.list(None).unwrap().data() {
        if item.is_deleted() {
            continue;
        }
        let raw = item.content().unwrap();
        let row = if let Ok(p) = NotePayload::pulled(&raw) {
            ("note".to_string(), p.id, p.parent_folder_id)
        } else if let Ok(p) = FolderPayload::pulled(&raw) {
            ("folder".to_string(), p.id, p.parent_folder_id)
        } else {
            let p: AssetPayload = rmp_serde::from_slice(&raw).unwrap();
            ("asset".to_string(), p.id, Some(p.owning_note_id))
        };
        rows.push(row);
    }
    rows.sort();
    rows
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_shared_row_that_names_a_vault_folder_stays_in_the_share() {
    let (account, username) = signup("foreign-parent");
    let victim = open_memory_for_tests();
    let share = shared_space(&victim, &account, &username, "s-root");
    new_folder(&victim, "v", None);
    sync(&victim, &account, &username).unwrap();
    let vault = victim.with_conn(spaces::vault_collection).unwrap().unwrap();

    // A member of the share who knows the id of a folder in the victim's
    // vault files into it: a note, a folder with a subtree, and a note
    // with an attachment.
    let item = |p: &NotePayload| rmp_serde::to_vec_named(p).unwrap();
    put(
        &account,
        &share,
        ITEM_TYPE_NOTE,
        item(&remote_note("n", Some("v"), None)),
    );
    for folder in [
        remote_folder("a", Some("v"), "A"),
        remote_folder("a-sub", Some("a"), "A sub"),
    ] {
        put(
            &account,
            &share,
            ITEM_TYPE_FOLDER,
            rmp_serde::to_vec_named(&folder).unwrap(),
        );
    }
    put(
        &account,
        &share,
        ITEM_TYPE_NOTE,
        item(&remote_note("a-note", Some("a-sub"), None)),
    );
    put(
        &account,
        &share,
        ITEM_TYPE_NOTE,
        item(&remote_note("pic-note", Some("v"), None)),
    );
    let pic = AssetPayload {
        id: "pic".into(),
        owning_note_id: "pic-note".into(),
        mime_type: "image/png".into(),
        bytes: b"png".to_vec(),
        size: 3,
        created: 1,
        modified: 1,
        unknown: Default::default(),
    };
    put(
        &account,
        &share,
        ITEM_TYPE_ASSET,
        rmp_serde::to_vec_named(&pic).unwrap(),
    );

    sync(&victim, &account, &username).unwrap();
    sync(&victim, &account, &username).unwrap();

    // The victim has all of it in the share: what named the vault folder at
    // the top, the rest where it was put.
    let top = (share.clone(), Some("s-root".to_string()));
    for id in ["n", "pic-note"] {
        assert_eq!(place(&victim, "notes", id), Some(top.clone()), "note {id}");
        assert!(!unsent(&victim, "notes", id), "note {id} goes up again");
    }
    assert_eq!(place(&victim, "collections", "a"), Some(top.clone()));
    assert!(!unsent(&victim, "collections", "a"));
    assert_eq!(
        place(&victim, "collections", "a-sub"),
        Some((share.clone(), Some("a".into())))
    );
    assert_eq!(
        place(&victim, "notes", "a-note"),
        Some((share.clone(), Some("a-sub".into())))
    );
    assert_eq!(
        attachment_spaces(&victim, "pic"),
        std::slice::from_ref(&share)
    );

    // The server still has every row in the share, as its author wrote it,
    // and the vault holds only the victim's folder.
    let in_share = live_rows(&account, &share);
    for (kind, id, parent) in [
        ("note", "n", "v"),
        ("folder", "a", "v"),
        ("folder", "a-sub", "a"),
        ("note", "a-note", "a-sub"),
        ("note", "pic-note", "v"),
        ("asset", "pic", "pic-note"),
    ] {
        let row = (kind.to_string(), id.to_string(), Some(parent.to_string()));
        assert!(in_share.contains(&row), "{row:?} not live in {in_share:?}");
    }
    assert_eq!(
        live_rows(&account, &vault),
        [("folder".to_string(), "v".to_string(), None)]
    );

    // Another member's device shows them at the top of the share too.
    let other = open_memory_for_tests();
    sync(&other, &account, &username).unwrap();
    sync(&other, &account, &username).unwrap();
    for id in ["n", "pic-note"] {
        assert_eq!(place(&other, "notes", id), Some(top.clone()), "note {id}");
    }
    assert_eq!(place(&other, "collections", "a"), Some(top));
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_put_into_a_folder_another_device_shares_follows_it() {
    let (account, username) = signup("foreign-parent-follow");
    let first = open_memory_for_tests();
    let share = shared_space(&first, &account, &username, "s-root");
    new_folder(&first, "f", None);
    sync(&first, &account, &username).unwrap();
    let vault = first.with_conn(spaces::vault_collection).unwrap().unwrap();
    let second = open_memory_for_tests();
    sync(&second, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();

    // The first device shares the folder before it hears of the note the
    // second filed into it meanwhile.
    first
        .with_conn_mut(|c| {
            crate::tree_batch::move_many_items(
                c,
                vec![crate::tree_batch::TreeItemRef::Folder { id: "f".into() }],
                Some("s-root".into()),
            )
        })
        .unwrap();
    new_note(&second, "late");
    move_note(&second, "late", Some("f"));
    sync(&second, &account, &username).unwrap();

    // Its move carries the note along, as it would have, had the note been
    // there when it was made, and the second device follows.
    sync(&first, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();
    for (name, db) in [("first", &first), ("second", &second)] {
        assert_eq!(
            place(db, "notes", "late"),
            Some((share.clone(), Some("f".into()))),
            "{name}"
        );
    }
    let live = live_items_of(&account, &[&vault, &share], "late");
    assert_eq!(
        live.iter().map(|(space, _)| space).collect::<Vec<_>>(),
        [&share],
        "{live:?}"
    );
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_another_device_never_saw_stays_in_its_folder_when_sharing_stops() {
    let (account, username) = signup("foreign-parent-stop");
    let first = open_memory_for_tests();
    let share = shared_space(&first, &account, &username, "s-root");
    sync(&first, &account, &username).unwrap();
    let second = open_memory_for_tests();
    sync(&second, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();

    // The first device files a note into the shared folder and stops
    // sharing it before the second hears of the note.
    new_note(&first, "unseen");
    move_note(&first, "unseen", Some("s-root"));
    sync(&first, &account, &username).unwrap();
    first
        .with_conn(|c| {
            c.execute("UPDATE collections SET anchor = 0 WHERE id = 's-root'", [])?;
            crate::sharing::rehome_folder_subtree(c, "s-root", None)
        })
        .unwrap();
    let cm = account.collection_manager().unwrap();
    let mut collection = cm.fetch(&share, None).unwrap();
    collection.delete().unwrap();
    cm.upload(&collection, None).unwrap();
    sync(&first, &account, &username).unwrap();

    sync(&second, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();
    for (name, db) in [("first", &first), ("second", &second)] {
        assert_eq!(
            place(db, "notes", "unseen"),
            Some(("vault".into(), Some("s-root".into()))),
            "{name}"
        );
    }
}

/// A sync that stops where it would put a row into the folder `s-root`.
fn sync_cut_off_before_filing(db: &Db, account: &Account, username: &str) {
    db.with_conn(|c| {
        Ok(c.execute_batch(
            "CREATE TRIGGER cut_note BEFORE UPDATE OF parent_collection_id ON notes
             WHEN NEW.parent_collection_id = 's-root'
             BEGIN SELECT RAISE(ABORT, 'cut off'); END;
             CREATE TRIGGER cut_folder BEFORE UPDATE OF parent_collection_id ON collections
             WHEN NEW.parent_collection_id = 's-root'
             BEGIN SELECT RAISE(ABORT, 'cut off'); END;",
        )?)
    })
    .unwrap();
    let cut = sync(db, account, username);
    assert!(cut.is_err_and(|e| e.contains("cut off")));
    db.with_conn(|c| Ok(c.execute_batch("DROP TRIGGER cut_note; DROP TRIGGER cut_folder;")?))
        .unwrap();
}

/// The app stops after a pull saved what it brought and before the rows
/// whose folder came later went into it. The next syncs still file them.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_sync_cut_off_before_it_files_a_row_files_it_later() {
    let (account, username) = signup("foreign-parent-cut");
    let first = open_memory_for_tests();
    let share = shared_space(&first, &account, &username, "s-root");
    sync(&first, &account, &username).unwrap();
    let second = open_memory_for_tests();
    sync(&second, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();

    new_note(&first, "unseen");
    move_note(&first, "unseen", Some("s-root"));
    new_folder(&first, "unseen-sub", Some("s-root"));
    sync(&first, &account, &username).unwrap();
    first
        .with_conn(|c| {
            c.execute("UPDATE collections SET anchor = 0 WHERE id = 's-root'", [])?;
            crate::sharing::rehome_folder_subtree(c, "s-root", None)
        })
        .unwrap();
    let cm = account.collection_manager().unwrap();
    let mut collection = cm.fetch(&share, None).unwrap();
    collection.delete().unwrap();
    cm.upload(&collection, None).unwrap();
    sync(&first, &account, &username).unwrap();

    sync_cut_off_before_filing(&second, &account, &username);
    sync(&second, &account, &username).unwrap();
    for (table, id) in [("notes", "unseen"), ("collections", "unseen-sub")] {
        assert_eq!(
            place(&second, table, id),
            Some(("vault".into(), Some("s-root".into()))),
            "{id}"
        );
        assert!(!unsent(&second, table, id), "{id} goes up again");
    }
}

/// The same, where the folder itself does not come with the pull that
/// brings the note: it is here, in a share that is gone.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_sync_cut_off_files_a_row_whose_folder_a_lost_share_gives_back() {
    let (account, username) = signup("foreign-parent-lost");
    let db = open_memory_for_tests();
    let share = shared_space(&db, &account, &username, "s-root");
    new_note(&db, "mine");
    sync(&db, &account, &username).unwrap();
    let vault = db.with_conn(spaces::vault_collection).unwrap().unwrap();

    let note = remote_note("late", Some("s-root"), None);
    put(
        &account,
        &vault,
        ITEM_TYPE_NOTE,
        rmp_serde::to_vec_named(&note).unwrap(),
    );
    let cm = account.collection_manager().unwrap();
    let mut collection = cm.fetch(&share, None).unwrap();
    collection.delete().unwrap();
    cm.upload(&collection, None).unwrap();

    sync_cut_off_before_filing(&db, &account, &username);
    sync(&db, &account, &username).unwrap();
    assert_eq!(
        place(&db, "notes", "late"),
        Some(("vault".into(), Some("s-root".into())))
    );
}

/// A shared folder whose collection has the uid the vault's rows are filed
/// under. Mindstream's server refuses to make one, so this one is put
/// together here, as another server could list it.
fn shared_folder_named_vault(cm: &CollectionManager) -> Collection {
    use crate::sharing::{ShareManifest, COLLECTION_TYPE_SHARED};
    let manifest = ShareManifest {
        root_folder_id: "s-root".into(),
    };
    let made = cm
        .create(
            COLLECTION_TYPE_SHARED,
            &ItemMetadata::new(),
            &serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
    let (version, saved): (u8, Vec<u8>) =
        rmp_serde::from_slice(&cm.cache_save(&made).unwrap()).unwrap();
    // The collection starts with its item, and that with its uid.
    let mut collection: Vec<rmpv::Value> = rmp_serde::from_slice(&saved).unwrap();
    let rmpv::Value::Array(item) = &mut collection[0] else {
        panic!("the saved shape changed");
    };
    assert_eq!(item[0].as_str(), Some(made.uid()));
    item[0] = spaces::VAULT.into();
    let saved = rmp_serde::to_vec(&collection).unwrap();
    cm.cache_load(&rmp_serde::to_vec(&(version, saved)).unwrap())
        .unwrap()
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_shared_folder_with_the_vaults_id_is_left_alone() {
    let (account, username) = signup("share-named-vault");
    let db = open_memory_for_tests();
    new_note(&db, "mine");
    sync(&db, &account, &username).unwrap();
    let cm = account.collection_manager().unwrap();
    let changes = Changes {
        full: false,
        vault: Vec::new(),
        shared: vec![shared_folder_named_vault(&cm)],
        removed: Vec::new(),
        stoken: None,
    };
    assert_eq!(changes.shared[0].uid(), "vault");

    let pulled = scopes::pull_scopes(
        &db,
        &account,
        &cm,
        &changes,
        &mut SyncDelta::default(),
        Some(&username),
        &mut Vec::new(),
        None,
        &|_| {},
    )
    .unwrap();

    assert!(pulled.complete, "every sync would list everything again");
    assert!(pulled.open.is_empty());
    assert_eq!(place(&db, "notes", "mine"), Some(("vault".into(), None)));
}
