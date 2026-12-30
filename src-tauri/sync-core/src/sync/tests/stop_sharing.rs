//! Stopping a share against a development sync server with open signup:
//! MINDSTREAM_TEST_SERVER_URL selects it, as for the quarantine tests.

use super::quarantine::{join, server_url, shared_space, signup, sync};
use super::*;
use crate::session::Session;

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_refused_delete_leaves_the_folder_shared() {
    let (owner, owner_name) = signup("stop-sharing-owner");
    let (member, member_name) = signup("stop-sharing-member");
    let owner_db = open_memory_for_tests();
    let scope = shared_space(&owner_db, &owner, &owner_name, "top");
    sync(&owner_db, &owner, &owner_name).unwrap();

    // A read-only member whose device takes the folder for its own: the
    // server refuses its delete of the collection, as it refuses any
    // delete that does not go through.
    join(
        &owner,
        &scope,
        &member,
        &member_name,
        CollectionAccessLevel::ReadOnly,
    );
    let cm = owner.collection_manager().unwrap();

    let db = open_memory_for_tests();
    db.with_conn(|conn| {
        spaces::share_for_tests(conn, &scope, Some("admin"), Some(&member_name), true)?;
        conn.execute(
            "INSERT INTO collections (id, name, created, modified, pushed_rev, space_id, anchor)
             VALUES ('top', 'top', 1, 1, 0, ?1, 1)",
            params![scope],
        )?;
        Ok(())
    })
    .unwrap();

    let server = server_url();
    let session = Session {
        db: &db,
        account: &member,
        server_url: &server,
        username: &member_name,
    };
    let result = crate::sharing::stop_sharing_synced(&session, "top");

    let err = result.unwrap_err().to_string();
    assert!(err.contains(&format!("delete {scope}")), "{err}");
    let (space, anchor): (String, bool) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT space_id, anchor FROM collections WHERE id = 'top'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(
        (space.as_str(), anchor),
        (scope.as_str(), true),
        "still shared"
    );
    assert!(!cm.fetch(&scope, None).unwrap().is_deleted());
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn stopping_a_share_deletes_the_collection_and_keeps_the_folder() {
    let (owner, owner_name) = signup("stop-sharing");
    let db = open_memory_for_tests();
    let scope = shared_space(&db, &owner, &owner_name, "top");
    let cm = owner.collection_manager().unwrap();
    let mut named = cm.fetch(&scope, None).unwrap();
    named
        .set_meta(ItemMetadata::new().set_name(Some("top")))
        .unwrap();
    cm.upload(&named, None).unwrap();
    sync(&db, &owner, &owner_name).unwrap();

    let server = server_url();
    let session = Session {
        db: &db,
        account: &owner,
        server_url: &server,
        username: &owner_name,
    };
    crate::sharing::stop_sharing_synced(&session, "top").unwrap();

    let (space, anchor): (String, bool) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT space_id, anchor FROM collections WHERE id = 'top'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!((space.as_str(), anchor), ("vault", false));
    let gone = cm.fetch(&scope, None).unwrap();
    assert!(gone.is_deleted());
    // A long name would keep the owner from doing this on a full plan.
    assert_eq!(gone.meta().unwrap().name(), None);
    let known: bool = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM spaces WHERE id = ?1)",
                params![scope],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(!known, "the space is forgotten");
}

