//! A device whose rendered body lags its CRDT must not roll other devices
//! back, and must not get an image deleted that the CRDT still shows.
//!
//! Regression for a note that lost a GIF after a server switch: logging into
//! the new server dirtied every row on both devices, the second device to
//! sync kept its weeks-old rendered body over the merged state, every other
//! device took that body, and the attachment sweep on the second device
//! freed the GIF because the stale body no longer linked it.

use super::fixtures::*;
use super::*;

const GIF: &str = "asset_9f1f2e3d-0000-4000-8000-00000000c0de";

fn gif_link() -> String {
    format!("asset:mindstream/{GIF}")
}

/// The note as the desktop wrote it: the shared draft plus a paragraph and
/// the GIF, both added after the phone last saw the note.
fn desktop_state(base: &[u8]) -> Vec<u8> {
    yrs_doc::append_editor_block_for_tests(base, 101, "For the year and a bit", Some(&gif_link()))
}

fn insert_note(
    conn: &Connection,
    id: &str,
    body: &str,
    state: &[u8],
    uid: Option<&str>,
    dirty: i64,
) {
    conn.execute(
        "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 trashed_at, yrs_state, pushed_rev, note_kind)
             VALUES (?1, NULL, 'Happy Burpday', ?2, 0, 1, 1, NULL, ?3, 1 - ?4, 'markdown')",
        params![id, body, state, dirty],
    )
    .unwrap();
    if let Some(uid) = uid {
        mindstream_storage_core::sync_items::live_for_tests(conn, "notes", id, uid, "etag");
    }
}

fn body_and_dirty(db: &Db, id: &str) -> (String, i64) {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT body, (rev > pushed_rev) FROM notes WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    })
    .unwrap()
}

/// What a device would upload for `id`: its row as a payload.
fn payload_from(db: &Db, id: &str) -> NotePayload {
    let (body, state): (String, Vec<u8>) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT body, yrs_state FROM notes WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    let mut payload = remote_note(id, None, None);
    payload.title = "Happy Burpday".into();
    payload.body = body;
    payload.yrs_state = state;
    payload
}

#[test]
fn second_device_on_a_new_server_does_not_roll_the_body_back() {
    let base = yrs_doc::editor_state_for_tests("Heyo Ichi");
    let desktop_body = format!(
        "Heyo Ichi\n\nFor the year and a bit\n\n![1.00]({})\n",
        gif_link()
    );

    // Desktop logged in first: its rows went up and are clean again.
    let desktop = open_memory_for_tests();
    desktop
        .with_conn(|c| {
            insert_note(
                c,
                "note_ichi",
                &desktop_body,
                &desktop_state(&base),
                Some("uid_new"),
                0,
            );
            Ok(())
        })
        .unwrap();

    // The phone last rendered the note before the GIF went in, and logging
    // into the new server dirtied the row and dropped its uid.
    let phone = open_memory_for_tests();
    phone
        .with_conn(|c| {
            insert_note(c, "note_ichi", "Heyo Ichi\n", &base, None, 1);
            Ok(())
        })
        .unwrap();

    // The phone pulls before it pushes.
    apply_note_payload(
        &phone,
        &payload_from(&desktop, "note_ichi"),
        "uid_new",
        "etag_1",
        None,
        true,
    )
    .unwrap();
    let (phone_body, phone_dirty) = body_and_dirty(&phone, "note_ichi");
    assert_eq!(
        phone_body, desktop_body,
        "the phone had nothing to add, so the desktop's rendering is the merged one"
    );
    assert_eq!(phone_dirty, 1, "the reset still owes the server an upload");

    // The phone's upload comes back to the desktop.
    apply_note_payload(
        &desktop,
        &payload_from(&phone, "note_ichi"),
        "uid_new",
        "etag_2",
        None,
        true,
    )
    .unwrap();
    let (desktop_after, _) = body_and_dirty(&desktop, "note_ichi");
    assert_eq!(
        desktop_after, desktop_body,
        "the desktop keeps its newer text"
    );
    assert!(desktop_after.contains(GIF));
}

