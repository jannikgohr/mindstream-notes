//! How a pulled note payload meets the local row.

use super::fixtures::*;
use super::*;

#[test]
fn apply_note_keeps_local_trash_when_dirty() {
    // Repro for the "notes restore themselves from trash on restart" bug:
    // a note trashed locally but not yet pushed (dirty=1, trashed_at set)
    // must not be reverted by a pull of the older, un-trashed remote copy
    // (which a bad_stoken full re-pull would feed in).
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections(id, parent_collection_id, name, position,
                                     created, modified, dirty)
             VALUES ('coll_work', NULL, 'Work', 0, 1, 1, 0)",
            [],
        )?;
        c.execute(
            "INSERT INTO notes(id, parent_collection_id, title, body, position,
                               created, modified, trashed_at, yrs_state,
                               etebase_uid, etebase_etag, dirty, payload_schema,
                               favourite, note_kind)
             VALUES ('note_x', 'coll_work', 'Local Title', '', 0, 1, 1,
                     1780272000000, NULL, 'uid_x', 'etag_old', 1, 2,
                     0, 'markdown')",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    // Stale remote: not trashed, parent stripped to root.
    let remote = remote_note("note_x", None, None);
    apply_note_payload(&db, &remote, "uid_x", "etag_new", None, true).unwrap();

    let (trashed_at, parent, dirty, title): (Option<i64>, Option<String>, i64, String) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT trashed_at, parent_collection_id, dirty, title
                 FROM notes WHERE id = 'note_x'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        })
        .unwrap();
    assert!(
        trashed_at.is_some(),
        "locally-trashed note must stay trashed after a pull"
    );
    assert_eq!(
        parent.as_deref(),
        Some("coll_work"),
        "local parent must be preserved, not reset to root"
    );
    assert_eq!(dirty, 1, "row stays dirty so the trash pushes next sync");
    assert_eq!(
        title, "Local Title",
        "local metadata is preserved wholesale"
    );
    let (created, modified): (i64, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT created, modified FROM notes WHERE id = 'note_x'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(created, 1, "dirty note must keep local created date");
    assert_eq!(
        modified, 1,
        "dirty note must keep local modified date until pushed"
    );
}

#[test]
fn apply_note_takes_remote_metadata_when_clean() {
    // The flip side: a clean (non-dirty) local row must still accept the
    // remote's metadata, including a remote-side trash.
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes(id, parent_collection_id, title, body, position,
                               created, modified, trashed_at, yrs_state,
                               etebase_uid, etebase_etag, dirty, payload_schema,
                               favourite, note_kind)
             VALUES ('note_y', NULL, 'Old', '', 0, 1, 1, NULL, NULL,
                     'uid_y', 'etag_old', 0, 2, 0, 'markdown')",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    let remote = remote_note("note_y", None, Some("2026-06-10T00:00:00Z"));
    apply_note_payload(&db, &remote, "uid_y", "etag_new", None, true).unwrap();

    let (title, trashed_at, created, modified): (String, Option<i64>, i64, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT title, trashed_at, created, modified FROM notes WHERE id = 'note_y'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        })
        .unwrap();
    assert_eq!(
        title, "Remote Title",
        "a clean local row takes remote metadata"
    );
    assert!(
        trashed_at.is_some(),
        "a remote-side trash applies to a clean local row"
    );
    assert_eq!(
        created,
        wire_time(Some("2026-05-01T12:00:00Z")).unwrap(),
        "clean row takes remote created date"
    );
    assert_eq!(
        modified,
        wire_time(Some("2026-05-02T12:00:00Z")).unwrap(),
        "clean row takes remote modified date"
    );
}

