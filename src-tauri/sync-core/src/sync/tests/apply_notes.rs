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
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev)
             VALUES ('coll_work', NULL, 'Work', 0, 1, 1, 1)",
            [],
        )?;
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, pushed_rev, note_kind)
             VALUES ('note_x', 'coll_work', 'Local Title', '', 0, 1, 1, 1780272000000, NULL, 0,
                     'markdown')",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c, "notes", "note_x", "uid_x", "etag_old",
        );
        Ok(())
    })
    .unwrap();

    // Stale remote: not trashed, parent stripped to root.
    let remote = remote_note("note_x", None, None);
    apply_note_payload(&db, &remote, "uid_x", "etag_new", None, true).unwrap();

    let (trashed_at, parent, dirty, title): (Option<i64>, Option<String>, i64, String) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT trashed_at, parent_collection_id, (rev > pushed_rev), title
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
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, pushed_rev, note_kind)
             VALUES ('note_y', NULL, 'Old', '', 0, 1, 1, NULL, NULL, 1, 'markdown')",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c, "notes", "note_y", "uid_y", "etag_old",
        );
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
        at("2026-05-01T12:00:00Z"),
        "clean row takes remote created date"
    );
    assert_eq!(
        modified,
        at("2026-05-02T12:00:00Z"),
        "clean row takes remote modified date"
    );
}

/// A favourite is the account's, not the note's: another member's revision
/// of a shared note leaves it as it was, and nothing goes back up for it.
#[test]
fn another_member_s_revision_leaves_this_account_s_favourite_alone() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        c.execute(
            "INSERT INTO notes (id, title, body, position, created, modified, pushed_rev, space_id)
             VALUES ('shared', 'Old', '', 0, 1, 1, 1, 'scope_1')",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c, "notes", "shared", "uid_s", "etag_old",
        );
        mindstream_storage_core::favourites::set(c, "shared", true)
    })
    .unwrap();

    let remote = remote_note("shared", None, None);
    apply_note_payload(&db, &remote, "uid_s", "etag_new", Some("scope_1"), true).unwrap();

    let note = db
        .with_conn(|c| mindstream_storage_core::notes::load(c, "shared"))
        .unwrap();
    assert_eq!(note.summary.title, "Remote Title");
    assert!(note.summary.favourite);
    let unsent: bool = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT rev > pushed_rev FROM notes WHERE id = 'shared'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(!unsent);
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
    assert_eq!(created, at("2026-05-01T12:00:00Z"));
    assert_eq!(modified, at("2026-05-02T12:00:00Z"));
}

#[test]
fn apply_note_merges_tag_crdts_even_when_local_metadata_is_dirty() {
    let db = open_memory_for_tests();
    let local_tags = vec!["local".to_string()];
    let local_state = tags_crdt::init(&local_tags);
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, pushed_rev, note_kind, tags_state)
             VALUES ('note_tags', NULL, 'Local Title', '', 0, 1, 1, NULL, NULL, 0, 'markdown', ?1)",
            params![local_state],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "notes",
            "note_tags",
            "uid_tags",
            "etag_old",
        );
        c.execute(
            "INSERT INTO note_tags(note_id, tag) VALUES ('note_tags', 'local')",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    let mut remote = remote_note("note_tags", None, None);
    remote.tags_state = tags_crdt::init(&["remote".to_string()]);
    apply_note_payload(&db, &remote, "uid_tags", "etag_new", None, true).unwrap();

    let (title, dirty): (String, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT title, (rev > pushed_rev) FROM notes WHERE id = 'note_tags'",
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
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        Ok(())
    })
    .unwrap();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, pushed_rev, note_kind)
             VALUES ('note_body', NULL, 'Local Title', 'local rendered body', 0, 1, 1, NULL, NULL, 0,
                     'markdown')",
            [],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "notes", "note_body", "uid_body", "etag_old");
        Ok(())
    })
    .unwrap();

    let mut remote = remote_note("note_body", None, None);
    remote.body = "stale remote body".into();
    apply_note_payload(&db, &remote, "uid_body", "etag_new", Some("scope_1"), true).unwrap();

    let (body, dirty): (String, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT body, (rev > pushed_rev) FROM notes WHERE id = 'note_body'",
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
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        Ok(())
    })
    .unwrap();
    let local_state = yrs_doc::init_with_markdown("local");
    let local_tags = vec!["local".to_string()];
    let local_tags_state = tags_crdt::init(&local_tags);
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, pushed_rev, note_kind, tags_state,
                 space_id)
             VALUES ('note_read_only', NULL, 'Local Title', 'local rendered', 0, 1, 1, NULL, ?1, 0,
                     'markdown', ?2, 'scope_1')",
            params![local_state, local_tags_state],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "notes",
            "note_read_only",
            "uid_ro",
            "etag_old",
        );
        c.execute(
            "INSERT INTO note_tags(note_id, tag) VALUES ('note_read_only', 'local')",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    let remote_tags = vec!["remote".to_string()];
    let remote = NotePayload {
        id: "note_read_only".into(),
        parent_folder_id: None,
        title: "Remote Title".into(),
        position: 7,
        created: at("2026-05-01T12:00:00Z"),
        modified: at("2026-05-02T12:00:00Z"),
        tags_state: tags_crdt::init(&remote_tags),
        plugin_data_state: Vec::new(),
        trashed_at: None,
        yrs_state: yrs_doc::init_with_markdown("remote"),
        body: "remote rendered".into(),
        crypto_key: vec![],
        note_kind: "markdown".into(),
        payload_schema: None,
        order: Default::default(),
        came_from: None,
        unknown: Default::default(),
    };

    apply_note_payload(&db, &remote, "uid_ro", "etag_new", Some("scope_1"), false).unwrap();
    assert_eq!(
        note_ids(&db).len(),
        1,
        "a read-only share keeps no conflict copy"
    );

    let (title, body, dirty, tags_state): (String, String, i64, Vec<u8>) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT title, body, (rev > pushed_rev), tags_state
                 FROM notes WHERE id = 'note_read_only'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        })
        .unwrap();
    let tags = db
        .with_conn(|c| load_tags_for_note(c, "note_read_only"))
        .unwrap();

    assert_eq!(title, "Remote Title");
    assert_eq!(body, "remote rendered");
    assert_eq!(dirty, 0);
    assert_eq!(tags, remote_tags);
    assert_eq!(tags_crdt::tags(&tags_state), remote_tags);
}

