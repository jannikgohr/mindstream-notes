//! How a pull fetches and writes what it lists: many items in one request
//! and in one commit, with nothing lost when one of them fails.

use super::pull::FetchRoom;
use super::quarantine::{new_note, signup, sync};
use super::*;
use std::rc::Rc;

/// A device with `notes` notes on the server, and one that has pulled
/// nothing yet.
fn two_devices(name: &str, notes: usize) -> (Account, String, Db, Db) {
    let (account, username) = signup(name);
    let first = open_memory_for_tests();
    for i in 0..notes {
        new_note(&first, &format!("n{i:03}"));
    }
    sync(&first, &account, &username).unwrap();
    take_fetches();
    take_commits();
    (account, username, first, open_memory_for_tests())
}

fn notes(db: &Db) -> Vec<(String, String)> {
    db.with_conn(|c| {
        let mut stmt = c.prepare("SELECT id, title FROM notes ORDER BY id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
    .unwrap()
}

fn run_sql(db: &Db, sql: &str) {
    db.with_conn(|c| Ok(c.execute_batch(sql)?)).unwrap();
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_first_pull_takes_many_notes_in_a_request_and_in_a_commit() {
    let (account, username, first, second) = two_devices("pull-many", 70);
    sync(&second, &account, &username).unwrap();
    // The first 50 say how small they are, and the next request asks for
    // the rest.
    assert_eq!(take_fetches(), 2);
    assert_eq!(take_commits(), [20, 20, 10, 20]);
    assert_eq!(notes(&second), notes(&first));
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_pull_lets_go_of_the_database_when_somebody_waits_for_it() {
    let (account, username, first, second) = two_devices("pull-wait", 30);
    mindstream_storage_core::db::cut_in::wait_after(9);
    sync(&second, &account, &username).unwrap();
    assert_eq!(take_commits(), [10, 10, 10]);
    assert_eq!(notes(&second), notes(&first));
}

/// Its commit is given up, and what came before the note in it is written.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_that_cannot_be_written_costs_no_note_before_it() {
    let (account, username, first, second) = two_devices("pull-bad", 30);
    // `RAISE(ROLLBACK)` ends the whole transaction, as a full disk can.
    for raise in ["ABORT", "ROLLBACK"] {
        run_sql(
            &second,
            &format!(
                "CREATE TRIGGER refuse BEFORE INSERT ON notes
                 WHEN (SELECT COUNT(*) FROM notes) = 12
                 BEGIN SELECT RAISE({raise}, 'simulated'); END;"
            ),
        );
        sync(&second, &account, &username).unwrap_err();
        assert_eq!(notes(&second).len(), 12, "{raise}");
        run_sql(&second, "DROP TRIGGER refuse");
    }
    sync(&second, &account, &username).unwrap();
    assert_eq!(notes(&second), notes(&first));
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_version_that_cannot_be_kept_costs_no_note_of_its_commit() {
    let (account, username, first, second) = two_devices("pull-history", 30);
    run_sql(
        &second,
        "CREATE TRIGGER refuse BEFORE INSERT ON note_versions WHEN NEW.note_id = 'n012'
         BEGIN SELECT RAISE(ROLLBACK, 'simulated full disk'); END;",
    );
    sync(&second, &account, &username).unwrap();
    assert_eq!(notes(&second), notes(&first));
    let kept: i64 = second
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(DISTINCT note_id) FROM note_versions",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(kept, 29);
}

/// The version fails the whole commit after the note was written. What the
/// note's reading again asks for must not be lost with it.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_that_reads_again_in_a_commit_given_up_still_has_the_space_read_again() {
    let (account, username, first, second) = two_devices("pull-aside", 1);
    sync(&second, &account, &username).unwrap();
    for i in 1..30 {
        new_note(&first, &format!("n{i:03}"));
    }
    sync(&first, &account, &username).unwrap();
    let uid: String = first
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT uid FROM sync_items WHERE row_id = 'n012'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    run_sql(
        &second,
        &format!(
            "INSERT INTO quarantine (space_id, uid, etag, reason, deleted, seen_at)
             VALUES ('vault', '{uid}', 'old', 'content', 0, 1);
             CREATE TRIGGER refuse BEFORE INSERT ON note_versions WHEN NEW.note_id = 'n012'
             BEGIN SELECT RAISE(ROLLBACK, 'simulated full disk'); END;"
        ),
    );
    take_content_pulled();
    sync(&second, &account, &username).unwrap();
    assert_eq!(take_content_pulled(), 29 + 30);
    assert_eq!(notes(&second), notes(&first));
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn deletes_between_changed_notes_do_not_split_the_request() {
    let (account, username, first, second) = two_devices("pull-deletes", 12);
    sync(&second, &account, &username).unwrap();
    // Listed in the order they went up: a change, a delete, a change.
    for i in 0..6 {
        run_sql(
            &first,
            &format!("UPDATE notes SET title = 'new', rev = rev + 1 WHERE id = 'n{i:03}'"),
        );
        sync(&first, &account, &username).unwrap();
        first
            .with_conn(|c| mindstream_storage_core::notes::purge(c, &format!("n{:03}", i + 6)))
            .unwrap();
        sync(&first, &account, &username).unwrap();
    }
    take_fetches();
    sync(&second, &account, &username).unwrap();
    assert_eq!(take_fetches(), 1);
    assert_eq!(notes(&second).len(), 6);
    assert_eq!(notes(&second), notes(&first));
}

/// Changed after the listing, a note is behind all others in the answer.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_changed_since_the_listing_still_comes() {
    let (account, username, first, second) = two_devices("pull-late", 4);
    let (account, first) = (Rc::new(account), Rc::new(first));
    let (other, name, device) = (account.clone(), username.clone(), first.clone());
    before_next_fetch(move || {
        run_sql(
            &device,
            "UPDATE notes SET title = 'new', rev = rev + 1 WHERE id = 'n000'",
        );
        device
            .with_conn(|c| mindstream_storage_core::notes::purge(c, "n001"))
            .unwrap();
        sync(&device, &other, &name).unwrap();
    });
    sync(&second, &account, &username).unwrap();
    assert_eq!(notes(&second), notes(&first));
}

#[test]
fn requests_grow_while_what_comes_is_small_and_the_connection_takes_it() {
    let answer = |room: &mut FetchRoom, came: usize, each: usize| {
        room.came(came);
        room.wrote(came * each);
        room.settle();
        room.most
    };
    let mut room = FetchRoom::new(ItemKind::Asset);
    let (small, large) = (20 * 1024, 1024 * 1024);
    assert_eq!(room.most, 5);
    assert_eq!(answer(&mut room, 5, small), 20);
    assert_eq!(answer(&mut room, 20, small), 80);
    assert_eq!(answer(&mut room, 80, small), 204, "4 MiB of these");
    room.settle();
    assert_eq!(room.most, 204, "nothing came, nothing learned");
    assert_eq!(answer(&mut room, 3, large), 5);

    answer(&mut room, 40, small);
    let too_much = EtebaseError::Refused {
        status: 413,
        code: etebase::refusal::TOO_MUCH_AT_ONCE.into(),
        detail: String::new(),
    };
    assert_eq!(room.after(&too_much, 160), Some(80));
    assert_eq!(
        answer(&mut room, 80, small),
        80,
        "not past what was refused"
    );
    let failed = EtebaseError::Connection("timed out".into());
    assert_eq!(room.after(&failed, 80), Some(5));
    assert_eq!(answer(&mut room, 5, small), 5);
    assert_eq!(room.after(&failed, 5), None, "as many as ever");
}