#[test]
fn apply_note_inserts_remote_dates_for_new_rows() {
    let db = open_memory_for_tests();
    let remote = remote_note("note_remote_dates", None, None);
    apply_note_payload(&db, &remote, "uid_dates", "etag_dates", None, true).unwrap();

    let (created, modified): (i64, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT created, modified FROM notes WHERE id = 'note_remote_dates'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(created, wire_time(Some("2026-05-01T12:00:00Z")).unwrap());
    assert_eq!(modified, wire_time(Some("2026-05-02T12:00:00Z")).unwrap());
}

#[test]
fn apply_note_merges_tag_crdts_even_when_local_metadata_is_dirty() {
    let db = open_memory_for_tests();
    let local_tags = vec!["local".to_string()];
    let local_state = tags_crdt::init(&local_tags);
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes(id, parent_collection_id, title, body, position,
                               created, modified, trashed_at, yrs_state,
                               etebase_uid, etebase_etag, dirty, payload_schema,
                               favourite, note_kind, tags_state)
             VALUES ('note_tags', NULL, 'Local Title', '', 0, 1, 1, NULL, NULL,
                     'uid_tags', 'etag_old', 1, 2, 0, 'markdown', ?1)",
            params![local_state],
        )?;
        c.execute(
            "INSERT INTO note_tags(note_id, tag) VALUES ('note_tags', 'local')",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    let mut remote = remote_note("note_tags", None, None);
    remote.tags = vec!["remote".into()];
    remote.tags_state = tags_crdt::init(&remote.tags);
    apply_note_payload(&db, &remote, "uid_tags", "etag_new", None, true).unwrap();

    let (title, dirty): (String, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT title, dirty FROM notes WHERE id = 'note_tags'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    let tags = db
        .with_conn(|c| load_tags_for_note(c, "note_tags"))
        .unwrap();
    assert_eq!(title, "Local Title");
    assert_eq!(dirty, 1, "merged tags must push back to the server");
    assert_eq!(tags, vec!["local".to_string(), "remote".to_string()]);
}

#[test]
fn apply_note_keeps_dirty_v2_rendered_body() {
    // A scoped sync pulls before it pushes. For v2 markdown rows Rust cannot
    // render the merged XmlFragment back to markdown, so a dirty local row
    // must keep its rendered body through that pull; otherwise the later
    // push uploads the stale remote body and loses the local edit.
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes(id, parent_collection_id, title, body, position,
                               created, modified, trashed_at, yrs_state,
                               etebase_uid, etebase_etag, dirty, payload_schema,
                               favourite, note_kind)
             VALUES ('note_body', NULL, 'Local Title', 'local rendered body', 0,
                     1, 1, NULL, NULL, 'uid_body', 'etag_old', 1, 2,
                     0, 'markdown')",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    let mut remote = remote_note("note_body", None, None);
    remote.body = "stale remote body".into();
    apply_note_payload(&db, &remote, "uid_body", "etag_new", Some("scope_1"), true).unwrap();

    let (body, dirty): (String, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT body, dirty FROM notes WHERE id = 'note_body'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(body, "local rendered body");
    assert_eq!(dirty, 1, "local body must still push after the pull");
}

#[test]
fn apply_note_read_only_pull_discards_local_crdt_edits() {
    let db = open_memory_for_tests();
    let local_state = yrs_doc::init_with_markdown("local");
    let local_tags = vec!["local".to_string()];
    let local_tags_state = tags_crdt::init(&local_tags);
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes(id, parent_collection_id, title, body, position,
                               created, modified, trashed_at, yrs_state,
                               etebase_uid, etebase_etag, dirty, payload_schema,
                               favourite, note_kind, tags_state, share_scope_id)
             VALUES ('note_read_only', NULL, 'Local Title', 'local rendered', 0,
                     1, 1, NULL, ?1, 'uid_ro', 'etag_old', 1, 1,
                     1, 'markdown', ?2, 'scope_1')",
            params![local_state, local_tags_state],
        )?;
        c.execute(
            "INSERT INTO note_tags(note_id, tag) VALUES ('note_read_only', 'local')",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    let remote_tags = vec!["remote".to_string()];
    let remote = NotePayload {
        schema: 2,
        id: "note_read_only".into(),
        parent_folder_id: None,
        title: "Remote Title".into(),
        position: 7,
        created: Some("2026-05-01T12:00:00Z".into()),
        modified: Some("2026-05-02T12:00:00Z".into()),
        tags: remote_tags.clone(),
        tags_state: tags_crdt::init(&remote_tags),
        trashed_at: None,
        yrs_state: yrs_doc::init_with_markdown("remote"),
        body: "remote rendered".into(),
        crypto_key: vec![],
        favourite: false,
        note_kind: "markdown".into(),
    };

    apply_note_payload(&db, &remote, "uid_ro", "etag_new", Some("scope_1"), false).unwrap();
    assert_eq!(
        note_ids(&db).len(),
        1,
        "a read-only share keeps no conflict copy"
    );

    let (title, body, dirty, favourite, tags_state): (String, String, i64, i64, Vec<u8>) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT title, body, dirty, favourite, tags_state
                 FROM notes WHERE id = 'note_read_only'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?)
        })
        .unwrap();
    let tags = db
        .with_conn(|c| load_tags_for_note(c, "note_read_only"))
        .unwrap();

    assert_eq!(title, "Remote Title");
    assert_eq!(body, "remote rendered");
    assert_eq!(dirty, 0);
    assert_eq!(favourite, 0);
    assert_eq!(tags, remote_tags);
    assert_eq!(tags_crdt::tags(&tags_state), remote_tags);
}