#[test]
fn apply_note_relinks_a_row_that_lost_its_item() {
    // A vault moved to another collection (`switch_to_collection`) leaves
    // its rows without an item. The pull correlates by our own payload id,
    // not the item's uid, so the row is re-adopted and the later push
    // updates in place rather than creating a second item.
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev)
             VALUES ('coll_work', NULL, 'Work', 0, 1, 1, 0)",
            [],
        )?;
        // Content intact, no item.
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, pushed_rev, note_kind)
             VALUES ('note_x', 'coll_work', 'Local Title', 'local body', 0, 1, 1, NULL, NULL, 0,
                     'markdown')",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    // The full re-pull the cleared cursor forces: the same item, still
    // carrying the local id it was created with.
    let remote = remote_note("note_x", Some("coll_work"), None);
    apply_note_payload(&db, &remote, "uid_x", "etag_x", None, true).unwrap();

    let (uid, etag, count): (Option<String>, Option<String>, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT uid FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), (SELECT etag FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'),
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

/// A local row with unpushed edits that no editor has opened: its body is
/// all there is of it.
fn insert_dirty_local_note(db: &Db, body: &str) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, pushed_rev, note_kind)
             VALUES ('note_x', NULL, 'Plan', ?1, 0, 1, 1, NULL, NULL, 0, 'markdown')",
            params![body],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c, "notes", "note_x", "uid_x", "etag_old",
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn apply_note_keeps_an_unopened_note_s_edit_as_a_copy_when_a_fragment_arrives() {
    let db = open_memory_for_tests();
    insert_dirty_local_note(&db, "local edit");
    let fragment = yrs_doc::editor_state_for_tests("converted");
    let mut remote = remote_note("note_x", None, None);
    remote.body = "converted\n".into();
    remote.yrs_state = fragment.clone();
    apply_note_payload(&db, &remote, "uid_x", "etag_new", None, true).unwrap();
    // A later pull of the same version copies nothing again.
    apply_note_payload(&db, &remote, "uid_x", "etag_new", None, true).unwrap();

    assert_eq!(
        body_state(&db, "note_x"),
        ("converted\n".to_string(), fragment)
    );

    type Copy = (String, String, Option<Vec<u8>>, i64, Option<String>);
    let copies: Vec<Copy> = db
        .with_conn(|c| {
            let mut stmt = c.prepare(
                "SELECT title, body, yrs_state, (rev > pushed_rev), (SELECT uid FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live')
                 FROM notes WHERE id != 'note_x'",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap();
    assert_eq!(copies.len(), 1, "one copy keeps the local edits");
    let (title, body, state, dirty, uid) = &copies[0];
    assert!(title.starts_with("Plan (conflict, "), "{title}");
    assert_eq!(
        (body.as_str(), state.as_deref(), *dirty, uid.as_deref()),
        ("local edit", None, 1, None)
    );
}

/// The copy a pull makes has the id every device gives the same leftover,
/// and its name says when the leftover was written, not which device kept it.
#[test]
fn a_pull_s_copy_has_the_id_and_name_every_device_gives_it() {
    let db = open_memory_for_tests();
    insert_dirty_local_note(&db, "local edit");
    let mut remote = remote_note("note_x", None, None);
    remote.body = "converted\n".into();
    remote.yrs_state = yrs_doc::editor_state_for_tests("converted");
    apply_note_payload(&db, &remote, "uid_x", "etag_new", None, true).unwrap();

    let copy = mindstream_storage_core::notes::copy_id("note_x", "local edit");
    let (title, modified): (String, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT title, modified FROM notes WHERE id = ?1",
                params![copy],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(
        (title.as_str(), modified),
        ("Plan (conflict, 1970-01-01)", 1)
    );
}

/// Another device kept the same leftover first and its copy came here. This
/// device's leftover goes into that copy, as a pull would merge it: a later
/// rename and the tags come along, and nothing makes a second copy.
#[test]
fn a_pull_s_copy_made_elsewhere_takes_a_later_rename_and_the_tags() {
    let db = open_memory_for_tests();
    insert_dirty_local_note(&db, "local edit");
    let copy = mindstream_storage_core::notes::copy_id("note_x", "local edit");
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET title = 'Renamed', modified = 5000 WHERE id = 'note_x'",
            [],
        )?;
        c.execute(
            "INSERT INTO note_tags(note_id, tag) VALUES ('note_x', 'here')",
            [],
        )?;
        c.execute(
            "INSERT INTO notes (id, title, body, created, modified, pushed_rev)
             VALUES (?1, 'Plan (conflict, 1970-01-01)', 'local edit', 1, 1, 1)",
            params![copy],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "notes", &copy, "uid_c", "e");
        Ok(())
    })
    .unwrap();
    let mut remote = remote_note("note_x", None, None);
    remote.body = "converted\n".into();
    remote.yrs_state = yrs_doc::editor_state_for_tests("converted");
    apply_note_payload(&db, &remote, "uid_x", "etag_new", None, true).unwrap();

    assert_eq!(note_ids(&db).len(), 2, "no second copy");
    let (title, unsent): (String, bool) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT title, rev > pushed_rev FROM notes WHERE id = ?1",
                params![copy],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(
        (title.as_str(), unsent),
        ("Renamed (conflict, 1970-01-01)", true)
    );
    let tags = db
        .with_conn(|c| crate::sync::local_rows::load_tags_for_note(c, &copy))
        .unwrap();
    assert_eq!(tags, ["here"]);
}

/// The pulled version moved the note later, to another folder: the copy
/// goes next to the note, there.
#[test]
fn a_pull_s_copy_goes_where_a_later_move_puts_the_note() {
    let db = open_memory_for_tests();
    insert_dirty_local_note(&db, "local edit");
    db.with_conn(|c| {
        Ok(c.execute(
            "INSERT INTO collections (id, name, position, created, modified, pushed_rev)
             VALUES ('f', 'F', 0, 1, 1, 1)",
            [],
        )?)
    })
    .unwrap();
    let mut remote = remote_note("note_x", Some("f"), None);
    remote.body = "converted\n".into();
    remote.yrs_state = yrs_doc::editor_state_for_tests("converted");
    remote.order = mindstream_storage_core::moves::MoveKey {
        moved_at: 10,
        ..Default::default()
    };
    apply_note_payload(&db, &remote, "uid_x", "etag_new", None, true).unwrap();

    let copy = mindstream_storage_core::notes::copy_id("note_x", "local edit");
    for id in ["note_x", copy.as_str()] {
        assert_eq!(home_of(&db, id).0.as_deref(), Some("f"), "{id}");
    }
}

#[test]
fn apply_note_makes_no_copy_when_the_local_text_is_already_remote() {
    let db = open_memory_for_tests();
    insert_dirty_local_note(&db, "same text");
    let mut remote = remote_note("note_x", None, None);
    remote.body = "same text".into();
    remote.yrs_state = yrs_doc::editor_state_for_tests("same text");
    apply_note_payload(&db, &remote, "uid_x", "etag_new", None, true).unwrap();
    let notes: i64 = db
        .with_conn(|c| Ok(c.query_row("SELECT count(*) FROM notes", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(notes, 1);
}

pub(super) fn create_note_of_kind(db: &Db, kind: &str) -> String {
    db.with_conn(|c| {
        Ok(crate::notes::create(
            c,
            crate::notes::CreateNote {
                title: Some("Plan".into()),
                body: None,
                parent_collection_id: None,
                note_kind: Some(kind.parse().unwrap()),
                tags: Vec::new(),
                plugin_data: None,
                folio: false,
            },
        )?
        .summary
        .id)
    })
    .unwrap()
}

/// A save that sends only a body, as a plugin document does.
pub(super) fn save_body(db: &Db, id: &str, body: &str) {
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
                base_revision: None,
                payload_schema: None,
            },
        )
    })
    .unwrap();
}

fn save_state(db: &Db, id: &str, state: &[u8]) {
    db.with_conn_mut(|c| crate::notes::save_yrs_state(c, id, state))
        .unwrap();
}

/// The row as a push sends it. The receipt of a push that an edit overtook
/// gives the row its server identity but leaves it dirty
/// (`acknowledge_push`).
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
        mindstream_storage_core::sync_items::live_for_tests(c, "notes", id, "uid_x", "etag_1");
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

fn body_state(db: &Db, id: &str) -> (String, Vec<u8>) {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT body, COALESCE(yrs_state, X'') FROM notes WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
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
    let (body, _) = body_state(&db, &id);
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

    let (_, state) = body_state(&db, &id);
    assert!(
        yrs_doc::contains_state(&state, &both),
        "the second stroke is gone"
    );
}

