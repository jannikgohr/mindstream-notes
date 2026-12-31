//! An attachment keeps its id in every space, and nothing in a note is
//! rewritten when the note moves.

use std::rc::Rc;

use super::fixtures::remote_note;
use super::quarantine::{shared_space, signup};
use super::restored_folder::{all_hold, note, Device};
use super::*;
use mindstream_storage_core::moves::MoveKey;
use mindstream_storage_core::tree_batch::move_many_items;

const VAULT: &str = "vault_uid";
const X: &str = "asset_x";
const PNG: &[u8] = b"png bytes";

fn body() -> String {
    format!("![picture](asset:mindstream/{X})\n\nsee asset:mindstream/{X} above")
}

/// A device with a vault, a folder `F` it shares and a folder `G` shared
/// with it. In the vault, the notes `n` and `stay` both show the picture `X`,
/// which `stay` made. Every device starts from the same editor state.
fn device(state: &[u8]) -> Db {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        c.execute(
            "UPDATE spaces SET collection_uid = ?1 WHERE id = 'vault'",
            params![VAULT],
        )?;
        for (scope, role, mine) in [("F", "admin", true), ("G", "read_write", false)] {
            spaces::share_for_tests(c, scope, Some(role), None, mine)?;
            c.execute(
                "INSERT INTO collections (id, name, created, modified, space_id, anchor, pushed_rev)
                 VALUES (?1, ?1, 1, 1, ?1, 1, 1)",
                params![scope],
            )?;
        }
        for id in ["n", "stay"] {
            c.execute(
                "INSERT INTO notes (id, title, body, yrs_state, created, modified, pushed_rev,
                                    moved_at)
                 VALUES (?1, ?1, ?2, ?3, 1, 1000, 1, 10)",
                params![id, body(), state],
            )?;
            mindstream_storage_core::sync_items::live_for_tests(
                c,
                "notes",
                id,
                &format!("uid_{id}"),
                "etag",
            );
            mindstream_storage_core::history::capture(c, id, "markdown", "edited", None, &body())?;
        }
        c.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, content_hash,
                                 created, modified, pushed_rev)
             VALUES (?1, 'stay', 'image/png', ?2, ?3, ?4, 1, 1, 1)",
            params![X, PNG, PNG.len() as i64, crate::assets::content_hash(PNG)],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "assets", X, "uid_x", "etag");
        crate::assets::register_body_refs(c, "n", &body())?;
        crate::assets::register_body_refs(c, "stay", &body())?;
        Ok(())
    })
    .unwrap();
    db
}

fn key(moved_at: i64) -> MoveKey {
    MoveKey {
        moved_at,
        ..MoveKey::default()
    }
}

/// Another device moved `n` from the vault to `F`, and this one learns it.
fn hear_of_the_move(db: &Db) {
    let fate = Fate {
        came_from: None,
        moved_to: Some(Link {
            space: "F".into(),
            uid: "uid_fn".into(),
        }),
        order: Some(key(20)),
        row: None,
    };
    db.with_conn(|c| apply_remote_delete(c, "notes", "uid_n", None, &fate))
        .unwrap();
}

fn note_state(db: &Db, id: &str) -> (String, Vec<u8>) {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT body, yrs_state FROM notes WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    })
    .unwrap()
}

/// The attachments the note `id` names that are missing from its own space.
fn unresolved(db: &Db, id: &str) -> Vec<String> {
    let (body, state) = note_state(db, id);
    let mut named = std::collections::HashMap::new();
    crate::assets::count_asset_refs(&body, &mut named);
    crate::assets::count_asset_refs(&yrs_doc::to_markdown(&state), &mut named);
    db.with_conn(|c| {
        let mut missing = Vec::new();
        for asset in named.keys() {
            let here: bool = c.query_row(
                "SELECT EXISTS(SELECT 1 FROM assets
                  WHERE id = ?1 AND space_id = (SELECT space_id FROM notes WHERE id = ?2))",
                params![asset, id],
                |r| r.get(0),
            )?;
            if !here {
                missing.push(asset.clone());
            }
        }
        Ok(missing)
    })
    .unwrap()
}

/// Every attachment, as (space, id, live item).
fn attachments(db: &Db) -> Vec<(String, String, Option<String>)> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT a.space_id, a.id,
                    (SELECT uid FROM sync_items s WHERE s.kind = 'asset' AND s.row_id = a.id
                        AND s.space_id = a.space_id AND s.state = 'live')
               FROM assets a ORDER BY a.space_id, a.id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

#[test]
fn two_devices_that_follow_the_same_move_keep_the_attachment_id_and_the_text() {
    let original = yrs_doc::init_with_markdown(&body());
    let one = device(&original);
    let two = device(&original);

    hear_of_the_move(&one);
    hear_of_the_move(&two);

    for db in [&one, &two] {
        assert_eq!(note_state(db, "n"), (body(), original.clone()));
        assert_eq!(unresolved(db, "n"), Vec::<String>::new());
        assert_eq!(unresolved(db, "stay"), Vec::<String>::new());
        let ids: Vec<(String, String)> = attachments(db)
            .into_iter()
            .map(|(space, id, _)| (space, id))
            .collect();
        assert_eq!(
            ids,
            vec![("F".into(), X.into()), ("vault".into(), X.into())]
        );
    }
    let merged = yrs_doc::merge_remote(&note_state(&one, "n").1, &note_state(&two, "n").1);
    assert_eq!(yrs_doc::to_markdown(&merged), body());
}

