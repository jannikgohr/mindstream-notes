//! Reference bookkeeping while pulled notes and assets arrive independently.

use super::fixtures::*;
use super::*;

fn remote_asset(id: &str, owner: &str, bytes: &[u8]) -> AssetPayload {
    AssetPayload {
        id: id.into(),
        owning_note_id: owner.into(),
        mime_type: "image/png".into(),
        bytes: bytes.to_vec(),
        size: bytes.len() as i64,
        created: at("2026-05-01T12:00:00Z"),
        modified: at("2026-05-02T12:00:00Z"),
        unknown: Default::default(),
    }
}

fn note_with_asset(id: &str, asset_id: &str) -> NotePayload {
    let mut note = remote_note(id, None, None);
    note.body = format!("![shared](asset:mindstream/{asset_id})");
    note
}

fn assert_shared_asset_survives_owner_purge(db: &Db, asset_id: &str) {
    db.with_conn(|conn| {
        let refs: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT note_id FROM asset_refs WHERE asset_id = ?1 ORDER BY note_id")?;
            let rows = stmt.query_map(params![asset_id], |row| row.get(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        assert_eq!(refs, vec!["note_other", "note_owner"]);

        crate::assets::release_note_assets(conn, "note_owner")?;
        conn.execute("DELETE FROM notes WHERE id = 'note_owner'", [])?;

        let survivor: (i64, Option<String>, i64) = conn.query_row(
            "SELECT COUNT(*), MAX(owning_note_id),
                    (SELECT COUNT(*) FROM asset_refs
                     WHERE asset_id = ?1 AND note_id = 'note_other')
             FROM assets WHERE id = ?1",
            params![asset_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        assert_eq!(survivor, (1, Some("note_other".into()), 1));
        Ok(())
    })
    .unwrap();
}

#[test]
fn pulled_asset_registers_all_notes_that_arrived_first() {
    let db = open_memory_for_tests();
    let asset_id = "asset_shared";
    for note_id in ["note_owner", "note_other"] {
        apply_note_payload(
            &db,
            &note_with_asset(note_id, asset_id),
            &format!("uid_{note_id}"),
            "etag_note",
            None,
            true,
        )
        .unwrap();
    }

    let payload = remote_asset(asset_id, "note_owner", &[1, 2, 3]);
    assert!(matches!(
        apply_asset_payload(&db, &payload, "uid_asset", "etag_asset", None).unwrap(),
        ApplyAssetOutcome::Applied(id) if id == asset_id
    ));

    assert_shared_asset_survives_owner_purge(&db, asset_id);
}

#[test]
fn pulled_note_registers_asset_that_arrived_first_and_asset_hash_tracks_bytes() {
    let db = open_memory_for_tests();
    let asset_id = "asset_shared_reverse";
    apply_note_payload(
        &db,
        &note_with_asset("note_owner", asset_id),
        "uid_owner",
        "etag_note",
        None,
        true,
    )
    .unwrap();

    let initial = remote_asset(asset_id, "note_owner", &[4, 5, 6]);
    apply_asset_payload(&db, &initial, "uid_asset", "etag_one", None).unwrap();

    apply_note_payload(
        &db,
        &note_with_asset("note_other", asset_id),
        "uid_other",
        "etag_note",
        None,
        true,
    )
    .unwrap();

    let replacement = remote_asset(asset_id, "note_owner", &[7, 8, 9]);
    apply_asset_payload(&db, &replacement, "uid_asset", "etag_two", None).unwrap();
    let stored_hash: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT content_hash FROM assets WHERE id = ?1",
                params![asset_id],
                |row| row.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(stored_hash, crate::assets::content_hash(&[7, 8, 9]));

    assert_shared_asset_survives_owner_purge(&db, asset_id);
}

/// The spaces that have the attachment `pic`, and how many notes still wait
/// for one.
fn pictures(db: &Db) -> (Vec<String>, i64) {
    db.with_conn(|c| {
        let mut stmt = c.prepare("SELECT space_id FROM assets WHERE id = 'pic' ORDER BY 1")?;
        let spaces = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let waiting = c.query_row("SELECT COUNT(*) FROM awaited_assets", [], |r| r.get(0))?;
        Ok((spaces, waiting))
    })
    .unwrap()
}

fn picture_arrives(db: &Db, owner: &str, scope: Option<&str>) {
    let picture = remote_asset("pic", owner, &[1, 2, 3]);
    apply_asset_payload(db, &picture, "u-pic", "e", scope).unwrap();
}

/// The shares `from` and `to`, each with its top folder, and in `from` the
/// template that shows `pic`, which has not arrived.
fn template_without_its_picture() -> Db {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        for (share, role) in [("from", "read_only"), ("to", "read_write")] {
            spaces::share_for_tests(c, share, Some(role), Some("ada"), false)?;
            c.execute(
                "INSERT INTO collections (id, name, created, modified, pushed_rev, space_id, anchor)
                 VALUES (?1 || '-top', ?1, 1, 1, 1, ?1, 1)",
                [share],
            )?;
        }
        Ok(())
    })
    .unwrap();
    let mut template = note_with_asset("template", "pic");
    template.parent_folder_id = Some("from-top".into());
    apply_note_payload(&db, &template, "u-template", "e", Some("from"), false).unwrap();
    db
}

fn make_from_template(db: &Db, folder: Option<&str>) -> String {
    let input = serde_json::from_value(serde_json::json!({
        "title": "Made",
        "body": "![](asset:mindstream/pic)",
        "parent_collection_id": folder,
    }))
    .unwrap();
    db.with_conn(|c| mindstream_storage_core::notes::create_from(c, input, "template"))
        .unwrap()
        .summary
        .id
}

#[test]
fn a_note_made_from_a_template_gets_the_picture_that_arrives_after_it() {
    for (folder, space) in [(None, "vault"), (Some("to-top"), "to")] {
        let db = template_without_its_picture();
        let made = make_from_template(&db, folder);
        assert_eq!(pictures(&db), (vec![], 1));

        picture_arrives(&db, "template", Some("from"));
        assert_eq!(pictures(&db), (vec!["from".into(), space.into()], 0));
        let shown = db
            .with_conn(|c| mindstream_storage_core::assets::load_for_note(c, &made, "pic"))
            .unwrap();
        assert_eq!(shown.bytes, [1, 2, 3]);
    }
}

fn insert_from_template(db: &Db, id: &str, folder: Option<&str>, text: &str) {
    let space = folder.map_or("vault", |_| "to");
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, title, body, created, modified, parent_collection_id, space_id)
             VALUES (?1, ?1, '', 1, 1, ?2, ?3)",
            rusqlite::params![id, folder, space],
        )?;
        let waits =
            mindstream_storage_core::sharing::bring_inserted_assets(c, id, "template", text)?;
        assert_eq!(
            waits,
            c.query_row("SELECT EXISTS(SELECT 1 FROM awaited_assets)", [], |r| r
                .get::<_, bool>(0))?
        );
        c.execute("UPDATE notes SET body = ?2 WHERE id = ?1", [id, text])?;
        Ok(())
    })
    .unwrap();
}