/// An editor can send its last save just after the note went to the trash.
/// Whichever revision the next pull brings, the note stays in the trash with
/// that text, here and on the other device, unless it was restored there.
#[test]
fn a_save_that_follows_the_trash_leaves_the_note_there() {
    let sent = |db: &Db, id: &str| {
        let row = load_unpushed_notes(db, None).unwrap().pop().unwrap();
        let mut payload = push_overtaken_by_an_edit(db, id);
        payload.trashed_at = row.trashed_at;
        payload.order = row.order;
        payload
    };
    let home = |db: &Db, id: &str| {
        let trashed = db
            .with_conn(|c| Ok(crate::notes::load(c, id)?.summary.trashed))
            .unwrap();
        (note_ids(db), body_state(db, id).0, trashed)
    };
    for pulled in ["before the trash", "the trash", "a restore"] {
        let desktop = open_memory_for_tests();
        let id = create_note_of_kind(&desktop, "plugin.acme.board.doc");
        save_body(&desktop, &id, "first");
        let before = sent(&desktop, &id);
        mark_sent(&desktop, &id);
        let phone = open_memory_for_tests();
        apply_note_payload(&phone, &before, "uid_x", "etag_1", None, true).unwrap();

        desktop.with_conn(|c| crate::notes::trash(c, &id)).unwrap();
        let trash = sent(&desktop, &id);
        apply_note_payload(&phone, &trash, "uid_x", "etag_2", None, true).unwrap();
        let revision = match pulled {
            "before the trash" => before,
            "the trash" => trash,
            _ => {
                mark_sent(&phone, &id);
                phone.with_conn(|c| crate::notes::restore(c, &id)).unwrap();
                sent(&phone, &id)
            }
        };
        save_body(&desktop, &id, "first and last");
        apply_note_payload(&desktop, &revision, "uid_x", "etag_3", None, true).unwrap();
        let expected = (
            vec![id.clone()],
            "first and last".to_string(),
            pulled != "a restore",
        );
        assert_eq!(home(&desktop, &id), expected, "here, after {pulled}");

        let last = sent(&desktop, &id);
        mark_sent(&phone, &id);
        apply_note_payload(&phone, &last, "uid_x", "etag_4", None, true).unwrap();
        assert_eq!(home(&phone, &id), expected, "there, after {pulled}");
    }
}

fn mark_sent(db: &Db, id: &str) {
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET pushed_rev = rev WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    })
    .unwrap()
}

/// Two devices edited one plugin document: their texts merge, as a Markdown
/// note's do, and the body is the merged text. When the desktop's edit had
/// gone up and the phone's push wrote over it, the merge goes up again.
#[test]
fn apply_note_merges_a_plugin_document_both_devices_edited() {
    for sent in [false, true] {
        let desktop = open_memory_for_tests();
        let id = create_note_of_kind(&desktop, "plugin.acme.board.doc");
        save_body(&desktop, &id, "base");
        let base = push_overtaken_by_an_edit(&desktop, &id);
        mark_sent(&desktop, &id);
        let phone = open_memory_for_tests();
        apply_note_payload(&phone, &base, "uid_x", "etag_1", None, true).unwrap();
        save_body(&phone, &id, "base\nfrom phone");
        let from_phone = push_overtaken_by_an_edit(&phone, &id);
        save_body(&desktop, &id, "from desktop\nbase");
        if sent {
            mark_sent(&desktop, &id);
        }

        apply_note_payload(&desktop, &from_phone, "uid_x", "etag_2", None, true).unwrap();

        assert_eq!(note_ids(&desktop), std::slice::from_ref(&id), "no copy");
        let (body, state) = body_state(&desktop, &id);
        assert_eq!(body, "from desktop\nbase\nfrom phone");
        assert_eq!(yrs_doc::to_markdown(&state), body, "the body is the text");
        assert_eq!(home_of(&desktop, &id).3, 1, "the merge goes up");
    }
}

/// 1211-md#4: an older app's push that met a newer revision merged the
/// states and sent its own body. The other device shows the merged text, so
/// its own edit stays in view and its next save keeps it.
#[test]
fn a_plugin_document_shows_the_text_an_older_app_merged_into_its_push() {
    let desktop = open_memory_for_tests();
    let id = create_note_of_kind(&desktop, "plugin.acme.board.doc");
    save_body(&desktop, &id, "base");
    let base = push_overtaken_by_an_edit(&desktop, &id);
    mark_sent(&desktop, &id);
    let phone = open_memory_for_tests();
    apply_note_payload(&phone, &base, "uid_x", "etag_1", None, true).unwrap();
    save_body(&phone, &id, "base\nfrom phone");
    let from_phone = push_overtaken_by_an_edit(&phone, &id);
    mark_sent(&phone, &id);
    save_body(&desktop, &id, "from desktop\nbase");
    let mut pushed = push_overtaken_by_an_edit(&desktop, &id);
    pushed.yrs_state = yrs_doc::merge_remote(&pushed.yrs_state, &from_phone.yrs_state);

    apply_note_payload(&phone, &pushed, "uid_x", "etag_2", None, true).unwrap();

    let (body, _) = body_state(&phone, &id);
    assert_eq!(body, "from desktop\nbase\nfrom phone");
    save_body(&phone, &id, &format!("{body}\nmore"));
    let (_, state) = body_state(&phone, &id);
    assert_eq!(
        yrs_doc::to_markdown(&state),
        "from desktop\nbase\nfrom phone\nmore"
    );
}

/// A save of a body-only plugin document as 0.5.0 and 0.5.1 made it: a text
/// of a random client.
fn save_as_0_5_1(db: &Db, id: &str, body: &str) {
    let state = yrs_doc::apply_local_edit(&yrs_doc::init_with_markdown("base"), "base", body);
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET body = ?2, yrs_state = ?3 WHERE id = ?1",
            params![id, body, state],
        )?;
        Ok(())
    })
    .unwrap();
}

/// A plugin document that reached two devices as a body alone, and that
/// both then saved in 0.5.0 or 0.5.1: each save started a text of its own.
fn started_apart(phone_body: &str, desktop_body: &str) -> (Db, String, NotePayload) {
    let id = "note_plan".to_string();
    let mut body_only = remote_note(&id, None, None);
    body_only.note_kind = "plugin.acme.board.doc".into();
    body_only.body = "base".into();
    let desktop = open_memory_for_tests();
    let phone = open_memory_for_tests();
    apply_note_payload(&phone, &body_only, "uid_x", "etag_1", None, true).unwrap();
    apply_note_payload(&desktop, &body_only, "uid_x", "etag_1", None, true).unwrap();
    save_as_0_5_1(&phone, &id, phone_body);
    let from_phone = push_overtaken_by_an_edit(&phone, &id);
    save_as_0_5_1(&desktop, &id, desktop_body);
    (desktop, id, from_phone)
}

/// Two devices kept the same text of a plugin document, each started on its
/// own, as copies: the leftover goes into the copy without showing twice.
#[test]
fn a_copy_of_a_text_started_apart_shows_it_once() {
    let (desktop, id, from_phone) = started_apart("base\nsame", "base\nsame");
    let copy = mindstream_storage_core::notes::copy_id(&id, "base\nsame");
    desktop
        .with_conn(|c| {
            c.execute(
                "INSERT INTO notes (id, title, body, created, modified, pushed_rev, note_kind,
                     yrs_state)
                 VALUES (?1, 'c', 'base\nsame', 1, 1, 1, 'plugin.acme.board.doc', ?2)",
                params![copy, from_phone.yrs_state],
            )?;
            crate::sync::claim::keep_copy(
                c,
                &id,
                crate::sync::claim::CopyPlace::Beside {
                    parent: None,
                    scope: None,
                },
            )?;
            Ok(())
        })
        .unwrap();
    let (body, state) = body_state(&desktop, &copy);
    assert_eq!(
        (body.as_str(), yrs_doc::text(&state).as_deref()),
        ("base\nsame", Some("base\nsame"))
    );
}

/// Two texts started apart hold nothing in common. Merged, the text would
/// show twice, so the note takes the pulled one and the desktop's goes into a
/// copy. Also when the desktop's had gone up and the phone's push wrote over
/// it: it cannot go up again, even with plugin data still to send.
#[test]
fn apply_note_copies_a_plugin_document_whose_texts_started_apart() {
    for sent in [false, true] {
        let (desktop, id, from_phone) = started_apart("base\nfrom phone", "base\nfrom desktop");
        if sent {
            mark_sent(&desktop, &id);
            desktop
                .with_conn_mut(|c| {
                    mindstream_storage_core::plugin_data::write(
                        c,
                        "acme",
                        &id,
                        &[("k".into(), Some("1".into()))],
                    )
                })
                .unwrap();
        }

        apply_note_payload(&desktop, &from_phone, "uid_x", "etag_2", None, true).unwrap();

        let (body, state) = body_state(&desktop, &id);
        assert_eq!(body, "base\nfrom phone");
        assert_eq!(yrs_doc::to_markdown(&state), body, "sent: {sent}");
        if sent {
            assert_eq!(home_of(&desktop, &id).3, 1, "the plugin data goes up");
        }
        let bodies = |db: &Db| {
            let mut bodies: Vec<String> =
                note_ids(db).iter().map(|id| body_state(db, id).0).collect();
            bodies.sort();
            bodies
        };
        assert_eq!(bodies(&desktop), ["base\nfrom desktop", "base\nfrom phone"]);
        // A full pull brings the same revision again.
        apply_note_payload(&desktop, &from_phone, "uid_x", "etag_2", None, true).unwrap();
        assert_eq!(bodies(&desktop).len(), 2);
    }
}