#[test]
fn an_editor_open_during_a_move_saves_its_old_state_and_still_shows_the_attachment() {
    let original = yrs_doc::init_with_markdown(&body());
    let db = device(&original);
    let opened_at: i64 = db
        .with_conn(|c| {
            Ok(
                c.query_row("SELECT change_seq FROM notes WHERE id = 'n'", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();

    db.with_conn(|c| mindstream_storage_core::sharing::rehome_note_subtree(c, "n", Some("F")))
        .unwrap();

    let edited = format!("{}\n\nmore", body());
    let state = yrs_doc::apply_local_edit(&original, &body(), &edited);
    db.with_conn_mut(|c| {
        mindstream_storage_core::notes::update(
            c,
            mindstream_storage_core::notes::UpdateNote {
                id: "n".into(),
                title: None,
                body: Some(edited.clone()),
                parent_collection_id: None,
                position: None,
                tags: None,
                yrs_state: Some(state),
                base_revision: Some(opened_at),
                payload_schema: None,
            },
        )
    })
    .unwrap();

    let (_, saved) = note_state(&db, "n");
    assert_eq!(yrs_doc::to_markdown(&saved), edited);
    assert_eq!(unresolved(&db, "n"), Vec::<String>::new());
}

fn asset_item(owner: &str) -> AssetPayload {
    AssetPayload {
        id: X.into(),
        owning_note_id: owner.into(),
        mime_type: "image/png".into(),
        bytes: PNG.to_vec(),
        size: PNG.len() as i64,
        created: 1,
        modified: 1,
        unknown: Default::default(),
    }
}

/// Both devices that followed the move put the attachment up in `F`. A
/// device that joins later gets the note and both items.
#[test]
fn a_late_device_keeps_one_attachment_and_one_item_of_the_two_put_up() {
    let original = yrs_doc::init_with_markdown(&body());
    let one = device(&original);
    let two = device(&original);
    hear_of_the_move(&one);
    hear_of_the_move(&two);
    let up = |db: &Db| -> AssetPayload {
        let (space, id, _) = attachments(db)
            .into_iter()
            .find(|(space, ..)| space == "F")
            .unwrap();
        assert_eq!(space, "F");
        let mut item = asset_item("n");
        item.id = id;
        item
    };
    let (from_one, from_two) = (up(&one), up(&two));
    let merged = yrs_doc::merge_remote(&note_state(&one, "n").1, &note_state(&two, "n").1);

    let late = open_memory_for_tests();
    late.with_conn(|c| spaces::share_for_tests(c, "F", Some("admin"), None, true))
        .unwrap();
    let mut note = remote_note("n", None, None);
    note.body = yrs_doc::to_markdown(&merged);
    note.yrs_state = merged;
    apply_note_payload(&late, &note, "uid_fn", "etag", Some("F"), true).unwrap();
    for (item, uid) in [(&from_two, "uid_b"), (&from_one, "uid_a")] {
        apply_asset_payload(&late, item, uid, "etag", Some("F")).unwrap();
    }

    assert_eq!(note_state(&late, "n").0, body());
    assert_eq!(unresolved(&late, "n"), Vec::<String>::new());
    assert_eq!(
        attachments(&late),
        vec![("F".into(), X.into(), Some("uid_a".into()))]
    );
    let retiring: Vec<String> = late
        .with_conn(|c| {
            let mut stmt = c.prepare(
                "SELECT uid FROM sync_items WHERE kind = 'asset' AND state = 'retiring'",
            )?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap();
    assert_eq!(retiring, vec!["uid_b".to_string()], "the other item goes");
}

/// A member of `G` writes the id of an attachment in this device's vault
/// into a note of `G`. Nothing of the vault may end up in a shared folder:
/// not after the pull, and not when this device moves that note to `F`.
#[test]
fn a_vault_attachment_named_in_a_shared_note_stays_in_the_vault() {
    let db = device(&yrs_doc::init_with_markdown(&body()));
    let mut planted = remote_note("m", Some("G"), None);
    planted.body = format!("![look](asset:mindstream/{X})");
    apply_note_payload(&db, &planted, "uid_m", "etag", Some("G"), true).unwrap();
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET parent_collection_id = 'G' WHERE id = 'm'",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    db.with_conn(|c| mindstream_storage_core::sharing::rehome_note_subtree(c, "m", Some("F")))
        .unwrap();

    let shared: Vec<(String, String)> = db
        .with_conn(|c| {
            let mut stmt =
                c.prepare("SELECT space_id, id FROM assets WHERE space_id != 'vault'")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap();
    assert_eq!(shared, Vec::<(String, String)>::new());
}

/// Of two items one attachment had in a space, a pull queued one for
/// deletion. Moved out and back before a sync, the attachment takes back the
/// one the pull kept.
#[test]
fn an_attachment_moved_out_and_back_takes_back_the_item_a_pull_kept() {
    let db = device(&yrs_doc::init_with_markdown(&body()));
    db.with_conn(|c| {
        mindstream_storage_core::sync_items::retiring_for_tests(
            c,
            "vault",
            "asset",
            "uid_y",
            Some("etag"),
            Some(X),
        );
        c.execute("DELETE FROM asset_refs WHERE note_id = 'stay'", [])?;
        Ok(())
    })
    .unwrap();
    for to in [Some("F"), None] {
        db.with_conn(|c| mindstream_storage_core::sharing::rehome_note_subtree(c, "n", to))
            .unwrap();
    }
    let items: Vec<(String, String)> = db
        .with_conn(|c| {
            let mut stmt =
                c.prepare("SELECT uid, state FROM sync_items WHERE kind = 'asset' ORDER BY uid")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap();
    assert_eq!(
        items,
        vec![
            ("uid_x".to_string(), "live".to_string()),
            ("uid_y".to_string(), "retiring".to_string())
        ]
    );
}

/// Two devices of an account with the notes D and N in the folder F, both
/// showing one attachment, which names D, and a note P to delete: its delete
/// goes up after the pull and before anything of an attachment.
fn two_devices(name: &str) -> (Rc<Device<'static>>, Rc<Device<'static>>) {
    let account: &'static (Account, String) = Box::leak(Box::new(signup(name)));
    let (here, there) = (Rc::new(Device::new(account)), Rc::new(Device::new(account)));
    shared_space(&here.db, &account.0, &account.1, "T");
    here.add_folder("F", None);
    for id in ["D", "N", "P"] {
        here.add_note(id, "F");
    }
    here.add_image("D");
    here.change("UPDATE notes SET body = (SELECT body FROM notes WHERE id = 'D') WHERE id = 'N'");
    here.db
        .with_conn(|c| {
            let body: String =
                c.query_row("SELECT body FROM notes WHERE id = 'N'", [], |r| r.get(0))?;
            crate::assets::register_body_refs(c, "N", &body)
        })
        .unwrap();
    for device in [&here, &there, &here] {
        device.sync();
    }
    assert_eq!(there.image(), b"image");
    (here, there)
}

fn delete_the_attachment(device: &Device) {
    device
        .db
        .with_conn(|c| {
            let id: String = c.query_row("SELECT id FROM assets", [], |r| r.get(0))?;
            crate::assets::delete_asset(c, "vault", &id)
        })
        .unwrap();
}

/// Another device deleted the attachment. This one pulls that while its notes
/// are on the way out of the space, and they come back before the rest of
/// the sync. The attachment goes up again, for every device.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_attachment_that_comes_back_to_a_deleted_item_goes_up_again() {
    let (here, there) = two_devices("returned-asset");
    delete_the_attachment(&there);
    there.sync();
    let put = |device: &Device, to: &str| {
        let moved = |c: &mut _| {
            let notes = [note("D"), note("N")].concat();
            move_many_items(c, notes, Some(to.into()))
        };
        device.db.with_conn_mut(moved).unwrap();
    };
    put(&here, "T");
    here.purge("P");
    let back = here.clone();
    before_next_commit(move || put(&back, "F"));
    here.sync();

    here.sync();
    let new = Device::new(here.account);
    new.sync();
    assert_eq!(new.image(), b"image");
    all_hold(&[&here, &there, &new], &["F", "F/D", "F/N", "T"]);
}

/// Another device deletes the attachment and the note it names after this
/// one's pull. The push leaves both to the next pull, or the attachment goes
/// up naming a note the others no longer have, and they pass it over.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_attachment_deleted_after_the_pull_goes_up_under_a_note_that_is_left() {
    let (here, there) = two_devices("asset-race");
    here.change("UPDATE assets SET rev = rev + 1");
    here.purge("P");
    let other = there.clone();
    before_next_commit(move || {
        other.purge("D");
        delete_the_attachment(&other);
        other.sync();
    });
    here.sync();

    here.sync();
    let new = Device::new(here.account);
    new.sync();
    assert_eq!(new.image(), b"image");
    all_hold(&[&here, &there, &new], &["F", "F/N", "T"]);
}

/// A drawing names its files by bare id. An edit to one that came from where
/// it was brings them along too.
#[test]
fn a_revision_of_a_drawing_brings_the_files_it_draws() {
    use yrs::{Map, Transact};
    let db = device(&yrs_doc::init_with_markdown(&body()));
    let doc = yrs::Doc::new();
    {
        let files = doc.get_or_insert_map("excalidraw:files");
        let mut txn = doc.transact_mut();
        files.insert(
            &mut txn,
            "file_1",
            yrs::Any::from(std::collections::HashMap::from([(
                "assetId".to_string(),
                yrs::Any::from(X),
            )])),
        );
    }
    let state =
        yrs::ReadTxn::encode_state_as_update_v1(&doc.transact(), &yrs::StateVector::default());
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, title, body, yrs_state, note_kind, created, modified,
                                space_id, parent_collection_id)
             VALUES ('d', 'd', '', ?1, 'freeform', 1, 1, 'F', 'F')",
            params![state],
        )?;
        mindstream_storage_core::sharing::bring_shown_assets(c, "d", "vault")
    })
    .unwrap();
    let drawn = db
        .with_conn(|c| crate::assets::load_for_note(c, "d", X))
        .unwrap();
    assert_eq!(drawn.bytes, PNG);
}

// ---- Where an attachment goes when the notes that show it part ----

/// Every attachment item, as (space, uid, state).
fn asset_items(db: &Db) -> Vec<(String, String, String)> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT space_id, uid, state FROM sync_items WHERE kind = 'asset'
              ORDER BY space_id, uid",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

/// The owner of the attachment `id` in `space`.
fn owner(db: &Db, space: &str, id: &str) -> Option<String> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT owning_note_id FROM assets WHERE space_id = ?1 AND id = ?2",
            params![space, id],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
    })
    .unwrap()
}

/// The note `id` moves to `to`, and the sync after puts its attachments up
/// in `to` as the item `uid`.
fn move_and_push(db: &Db, id: &str, to: Option<&str>, uid: &str) {
    db.with_conn(|c| {
        mindstream_storage_core::sharing::rehome_note_subtree(c, id, to)?;
        let space = spaces::id(to);
        c.execute(
            "UPDATE assets SET pushed_rev = rev WHERE space_id = ?1",
            params![space],
        )?;
        c.execute(
            "DELETE FROM sync_items WHERE kind = 'asset' AND state = 'retiring'",
            [],
        )?;
        let has_item: bool = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_items WHERE kind = 'asset' AND space_id = ?1)",
            params![space],
            |r| r.get(0),
        )?;
        if !has_item {
            mindstream_storage_core::sync_items::set_live(c, "asset", X, space, uid, "etag")?;
        }
        Ok(())
    })
    .unwrap();
}