/// sharing-import-2#1: a member who could edit is set to Can view while an
/// edit of theirs is still unsent. Their next sync keeps the edit as a note
/// of their own in the vault, as losing the folder does, and the shared
/// note shows the owner's version again.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_downgrade_to_can_view_keeps_the_member_s_unsent_edit() {
    let (owner, owner_name) = signup("downgrade-owner");
    let (member, member_name) = signup("downgrade-member");
    let owner_db = open_memory_for_tests();
    let scope = shared_space(&owner_db, &owner, &owner_name, "top");
    owner_db
        .with_conn(|c| {
            c.execute(
                "INSERT INTO notes (id, parent_collection_id, title, body, position, created,
                                    modified, pushed_rev, space_id)
                 VALUES ('n', 'top', 'N', 'owner', 0, 1, 1, 0, ?1)",
                params![scope],
            )?;
            Ok(())
        })
        .unwrap();
    sync(&owner_db, &owner, &owner_name).unwrap();

    let collection = join(
        &owner,
        &scope,
        &member,
        &member_name,
        CollectionAccessLevel::ReadWrite,
    );
    let cm = owner.collection_manager().unwrap();
    let db = open_memory_for_tests();
    sync(&db, &member, &member_name).unwrap();
    let body = |id: &str| -> Option<(String, String)> {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT body, space_id FROM notes WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
        })
        .unwrap()
    };
    assert_eq!(body("n"), Some(("owner".into(), scope.clone())));

    db.with_conn(|c| {
        c.execute("UPDATE notes SET body = 'member' WHERE id = 'n'", [])?;
        Ok(())
    })
    .unwrap();
    cm.member_manager(&collection)
        .unwrap()
        .modify_access_level(&member_name, CollectionAccessLevel::ReadOnly)
        .unwrap();
    sync(&db, &member, &member_name).unwrap();

    assert_eq!(body("n"), Some(("owner".into(), scope.clone())));
    let kept: Vec<(String, String)> = db
        .with_conn(|c| {
            let mut stmt =
                c.prepare("SELECT title, body FROM notes WHERE space_id = 'vault' AND id != 'n'")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap();
    assert_eq!(kept, [("N (unsynced, from top)".into(), "member".into())]);
}

/// The same downgrade, and the edit is saved while the pull of the owner's
/// next version is on its way: it is refused, or it is kept.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_edit_saved_while_a_downgrade_is_pulled_is_not_written_over() {
    use super::restored_folder::Device;
    use std::rc::Rc;
    let (owner, member) = (signup("late-downgrade-owner"), signup("late-downgrade"));
    let there = Device::new(&owner);
    let scope = shared_space(&there.db, &owner.0, &owner.1, "Team");
    there.add_note("n", "Team");
    there.change(&format!("UPDATE notes SET space_id = '{scope}'"));
    there.sync();
    let access = CollectionAccessLevel::ReadWrite;
    let collection = join(&owner.0, &scope, &member.0, &member.1, access);
    let db = Rc::new(open_memory_for_tests());
    sync(&db, &member.0, &member.1).unwrap();

    there.change("UPDATE notes SET title = 'renamed'");
    there.sync();
    let cm = owner.0.collection_manager().unwrap();
    cm.member_manager(&collection)
        .unwrap()
        .modify_access_level(&member.1, CollectionAccessLevel::ReadOnly)
        .unwrap();
    let saved = Rc::new(std::cell::Cell::new(None));
    let (device, told) = (db.clone(), saved.clone());
    before_next_fetch(move || {
        let done = device.with_conn_mut(|c| {
            mindstream_storage_core::notes::update(
                c,
                mindstream_storage_core::notes::UpdateNote {
                    id: "n".into(),
                    title: None,
                    body: Some("the member's".into()),
                    parent_collection_id: None,
                    position: None,
                    tags: None,
                    yrs_state: None,
                    base_revision: None,
                },
            )
        });
        told.set(Some(done.is_ok()));
    });
    sync(&db, &member.0, &member.1).unwrap();
    let kept: bool = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM notes WHERE body = 'the member''s')",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(saved.get(), Some(kept));
}

/// The delete of the collection never reaches the server. The folder stays
/// shared, and what another device does to its notes counts here.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_share_that_did_not_end_takes_what_other_devices_do() {
    use super::restored_folder::Device;
    let owner = signup("stop-unsent");
    let here = Device::new(&owner);
    let scope = shared_space(&here.db, &owner.0, &owner.1, "Team");
    here.add_note("N", "Team");
    here.add_note("M", "Team");
    here.change(&format!("UPDATE notes SET space_id = '{scope}'"));
    here.sync();
    let there = Device::new(&owner);
    there.sync();

    here.db
        .with_conn(|c| crate::sharing::ends_here(c, &scope))
        .unwrap();
    there.change("UPDATE notes SET title = 'renamed' WHERE id = 'N'");
    there.purge("M");
    there.sync();
    let report = here.sync().report;
    assert_eq!((report.notes_pushed, report.folders_pushed), (0, 0));
    assert_eq!(here.holds(), ["Team", "Team/N"]);
    let (title, noted): (String, i64) = here
        .db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT title, (SELECT COUNT(*) FROM moves_seen) FROM notes",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!((title.as_str(), noted), ("renamed", 0));
}

