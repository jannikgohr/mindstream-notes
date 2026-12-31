//! Plugin data on a note: how a pulled payload's merges with the local
//! row's, and, against a development sync server, between two devices.

use super::fixtures::remote_note;
use super::quarantine::{new_note, signup, sync};
use super::*;
use mindstream_storage_core::{plugin_data, yrs_doc};

const P: &str = "com.example.p";

fn set(key: &str, json: &str) -> (String, Option<String>) {
    (key.into(), Some(json.into()))
}

fn write(db: &Db, id: &str, plugin: &str, writes: &[(String, Option<String>)]) {
    let outcome = db
        .with_conn_mut(|c| plugin_data::write(c, plugin, id, writes))
        .unwrap();
    assert_eq!(outcome, plugin_data::WriteOutcome::Written);
}

fn entries(db: &Db, id: &str, plugin: &str) -> Vec<(String, String)> {
    db.with_conn(|c| plugin_data::subject(c, plugin, id))
        .unwrap()
        .unwrap()
        .entries
        .into_iter()
        .collect()
}

fn pair(key: &str, json: &str) -> (String, String) {
    (key.into(), json.into())
}

fn unsent(db: &Db, id: &str) -> bool {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT rev > pushed_rev FROM notes WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

/// A note this device has sent and the server has as `uid`.
fn synced_note(db: &Db, id: &str) {
    new_note(db, id);
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET pushed_rev = rev WHERE id = ?1",
            params![id],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "notes", id, "uid", "etag_old");
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_pull_merges_plugin_data_and_pushes_what_the_server_lacks() {
    let db = open_memory_for_tests();
    synced_note(&db, "n");
    write(&db, "n", P, &[set("here", "1"), set("both", "\"here\"")]);

    let mut remote = remote_note("n", None, None);
    remote.plugin_data_state =
        yrs_doc::write_plugin_data(&[], P, &[set("there", "2"), set("both", "\"there\"")]).unwrap();
    apply_note_payload(&db, &remote, "uid", "etag_new", None, true).unwrap();

    let merged = entries(&db, "n", P);
    let keys: Vec<_> = merged.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["both", "here", "there"]);
    assert!(unsent(&db, "n"), "the server lacks this device's keys");

    // A pull of what the server now has, with nothing new here, leaves the
    // row sent.
    let state: Vec<u8> = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT plugin_data_state FROM notes WHERE id = 'n'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    db.with_conn(|c| {
        c.execute("UPDATE notes SET pushed_rev = rev WHERE id = 'n'", [])?;
        Ok(())
    })
    .unwrap();
    remote.plugin_data_state = state;
    apply_note_payload(&db, &remote, "uid", "etag_newer", None, true).unwrap();
    assert!(!unsent(&db, "n"));
    assert_eq!(entries(&db, "n", P), merged);
}

/// Another device's push went over data this one had sent. The data goes up
/// again, and still counts as no edit of the note.
#[test]
fn data_the_server_lost_goes_up_again_and_is_no_edit() {
    let db = open_memory_for_tests();
    synced_note(&db, "n");
    write(&db, "n", P, &[set("here", "1")]);
    let edited = || -> bool {
        db.with_conn(|c| {
            Ok(
                c.query_row(&format!("SELECT {EDITED} FROM notes"), [], |r| {
                    r.get::<_, bool>(0)
                })?,
            )
        })
        .unwrap()
    };
    db.with_conn(|c| {
        c.execute("UPDATE notes SET pushed_rev = rev", [])?;
        Ok(())
    })
    .unwrap();

    let bare = remote_note("n", None, None);
    apply_note_payload(&db, &bare, "uid", "etag_new", None, true).unwrap();
    assert_eq!((unsent(&db, "n"), edited()), (true, false));

    // A tag it lost as well is a person's.
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET tags_state = ?1, pushed_rev = rev",
            params![tags_crdt::init(&["mine".to_string()])],
        )?;
        c.execute(
            "INSERT INTO note_tags (note_id, tag) VALUES ('n', 'mine')",
            [],
        )?;
        c.execute("UPDATE notes SET pushed_rev = rev", [])?;
        Ok(())
    })
    .unwrap();
    apply_note_payload(&db, &bare, "uid", "etag_newer", None, true).unwrap();
    assert!(edited());
}