/// Case 2: `n` goes to the shared folder and comes back. The copy it took
/// along goes, and the vault's is as it was.
#[test]
fn a_note_moved_into_a_share_and_back_leaves_no_copy_there() {
    let db = device(&yrs_doc::init_with_markdown(&body()));
    move_and_push(&db, "n", Some("F"), "uid_fx");
    db.with_conn(|c| mindstream_storage_core::sharing::rehome_note_subtree(c, "n", None))
        .unwrap();

    assert_eq!(
        asset_items(&db),
        vec![
            ("F".into(), "uid_fx".into(), "retiring".into()),
            ("vault".into(), "uid_x".into(), "live".into()),
        ]
    );
    assert_eq!(owner(&db, "F", X), None);
    assert_eq!(owner(&db, "vault", X).as_deref(), Some("stay"));
    assert_eq!(unresolved(&db, "n"), Vec::<String>::new());
    assert_eq!(unresolved(&db, "stay"), Vec::<String>::new());
}

/// Case 2: `stay` follows `n` into the shared folder. Nothing shows the
/// vault's copy any more, and it goes.
#[test]
fn the_second_note_to_follow_into_a_share_takes_the_last_vault_copy_away() {
    let db = device(&yrs_doc::init_with_markdown(&body()));
    move_and_push(&db, "n", Some("F"), "uid_fx");
    db.with_conn(|c| mindstream_storage_core::sharing::rehome_note_subtree(c, "stay", Some("F")))
        .unwrap();

    assert_eq!(
        asset_items(&db),
        vec![
            ("F".into(), "uid_fx".into(), "live".into()),
            ("vault".into(), "uid_x".into(), "retiring".into()),
        ]
    );
    assert_eq!(owner(&db, "vault", X), None);
    assert_eq!(owner(&db, "F", X).as_deref(), Some("n"));
    assert_eq!(unresolved(&db, "n"), Vec::<String>::new());
    assert_eq!(unresolved(&db, "stay"), Vec::<String>::new());
}