/// Two texts started apart that say the same: the note shows it once, and
/// there is nothing to copy.
#[test]
fn a_plugin_document_both_devices_started_alike_shows_its_text_once() {
    let (desktop, id, from_phone) = started_apart("base\nsame", "base\nsame");

    apply_note_payload(&desktop, &from_phone, "uid_x", "etag_2", None, true).unwrap();

    assert_eq!(note_ids(&desktop), std::slice::from_ref(&id), "no copy");
    let (body, state) = body_state(&desktop, &id);
    assert_eq!(body, "base\nsame");
    assert_eq!(yrs_doc::to_markdown(&state), body);
}

/// A note no editor has opened arrives as its body. It is stored without a
/// state, as it was written, both when it is new here and when it comes again.
#[test]
fn a_pulled_body_only_note_is_stored_without_a_state() {
    let db = open_memory_for_tests();
    let mut remote = remote_note("note_x", None, None);
    remote.body = "just a body".into();
    let state_is_null = |db: &Db| {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT yrs_state IS NULL FROM notes WHERE id = 'note_x'",
                [],
                |r| r.get::<_, bool>(0),
            )?)
        })
        .unwrap()
    };
    apply_note_payload(&db, &remote, "uid_x", "etag_1", None, true).unwrap();
    assert!(state_is_null(&db), "inserted");
    remote.body = "just a body, edited".into();
    apply_note_payload(&db, &remote, "uid_x", "etag_2", None, true).unwrap();
    assert!(state_is_null(&db), "updated");
}

/// A synced Markdown note in the vault, as the editor saved it.
fn insert_synced_note(db: &Db, state: &[u8]) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, pushed_rev, note_kind)
             VALUES ('note_x', NULL, 'Plan', 'Draft', 0, 1, 1, NULL, ?1, 1, 'markdown')",
            params![state],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(
            c, "notes", "note_x", "uid_x", "etag_1",
        );
        Ok(())
    })
    .unwrap();
}

fn insert_shared_folder(db: &Db) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections(id, parent_collection_id, name, position, created,
                                     modified, space_id)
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
            "SELECT parent_collection_id, NULLIF(space_id, 'vault'), (SELECT uid FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), (rev > pushed_rev)
             FROM notes WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?)
    })
    .unwrap()
}

/// A note moved into a shared folder, and a revision of the item it left,
/// edited elsewhere after this device last pulled, that shows an
/// attachment of the vault.
fn moved_note_and_unseen_revision() -> (Db, Vec<u8>, NotePayload) {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        Ok(())
    })
    .unwrap();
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
            "SELECT etag FROM sync_items WHERE state = 'retiring' AND uid = 'uid_x'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(seen.as_deref(), Some("etag_1"));
        Ok(())
    })
    .unwrap();
    // Another device edited the note where it was, after this one last
    // pulled, and linked an attachment of the vault there.
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO assets (id, mime_type, bytes, size, created, modified, content_hash)
             VALUES ('asset_img', 'image/png', x'00', 1, 1, 1, 'h')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let line = "Their line asset:mindstream/asset_img";
    let mut theirs = remote_note("note_x", None, None);
    theirs.yrs_state = yrs_doc::append_editor_block_for_tests(&base, 7, line, None);
    theirs.body = format!("Draft\n\n{line}");

    (db, base, theirs)
}

#[test]
fn a_moved_note_takes_in_the_edit_it_never_pulled() {
    let (db, _, theirs) = moved_note_and_unseen_revision();
    assert!(db
        .with_conn(|c| absorb_unseen_note(c, &theirs, "uid_x"))
        .unwrap());

    let (_, state) = body_state(&db, "note_x");
    assert!(yrs_doc::live_strings(&state).contains("Their line"));
    let shown = db
        .with_conn(|c| crate::assets::load_for_note(c, "note_x", "asset_img"))
        .unwrap();
    assert_eq!(shown.summary.owning_note_id.as_deref(), Some("note_x"));
    assert_eq!(
        home_of(&db, "note_x"),
        (Some("shared".into()), Some("scope_1".into()), None, 1),
        "it stays where the move put it and still goes up from there"
    );
}

#[test]
fn a_moved_note_keeps_a_version_of_the_text_an_unseen_revision_takes_away() {
    let (db, base, mut theirs) = moved_note_and_unseen_revision();
    let typed = yrs_doc::append_editor_block_for_tests(&base, 7, "Typed here", None);
    save_here(&db, &typed);
    theirs.yrs_state = yrs_doc::remove_editor_blocks_for_tests(&typed, 8, "Typed here");
    theirs.body = "Draft".into();

    assert!(db
        .with_conn(|c| absorb_unseen_note(c, &theirs, "uid_x"))
        .unwrap());
    assert!(!yrs_doc::live_strings(&body_state(&db, "note_x").1).contains("Typed here"));
    let kept = versions_of(&db);
    assert!(
        kept.iter().any(|(_, body)| body.contains("Typed here")),
        "{kept:?}"
    );
}

#[test]
fn a_moved_note_takes_in_nothing_of_a_revision_it_could_not_take_whole() {
    let (db, base, theirs) = moved_note_and_unseen_revision();
    let rev = |db: &Db| -> i64 {
        db.with_conn(|c| {
            Ok(
                c.query_row("SELECT rev FROM notes WHERE id = 'note_x'", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap()
    };
    let before = rev(&db);
    db.with_conn(|c| {
        c.execute_batch(
            "CREATE TRIGGER refuse_asset BEFORE INSERT ON assets
             BEGIN SELECT RAISE(ABORT, 'simulated failure'); END;",
        )?;
        Ok(())
    })
    .unwrap();

    assert!(db
        .with_conn(|c| absorb_unseen_note(c, &theirs, "uid_x"))
        .is_err());
    assert_eq!(body_state(&db, "note_x").1, base);
    assert_eq!(rev(&db), before);
}

#[test]
fn only_a_note_that_moved_takes_in_an_unseen_revision() {
    let db = open_memory_for_tests();
    let base = yrs_doc::editor_state_for_tests("Draft");
    let mut theirs = remote_note("note_x", None, None);
    theirs.yrs_state = yrs_doc::append_editor_block_for_tests(&base, 7, "Their line", None);

    // Deleted here: there is no row to take it.
    assert!(!db
        .with_conn(|c| absorb_unseen_note(c, &theirs, "uid_x"))
        .unwrap());
    // Still the same item: an ordinary pull deals with it.
    insert_synced_note(&db, &base);
    assert!(!db
        .with_conn(|c| absorb_unseen_note(c, &theirs, "uid_x"))
        .unwrap());
    assert_eq!(body_state(&db, "note_x").1, base);
}

#[test]
fn a_note_another_space_takes_over_lands_in_that_space_s_folder() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        Ok(())
    })
    .unwrap();
    insert_dirty_local_note(&db, "local edit");
    insert_shared_folder(&db);
    // The vault's delete let the edited row go; the shared folder claims it.
    db.with_conn(|c| apply_remote_delete(c, "notes", "uid_x", None, &Fate::for_good()))
        .unwrap();
    let mut moved = remote_note("note_x", Some("shared"), None);
    moved.body = "converted".into();
    moved.yrs_state = yrs_doc::editor_state_for_tests("converted");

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
        sync_items::retire(c, "note", "note_x")?;
        let row: Option<String> = c.query_row(
            "SELECT row_id FROM sync_items WHERE state = 'retiring' AND uid = 'uid_x'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(row.as_deref(), Some("note_x"));
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_note_moved_out_and_back_before_a_sync_keeps_its_item() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        Ok(())
    })
    .unwrap();
    let base = yrs_doc::editor_state_for_tests("Draft");
    insert_shared_folder(&db);
    insert_synced_note(&db, &base);
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET parent_collection_id = 'shared', space_id = 'scope_1'
              WHERE id = 'note_x'",
            [],
        )?;
        // Its item is in the shared folder.
        mindstream_storage_core::sync_items::live_for_tests(c, "notes", "note_x", "uid_x", "etag");
        mindstream_storage_core::sharing::rehome_note_subtree(c, "note_x", None)?;
        mindstream_storage_core::sharing::rehome_note_subtree(c, "note_x", Some("scope_1"))?;
        Ok(())
    })
    .unwrap();

    let (_, scope, uid, dirty) = home_of(&db, "note_x");
    assert_eq!(
        (scope.as_deref(), uid.as_deref(), dirty),
        (Some("scope_1"), Some("uid_x"), 1)
    );
    let queued: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT count(*) FROM sync_items WHERE state = 'retiring'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(queued, 0, "nothing to delete where it came back to");
}