#[test]
fn a_dirty_row_with_its_own_edits_keeps_its_rendering() {
    let base = yrs_doc::editor_state_for_tests("Heyo Ichi");
    let phone_state =
        yrs_doc::append_editor_block_for_tests(&base, 202, "typed on the phone", None);

    let phone = open_memory_for_tests();
    phone
        .with_conn(|c| {
            insert_note(
                c,
                "note_ichi",
                "Heyo Ichi\n\ntyped on the phone\n",
                &phone_state,
                Some("uid"),
                1,
            );
            Ok(())
        })
        .unwrap();

    let mut remote = remote_note("note_ichi", None, None);
    remote.body = "Heyo Ichi\n".into();
    remote.yrs_state = base;
    apply_note_payload(&phone, &remote, "uid", "etag_2", None, true).unwrap();

    let (body, dirty) = body_and_dirty(&phone, "note_ichi");
    assert_eq!(
        body, "Heyo Ichi\n\ntyped on the phone\n",
        "the unpushed edit must still go up"
    );
    assert_eq!(dirty, 1);
}

#[test]
fn edits_from_both_devices_are_both_in_the_body_after_the_pull() {
    let base = yrs_doc::editor_state_for_tests("Heyo Ichi");
    let phone_state =
        yrs_doc::append_editor_block_for_tests(&base, 202, "typed on the phone", None);
    let phone = open_memory_for_tests();
    phone
        .with_conn(|c| {
            insert_note(
                c,
                "note_ichi",
                "Heyo Ichi\n\ntyped on the phone\n",
                &phone_state,
                Some("uid"),
                1,
            );
            Ok(())
        })
        .unwrap();

    let mut remote = remote_note("note_ichi", None, None);
    remote.body = format!(
        "Heyo Ichi\n\nFor the year and a bit\n\n![1.00]({})\n",
        gif_link()
    );
    remote.yrs_state = desktop_state(&base);
    apply_note_payload(&phone, &remote, "uid", "etag_2", None, true).unwrap();

    let (body, dirty) = body_and_dirty(&phone, "note_ichi");
    for text in ["typed on the phone", "For the year and a bit", GIF] {
        assert!(body.contains(text), "{text} missing from {body}");
    }
    assert_eq!(dirty, 1, "the merged note still goes up");
}

#[test]
fn a_stale_body_pushed_with_a_merged_state_is_rendered_again() {
    // An older app merged both edits but could only send its own rendering.
    let base = yrs_doc::editor_state_for_tests("Heyo Ichi");
    let merged = yrs_doc::append_editor_block_for_tests(
        &desktop_state(&base),
        202,
        "typed on the phone",
        None,
    );
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        insert_note(c, "note_ichi", "Heyo Ichi\n", &base, Some("uid"), 0);
        Ok(())
    })
    .unwrap();

    let mut remote = remote_note("note_ichi", None, None);
    remote.body = "Heyo Ichi\n\ntyped on the phone\n".into();
    remote.yrs_state = merged;
    apply_note_payload(&db, &remote, "uid", "etag_2", None, true).unwrap();

    let (body, _) = body_and_dirty(&db, "note_ichi");
    assert!(body.contains("For the year and a bit"), "{body}");
}

const FULL_BODY: &str = "Heyo Ichi\n\nFor the year and a bit\n";
const STALE_BODY: &str = "Heyo Ichi\n";

/// Both sides hold the same CRDT, rendered once in full and once stale: a
/// device pushed the merged state with a body it could not render.
fn same_state_note(
    db: &Db,
    local_body: &str,
    local_modified: &str,
    remote_body: &str,
) -> NotePayload {
    let state = desktop_state(&yrs_doc::editor_state_for_tests("Heyo Ichi"));
    db.with_conn(|c| {
        insert_note(c, "note_ichi", local_body, &state, Some("uid"), 0);
        c.execute(
            "UPDATE notes SET modified = ?1 WHERE id = 'note_ichi'",
            params![at(local_modified)],
        )?;
        c.execute(
            "UPDATE notes SET pushed_rev = rev WHERE id = 'note_ichi'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let mut remote = remote_note("note_ichi", None, None);
    remote.body = remote_body.into();
    remote.yrs_state = state;
    remote.modified = at("2026-05-02T12:00:00Z");
    remote
}

#[test]
fn a_body_that_lags_the_shared_state_is_rendered_again_on_either_side() {
    for (local, remote) in [(FULL_BODY, STALE_BODY), (STALE_BODY, FULL_BODY)] {
        let db = open_memory_for_tests();
        let payload = same_state_note(&db, local, "2026-04-01T08:00:00+00:00", remote);
        apply_note_payload(&db, &payload, "uid", "etag_2", None, true).unwrap();

        let (body, dirty) = body_and_dirty(&db, "note_ichi");
        assert_eq!(
            Some(body.clone()),
            yrs_doc::markdown_body(&payload.yrs_state)
        );
        assert_eq!(dirty, 0, "a rendering alone sends nothing");
        assert!(
            body.contains("For the year and a bit") && body.contains(GIF),
            "{body}"
        );
    }
}

fn insert_asset(conn: &Connection, scope: Option<&str>) {
    conn.execute(
        "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                 pushed_rev, space_id, content_hash)
             VALUES (?1, 'note_ichi', 'image/gif', X'474946', 3, 1, 1, 1, ?2, 'hash_' || ?1)",
        params![GIF, spaces::for_tests(conn, scope)],
    )
    .unwrap();
    mindstream_storage_core::sync_items::live_for_tests(conn, "assets", GIF, "uid_gif", "etag_gif");
}

fn asset_row(db: &Db) -> Option<(Option<String>, i64)> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT (SELECT uid FROM sync_items WHERE kind = 'asset' AND row_id = assets.id AND state = 'live'), (rev > pushed_rev) FROM assets WHERE id = ?1",
            params![GIF],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
    })
    .unwrap()
}