#[test]
fn apply_note_relinks_a_row_whose_etebase_uid_was_cleared() {
    // Logging out runs `auth::reset_sync_cursors`, which NULLs every
    // etebase_uid and re-dirties every row so a switch to a different
    // server can't push stale UIDs. Signing back into the *same* server
    // must not duplicate the vault: `run` pulls before it pushes, and
    // the pull correlates by our own payload id (not the etebase uid),
    // so the row is re-adopted and the later push updates in place
    // rather than creating a second item.
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections(id, parent_collection_id, name, position,
                                     created, modified, dirty)
             VALUES ('coll_work', NULL, 'Work', 0, 1, 1, 1)",
            [],
        )?;
        // Post-logout shape: content intact, server identity stripped.
        c.execute(
            "INSERT INTO notes(id, parent_collection_id, title, body, position,
                               created, modified, trashed_at, yrs_state,
                               etebase_uid, etebase_etag, dirty, payload_schema,
                               favourite, note_kind)
             VALUES ('note_x', 'coll_work', 'Local Title', 'local body', 0, 1, 1,
                     NULL, NULL, NULL, NULL, 1, 2, 0, 'markdown')",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    // The full re-pull the cleared stoken forces: the same item, still
    // carrying the local id it was created with.
    let remote = remote_note("note_x", Some("coll_work"), None);
    apply_note_payload(&db, &remote, "uid_x", "etag_x", None, true).unwrap();

    let (uid, etag, count): (Option<String>, Option<String>, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT etebase_uid, etebase_etag,
                        (SELECT COUNT(*) FROM notes)
                 FROM notes WHERE id = 'note_x'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap();

    assert_eq!(
        uid.as_deref(),
        Some("uid_x"),
        "pull must re-attach the server identity to the existing row"
    );
    assert_eq!(etag.as_deref(), Some("etag_x"));
    assert_eq!(
        count, 1,
        "the pull must reuse the local row, not insert a second one"
    );
}

