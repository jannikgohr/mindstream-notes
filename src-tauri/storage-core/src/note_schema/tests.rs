use std::collections::BTreeMap;

use rusqlite::{params, Connection};

use super::*;
use crate::notes::{self, CreateNote, NoteKind, UpdateNote};
use crate::plugin_data::{self, Initial, WriteOutcome};
use crate::yrs_doc;

/// A version no kind of this app knows.
const NEWER: i64 = 4;

fn vault() -> Connection {
    let mut conn = Connection::open_in_memory().unwrap();
    crate::migrations::run(&mut conn).unwrap();
    conn
}

/// A note of `kind` with a body, an editor state and plugin data, at
/// `version` as a pull would have stored it.
fn note(conn: &Connection, kind: NoteKind, version: Option<i64>) -> String {
    let id = notes::create(
        conn,
        CreateNote {
            title: Some("n".into()),
            body: Some("pulled".into()),
            parent_collection_id: None,
            note_kind: Some(kind),
            tags: Vec::new(),
            plugin_data: Some(Initial {
                plugin_id: "com.example.p".into(),
                entries: BTreeMap::from([("k".into(), "1".into())]),
            }),
            folio: false,
        },
    )
    .unwrap()
    .summary
    .id;
    write_pulled(conn, [id.as_str()], || {
        Ok(conn.execute(
            "UPDATE notes SET yrs_state = ?2, payload_schema = ?3 WHERE id = ?1",
            params![id, yrs_doc::init_with_markdown("pulled"), version],
        )?)
    })
    .unwrap();
    id
}

type Content = (String, Option<Vec<u8>>, Option<Vec<u8>>, Option<i64>);

