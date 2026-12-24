//! A shared folder whose pull fails for a while, against a development sync
//! server: MINDSTREAM_TEST_SERVER_URL selects it, as for the quarantine tests.

use super::quarantine::{
    live_items_of, move_note, new_note, shared_space, signup, signup_with_key, space_of, sync,
};
use super::*;

/// Two devices move a note from one shared folder into another. A device
/// that cannot pull the first folder for longer than an item may wait still
/// ends with the note, and the server with one item for it.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_moved_out_of_a_folder_that_fails_to_pull_arrives_once() {
    for moves_too in [true, false] {
        let (account, username) = signup("failed-share");
        let first = open_memory_for_tests();
        let from = shared_space(&first, &account, &username, "from-root");
        let to = shared_space(&first, &account, &username, "to-root");
        new_note(&first, "n");
        move_note(&first, "n", Some("from-root"));
        sync(&first, &account, &username).unwrap();
        sync(&first, &account, &username).unwrap();
        let second = open_memory_for_tests();
        sync(&second, &account, &username).unwrap();
        sync(&second, &account, &username).unwrap();
        assert_eq!(space_of(&second, "n").as_ref(), Some(&from));

        move_note(&first, "n", Some("to-root"));
        if moves_too {
            move_note(&second, "n", Some("to-root"));
        }
        sync(&first, &account, &username).unwrap();

        fail_pulls_of(Some(&from));
        for _ in 0..pull::MAX_HOLDS + 1 {
            sync(&second, &account, &username).unwrap();
        }
        fail_pulls_of(None);
        for _ in 0..5 {
            sync(&second, &account, &username).unwrap();
            sync(&first, &account, &username).unwrap();
        }

        for (name, db) in [("first", &first), ("second", &second)] {
            assert_eq!(
                space_of(db, "n").as_ref(),
                Some(&to),
                "{name} (second moves too: {moves_too})"
            );
        }
        let live = live_items_of(&account, &[&from, &to], "n");
        assert_eq!(live.len(), 1, "{live:?} (second moves too: {moves_too})");
    }
}

/// An item that names a note still at home in a folder this app is too old
/// to pull waits for the update, however many syncs that takes.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_item_waits_while_its_notes_folder_is_paused_for_an_update() {
    let (account, username, key) = signup_with_key("paused-share");
    let first = open_memory_for_tests();
    let from = shared_space(&first, &account, &username, "from-root");
    let to = shared_space(&first, &account, &username, "to-root");
    new_note(&first, "n");
    move_note(&first, "n", Some("from-root"));
    sync(&first, &account, &username).unwrap();
    sync(&first, &account, &username).unwrap();
    let second = open_memory_for_tests();
    sync(&second, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();

    move_note(&first, "n", Some("to-root"));
    sync(&first, &account, &username).unwrap();
    let url = std::env::var("MINDSTREAM_TEST_SERVER_URL").unwrap();
    let client =
        etebase::Client::new_with_format("paused-share-newer", &url, format::SPACE_FORMAT + 1)
            .unwrap();
    let newer = Account::login_key(client, &username, &key).unwrap();
    newer.mindstream().raise_format(&from).unwrap();

    for _ in 0..pull::MAX_HOLDS + 1 {
        sync(&second, &account, &username).unwrap();
    }
    assert_eq!(space_of(&second, "n").as_ref(), Some(&from));
    let holds: u32 = second
        .with_conn(|c| {
            Ok(
                c.query_row("SELECT holds FROM spaces WHERE id = ?1", params![to], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    assert!(holds > 0, "the item of the moved note was dropped");
}

/// A pulled delete that takes a note counts, also when the note had no item
/// of its own at that moment: moved here and not sent yet, or waiting for
/// the item of a move.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_delete_counts_for_a_note_between_two_folders() {
    let (account, username) = signup("between-folders");
    let first = open_memory_for_tests();
    shared_space(&first, &account, &username, "from-root");
    let to = shared_space(&first, &account, &username, "to-root");
    for id in ["unsent", "waiting"] {
        new_note(&first, id);
        move_note(&first, id, Some("from-root"));
    }
    sync(&first, &account, &username).unwrap();
    sync(&first, &account, &username).unwrap();
    let second = open_memory_for_tests();
    sync(&second, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();
    let purge = |id: &str| {
        first
            .with_conn(|c| mindstream_storage_core::notes::purge(c, id))
            .unwrap()
    };

    move_note(&second, "unsent", Some("to-root"));
    second
        .with_conn(|c| {
            Ok(c.execute(
                "UPDATE notes SET moved_at = moved_at - 1000, modified = modified - 1000
                  WHERE id = 'unsent'",
                [],
            )?)
        })
        .unwrap();
    purge("unsent");
    sync(&first, &account, &username).unwrap();
    let delta = sync(&second, &account, &username).unwrap();
    assert_eq!(space_of(&second, "unsent"), None);
    assert_eq!(delta.report.notes_pulled, 1, "moved here, not sent");

    move_note(&first, "waiting", Some("to-root"));
    sync(&first, &account, &username).unwrap();
    fail_pulls_of(Some(&to));
    let delta = sync(&second, &account, &username).unwrap();
    assert_eq!(delta.report.notes_pulled, 0, "it still waits");
    fail_pulls_of(None);
    purge("waiting");
    sync(&first, &account, &username).unwrap();
    let delta = sync(&second, &account, &username).unwrap();
    assert_eq!(delta.report.notes_pulled, 1, "waiting for its item");

    // Deleted here after another device moved it: the item of the move comes
    // and goes again in one sync.
    new_note(&first, "gone");
    move_note(&first, "gone", Some("to-root"));
    sync(&first, &account, &username).unwrap();
    sync(&second, &account, &username).unwrap();
    move_note(&first, "gone", None);
    second
        .with_conn(|c| {
            mindstream_storage_core::notes::purge(c, "gone")?;
            Ok(c.execute(
                "UPDATE sync_items SET deleted_at = deleted_at + 1000 WHERE row_id = 'gone'",
                [],
            )?)
        })
        .unwrap();
    sync(&first, &account, &username).unwrap();
    assert_eq!(space_of(&first, "gone").as_deref(), Some("vault"));
    let delta = sync(&second, &account, &username).unwrap();
    assert_eq!(space_of(&second, "gone"), None, "the later delete stands");
    assert_eq!(delta.report.notes_pulled, 1, "it came once");
}