/// A local row with unpushed edits, in the schema of today's editor.
fn insert_dirty_local_note(db: &Db, body: &str) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes(id, parent_collection_id, title, body, position,
                               created, modified, trashed_at, yrs_state,
                               etebase_uid, etebase_etag, dirty, payload_schema,
                               favourite, note_kind)
             VALUES ('note_x', NULL, 'Plan', ?1, 0, 1, 1, NULL, X'0A0B',
                     'uid_x', 'etag_old', 1, 2, 0, 'markdown')",
            params![body],
        )?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn apply_note_keeps_unpushed_edits_as_a_copy_when_another_schema_arrives() {
    let db = open_memory_for_tests();
    insert_dirty_local_note(&db, "local edit");
    let mut remote = remote_note("note_x", None, None);
    remote.schema = 3;
    remote.body = "converted".into();
    remote.yrs_state = vec![3, 3];
    apply_note_payload(&db, &remote, "uid_x", "etag_new", None, true).unwrap();
    // A later pull of the same version copies nothing again and leaves a
    // state this app cannot read as it came.
    apply_note_payload(&db, &remote, "uid_x", "etag_new", None, true).unwrap();

    let (body, schema, state): (String, i64, Vec<u8>) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT body, payload_schema, yrs_state FROM notes WHERE id = 'note_x'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap();
    assert_eq!((body.as_str(), schema, state), ("converted", 3, vec![3, 3]));

    type Copy = (String, String, Vec<u8>, i64, i64, Option<String>);
    let copies: Vec<Copy> = db
        .with_conn(|c| {
            let mut stmt = c.prepare(
                "SELECT title, body, yrs_state, payload_schema, dirty, etebase_uid
                 FROM notes WHERE id != 'note_x'",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap();
    assert_eq!(copies.len(), 1, "one copy keeps the local edits");
    let (title, body, state, schema, dirty, uid) = &copies[0];
    assert!(title.starts_with("Plan (conflict, "), "{title}");
    assert_eq!(
        (
            body.as_str(),
            state.as_slice(),
            *schema,
            *dirty,
            uid.as_deref()
        ),
        ("local edit", &[0x0A, 0x0B][..], 2, 1, None)
    );
}

#[test]
fn apply_note_makes_no_copy_when_the_local_text_is_already_remote() {
    let db = open_memory_for_tests();
    insert_dirty_local_note(&db, "same text");
    let mut remote = remote_note("note_x", None, None);
    remote.schema = 3;
    remote.body = "same text".into();
    apply_note_payload(&db, &remote, "uid_x", "etag_new", None, true).unwrap();
    let notes: i64 = db
        .with_conn(|c| Ok(c.query_row("SELECT count(*) FROM notes", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(notes, 1);
}

fn create_note_of_kind(db: &Db, kind: &str) -> String {
    db.with_conn(|c| {
        Ok(crate::notes::create(
            c,
            crate::notes::CreateNote {
                title: Some("Plan".into()),
                body: None,
                parent_collection_id: None,
                note_kind: Some(kind.parse().unwrap()),
            },
        )?
        .summary
        .id)
    })
    .unwrap()
}

/// A save that sends only a body, as a plugin document or the legacy-link
/// conversion does.
fn save_body(db: &Db, id: &str, body: &str) {
    db.with_conn_mut(|c| {
        crate::notes::update(
            c,
            crate::notes::UpdateNote {
                id: id.into(),
                title: None,
                body: Some(body.into()),
                parent_collection_id: None,
                position: None,
                tags: None,
                yrs_state: None,
                favourite: None,
                base_revision: None,
            },
        )
    })
    .unwrap();
}

fn save_state(db: &Db, id: &str, state: &[u8]) {
    db.with_conn_mut(|c| crate::notes::save_yrs_state(c, id, state))
        .unwrap();
}

/// The row as a push sends it today: every note goes up as schema 2. The
/// receipt of a push that an edit overtook gives the row its server identity
/// but leaves it dirty and in its own schema (`acknowledge_push`).
fn push_overtaken_by_an_edit(db: &Db, id: &str) -> NotePayload {
    let (title, body, state, kind): (String, String, Vec<u8>, String) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT title, body, yrs_state, note_kind FROM notes WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        })
        .unwrap();
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET etebase_uid = 'uid_x', etebase_etag = 'etag_1' WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    })
    .unwrap();
    let mut payload = remote_note(id, None, None);
    payload.title = title;
    payload.body = body;
    payload.yrs_state = state;
    payload.note_kind = kind;
    payload
}

fn note_ids(db: &Db) -> Vec<String> {
    db.with_conn(|c| {
        let mut stmt = c.prepare("SELECT id FROM notes ORDER BY created")?;
        let ids = stmt.query_map([], |r| r.get(0))?;
        Ok(ids.collect::<rusqlite::Result<Vec<String>>>()?)
    })
    .unwrap()
}

fn schema_body_state(db: &Db, id: &str) -> (i64, String, Vec<u8>) {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT payload_schema, body, COALESCE(yrs_state, X'') FROM notes WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?)
    })
    .unwrap()
}

/// Two states of one drawing: the first stroke, then both.
fn strokes() -> (Vec<u8>, Vec<u8>) {
    use yrs::{Map, ReadTxn, StateVector, Transact};
    let doc = yrs::Doc::new();
    let strokes = doc.get_or_insert_map("ink:strokes");
    let encode = |doc: &yrs::Doc| {
        doc.transact()
            .encode_state_as_update_v1(&StateVector::default())
    };
    strokes.insert(&mut doc.transact_mut(), "a", "first");
    let first = encode(&doc);
    strokes.insert(&mut doc.transact_mut(), "b", "second");
    (first, encode(&doc))
}

