//! What a sync writes into a row is not a change to send, and what the user
//! writes while it runs is. For every kind of row in one go, in the vault and
//! in a shared folder. The tests sync against a development sync server with
//! open signup: MINDSTREAM_TEST_SERVER_URL selects it.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use super::push::before_every_commit;
use super::quarantine::{shared_space, signup, sync};
use super::*;
use mindstream_storage_core::{assets, collections, favourites, notes, plugin_data, signatures};

/// The rows and deletes that wait to be sent.
fn unsent(db: &Db) -> Vec<String> {
    lines(
        db,
        "SELECT 'note ' || id FROM notes WHERE rev > pushed_rev
         UNION ALL SELECT 'folder ' || id FROM collections WHERE rev > pushed_rev
         UNION ALL SELECT 'asset ' || id FROM assets WHERE rev > pushed_rev
         UNION ALL SELECT 'signature ' || id FROM signatures WHERE rev > pushed_rev
         UNION ALL SELECT 'favourite ' || id FROM favourites WHERE rev > pushed_rev
         UNION ALL SELECT 'delete ' || kind || ' ' || uid FROM sync_items WHERE state = 'retiring'",
    )
}

/// What the user sees of every row.
fn content(db: &Db) -> Vec<String> {
    db.with_conn(plugin_data::settle).unwrap();
    lines(
        db,
        "SELECT 'note ' || id || '|' || title || '|' || body || '|' || space_id || '|'
                || IFNULL(parent_collection_id, '') || '|' || IFNULL(trashed_at, '') || '|'
                || (SELECT IFNULL(GROUP_CONCAT(tag), '')
                      FROM (SELECT tag FROM note_tags WHERE note_id = notes.id ORDER BY tag))
                || '|' || (SELECT IFNULL(GROUP_CONCAT(key || '=' || value), '')
                             FROM note_plugin_data WHERE note_id = notes.id)
           FROM notes
         UNION ALL
         SELECT 'folder ' || id || '|' || name || '|' || space_id || '|'
                || IFNULL(parent_collection_id, '') || '|' || IFNULL(trashed_at, '')
           FROM collections
         UNION ALL
         SELECT 'asset ' || id || '|' || space_id || '|' || mime_type || '|' || content_hash
           FROM assets
         UNION ALL SELECT 'signature ' || id || '|' || data FROM signatures
         UNION ALL SELECT 'favourite ' || id FROM favourites",
    )
}

/// The items this device knows, at the revision it knows.
fn items(db: &Db) -> Vec<String> {
    lines(
        db,
        "SELECT space_id || ' ' || uid || ' ' || state || ' ' || IFNULL(etag, '') FROM sync_items",
    )
}

fn lines(db: &Db, sql: &str) -> Vec<String> {
    db.with_conn(|c| {
        let mut lines: Vec<String> = c
            .prepare(sql)?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        lines.sort();
        Ok(lines)
    })
    .unwrap()
}

/// The folders and notes made by [`fill`]: in the vault, then in the share.
struct Made {
    folders: [String; 2],
    notes: [String; 2],
}

/// A folder with a note that has tags, plugin data and a picture, in the
/// vault and in the shared folder `root`, and a signature and a favourite.
fn fill(db: &Db, root: &str) -> Made {
    db.with_conn(|c| {
        let mut folders = Vec::new();
        let mut made = Vec::new();
        for (n, parent) in [None, Some(root.to_string())].into_iter().enumerate() {
            let folder = collections::create(
                c,
                collections::CreateCollection {
                    name: format!("Folder {n}"),
                    parent_collection_id: parent,
                },
            )?;
            let picture = format!("asset_{n}");
            let note = notes::create(
                c,
                notes::CreateNote {
                    title: Some(format!("Note {n}")),
                    body: Some(format!("![picture](asset:mindstream/{picture})")),
                    parent_collection_id: Some(folder.id.clone()),
                    note_kind: None,
                    tags: vec!["first".into()],
                    plugin_data: Some(plugin_data::Initial {
                        plugin_id: "plugin".into(),
                        entries: BTreeMap::from([("n".to_string(), "0".to_string())]),
                    }),
                    folio: false,
                },
            )?;
            assets::store_with_id(
                c,
                &picture,
                assets::UploadAsset {
                    owning_note_id: note.summary.id.clone(),
                    mime_type: "image/png".into(),
                    bytes: vec![n as u8; 64],
                },
            )?;
            folders.push(folder.id);
            made.push(note.summary.id);
        }
        favourites::set(c, &made[0], true)?;
        sign(c, 0)?;
        Ok(Made {
            folders: folders.try_into().unwrap(),
            notes: made.try_into().unwrap(),
        })
    })
    .unwrap()
}

fn sign(c: &Connection, n: usize) -> AppResult<()> {
    signatures::upsert(
        c,
        signatures::SaveSignature {
            id: "signature".into(),
            data: format!("stroke {n}"),
        },
    )
    .map(|_| ())
}

