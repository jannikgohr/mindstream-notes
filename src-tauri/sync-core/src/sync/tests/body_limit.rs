//! Pushes past a limit on the size of one request: a proxy's, the server's
//! own, or a plan's on one item. Against a development sync server, with
//! the limit put in front of it by [`limit_bodies`].

use super::quarantine::{signup, sync};
use super::*;

/// Every request the tests below let through weighs at most this. A note of
/// [`NOTE`] weighs about 20 kB as it goes up, so three fit and six do not.
const LIMIT: usize = 110_000;

/// Under 16 KiB, as [`SIGNATURE`] is, so that the weight hardly varies.
/// Etebase cuts longer content where its bytes say, and pads a piece of
/// exactly a whole number of KiB to twice its size.
const NOTE: usize = 13_000;
/// About 25 kB as it goes up: two weigh less than three notes, three more.
const SIGNATURE: usize = 15_500;

/// `len` bytes that do not repeat, so nothing on the way can shrink them.
fn text(len: usize) -> String {
    let mut text = String::with_capacity(len + 36);
    while text.len() < len {
        text.push_str(&uuid::Uuid::new_v4().simple().to_string());
    }
    text.truncate(len);
    text
}

fn note(db: &Db, id: &str, body_len: usize) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, title, body, position, created, modified, pushed_rev)
             VALUES (?1, ?1, ?2, 0, 1, 1, 0)",
            params![id, text(body_len)],
        )?;
        Ok(())
    })
    .unwrap();
}

fn attachment(db: &Db, id: &str, note: &str) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, content_hash,
                                 created, modified)
             VALUES (?1, ?2, 'image/png', X'89504E47', 4, ?1, 1, 1)",
            params![id, note],
        )?;
        Ok(())
    })
    .unwrap();
}

/// The rows of `table` that still wait to go up.
fn unsent(db: &Db, table: &str) -> Vec<String> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT id FROM {table} WHERE rev > pushed_rev ORDER BY id"
        ))?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
    .unwrap()
}

/// 1213-push#0: six notes that each fit a request and together do not. The
/// push used to send them in one request, have it refused, and do the same
/// on every sync. It halves a refused request until the parts go up, and
/// what comes after in the same sync goes in parts no larger than the
/// largest that went up.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_push_too_large_as_a_whole_goes_up_in_parts() {
    for refusal in [Refusal::Proxy, Refusal::Server] {
        let (account, username) = signup("body-limit");
        let here = open_memory_for_tests();
        for n in 0..6 {
            note(&here, &format!("note-{n}"), NOTE);
        }
        here.with_conn(|c| {
            for n in 0..4 {
                c.execute(
                    "INSERT INTO signatures (id, data, created, modified) VALUES (?1, ?2, 1, 1)",
                    params![format!("sig-{n}"), text(SIGNATURE)],
                )?;
            }
            Ok(())
        })
        .unwrap();

        limit_bodies(Some((LIMIT, refusal)));
        let delta = sync(&here, &account, &username).unwrap();
        let bodies = take_bodies();
        limit_bodies(None);

        assert_eq!(delta.limits, Vec::new(), "{refusal:?}");
        assert_eq!(unsent(&here, "notes"), Vec::<String>::new(), "{refusal:?}");
        assert_eq!(unsent(&here, "signatures"), Vec::<String>::new());
        assert_eq!(
            (delta.report.notes_pushed, delta.report.signatures_pushed),
            (6, 4)
        );
        assert_eq!(
            bodies,
            [(6, true), (3, false), (3, false), (2, false), (2, false)],
            "{refusal:?}: the notes halved once, the signatures cut ahead"
        );
    }
}