/// Applying a pulled item records sync: the row is what the server has, and
/// the change trigger must not count it as an edit to send back.
#[test]
fn a_pulled_item_leaves_its_row_with_nothing_to_push() {
    let db = open_memory_for_tests();
    let unsent = |db: &Db, table: &str, id: &str| -> bool {
        db.with_conn(|c| {
            Ok(c.query_row(
                &format!("SELECT rev > pushed_rev FROM {table} WHERE id = ?1"),
                params![id],
                |r| r.get(0),
            )?)
        })
        .unwrap()
    };
    apply_folder_payload(
        &db,
        remote_folder("f", None, "F"),
        "uid_f",
        "e1",
        None,
        true,
    )
    .unwrap();
    apply_note_payload(
        &db,
        &remote_note("n", Some("f"), None),
        "uid_n",
        "e1",
        None,
        true,
    )
    .unwrap();
    assert!(!unsent(&db, "collections", "f"), "a new folder");
    assert!(!unsent(&db, "notes", "n"), "a new note");

    let mut renamed = remote_folder("f", None, "Renamed");
    renamed.modified += 1;
    apply_folder_payload(&db, renamed, "uid_f", "e2", None, true).unwrap();
    let mut edited = remote_note("n", None, Some("2026-06-10T00:00:00Z"));
    edited.title = "Edited".into();
    apply_note_payload(&db, &edited, "uid_n", "e2", None, true).unwrap();
    assert!(!unsent(&db, "collections", "f"), "a changed folder");
    assert!(!unsent(&db, "notes", "n"), "a changed note");
    let (title, etag): (String, Option<(String, String)>) = db
        .with_conn(|c| {
            let title = c.query_row("SELECT title FROM notes WHERE id = 'n'", [], |r| r.get(0))?;
            Ok((title, sync_items::live(c, "note", "n")?))
        })
        .unwrap();
    assert_eq!(title, "Edited");
    assert_eq!(etag, Some(("uid_n".into(), "e2".into())));

    // An edit here after the pull is one to send.
    db.with_conn(|c| {
        c.execute("UPDATE notes SET title = 'Mine' WHERE id = 'n'", [])?;
        Ok(())
    })
    .unwrap();
    assert!(unsent(&db, "notes", "n"));
}