/// Text of the template that goes into a note of another space brings its
/// picture along, whether that is here already or has yet to arrive.
#[test]
fn text_inserted_from_a_template_brings_the_picture_it_shows() {
    let text = "Hi ![](asset:mindstream/pic)";
    for (folder, space) in [(None, "vault"), (Some("to-top"), "to")] {
        for late in [false, true] {
            let db = template_without_its_picture();
            if !late {
                picture_arrives(&db, "template", Some("from"));
            }
            insert_from_template(&db, "open", folder, text);
            if late {
                assert_eq!(pictures(&db), (vec![], 1));
                picture_arrives(&db, "template", Some("from"));
            }
            assert_eq!(pictures(&db), (vec!["from".into(), space.into()], 0));
            let shown = db
                .with_conn(|c| mindstream_storage_core::assets::load_for_note(c, "open", "pic"))
                .unwrap();
            assert_eq!(shown.bytes, [1, 2, 3]);
        }
    }
}

/// It arrives after the insert and before the note is saved: nothing there
/// shows it yet. The palette asks once more when the note is saved.
#[test]
fn a_picture_that_arrives_before_the_inserted_text_is_saved_comes_when_asked_again() {
    use mindstream_storage_core::sharing::bring_inserted_assets;
    let text = "![](asset:mindstream/pic)";
    let db = template_without_its_picture();
    insert_from_template(&db, "open", None, text);
    db.with_conn(|c| Ok(c.execute("UPDATE notes SET body = '' WHERE id = 'open'", [])?))
        .unwrap();
    picture_arrives(&db, "template", Some("from"));
    assert_eq!(pictures(&db), (vec!["from".into()], 0));

    db.with_conn(|c| {
        c.execute("UPDATE notes SET body = ?1 WHERE id = 'open'", [text])?;
        assert!(!bring_inserted_assets(c, "open", "template", text)?);
        Ok(())
    })
    .unwrap();
    assert_eq!(pictures(&db), (vec!["from".into(), "vault".into()], 0));
}