/// Case 3: both notes are in the shared folder `G`. One moves to another
/// share, the other out to the vault: each takes a copy along, and the last
/// to leave takes `G`'s away.
#[test]
fn notes_that_leave_a_share_one_by_one_each_take_the_attachment_along() {
    let db = device(&yrs_doc::init_with_markdown(&body()));
    move_and_push(&db, "n", Some("G"), "uid_gx");
    move_and_push(&db, "stay", Some("G"), "uid_gx");
    assert_eq!(
        asset_items(&db),
        vec![("G".into(), "uid_gx".into(), "live".into())]
    );

    move_and_push(&db, "n", Some("F"), "uid_fx");
    assert_eq!(owner(&db, "G", X).as_deref(), Some("stay"));
    assert_eq!(owner(&db, "F", X).as_deref(), Some("n"));
    db.with_conn(|c| mindstream_storage_core::sharing::rehome_note_subtree(c, "stay", None))
        .unwrap();

    assert_eq!(
        asset_items(&db),
        vec![
            ("F".into(), "uid_fx".into(), "live".into()),
            ("G".into(), "uid_gx".into(), "retiring".into()),
        ]
    );
    assert_eq!(owner(&db, "vault", X).as_deref(), Some("stay"));
    assert_eq!(unresolved(&db, "n"), Vec::<String>::new());
    assert_eq!(unresolved(&db, "stay"), Vec::<String>::new());
}