/// A signature deleted here stays deleted when a full pull brings its item
/// again before the delete went up.
#[test]
fn a_pulled_signature_does_not_take_back_a_queued_delete() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        sync_items::retiring_for_tests(
            c,
            spaces::VAULT,
            "signature",
            "uid_s",
            Some("e1"),
            Some("sig"),
        );
        Ok(())
    })
    .unwrap();
    let payload = SignaturePayload {
        id: "sig".into(),
        data: "{}".into(),
        created: 1,
        modified: 1,
        unknown: Default::default(),
    };
    db.with_conn_mut(|c| {
        apply_signature_payload(c, &payload, "uid_s", "e2")?;
        let (rows, queued): (i64, String) = c.query_row(
            "SELECT (SELECT count(*) FROM signatures),
                    (SELECT state FROM sync_items WHERE uid = 'uid_s')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!((rows, queued.as_str()), (0, "retiring"));
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_move_while_a_pull_claims_the_note_stands() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::share_for_tests(
            c,
            "share",
            Some("admin"),
            Some("me"),
            true,
        )?;
        c.execute(
            "INSERT INTO collections (id, name, created, modified, pushed_rev, space_id, anchor)
             VALUES ('top', 'Shared', 1, 1, 1, 'share', 1)",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let first = remote_note("n", None, None);
    apply_note_payload(&db, &first, "uid_n", "etag_1", None, true).unwrap();
    // The claim is decided, then the user moves the note into the shared
    // folder before the pulled edit is written.
    crate::db::cut_in::after(1, |c| {
        mindstream_storage_core::tree_batch::move_many_items(
            c,
            vec![mindstream_storage_core::tree_batch::TreeItemRef::Note { id: "n".into() }],
            Some("top".into()),
        )
        .unwrap();
    });
    let mut edit = remote_note("n", None, None);
    edit.title = "Edited Elsewhere".into();
    claim_note(&db, &edit, "uid_n", "etag_2", None, true).unwrap();

    let (space, queued): (String, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT space_id, (SELECT COUNT(*) FROM sync_items
                                    WHERE uid = 'uid_n' AND state = 'retiring')
                   FROM notes WHERE id = 'n'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!((space.as_str(), queued), ("share", 1), "the move was lost");
}

/// This device's edit went up, and another device's push wrote over it
/// without merging it. A pull of what the server has now finds the edit
/// here only, and sends it again.
#[test]
fn a_pull_sends_back_an_edit_the_server_lost() {
    let base = yrs_doc::editor_state_for_tests("Draft");
    let mine = yrs_doc::append_editor_block_for_tests(&base, 501, "Mine", None);
    let theirs = yrs_doc::append_editor_block_for_tests(&base, 502, "Theirs", None);
    let unsent = |db: &Db| home_of(db, "note_x").3 == 1;
    let pull = |db: &Db, state: &[u8], body: &str, etag: &str| {
        let mut payload = remote_note("note_x", None, None);
        payload.yrs_state = state.to_vec();
        payload.body = body.into();
        apply_note_payload(db, &payload, "uid_x", etag, None, true).unwrap();
    };

    let sent = |db: &Db, body: &str| {
        db.with_conn(|c| {
            c.execute(
                &format!("UPDATE notes SET body = ?1, {SYNCED}"),
                params![body],
            )?;
            Ok(())
        })
        .unwrap()
    };

    // The server went back to the state before the edit.
    let db = open_memory_for_tests();
    insert_synced_note(&db, &mine);
    sent(&db, "Draft\n\nMine\n");
    pull(&db, &base, "Draft\n", "etag_2");
    assert!(unsent(&db));
    assert_eq!(
        body_state(&db, "note_x"),
        ("Draft\n\nMine\n".into(), mine.clone())
    );

    // The server holds another device's edit instead.
    let db = open_memory_for_tests();
    insert_synced_note(&db, &mine);
    sent(&db, "Draft\n\nMine\n");
    pull(&db, &theirs, "Draft\n\nTheirs\n", "etag_2");
    assert!(unsent(&db));
    let merged = body_state(&db, "note_x").1;
    let text = yrs_doc::live_strings(&merged);
    assert!(text.contains("Mine") && text.contains("Theirs"), "{text}");

    // Once that is up, its own push coming back sends nothing again.
    sent(&db, "Draft\n\nMine\n\nTheirs\n");
    pull(&db, &merged, "Draft\n\nMine\n\nTheirs\n", "etag_3");
    assert!(!unsent(&db));

    // Nor does a device that holds less than the server.
    let db = open_memory_for_tests();
    insert_synced_note(&db, &base);
    pull(&db, &merged, "Draft\n\nMine\n\nTheirs\n", "etag_3");
    assert!(!unsent(&db));
}

/// A note's body, its state and whether it waits to go up.
type Held = (String, Vec<u8>, bool);

/// `note_x` with the content `state`, sent unless `unsent`, meeting the
/// revision `theirs`. Returns what the note and its copies hold after.
fn pull_over(
    kind: &str,
    state: &[u8],
    unsent: bool,
    theirs: &[u8],
) -> (Held, Vec<(String, Vec<u8>)>) {
    let db = open_memory_for_tests();
    insert_synced_note(&db, state);
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET note_kind = ?1, body = 'Mine', rev = rev + 1",
            params![kind],
        )?;
        c.execute(
            "UPDATE notes SET pushed_rev = CASE WHEN ?1 THEN 0 ELSE rev END",
            params![unsent],
        )?;
        Ok(())
    })
    .unwrap();
    let payload = NotePayload {
        note_kind: kind.into(),
        yrs_state: theirs.to_vec(),
        body: "Theirs".into(),
        ..remote_note("note_x", None, None)
    };

    apply_note_payload(&db, &payload, "uid_x", "etag_2", None, true).unwrap();

    let (body, state, _, unsent) = content_of(&db, "note_x");
    let copies = db
        .with_conn(|c| {
            let mut stmt = c.prepare("SELECT body, yrs_state FROM notes WHERE id != 'note_x'")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap();
    ((body, state, unsent), copies)
}

/// A state that does not decode says nothing of what it holds, so no side
/// is taken to have more: nothing goes up over the server's revision for
/// it, and nothing readable or unsent is given up for it.
#[test]
fn a_state_that_does_not_decode_is_neither_sent_again_nor_merged() {
    let broken = b"not an update".to_vec();
    let other = b"no update either".to_vec();
    for kind in ["markdown", "freeform", "plugin.acme.board.doc"] {
        let mine = yrs_doc::init_with_markdown("Mine");
        let theirs = yrs_doc::init_with_markdown("Theirs");
        let row = |body: &str, state: &[u8], unsent| (body.to_string(), state.to_vec(), unsent);

        for unsent in [false, true] {
            // Without a state its body is all there is of it.
            for mine in [&mine, &Vec::new()] {
                assert_eq!(
                    pull_over(kind, mine, unsent, &broken),
                    (row("Mine", mine, unsent), vec![]),
                    "{kind}, unsent {unsent}: the server's does not decode"
                );
            }
        }
        for theirs in [&theirs, &other] {
            assert_eq!(
                pull_over(kind, &broken, false, theirs),
                (row("Theirs", theirs, false), vec![]),
                "{kind}: the state here does not decode"
            );
            assert_eq!(
                pull_over(kind, &broken, true, theirs),
                (
                    // The unsent name goes up, with the server's content.
                    row("Theirs", theirs, true),
                    vec![("Mine".into(), broken.clone())]
                ),
                "{kind}: an unsent state here does not decode"
            );
        }
        // Its own push coming back.
        assert_eq!(
            pull_over(kind, &broken, false, &broken).0 .1,
            broken,
            "{kind}"
        );
        assert!(
            !pull_over(kind, &broken, false, &[]).0 .2,
            "{kind}: sent over a revision without a state"
        );
    }
}

/// The same words kept twice as a copy, with a content that does not
/// decode: the copy keeps the bytes it has, until content that reads comes.
#[test]
fn a_copy_takes_in_nothing_that_does_not_decode() {
    let db = open_memory_for_tests();
    insert_synced_note(&db, b"");
    let kind = "plugin.acme.board.doc";
    let payload = NotePayload {
        note_kind: kind.into(),
        yrs_state: yrs_doc::init_with_markdown("Theirs"),
        body: "Theirs".into(),
        ..remote_note("note_x", None, None)
    };
    let copy_after = |state: &[u8], etag: &str| {
        db.with_conn(|c| {
            Ok(c.execute(
                "UPDATE notes SET note_kind = ?1, body = 'Mine', yrs_state = ?2, rev = rev + 1
                  WHERE id = 'note_x'",
                params![kind, state],
            )?)
        })
        .unwrap();
        apply_note_payload(&db, &payload, "uid_x", etag, None, true).unwrap();
        let copies: Vec<String> = note_ids(&db)
            .into_iter()
            .filter(|id| id != "note_x")
            .collect();
        assert_eq!(copies.len(), 1);
        body_state(&db, &copies[0])
    };

    let first = b"not an update";
    assert_eq!(copy_after(first, "etag_2").1, first);
    assert_eq!(copy_after(b"no update either", "etag_3").1, first);
    let mine = yrs_doc::init_with_markdown("Mine");
    let (body, state) = copy_after(&mine, "etag_4");
    assert_eq!(body, "Mine");
    assert!(yrs_doc::contains_state(&state, &mine), "still {state:?}");
}

fn history_of(db: &Db) -> Vec<(VersionAction, VersionOrigin)> {
    db.with_conn(|c| crate::history::list(c, "note_x"))
        .unwrap()
        .into_iter()
        .map(|v| (v.action, v.origin))
        .collect()
}

fn pull_with_history(db: &Db, state: &[u8], body: &str, etag: &str) {
    let mut payload = remote_note("note_x", None, None);
    payload.yrs_state = state.to_vec();
    payload.body = body.into();
    claim_pulled_note(db, &payload, "uid_x", etag, None, true).unwrap();
}

use crate::history::{VersionAction, VersionOrigin};

#[test]
fn a_pull_keeps_what_it_changed_in_history_as_remote() {
    let base = yrs_doc::editor_state_for_tests("Draft");
    let theirs = yrs_doc::append_editor_block_for_tests(&base, 502, "Theirs", None);
    let db = open_memory_for_tests();

    pull_with_history(&db, &base, "Draft", "etag_1");
    pull_with_history(&db, &base, "Draft", "etag_2");
    pull_with_history(&db, &theirs, "Draft\n\nTheirs", "etag_3");

    assert_eq!(
        history_of(&db),
        [
            (VersionAction::Edited, VersionOrigin::Remote),
            (VersionAction::Created, VersionOrigin::Remote),
        ]
    );
}

/// An edit saved here since the last version shares the next version with
/// what the pull brings, and that version is this device's to take.
#[test]
fn a_pull_over_an_edit_made_here_leaves_the_version_to_this_device() {
    let base = yrs_doc::editor_state_for_tests("Draft");
    let mine = yrs_doc::append_editor_block_for_tests(&base, 501, "Mine", None);
    let theirs = yrs_doc::append_editor_block_for_tests(&base, 502, "Theirs", None);
    let db = open_memory_for_tests();
    pull_with_history(&db, &base, "Draft", "etag_1");
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET body = 'Draft\n\nMine', yrs_state = ?1 WHERE id = 'note_x'",
            params![mine],
        )?;
        Ok(())
    })
    .unwrap();

    pull_with_history(&db, &theirs, "Draft\n\nTheirs", "etag_2");
    assert_eq!(
        history_of(&db),
        [(VersionAction::Created, VersionOrigin::Remote)]
    );
}

/// An edit kept in history here and not yet pushed: what the pull merges into
/// it is the other device's change, and it shows as one.
#[test]
fn a_pull_merged_into_an_unpushed_edit_shows_as_a_remote_version() {
    let base = yrs_doc::editor_state_for_tests("Draft");
    let mine = yrs_doc::append_editor_block_for_tests(&base, 501, "Mine", None);
    let theirs = yrs_doc::append_editor_block_for_tests(&base, 502, "Theirs", None);
    let db = open_memory_for_tests();
    pull_with_history(&db, &base, "Draft\n", "etag_1");
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET body = 'Draft\n\nMine\n', yrs_state = ?1, rev = rev + 1
              WHERE id = 'note_x'",
            params![mine],
        )?;
        crate::history::capture(c, "note_x", "markdown", "edited", None, "Draft\n\nMine\n")?;
        Ok(())
    })
    .unwrap();

    pull_with_history(&db, &theirs, "Draft\n\nTheirs\n", "etag_2");
    assert_eq!(
        history_of(&db),
        [
            (VersionAction::Edited, VersionOrigin::Remote),
            (VersionAction::Edited, VersionOrigin::Local),
            (VersionAction::Created, VersionOrigin::Remote),
        ]
    );
}