/// A note too large to go up on its own is held back with the notice that
/// names the limit, as before. The notes around it go up in the same sync,
/// and so do the attachments of every note but it.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_too_large_on_its_own_holds_back_only_itself() {
    for (refusal, reason) in [
        (Refusal::Proxy, crate::server::REASON_TOO_LARGE_FOR_SERVER),
        (Refusal::Plan, etebase::refusal::ITEM_TOO_LARGE),
    ] {
        let (account, username) = signup("body-limit-one");
        let here = open_memory_for_tests();
        note(&here, "a", 1_000);
        note(&here, "b-large", 80_000);
        note(&here, "c", 1_000);
        attachment(&here, "of-a", "a");
        attachment(&here, "of-b", "b-large");

        limit_bodies(Some((LIMIT, refusal)));
        for round in 0..2 {
            let delta = sync(&here, &account, &username).unwrap();
            let reasons: Vec<&str> = delta.limits.iter().map(|l| l.reason.as_str()).collect();
            assert_eq!(reasons, [reason], "{refusal:?} round {round}");
            assert_eq!(delta.limits[0].folder_id, None, "the vault's");
            assert_eq!(delta.report.held_back, 1);
            assert_eq!(
                unsent(&here, "notes"),
                ["b-large"],
                "{refusal:?} round {round}"
            );
            assert_eq!(
                unsent(&here, "assets"),
                ["of-b"],
                "{refusal:?} round {round}"
            );
        }
        let bodies = take_bodies();
        limit_bodies(None);
        assert_eq!(
            &bodies[..5],
            [(3, true), (1, false), (2, true), (1, true), (1, false)],
            "{refusal:?}: halved down to the one note"
        );
    }
}

/// 1212-err#2: every queued delete of a kind goes up in one request. Past
/// the limit it is halved as a push is, and none is left queued.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn queued_deletes_past_the_limit_go_up_in_parts() {
    let (account, username) = signup("body-limit-deletes");
    let here = open_memory_for_tests();
    let ids: Vec<String> = (0..12).map(|n| format!("gone-{n}")).collect();
    for id in &ids {
        note(&here, id, 100);
    }
    sync(&here, &account, &username).unwrap();
    here.with_conn(|c| {
        for id in &ids {
            mindstream_storage_core::notes::purge(c, id)?;
        }
        Ok(())
    })
    .unwrap();

    // A delete weighs about 320 bytes: three or so fit one request.
    limit_bodies(Some((1_200, Refusal::Server)));
    let delta = sync(&here, &account, &username).unwrap();
    let bodies = take_bodies();
    limit_bodies(None);
    assert_eq!(delta.limits, Vec::new());
    let queued: i64 = here
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM sync_items WHERE state = 'retiring'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(queued, 0, "every delete went up: {bodies:?}");
    assert!(bodies.contains(&(12, true)), "{bodies:?}");
    let sent: usize = bodies
        .iter()
        .filter(|(_, refused)| !refused)
        .map(|(n, _)| n)
        .sum();
    assert_eq!(sent, 12, "each delete went up once: {bodies:?}");
}

