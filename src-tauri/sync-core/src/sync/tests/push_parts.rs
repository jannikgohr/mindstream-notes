//! A push goes up in parts, each acknowledged before the next is sent.

use std::rc::Rc;

use super::quarantine::{signup, sync};
use super::*;

/// The server refuses a request that names more than 10,000 items, and it
/// counts the delete of an item that moved.
#[test]
fn a_part_holds_as_many_items_and_bytes_as_it_may() {
    let sizes = |loads: &[(usize, usize)], cap: usize| -> Vec<usize> {
        parts(loads.iter().copied(), cap)
            .iter()
            .map(Vec::len)
            .collect()
    };
    assert_eq!(sizes(&[], 10), [0; 0]);
    let (new, moved) = ((1, 0), (2, 0));
    assert_eq!(sizes(&[new; PART_ITEMS + 1], 10), [PART_ITEMS, 1]);
    assert_eq!(sizes(&[moved; PART_ITEMS], 10), [PART_ITEMS / 2; 2]);
    assert_eq!(
        sizes(&[(1, 4), (1, 6), (1, 11), (1, 4), (1, 7)], 10),
        [2, 1, 1, 1],
        "one too large goes alone"
    );
}

/// `count` small notes, none of them sent.
fn device_with(count: usize) -> Rc<Db> {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
             INSERT INTO notes (id, title, body, position, created, modified, pushed_rev)
             SELECT printf('n%05d', i), 'note', 'body', 0, 1, 1, 0 FROM n",
            [count as i64],
        )?;
        Ok(())
    })
    .unwrap();
    Rc::new(db)
}

fn count(db: &Db, what: &str) -> usize {
    let sql = format!("SELECT COUNT(*) FROM {what}");
    db.with_conn(|c| Ok(c.query_row(&sql, [], |r| r.get::<_, i64>(0))?))
        .unwrap() as usize
}

const UNSENT: &str = "notes WHERE rev > pushed_rev";
const QUEUED: &str = "sync_items WHERE state = 'retiring'";

/// How many items each request of the pushes in `run` named.
fn requests(run: impl FnOnce()) -> Vec<usize> {
    limit_bodies(Some((usize::MAX, Refusal::Server)));
    run();
    let sent = take_bodies();
    limit_bodies(None);
    sent.into_iter().map(|(items, _)| items).collect()
}

/// What `look` sees right before the push's second request.
fn before_the_second_request(look: impl FnOnce() + 'static) {
    before_next_commit(move || before_next_commit(look));
}

/// A first upload of more than 10,000 notes went up in one request, which
/// the server refuses, on every sync again. And nothing of an upload was
/// noted down before all of it was up.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_large_upload_goes_up_in_parts_and_keeps_what_went_up() {
    let (account, username) = signup("push-parts");
    let notes = PART_ITEMS + 200;
    let here = device_with(notes);
    let left = Rc::new(std::cell::Cell::new(0));
    let (db, seen) = (here.clone(), left.clone());
    before_the_second_request(move || seen.set(count(&db, UNSENT)));
    let sent = requests(|| {
        let delta = sync(&here, &account, &username).unwrap();
        assert_eq!(delta.report.notes_pushed, notes);
    });
    assert_eq!(sent, [PART_ITEMS, 200]);
    assert_eq!(left.get(), 200, "the first part is acknowledged by then");
    assert_eq!(count(&here, UNSENT), 0);

    // The same for the deletes of as many notes.
    here.with_conn(|c| {
        for n in 1..=notes {
            mindstream_storage_core::notes::purge(c, &format!("n{n:05}"))?;
        }
        Ok(())
    })
    .unwrap();
    let (db, seen) = (here.clone(), left.clone());
    before_the_second_request(move || seen.set(count(&db, QUEUED)));
    let sent = requests(|| {
        sync(&here, &account, &username).unwrap();
    });
    assert_eq!(sent, [PART_ITEMS, 200]);
    assert_eq!(left.get(), 200);
    assert_eq!(count(&here, QUEUED), 0);
}

/// The sync after an upload that was cut off sends what was left, and does
/// not pull back what had gone up.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_upload_that_was_cut_off_goes_on_where_it_stopped() {
    let (account, username) = signup("push-cut");
    let seal = room_keys::Seal::from_session_secret(&[9; 32]).unwrap();
    let here = device_with(PART_ITEMS + 200);
    before_the_second_request(|| limit_bodies(Some((0, Refusal::Cut))));
    requests(|| {
        assert!(run(&here, &account, Some(&username), Some(&seal), &|_| {}).is_err());
    });
    assert_eq!(count(&here, UNSENT), 200);

    let sent = requests(|| {
        let Ok(delta) = run(&here, &account, Some(&username), Some(&seal), &|_| {}) else {
            panic!("the next sync failed");
        };
        assert_eq!(delta.report.notes_pulled, 0);
    });
    assert_eq!(sent, [200]);
}

/// Attachments go by size. One that changed after the push listed it is
/// left for the next sync.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn attachments_are_read_and_sent_a_part_at_a_time() {
    let (account, username) = signup("push-asset-parts");
    let here = device_with(1);
    here.with_conn(|c| {
        for n in 1..=5 {
            c.execute(
                "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, content_hash,
                                     created, modified)
                 VALUES (?1, 'n00001', 'image/png', randomblob(?2), ?2, ?1, 1, 1)",
                params![format!("a{n}"), (PART_BYTES / 3) as i64],
            )?;
        }
        Ok(())
    })
    .unwrap();
    let db = here.clone();
    // The note goes up first, then two attachments at a time.
    before_the_second_request(move || {
        before_next_commit(move || {
            db.with_conn(|c| {
                assert_eq!(
                    c.query_row(
                        "SELECT COUNT(*) FROM assets WHERE rev > pushed_rev",
                        [],
                        |r| r.get::<_, i64>(0)
                    )?,
                    3
                );
                c.execute("UPDATE assets SET rev = rev + 1 WHERE id = 'a5'", [])?;
                Ok(())
            })
            .unwrap();
        })
    });
    let sent = requests(|| {
        let delta = sync(&here, &account, &username).unwrap();
        assert_eq!(delta.report.assets_pushed, 4);
    });
    assert_eq!(sent, [1, 2, 2], "and nothing for the last part");
    let delta = sync(&here, &account, &username).unwrap();
    assert_eq!(delta.report.assets_pushed, 1);
    assert_eq!(count(&here, "assets WHERE rev > pushed_rev"), 0);
}
