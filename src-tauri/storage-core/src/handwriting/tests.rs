use rusqlite::{params, Connection};

use super::*;
use crate::notes::{self, CreateNote, NoteKind};

const P: &str = "com.example.recognizer";

fn vault() -> Connection {
    let mut conn = Connection::open_in_memory().unwrap();
    crate::migrations::run(&mut conn).unwrap();
    conn
}

fn ink_state(pages: &[yrs_doc::TestInkPage]) -> Vec<u8> {
    yrs_doc::ink_note_for_tests(pages)
}

fn ink_note(conn: &Connection, state: &[u8]) -> String {
    let note = notes::create(
        conn,
        CreateNote {
            title: Some("ink".into()),
            body: Some(String::new()),
            parent_collection_id: None,
            note_kind: Some(NoteKind::Ink),
            tags: Vec::new(),
            plugin_data: None,
            folio: false,
        },
    )
    .unwrap();
    conn.execute(
        "UPDATE notes SET yrs_state = ?2, pushed_rev = rev, pdf_text = 'cached', pdf_text_signature = 'x' WHERE id = ?1",
        params![note.summary.id, state],
    )
    .unwrap();
    note.summary.id
}

fn stored_state(conn: &Connection, id: &str) -> Vec<u8> {
    conn.query_row(
        "SELECT yrs_state FROM notes WHERE id = ?1",
        params![id],
        |row| row.get(0),
    )
    .unwrap()
}

/// Sets when the note was last edited, to one minute into 1970.
fn edited_long_ago(conn: &Connection, id: &str) {
    conn.execute(
        "UPDATE notes SET modified = 60000, rev = rev + 1, pushed_rev = rev + 1 WHERE id = ?1",
        params![id],
    )
    .unwrap();
}