/// Case 4: `n` is kept as a conflict copy, then `stay`, which made the
/// attachment, is deleted for good. The copy keeps it and owns it; once the
/// copy goes too, so does the attachment.
#[test]
fn a_conflict_copy_keeps_the_attachment_when_the_note_that_made_it_goes() {
    let db = device(&yrs_doc::init_with_markdown(&body()));
    let copy = db
        .with_conn(|c| {
            crate::sync::claim::keep_copy(c, "n", crate::sync::claim::CopyPlace::Instead)
        })
        .unwrap();
    db.with_conn(|c| mindstream_storage_core::notes::purge(c, "stay"))
        .unwrap();

    assert_eq!(unresolved(&db, &copy), Vec::<String>::new());
    assert_eq!(owner(&db, "vault", X).as_deref(), Some(copy.as_str()));
    db.with_conn(|c| mindstream_storage_core::notes::purge(c, &copy))
        .unwrap();
    assert_eq!(attachments(&db), vec![]);
    assert_eq!(
        asset_items(&db),
        vec![("vault".into(), "uid_x".into(), "retiring".into())]
    );
}

const Y: &str = "asset_y";

/// A revision of `n` from the vault, made on a device that had not seen the
/// move, that adds the picture `Y`.
fn revision_adding_y(original: &[u8]) -> NotePayload {
    let edited = format!("{}\n\n![new](asset:mindstream/{Y})", body());
    let mut note = remote_note("n", None, None);
    note.body = edited.clone();
    note.yrs_state = yrs_doc::apply_local_edit(original, &body(), &edited);
    note.modified = 2000;
    note
}

fn y_item() -> AssetPayload {
    let mut item = asset_item("n");
    item.id = Y.into();
    item.bytes = b"y bytes".to_vec();
    item.size = 7;
    item
}

/// Case 5 (sync-3#11): this device moved `n` to `F` and has not synced. A
/// device that had not seen the move adds `Y` to `n` in the vault. The pull
/// brings the revision first and `Y`'s bytes after it.
#[test]
fn an_image_added_to_a_note_this_device_moved_arrives_where_the_note_is() {
    let original = yrs_doc::init_with_markdown(&body());
    let db = device(&original);
    db.with_conn(|c| mindstream_storage_core::sharing::rehome_note_subtree(c, "n", Some("F")))
        .unwrap();

    db.with_conn(|c| absorb_retired_note(c, &revision_adding_y(&original), "uid_n", "etag2", None))
        .unwrap();
    apply_asset_payload(&db, &y_item(), "uid_y", "etag", None).unwrap();

    assert_eq!(unresolved(&db, "n"), Vec::<String>::new());
    assert_eq!(owner(&db, "F", Y).as_deref(), Some("n"));
    // Copied ahead, as for a note that waits: the vault's copy and its item
    // stay until no note there claims them.
    assert!(asset_items(&db).contains(&("vault".into(), "uid_y".into(), "live".into())));
}

/// An attachment that names a note of another space, which never was in its
/// own, is somebody attaching things to a note that is not theirs: it stays
/// out, even when the note shows its id.
#[test]
fn an_attachment_naming_a_note_that_never_left_its_space_stays_out() {
    let db = device(&yrs_doc::init_with_markdown(&body()));
    let mut shown = remote_note("g", Some("G"), None);
    shown.body = format!("![look](asset:mindstream/{Y})");
    apply_note_payload(&db, &shown, "uid_g", "etag", Some("G"), true).unwrap();
    let mut item = y_item();
    item.owning_note_id = "g".into();

    let outcome = apply_asset_payload(&db, &item, "uid_y", "etag", None).unwrap();

    assert!(matches!(outcome, ApplyAssetOutcome::Orphaned));
    assert_eq!(owner(&db, "vault", Y), None);
    assert_eq!(owner(&db, "G", Y), None);
}

/// Case 6: a note that names an attachment's id in its text and shows it
/// nowhere does not take it along when it moves.
#[test]
fn a_bare_id_in_the_text_does_not_take_the_attachment_along() {
    let db = device(&yrs_doc::init_with_markdown(&body()));
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET body = ?1, yrs_state = NULL WHERE id = 'n'",
            params![format!("the id was {X}")],
        )?;
        c.execute("DELETE FROM asset_refs WHERE note_id = 'n'", [])?;
        mindstream_storage_core::sharing::rehome_note_subtree(c, "n", Some("F"))
    })
    .unwrap();
    assert_eq!(owner(&db, "F", X), None);
}

/// Case 6 (sync-1#24): a delete of the attachment arrives. The only note
/// that names it does so by bare id and shows nothing, so it goes.
#[test]
fn a_bare_id_in_the_text_does_not_keep_a_deleted_attachment() {
    let db = device(&yrs_doc::init_with_markdown(&body()));
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET body = ?1, yrs_state = NULL WHERE id = 'n'",
            params![format!("the id was {X}")],
        )?;
        c.execute(
            "UPDATE notes SET body = 'nothing', yrs_state = NULL WHERE id = 'stay'",
            [],
        )?;
        apply_remote_delete(c, "assets", "uid_x", None, &Fate::for_good())
    })
    .unwrap();
    assert_eq!(attachments(&db), vec![]);
}

/// `n` moved to `F`, took in the revision that adds `Y`, and `Y`'s bytes come.
fn y_arrives_after_the_move(db: &Db, original: &[u8]) -> ApplyAssetOutcome {
    db.with_conn(|c| absorb_retired_note(c, &revision_adding_y(original), "uid_n", "etag2", None))
        .unwrap();
    apply_asset_payload(db, &y_item(), "uid_y", "etag", None).unwrap()
}

