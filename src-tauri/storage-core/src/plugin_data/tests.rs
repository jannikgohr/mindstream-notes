use rusqlite::{params, Connection};

use super::*;
use crate::notes::{self, CreateNote, NoteKind, UpdateNote};

const P: &str = "com.example.reader";
const Q: &str = "com.example.other";

fn vault() -> Connection {
    let mut conn = Connection::open_in_memory().unwrap();
    crate::migrations::run(&mut conn).unwrap();
    conn
}

fn create(conn: &Connection, kind: NoteKind, plugin_data: Option<Initial>) -> AppResult<String> {
    Ok(notes::create(
        conn,
        CreateNote {
            title: Some("n".into()),
            body: Some("hello".into()),
            parent_collection_id: None,
            note_kind: Some(kind),
            tags: Vec::new(),
            plugin_data,
            folio: false,
        },
    )?
    .summary
    .id)
}

/// A Markdown note no editor has opened: it has no editor document.
fn note(conn: &Connection) -> String {
    create(conn, NoteKind::Markdown, None).unwrap()
}

fn stored(conn: &Connection, id: &str) -> Vec<u8> {
    conn.query_row(
        "SELECT plugin_data_state FROM notes WHERE id = ?1",
        params![id],
        |row| row.get::<_, Option<Vec<u8>>>(0),
    )
    .unwrap()
    .unwrap_or_default()
}

fn set(key: &str, json: &str) -> (String, Option<String>) {
    (key.into(), Some(json.into()))
}

fn del(key: &str) -> (String, Option<String>) {
    (key.into(), None)
}

fn entries(conn: &Connection, plugin: &str, id: &str) -> Vec<(String, String)> {
    subject(conn, plugin, id)
        .unwrap()
        .unwrap()
        .entries
        .into_iter()
        .collect()
}

fn pair(key: &str, json: &str) -> (String, String) {
    (key.into(), json.into())
}