#[test]
fn apply_note_merges_a_plugin_document_whose_push_an_edit_overtook() {
    let db = open_memory_for_tests();
    let id = create_note_of_kind(&db, "plugin.acme.board.doc");
    save_body(&db, &id, "first");
    let pushed = push_overtaken_by_an_edit(&db, &id);
    save_body(&db, &id, "first\nsecond");

    // The next pull brings this device's own push back.
    apply_note_payload(&db, &pushed, "uid_x", "etag_1", None, true).unwrap();

    assert_eq!(
        note_ids(&db),
        std::slice::from_ref(&id),
        "no copy of the device's own edit"
    );
    let (_, body, _) = schema_body_state(&db, &id);
    assert_eq!(body, "first\nsecond");
}

#[test]
fn apply_note_keeps_strokes_drawn_while_the_first_push_was_out() {
    let db = open_memory_for_tests();
    let (first, both) = strokes();
    let id = create_note_of_kind(&db, "ink");
    save_state(&db, &id, &first);
    let pushed = push_overtaken_by_an_edit(&db, &id);
    save_state(&db, &id, &both);

    apply_note_payload(&db, &pushed, "uid_x", "etag_1", None, true).unwrap();

    let (_, _, state) = schema_body_state(&db, &id);
    assert!(
        yrs_doc::contains_state(&state, &both),
        "the second stroke is gone"
    );
}

#[test]
fn apply_note_copies_strokes_a_newer_app_cannot_merge() {
    let db = open_memory_for_tests();
    let (first, both) = strokes();
    let id = create_note_of_kind(&db, "ink");
    save_state(&db, &id, &first);
    let mut newer = push_overtaken_by_an_edit(&db, &id);
    save_state(&db, &id, &both);
    newer.schema = 3;

    apply_note_payload(&db, &newer, "uid_x", "etag_2", None, true).unwrap();

    let ids = note_ids(&db);
    assert_eq!(ids.len(), 2, "a copy keeps the unpushed stroke");
    let (_, _, state) = schema_body_state(&db, &ids[1]);
    assert!(yrs_doc::contains_state(&state, &both));
}