/// A drawing's state that draws the attachment `id`.
fn drawing_state(id: &str) -> Vec<u8> {
    use yrs::{Map, Transact};
    let doc = yrs::Doc::new();
    {
        let files = doc.get_or_insert_map("excalidraw:files");
        let mut txn = doc.transact_mut();
        files.insert(
            &mut txn,
            "file_1",
            yrs::Any::from(std::collections::HashMap::from([(
                "assetId".to_string(),
                yrs::Any::from(id),
            )])),
        );
    }
    let state =
        yrs::ReadTxn::encode_state_as_update_v1(&doc.transact(), &yrs::StateVector::default());
    state
}

/// A drawing `d` in the vault that draws `Y`, with no reference row for it.
fn drawing_of_y(db: &Db) {
    let state = drawing_state(Y);
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, title, body, yrs_state, note_kind, created, modified)
             VALUES ('d', 'd', '', ?1, 'freeform', 1, 1)",
            params![state],
        )?;
        Ok(())
    })
    .unwrap();
}

fn has_ref(db: &Db, asset: &str, note: &str) -> bool {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM asset_refs WHERE asset_id = ?1 AND note_id = ?2)",
            params![asset, note],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

/// `F` had `Y` already, put up by a device that followed the move, and a
/// drawing in the vault draws it too. The vault's copy passes to the
/// drawing, so its item names a note of its space.
#[test]
fn a_late_image_a_drawing_left_behind_still_draws_passes_to_the_drawing() {
    let original = yrs_doc::init_with_markdown(&body());
    let db = device(&original);
    drawing_of_y(&db);
    db.with_conn(|c| mindstream_storage_core::sharing::rehome_note_subtree(c, "n", Some("F")))
        .unwrap();
    let mut there = y_item();
    there.owning_note_id = "n".into();
    apply_asset_payload(&db, &there, "uid_fy", "etag", Some("F")).unwrap();

    y_arrives_after_the_move(&db, &original);

    assert_eq!(owner(&db, "F", Y).as_deref(), Some("n"));
    assert_eq!(owner(&db, "vault", Y).as_deref(), Some("d"));
    assert!(
        has_ref(&db, Y, "d"),
        "the drawing's claim keeps it from the sweep"
    );
}

/// A drawing in the vault shows `Y` with no reference row for it when its
/// note moves: the vault keeps its copy, and the drawing owns it.
#[test]
fn a_move_leaves_behind_what_a_drawing_there_still_draws() {
    let db = device(&yrs_doc::init_with_markdown(&body()));
    drawing_of_y(&db);
    db.with_conn(|c| {
        let mut item = y_item();
        item.owning_note_id = "n".into();
        c.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, content_hash,
                                 created, modified, pushed_rev)
             VALUES (?1, 'n', 'image/png', ?2, 7, 'h', 1, 1, 1)",
            params![Y, item.bytes],
        )?;
        crate::assets::add_ref(c, Y, "n")?;
        mindstream_storage_core::sharing::rehome_note_subtree(c, "n", Some("F"))
    })
    .unwrap();

    assert_eq!(owner(&db, "F", Y).as_deref(), Some("n"));
    assert_eq!(owner(&db, "vault", Y).as_deref(), Some("d"));
    assert!(has_ref(&db, Y, "d"));
}

/// `n` is in a folder this account can only read. The late bytes stay out:
/// this device could not put them up there, and must not take them from
/// where they are.
#[test]
fn a_late_image_does_not_follow_into_a_folder_this_account_can_only_read() {
    let original = yrs_doc::init_with_markdown(&body());
    let db = device(&original);
    db.with_conn(|c| {
        spaces::share_for_tests(c, "R", Some("read_only"), None, false)?;
        mindstream_storage_core::sharing::rehome_note_subtree(c, "n", Some("R"))
    })
    .unwrap();

    let outcome = y_arrives_after_the_move(&db, &original);

    assert!(matches!(outcome, ApplyAssetOutcome::Orphaned));
    assert_eq!(owner(&db, "R", Y), None);
}

/// Once the move went up, the item `n` is now says it came from the vault,
/// and that is not enough: whoever writes in `F` names where it came from.
/// The late bytes wait for the device that added them to learn of the move.
#[test]
fn a_late_image_after_the_move_went_up_waits_for_the_device_that_added_it() {
    let original = yrs_doc::init_with_markdown(&body());
    let db = device(&original);
    db.with_conn(|c| mindstream_storage_core::sharing::rehome_note_subtree(c, "n", Some("F")))
        .unwrap();
    db.with_conn(|c| absorb_retired_note(c, &revision_adding_y(&original), "uid_n", "etag2", None))
        .unwrap();
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM sync_items WHERE kind = 'note' AND uid = 'uid_n'",
            [],
        )?;
        c.execute(
            "UPDATE notes SET from_space = ?1, from_uid = 'uid_n' WHERE id = 'n'",
            params![VAULT],
        )?;
        Ok(())
    })
    .unwrap();

    let outcome = apply_asset_payload(&db, &y_item(), "uid_y", "etag", None).unwrap();

    assert!(matches!(outcome, ApplyAssetOutcome::Orphaned));
    assert_eq!(owner(&db, "F", Y), None);
}