/// `(modified, change_seq, rev)`.
fn stamps(conn: &Connection, id: &str) -> (i64, i64, i64) {
    conn.query_row(
        "SELECT modified, change_seq, rev FROM notes WHERE id = ?1",
        params![id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .unwrap()
}

/// The index rows, as `(note, plugin, key, value)`, after settling.
fn index(conn: &Connection) -> Vec<(String, String, String, Value)> {
    settle(conn).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT note_id, plugin_id, key, value FROM note_plugin_data
             ORDER BY note_id, plugin_id, key",
        )
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn set_get_delete_and_list_round_trip() {
    let mut conn = vault();
    let id = note(&conn);
    let (modified, change_seq, rev) = stamps(&conn, &id);
    let outcome = write(
        &mut conn,
        P,
        &id,
        &[set("progress", "0.5"), set("tags", r#"["a","b"]"#)],
    )
    .unwrap();
    assert_eq!(outcome, WriteOutcome::Written);
    assert_eq!(
        entries(&conn, P, &id),
        [pair("progress", "0.5"), pair("tags", r#"["a","b"]"#)]
    );
    assert_eq!(
        stamps(&conn, &id),
        (modified, change_seq, rev + 1),
        "the write syncs, and is no edit of the note"
    );

    write(&mut conn, P, &id, &[del("progress"), set("tags", "[]")]).unwrap();
    assert_eq!(entries(&conn, P, &id), [pair("tags", "[]")]);
    // The last write to a key wins, even when it restores the old value.
    write(&mut conn, P, &id, &[del("tags"), set("tags", "[]")]).unwrap();
    assert_eq!(entries(&conn, P, &id), [pair("tags", "[]")]);
    let note = notes::load(&conn, &id).unwrap();
    assert_eq!(note.body, "hello");
    assert!(note.yrs_state.is_empty(), "no editor document was made");
}

#[test]
fn a_plugin_reaches_only_its_own_map() {
    let mut conn = vault();
    let id = note(&conn);
    write(&mut conn, P, &id, &[set("k", "1")]).unwrap();
    write(&mut conn, Q, &id, &[set("k", "2"), set("q", "true")]).unwrap();
    assert_eq!(entries(&conn, P, &id), [pair("k", "1")]);
    assert_eq!(entries(&conn, Q, &id), [pair("k", "2"), pair("q", "true")]);

    write(&mut conn, P, &id, &[del("k"), del("q")]).unwrap();
    assert_eq!(entries(&conn, Q, &id), [pair("k", "2"), pair("q", "true")]);
    let owners: Vec<_> = carried(&conn, &id)
        .unwrap()
        .into_iter()
        .map(|c| c.plugin_id)
        .collect();
    assert_eq!(owners, [Q]);
}

#[test]
fn bad_keys_and_values_are_refused() {
    let mut conn = vault();
    let id = note(&conn);
    for bad in [
        set("", "1"),
        set(&"k".repeat(MAX_KEY_BYTES + 1), "1"),
        set("k", "{nope"),
    ] {
        assert!(matches!(
            write(&mut conn, P, &id, &[bad]),
            Err(AppError::InvalidArg(_))
        ));
    }
    assert!(entries(&conn, P, &id).is_empty());
}

#[test]
fn a_write_past_the_cap_is_refused_and_keeps_the_old_value() {
    let mut conn = vault();
    let id = note(&conn);
    let fits = format!("\"{}\"", "x".repeat(MAX_BYTES - 1 - 2));
    assert_eq!(fits.len() + 1, MAX_BYTES);
    assert_eq!(
        write(&mut conn, P, &id, &[set("a", &fits)]).unwrap(),
        WriteOutcome::Written
    );
    let before = stored(&conn, &id);

    let outcome = write(&mut conn, P, &id, &[set("b", "1")]).unwrap();
    assert_eq!(outcome, WriteOutcome::TooLarge);
    let bigger = format!("\"{}\"", "y".repeat(MAX_BYTES));
    assert_eq!(
        write(&mut conn, P, &id, &[set("a", &bigger)]).unwrap(),
        WriteOutcome::TooLarge
    );
    assert_eq!(stored(&conn, &id), before);
    assert_eq!(entries(&conn, P, &id), [pair("a", &fits)]);

    // Another plugin has its own allowance.
    assert_eq!(
        write(&mut conn, Q, &id, &[set("b", "1")]).unwrap(),
        WriteOutcome::Written
    );
}

#[test]
fn data_a_merge_took_past_the_cap_may_still_shrink() {
    let mut conn = vault();
    let id = note(&conn);
    let half = format!("\"{}\"", "x".repeat(MAX_BYTES / 2));
    // Two devices each wrote half; the merge holds both.
    let merged =
        yrs_doc::write_plugin_data(&[], P, &[set("a", &half), set("b", &half), set("c", "1")])
            .unwrap();
    conn.execute(
        "UPDATE notes SET plugin_data_state = ?2 WHERE id = ?1",
        params![id, merged],
    )
    .unwrap();
    assert_eq!(
        write(&mut conn, P, &id, &[set("d", "1")]).unwrap(),
        WriteOutcome::TooLarge
    );
    assert_eq!(
        write(&mut conn, P, &id, &[del("c")]).unwrap(),
        WriteOutcome::Written
    );
    assert_eq!(
        write(&mut conn, P, &id, &[set("a", "1")]).unwrap(),
        WriteOutcome::Written
    );
}

#[test]
fn removal_deletes_one_plugins_data_and_nothing_else() {
    let mut conn = vault();
    let id = note(&conn);
    write(&mut conn, P, &id, &[set("a", "1"), set("b", "2")]).unwrap();
    write(&mut conn, Q, &id, &[set("c", "3")]).unwrap();
    assert_eq!(
        carried(&conn, &id).unwrap(),
        [
            Carried {
                plugin_id: Q.into(),
                keys: 1,
                bytes: 2
            },
            Carried {
                plugin_id: P.into(),
                keys: 2,
                bytes: 4
            }
        ]
    );
    remove(&mut conn, &id, P).unwrap();
    assert!(entries(&conn, P, &id).is_empty());
    assert_eq!(carried(&conn, &id).unwrap().len(), 1);
    assert_eq!(index(&conn).len(), 1);
}

#[test]
fn a_read_only_share_is_refused_and_cannot_be_cleared() {
    let mut conn = vault();
    let id = note(&conn);
    write(&mut conn, P, &id, &[set("a", "1")]).unwrap();
    crate::spaces::share_for_tests(&conn, "scope", Some("read_only"), Some("ada"), false).unwrap();
    conn.execute(
        "UPDATE notes SET space_id = 'scope' WHERE id = ?1",
        params![id],
    )
    .unwrap();
    assert!(!subject(&conn, P, &id).unwrap().unwrap().editable);
    assert_eq!(
        write(&mut conn, P, &id, &[set("a", "2")]).unwrap(),
        WriteOutcome::ReadOnly
    );
    assert!(remove(&mut conn, &id, P).is_err());
    assert_eq!(entries(&conn, P, &id), [pair("a", "1")]);
}

#[test]
fn every_note_kind_takes_data_and_editor_saves_leave_it() {
    let mut conn = vault();
    for kind in [
        NoteKind::Markdown,
        NoteKind::Pdf,
        NoteKind::Plugin("plugin.com.example.doc.page".into()),
    ] {
        let id = create(&conn, kind, None).unwrap();
        write(&mut conn, P, &id, &[set("a", "1")]).unwrap();
        // A body-only save, as an import or a template makes, and a save
        // that replaces the editor state without naming its revision.
        notes::update(
            &mut conn,
            UpdateNote {
                body: Some("edited".into()),
                ..update(&id)
            },
        )
        .unwrap();
        notes::update(
            &mut conn,
            UpdateNote {
                yrs_state: Some(yrs_doc::editor_state_for_tests("other")),
                ..update(&id)
            },
        )
        .unwrap();
        assert_eq!(entries(&conn, P, &id), [pair("a", "1")]);
    }
}

#[test]
fn a_note_is_created_with_data() {
    let conn = vault();
    let initial = |entries: &[(&str, &str)]| Initial {
        plugin_id: P.into(),
        entries: entries
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
    };
    let id = create(
        &conn,
        NoteKind::Markdown,
        Some(initial(&[("day", "\"2026-12-08\"")])),
    )
    .unwrap();
    assert_eq!(entries(&conn, P, &id), [pair("day", "\"2026-12-08\"")]);
    assert_eq!(
        index(&conn),
        [(id, P.into(), "day".into(), Value::Text("2026-12-08".into()))]
    );

    let notes_before: i64 = conn
        .query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))
        .unwrap();
    let too_large = format!("\"{}\"", "x".repeat(MAX_BYTES));
    for bad in [
        initial(&[("day", "{nope")]),
        initial(&[("", "1")]),
        initial(&[("a", &too_large)]),
    ] {
        assert!(matches!(
            create(&conn, NoteKind::Markdown, Some(bad)),
            Err(AppError::InvalidArg(_))
        ));
    }
    let notes_after: i64 = conn
        .query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(notes_after, notes_before, "a refused note is not created");
}

#[test]
fn the_index_holds_short_strings_and_numbers_as_values() {
    let mut conn = vault();
    let id = note(&conn);
    let long = format!("\"{}\"", "x".repeat(MAX_INDEXED_STRING_BYTES + 1));
    let longest = format!("\"{}\"", "x".repeat(MAX_INDEXED_STRING_BYTES));
    write(
        &mut conn,
        P,
        &id,
        &[
            set("day", "\"2026-12-08\""),
            set("count", "3"),
            set("big", "18446744073709551615"),
            set("ratio", "0.5"),
            set("longest", &longest),
            set("long", &long),
            set("object", r#"{"a":1}"#),
            set("list", "[1]"),
            set("flag", "true"),
            set("none", "null"),
        ],
    )
    .unwrap();
    let rows: Vec<_> = index(&conn)
        .into_iter()
        .map(|(_, _, key, value)| (key, value))
        .collect();
    assert_eq!(
        rows,
        [
            ("big".into(), Value::Real(18446744073709551615.0)),
            ("count".into(), Value::Integer(3)),
            ("day".into(), Value::Text("2026-12-08".into())),
            (
                "longest".into(),
                Value::Text("x".repeat(MAX_INDEXED_STRING_BYTES))
            ),
            ("ratio".into(), Value::Real(0.5)),
        ]
    );
}

#[test]
fn find_reads_a_number_back_as_it_was_stored() {
    let mut conn = vault();
    let id = note(&conn);
    // Without `float_roundtrip` it reads as the double below it.
    let number = "104.03003057534521";
    write(&mut conn, P, &id, &[set("k", number)]).unwrap();
    assert_eq!(super::index(&conn, P).unwrap()[0].json, number);
    assert_eq!(lookup(&conn, P, "k", number).unwrap(), Some(id));
}

#[test]
fn the_index_follows_every_write_path_and_deletes() {
    let mut conn = vault();
    let id = note(&conn);
    write(&mut conn, P, &id, &[set("a", "1"), set("b", "2")]).unwrap();
    assert_eq!(index(&conn).len(), 2);

    // A write path that never settles, such as a pulled note: the reader
    // settles first.
    let other = yrs_doc::write_plugin_data(&[], Q, &[set("c", "\"x\"")]).unwrap();
    conn.execute(
        "UPDATE notes SET plugin_data_state = ?2 WHERE id = ?1",
        params![id, other],
    )
    .unwrap();
    assert_eq!(
        index(&conn),
        [(id.clone(), Q.into(), "c".into(), Value::Text("x".into()))]
    );

    conn.execute("DELETE FROM notes WHERE id = ?1", params![id])
        .unwrap();
    assert!(index(&conn).is_empty());
    let marks: i64 = conn
        .query_row("SELECT COUNT(*) FROM note_plugin_data_stale", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(marks, 0);
}

#[test]
fn a_trashed_note_is_no_subject_but_still_lists_its_data() {
    let mut conn = vault();
    let id = note(&conn);
    write(&mut conn, P, &id, &[set("a", "1")]).unwrap();
    conn.execute("UPDATE notes SET trashed_at = 1 WHERE id = ?1", params![id])
        .unwrap();
    assert_eq!(subject(&conn, P, &id).unwrap(), None);
    assert_eq!(
        write(&mut conn, P, &id, &[set("a", "2")]).unwrap(),
        WriteOutcome::Gone
    );
    assert_eq!(carried(&conn, &id).unwrap().len(), 1);
    remove(&mut conn, &id, P).unwrap();
    assert!(carried(&conn, &id).unwrap().is_empty());
}

fn update(id: &str) -> UpdateNote {
    UpdateNote {
        id: id.into(),
        title: None,
        body: None,
        parent_collection_id: None,
        position: None,
        tags: None,
        yrs_state: None,
        base_revision: None,
        payload_schema: None,
    }
}

#[test]
fn two_devices_writing_different_keys_merge() {
    let mut laptop = vault();
    let mut phone = vault();
    let id_laptop = note(&laptop);
    let id_phone = note(&phone);
    write(
        &mut laptop,
        P,
        &id_laptop,
        &[set("laptop", "1"), set("both", "\"l\"")],
    )
    .unwrap();
    write(&mut phone, P, &id_phone, &[set("phone", "2")]).unwrap();
    write(&mut phone, Q, &id_phone, &[set("other", "3")]).unwrap();

    let from_laptop = stored(&laptop, &id_laptop);
    let from_phone = stored(&phone, &id_phone);
    for merged in [
        yrs_doc::merge_remote(&from_laptop, &from_phone),
        yrs_doc::merge_remote(&from_phone, &from_laptop),
    ] {
        let data: Vec<_> = yrs_doc::plugin_data(&merged, P).into_iter().collect();
        assert_eq!(
            data,
            [
                pair("both", "\"l\""),
                pair("laptop", "1"),
                pair("phone", "2")
            ]
        );
        assert_eq!(yrs_doc::plugin_data_owners(&merged), [Q, P]);
    }
}

#[test]
fn the_index_a_plugin_finds_by_leaves_out_the_trash_and_others_shares() {
    let mut conn = vault();
    let day = |conn: &mut Connection, json: &str| {
        let id = note(conn);
        write(conn, P, &id, &[set("day", json)]).unwrap();
        id
    };
    let later = day(&mut conn, "\"2026-12-09\"");
    let number = day(&mut conn, "3");
    let earlier = day(&mut conn, "\"2026-12-08\"");
    let trashed = day(&mut conn, "\"2026-12-07\"");
    conn.execute(
        "UPDATE notes SET trashed_at = 1 WHERE id = ?1",
        params![trashed],
    )
    .unwrap();
    let theirs = day(&mut conn, "\"2026-12-06\"");
    let mine = day(&mut conn, "\"2026-12-05\"");
    crate::spaces::share_for_tests(&conn, "theirs", Some("read_write"), Some("ada"), false)
        .unwrap();
    crate::spaces::share_for_tests(&conn, "mine", Some("admin"), None, true).unwrap();
    for (id, space) in [(&theirs, "theirs"), (&mine, "mine")] {
        conn.execute(
            "UPDATE notes SET space_id = ?2 WHERE id = ?1",
            params![id, space],
        )
        .unwrap();
    }
    write(&mut conn, Q, &later, &[set("day", "\"2026-12-01\"")]).unwrap();

    let found: Vec<_> = super::index(&conn, P)
        .unwrap()
        .into_iter()
        .map(|i| (i.note_id, i.key, i.json))
        .collect();
    let row = |id: &String, json: &str| (id.clone(), "day".to_string(), json.to_string());
    assert_eq!(
        found,
        [
            row(&number, "3"),
            row(&mine, "\"2026-12-05\""),
            row(&earlier, "\"2026-12-08\""),
            row(&later, "\"2026-12-09\""),
        ]
    );
}

#[test]
fn a_lookup_finds_the_oldest_marked_note_outside_the_trash() {
    let mut conn = vault();
    let marked = |conn: &mut Connection, created: i64| {
        let id = note(conn);
        write(conn, P, &id, &[set("day", "\"2026-12-08\"")]).unwrap();
        conn.execute(
            "UPDATE notes SET created = ?2 WHERE id = ?1",
            params![id, created],
        )
        .unwrap();
        id
    };
    let find = |conn: &Connection, json: &str| lookup(conn, P, "day", json).unwrap();
    assert_eq!(find(&conn, "\"2026-12-08\""), None);

    let newer = marked(&mut conn, 300);
    let older = marked(&mut conn, 200);
    let oldest = marked(&mut conn, 100);
    assert_eq!(find(&conn, "\"2026-12-08\"").as_ref(), Some(&oldest));
    conn.execute(
        "UPDATE notes SET trashed_at = 1 WHERE id = ?1",
        params![oldest],
    )
    .unwrap();
    assert_eq!(find(&conn, "\"2026-12-08\"").as_ref(), Some(&older));
    crate::spaces::share_for_tests(&conn, "theirs", Some("read_write"), Some("ada"), false)
        .unwrap();
    conn.execute(
        "UPDATE notes SET space_id = 'theirs' WHERE id = ?1",
        params![older],
    )
    .unwrap();
    assert_eq!(find(&conn, "\"2026-12-08\"").as_ref(), Some(&newer));

    assert_eq!(find(&conn, "\"2026-12-09\""), None);
    assert_eq!(lookup(&conn, Q, "day", "\"2026-12-08\"").unwrap(), None);
    for bad in ["{}", "true", "nope"] {
        assert!(matches!(
            lookup(&conn, P, "day", bad),
            Err(AppError::InvalidArg(_))
        ));
    }
}