#[test]
fn a_pulled_note_brings_its_data_and_the_index_finds_it() {
    let db = open_memory_for_tests();
    let mut remote = remote_note("n", None, None);
    remote.plugin_data_state =
        yrs_doc::write_plugin_data(&[], P, &[set("day", "\"2026-12-08\"")]).unwrap();
    apply_note_payload(&db, &remote, "uid", "etag", None, true).unwrap();

    assert_eq!(entries(&db, "n", P), [pair("day", "\"2026-12-08\"")]);
    assert!(!unsent(&db, "n"));
    let indexed: String = db
        .with_conn(|c| {
            plugin_data::settle(c)?;
            Ok(c.query_row(
                "SELECT value FROM note_plugin_data WHERE note_id = 'n' AND key = 'day'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(indexed, "2026-12-08");

    // A payload without the field, as an app that does not know it sends
    // when it made the note, leaves nothing behind.
    let bare = remote_note("bare", None, None);
    apply_note_payload(&db, &bare, "uid_bare", "etag", None, true).unwrap();
    let state: Option<Vec<u8>> = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT plugin_data_state FROM notes WHERE id = 'bare'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(state, None);
}

#[test]
fn a_read_only_share_takes_the_servers_plugin_data() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        Ok(())
    })
    .unwrap();
    synced_note(&db, "n");
    write(&db, "n", P, &[set("here", "1")]);
    db.with_conn(|c| {
        c.execute("UPDATE notes SET space_id = 'scope_1' WHERE id = 'n'", [])?;
        Ok(())
    })
    .unwrap();

    let mut remote = remote_note("n", None, None);
    remote.plugin_data_state = yrs_doc::write_plugin_data(&[], P, &[set("there", "2")]).unwrap();
    apply_note_payload(&db, &remote, "uid", "etag_new", Some("scope_1"), false).unwrap();
    assert_eq!(entries(&db, "n", P), [pair("there", "2")]);
    assert!(!unsent(&db, "n"));
}

#[test]
fn a_push_sends_the_plugin_data() {
    let db = open_memory_for_tests();
    new_note(&db, "n");
    write(&db, "n", P, &[set("k", "1")]);
    let notes = load_unpushed_notes(&db, None).unwrap();
    assert_eq!(
        yrs_doc::plugin_data(&notes[0].plugin_data_state, P),
        [("k".to_string(), "1".to_string())].into()
    );
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn two_devices_keep_each_others_plugin_data() {
    let (account, username) = signup("plugin-data");
    let laptop = open_memory_for_tests();
    let phone = open_memory_for_tests();
    new_note(&laptop, "n");
    write(&laptop, "n", P, &[set("day", "\"2026-12-08\"")]);
    sync(&laptop, &account, &username).unwrap();
    sync(&phone, &account, &username).unwrap();
    assert_eq!(entries(&phone, "n", P), [pair("day", "\"2026-12-08\"")]);

    // Both write while apart: different keys, one deleted on each side.
    write(&laptop, "n", P, &[set("laptop", "1")]);
    write(&phone, "n", P, &[set("phone", "2"), ("day".into(), None)]);
    write(&phone, "n", "com.example.q", &[set("q", "true")]);
    sync(&laptop, &account, &username).unwrap();
    sync(&phone, &account, &username).unwrap();
    sync(&laptop, &account, &username).unwrap();

    for device in [&laptop, &phone] {
        assert_eq!(
            entries(device, "n", P),
            [pair("laptop", "1"), pair("phone", "2")]
        );
        assert_eq!(entries(device, "n", "com.example.q"), [pair("q", "true")]);
        assert!(!unsent(device, "n"));
    }
}

/// The note's title, whether it is in the trash, and the plugin's data.
fn note(db: &Db, id: &str) -> (String, bool, Vec<(String, String)>) {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT title, trashed_at IS NOT NULL, plugin_data_state FROM notes WHERE id = ?1",
            params![id],
            |r| {
                let state: Vec<u8> = r.get(2)?;
                let entries = yrs_doc::plugin_data(&state, P).into_iter().collect();
                Ok((r.get(0)?, r.get(1)?, entries))
            },
        )?)
    })
    .unwrap()
}

fn rename(db: &Db, id: &str, title: &str) {
    db.with_conn_mut(|c| {
        mindstream_storage_core::notes::update(
            c,
            mindstream_storage_core::notes::UpdateNote {
                id: id.into(),
                title: Some(title.into()),
                body: None,
                parent_collection_id: None,
                position: None,
                tags: None,
                yrs_state: None,
                base_revision: None,
                payload_schema: None,
            },
        )
    })
    .unwrap();
}