/// A delete for good of `n`'s vault item waits to go up, and a pull has put
/// a note under the same id in `F` since. That is no move of this device's:
/// the late bytes stay out.
#[test]
fn a_queued_delete_for_good_is_no_move_a_late_image_follows() {
    let original = yrs_doc::init_with_markdown(&body());
    let db = device(&original);
    db.with_conn(|c| {
        c.execute(
            "UPDATE sync_items SET state = 'retiring', deleted_at = 5
              WHERE kind = 'note' AND uid = 'uid_n'",
            [],
        )?;
        c.execute(
            "UPDATE notes SET space_id = 'F', body = ?1, yrs_state = NULL WHERE id = 'n'",
            params![format!("![new](asset:mindstream/{Y})")],
        )?;
        Ok(())
    })
    .unwrap();

    let outcome = apply_asset_payload(&db, &y_item(), "uid_y", "etag", None).unwrap();

    assert!(matches!(outcome, ApplyAssetOutcome::Orphaned));
    assert_eq!(owner(&db, "F", Y), None);
}

/// A drawing that arrives by sync, then the image it made. The sweep leaves
/// the image to the drawing.
#[test]
fn a_pulled_drawing_keeps_its_image_through_the_sweep() {
    let db = open_memory_for_tests();
    let mut drawing = remote_note("d", None, None);
    drawing.note_kind = "freeform".into();
    drawing.yrs_state = drawing_state(X);
    apply_note_payload(&db, &drawing, "uid_d", "e", None, true).unwrap();
    apply_asset_payload(&db, &asset_item("d"), "uid_x", "e", None).unwrap();

    db.with_conn(mindstream_storage_core::assets::sweep_unreferenced_markdown_assets_inner)
        .unwrap();

    assert_eq!(owner(&db, "vault", X).as_deref(), Some("d"));
    assert!(has_ref(&db, X, "d"));
}

/// A drawing that arrives by sync and shows an image another drawing made,
/// as a conflict copy of a drawing does. When the drawing that made it is
/// deleted for good here, the image stays with the one that still shows it.
#[test]
fn a_pulled_drawing_keeps_an_image_another_note_made_when_that_note_goes() {
    let db = open_memory_for_tests();
    for id in ["m", "c"] {
        let mut drawing = remote_note(id, None, None);
        drawing.note_kind = "freeform".into();
        drawing.yrs_state = drawing_state(X);
        apply_note_payload(&db, &drawing, &format!("uid_{id}"), "e", None, true).unwrap();
    }
    apply_asset_payload(&db, &asset_item("m"), "uid_x", "e", None).unwrap();

    db.with_conn(|c| mindstream_storage_core::notes::purge(c, "m"))
        .unwrap();
    db.with_conn(mindstream_storage_core::assets::sweep_unreferenced_markdown_assets_inner)
        .unwrap();

    assert_eq!(owner(&db, "vault", X).as_deref(), Some("c"));
}

/// Drawings saved or pulled before drawings got reference rows have none.
/// The image one of them shows outlives the note that made it, and the
/// sweep, and the drawing gets its row then.
#[test]
fn an_image_a_drawing_without_a_row_shows_is_never_freed() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        for id in ["a", "c"] {
            c.execute(
                "INSERT INTO notes (id, title, body, yrs_state, note_kind, created, modified)
                 VALUES (?1, ?1, '', ?2, 'freeform', 1, 1)",
                params![id, drawing_state(X)],
            )?;
        }
        c.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, content_hash,
                                 created, modified)
             VALUES (?1, 'a', 'image/png', ?2, 9, 'h', 1, 1)",
            params![X, PNG],
        )?;
        Ok(())
    })
    .unwrap();

    db.with_conn(|c| mindstream_storage_core::notes::purge(c, "a"))
        .unwrap();
    assert_eq!(owner(&db, "vault", X).as_deref(), Some("c"));
    assert!(has_ref(&db, X, "c"));

    // Its owner gone some other way, as with a folder delete.
    db.with_conn(|c| {
        c.execute("DELETE FROM asset_refs", [])?;
        c.execute("UPDATE assets SET owning_note_id = NULL", [])?;
        Ok(())
    })
    .unwrap();
    db.with_conn(mindstream_storage_core::assets::sweep_unreferenced_markdown_assets_inner)
        .unwrap();
    assert!(has_ref(&db, X, "c"), "the sweep leaves it and adds the row");
}

/// The note `a` made `X` and shows it. `X` is in the vault and on the server.
fn note_that_made_x(c: &rusqlite::Connection) -> AppResult<()> {
    let shows_x = format!("![](asset:mindstream/{X})");
    c.execute(
        "INSERT INTO notes (id, title, body, created, modified) VALUES ('a', 'a', ?1, 1, 1)",
        params![shows_x],
    )?;
    c.execute(
        "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, content_hash,
                             created, modified)
         VALUES (?1, 'a', 'image/png', ?2, 9, 'h', 1, 1)",
        params![X, PNG],
    )?;
    mindstream_storage_core::sync_items::live_for_tests(c, "assets", X, "uid_x", "etag");
    crate::assets::register_body_refs(c, "a", &shows_x)?;
    Ok(())
}