/// The text of a state's editor fragment, one line per text node.
fn fragment_text(state: &[u8]) -> String {
    use yrs::updates::decoder::Decode;
    use yrs::{GetString, Transact, Update, XmlFragment, XmlOut};
    let doc = yrs::Doc::new();
    if let Ok(update) = Update::decode_v1(state) {
        doc.transact_mut().apply_update(update).unwrap();
    }
    let fragment = doc.get_or_insert_xml_fragment("prosemirror");
    let txn = doc.transact();
    fragment
        .successors(&txn)
        .filter_map(|node| match node {
            XmlOut::Text(text) => Some(text.get_string(&txn)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What `NoteEditor.svelte` shows on open: the fragment of a schema 2 state
/// that has one, the body otherwise.
fn editor_opens(db: &Db, id: &str) -> String {
    let (schema, body, state) = schema_body_state(db, id);
    let fragment = fragment_text(&state);
    if schema == 2 && !fragment.is_empty() {
        fragment
    } else {
        body
    }
}

#[test]
fn apply_note_copy_of_a_body_only_edit_opens_with_that_edit() {
    let db = open_memory_for_tests();
    let base = yrs_doc::editor_state_for_tests("Draft");
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes(id, parent_collection_id, title, body, position,
                               created, modified, trashed_at, yrs_state,
                               etebase_uid, etebase_etag, dirty, payload_schema,
                               favourite, note_kind)
             VALUES ('note_x', NULL, 'Plan', 'Draft', 0, 1, 1, NULL, ?1,
                     'uid_x', 'etag_old', 0, 2, 0, 'markdown')",
            params![base],
        )?;
        Ok(())
    })
    .unwrap();
    save_body(&db, "note_x", "Draft, linked");
    let mut remote = remote_note("note_x", None, None);
    remote.body = "Draft\n\nFrom the phone".into();
    remote.yrs_state = yrs_doc::append_editor_block_for_tests(&base, 101, "From the phone", None);

    apply_note_payload(&db, &remote, "uid_x", "etag_new", None, true).unwrap();

    let ids = note_ids(&db);
    assert_eq!(ids.len(), 2);
    let copy = ids.iter().find(|id| *id != "note_x").unwrap();
    // The receipt of the copy's first push.
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET payload_schema = MAX(payload_schema, 2) WHERE id = ?1",
            params![copy],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(editor_opens(&db, copy), "Draft, linked");
    assert_eq!(editor_opens(&db, "note_x"), "Draft\nFrom the phone");
}

#[test]
fn apply_note_copies_a_plugin_document_both_devices_edited() {
    let desktop = open_memory_for_tests();
    let id = create_note_of_kind(&desktop, "plugin.acme.board.doc");
    save_body(&desktop, &id, "base");
    let base = push_overtaken_by_an_edit(&desktop, &id);
    desktop
        .with_conn(|c| {
            c.execute(
                "UPDATE notes SET dirty = 0, payload_schema = 2 WHERE id = ?1",
                params![id],
            )?;
            Ok(())
        })
        .unwrap();
    let phone = open_memory_for_tests();
    apply_note_payload(&phone, &base, "uid_x", "etag_1", None, true).unwrap();
    save_body(&phone, &id, "base\nfrom phone");
    let from_phone = push_overtaken_by_an_edit(&phone, &id);
    save_body(&desktop, &id, "base\nfrom desktop");

    apply_note_payload(&desktop, &from_phone, "uid_x", "etag_2", None, true).unwrap();

    // The editor shows only the body, so a merged state would hide one side.
    let ids = note_ids(&desktop);
    let mut bodies: Vec<String> = ids
        .iter()
        .map(|id| schema_body_state(&desktop, id).1)
        .collect();
    bodies.sort();
    assert_eq!(bodies, ["base\nfrom desktop", "base\nfrom phone"]);
    assert_eq!(schema_body_state(&desktop, &id).1, "base\nfrom phone");
}

#[test]
fn apply_note_keeps_a_body_only_edit_its_own_earlier_push_lacks() {
    let db = open_memory_for_tests();
    let base = yrs_doc::editor_state_for_tests("Draft");
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes(id, parent_collection_id, title, body, position,
                               created, modified, trashed_at, yrs_state,
                               etebase_uid, etebase_etag, dirty, payload_schema,
                               favourite, note_kind)
             VALUES ('note_x', NULL, 'Plan', 'Draft', 0, 1, 1, NULL, ?1,
                     'uid_x', 'etag_old', 0, 2, 0, 'markdown')",
            params![base],
        )?;
        Ok(())
    })
    .unwrap();
    save_body(&db, "note_x", "Draft, first");
    let pushed = push_overtaken_by_an_edit(&db, "note_x");
    // The receipt matched, so the row is clean and schema 2 again.
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET dirty = 0, payload_schema = 2 WHERE id = 'note_x'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    save_body(&db, "note_x", "Draft, first, second");

    // The next pull brings this device's own earlier push back.
    apply_note_payload(&db, &pushed, "uid_x", "etag_1", None, true).unwrap();

    assert_eq!(
        note_ids(&db),
        ["note_x"],
        "no copy of the device's own edit"
    );
    assert_eq!(editor_opens(&db, "note_x"), "Draft, first, second");
}

#[test]
fn apply_note_keeps_the_body_when_an_older_app_sends_what_it_already_holds() {
    let db = open_memory_for_tests();
    let state = yrs_doc::editor_state_for_tests("Draft");
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes(id, parent_collection_id, title, body, position,
                               created, modified, trashed_at, yrs_state,
                               etebase_uid, etebase_etag, dirty, payload_schema,
                               favourite, note_kind)
             VALUES ('note_x', NULL, 'Plan', 'Draft', 0, 1, 1, NULL, ?1,
                     'uid_x', 'etag_old', 0, 2, 0, 'markdown')",
            params![state],
        )?;
        Ok(())
    })
    .unwrap();
    let mut older = remote_note("note_x", None, None);
    older.schema = 1;
    older.body = String::new();
    older.yrs_state = state.clone();

    apply_note_payload(&db, &older, "uid_x", "etag_1", None, true).unwrap();

    assert_eq!(
        schema_body_state(&db, "note_x"),
        (2, "Draft".to_string(), state)
    );
}