#[test]
fn a_pull_takes_the_name_and_place_over_unsent_plugin_data_only() {
    let mut remote = remote_note("n", None, Some("2026-05-03T12:00:00Z"));
    remote.plugin_data_state = yrs_doc::write_plugin_data(&[], P, &[set("there", "2")]).unwrap();
    let both = vec![pair("day", "\"2026-12-08\""), pair("there", "2")];

    let db = open_memory_for_tests();
    synced_note(&db, "n");
    write(&db, "n", P, &[set("day", "\"2026-12-07\"")]);
    write(&db, "n", P, &[set("day", "\"2026-12-08\"")]);
    apply_note_payload(&db, &remote, "uid", "etag_new", None, true).unwrap();
    assert_eq!(note(&db, "n"), ("Remote Title".into(), true, both.clone()));
    assert!(unsent(&db, "n"), "the server lacks this device's day");
    // A second pull before the push goes up, say after a cut connection.
    remote.title = "Later Title".into();
    remote.trashed_at = None;
    apply_note_payload(&db, &remote, "uid", "etag_later", None, true).unwrap();
    assert_eq!(note(&db, "n"), ("Later Title".into(), false, both.clone()));
    assert!(unsent(&db, "n"));

    // A rename here, before or after the write, is kept.
    for rename_first in [true, false] {
        let db = open_memory_for_tests();
        synced_note(&db, "n");
        if rename_first {
            rename(&db, "n", "Here");
        }
        write(&db, "n", P, &[set("day", "\"2026-12-08\"")]);
        if !rename_first {
            rename(&db, "n", "Here");
        }
        apply_note_payload(&db, &remote, "uid", "etag_new", None, true).unwrap();
        assert_eq!(note(&db, "n"), ("Here".into(), false, both.clone()));
        assert!(unsent(&db, "n"));
    }
}

/// A note no editor has opened here meets a version an editor wrote
/// elsewhere. Its only unsent change is plugin data, which merges, so its
/// text needs no copy.
#[test]
fn a_body_only_note_with_unsent_plugin_data_takes_an_edited_version_without_a_copy() {
    let db = open_memory_for_tests();
    synced_note(&db, "n");
    write(&db, "n", P, &[set("day", "\"2026-12-08\"")]);
    let mut remote = remote_note("n", None, None);
    remote.yrs_state = yrs_doc::editor_state_for_tests("Edited elsewhere");
    remote.body = "Edited elsewhere\n".into();
    apply_note_payload(&db, &remote, "uid", "etag_new", None, true).unwrap();

    let (notes, body): (i64, String) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT count(*) FROM notes), body FROM notes WHERE id = 'n'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(notes, 1, "no conflict copy");
    assert_eq!(body, "Edited elsewhere\n");
    assert_eq!(note(&db, "n").2, vec![pair("day", "\"2026-12-08\"")]);
}

fn data_of(db: &Db, id: &str) -> Vec<u8> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COALESCE(plugin_data_state, X'') FROM notes WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

/// Jannik, 2026-12-08: a copy carries no plugin data, or two notes could
/// hold the same Journal day. A pull's copy loses nothing by it: the note
/// keeps its data, merged with the pulled one's.
#[test]
fn a_pull_s_copy_carries_no_plugin_data_and_the_note_keeps_it() {
    let db = open_memory_for_tests();
    synced_note(&db, "n");
    write(&db, "n", P, &[set("day", "\"2026-12-08\"")]);
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE notes SET body = 'local edit', rev = rev + 1 WHERE id = 'n'",
            [],
        )?)
    })
    .unwrap();
    let mut remote = remote_note("n", None, None);
    remote.yrs_state = yrs_doc::editor_state_for_tests("Edited elsewhere");
    remote.body = "Edited elsewhere\n".into();
    apply_note_payload(&db, &remote, "uid", "etag_new", None, true).unwrap();

    let copy = mindstream_storage_core::notes::copy_id("n", "local edit");
    assert!(data_of(&db, &copy).is_empty());
    assert_eq!(note(&db, "n").2, vec![pair("day", "\"2026-12-08\"")]);
}

/// The copy a lost move leaves carries no plugin data either. The note that
/// moved has what was sent; an unsent write here is lost (limitations.md).
#[test]
fn a_lost_move_s_copy_carries_no_plugin_data() {
    let db = open_memory_for_tests();
    synced_note(&db, "n");
    write(&db, "n", P, &[set("day", "\"2026-12-08\"")]);
    let copy = db
        .with_conn(|c| {
            crate::sync::claim::keep_copy(c, "n", crate::sync::claim::CopyPlace::Instead)
        })
        .unwrap();
    assert!(data_of(&db, &copy).is_empty());
}