fn content(conn: &Connection, id: &str) -> Content {
    conn.query_row(
        "SELECT body, yrs_state, plugin_data_state, payload_schema FROM notes WHERE id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .unwrap()
}

fn refused<T: std::fmt::Debug>(result: AppResult<T>) {
    match result {
        Err(AppError::Refused { reason, .. }) => assert_eq!(reason, REASON),
        other => panic!("expected the note version refusal, got {other:?}"),
    }
}

fn edit(id: &str) -> UpdateNote {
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

fn revision(conn: &Connection, id: &str) -> i64 {
    notes::load(conn, id).unwrap().revision
}

/// Every local path that writes a note's content, on a note of a newer
/// version: each is refused and the note stays as the pull left it.
#[test]
fn every_local_content_write_is_refused_on_a_note_of_an_unknown_version() {
    let mut conn = vault();
    let state = yrs_doc::init_with_markdown("typed");
    for kind in [
        NoteKind::Markdown,
        NoteKind::Freeform,
        NoteKind::Ink,
        NoteKind::Pdf,
        NoteKind::Kanban,
        NoteKind::Plugin("plugin.com.example.board".into()),
    ] {
        let id = note(&conn, kind.clone(), Some(NEWER));
        let before = content(&conn, &id);

        // The editor's save: body and state.
        refused(notes::update(
            &mut conn,
            UpdateNote {
                body: Some("typed".into()),
                yrs_state: Some(state.clone()),
                ..edit(&id)
            },
        ));
        // The same from an editor that opened an older revision: merged.
        let stale = revision(&conn, &id) - 1;
        refused(notes::update(
            &mut conn,
            UpdateNote {
                body: Some("typed".into()),
                yrs_state: Some(state.clone()),
                base_revision: Some(stale),
                ..edit(&id)
            },
        ));
        // A state alone, as drawings and ink save.
        refused(notes::update(
            &mut conn,
            UpdateNote {
                yrs_state: Some(state.clone()),
                ..edit(&id)
            },
        ));
        refused(notes::save_yrs_state(&mut conn, &id, &state));
        // A body alone, as a plugin document, insertMarkdown, a template,
        // find and replace and a history restore save. A Markdown note with
        // a state refuses that for its own reason, so its state goes first.
        if kind == NoteKind::Markdown {
            write_pulled(&conn, [id.as_str()], || {
                Ok(conn.execute("UPDATE notes SET yrs_state = NULL WHERE id = ?1", [&id])?)
            })
            .unwrap();
        }
        let before_body = content(&conn, &id);
        refused(notes::update(
            &mut conn,
            UpdateNote {
                body: Some("typed".into()),
                ..edit(&id)
            },
        ));
        assert_eq!(content(&conn, &id), before_body, "{kind:?}");
        if kind == NoteKind::Markdown {
            continue;
        }
        assert_eq!(content(&conn, &id), before, "{kind:?}");

        // Plugin data, as a plugin and the handwriting recognizer write it:
        // the plugin is told the note is read-only.
        assert!(!plugin_data::editable(&conn, &id));
        assert_eq!(
            plugin_data::write(
                &mut conn,
                "com.example.p",
                &id,
                &[("k".into(), Some("2".into()))]
            )
            .unwrap(),
            WriteOutcome::ReadOnly
        );
        assert_eq!(content(&conn, &id), before, "{kind:?}");
    }
}

/// A write path that forgets to ask is stopped by the database.
#[test]
fn a_direct_write_of_the_content_columns_is_refused() {
    let conn = vault();
    let id = note(&conn, NoteKind::Markdown, Some(NEWER));
    for column in [
        "body = 'x'",
        "yrs_state = X'00'",
        "plugin_data_state = NULL",
        "yrs_state = yrs_state",
    ] {
        refused(
            conn.execute(&format!("UPDATE notes SET {column} WHERE id = ?1"), [&id])
                .map_err(AppError::from),
        );
    }
}

#[test]
fn only_a_pull_changes_a_notes_version() {
    let conn = vault();
    let newer = note(&conn, NoteKind::Markdown, Some(NEWER));
    let classic = note(&conn, NoteKind::Markdown, None);
    // Neither made known, nor a known one made newer.
    refused(
        conn.execute(
            "UPDATE notes SET payload_schema = NULL WHERE id = ?1",
            [&newer],
        )
        .map_err(AppError::from),
    );
    refused(
        conn.execute(
            "UPDATE notes SET payload_schema = 3 WHERE id = ?1",
            [&classic],
        )
        .map_err(AppError::from),
    );
}

/// Name, place, tags and trash stay the user's to change.
#[test]
fn a_note_of_an_unknown_version_can_be_renamed_moved_tagged_trashed_and_deleted() {
    let mut conn = vault();
    let folder = crate::collections::create(
        &conn,
        crate::collections::CreateCollection {
            name: "f".into(),
            parent_collection_id: None,
        },
    )
    .unwrap();
    let id = note(&conn, NoteKind::Markdown, Some(NEWER));
    let before = content(&conn, &id);
    let note = notes::update(
        &mut conn,
        UpdateNote {
            title: Some("renamed".into()),
            parent_collection_id: Some(Some(folder.id.clone())),
            position: Some(7),
            tags: Some(vec!["t".into()]),
            ..edit(&id)
        },
    )
    .unwrap();
    assert_eq!(note.summary.title, "renamed");
    assert_eq!(note.summary.parent_collection_id, Some(folder.id));
    assert_eq!(note.summary.tags, vec!["t".to_string()]);
    notes::trash(&conn, &id).unwrap();
    notes::restore(&conn, &id).unwrap();
    assert_eq!(content(&conn, &id), before);
    notes::purge(&conn, &id).unwrap();
}

/// Every note 0.5.0 and 0.5.1 wrote, and a stray 0.4 stamp, stays editable.
#[test]
fn notes_of_the_known_versions_are_written_as_before() {
    let mut conn = vault();
    for version in [None, Some(1), Some(2)] {
        for kind in [
            NoteKind::Markdown,
            NoteKind::Ink,
            NoteKind::Plugin("plugin.com.example.board".into()),
        ] {
            let id = note(&conn, kind.clone(), version);
            notes::update(
                &mut conn,
                UpdateNote {
                    body: Some("typed".into()),
                    yrs_state: Some(yrs_doc::init_with_markdown("typed")),
                    ..edit(&id)
                },
            )
            .unwrap();
            assert!(plugin_data::editable(&conn, &id), "{kind:?} {version:?}");
            assert_eq!(content(&conn, &id).0, "typed");
            assert_eq!(content(&conn, &id).3, version);
        }
    }
}

#[test]
fn the_pull_writes_the_notes_it_names_and_no_other() {
    let conn = vault();
    let pulled = note(&conn, NoteKind::Markdown, Some(NEWER));
    let other = note(&conn, NoteKind::Markdown, Some(NEWER));
    write_pulled(&conn, [pulled.as_str()], || {
        Ok(conn.execute(
            "UPDATE notes SET body = 'next', payload_schema = 4 WHERE id = ?1",
            [&pulled],
        )?)
    })
    .unwrap();
    assert_eq!(content(&conn, &pulled).0, "next");
    assert_eq!(content(&conn, &pulled).3, Some(4));
    refused(write_pulled(&conn, [pulled.as_str()], || {
        Ok(conn.execute("UPDATE notes SET body = 'next'", [])?)
    }));
    assert_eq!(content(&conn, &other).0, "pulled");
    // The way through ends with the write.
    refused(
        conn.execute("UPDATE notes SET body = 'later' WHERE id = ?1", [&pulled])
            .map_err(AppError::from),
    );
}

#[test]
fn opening_a_vault_puts_the_rule_on_its_connection_and_again_changes_nothing() {
    let mut conn = vault();
    crate::migrations::run(&mut conn).unwrap();
    let triggers: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_temp_master
              WHERE type = 'trigger' AND name = 'note_schema_guard'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(triggers, 1);
}

/// A connection the rule cannot be put on does not open.
#[test]
fn a_vault_whose_connection_cannot_take_the_rule_is_not_opened() {
    let path = std::env::temp_dir().join(format!("note-schema-{}.db", uuid::Uuid::new_v4()));
    {
        let mut conn = Connection::open(&path).unwrap();
        crate::migrations::run(&mut conn).unwrap();
    }
    let mut conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "query_only", true).unwrap();
    let err = crate::migrations::run(&mut conn).unwrap_err();
    assert!(err.to_string().contains("readonly"), "{err}");
    drop(conn);
    let _ = std::fs::remove_file(&path);
}

/// What the tree and the editors read to show the note read-only.
#[test]
fn a_note_of_an_unknown_version_says_so_in_its_summary() {
    let conn = vault();
    let newer = note(&conn, NoteKind::Markdown, Some(NEWER));
    let classic = note(&conn, NoteKind::Markdown, Some(2));
    assert!(notes::load(&conn, &newer).unwrap().summary.newer_version);
    assert!(!notes::load(&conn, &classic).unwrap().summary.newer_version);
    let listed = notes::list(&conn, true).unwrap();
    let flag = |id: &str| listed.iter().find(|n| n.id == id).unwrap().newer_version;
    assert!(flag(&newer));
    assert!(!flag(&classic));
}

/// The board editor converts a board with the save of an edit. What the
/// board held before is in its history.
#[test]
fn a_save_raises_the_version_of_a_board() {
    let mut conn = vault();
    for before in [None, Some(2)] {
        let id = note(&conn, NoteKind::from("kanban"), before);
        let old = content(&conn, &id).1;
        let save = |version| UpdateNote {
            body: Some("edited".into()),
            yrs_state: Some(yrs_doc::init_with_markdown("edited")),
            payload_schema: version,
            ..edit(&id)
        };
        notes::update(&mut conn, save(Some(BOARD))).unwrap();
        assert_eq!(content(&conn, &id).3, Some(BOARD));
        let history = crate::history::list(&conn, &id).unwrap();
        assert_eq!(history.len(), 1);
        let kept = crate::history::load(&conn, &history[0].id).unwrap().body;
        assert_eq!(
            kept,
            crate::history::build_snapshot("kanban".into(), String::new(), old).unwrap()
        );

        // Later saves change neither, whatever they name.
        for version in [Some(BOARD), Some(2), None] {
            notes::update(&mut conn, save(version)).unwrap();
        }
        assert_eq!(content(&conn, &id).3, Some(BOARD));
        assert_eq!(crate::history::list(&conn, &id).unwrap().len(), 1);
    }

    // A new board holds nothing yet.
    let new = note(&conn, NoteKind::from("kanban"), None);
    let sql = "UPDATE notes SET yrs_state = NULL WHERE id = ?1";
    conn.execute(sql, [&new]).unwrap();
    let save = UpdateNote {
        yrs_state: Some(yrs_doc::init_with_markdown("first")),
        payload_schema: Some(BOARD),
        ..edit(&new)
    };
    notes::update(&mut conn, save).unwrap();
    assert_eq!(crate::history::list(&conn, &new).unwrap().len(), 0);
}

/// A caller that names a version the note cannot have would lock it, or give
/// it to an editor that cannot read it.
#[test]
fn a_save_at_a_version_the_note_cannot_have_is_refused() {
    let mut conn = vault();
    for (kind, version) in [
        ("kanban", NEWER),
        ("kanban", 0),
        ("markdown", FOLIO),
        ("ink", 3),
    ] {
        let id = note(&conn, NoteKind::from(kind), None);
        let before = content(&conn, &id);
        let save = UpdateNote {
            yrs_state: Some(yrs_doc::init_with_markdown("edited")),
            payload_schema: Some(version),
            ..edit(&id)
        };
        assert!(matches!(
            notes::update(&mut conn, save),
            Err(AppError::InvalidArg(_))
        ));
        assert_eq!(content(&conn, &id), before, "{kind} {version}");
    }
    let newer = note(&conn, NoteKind::from("kanban"), Some(NEWER));
    refused(notes::update(
        &mut conn,
        UpdateNote {
            payload_schema: Some(BOARD),
            ..edit(&newer)
        },
    ));
}

#[test]
fn only_boards_merge_across_versions_and_only_those_that_hold_each_other() {
    for old in [None, Some(1), Some(2)] {
        assert!(merges("kanban", old, Some(BOARD)));
        assert!(merges("kanban", Some(BOARD), old));
        assert!(!merges("kanban", old, Some(NEWER)));
        assert!(!merges("kanban", old, Some(0)));
        assert!(!merges("markdown", old, Some(FOLIO)));
    }
    assert!(!merges("ink", None, Some(2)));
    assert!(!merges("kanban", Some(BOARD), Some(NEWER)));
}