#[test]
fn a_remote_asset_delete_keeps_an_image_a_note_here_still_shows() {
    let base = yrs_doc::editor_state_for_tests("Heyo Ichi");
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        // The body is the stale rendering; only the CRDT holds the GIF.
        insert_note(
            c,
            "note_ichi",
            "Heyo Ichi\n",
            &desktop_state(&base),
            Some("uid_note"),
            0,
        );
        insert_asset(c, None);
        Ok(())
    })
    .unwrap();

    db.with_conn(|c| apply_remote_delete(c, "assets", "uid_gif", None, &Fate::for_good()))
        .unwrap();

    assert_eq!(
        asset_row(&db),
        Some((None, 1)),
        "kept, detached from the deleted item and queued for re-upload"
    );
}

#[test]
fn a_kept_asset_whose_owner_was_deleted_is_uploaded_again() {
    let base = yrs_doc::editor_state_for_tests("Heyo Ichi");
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        // The note that uploaded the GIF, and another one that also shows it.
        insert_note(c, "note_ichi", "", &base, Some("uid_note"), 0);
        insert_note(
            c,
            "note_ni",
            &format!("![]({})", gif_link()),
            &base,
            Some("uid_ni"),
            0,
        );
        insert_asset(c, None);
        Ok(())
    })
    .unwrap();

    // Another device deleted the first note, then the GIF.
    db.with_conn(|c| apply_remote_delete(c, "notes", "uid_note", None, &Fate::for_good()))
        .unwrap();
    db.with_conn(|c| apply_remote_delete(c, "assets", "uid_gif", None, &Fate::for_good()))
        .unwrap();

    let owner: Option<String> = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT owning_note_id FROM assets WHERE id = ?1",
                params![GIF],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(owner.as_deref(), Some("note_ni"));
    let dirty = load_unpushed_assets(&db, None).unwrap();
    assert_eq!(
        dirty.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        [GIF],
        "the push picks it up again"
    );
}

#[test]
fn a_remote_asset_delete_removes_an_image_no_note_shows_any_more() {
    let base = yrs_doc::editor_state_for_tests("Heyo Ichi");
    let removed = yrs_doc::remove_editor_blocks_for_tests(&desktop_state(&base), 303, &gif_link());
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        insert_note(c, "note_ichi", "Heyo Ichi\n", &removed, Some("uid_note"), 0);
        // An old version in this device's history still shows the image.
        // History is local, so it does not veto a delete.
        c.execute(
            "INSERT INTO note_versions(id, note_id, created, note_kind, body, size)
             VALUES ('ver_1', 'note_ichi', 1, 'markdown', ?1, 1)",
            params![
                mindstream_storage_core::history::compress(&format!("![]({})", gif_link()))
                    .unwrap()
            ],
        )?;
        insert_asset(c, None);
        Ok(())
    })
    .unwrap();

    db.with_conn(|c| apply_remote_delete(c, "assets", "uid_gif", None, &Fate::for_good()))
        .unwrap();

    assert_eq!(asset_row(&db), None, "a removed image is deleted as before");
}