#[test]
fn apply_note_copies_a_drawing_a_newer_app_changed_only_once() {
    let db = open_memory_for_tests();
    let id = create_note_of_kind(&db, "ink");
    save_state(&db, &id, &[9, 9]);
    let mut newer = push_overtaken_by_an_edit(&db, &id);
    newer.schema = 3;
    newer.yrs_state = vec![3, 3];

    apply_note_payload(&db, &newer, "uid_x", "etag_2", None, true).unwrap();
    apply_note_payload(&db, &newer, "uid_x", "etag_2", None, true).unwrap();

    assert_eq!(
        note_ids(&db).len(),
        2,
        "one copy, however often it is pulled"
    );
    assert_eq!(schema_body_state(&db, &id).2, vec![3, 3]);
}

#[test]
fn apply_note_keeps_a_newer_app_state_when_an_older_app_sends_nothing_new() {
    let db = open_memory_for_tests();
    let id = create_note_of_kind(&db, "ink");
    save_state(&db, &id, &[9, 9]);
    let mut older = push_overtaken_by_an_edit(&db, &id);
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET yrs_state = X'0303', payload_schema = 3, dirty = 0 WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    })
    .unwrap();
    older.schema = 1;
    older.yrs_state = Vec::new();

    apply_note_payload(&db, &older, "uid_x", "etag_2", None, true).unwrap();

    let (schema, _, state) = schema_body_state(&db, &id);
    assert_eq!((schema, state), (3, vec![3, 3]));
}

/// A synced Markdown note in the vault, as the editor saved it.
fn insert_synced_note(db: &Db, state: &[u8]) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes(id, parent_collection_id, title, body, position,
                               created, modified, trashed_at, yrs_state,
                               etebase_uid, etebase_etag, dirty, payload_schema,
                               favourite, note_kind)
             VALUES ('note_x', NULL, 'Plan', 'Draft', 0, 1, 1, NULL, ?1,
                     'uid_x', 'etag_1', 0, 2, 0, 'markdown')",
            params![state],
        )?;
        Ok(())
    })
    .unwrap();
}

fn insert_shared_folder(db: &Db) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections(id, parent_collection_id, name, position, created,
                                     modified, share_scope_id)
             VALUES ('shared', NULL, 'Shared', 0, 1, 1, 'scope_1')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
}

fn home_of(db: &Db, id: &str) -> (Option<String>, Option<String>, Option<String>, i64) {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT parent_collection_id, share_scope_id, etebase_uid, dirty
             FROM notes WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?)
    })
    .unwrap()
}

#[test]
fn a_moved_note_takes_in_the_edit_it_never_pulled() {
    let db = open_memory_for_tests();
    let base = yrs_doc::editor_state_for_tests("Draft");
    insert_synced_note(&db, &base);
    insert_shared_folder(&db);
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET parent_collection_id = 'shared' WHERE id = 'note_x'",
            [],
        )?;
        mindstream_storage_core::sharing::rehome_note_subtree(c, "note_x", Some("scope_1"))?;
        let seen: Option<String> = c.query_row(
            "SELECT seen_etag FROM tombstones WHERE etebase_uid = 'uid_x'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(seen.as_deref(), Some("etag_1"));
        Ok(())
    })
    .unwrap();
    // Another device edited the note where it was, after this one last pulled.
    let mut theirs = remote_note("note_x", None, None);
    theirs.yrs_state = yrs_doc::append_editor_block_for_tests(&base, 7, "Their line", None);
    theirs.body = "Draft\n\nTheir line".into();

    assert!(absorb_unseen_note(&db, &theirs, "uid_x").unwrap());

    let (_, _, state) = schema_body_state(&db, "note_x");
    assert!(yrs_doc::live_strings(&state).contains("Their line"));
    assert_eq!(
        home_of(&db, "note_x"),
        (Some("shared".into()), Some("scope_1".into()), None, 1),
        "it stays where the move put it and still goes up from there"
    );
}