/// #400 inside a part: another device rewrites a note right before the
/// push's first request, which is refused for size. The part that holds
/// the note meets its revision: the note is held back, the rest of that
/// part and the other part go up, and the push takes the revision in and
/// sends the note again in the same sync.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_conflict_in_one_part_holds_back_only_its_note() {
    let (account, username) = signup("body-limit-conflict");
    let account = std::rc::Rc::new(account);
    let here = open_memory_for_tests();
    for n in 0..6 {
        note(&here, &format!("note-{n}"), NOTE);
    }
    sync(&here, &account, &username).unwrap();
    let there = open_memory_for_tests();
    sync(&there, &account, &username).unwrap();
    here.with_conn(|c| {
        c.execute(
            "UPDATE notes SET title = title || ' here', rev = rev + 1",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let (other, other_name) = (account.clone(), username.clone());
    before_next_commit(move || {
        there
            .with_conn(|c| {
                c.execute(
                    "UPDATE notes SET position = 7, rev = rev + 1 WHERE id = 'note-1'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        sync(&there, &other, &other_name).unwrap();
    });

    limit_bodies(Some((LIMIT, Refusal::Proxy)));
    let delta = sync(&here, &account, &username).unwrap();
    let bodies = take_bodies();
    limit_bodies(None);
    assert_eq!(delta.limits, Vec::new(), "{bodies:?}");
    assert_eq!(unsent(&here, "notes"), Vec::<String>::new(), "{bodies:?}");
    assert_eq!(delta.report.conflicts_resolved, 1, "{bodies:?}");
}

/// `b` was in `a`; here `b` moves to the top and then `a` into `b`.
/// The two folders go up in two requests, and between them the server
/// holds a tree: `b` goes first, so `a` never points at a `b` still inside
/// it.
fn folders_swapped(name: &str) -> (std::rc::Rc<Account>, String, std::rc::Rc<Db>) {
    let (account, username) = signup(name);
    let account = std::rc::Rc::new(account);
    let here = std::rc::Rc::new(open_memory_for_tests());
    here.with_conn(|c| {
        c.execute_batch(
            "INSERT INTO collections (id, name, created, modified) VALUES ('a', 'A', 1, 1);
             INSERT INTO collections (id, name, created, modified, parent_collection_id)
             VALUES ('b', 'B', 1, 1, 'a');",
        )?;
        Ok(())
    })
    .unwrap();
    sync(&here, &account, &username).unwrap();
    here.with_conn(|c| {
        c.execute_batch(
            "UPDATE collections SET parent_collection_id = NULL WHERE id = 'b';
             UPDATE collections SET parent_collection_id = 'b' WHERE id = 'a';",
        )?;
        Ok(())
    })
    .unwrap();
    (account, username, here)
}

/// The parent each of `a` and `b` has on the server.
fn server_parents(db: &Db, account: &Account) -> Vec<(&'static str, Option<String>)> {
    let im = super::quarantine::vault_items(db, account);
    ["a", "b"]
        .into_iter()
        .map(|id| {
            let uid = db
                .with_conn(|c| Ok(sync_items::live_uid(c, "folder", id)?.unwrap()))
                .unwrap();
            let item = im.fetch(&uid, None).unwrap();
            let folder: FolderPayload = rmp_serde::from_slice(&item.content().unwrap()).unwrap();
            (id, folder.parent_folder_id)
        })
        .collect()
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_batch_cut_for_size_goes_up_parents_first() {
    use std::rc::Rc;
    let (account, username, here) = folders_swapped("body-limit-folders");

    // Right before the third request, the second part: what the server holds.
    let parents = Rc::new(std::cell::RefCell::new(Vec::new()));
    let (db, other, seen) = (here.clone(), account.clone(), parents.clone());
    before_next_commit(move || {
        before_next_commit(move || {
            before_next_commit(move || {
                *seen.borrow_mut() = server_parents(&db, &other);
            });
        });
    });
    // A folder revision weighs about 1.8 kB: one fits a request, two do not.
    limit_bodies(Some((2_500, Refusal::Proxy)));
    let delta = sync(&here, &account, &username).unwrap();
    let bodies = take_bodies();
    limit_bodies(None);
    assert_eq!(delta.limits, Vec::new(), "{bodies:?}");
    assert_eq!(
        bodies[..3],
        [(2, true), (1, false), (1, false)],
        "{bodies:?}"
    );
    assert_eq!(
        *parents.borrow(),
        [("a", None), ("b", None)],
        "after the first part: b at the top, a still there too, no cycle"
    );
}

/// A folder too large on its own stops its batch: `a` does not go up under
/// a `b` the server still has inside `a`. The space's push waits, as before.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_too_large_on_its_own_stops_its_batch() {
    let (account, username, here) = folders_swapped("body-limit-folder-alone");
    limit_bodies(Some((1_000, Refusal::Proxy)));
    let delta = sync(&here, &account, &username).unwrap();
    let bodies = take_bodies();
    limit_bodies(None);
    let reasons: Vec<&str> = delta.limits.iter().map(|l| l.reason.as_str()).collect();
    assert_eq!(reasons, [crate::server::REASON_TOO_LARGE_FOR_SERVER]);
    assert_eq!(bodies, [(2, true), (1, true)], "a was never sent");
    assert_eq!(unsent(&here, "collections"), ["a", "b"]);
    assert_eq!(
        server_parents(&here, &account),
        [("a", None), ("b", Some("a".to_string()))]
    );
}