/// Plugin data is of the note's version, so it does not merge across
/// versions. An unsent write here that meets another version is lost, with
/// no copy to keep it (limitations.md).
#[test]
fn an_unsent_plugin_data_write_meeting_another_version_is_lost() {
    let db = open_memory_for_tests();
    synced_note(&db, "n");
    write(&db, "n", P, &[set("day", "\"2026-12-08\"")]);
    let remote = NotePayload {
        payload_schema: Some(4),
        yrs_state: vec![1, 2, 3],
        body: "Converted".into(),
        ..remote_note("n", None, None)
    };
    apply_note_payload(&db, &remote, "uid", "etag_new", None, true).unwrap();

    let notes: i64 = db
        .with_conn(|c| Ok(c.query_row("SELECT count(*) FROM notes", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(notes, 1, "no copy");
    assert!(data_of(&db, "n").is_empty());
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_data_write_on_one_device_keeps_a_rename_and_a_trash_from_the_other() {
    let (account, username) = signup("plugin-data-meta");
    let laptop = open_memory_for_tests();
    let phone = open_memory_for_tests();
    new_note(&laptop, "n");
    sync(&laptop, &account, &username).unwrap();
    sync(&phone, &account, &username).unwrap();

    // The laptop's plugin marks the note while the phone renames it.
    write(&laptop, "n", P, &[set("day", "\"2026-12-08\"")]);
    rename(&phone, "n", "Renamed");
    sync(&phone, &account, &username).unwrap();
    sync(&laptop, &account, &username).unwrap();
    sync(&phone, &account, &username).unwrap();
    for device in [&laptop, &phone] {
        let marked = vec![pair("day", "\"2026-12-08\"")];
        assert_eq!(note(device, "n"), ("Renamed".into(), false, marked));
        assert!(!unsent(device, "n"));
    }

    // Again, with the phone putting it in the trash.
    write(&laptop, "n", P, &[set("day", "\"2026-12-09\"")]);
    phone
        .with_conn(|c| mindstream_storage_core::notes::trash(c, "n"))
        .unwrap();
    sync(&phone, &account, &username).unwrap();
    sync(&laptop, &account, &username).unwrap();
    sync(&phone, &account, &username).unwrap();
    for device in [&laptop, &phone] {
        let marked = vec![pair("day", "\"2026-12-09\"")];
        assert_eq!(note(device, "n"), ("Renamed".into(), true, marked));
        assert!(!unsent(device, "n"));
    }
}

/// A synced ink note whose one page this device has read since. Returns the
/// note's state without the text.
fn note_with_unsent_recognized_text(db: &Db) -> Vec<u8> {
    use mindstream_storage_core::handwriting;

    synced_note(db, "n");
    let state = yrs_doc::ink_note_for_tests(&[("a", vec![vec![(10.0, 10.0)]])]);
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET note_kind = 'ink', yrs_state = ?1, modified = 60000,
                    rev = rev + 1, pushed_rev = rev + 1 WHERE id = 'n'",
            params![state],
        )?;
        handwriting::recognizer_enabled(c, P)
    })
    .unwrap();
    db.with_conn_mut(|c| {
        let page = handwriting::subject(c, P, "n", None)?
            .unwrap()
            .pages
            .remove(0);
        for text in ["helo", "hello"] {
            let outcome = handwriting::set_recognized_text(c, P, "n", "a", &page.signature, text)?;
            assert_eq!(outcome, handwriting::WriteOutcome::Written);
        }
        Ok(())
    })
    .unwrap();
    state
}

/// Reading a note's handwriting is no edit of it, so what another device did
/// to the note meanwhile stands: its name and its later `modified`, which a
/// delete made before that edit is held against.
#[test]
fn a_pull_takes_the_name_and_time_over_unsent_recognized_text() {
    let db = open_memory_for_tests();
    let state = note_with_unsent_recognized_text(&db);

    let mut remote = remote_note("n", None, None);
    remote.note_kind = "ink".into();
    remote.yrs_state = state;
    remote.modified = 120_000;
    apply_note_payload(&db, &remote, "uid", "etag_new", None, true).unwrap();

    let (title, modified, merged): (String, i64, Vec<u8>) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT title, modified, yrs_state FROM notes WHERE id = 'n'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap();
    assert_eq!((title.as_str(), modified), ("Remote Title", 120_000));
    assert_eq!(yrs_doc::ink_recognized(&merged)["a"].text, "hello");
    assert!(unsent(&db, "n"), "the server lacks the recognized text");
}

/// Nor does it bring back a note another device deleted for good.
#[test]
fn unsent_recognized_text_does_not_revive_a_deleted_note() {
    let db = open_memory_for_tests();
    note_with_unsent_recognized_text(&db);
    db.with_conn(|c| apply_remote_delete(c, "notes", "uid", None, &Fate::for_good()))
        .unwrap();
    let left: i64 = db
        .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(left, 0);
}