#[test]
fn a_reference_from_another_space_does_not_keep_an_asset() {
    let base = yrs_doc::editor_state_for_tests("Heyo Ichi");
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "share_a")?;
        Ok(())
    })
    .unwrap();
    db.with_conn(|c| {
        insert_note(
            c,
            "note_ichi",
            "",
            &desktop_state(&base),
            Some("uid_note"),
            0,
        );
        c.execute(
            "UPDATE notes SET space_id = 'share_a' WHERE id = 'note_ichi'",
            [],
        )?;
        insert_asset(c, None);
        Ok(())
    })
    .unwrap();

    db.with_conn(|c| apply_remote_delete(c, "assets", "uid_gif", None, &Fate::for_good()))
        .unwrap();

    assert_eq!(asset_row(&db), None);
}

#[test]
fn a_kept_asset_belongs_to_the_note_that_shows_it() {
    let base = yrs_doc::editor_state_for_tests("Heyo Ichi");
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        // The note that uploaded the GIF no longer shows it. Another one does.
        insert_note(c, "note_ichi", "", &base, Some("uid_note"), 0);
        insert_note(
            c,
            "note_ni",
            &format!("![]({})", gif_link()),
            &base,
            Some("uid_ni"),
            0,
        );
        insert_asset(c, None);
        Ok(())
    })
    .unwrap();

    // Another device swept the GIF, judging from the first note alone. An
    // asset waiting to go up is kept for that alone, and changes hands too.
    for dirty in [0, 1] {
        db.with_conn(|c| {
            let gif: String = c.query_row("SELECT id FROM assets", [], |r| r.get(0))?;
            mindstream_storage_core::sync_items::live_for_tests(c, "assets", &gif, "uid_gif", "etag");
            c.execute(
                "UPDATE assets SET owning_note_id = 'note_ichi', rev = rev + 1, pushed_rev = rev + 1 - ?1",
                params![dirty],
            )?;
            apply_remote_delete(c, "assets", "uid_gif", None, &Fate::for_good())
        })
        .unwrap();
        assert_eq!(owner_of_gif(&db).as_deref(), Some("note_ni"), "{dirty}");
    }
}

fn owner_of_gif(db: &Db) -> Option<String> {
    let owner: Option<String> = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT owning_note_id FROM assets WHERE id = ?1",
                params![GIF],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    owner
}

/// Each delete asks whether a note still shows the attachment, which means
/// reading every note.
#[test]
fn deletes_of_many_attachments_read_the_notes_once() {
    let db = open_memory_for_tests();
    let mut conn = db.lock();
    for i in 0..4 {
        conn.execute(
            "INSERT INTO assets (id, mime_type, bytes, size, created, modified, pushed_rev,
                                 content_hash)
             VALUES ('asset_' || ?1, 'image/png', x'01', 1, 1, 1, 1, 'h')",
            params![i],
        )
        .unwrap();
        let (id, uid) = (format!("asset_{i}"), format!("uid_{i}"));
        sync_items::live_for_tests(&conn, "assets", &id, &uid, "e");
    }
    let shown = yrs_doc::init_with_markdown("![](asset:mindstream/asset_2)");
    insert_note(&conn, "shows", "", &shown, Some("uid_note"), 0);

    let ran = mindstream_storage_core::db::statements_of(&mut conn, |conn| {
        let mut deletes = AssetDeletes::default();
        deletes.uids = (0..4).map(|i| format!("uid_{i}")).collect();
        for uid in deletes.uids.clone() {
            delete_asset(conn, &uid, None, &mut deletes).unwrap();
        }
    });

    let reads = ran
        .iter()
        .filter(|sql| sql.contains("yrs_state FROM notes") && sql.contains("WHERE space_id"));
    assert_eq!(reads.count(), 1);
    let left: Vec<String> = conn
        .prepare("SELECT id FROM assets")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(left, ["asset_2"]);
}

/// A queued delete of an attachment is what tells that a note coming back
/// from the trash may miss one (`restored::let_go`).
#[test]
fn a_note_that_comes_back_still_has_its_space_read_again() {
    let db = open_memory_for_tests();
    let conn = db.lock();
    conn.execute_batch(
        "INSERT INTO sync_items (space_id, uid, kind, state, row_id, from_trash)
         VALUES ('vault', 'uid_note', 'note', 'retiring', 'n', 1),
                ('vault', 'uid_asset', 'asset', 'retiring', 'a', 0);",
    )
    .unwrap();

    delete_asset(&conn, "uid_asset", None, &mut AssetDeletes::default()).unwrap();
    mindstream_storage_core::restored::let_go(&conn, "n").unwrap();

    let again: i64 = conn
        .query_row(
            "SELECT read_again FROM spaces WHERE id = 'vault'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(again, 1);
}