/// `(modified, whether the note needs pushing)`.
fn edited(conn: &Connection, id: &str) -> (i64, bool) {
    conn.query_row(
        "SELECT modified, rev > pushed_rev FROM notes WHERE id = ?1",
        params![id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .unwrap()
}

fn write(conn: &mut Connection, id: &str, page: &str, signature: &str) -> WriteOutcome {
    set_recognized_text(conn, P, id, page, signature, "hello").unwrap()
}

#[test]
fn the_subject_lists_pages_and_renders_only_the_named_page() {
    let conn = vault();
    let id = ink_note(
        &conn,
        &ink_state(&[("a", vec![vec![(10.0, 10.0), (50.0, 40.0)]]), ("b", vec![])]),
    );
    let subject = subject(&conn, P, &id, Some("a")).unwrap().unwrap();
    assert_eq!(subject.pages.len(), 2);
    assert!(subject.pages[0].has_strokes && !subject.pages[1].has_strokes);
    assert!(subject.editable && !subject.active);
    let render = subject.render.unwrap();
    assert_eq!(render.signature, subject.pages[0].signature);
    #[cfg(feature = "ink-render")]
    assert!(render.png.starts_with(b"\x89PNG"));
    #[cfg(not(feature = "ink-render"))]
    {
        assert!(render.png.is_empty());
        assert_eq!(render.strokes.len(), 1);
    }

    // A page without strokes has no image.
    let blank = super::subject(&conn, P, &id, Some("b")).unwrap().unwrap();
    assert_eq!(blank.render, None);
}

#[test]
fn only_the_active_recognizer_writes_and_only_for_current_strokes() {
    let mut conn = vault();
    let state = ink_state(&[("a", vec![vec![(10.0, 10.0), (50.0, 40.0)]])]);
    let id = ink_note(&conn, &state);
    let signature = subject(&conn, P, &id, None).unwrap().unwrap().pages[0]
        .signature
        .clone();

    assert_eq!(
        write(&mut conn, &id, "a", &signature),
        WriteOutcome::NotActiveRecognizer
    );
    recognizer_enabled(&conn, P).unwrap();
    assert_eq!(write(&mut conn, &id, "a", "1:other"), WriteOutcome::Stale);
    assert_eq!(
        write(&mut conn, &id, "gone", &signature),
        WriteOutcome::Stale
    );
    assert_eq!(stored_state(&conn, &id), state);

    assert_eq!(
        write(&mut conn, &id, "a", &signature),
        WriteOutcome::Written
    );
    let (dirty, cached): (bool, Option<String>) = conn
        .query_row(
            "SELECT rev > pushed_rev, pdf_text FROM notes WHERE id = ?1",
            params![id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert!(dirty, "the write syncs");
    assert_eq!(cached, None, "search text is rebuilt");
    let entry = &yrs_doc::ink_recognized(&stored_state(&conn, &id))["a"];
    assert_eq!(
        (
            entry.text.as_str(),
            entry.signature.as_str(),
            entry.plugin.as_str()
        ),
        ("hello", signature.as_str(), P)
    );
}

#[test]
fn the_write_rechecks_strokes_changed_after_the_snapshot() {
    let mut conn = vault();
    let id = ink_note(&conn, &ink_state(&[("a", vec![vec![(10.0, 10.0)]])]));
    recognizer_enabled(&conn, P).unwrap();
    let signature = subject(&conn, P, &id, Some("a"))
        .unwrap()
        .unwrap()
        .render
        .unwrap()
        .signature;
    let edited = ink_state(&[("a", vec![vec![(10.0, 10.0)], vec![(90.0, 90.0)]])]);
    conn.execute(
        "UPDATE notes SET yrs_state = ?2 WHERE id = ?1",
        params![id, edited],
    )
    .unwrap();
    assert_eq!(write(&mut conn, &id, "a", &signature), WriteOutcome::Stale);
}

#[test]
fn a_read_only_share_is_refused() {
    let mut conn = vault();
    let id = ink_note(&conn, &ink_state(&[("a", vec![vec![(10.0, 10.0)]])]));
    recognizer_enabled(&conn, P).unwrap();
    crate::spaces::share_for_tests(&conn, "scope", Some("read_only"), Some("ada"), false).unwrap();
    conn.execute(
        "UPDATE notes SET space_id = 'scope' WHERE id = ?1",
        params![id],
    )
    .unwrap();
    let subject = subject(&conn, P, &id, None).unwrap().unwrap();
    assert!(!subject.editable);
    assert_eq!(
        write(&mut conn, &id, "a", &subject.pages[0].signature),
        WriteOutcome::ReadOnly
    );
    assert_eq!(remove_all(&mut conn, false).unwrap(), Removal::default());
}

#[test]
fn writes_prune_entries_of_pages_that_are_gone_or_blank() {
    let mut conn = vault();
    recognizer_enabled(&conn, P).unwrap();
    let id = ink_note(
        &conn,
        &ink_state(&[
            ("a", vec![vec![(10.0, 10.0)]]),
            ("b", vec![vec![(5.0, 5.0)]]),
        ]),
    );
    let pages = subject(&conn, P, &id, None).unwrap().unwrap().pages;
    write(&mut conn, &id, "b", &pages[1].signature);
    // Page b loses its strokes.
    let mut state = ink_state(&[("a", vec![vec![(10.0, 10.0)]]), ("b", vec![])]);
    let entries = yrs_doc::ink_recognized(&stored_state(&conn, &id));
    state = yrs_doc::write_ink_recognized(&state, &[("b".to_string(), Some(entries["b"].clone()))])
        .unwrap();
    conn.execute(
        "UPDATE notes SET yrs_state = ?2 WHERE id = ?1",
        params![id, state],
    )
    .unwrap();
    write(&mut conn, &id, "a", &pages[0].signature);
    let entries = yrs_doc::ink_recognized(&stored_state(&conn, &id));
    assert_eq!(entries.keys().collect::<Vec<_>>(), vec!["a"]);
}

#[test]
fn the_sheet_says_whether_each_page_is_current() {
    let mut conn = vault();
    recognizer_enabled(&conn, P).unwrap();
    let id = ink_note(
        &conn,
        &ink_state(&[
            ("a", vec![vec![(10.0, 10.0)]]),
            ("b", vec![vec![(5.0, 5.0)]]),
            ("c", vec![vec![(7.0, 7.0)]]),
            ("d", vec![]),
        ]),
    );
    let pages = subject(&conn, P, &id, None).unwrap().unwrap().pages;
    write(&mut conn, &id, "a", &pages[0].signature);
    write(&mut conn, &id, "b", &pages[1].signature);
    let state = stored_state(&conn, &id);
    let entries = yrs_doc::ink_recognized(&state);
    // Page b's strokes change after it was read.
    let edited = ink_state(&[
        ("a", vec![vec![(10.0, 10.0)]]),
        ("b", vec![vec![(5.0, 5.0)], vec![(9.0, 9.0)]]),
        ("c", vec![vec![(7.0, 7.0)]]),
        ("d", vec![]),
    ]);
    let edited = yrs_doc::write_ink_recognized(
        &edited,
        &[
            ("a".to_string(), Some(entries["a"].clone())),
            ("b".to_string(), Some(entries["b"].clone())),
        ],
    )
    .unwrap();
    conn.execute(
        "UPDATE notes SET yrs_state = ?2 WHERE id = ?1",
        params![id, edited],
    )
    .unwrap();
    let statuses: Vec<_> = sheet(&conn, &id)
        .unwrap()
        .into_iter()
        .map(|p| (p.status, p.text))
        .collect();
    assert_eq!(
        statuses,
        vec![
            (PageStatus::Current, Some("hello".into())),
            (PageStatus::Outdated, Some("hello".into())),
            (PageStatus::NotRead, None),
            (PageStatus::Blank, None),
        ]
    );
}

#[test]
fn removing_recognized_text_counts_first_then_clears_text_and_the_recognizer() {
    let mut conn = vault();
    recognizer_enabled(&conn, P).unwrap();
    let id = ink_note(&conn, &ink_state(&[("a", vec![vec![(10.0, 10.0)]])]));
    ink_note(&conn, &ink_state(&[("a", vec![vec![(10.0, 10.0)]])]));
    let signature = subject(&conn, P, &id, None).unwrap().unwrap().pages[0]
        .signature
        .clone();
    write(&mut conn, &id, "a", &signature);
    conn.execute("UPDATE notes SET pushed_rev = rev", [])
        .unwrap();

    let counted = remove_all(&mut conn, false).unwrap();
    assert_eq!(counted.notes, 1);
    assert_eq!(active_recognizer(&conn).unwrap().as_deref(), Some(P));

    assert_eq!(remove_all(&mut conn, true).unwrap(), counted);
    assert!(yrs_doc::ink_recognized(&stored_state(&conn, &id)).is_empty());
    let dirty: i64 = conn
        .query_row("SELECT SUM(rev > pushed_rev) FROM notes", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(dirty, 1, "only the note that had text is touched");
    assert_eq!(active_recognizer(&conn).unwrap(), None);
}

#[test]
fn enabling_and_disabling_recognizers_moves_the_active_choice() {
    let conn = vault();
    recognizer_enabled(&conn, "a").unwrap();
    recognizer_enabled(&conn, "b").unwrap();
    assert_eq!(active_recognizer(&conn).unwrap().as_deref(), Some("a"));

    recognizer_disabled(&conn, "b", &["a".into()]).unwrap();
    assert_eq!(active_recognizer(&conn).unwrap().as_deref(), Some("a"));
    recognizer_disabled(&conn, "a", &["b".into()]).unwrap();
    assert_eq!(active_recognizer(&conn).unwrap().as_deref(), Some("b"));
    recognizer_disabled(&conn, "b", &["c".into(), "d".into()]).unwrap();
    assert_eq!(active_recognizer(&conn).unwrap(), None);
}

#[test]
fn recognized_text_changes_the_search_signature_only_when_present() {
    let state = ink_state(&[("a", vec![vec![(10.0, 10.0)]])]);
    assert_eq!(yrs_doc::ink_background_signature(&state), "[]");
    let entry = InkRecognized {
        text: "héllo".into(),
        signature: "1:x".into(),
        plugin: P.into(),
    };
    let with_text = yrs_doc::write_ink_recognized(&state, &[("a".into(), Some(entry))]).unwrap();
    // `backgroundSignature` in pages.test.ts asserts the same string.
    assert_eq!(
        yrs_doc::ink_background_signature(&with_text),
        r#"[["a","handwriting","kpl1s0"]]"#
    );
}

#[test]
fn recognized_text_syncs_without_counting_as_an_edit() {
    let mut conn = vault();
    let id = ink_note(&conn, &ink_state(&[("a", vec![vec![(10.0, 10.0)]])]));
    recognizer_enabled(&conn, P).unwrap();
    let signature = subject(&conn, P, &id, None).unwrap().unwrap().pages[0]
        .signature
        .clone();
    edited_long_ago(&conn, &id);
    assert_eq!(edited(&conn, &id), (60000, false));

    assert_eq!(
        write(&mut conn, &id, "a", &signature),
        WriteOutcome::Written
    );
    assert_eq!(edited(&conn, &id), (60000, true));

    edited_long_ago(&conn, &id);
    assert_eq!(remove_all(&mut conn, true).unwrap().notes, 1);
    assert_eq!(edited(&conn, &id), (60000, true));
}