/// A Markdown note whose editor state shows `X` while its body does not, as
/// a pull before 0.5.2 left one, and which has no reference row for it. When
/// the note that made `X` is deleted for good, `X` stays with it.
#[test]
fn an_image_only_a_markdown_state_shows_outlives_the_note_that_made_it() {
    let db = open_memory_for_tests();
    let state = yrs_doc::append_editor_block_for_tests(
        &yrs_doc::editor_state_for_tests("text"),
        7,
        "",
        Some(&format!("asset:mindstream/{X}")),
    );
    db.with_conn(|c| {
        note_that_made_x(c)?;
        c.execute(
            "INSERT INTO notes (id, title, body, yrs_state, created, modified)
             VALUES ('b', 'b', 'text', ?1, 1, 1)",
            params![state],
        )?;
        Ok(())
    })
    .unwrap();

    db.with_conn(|c| mindstream_storage_core::notes::purge(c, "a"))
        .unwrap();

    assert_eq!(owner(&db, "vault", X).as_deref(), Some("b"));
    assert!(has_ref(&db, X, "b"));
    assert_eq!(
        asset_items(&db),
        vec![("vault".into(), "uid_x".into(), "live".into())]
    );
}

/// This device has an unsent edit of `b`. The pull brings `X`, which another
/// device pasted from `a`, next to content this app cannot render, so `b`
/// keeps its own body, which does not name `X`. `X` outlives `a`.
#[test]
fn an_image_a_pull_adds_to_an_unrenderable_note_outlives_the_note_that_made_it() {
    use yrs::updates::decoder::Decode;
    use yrs::{ReadTxn, Transact, XmlElementPrelim, XmlFragment};
    let db = open_memory_for_tests();
    let base = yrs_doc::editor_state_for_tests("base");
    let mine = yrs_doc::append_editor_block_for_tests(&base, 9, "mine", None);
    let theirs = {
        let with_x = yrs_doc::append_editor_block_for_tests(
            &base,
            7,
            "",
            Some(&format!("asset:mindstream/{X}")),
        );
        let doc = yrs::Doc::with_client_id(7);
        let fragment = doc.get_or_insert_xml_fragment("prosemirror");
        let mut txn = doc.transact_mut();
        txn.apply_update(yrs::Update::decode_v1(&with_x).unwrap())
            .unwrap();
        fragment.push_back(&mut txn, XmlElementPrelim::empty("a-later-node"));
        txn.encode_state_as_update_v1(&yrs::StateVector::default())
    };
    assert_eq!(
        yrs_doc::markdown_body(&yrs_doc::merge_remote(&mine, &theirs)),
        None
    );
    db.with_conn(|c| {
        note_that_made_x(c)?;
        c.execute(
            "INSERT INTO notes (id, title, body, yrs_state, created, modified, rev, pushed_rev)
             VALUES ('b', 'b', 'base\n\nmine', ?1, 1, 1, 2, 1)",
            params![mine],
        )?;
        Ok(())
    })
    .unwrap();
    let mut pulled = remote_note("b", None, None);
    pulled.yrs_state = theirs;
    pulled.body = format!("base\n\n![](asset:mindstream/{X})");
    apply_note_payload(&db, &pulled, "uid_b", "e", None, true).unwrap();
    assert_eq!(note_state(&db, "b").0, "base\n\nmine");

    db.with_conn(|c| mindstream_storage_core::notes::purge(c, "a"))
        .unwrap();

    assert_eq!(owner(&db, "vault", X).as_deref(), Some("b"));
    assert!(has_ref(&db, X, "b"));
    assert_eq!(
        asset_items(&db),
        vec![("vault".into(), "uid_x".into(), "live".into())]
    );
}

/// Two notes show one picture, and another device deletes the note it was
/// added to before it has the picture: right before the picture goes up, or
/// before it could. It is the other note's then, on every device.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_picture_whose_note_is_deleted_unseen_goes_to_the_other_note() {
    use super::push::before_every_commit;
    use std::cell::Cell;
    for sent in [true, false] {
        let account: &'static (Account, String) = Box::leak(Box::new(signup("picture-heir")));
        let here = Device::new(account);
        here.add_folder("F", None);
        here.add_note("first", "F");
        here.add_note("N", "F");
        here.sync();
        let there = Rc::new(Device::new(account));
        there.sync();
        here.add_image("first");
        here.add_image("N");

        // The notes go up first, then the picture.
        let (on, requests) = (Rc::new(Cell::new(true)), Cell::new(0));
        let other = there.clone();
        let change = move || {
            requests.set(requests.get() + 1);
            if requests.get() == 2 {
                other.sync();
                other.purge("first");
                other.sync();
                limit_bodies((!sent).then_some((0, Refusal::Cut)));
            }
        };
        before_every_commit(on.clone(), Rc::new(change));
        let done = run(&here.db, &account.0, Some(&account.1), None, &|_| {});
        on.set(false);
        limit_bodies(None);
        assert_eq!(done.is_ok(), sent);

        all_hold(&[&here, &there], &["F", "F/N"]);
        let fresh = Device::new(account);
        fresh.sync();
        assert_eq!(fresh.image(), b"image");
    }
}