/// The answer to the delete of the collection is lost, or the app ends before
/// it comes. The folder still goes to the owner's other devices.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_share_whose_end_was_not_heard_of_goes_back_to_every_device() {
    use super::restored_folder::Device;
    let owner = signup("stop-unheard");
    let here = Device::new(&owner);
    let scope = shared_space(&here.db, &owner.0, &owner.1, "Team");
    here.add_note("N", "Team");
    here.change(&format!("UPDATE notes SET space_id = '{scope}'"));
    here.add_image("N");
    here.sync();
    let there = Device::new(&owner);
    there.sync();

    let cm = owner.0.collection_manager().unwrap();
    crate::sharing::delete_space(&here.db, &cm, &scope).unwrap();
    for _ in 0..2 {
        here.sync();
        there.sync();
    }
    let fresh = Device::new(&owner);
    fresh.sync();
    for device in [&here, &there, &fresh] {
        assert_eq!(device.holds(), ["Team", "Team/N"]);
        assert_eq!(device.image(), b"image");
        assert_eq!(device.unsent(), 0);
    }
}

/// Leaving a shared folder keeps what this member wrote in it and never
/// sent, as losing the folder does: an image added to a note, a new note, and a note that
/// was on its way in from the vault, whose old item the next sync deletes.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn leaving_a_share_keeps_what_was_never_sent() {
    use super::restored_folder::{folder, Device};
    use mindstream_storage_core::tree_batch::move_many_items;
    let (owner, member) = (signup("leave-owner"), signup("leave-member"));
    let there = Device::new(&owner);
    let scope = shared_space(&there.db, &owner.0, &owner.1, "Team");
    there.add_note("theirs", "Team");
    there.add_note("edited", "Team");
    there.sync();
    let access = CollectionAccessLevel::ReadWrite;
    join(&owner.0, &scope, &member.0, &member.1, access);
    let here = Device::new(&member);
    here.add_folder("Mine", None);
    here.add_note("moved in", "Mine");
    here.add_image("moved in");
    here.sync();
    let sent_as = || -> String {
        here.db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT uid FROM sync_items
                      WHERE space_id = 'vault' AND state = 'live' AND row_id = 'moved in'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
    };
    let item = sent_as();
    here.add_image("edited");
    here.add_note("new", "Team");
    here.change(&format!(
        "UPDATE notes SET space_id = '{scope}' WHERE id = 'new'"
    ));
    here.db
        .with_conn_mut(|c| move_many_items(c, folder("Mine"), Some("Team".into())))
        .unwrap();

    let server = server_url();
    let session = Session {
        db: &here.db,
        account: &member.0,
        server_url: &server,
        username: &member.1,
    };
    crate::sharing::leave_shared_collection(&session, "Team").unwrap();

    let titles = |device: &Device| -> Vec<String> {
        device
            .db
            .with_conn(|c| {
                let mut stmt = c.prepare(
                    "SELECT title FROM notes WHERE parent_collection_id IS NULL ORDER BY title",
                )?;
                let rows = stmt.query_map([], |r| r.get(0))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            })
            .unwrap()
    };
    let kept = ["edited", "moved in", "new"].map(|t| format!("{t} (unsynced, from Team)"));
    assert_eq!(titles(&here), kept);
    assert_eq!(here.holds().len(), kept.len(), "the folder is gone");

    here.sync();
    here.sync();
    assert_eq!(sent_as(), item, "a note from the vault keeps its item");
    let fresh = Device::new(&member);
    fresh.sync();
    for device in [&here, &fresh] {
        assert_eq!(titles(device), kept);
        assert_eq!(device.holds().len(), kept.len());
        let images: i64 = device
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT count(*) FROM notes n JOIN assets a
                         ON a.space_id = 'vault' AND n.body LIKE '%' || a.id || '%'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(images, 2, "both notes with an image show it");
    }
    there.sync();
    assert_eq!(there.holds(), ["Team", "Team/edited", "Team/theirs"]);
}
