//! A space at a newer format than this app's is paused, and the others go
//! on syncing. Against a running sync server from this tree, like the push
//! test beside it: MINDSTREAM_TEST_SERVER_URL selects it (defaults to
//! http://127.0.0.1:13735).

use super::*;
use crate::sharing::{ShareManifest, COLLECTION_TYPE_SHARED};

fn server_url() -> String {
    std::env::var("MINDSTREAM_TEST_SERVER_URL").unwrap_or_else(|_| "http://127.0.0.1:13735".into())
}

fn new_note(db: &Db, id: &str, scope: Option<&str>, folder: Option<&str>) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO notes (id, title, body, position, created, modified, pushed_rev, space_id,
                 parent_collection_id)
             VALUES (?1, ?1, 'body', 0, 1, 1, 0, ?2, ?3)",
            params![id, spaces::for_tests(conn, scope), folder],
        )?;
        Ok(())
    })
    .unwrap();
}

fn dirty(db: &Db, id: &str) -> bool {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT (rev > pushed_rev) FROM notes WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )?)
    })
    .unwrap()
}

pub(super) fn run_ok(db: &Db, account: &Account, username: &str) -> SyncDelta {
    match run(db, account, Some(username), None, &|_| {}) {
        Ok(delta) => delta,
        Err(RunError::Unreachable(detail)) => panic!("server unreachable: {detail}"),
        Err(RunError::Failed(err)) => panic!("sync failed: {err}"),
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_space_raised_past_this_app_pauses_alone() {
    let url = server_url();
    let username = format!("format-{}", uuid::Uuid::new_v4());
    let key = randombytes(32);
    let client = etebase::Client::new_with_format("format-test", &url, format::SPACE_FORMAT);
    let account = Account::signup_key(
        client.unwrap(),
        &etebase::User::new(&username, "test@example.com"),
        &key,
    )
    .unwrap();
    let cm = account.collection_manager().unwrap();

    // A shared folder this account owns, with its root on this device.
    let manifest = ShareManifest {
        root_folder_id: "root".into(),
    };
    let space = cm
        .create(
            COLLECTION_TYPE_SHARED,
            &ItemMetadata::new(),
            &serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
    cm.upload(&space, None).unwrap();
    let scope = space.uid().to_string();
    let db = open_memory_for_tests();
    db.with_conn(|conn| {
        spaces::share_for_tests(conn, &scope, Some("admin"), Some(&username), true)?;
        conn.execute(
            "INSERT INTO collections (id, name, created, modified, pushed_rev, space_id, anchor)
             VALUES ('root', 'Shared', 1, 1, 0, ?1, 1)",
            params![scope],
        )?;
        Ok(())
    })
    .unwrap();
    new_note(&db, "vault-first", None, None);
    new_note(&db, "shared-first", Some(&scope), Some("root"));
    let delta = run_ok(&db, &account, &username);
    assert!(delta.formats.is_empty());
    assert!(!dirty(&db, "vault-first") && !dirty(&db, "shared-first"));

    // Another device of the account runs a newer app and raises the vault.
    let vault_uid = db.with_conn(spaces::vault_collection).unwrap().unwrap();
    let newer = Account::login_key(
        etebase::Client::new_with_format("format-test-newer", &url, format::SPACE_FORMAT + 1)
            .unwrap(),
        &username,
        &key,
    )
    .unwrap();
    newer.mindstream().raise_format(&vault_uid).unwrap();

    new_note(&db, "vault-later", None, None);
    new_note(&db, "shared-later", Some(&scope), Some("root"));
    let delta = run_ok(&db, &account, &username);
    assert_eq!(
        delta.formats,
        [format::FormatHold {
            reason: "app_too_old",
            folder_id: None,
            folder_name: None,
            owner: None,
        }]
    );
    assert!(dirty(&db, "vault-later"), "the paused vault took a push");
    assert!(
        !dirty(&db, "shared-later"),
        "the shared folder stopped syncing"
    );

    // A sync with nothing to send to the vault still says it is paused,
    // for as long as that lasts.
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE notes SET pushed_rev = rev WHERE id = 'vault-later'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let delta = run_ok(&db, &account, &username);
    assert_eq!(delta.formats.len(), 1, "an idle sync dropped the notice");

    // The server holds the line even for an app that does not check.
    let vault = cm.fetch(&vault_uid, None).unwrap();
    assert_eq!(vault.format(), Some(format::SPACE_FORMAT + 1));
    let items = cm.item_manager(&vault).unwrap();
    let item = items.create(&ItemMetadata::new(), b"old shape").unwrap();
    match items.batch([&item].into_iter(), None) {
        Err(EtebaseError::Refused {
            status: 426, code, ..
        }) => assert_eq!(code, "format_too_old"),
        other => panic!("an older app wrote into the raised vault: {other:?}"),
    }
}

/// A vault an app of format 1 made is raised by this app's first sync, and
/// what this device holds goes up into it.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_vault_of_format_1_is_raised_by_this_apps_first_sync() {
    let url = server_url();
    let username = format!("raise-{}", uuid::Uuid::new_v4());
    let key = randombytes(32);
    let older = Account::signup_key(
        etebase::Client::new_with_format("format-older", &url, 1).unwrap(),
        &etebase::User::new(&username, "test@example.com"),
        &key,
    )
    .unwrap();
    let old_device = open_memory_for_tests();
    new_note(&old_device, "from-older", None, None);
    run_ok(&old_device, &older, &username);
    let vault_uid = old_device
        .with_conn(spaces::vault_collection)
        .unwrap()
        .unwrap();
    let cm = older.collection_manager().unwrap();
    assert_eq!(cm.fetch(&vault_uid, None).unwrap().format(), Some(1));

    let account = Account::login_key(
        crate::server::client_for(&url, "format-current").unwrap(),
        &username,
        &key,
    )
    .unwrap();
    let db = open_memory_for_tests();
    new_note(&db, "from-current", None, None);
    let delta = run_ok(&db, &account, &username);
    assert!(delta.formats.is_empty(), "{:?}", delta.formats);
    assert!(!dirty(&db, "from-current"), "the edit did not go up");
    let cm = account.collection_manager().unwrap();
    assert_eq!(
        cm.fetch(&vault_uid, None).unwrap().format(),
        Some(format::SPACE_FORMAT)
    );
}

/// A member's app cannot raise a folder at an older format, so it leaves
/// the upgrade to the owner's: it pulls, holds its changes back and runs no
/// upgrade step, at that sync or a later one. The owner's app then does.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_member_waits_for_the_owner_without_upgrading() {
    let url = server_url();
    let owner_name = format!("format-owner-{}", uuid::Uuid::new_v4());
    let key = randombytes(32);
    let older = Account::signup_key(
        etebase::Client::new_with_format("format-older", &url, 1).unwrap(),
        &etebase::User::new(&owner_name, "test@example.com"),
        &key,
    )
    .unwrap();
    let owner_db = open_memory_for_tests();
    let scope = quarantine::shared_space(&owner_db, &older, &owner_name, "root");
    run_ok(&owner_db, &older, &owner_name);

    let (member, member_name) = quarantine::signup("format-member");
    let cm = older.collection_manager().unwrap();
    let shared = cm.fetch(&scope, None).unwrap();
    let invitations = older.invitation_manager().unwrap();
    let profile = invitations.fetch_user_profile(&member_name).unwrap();
    invitations
        .invite(
            &shared,
            &member_name,
            profile.pubkey(),
            CollectionAccessLevel::Admin,
        )
        .unwrap();
    let incoming = member.invitation_manager().unwrap();
    let invitation = incoming.list_incoming(None).unwrap().data()[0].clone();
    incoming.accept(&invitation).unwrap();

    let db = open_memory_for_tests();
    take_upgrades();
    for _ in 0..2 {
        let delta = run_ok(&db, &member, &member_name);
        assert_eq!(delta.formats.len(), 1, "{:?}", delta.formats);
        assert_eq!(delta.formats[0].reason, "waiting_for_owner");
    }
    assert_eq!(take_upgrades(), 0, "the member's app upgraded the folder");

    let owner = Account::login_key(
        crate::server::client_for(&url, "format-current").unwrap(),
        &owner_name,
        &key,
    )
    .unwrap();
    let delta = run_ok(&owner_db, &owner, &owner_name);
    assert!(delta.formats.is_empty(), "{:?}", delta.formats);
    // The vault and the folder.
    assert_eq!(take_upgrades(), 2);
    assert!(run_ok(&db, &member, &member_name).formats.is_empty());
}