fn save_here(db: &Db, state: &[u8]) {
    let body = yrs_doc::markdown_body(state).unwrap();
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET body = ?1, yrs_state = ?2 WHERE id = 'note_x'",
            params![body, state],
        )?;
        Ok(())
    })
    .unwrap();
}

fn versions_of(db: &Db) -> Vec<(VersionOrigin, String)> {
    db.with_conn(|c| {
        crate::history::list(c, "note_x")?
            .into_iter()
            .map(|v| Ok((v.origin, crate::history::load(c, &v.id)?.body)))
            .collect()
    })
    .unwrap()
}

/// Another device restored an older version of the note. What was written
/// here since the last version stays in this device's history, also when it
/// was saved while the pull was under way.
#[test]
fn a_pull_that_removes_text_written_here_keeps_it_in_history() {
    let base = yrs_doc::editor_state_for_tests("Draft");
    let mine = yrs_doc::append_editor_block_for_tests(&base, 501, "Mine", None);
    let restored = yrs_doc::remove_editor_blocks_for_tests(&mine, 502, "Mine");
    for during in [false, true] {
        let db = open_memory_for_tests();
        pull_with_history(&db, &base, "Draft\n", "etag_1");
        if during {
            let mine = mine.clone();
            crate::db::cut_in::after(2, move |c| {
                let body = yrs_doc::markdown_body(&mine).unwrap();
                c.execute(
                    "UPDATE notes SET body = ?1, yrs_state = ?2 WHERE id = 'note_x'",
                    params![body, mine],
                )
                .unwrap();
            });
        } else {
            save_here(&db, &mine);
        }
        // The first version came with a pull of its own, long ago.
        db.with_conn(|c| Ok(c.execute("UPDATE note_versions SET created = 1", [])?))
            .unwrap();

        pull_with_history(&db, &restored, "Draft\n", "etag_2");
        assert_eq!(
            versions_of(&db),
            [
                (VersionOrigin::Remote, "Draft\n".into()),
                (VersionOrigin::Local, "Draft\n\nMine\n".into()),
                (VersionOrigin::Remote, "Draft\n".into()),
            ],
            "saved during the pull: {during}"
        );
    }
}

/// A save that lands while the pull fetches is this device's edit, not the
/// pull's.
#[test]
fn a_save_between_the_look_at_history_and_the_pull_is_no_remote_change() {
    let base = yrs_doc::editor_state_for_tests("Draft");
    let mine = yrs_doc::append_editor_block_for_tests(&base, 501, "Mine", None);
    let theirs = yrs_doc::append_editor_block_for_tests(&base, 502, "Theirs", None);
    let db = open_memory_for_tests();
    pull_with_history(&db, &base, "Draft", "etag_1");

    // After the two looks at the note and its history, before the pull's
    // own lock.
    crate::db::cut_in::after(2, move |c| {
        c.execute(
            "UPDATE notes SET body = 'Draft\n\nMine', yrs_state = ?1 WHERE id = 'note_x'",
            params![mine],
        )
        .unwrap();
    });
    pull_with_history(&db, &theirs, "Draft\n\nTheirs", "etag_2");

    assert_eq!(
        history_of(&db),
        [(VersionAction::Created, VersionOrigin::Remote)]
    );
}

/// A failed version can take the whole commit with it, as a full disk does.
#[test]
fn a_pulled_note_is_kept_when_its_history_cannot_be() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute_batch(
            "CREATE TRIGGER refuse_version BEFORE INSERT ON note_versions
             BEGIN SELECT RAISE(ROLLBACK, 'simulated full disk'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    let state = yrs_doc::editor_state_for_tests("Draft");
    pull_with_history(&db, &state, "Draft", "etag_1");

    assert_eq!(body_state(&db, "note_x").1, state);
    assert!(history_of(&db).is_empty());
}

#[test]
fn a_note_without_history_starts_it_here_before_a_pull_changes_it() {
    let base = yrs_doc::editor_state_for_tests("Draft");
    let theirs = yrs_doc::append_editor_block_for_tests(&base, 502, "Theirs", None);
    let db = open_memory_for_tests();
    insert_synced_note(&db, &base);

    pull_with_history(&db, &theirs, "Draft\n\nTheirs", "etag_2");
    assert_eq!(
        history_of(&db),
        [
            (VersionAction::Edited, VersionOrigin::Remote),
            (VersionAction::Created, VersionOrigin::Local),
        ]
    );
}

/// A plugin document's editor restores the source text it captured, so a
/// pulled version holds that text too.
#[test]
fn a_pulled_plugin_document_keeps_its_source_in_history() {
    let db = open_memory_for_tests();
    let mut payload = remote_note("note_x", None, None);
    payload.note_kind = "plugin.com.mindstream.typst.document".into();
    payload.body = "= Plan".into();
    claim_pulled_note(&db, &payload, "uid_x", "etag_1", None, true).unwrap();

    let version = db
        .with_conn(|c| {
            let id = crate::history::list(c, "note_x")?[0].id.clone();
            crate::history::load(c, &id)
        })
        .unwrap();
    assert_eq!(version.body, "= Plan");
}

/// A note's content, version and whether it has changes to push.
fn content_of(db: &Db, id: &str) -> (String, Vec<u8>, Option<i64>, bool) {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT body, COALESCE(yrs_state, X''), payload_schema, rev > pushed_rev
               FROM notes WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?)
    })
    .unwrap()
}

/// The notes besides `note_x`: title, body, version.
fn copies(db: &Db) -> Vec<(String, String, Option<i64>)> {
    db.with_conn(|c| {
        let mut stmt =
            c.prepare("SELECT title, body, payload_schema FROM notes WHERE id != 'note_x'")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

/// `note_x` as a newer app converted it: another version, other content.
fn converted() -> NotePayload {
    NotePayload {
        title: "Plan".into(),
        payload_schema: Some(4),
        yrs_state: vec![1, 2, 3],
        body: "Converted line".into(),
        ..remote_note("note_x", None, None)
    }
}

/// An offline edit here meets a revision of another version: the revision
/// is taken whole, and the edit is kept as a conflict copy, of its own
/// version.
#[test]
fn an_unsent_edit_meeting_another_version_is_kept_as_a_copy() {
    let db = open_memory_for_tests();
    insert_synced_note(&db, &yrs_doc::init_with_markdown("Draft"));
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE notes SET body = 'Draft offline-edit', yrs_state = ?1 WHERE id = 'note_x'",
            params![yrs_doc::init_with_markdown("Draft offline-edit")],
        )?)
    })
    .unwrap();

    apply_note_payload(&db, &converted(), "uid_x", "etag_2", None, true).unwrap();

    let (body, state, version, _) = content_of(&db, "note_x");
    assert_eq!(
        (body.as_str(), state, version),
        ("Converted line", vec![1, 2, 3], Some(4))
    );
    let copies = copies(&db);
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert!(copies[0].0.starts_with("Plan (conflict"), "{copies:?}");
    assert_eq!(
        (copies[0].1.as_str(), copies[0].2),
        ("Draft offline-edit", None)
    );
}

#[test]
fn a_note_with_nothing_unsent_takes_another_version_whole() {
    let db = open_memory_for_tests();
    insert_synced_note(&db, &yrs_doc::init_with_markdown("Draft"));

    apply_note_payload(&db, &converted(), "uid_x", "etag_2", None, true).unwrap();

    assert_eq!(
        content_of(&db, "note_x"),
        ("Converted line".into(), vec![1, 2, 3], Some(4), false)
    );
    assert!(copies(&db).is_empty());
}

