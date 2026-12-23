//! Stopping a share against a development sync server with open signup:
//! MINDSTREAM_TEST_SERVER_URL selects it, as for the quarantine tests.

use super::quarantine::{server_url, shared_space, signup, sync};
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
    let cm = owner.collection_manager().unwrap();
    let collection = cm.fetch(&scope, None).unwrap();
    let invitations = owner.invitation_manager().unwrap();
    let profile = invitations.fetch_user_profile(&member_name).unwrap();
    invitations
        .invite(
            &collection,
            &member_name,
            profile.pubkey(),
            CollectionAccessLevel::ReadOnly,
        )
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

    let cm = owner.collection_manager().unwrap();
    let collection = cm.fetch(&scope, None).unwrap();
    let invitations = owner.invitation_manager().unwrap();
    let profile = invitations.fetch_user_profile(&member_name).unwrap();
    invitations
        .invite(
            &collection,
            &member_name,
            profile.pubkey(),
            CollectionAccessLevel::ReadWrite,
        )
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