#[test]
fn only_a_note_that_moved_takes_in_an_unseen_revision() {
    let db = open_memory_for_tests();
    let base = yrs_doc::editor_state_for_tests("Draft");
    let mut theirs = remote_note("note_x", None, None);
    theirs.yrs_state = yrs_doc::append_editor_block_for_tests(&base, 7, "Their line", None);

    // Deleted here: there is no row to take it.
    assert!(!absorb_unseen_note(&db, &theirs, "uid_x").unwrap());
    // Still the same item: an ordinary pull deals with it.
    insert_synced_note(&db, &base);
    assert!(!absorb_unseen_note(&db, &theirs, "uid_x").unwrap());
    assert_eq!(schema_body_state(&db, "note_x").2, base);
}

#[test]
fn a_note_another_space_takes_over_lands_in_that_space_s_folder() {
    let db = open_memory_for_tests();
    insert_dirty_local_note(&db, "local edit");
    insert_shared_folder(&db);
    // The vault's delete let the edited row go; the shared folder claims it.
    db.with_conn(|c| apply_remote_delete(c, "notes", "uid_x", None))
        .unwrap();
    let mut moved = remote_note("note_x", Some("shared"), None);
    moved.schema = 3;
    moved.body = "converted".into();
    moved.yrs_state = vec![3, 3];

    apply_note_payload(&db, &moved, "uid_f", "etag_f", Some("scope_1"), true).unwrap();

    for id in note_ids(&db) {
        let (parent, scope, _, _) = home_of(&db, &id);
        assert_eq!(
            (parent.as_deref(), scope.as_deref()),
            (Some("shared"), Some("scope_1")),
            "{id}"
        );
    }
    assert_eq!(note_ids(&db).len(), 2, "the note and its conflict copy");
}

#[test]
fn a_queued_delete_names_the_row_its_item_belonged_to() {
    let db = open_memory_for_tests();
    insert_synced_note(&db, &yrs_doc::editor_state_for_tests("Draft"));
    db.with_conn(|c| {
        queue_tombstone(c, "note", "uid_x")?;
        let row: Option<String> = c.query_row(
            "SELECT row_id FROM tombstones WHERE etebase_uid = 'uid_x'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(row.as_deref(), Some("note_x"));
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_note_moved_out_and_back_does_not_go_back_under_its_retired_item() {
    let db = open_memory_for_tests();
    let base = yrs_doc::editor_state_for_tests("Draft");
    insert_shared_folder(&db);
    insert_synced_note(&db, &base);
    let mine = yrs_doc::append_editor_block_for_tests(&base, 9, "My line", None);
    db.with_conn(|c| {
        // In the shared folder, synced; then out to the vault and back in,
        // edited on the way, all before a sync.
        c.execute(
            "UPDATE notes SET parent_collection_id = 'shared', share_scope_id = 'scope_1'
              WHERE id = 'note_x'",
            [],
        )?;
        mindstream_storage_core::sharing::rehome_note_subtree(c, "note_x", None)?;
        mindstream_storage_core::sharing::rehome_note_subtree(c, "note_x", Some("scope_1"))?;
        c.execute(
            "UPDATE notes SET yrs_state = ?1 WHERE id = 'note_x'",
            params![mine],
        )?;
        Ok(())
    })
    .unwrap();
    // The pull brings the old item with another device's edit.
    let mut theirs = remote_note("note_x", Some("shared"), None);
    theirs.yrs_state = yrs_doc::append_editor_block_for_tests(&base, 7, "Their line", None);

    assert!(absorb_retired_note(&db, &theirs, "uid_x", Some("scope_1")).unwrap());

    let (_, scope, uid, dirty) = home_of(&db, "note_x");
    assert_eq!(
        (scope.as_deref(), uid, dirty),
        (Some("scope_1"), None, 1),
        "it goes up as a new item, not into the one being deleted"
    );
    let live = yrs_doc::live_strings(&schema_body_state(&db, "note_x").2);
    assert!(
        live.contains("Their line") && live.contains("My line"),
        "{live}"
    );
    // An item nobody queued for deletion is applied the usual way.
    assert!(!absorb_retired_note(&db, &theirs, "uid_other", Some("scope_1")).unwrap());
    // The item of a note deleted for good does not bring the note back.
    db.with_conn(|c| {
        c.execute("DELETE FROM notes WHERE id = 'note_x'", [])?;
        Ok(())
    })
    .unwrap();
    assert!(absorb_retired_note(&db, &theirs, "uid_x", Some("scope_1")).unwrap());
}
