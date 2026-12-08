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

fn note(conn: &Connection, kind: NoteKind, state: Option<&[u8]>) -> String {
    let note = notes::create(
        conn,
        CreateNote {
            title: Some("n".into()),
            body: Some("hello".into()),
            parent_collection_id: None,
            note_kind: Some(kind),
            tags: Vec::new(),
        },
    )
    .unwrap();
    conn.execute(
        "UPDATE notes SET yrs_state = ?2, rev = rev + 1, pushed_rev = rev + 1 WHERE id = ?1",
        params![note.summary.id, state],
    )
    .unwrap();
    note.summary.id
}

fn editor_note(conn: &Connection) -> String {
    note(
        conn,
        NoteKind::Markdown,
        Some(&yrs_doc::editor_state_for_tests("hello")),
    )
}

fn stored(conn: &Connection, id: &str) -> Vec<u8> {
    conn.query_row(
        "SELECT yrs_state FROM notes WHERE id = ?1",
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

#[test]
fn set_get_delete_and_list_round_trip() {
    let mut conn = vault();
    let id = editor_note(&conn);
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
    let unsent: i64 = conn
        .query_row(
            "SELECT rev > pushed_rev FROM notes WHERE id = ?1",
            [&id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(unsent, 1, "the write syncs");

    write(&mut conn, P, &id, &[del("progress"), set("tags", "[]")]).unwrap();
    assert_eq!(entries(&conn, P, &id), [pair("tags", "[]")]);
    // The last write to a key wins, even when it restores the old value.
    write(&mut conn, P, &id, &[del("tags"), set("tags", "[]")]).unwrap();
    assert_eq!(entries(&conn, P, &id), [pair("tags", "[]")]);
    assert!(
        yrs_doc::live_strings(&stored(&conn, &id)).contains("hello"),
        "the note body is untouched"
    );
}

#[test]
fn a_plugin_reaches_only_its_own_map() {
    let mut conn = vault();
    let id = editor_note(&conn);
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
    let id = editor_note(&conn);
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
    let id = editor_note(&conn);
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
fn removal_deletes_one_plugins_data_and_nothing_else() {
    let mut conn = vault();
    let id = editor_note(&conn);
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
    assert!(yrs_doc::live_strings(&stored(&conn, &id)).contains("hello"));
}

#[test]
fn a_read_only_share_is_refused_and_cannot_be_cleared() {
    let mut conn = vault();
    let id = editor_note(&conn);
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
fn a_note_without_a_document_holds_no_data_and_takes_none() {
    let mut conn = vault();
    let id = note(&conn, NoteKind::Markdown, None);
    let snapshot = subject(&conn, P, &id).unwrap().unwrap();
    assert!(!snapshot.has_document && snapshot.entries.is_empty());
    assert_eq!(
        write(&mut conn, P, &id, &[set("a", "1")]).unwrap(),
        WriteOutcome::NoDocument
    );
    assert!(stored(&conn, &id).is_empty(), "no document was made");
    // So a body-only save, as an import or a template makes, still works.
    notes::update(
        &mut conn,
        UpdateNote {
            body: Some("edited".into()),
            ..update(&id)
        },
    )
    .unwrap();
}

#[test]
fn a_plugin_document_keeps_its_data_through_body_saves() {
    let mut conn = vault();
    let kind = NoteKind::Plugin("plugin.com.example.doc.page".into());
    let id = note(&conn, kind, None);
    assert_eq!(
        write(&mut conn, P, &id, &[set("a", "1")]).unwrap(),
        WriteOutcome::NoDocument
    );
    // Its first save makes the document that mirrors the body.
    notes::update(
        &mut conn,
        UpdateNote {
            body: Some("first".into()),
            ..update(&id)
        },
    )
    .unwrap();
    assert_eq!(
        write(&mut conn, P, &id, &[set("a", "1")]).unwrap(),
        WriteOutcome::Written
    );
    notes::update(
        &mut conn,
        UpdateNote {
            body: Some("second".into()),
            ..update(&id)
        },
    )
    .unwrap();
    assert_eq!(entries(&conn, P, &id), [pair("a", "1")]);
    assert_eq!(yrs_doc::to_markdown(&stored(&conn, &id)), "second");
}

#[test]
fn a_trashed_note_is_no_subject_but_still_lists_its_data() {
    let mut conn = vault();
    let id = editor_note(&conn);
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
        favourite: None,
        base_revision: None,
    }
}

fn revision(conn: &Connection, id: &str) -> i64 {
    notes::load(conn, id).unwrap().revision
}

#[test]
fn a_write_while_the_editor_is_open_survives_its_saves() {
    let mut conn = vault();
    let id = editor_note(&conn);
    // The editor opens the note.
    let mut editor = stored(&conn, &id);
    let mut base = revision(&conn, &id);

    // The plugin writes while it is open; the editor does not hear of it.
    write(&mut conn, P, &id, &[set("a", "1")]).unwrap();

    // The editor saves an edit made from what it opened: merged, not replaced.
    editor = yrs_doc::append_editor_block_for_tests(&editor, 7, "typed", None);
    let saved = notes::update(
        &mut conn,
        UpdateNote {
            body: Some("hello\n\ntyped".into()),
            yrs_state: Some(editor.clone()),
            base_revision: Some(base),
            ..update(&id)
        },
    )
    .unwrap();
    assert_eq!(entries(&conn, P, &id), [pair("a", "1")]);
    assert!(yrs_doc::live_strings(&stored(&conn, &id)).contains("typed"));

    // It takes in what was saved, so its next save carries the data too.
    editor = yrs_doc::merge_remote(&editor, &saved.yrs_state);
    base = saved.revision;
    editor = yrs_doc::append_editor_block_for_tests(&editor, 7, "more", None);
    notes::update(
        &mut conn,
        UpdateNote {
            body: Some("hello\n\ntyped\n\nmore".into()),
            yrs_state: Some(editor),
            base_revision: Some(base),
            ..update(&id)
        },
    )
    .unwrap();
    let live = yrs_doc::live_strings(&stored(&conn, &id));
    assert!(live.contains("typed") && live.contains("more"));
    assert_eq!(entries(&conn, P, &id), [pair("a", "1")]);

    // A removal while it is open sticks the same way.
    let editor = stored(&conn, &id);
    let base = revision(&conn, &id);
    remove(&mut conn, &id, P).unwrap();
    notes::update(
        &mut conn,
        UpdateNote {
            body: Some("hello".into()),
            yrs_state: Some(editor),
            base_revision: Some(base),
            ..update(&id)
        },
    )
    .unwrap();
    assert!(entries(&conn, P, &id).is_empty());
}

#[test]
fn a_write_while_closed_is_there_when_the_editor_opens() {
    let mut conn = vault();
    let id = editor_note(&conn);
    write(&mut conn, P, &id, &[set("a", "1")]).unwrap();
    let opened = stored(&conn, &id);
    let base = revision(&conn, &id);
    let edited = yrs_doc::append_editor_block_for_tests(&opened, 7, "typed", None);
    notes::update(
        &mut conn,
        UpdateNote {
            body: Some("hello\n\ntyped".into()),
            yrs_state: Some(edited),
            base_revision: Some(base),
            ..update(&id)
        },
    )
    .unwrap();
    assert_eq!(entries(&conn, P, &id), [pair("a", "1")]);
}

#[test]
fn two_devices_writing_different_keys_merge() {
    let base = yrs_doc::editor_state_for_tests("hello");
    let mut laptop = vault();
    let mut phone = vault();
    let id_laptop = note(&laptop, NoteKind::Markdown, Some(&base));
    let id_phone = note(&phone, NoteKind::Markdown, Some(&base));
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
        assert!(yrs_doc::live_strings(&merged).contains("hello"));
    }
}

#[test]
fn a_state_only_save_keeps_the_data_when_it_names_its_revision() {
    let mut conn = vault();
    let opened = yrs_doc::editor_state_for_tests("annotations");
    let id = note(&conn, NoteKind::Pdf, Some(&opened));
    let base = revision(&conn, &id);
    write(&mut conn, P, &id, &[set("a", "1")]).unwrap();
    let edited = yrs_doc::append_editor_block_for_tests(&opened, 7, "mark", None);
    notes::update(
        &mut conn,
        UpdateNote {
            yrs_state: Some(edited.clone()),
            base_revision: Some(base),
            ..update(&id)
        },
    )
    .unwrap();
    assert_eq!(entries(&conn, P, &id), [pair("a", "1")]);
    assert!(yrs_doc::live_strings(&stored(&conn, &id)).contains("mark"));

    // Without it the save replaces, which is why every editor names it.
    write(&mut conn, P, &id, &[set("b", "2")]).unwrap();
    notes::update(
        &mut conn,
        UpdateNote {
            yrs_state: Some(edited),
            ..update(&id)
        },
    )
    .unwrap();
    assert!(entries(&conn, P, &id).is_empty());
}