/// The text can name more than the template shows, when a placeholder put it
/// there, and less, when the template's document holds more than was rendered.
#[test]
fn inserted_text_brings_only_what_both_it_and_the_template_show() {
    let db = template_without_its_picture();
    let other = remote_asset("other", "template", &[4]);
    apply_asset_payload(&db, &other, "u-other", "e", Some("from")).unwrap();
    picture_arrives(&db, "template", Some("from"));
    let text = "![](asset:mindstream/other) ![](asset:mindstream/unknown)";
    insert_from_template(&db, "open", None, text);
    let (copies, waiting): (i64, i64) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT COUNT(*) FROM assets WHERE space_id = 'vault'),
                        (SELECT COUNT(*) FROM awaited_assets)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!((copies, waiting), (0, 0));
}

/// Next to its template, the note shows the one picture they share.
#[test]
fn a_note_made_in_the_space_of_its_template_waits_for_nothing() {
    let db = template_without_its_picture();
    db.with_conn(|c| spaces::share_for_tests(c, "from", Some("read_write"), Some("ada"), false))
        .unwrap();
    let made = make_from_template(&db, Some("from-top"));
    assert_eq!(pictures(&db), (vec![], 0));
    picture_arrives(&db, "template", Some("from"));
    assert_eq!(pictures(&db), (vec!["from".into()], 0));
    db.with_conn(|c| mindstream_storage_core::assets::load_for_note(c, &made, "pic"))
        .unwrap();
}

/// A member of a share can name any attachment in a note there. That never
/// brings them the file, also while a note made here waits for it.
#[test]
fn a_pulled_note_that_names_an_attachment_of_another_space_gets_no_copy() {
    let db = template_without_its_picture();
    make_from_template(&db, None);
    for (id, picture) in [("asks", "pic"), ("asks-private", "private")] {
        let mut asks = note_with_asset(id, picture);
        asks.parent_folder_id = Some("to-top".into());
        apply_note_payload(&db, &asks, &format!("u-{id}"), "e", Some("to"), true).unwrap();
    }
    apply_note_payload(
        &db,
        &remote_note("mine", None, None),
        "u-mine",
        "e",
        None,
        true,
    )
    .unwrap();

    for etag in ["e1", "e2"] {
        let private = remote_asset("private", "mine", &[4]);
        apply_asset_payload(&db, &private, "u-private", etag, None).unwrap();
        picture_arrives(&db, "template", Some("from"));
    }
    assert_eq!(pictures(&db), (vec!["from".into(), "vault".into()], 0));
    let in_share: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM assets WHERE space_id = 'to'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(in_share, 0);
}