/// Change something about every row [`fill`] made.
fn edit(db: &Db, made: &Made, n: usize) {
    db.with_conn_mut(|c| {
        for id in &made.folders {
            collections::update(
                c,
                collections::UpdateCollection {
                    id: id.clone(),
                    name: Some(format!("Folder at {n}")),
                    parent_collection_id: None,
                    position: None,
                },
            )?;
        }
        for id in &made.notes {
            notes::update(
                c,
                notes::UpdateNote {
                    id: id.clone(),
                    title: Some(format!("Note at {n}")),
                    body: None,
                    parent_collection_id: None,
                    position: None,
                    tags: Some(vec![format!("at-{n}")]),
                    yrs_state: None,
                    base_revision: None,
                    payload_schema: None,
                },
            )?;
            plugin_data::write(c, "plugin", id, &[("n".into(), Some(n.to_string()))])?;
        }
        c.execute(
            "UPDATE assets SET mime_type = ?1, modified = ?2",
            params![format!("image/x-{n}"), now_unix_ms()],
        )?;
        favourites::set(c, &made.notes[1], n % 2 == 1)?;
        sign(c, n)
    })
    .unwrap();
}

/// Sync until this device has met every space it is told of.
fn settle(db: &Db, account: &Account, username: &str) {
    sync(db, account, username).unwrap();
    sync(db, account, username).unwrap();
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn what_a_sync_writes_is_not_sent_again() {
    let (account, username) = signup("settled");
    let here = open_memory_for_tests();
    let there = open_memory_for_tests();
    shared_space(&here, &account, &username, "s-root");
    let made = fill(&here, "s-root");
    settle(&here, &account, &username);
    assert_eq!(unsent(&here), [""; 0], "after its own push");

    settle(&there, &account, &username);
    assert_eq!(unsent(&there), [""; 0], "after another device's push");
    assert_eq!(content(&here), content(&there));
    let known = items(&here);
    assert_eq!(known, items(&there));

    // Each edits every row in turn, and the other one takes it over.
    for (n, (writer, reader)) in [(&here, &there), (&there, &here)].into_iter().enumerate() {
        edit(writer, &made, n + 1);
        settle(writer, &account, &username);
        settle(reader, &account, &username);
        assert_eq!(unsent(writer), [""; 0], "writer {n}");
        assert_eq!(unsent(reader), [""; 0], "reader {n}");
        assert_eq!(content(writer), content(reader));
        assert_eq!(items(writer), items(reader));
    }

    // What a plugin alone wrote.
    here.with_conn_mut(|c| {
        for id in &made.notes {
            plugin_data::write(c, "plugin", id, &[("n".into(), Some("\"alone\"".into()))])?;
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(unsent(&here).len(), 2);
    settle(&here, &account, &username);
    settle(&there, &account, &username);
    assert_eq!(unsent(&here), [""; 0], "after a plugin's write");
    assert_eq!(unsent(&there), [""; 0], "after another device's plugin");
    assert_eq!(content(&here), content(&there));
    assert!(content(&there).iter().any(|line| line.contains("alone")));

    // A full pull of what is all here already sends nothing either.
    let known = items(&here);
    for db in [&here, &there] {
        crate::session::reset_sync_cursors(db).unwrap();
        db.with_conn(|c| Ok(c.execute("UPDATE sync_items SET held = 0", [])?))
            .unwrap();
        settle(db, &account, &username);
        assert_eq!(unsent(db), [""; 0], "after a full pull");
        assert_eq!(items(db), known);
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_edit_made_while_a_sync_runs_is_sent() {
    let (account, username) = signup("settled-edits");
    let here = Rc::new(open_memory_for_tests());
    let there = open_memory_for_tests();
    shared_space(&here, &account, &username, "s-root");
    let made = Rc::new(fill(&here, "s-root"));
    settle(&here, &account, &username);
    settle(&there, &account, &username);

    // An edit before every request the push makes.
    let count = Rc::new(Cell::new(100));
    let on = Rc::new(Cell::new(true));
    edit(&here, &made, 99);
    {
        let (here, made, count) = (here.clone(), made.clone(), count.clone());
        before_every_commit(
            on.clone(),
            Rc::new(move || {
                count.set(count.get() + 1);
                edit(&here, &made, count.get());
            }),
        );
    }
    sync(&here, &account, &username).unwrap();
    on.set(false);
    assert!(count.get() > 104, "the push made {} requests", count.get());
    let edited = content(&here);
    assert!(edited
        .iter()
        .any(|line| line.contains(&format!("Note at {}", count.get()))));
    settle(&here, &account, &username);
    settle(&there, &account, &username);
    assert_eq!(content(&here), edited, "the sync undid an edit");
    assert_eq!(content(&there), edited, "an edit was not sent");

    // An edit between the pull's listing and its fetch, over one from there.
    edit(&there, &made, 200);
    settle(&there, &account, &username);
    {
        let (inner, made) = (here.clone(), made.clone());
        before_next_fetch(move || edit(&inner, &made, 201));
    }
    settle(&here, &account, &username);
    settle(&there, &account, &username);
    settle(&here, &account, &username);
    assert_eq!(unsent(&here), [""; 0]);
    assert_eq!(unsent(&there), [""; 0]);
    assert_eq!(content(&here), content(&there));
    let lines = content(&here);
    assert!(
        lines.iter().any(|line| line.contains("Note at 201")),
        "{lines:#?}"
    );
}