/// The other way, from a newer version back to this app's: nothing here can
/// have edited the content, but rows keep no base to compare with, so an
/// unsent rename makes a copy too. It keeps its version and stays read-only.
#[test]
fn a_revision_back_to_a_known_version_is_taken_whole() {
    let db = open_memory_for_tests();
    insert_synced_note(&db, &[9, 9]);
    db.with_conn(|c| {
        mindstream_storage_core::note_schema::write_pulled(c, ["note_x"], || {
            Ok(c.execute(
                "UPDATE notes SET payload_schema = 4, pushed_rev = rev WHERE id = 'note_x'",
                [],
            )?)
        })?;
        Ok(c.execute("UPDATE notes SET title = 'Renamed' WHERE id = 'note_x'", [])?)
    })
    .unwrap();
    let back = NotePayload {
        title: "Plan".into(),
        yrs_state: yrs_doc::init_with_markdown("Back"),
        body: "Back".into(),
        ..remote_note("note_x", None, None)
    };

    apply_note_payload(&db, &back, "uid_x", "etag_2", None, true).unwrap();

    let (body, state, version, unsent) = content_of(&db, "note_x");
    assert_eq!(
        (body.as_str(), state, version, unsent),
        ("Back", back.yrs_state.clone(), None, true)
    );
    let copies = copies(&db);
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert_eq!((copies[0].1.as_str(), copies[0].2), ("Draft", Some(4)));
}

/// An emptied note is an edit too: across versions it is kept as a copy.
#[test]
fn a_note_emptied_here_meeting_another_version_is_kept_as_a_copy() {
    // In the editor, and as a body alone in a note no editor opened.
    for state in [Some(yrs_doc::init_with_markdown("")), None] {
        let db = open_memory_for_tests();
        insert_synced_note(&db, &yrs_doc::init_with_markdown("Draft"));
        db.with_conn(|c| {
            Ok(c.execute(
                "UPDATE notes SET body = '', yrs_state = ?1 WHERE id = 'note_x'",
                params![state],
            )?)
        })
        .unwrap();

        apply_note_payload(&db, &converted(), "uid_x", "etag_2", None, true).unwrap();

        let copies = copies(&db);
        assert_eq!(copies.len(), 1, "{copies:?}");
        assert_eq!((copies[0].1.as_str(), copies[0].2), ("", None));
    }
}

/// A plugin document with nothing to push takes a revision of another
/// version whole, although the two states share no history.
#[test]
fn a_plugin_document_with_nothing_unsent_takes_another_version_without_a_copy() {
    let db = open_memory_for_tests();
    let id = create_note_of_kind(&db, "plugin.acme.board.doc");
    db.with_conn(|c| {
        mindstream_storage_core::sync_items::live_for_tests(c, "notes", &id, "uid_x", "etag_1");
        mindstream_storage_core::note_schema::write_pulled(c, [id.as_str()], || {
            Ok(c.execute(
                "UPDATE notes SET yrs_state = X'0909', payload_schema = 4, pushed_rev = rev
                  WHERE id = ?1",
                params![id],
            )?)
        })
    })
    .unwrap();
    let back = NotePayload {
        note_kind: "plugin.acme.board.doc".into(),
        yrs_state: yrs_doc::init_with_markdown("back"),
        body: "back".into(),
        ..remote_note(&id, None, None)
    };

    apply_note_payload(&db, &back, "uid_x", "etag_2", None, true).unwrap();

    assert_eq!(note_ids(&db), vec![id.clone()]);
    assert_eq!(body_state(&db, &id).0, "back");
}

/// A board, its cards in an array as the board editor stores them.
fn board(cards: &[&str]) -> Vec<u8> {
    use yrs::{Array, Doc, MapPrelim, ReadTxn, StateVector, Transact};
    let doc = Doc::with_client_id(cards.len() as u64 + 10);
    let array = doc.get_or_insert_array("kanban:cards");
    let mut txn = doc.transact_mut();
    for id in cards {
        array.push_back(&mut txn, MapPrelim::from([("id", *id)]));
    }
    txn.encode_state_as_update_v1(&StateVector::default())
}

/// A board of the version before and a converted one hold each other's
/// content: they merge, whichever side has which, and the result is of the
/// later version and goes up when the server's is not.
#[test]
fn a_board_and_its_converted_version_merge_without_a_copy() {
    let (ours, theirs) = (board(&["a"]), board(&["b", "c"]));
    let both = yrs_doc::merge_remote(&ours, &theirs);
    for (here, there, unsent, theirs) in [
        (None, Some(3), true, &theirs),
        (Some(3), None, true, &theirs),
        (Some(2), Some(3), true, &theirs),
        (None, Some(3), false, &theirs),
        (Some(3), None, false, &both),
    ] {
        let db = open_memory_for_tests();
        insert_synced_note(&db, &ours);
        db.with_conn(|c| {
            mindstream_storage_core::note_schema::write_pulled(c, ["note_x"], || {
                Ok(c.execute(
                    "UPDATE notes SET note_kind = 'kanban', payload_schema = ?1 WHERE id = 'note_x'",
                    params![here],
                )?)
            })?;
            let sent = "UPDATE notes SET pushed_rev = rev - ?1 WHERE id = 'note_x'";
            Ok(c.execute(sent, params![i64::from(unsent)])?)
        })
        .unwrap();
        let payload = NotePayload {
            note_kind: "kanban".into(),
            payload_schema: there,
            yrs_state: theirs.clone(),
            ..remote_note("note_x", None, None)
        };

        apply_note_payload(&db, &payload, "uid_x", "etag_2", None, true).unwrap();

        let (_, state, version, unsent) = content_of(&db, "note_x");
        for part in [&ours, theirs] {
            assert!(yrs_doc::contains_state(&state, part), "{here:?} {there:?}");
        }
        assert_eq!((version, unsent), (Some(3), true), "{here:?} {there:?}");
        assert!(copies(&db).is_empty());
    }
}

/// Where this account can only read, the server's board is taken whole, and
/// its version with it.
#[test]
fn a_read_only_board_takes_the_pulled_version() {
    let db = open_memory_for_tests();
    insert_synced_note(&db, &board(&["a"]));
    db.with_conn(|c| {
        mindstream_storage_core::note_schema::write_pulled(c, ["note_x"], || {
            Ok(c.execute(
                "UPDATE notes SET note_kind = 'kanban', payload_schema = 3 WHERE id = 'note_x'",
                [],
            )?)
        })
    })
    .unwrap();
    let payload = NotePayload {
        note_kind: "kanban".into(),
        yrs_state: board(&["b", "c"]),
        ..remote_note("note_x", None, None)
    };

    apply_note_payload(&db, &payload, "uid_x", "etag_2", None, false).unwrap();

    let (_, state, version, _) = content_of(&db, "note_x");
    assert_eq!((state, version), (payload.yrs_state.clone(), None));
}

/// Two devices keep a copy of the same board, one of them after it was
/// converted: one copy, of the later version, with what both had.
#[test]
fn copies_of_a_board_and_its_converted_version_are_one() {
    for (first, second) in [(None, Some(3)), (Some(3), None)] {
        let db = open_memory_for_tests();
        let (one, two) = (board(&["a"]), board(&["b", "c"]));
        insert_synced_note(&db, &one);
        let keep = |version: Option<i64>, state: &[u8]| {
            db.with_conn(|c| {
                mindstream_storage_core::note_schema::write_pulled(c, ["note_x"], || {
                    Ok(c.execute(
                        "UPDATE notes SET note_kind = 'kanban', yrs_state = ?1, payload_schema = ?2
                          WHERE id = 'note_x'",
                        params![state, version],
                    )?)
                })?;
                crate::sync::claim::keep_copy(
                    c,
                    "note_x",
                    crate::sync::claim::CopyPlace::Beside {
                        parent: None,
                        scope: None,
                    },
                )
            })
            .unwrap()
        };
        let copy = keep(first, &one);
        assert_eq!(keep(second, &two), copy);

        let (_, state, version, _) = content_of(&db, &copy);
        assert_eq!(version, Some(3));
        for part in [&one, &two] {
            assert!(yrs_doc::contains_state(&state, part));
        }
    }
}