/// What the note waits for, and whether it may have it, is asked again as
/// the picture arrives.
#[test]
fn a_note_stops_waiting_when_the_copy_is_not_to_be_made() {
    let cases: [(&str, &str, i64); 5] = [
        (
            "may only read the target",
            "UPDATE spaces SET role = 'read_only' WHERE id = 'to'",
            1,
        ),
        (
            "shows it no more",
            "UPDATE notes SET body = '' WHERE title = 'Made'",
            1,
        ),
        ("is gone", "DELETE FROM notes WHERE title = 'Made'", 0),
        (
            "lost its template",
            "DELETE FROM notes WHERE id = 'template'",
            0,
        ),
        (
            "lost the share of its template",
            "DELETE FROM notes WHERE space_id = 'from';
             DELETE FROM collections WHERE space_id = 'from';
             DELETE FROM sync_items WHERE space_id = 'from';
             DELETE FROM spaces WHERE id = 'from'",
            0,
        ),
    ];
    for (case, change, waiting) in cases {
        let db = template_without_its_picture();
        make_from_template(&db, Some("to-top"));
        db.with_conn(|c| Ok(c.execute_batch(change)?)).unwrap();
        assert_eq!(pictures(&db), (vec![], waiting), "{case}");
        if waiting > 0 {
            picture_arrives(&db, "template", Some("from"));
            assert_eq!(pictures(&db), (vec!["from".into()], 0), "{case}");
        }
    }
}

/// The same attachment reaching this device in another space than the
/// template's says nothing about what the template's members may see.
#[test]
fn a_picture_that_arrives_in_another_space_is_not_what_the_note_waits_for() {
    let db = template_without_its_picture();
    make_from_template(&db, Some("to-top"));
    apply_note_payload(&db, &note_with_asset("mine", "pic"), "u", "e", None, true).unwrap();
    picture_arrives(&db, "mine", None);
    assert_eq!(pictures(&db), (vec!["vault".into()], 1));
}

/// Two devices of one account each make a note from the template before its
/// picture is here. The vault ends with one copy, which both notes show on
/// both devices. Against a development sync server, see `space_format`.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn two_devices_that_wait_for_one_picture_make_one_copy() {
    use super::quarantine::{shared_space, signup, vault_items};
    use super::restored_folder::Device;
    let account = signup("awaited-picture");
    let author = Device::new(&account);
    let share = shared_space(&author.db, &account.0, &account.1, "top");
    author.add_note("template", "top");
    author.change("UPDATE notes SET body = '![](asset:mindstream/pic)' WHERE id = 'template'");
    let devices = [Device::new(&account), Device::new(&account)];
    for device in [&author, &devices[0], &devices[1]] {
        device.sync();
    }
    let made = devices
        .each_ref()
        .map(|device| make_from_template(&device.db, None));
    author.change(&format!(
        "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                             content_hash, space_id)
         VALUES ('pic', 'template', 'image/png', x'010203', 3, 1, 1, 'h', '{share}')"
    ));
    author.sync();
    for _ in 0..3 {
        for device in &devices {
            device.sync();
        }
    }

    for device in &devices {
        assert_eq!(pictures(&device.db).0.len(), 2);
        assert_eq!(device.unsent(), 0);
        for note in &made {
            device
                .db
                .with_conn(|c| mindstream_storage_core::assets::load_for_note(c, note, "pic"))
                .unwrap();
        }
    }
    let vault = vault_items(&author.db, &account.0);
    let copies = vault.list(None).unwrap();
    let copies = copies.data().iter().filter(|item| {
        !item.is_deleted() && ItemMeta::of(item).item_type.as_deref() == Some(ITEM_TYPE_ASSET)
    });
    assert_eq!(copies.count(), 1);
}
