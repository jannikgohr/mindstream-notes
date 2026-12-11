//! Two devices that synced one account under 0.4 each import their own copy
//! of the vault, then sync with that account on a fresh server. Each note,
//! folder and attachment must end up as one row and one server item, with no
//! text doubled.

use mindstream_storage_core::old_vault::{self, Outcome};

use super::*;

const BASE: &str = "Written under 0.4";

/// What a 0.4 device synced with the other: one folder, a note the editor
/// had opened, a note only ever saved as Markdown, and its attachment.
fn old_vault_file(dir: &std::path::Path) {
    let old = old_vault::old_database_for_tests(&dir.join("old.db"), old_vault::NEWEST_VERSION);
    old.execute_batch(
        "INSERT INTO collections (id, name, created, modified, etebase_uid)
         VALUES ('folder', 'Projects', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'u0');
         INSERT INTO notes (id, parent_collection_id, title, body, created, modified, payload_schema)
         VALUES ('edited', 'folder', 'Edited', 'Written under 0.4', '2026-01-01T00:00:00Z',
                 '2026-01-01T00:00:00Z', 2),
                ('plain', NULL, 'Plain', 'Plain text ![x](asset:mindstream/asset_1)',
                 '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1);
         INSERT INTO note_tags VALUES ('plain', 'kept');
         INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified)
         VALUES ('asset_1', 'plain', 'image/png', x'89504e47', 4, '2026-01-01T00:00:00Z',
                 '2026-01-01T00:00:00Z');
         INSERT INTO asset_refs VALUES ('asset_1', 'plain');",
    )
    .unwrap();
    old.execute(
        "UPDATE notes SET yrs_state = ?1 WHERE id = 'edited'",
        [yrs_doc::editor_state_for_tests(BASE)],
    )
    .unwrap();
}

/// An old vault whose `plain` note holds `body`, last changed at `modified`.
fn old_vault_with_plain(body: &str, modified: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ms-old-vault-sync-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    old_vault_file(&dir);
    rusqlite::Connection::open(dir.join("old.db"))
        .unwrap()
        .execute(
            "UPDATE notes SET body = ?1, modified = ?2 WHERE id = 'plain'",
            [body, modified],
        )
        .unwrap();
    dir
}

/// Import the database set aside in `dir`, as the app does on a vault's
/// first start.
fn import(db: &Db, dir: &std::path::Path) -> AppResult<Option<Outcome>> {
    db.with_conn_mut(|conn| {
        old_vault::run(conn, |name| {
            Ok(rusqlite::Connection::open_with_flags(
                dir.join(name),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?)
        })
    })
}

fn device(dir: &std::path::Path) -> Db {
    let db = open_memory_for_tests();
    db.with_conn(|c| old_vault::mark_pending(c, "old.db"))
        .unwrap();
    let outcome = import(&db, dir).unwrap().unwrap();
    assert!(
        matches!(
            outcome,
            Outcome::Imported {
                notes: 2,
                folders: 1,
                attachments: 1,
                ..
            }
        ),
        "{outcome:?}"
    );
    db
}

/// One vault collection: each item's kind, row, payload and revision.
#[derive(Default)]
struct Vault {
    items: Vec<(String, &'static str, String, Vec<u8>, u32)>,
}

impl Vault {
    fn put(
        &mut self,
        uid: Option<String>,
        kind: &'static str,
        row: &str,
        payload: Vec<u8>,
    ) -> (String, String) {
        let uid = uid.unwrap_or_else(|| format!("item_{}", self.items.len()));
        let revision = match self.items.iter_mut().find(|item| item.0 == uid) {
            Some(item) => {
                assert_eq!(
                    (item.1, item.2.as_str()),
                    (kind, row),
                    "an item changed rows"
                );
                item.3 = payload;
                item.4 += 1;
                item.4
            }
            None => {
                self.items
                    .push((uid.clone(), kind, row.to_string(), payload, 1));
                1
            }
        };
        let etag = format!("{uid}-{revision}");
        (uid, etag)
    }

    fn push(&mut self, db: &Db) {
        let acknowledge =
            |db: &Db, kind: &str, table: &str, id: &str, rev: i64, uid: &str, etag: &str| {
                db.with_conn(|c| {
                    sync_items::set_live(c, kind, id, spaces::VAULT, uid, etag)?;
                    c.execute(
                        &format!("UPDATE {table} SET pushed_rev = rev WHERE id = ?1 AND rev = ?2"),
                        params![id, rev],
                    )?;
                    Ok(())
                })
                .unwrap();
            };
        for row in load_unpushed_folders(db, None).unwrap() {
            let payload = FolderPayload {
                id: row.id.clone(),
                parent_folder_id: row.parent_collection_id.clone(),
                name: row.name.clone(),
                position: row.position,
                created: row.created,
                modified: row.modified,
                trashed_at: row.trashed_at,
                order: row.order,
                came_from: row.came_from.clone(),
                unknown: Default::default(),
            };
            let (uid, etag) = self.put(
                row.etebase_uid.clone(),
                "folder",
                &row.id,
                rmp_serde::to_vec_named(&payload).unwrap(),
            );
            acknowledge(db, "folder", "collections", &row.id, row.rev, &uid, &etag);
        }
        for row in load_unpushed_notes(db, None).unwrap() {
            let payload = NotePayload {
                id: row.id.clone(),
                parent_folder_id: row.parent_collection_id.clone(),
                title: row.title.clone(),
                position: row.position,
                created: row.created,
                modified: row.modified,
                tags_state: row.tags_state.clone(),
                plugin_data_state: row.plugin_data_state.clone(),
                trashed_at: row.trashed_at,
                yrs_state: row.yrs_state.clone(),
                body: row.body.clone(),
                crypto_key: vec![1; 32],
                note_kind: row.note_kind.clone(),
                order: row.order,
                came_from: row.came_from.clone(),
                unknown: Default::default(),
            };
            let (uid, etag) = self.put(
                row.etebase_uid.clone(),
                "note",
                &row.id,
                rmp_serde::to_vec_named(&payload).unwrap(),
            );
            acknowledge(db, "note", "notes", &row.id, row.rev, &uid, &etag);
        }
        for row in load_unpushed_assets(db, None).unwrap() {
            let payload = AssetPayload {
                id: row.id.clone(),
                owning_note_id: row.owning_note_id.clone(),
                mime_type: row.mime_type.clone(),
                bytes: row.bytes.clone(),
                size: row.size,
                created: row.created,
                modified: row.modified,
                unknown: Default::default(),
            };
            let (uid, etag) = self.put(
                row.etebase_uid.clone(),
                "asset",
                &row.id,
                rmp_serde::to_vec_named(&payload).unwrap(),
            );
            acknowledge(db, "asset", "assets", &row.id, row.rev, &uid, &etag);
        }
    }

    /// Every item, folders first, as a pull hands them over.
    fn pull(&self, db: &Db) {
        self.pull_rows(db, |_| true);
    }

    /// The items of the rows `pick` names, as a pull cut short hands them
    /// over.
    fn pull_rows(&self, db: &Db, pick: impl Fn(&str) -> bool) {
        for kind in ["folder", "note", "asset"] {
            for (uid, _, _, payload, revision) in self
                .items
                .iter()
                .filter(|item| item.1 == kind && pick(&item.2))
            {
                let etag = format!("{uid}-{revision}");
                match kind {
                    "folder" => {
                        let payload: FolderPayload = rmp_serde::from_slice(payload).unwrap();
                        claim_folder(db, payload, uid, &etag, None, true).unwrap();
                    }
                    "note" => {
                        let payload: NotePayload = rmp_serde::from_slice(payload).unwrap();
                        claim_note(db, &payload, uid, &etag, None, true).unwrap();
                    }
                    _ => {
                        let payload: AssetPayload = rmp_serde::from_slice(payload).unwrap();
                        apply_asset_payload(db, &payload, uid, &etag, None).unwrap();
                    }
                }
            }
        }
    }
}

fn edit(db: &Db, id: &str, state: Option<Vec<u8>>, body: &str) {
    db.with_conn_mut(|c| {
        mindstream_storage_core::notes::update(
            c,
            mindstream_storage_core::notes::UpdateNote {
                id: id.into(),
                title: None,
                body: Some(body.into()),
                parent_collection_id: None,
                position: None,
                tags: None,
                yrs_state: state,
                base_revision: None,
            },
        )?;
        Ok(())
    })
    .unwrap();
}

/// Remove every tag from the `plain` note.
fn untag(db: &Db) {
    set_tags(db, "plain", &[]);
}

fn set_tags(db: &Db, id: &str, tags: &[&str]) {
    db.with_conn_mut(|c| {
        mindstream_storage_core::notes::update(
            c,
            mindstream_storage_core::notes::UpdateNote {
                id: id.into(),
                title: None,
                body: None,
                parent_collection_id: None,
                position: None,
                tags: Some(tags.iter().map(|tag| tag.to_string()).collect()),
                yrs_state: None,
                base_revision: None,
            },
        )?;
        Ok(())
    })
    .unwrap();
}

fn rows(db: &Db, sql: &str) -> Vec<(String, Option<String>)> {
    db.with_conn(|c| {
        Ok(c.prepare(sql)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

#[test]
fn two_devices_that_import_the_same_old_vault_sync_to_one_copy() {
    let dir = std::env::temp_dir().join(format!("ms-old-vault-sync-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    old_vault_file(&dir);
    let first = device(&dir);
    let second = device(&dir);

    // Edits made after the import, before either device reached the server.
    let base = yrs_doc::editor_state_for_tests(BASE);
    edit(
        &first,
        "edited",
        Some(yrs_doc::append_editor_block_for_tests(
            &base, 501, "FIRST", None,
        )),
        &format!("{BASE}\n\nFIRST"),
    );
    edit(
        &second,
        "edited",
        Some(yrs_doc::append_editor_block_for_tests(
            &base, 502, "SECOND", None,
        )),
        &format!("{BASE}\n\nSECOND"),
    );

    let mut vault = Vault::default();
    vault.push(&first);
    vault.pull(&second);
    vault.push(&second);
    vault.pull(&first);
    vault.push(&first);
    vault.pull(&second);

    let mut kinds: Vec<(&str, &str)> = vault
        .items
        .iter()
        .map(|item| (item.1, item.2.as_str()))
        .collect();
    kinds.sort();
    assert_eq!(
        kinds,
        [
            ("asset", "asset_1"),
            ("folder", "folder"),
            ("note", "edited"),
            ("note", "plain")
        ],
        "one server item per row"
    );
    for db in [&first, &second] {
        let linked = rows(
            db,
            "SELECT id, (SELECT uid FROM sync_items WHERE row_id = notes.id AND state = 'live')
             FROM notes
             UNION ALL SELECT id, (SELECT uid FROM sync_items WHERE row_id = collections.id AND state = 'live')
             FROM collections
             UNION ALL SELECT id, (SELECT uid FROM sync_items WHERE row_id = assets.id AND state = 'live')
             FROM assets ORDER BY 1",
        );
        let on_server: Vec<(String, Option<String>)> = {
            let mut items: Vec<_> = vault
                .items
                .iter()
                .map(|item| (item.2.clone(), Some(item.0.clone())))
                .collect();
            items.sort();
            items
        };
        assert_eq!(
            linked, on_server,
            "each row is linked to the one item for it"
        );

        let note = db
            .with_conn(|c| mindstream_storage_core::notes::load(c, "edited"))
            .unwrap();
        let text = yrs_doc::live_strings(&note.yrs_state);
        assert_eq!(text.matches(BASE).count(), 1, "{text}");
        assert!(text.contains("FIRST") && text.contains("SECOND"), "{text}");

        let plain = db
            .with_conn(|c| mindstream_storage_core::notes::load(c, "plain"))
            .unwrap();
        assert_eq!(plain.body, "Plain text ![x](asset:mindstream/asset_1)");
        assert!(plain.yrs_state.is_empty());
        assert_eq!(plain.summary.tags, ["kept"]);
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// Each note as (id, title, body).
fn notes_of(db: &Db) -> Vec<(String, String, String)> {
    db.with_conn(|c| {
        Ok(c.prepare("SELECT id, title, body FROM notes ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

/// Two devices held different text for a note only ever saved as Markdown,
/// as when one edited it offline before the upgrade. Both texts survive: the
/// later one under the note's id, which links name, the other in a conflict
/// copy. Which device syncs first changes nothing, and a third device that
/// imported the older text adds nothing.
#[test]
fn a_body_only_note_imported_with_different_text_keeps_both() {
    // (kept text and time, copied text and time)
    let cases = [
        (
            ("Plain, edited offline", "2026-02-01T00:00:00Z"),
            ("Plain, as last synced", "2026-01-15T09:00:00Z"),
        ),
        // Equal times: the text that sorts later keeps the id.
        (
            ("Plain B", "2026-01-15T09:00:00Z"),
            ("Plain A", "2026-01-15T09:00:00Z"),
        ),
    ];
    for ((kept, kept_at), (copied, copied_at)) in cases {
        let mut ends = Vec::new();
        for keeper_first in [true, false] {
            let kept_dir = old_vault_with_plain(kept, kept_at);
            let copied_dir = old_vault_with_plain(copied, copied_at);
            let keeper = device(&kept_dir);
            let other = device(&copied_dir);
            let (first, second) = if keeper_first {
                (&keeper, &other)
            } else {
                (&other, &keeper)
            };

            let mut vault = Vault::default();
            vault.push(first);
            vault.pull(second);
            vault.push(second);
            vault.pull(first);
            vault.push(first);
            vault.pull(second);

            let end = notes_of(first);
            assert_eq!(notes_of(second), end, "both devices agree");
            let plain: Vec<_> = end
                .iter()
                .filter(|(id, title, _)| id == "plain" || title.starts_with("Plain ("))
                .map(|(id, title, body)| (id == "plain", title.as_str(), body.as_str()))
                .collect();
            assert_eq!(
                plain,
                [
                    (false, "Plain (conflict, 2026-01-15)", copied),
                    (true, "Plain", kept)
                ],
                "keeper_first: {keeper_first}"
            );
            assert_eq!(vault.items.len(), 5, "the copy went up once");

            // Someone renames and edits the copy before a third device that
            // imported the older text joins. That device finds the copy under
            // the id it would have given it, and the changes stand.
            let copy_id = end
                .iter()
                .find(|(id, ..)| id != "plain" && id.starts_with("note_"))
                .unwrap()
                .0
                .clone();
            first
                .with_conn_mut(|c| {
                    mindstream_storage_core::notes::update(
                        c,
                        mindstream_storage_core::notes::UpdateNote {
                            id: copy_id.clone(),
                            title: Some("Plain, kept".into()),
                            body: Some(format!("{copied}, and kept")),
                            parent_collection_id: None,
                            position: None,
                            tags: None,
                            yrs_state: None,
                            base_revision: None,
                        },
                    )?;
                    Ok(())
                })
                .unwrap();
            vault.push(first);
            vault.pull(second);
            let end = notes_of(first);
            assert!(end.iter().any(|(_, title, _)| title == "Plain, kept"));
            let late_dir = old_vault_with_plain(copied, copied_at);
            let late = device(&late_dir);
            vault.pull(&late);
            vault.push(&late);
            vault.pull(first);
            assert_eq!(notes_of(&late), end, "a later device agrees");
            assert_eq!(notes_of(first), end);
            assert_eq!(vault.items.len(), 5, "the later device added no item");

            ends.push(end);
            for dir in [kept_dir, copied_dir, late_dir] {
                std::fs::remove_dir_all(&dir).ok();
            }
        }
        assert_eq!(ends[0], ends[1], "the sync order changes nothing");
    }
}

/// The same text, last changed at different times on two devices, keeps the
/// later time whichever device syncs first, so a third device's text is
/// weighed against the same version either way.
#[test]
fn the_same_imported_text_keeps_its_later_time() {
    let mut ends = Vec::new();
    for later_first in [true, false] {
        let later_dir = old_vault_with_plain("Plain A", "2026-01-03T00:00:00Z");
        let earlier_dir = old_vault_with_plain("Plain A", "2026-01-01T00:00:00Z");
        let third_dir = old_vault_with_plain("Plain B", "2026-01-02T00:00:00Z");
        let later = device(&later_dir);
        let earlier = device(&earlier_dir);
        let (first, second) = if later_first {
            (&later, &earlier)
        } else {
            (&earlier, &later)
        };
        let mut vault = Vault::default();
        vault.push(first);
        vault.pull(second);
        vault.push(second);
        let third = device(&third_dir);
        vault.pull(&third);
        vault.push(&third);
        vault.pull(first);
        vault.pull(second);

        let end = notes_of(&third);
        assert_eq!(notes_of(first), end);
        assert_eq!(notes_of(second), end);
        let plain = end.iter().find(|(id, ..)| id == "plain").unwrap();
        assert_eq!(plain.2, "Plain A", "later_first: {later_first}");
        ends.push(end);
        for dir in [later_dir, earlier_dir, third_dir] {
            std::fs::remove_dir_all(&dir).ok();
        }
    }
    assert_eq!(ends[0], ends[1], "the sync order changes nothing");
}

/// Each row this device has yet to send, as (kind, id).
fn unsent(db: &Db) -> Vec<(String, Option<String>)> {
    rows(
        db,
        "SELECT 'folder', id FROM collections WHERE rev > pushed_rev
         UNION ALL SELECT 'note', id FROM notes WHERE rev > pushed_rev
         UNION ALL SELECT 'asset', id FROM assets WHERE rev > pushed_rev
         ORDER BY 1, 2",
    )
}

/// A device that imported what the server already has from the device that
/// synced first sends none of it back. A row it imported differently still
/// goes up.
#[test]
fn an_imported_row_the_server_already_has_is_not_sent_again() {
    let vault_dir = || {
        let dir = std::env::temp_dir().join(format!("ms-old-vault-sync-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        old_vault_file(&dir);
        dir
    };
    let dir = vault_dir();
    let first = device(&dir);
    let second = device(&dir);
    let mut vault = Vault::default();
    vault.push(&first);
    vault.pull(&second);
    assert_eq!(unsent(&second), [], "nothing to send");

    // Renamed offline under 0.4, never synced before the upgrade.
    let renamed = vault_dir();
    rusqlite::Connection::open(renamed.join("old.db"))
        .unwrap()
        .execute_batch(
            "UPDATE notes SET title = 'Edited offline' WHERE id = 'edited';
             UPDATE collections SET name = 'Projects, renamed';",
        )
        .unwrap();
    let third = device(&renamed);
    vault.pull(&third);
    assert_eq!(
        unsent(&third),
        [
            ("folder".to_string(), Some("folder".to_string())),
            ("note".to_string(), Some("edited".to_string()))
        ],
        "a rename the server lacks goes up"
    );
    for dir in [dir, renamed] {
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// Each device holds a tag and a plugin data entry the other lacks. Whichever
/// version keeps the note's id, the device that syncs second pushes both
/// devices' tags and plugin data with it. A different text in the other
/// version goes into a copy with that version's tags and no plugin data, so
/// a plugin such as Journal finds one note where it left its data.
#[test]
fn the_text_that_keeps_its_id_takes_both_devices_plugin_data_and_tags() {
    // (first device's text and time, second device's, the copy's tags)
    let cases = [
        (
            ("Plain A", "2026-01-01T00:00:00Z"),
            ("Plain A", "2026-01-03T00:00:00Z"),
            None,
        ),
        (
            ("Plain A", "2026-01-03T00:00:00Z"),
            ("Plain A", "2026-01-01T00:00:00Z"),
            None,
        ),
        (
            ("Plain A", "2026-01-01T00:00:00Z"),
            ("Plain B", "2026-01-03T00:00:00Z"),
            Some(["kept", "there"]),
        ),
        (
            ("Plain B", "2026-01-03T00:00:00Z"),
            ("Plain A", "2026-01-01T00:00:00Z"),
            Some(["here", "kept"]),
        ),
    ];
    for (first, second, copy_tags) in cases {
        let case = format!("{first:?} then {second:?}");
        let first_dir = old_vault_with_plain(first.0, first.1);
        let second_dir = old_vault_with_plain(second.0, second.1);
        for (dir, tag) in [(&first_dir, "there"), (&second_dir, "here")] {
            rusqlite::Connection::open(dir.join("old.db"))
                .unwrap()
                .execute("INSERT INTO note_tags VALUES ('plain', ?1)", [tag])
                .unwrap();
        }
        let first_db = device(&first_dir);
        let second_db = device(&second_dir);
        let write = |db: &Db, key: &str| {
            let outcome = db
                .with_conn_mut(|c| {
                    mindstream_storage_core::plugin_data::write(
                        c,
                        "journal",
                        "plain",
                        &[(key.to_string(), Some("true".to_string()))],
                    )
                })
                .unwrap();
            assert_eq!(
                outcome,
                mindstream_storage_core::plugin_data::WriteOutcome::Written
            );
        };
        let mut vault = Vault::default();
        vault.push(&first_db);
        write(&first_db, "there");
        vault.push(&first_db);
        write(&second_db, "here");
        vault.pull(&second_db);
        vault.push(&second_db);

        let (kept, copied) = if first.1 > second.1 {
            (first, second)
        } else {
            (second, first)
        };
        let item = vault.items.iter().find(|item| item.2 == "plain").unwrap();
        let payload: NotePayload = rmp_serde::from_slice(&item.3).unwrap();
        assert_eq!(payload.body, kept.0, "{case}");
        assert_eq!(
            payload.modified,
            mindstream_storage_core::time::from_rfc3339(kept.1).unwrap(),
            "{case}: the later time keeps the id"
        );
        assert_eq!(
            tags_crdt::tags(&payload.tags_state),
            ["here", "kept", "there"],
            "{case}"
        );
        let entries = yrs_doc::plugin_data(&payload.plugin_data_state, "journal");
        assert_eq!(
            entries.keys().map(String::as_str).collect::<Vec<_>>(),
            ["here", "there"],
            "{case}"
        );
        let plain = second_db
            .with_conn(|c| mindstream_storage_core::notes::load(c, "plain"))
            .unwrap();
        assert_eq!(plain.summary.tags, ["here", "kept", "there"], "{case}");

        let copy_id = old_vault::conflict_copy_id("plain", copied.0);
        let copy = second_db
            .with_conn(|c| mindstream_storage_core::notes::load(c, &copy_id))
            .ok();
        assert_eq!(
            copy.map(|copy| copy.summary.tags),
            copy_tags.map(|tags| tags.map(String::from).to_vec()),
            "{case}"
        );
        let copy_plugin_data: Vec<Option<Vec<u8>>> = second_db
            .with_conn(|c| {
                Ok(
                    c.prepare("SELECT plugin_data_state FROM notes WHERE id = ?1")?
                        .query_map([&copy_id], |r| r.get(0))?
                        .collect::<rusqlite::Result<_>>()?,
                )
            })
            .unwrap();
        assert!(
            copy_plugin_data.iter().all(Option::is_none),
            "{case}: the copy carries no plugin data"
        );
        for dir in [first_dir, second_dir] {
            std::fs::remove_dir_all(&dir).ok();
        }
    }
}

/// Both imports hold the tag `kept` and the same Journal entry, and the
/// server's version keeps the id. Once the first device removes both, a pull
/// on the second leaves them removed: the meeting put up whatever the server
/// lacked of them.
#[test]
fn what_both_imports_held_stays_removed_after_the_meeting() {
    let first_dir = old_vault_with_plain("Plain A", "2026-01-01T00:00:00Z");
    let second_dir = old_vault_with_plain("Plain A", "2026-01-01T00:00:00Z");
    let first = device(&first_dir);
    let second = device(&second_dir);
    let day = |db: &Db, value: Option<&str>| {
        db.with_conn_mut(|c| {
            mindstream_storage_core::plugin_data::write(
                c,
                "journal",
                "plain",
                &[("day".to_string(), value.map(str::to_string))],
            )
        })
        .unwrap();
    };
    let mut vault = Vault::default();
    vault.push(&first);
    day(&first, Some("\"2026-01-01\""));
    vault.push(&first);
    day(&second, Some("\"2026-01-01\""));
    vault.pull(&second);
    vault.push(&second);
    vault.pull(&first);

    untag(&first);
    day(&first, None);
    vault.push(&first);
    vault.pull(&second);

    let plain = second
        .with_conn(|c| mindstream_storage_core::notes::load(c, "plain"))
        .unwrap();
    assert!(plain.summary.tags.is_empty(), "{:?}", plain.summary.tags);
    let state: Option<Vec<u8>> = second
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT plugin_data_state FROM notes WHERE id = 'plain'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(
        yrs_doc::plugin_data(&state.unwrap_or_default(), "journal").is_empty(),
        "the day stays removed"
    );
    for dir in [first_dir, second_dir] {
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// Both imports share the tag's insertion, from the old vault's tag state or,
/// without one, from starting the same list. A removal pushed before the
/// second device's first sync stands.
#[test]
fn a_tag_removed_before_the_meeting_stays_removed() {
    for with_state in [true, false] {
        a_tag_removed_before_the_meeting_stays_removed_with(with_state);
    }
}

fn a_tag_removed_before_the_meeting_stays_removed_with(with_state: bool) {
    let state = with_state.then(|| tags_crdt::init(&["kept".to_string()]));
    let dirs = [0, 1].map(|_| {
        let dir = old_vault_with_plain("Plain A", "2026-01-01T00:00:00Z");
        rusqlite::Connection::open(dir.join("old.db"))
            .unwrap()
            .execute(
                "UPDATE notes SET tags_state = ?1 WHERE id = 'plain'",
                [&state],
            )
            .unwrap();
        dir
    });
    let first = device(&dirs[0]);
    let second = device(&dirs[1]);
    let mut vault = Vault::default();
    vault.push(&first);
    untag(&first);
    vault.push(&first);
    vault.pull(&second);
    vault.push(&second);

    let plain = second
        .with_conn(|c| mindstream_storage_core::notes::load(c, "plain"))
        .unwrap();
    assert!(plain.summary.tags.is_empty(), "{:?}", plain.summary.tags);
    let item = vault.items.iter().find(|item| item.2 == "plain").unwrap();
    let payload: NotePayload = rmp_serde::from_slice(&item.3).unwrap();
    assert!(tags_crdt::tags(&payload.tags_state).is_empty());
    for dir in dirs {
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// An old vault whose editor note `edited` holds `tags` in `note_tags` only,
/// as a note tagged before 0.4 kept tag states and untouched since.
fn old_vault_with_stateless_tags(tags: &[&str]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ms-old-vault-sync-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    old_vault_file(&dir);
    let old = rusqlite::Connection::open(dir.join("old.db")).unwrap();
    for tag in tags {
        old.execute("INSERT INTO note_tags VALUES ('edited', ?1)", [tag])
            .unwrap();
    }
    dir
}

fn tags_of(db: &Db, id: &str) -> Vec<String> {
    db.with_conn(|c| mindstream_storage_core::notes::load(c, id))
        .unwrap()
        .summary
        .tags
}

/// The first device's import held the editor note's tag in a 0.4 state, the
/// second's without one. The second device's first sync sends nothing back.
#[test]
fn a_stateless_tag_the_server_shows_is_not_sent_again() {
    let dirs = [0, 1].map(|_| old_vault_with_stateless_tags(&["kept"]));
    let state = tags_crdt::apply_full_list(&tags_crdt::init(&[]), &[], &["kept".to_string()]);
    rusqlite::Connection::open(dirs[0].join("old.db"))
        .unwrap()
        .execute(
            "UPDATE notes SET tags_state = ?1 WHERE id = 'edited'",
            [&state],
        )
        .unwrap();
    let first = device(&dirs[0]);
    let second = device(&dirs[1]);
    let mut vault = Vault::default();
    vault.push(&first);
    vault.pull(&second);
    assert_eq!(unsent(&second), []);
    assert_eq!(tags_of(&second, "edited"), ["kept"]);
    for dir in dirs {
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// Two imports of an editor note whose tags had no state, each with a tag the
/// other lacks: both devices end with both.
#[test]
fn an_editor_note_imported_with_different_tags_keeps_both() {
    let dirs = [
        old_vault_with_stateless_tags(&["kept", "there"]),
        old_vault_with_stateless_tags(&["kept", "here"]),
    ];
    let first = device(&dirs[0]);
    let second = device(&dirs[1]);
    let mut vault = Vault::default();
    vault.push(&first);
    vault.pull(&second);
    vault.push(&second);
    vault.pull(&first);
    for db in [&first, &second] {
        assert_eq!(tags_of(db, "edited"), ["here", "kept", "there"]);
    }
    for dir in dirs {
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// Both imports hold the tag `kept` without a state. The first device
/// removes it after its first sync, and it stays removed whether or not the
/// second device edited the note's tags before its own.
#[test]
fn a_tag_removed_on_the_first_device_stays_removed_on_the_second() {
    for (added, end) in [(None, &[][..]), (Some("here"), &["here"][..])] {
        let dirs = [0, 1].map(|_| old_vault_with_stateless_tags(&["kept"]));
        let first = device(&dirs[0]);
        let second = device(&dirs[1]);
        let mut vault = Vault::default();
        vault.push(&first);
        set_tags(&first, "edited", &[]);
        vault.push(&first);
        if let Some(added) = added {
            set_tags(&second, "edited", &["kept", added]);
        }
        vault.pull(&second);
        vault.push(&second);
        vault.pull(&first);
        for db in [&first, &second] {
            assert_eq!(tags_of(db, "edited"), end, "{added:?}");
        }
        for dir in dirs {
            std::fs::remove_dir_all(&dir).ok();
        }
    }
}

/// A pull that stopped after it made a copy, then the copy edited here before
/// the next pull brought the same copy from the server: the edit stays.
#[test]
fn an_edit_to_a_copy_made_here_survives_the_copy_from_the_server() {
    let kept_dir = old_vault_with_plain("Plain, edited offline", "2026-02-01T00:00:00Z");
    let copied_dir = old_vault_with_plain("Plain, as last synced", "2026-01-15T09:00:00Z");
    let keeper = device(&kept_dir);
    let other = device(&copied_dir);
    let mut vault = Vault::default();
    vault.push(&keeper);
    vault.pull(&other);
    vault.push(&other);

    let late_dir = old_vault_with_plain("Plain, as last synced", "2026-01-15T09:00:00Z");
    let late = device(&late_dir);
    vault.pull_rows(&late, |row| row == "plain");
    let copy = notes_of(&late)
        .into_iter()
        .find(|(_, title, _)| title.starts_with("Plain ("))
        .unwrap()
        .0;
    edit(&late, &copy, None, "Plain, as last synced, edited here");
    vault.pull(&late);

    let bodies: Vec<String> = notes_of(&late).into_iter().map(|note| note.2).collect();
    assert!(
        bodies
            .iter()
            .any(|body| body == "Plain, as last synced, edited here"),
        "{bodies:?}"
    );
    assert!(
        bodies.iter().any(|body| body == "Plain, as last synced"),
        "{bodies:?}"
    );
    for dir in [kept_dir, copied_dir, late_dir] {
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// A member's device under 0.4: `folder` was shared with it, `plain` sat in
/// it, and a note of the member's own, `private`, sat outside it.
fn member_vault() -> std::path::PathBuf {
    let dir = old_vault_with_plain("Plain, as the member had it", "2026-01-01T00:00:00Z");
    rusqlite::Connection::open(dir.join("old.db"))
        .unwrap()
        .execute_batch(
            "UPDATE collections SET share_id = 'old-share', shared_role = 'read_write',
                    shared_owner = 'owner' WHERE id = 'folder';
             UPDATE notes SET parent_collection_id = 'folder' WHERE id = 'plain';",
        )
        .unwrap();
    dir
}

/// The member's device after its first sync: imported, every row in its vault,
/// and a note it wrote into the copy since.
fn member(dir: &std::path::Path) -> (Db, Vault) {
    let db = device(dir);
    db.with_conn(|c| {
        c.execute_batch(
            "INSERT INTO notes (id, parent_collection_id, title, body, created, modified)
             VALUES ('added', 'folder', 'Added', 'Written in the copy', 1, 1),
                    ('private', NULL, 'Private', 'Not shared', 1, 1);",
        )?;
        Ok(())
    })
    .unwrap();
    let mut vault = Vault::default();
    vault.push(&db);
    (db, vault)
}

/// Shared folder items: uid, kind, row and payload.
type Items = Vec<(String, &'static str, String, Vec<u8>)>;

/// The owner's shared folder: the member's `rows` as `vault` has them, with
/// `plain` as `body`, each item coming from the owner's own vault.
fn owner_items(vault: &Vault, rows: &[&str], body: &str) -> Items {
    let from = |uid: &str| {
        Some(Link {
            space: "owner-vault".into(),
            uid: format!("owner-{uid}"),
        })
    };
    vault
        .items
        .iter()
        .filter(|item| rows.contains(&item.2.as_str()))
        .map(|(uid, kind, row, payload, _)| {
            let payload = match *kind {
                "folder" => {
                    let mut p: FolderPayload = rmp_serde::from_slice(payload).unwrap();
                    p.came_from = from(uid);
                    rmp_serde::to_vec_named(&p).unwrap()
                }
                "note" => {
                    let mut p: NotePayload = rmp_serde::from_slice(payload).unwrap();
                    p.came_from = from(uid);
                    if row == "plain" {
                        p.body = body.into();
                        p.modified = 1_800_000_000_000;
                    }
                    rmp_serde::to_vec_named(&p).unwrap()
                }
                _ => payload.clone(),
            };
            (format!("shared-{uid}"), *kind, row.clone(), payload)
        })
        .collect()
}

/// Pull `items` from the shared folder `space`. Returns the rows whose item
/// was applied.
fn pull_shared(db: &Db, space: &str, items: &Items, writable: bool) -> Vec<String> {
    let mut done = Vec::new();
    for kind in ["folder", "note", "asset"] {
        for (uid, _, row, payload) in items.iter().filter(|item| item.1 == kind) {
            let etag = format!("{uid}-1");
            let applied = match kind {
                "folder" => {
                    let payload: FolderPayload = rmp_serde::from_slice(payload).unwrap();
                    claim_folder(db, payload, uid, &etag, Some(space), writable)
                        .unwrap()
                        .done()
                }
                "note" => {
                    let payload: NotePayload = rmp_serde::from_slice(payload).unwrap();
                    claim_note(db, &payload, uid, &etag, Some(space), writable)
                        .unwrap()
                        .done()
                }
                _ => {
                    let payload: AssetPayload = rmp_serde::from_slice(payload).unwrap();
                    matches!(
                        apply_asset_payload(db, &payload, uid, &etag, Some(space)).unwrap(),
                        ApplyAssetOutcome::Applied(_)
                    )
                }
            };
            if applied {
                done.push(row.clone());
            }
        }
    }
    done.sort();
    done
}

/// Where a row is: id, space, parent, live item and the items being deleted.
type Place = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// Where each row is.
fn places(db: &Db) -> Vec<Place> {
    db.with_conn(|c| {
        Ok(c.prepare(
            "SELECT id, space_id, parent_collection_id,
                    (SELECT uid FROM sync_items WHERE row_id = r.id AND state = 'live'),
                    (SELECT group_concat(uid) FROM sync_items
                      WHERE row_id = r.id AND state = 'retiring')
               FROM (SELECT id, space_id, parent_collection_id FROM notes
                     UNION ALL SELECT id, space_id, parent_collection_id FROM collections
                     UNION ALL SELECT id, space_id, owning_note_id FROM assets) r
              WHERE id NOT LIKE 'note_%' ORDER BY id",
        )?
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

/// The conflict copies: body, space and folder.
fn copies(db: &Db) -> Vec<(String, String, Option<String>)> {
    db.with_conn(|c| {
        Ok(c.prepare(
            "SELECT body, space_id, parent_collection_id FROM notes WHERE id LIKE 'note_%'",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

/// A member's copy of a folder shared under 0.4 becomes the folder its owner
/// shares again, under the same ids. The member's vault items for it go, a
/// text of the member's that differs stays as a copy beside the note, and
/// what the member wrote into the copy since the import stays theirs.
#[test]
fn a_member_s_copy_of_a_folder_shared_again_becomes_the_shared_folder() {
    let dir = member_vault();
    let (db, vault) = member(&dir);
    db.with_conn(|c| {
        spaces::share_for_tests(c, "space", Some("read_write"), Some("owner"), false)?;
        old_vault::share_met(c, "space", "folder")
    })
    .unwrap();
    let items = owner_items(
        &vault,
        &["folder", "edited", "plain", "asset_1"],
        "Plain, as the owner has it",
    );
    assert_eq!(
        pull_shared(&db, "space", &items, true),
        ["asset_1", "edited", "folder", "plain"]
    );
    db.with_conn(|c| old_vault::settle_share(c, "space"))
        .unwrap();

    let item = |row: &str| vault.items.iter().find(|i| i.2 == row).unwrap().0.clone();
    let shared = |row: &str, parent: Option<&str>| {
        (
            row.to_string(),
            "space".to_string(),
            parent.map(str::to_string),
            Some(format!("shared-{}", item(row))),
            Some(item(row)),
        )
    };
    assert_eq!(
        places(&db),
        [
            (
                "added".to_string(),
                "vault".to_string(),
                None,
                Some(item("added")),
                None
            ),
            shared("asset_1", Some("plain")),
            shared("edited", Some("folder")),
            shared("folder", None),
            shared("plain", Some("folder")),
            (
                "private".to_string(),
                "vault".to_string(),
                None,
                Some(item("private")),
                None
            ),
        ]
    );
    let plain = db
        .with_conn(|c| mindstream_storage_core::notes::load(c, "plain"))
        .unwrap();
    assert_eq!(plain.body, "Plain, as the owner has it");
    assert_eq!(
        copies(&db),
        [(
            "Plain, as the member had it".to_string(),
            "space".to_string(),
            Some("folder".to_string())
        )]
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// A member who may only read takes the owner's version, and a text of
/// their own that differs stays theirs, at the top of the vault.
#[test]
fn a_read_only_member_keeps_a_different_text_in_the_vault() {
    let dir = member_vault();
    let (db, vault) = member(&dir);
    db.with_conn(|c| {
        spaces::share_for_tests(c, "space", Some("read_only"), Some("owner"), false)?;
        old_vault::share_met(c, "space", "folder")
    })
    .unwrap();
    let items = owner_items(
        &vault,
        &["folder", "edited", "plain"],
        "Plain, as the owner has it",
    );
    assert_eq!(
        pull_shared(&db, "space", &items, false),
        ["edited", "folder", "plain"]
    );
    assert_eq!(
        copies(&db),
        [(
            "Plain, as the member had it".to_string(),
            "vault".to_string(),
            None
        )]
    );
    let plain = db
        .with_conn(|c| mindstream_storage_core::notes::load(c, "plain"))
        .unwrap();
    assert_eq!(plain.body, "Plain, as the owner has it");
    std::fs::remove_dir_all(&dir).ok();
}

/// Only the first shared folder that names the imported folder as its top
/// may take vault rows, and only rows still inside that folder. A second
/// shared folder naming the same top gets nothing, and neither does a row
/// outside the folder.
#[test]
fn only_the_folder_shared_again_takes_vault_rows() {
    let dir = member_vault();
    let (db, vault) = member(&dir);
    let items = owner_items(&vault, &["folder", "edited", "plain", "private"], "Plain");

    // Before any shared folder named it, nothing is taken.
    db.with_conn(|c| {
        spaces::share_for_tests(c, "first", Some("read_write"), Some("owner"), false)?;
        spaces::share_for_tests(c, "second", Some("read_write"), Some("other"), false)?;
        Ok(())
    })
    .unwrap();
    assert!(pull_shared(&db, "first", &items, true).is_empty());

    // The first to name it has it; the second does not.
    db.with_conn(|c| {
        old_vault::share_met(c, "first", "folder")?;
        old_vault::share_met(c, "second", "folder")
    })
    .unwrap();
    // A row moved out of the folder since the import is the member's own.
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET parent_collection_id = NULL WHERE id = 'edited'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(pull_shared(&db, "second", &items, true).is_empty());
    assert_eq!(pull_shared(&db, "first", &items, true), ["folder", "plain"]);
    std::fs::remove_dir_all(&dir).ok();
}

/// A device that accepts before its own first sync has nothing in the vault
/// yet. The shared folder takes its copy all the same, notes included,
/// whether the member may write or only read.
#[test]
fn a_member_that_never_synced_takes_the_shared_folder_too() {
    let dir = member_vault();
    let (_, vault) = member(&dir);
    let items = owner_items(
        &vault,
        &["folder", "edited", "plain"],
        "Plain, as the member had it",
    );
    for writable in [true, false] {
        let db = device(&dir);
        db.with_conn(|c| {
            let role = if writable { "read_write" } else { "read_only" };
            spaces::share_for_tests(c, "space", Some(role), Some("owner"), false)?;
            old_vault::share_met(c, "space", "folder")
        })
        .unwrap();
        assert_eq!(
            pull_shared(&db, "space", &items, writable),
            ["edited", "folder", "plain"],
            "writable: {writable}"
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A pull of the shared folder that stops after the folder itself was taken
/// leaves the copy's notes in the vault under it. The carry that sends rows
/// to their folder's space must not take them before the shared folder's
/// pull has settled which of them it has, and losing the shared folder then
/// must not delete them with it.
#[test]
fn an_unfinished_pull_of_the_shared_folder_carries_nothing_into_it() {
    let dir = member_vault();
    let (db, vault) = member(&dir);
    db.with_conn(|c| {
        spaces::share_for_tests(c, "space", Some("read_write"), Some("owner"), false)?;
        old_vault::share_met(c, "space", "folder")
    })
    .unwrap();
    let items = owner_items(&vault, &["folder"], "");
    assert_eq!(pull_shared(&db, "space", &items, true), ["folder"]);
    db.with_conn_mut(follow_parent_space).unwrap();
    let in_vault = rows(
        &db,
        "SELECT id, space_id FROM notes WHERE id IN ('added', 'plain') ORDER BY id",
    );
    let expected = [
        ("added".to_string(), Some("vault".to_string())),
        ("plain".to_string(), Some("vault".to_string())),
    ];
    assert_eq!(in_vault, expected);

    // Taken away before the next sync: the vault's rows stay.
    crate::sharing::purge_local_scope(&db, "space").unwrap();
    let kept = rows(
        &db,
        "SELECT id, space_id FROM notes WHERE id IN ('added', 'plain') ORDER BY id",
    );
    assert_eq!(kept, expected);
    std::fs::remove_dir_all(&dir).ok();
}

/// A member who wrote into an imported editor document since the owner last
/// saw it keeps that text, in the document and in the note's text, when the
/// shared folder takes the note.
#[test]
fn a_member_s_addition_to_an_editor_document_stays_in_its_text() {
    let dir = member_vault();
    let (db, vault) = member(&dir);
    let base = yrs_doc::editor_state_for_tests(BASE);
    let mine = format!("{BASE}\n\nMINE");
    edit(
        &db,
        "edited",
        Some(yrs_doc::append_editor_block_for_tests(
            &base, 503, "MINE", None,
        )),
        &mine,
    );
    db.with_conn(|c| {
        spaces::share_for_tests(c, "space", Some("read_write"), Some("owner"), false)?;
        old_vault::share_met(c, "space", "folder")
    })
    .unwrap();
    let items = owner_items(&vault, &["folder", "edited"], "");
    assert_eq!(
        pull_shared(&db, "space", &items, true),
        ["edited", "folder"]
    );
    let note = db
        .with_conn(|c| mindstream_storage_core::notes::load(c, "edited"))
        .unwrap();
    assert!(yrs_doc::live_strings(&note.yrs_state).contains("MINE"));
    assert_eq!(note.body, format!("{mine}\n"), "as the editor writes it");
    std::fs::remove_dir_all(&dir).ok();
}

/// An item of the shared folder that sits in a folder the member's vault
/// holds outside the copy, such as one the member moved out, stays the
/// owner's: the member's row is not attached to a folder of the vault.
#[test]
fn an_item_in_a_folder_the_member_moved_out_is_not_taken() {
    let dir = member_vault();
    let (db, vault) = member(&dir);
    db.with_conn(|c| {
        c.execute_batch(
            "INSERT INTO collections (id, name, created, modified)
             VALUES ('moved_out', 'Moved out', 1, 1);",
        )?;
        spaces::share_for_tests(c, "space", Some("read_write"), Some("owner"), false)?;
        old_vault::share_met(c, "space", "folder")
    })
    .unwrap();
    let mut items = owner_items(&vault, &["folder", "plain"], "Plain");
    for item in items.iter_mut().filter(|item| item.2 == "plain") {
        let mut payload: NotePayload = rmp_serde::from_slice(&item.3).unwrap();
        payload.parent_folder_id = Some("moved_out".into());
        item.3 = rmp_serde::to_vec_named(&payload).unwrap();
    }
    assert_eq!(pull_shared(&db, "space", &items, true), ["folder"]);
    std::fs::remove_dir_all(&dir).ok();
}

/// The owner deletes the shared folder's top while the member's own note
/// still waits in it, as after a pull that stopped: the note stays.
#[test]
fn a_shared_folder_deleted_over_a_member_s_note_keeps_the_note() {
    let dir = member_vault();
    let (db, vault) = member(&dir);
    db.with_conn(|c| {
        spaces::share_for_tests(c, "space", Some("read_write"), Some("owner"), false)?;
        old_vault::share_met(c, "space", "folder")
    })
    .unwrap();
    let items = owner_items(&vault, &["folder"], "");
    assert_eq!(pull_shared(&db, "space", &items, true), ["folder"]);
    db.with_conn(|c| {
        c.execute("UPDATE notes SET rev = rev + 1 WHERE id = 'added'", [])?;
        apply_remote_delete(
            c,
            "collections",
            &items[0].0,
            Some("space"),
            &Fate::for_good(),
        )
    })
    .unwrap();
    assert!(rows(&db, "SELECT id, NULL FROM collections WHERE id = 'folder'").is_empty());
    let kept = rows(
        &db,
        "SELECT id, parent_collection_id FROM notes WHERE id IN ('added', 'plain') ORDER BY id",
    );
    assert_eq!(
        kept,
        [("added".to_string(), None), ("plain".to_string(), None)]
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// Folders of the shared folder come in any order. One that comes before the
/// folder it is in is taken all the same.
#[test]
fn a_folder_that_comes_before_its_parent_is_taken() {
    let dir = member_vault();
    rusqlite::Connection::open(dir.join("old.db"))
        .unwrap()
        .execute_batch(
            "INSERT INTO collections (id, parent_collection_id, name, created, modified)
             VALUES ('a', 'folder', 'A', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                    ('b', 'a', 'B', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
        )
        .unwrap();
    let db = open_memory_for_tests();
    db.with_conn(|c| old_vault::mark_pending(c, "old.db"))
        .unwrap();
    import(&db, &dir).unwrap().unwrap();
    let mut vault = Vault::default();
    vault.push(&db);
    db.with_conn(|c| {
        spaces::share_for_tests(c, "space", Some("read_write"), Some("owner"), false)?;
        old_vault::share_met(c, "space", "folder")
    })
    .unwrap();
    let mut items = owner_items(&vault, &["folder", "a", "b"], "");
    items.sort_by_key(|item| std::cmp::Reverse(item.2.clone()));
    assert_eq!(
        pull_shared(&db, "space", &items, true),
        ["a", "b", "folder"]
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// An attachment of a note the shared folder takes moves with it, under its
/// id. A copy stays in the vault only while a private note shows it too.
#[test]
fn an_attachment_follows_its_note_into_the_shared_folder() {
    const BODY: &str = "Plain ![x](asset:mindstream/asset_1)";
    for private_shows_it in [false, true] {
        let dir = old_vault_with_plain(BODY, "2026-01-01T00:00:00Z");
        rusqlite::Connection::open(dir.join("old.db"))
            .unwrap()
            .execute_batch(
                "UPDATE collections SET share_id = 'old-share', shared_role = 'read_write',
                        shared_owner = 'owner' WHERE id = 'folder';
                 UPDATE notes SET parent_collection_id = 'folder' WHERE id = 'plain';",
            )
            .unwrap();
        let (db, vault) = member(&dir);
        if private_shows_it {
            edit(&db, "private", None, "Mine ![x](asset:mindstream/asset_1)");
        }
        db.with_conn(|c| {
            spaces::share_for_tests(c, "space", Some("read_write"), Some("owner"), false)?;
            old_vault::share_met(c, "space", "folder")
        })
        .unwrap();
        let items = owner_items(&vault, &["folder", "plain", "asset_1"], BODY);
        assert_eq!(
            pull_shared(&db, "space", &items, true),
            ["asset_1", "folder", "plain"]
        );
        let assets = rows(
            &db,
            "SELECT space_id, owning_note_id FROM assets WHERE id = 'asset_1' ORDER BY space_id",
        );
        let mut want = vec![("space".to_string(), Some("plain".to_string()))];
        if private_shows_it {
            want.push(("vault".to_string(), Some("private".to_string())));
        }
        assert_eq!(assets, want, "private_shows_it: {private_shows_it}");
        let plain = db
            .with_conn(|c| mindstream_storage_core::notes::load(c, "plain"))
            .unwrap();
        assert_eq!(plain.body, BODY);
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// A rename the device that synced first made after its import is a later
/// version of the name than the one the other device imported, and stays.
#[test]
fn a_rename_made_after_the_import_survives_the_other_device_s_first_sync() {
    let dir = std::env::temp_dir().join(format!("ms-old-vault-sync-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    old_vault_file(&dir);
    let first = device(&dir);
    let second = device(&dir);
    first
        .with_conn_mut(|c| {
            mindstream_storage_core::notes::update(
                c,
                mindstream_storage_core::notes::UpdateNote {
                    id: "edited".into(),
                    title: Some("Renamed".into()),
                    body: None,
                    parent_collection_id: None,
                    position: None,
                    tags: None,
                    yrs_state: None,
                    base_revision: None,
                },
            )?;
            mindstream_storage_core::collections::update(
                c,
                mindstream_storage_core::collections::UpdateCollection {
                    id: "folder".into(),
                    name: Some("Projects, renamed".into()),
                    parent_collection_id: None,
                    position: None,
                },
            )?;
            Ok(())
        })
        .unwrap();
    let mut vault = Vault::default();
    vault.push(&first);
    vault.pull(&second);
    assert_eq!(unsent(&second), [], "nothing to send");
    vault.push(&second);
    vault.pull(&first);
    let names = "SELECT title, NULL FROM notes WHERE id = 'edited'
                 UNION ALL SELECT name, NULL FROM collections";
    for db in [&first, &second] {
        assert_eq!(
            rows(db, names),
            [
                ("Renamed".to_string(), None),
                ("Projects, renamed".to_string(), None)
            ]
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A move the other device made after its import and the rename the device
/// that synced first made later both stand.
#[test]
fn a_move_made_after_the_import_and_a_later_rename_on_the_server_both_stand() {
    let dir = std::env::temp_dir().join(format!("ms-old-vault-sync-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    old_vault_file(&dir);
    let first = device(&dir);
    let second = device(&dir);
    let inbox = second
        .with_conn_mut(|c| {
            let inbox = mindstream_storage_core::collections::create(
                c,
                mindstream_storage_core::collections::CreateCollection {
                    name: "Inbox".into(),
                    parent_collection_id: None,
                },
            )?;
            mindstream_storage_core::collections::update(
                c,
                mindstream_storage_core::collections::UpdateCollection {
                    id: "folder".into(),
                    name: None,
                    parent_collection_id: Some(Some(inbox.id.clone())),
                    position: None,
                },
            )?;
            mindstream_storage_core::notes::update(
                c,
                mindstream_storage_core::notes::UpdateNote {
                    id: "edited".into(),
                    title: None,
                    body: None,
                    parent_collection_id: Some(None),
                    position: None,
                    tags: None,
                    yrs_state: None,
                    base_revision: None,
                },
            )?;
            // Before the rename on the other device.
            c.execute_batch(
                "UPDATE notes SET modified = modified - 1000 WHERE id = 'edited';
                 UPDATE collections SET modified = modified - 1000 WHERE id = 'folder';",
            )?;
            Ok(inbox.id)
        })
        .unwrap();
    first
        .with_conn_mut(|c| {
            mindstream_storage_core::notes::update(
                c,
                mindstream_storage_core::notes::UpdateNote {
                    id: "edited".into(),
                    title: Some("Renamed".into()),
                    body: None,
                    parent_collection_id: None,
                    position: None,
                    tags: None,
                    yrs_state: None,
                    base_revision: None,
                },
            )?;
            mindstream_storage_core::collections::update(
                c,
                mindstream_storage_core::collections::UpdateCollection {
                    id: "folder".into(),
                    name: Some("Projects, renamed".into()),
                    parent_collection_id: None,
                    position: None,
                },
            )?;
            Ok(())
        })
        .unwrap();
    let mut vault = Vault::default();
    vault.push(&first);
    vault.pull(&second);
    vault.push(&second);
    // Twice: `Inbox` comes after the folder it holds, and this pull has no
    // `repair_folder_parents` pass.
    vault.pull(&first);
    vault.pull(&first);
    let places = "SELECT id, parent_collection_id FROM notes WHERE id = 'edited'
                  UNION ALL SELECT id, parent_collection_id FROM collections WHERE id = 'folder'";
    for (name, db) in [("first", &first), ("second", &second)] {
        assert_eq!(
            rows(db, places),
            [
                ("edited".to_string(), None),
                ("folder".to_string(), Some(inbox.clone()))
            ],
            "{name}"
        );
        let names = "SELECT title, NULL FROM notes WHERE id = 'edited'
                     UNION ALL SELECT name, NULL FROM collections WHERE id = 'folder'";
        assert_eq!(
            rows(db, names),
            [
                ("Renamed".to_string(), None),
                ("Projects, renamed".to_string(), None)
            ],
            "{name}"
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

// ---------- a rename and a move before the first meeting ----------

/// A temp dir holding the old vault of `old_vault_file` with a second
/// folder, `archive`, to move rows into.
fn old_vault_with_archive() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ms-old-vault-sync-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    old_vault_file(&dir);
    rusqlite::Connection::open(dir.join("old.db"))
        .unwrap()
        .execute(
            "INSERT INTO collections (id, name, created, modified, etebase_uid)
             VALUES ('archive', 'Archive', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'u1')",
            [],
        )
        .unwrap();
    dir
}

fn imported(dir: &std::path::Path) -> Db {
    let db = open_memory_for_tests();
    db.with_conn(|c| old_vault::mark_pending(c, "old.db"))
        .unwrap();
    let outcome = import(&db, dir).unwrap().unwrap();
    assert!(matches!(outcome, Outcome::Imported { .. }), "{outcome:?}");
    db
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Change {
    Rename(&'static str),
    Move,
    Trash,
}

/// Make `change` to the editor note `edited`, the body-only note `plain`
/// and the folder `folder`. A move takes `edited` out of `folder` and puts
/// `plain` and `folder` into `archive`. A rename appends `suffix` to each
/// name.
fn change(db: &Db, change: Change) {
    use mindstream_storage_core::{collections, notes};
    db.with_conn_mut(|c| {
        for (id, title, to) in [
            ("edited", "Edited", None),
            ("plain", "Plain", Some("archive")),
        ] {
            let mut update = notes::UpdateNote {
                id: id.into(),
                title: None,
                body: None,
                parent_collection_id: None,
                position: None,
                tags: None,
                yrs_state: None,
                base_revision: None,
            };
            match change {
                Change::Rename(suffix) => update.title = Some(format!("{title}{suffix}")),
                Change::Move => update.parent_collection_id = Some(to.map(str::to_string)),
                Change::Trash => {
                    notes::trash(c, id)?;
                    continue;
                }
            }
            notes::update(c, update)?;
        }
        let mut update = collections::UpdateCollection {
            id: "folder".into(),
            name: None,
            parent_collection_id: None,
            position: None,
        };
        match change {
            Change::Rename(suffix) => update.name = Some(format!("Projects{suffix}")),
            Change::Move => update.parent_collection_id = Some(Some("archive".into())),
            Change::Trash => {
                mindstream_storage_core::tree_batch::trash_row(
                    c,
                    "collections",
                    "folder",
                    mindstream_storage_core::time::now_ms(),
                )?;
                return Ok(());
            }
        }
        collections::update(c, update)?;
        Ok(())
    })
    .unwrap();
}

/// Date what was changed on `db` a minute earlier, so that the other
/// device's change is the later one.
fn earlier(db: &Db) {
    db.with_conn(|c| {
        c.execute_batch(
            "UPDATE notes SET modified = modified - 60000,
                              moved_at = MAX(moved_at - 60000, 0),
                              trashed_at = trashed_at - 60000
              WHERE id IN ('edited', 'plain');
             UPDATE collections SET modified = modified - 60000,
                                    moved_at = MAX(moved_at - 60000, 0),
                                    trashed_at = trashed_at - 60000
              WHERE id = 'folder';",
        )?;
        Ok(())
    })
    .unwrap();
}

/// `first_change` on the device that syncs first and `second_change` on the
/// other, the earlier of the two `first_earlier` says, then both sync.
fn meet(
    dir: &std::path::Path,
    first_change: Change,
    second_change: Change,
    first_earlier: bool,
) -> [Db; 2] {
    let first = imported(dir);
    let second = imported(dir);
    let (early, late) = if first_earlier {
        ((&first, first_change), (&second, second_change))
    } else {
        ((&second, second_change), (&first, first_change))
    };
    change(early.0, early.1);
    earlier(early.0);
    change(late.0, late.1);
    let mut vault = Vault::default();
    vault.push(&first);
    vault.pull(&second);
    vault.push(&second);
    vault.pull(&first);
    [first, second]
}

/// Each row as (id, name, folder, trashed).
fn placed(db: &Db) -> Vec<(String, String, Option<String>, bool)> {
    db.with_conn(|c| {
        Ok(c.prepare(
            "SELECT id, title, parent_collection_id, trashed_at IS NOT NULL FROM notes
             UNION ALL
             SELECT id, name, parent_collection_id, trashed_at IS NOT NULL FROM collections
             ORDER BY 1",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

fn row(
    id: &str,
    name: &str,
    folder: Option<&str>,
    trashed: bool,
) -> (String, String, Option<String>, bool) {
    (id.into(), name.into(), folder.map(str::to_string), trashed)
}

/// One device renames a note, a body-only note and a folder after the
/// import, the other moves or trashes them, both before either met the
/// server. Both changes stand on both devices, whichever device syncs first
/// and whichever change came later.
#[test]
fn a_rename_and_a_move_made_apart_before_the_first_meeting_both_stand() {
    let dir = old_vault_with_archive();
    let rename = Change::Rename(", renamed");
    for place in [Change::Move, Change::Trash] {
        let expected = if place == Change::Move {
            [
                row("archive", "Archive", None, false),
                row("edited", "Edited, renamed", None, false),
                row("folder", "Projects, renamed", Some("archive"), false),
                row("plain", "Plain, renamed", Some("archive"), false),
            ]
        } else {
            [
                row("archive", "Archive", None, false),
                row("edited", "Edited, renamed", Some("folder"), true),
                row("folder", "Projects, renamed", None, true),
                row("plain", "Plain, renamed", None, true),
            ]
        };
        for renamed_first in [true, false] {
            for rename_earlier in [true, false] {
                let (first_change, second_change) = if renamed_first {
                    (rename, place)
                } else {
                    (place, rename)
                };
                let first_earlier = renamed_first == rename_earlier;
                let devices = meet(&dir, first_change, second_change, first_earlier);
                for (name, db) in ["first", "second"].into_iter().zip(&devices) {
                    assert_eq!(
                        placed(db),
                        expected,
                        "{place:?}, renamed on the device that syncs {}, rename {}: {name}",
                        if renamed_first { "first" } else { "second" },
                        if rename_earlier { "earlier" } else { "later" },
                    );
                    assert_eq!(unsent(db), [], "{name}");
                }
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// Both devices renamed the row, or both moved it: the later change stands.
#[test]
fn of_two_renames_or_two_moves_before_the_first_meeting_the_later_stands() {
    let dir = old_vault_with_archive();
    for first_earlier in [true, false] {
        let devices = meet(
            &dir,
            Change::Rename(" (first)"),
            Change::Rename(" (second)"),
            first_earlier,
        );
        let later = if first_earlier {
            " (second)"
        } else {
            " (first)"
        };
        for db in &devices {
            assert_eq!(
                placed(db),
                [
                    row("archive", "Archive", None, false),
                    row("edited", &format!("Edited{later}"), Some("folder"), false),
                    row("folder", &format!("Projects{later}"), None, false),
                    row("plain", &format!("Plain{later}"), None, false),
                ],
                "first earlier: {first_earlier}"
            );
        }

        let devices = meet(&dir, Change::Move, Change::Trash, first_earlier);
        let expected = if first_earlier {
            [
                row("archive", "Archive", None, false),
                row("edited", "Edited", Some("folder"), true),
                row("folder", "Projects", None, true),
                row("plain", "Plain", None, true),
            ]
        } else {
            [
                row("archive", "Archive", None, false),
                row("edited", "Edited", None, false),
                row("folder", "Projects", Some("archive"), false),
                row("plain", "Plain", Some("archive"), false),
            ]
        };
        for db in &devices {
            assert_eq!(placed(db), expected, "first earlier: {first_earlier}");
        }
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// The two devices imported different names for the folder, as when one
/// renamed it under 0.4 and never synced. Its later name stands next to a
/// move made since, on whichever device it was.
#[test]
fn a_later_0_4_name_stands_next_to_a_move_made_since() {
    let plain = old_vault_with_archive();
    let renamed = old_vault_with_archive();
    rusqlite::Connection::open(renamed.join("old.db"))
        .unwrap()
        .execute(
            "UPDATE collections SET name = 'Projects (0.4)', modified = '2026-02-01T00:00:00Z'
              WHERE id = 'folder'",
            [],
        )
        .unwrap();
    for renamed_first in [true, false] {
        let (first, second) = if renamed_first {
            (imported(&renamed), imported(&plain))
        } else {
            (imported(&plain), imported(&renamed))
        };
        change(&second, Change::Move);
        let mut vault = Vault::default();
        vault.push(&first);
        vault.pull(&second);
        vault.push(&second);
        vault.pull(&first);
        for db in [&first, &second] {
            let folder = placed(db).into_iter().find(|r| r.0 == "folder").unwrap();
            assert_eq!(
                folder,
                row("folder", "Projects (0.4)", Some("archive"), false),
                "renamed on the first device: {renamed_first}"
            );
        }
    }
    for dir in [plain, renamed] {
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// The device that syncs second imported a later edit of the note, made
/// under 0.4 and never synced. The note keeps that later time on both
/// devices.
#[test]
fn a_later_0_4_edit_keeps_its_time_through_the_meeting() {
    let older = old_vault_with_archive();
    let later = old_vault_with_archive();
    // `pdf` has no state to merge: only its time differs.
    for (dir, modified) in [
        (&older, "2026-01-01T00:00:00Z"),
        (&later, "2026-02-01T00:00:00Z"),
    ] {
        let old = rusqlite::Connection::open(dir.join("old.db")).unwrap();
        old.execute(
            "INSERT INTO notes (id, title, body, created, modified, note_kind)
             VALUES ('pdf', 'Spec', '', '2026-01-01T00:00:00Z', ?1, 'pdf')",
            [modified],
        )
        .unwrap();
        if dir == &later {
            old.execute(
                "UPDATE notes SET modified = ?1 WHERE id = 'edited'",
                [modified],
            )
            .unwrap();
        }
    }
    let first = imported(&older);
    let second = imported(&later);
    let mut vault = Vault::default();
    vault.push(&first);
    vault.pull(&second);
    vault.push(&second);
    vault.pull(&first);
    let february = mindstream_storage_core::time::from_rfc3339("2026-02-01T00:00:00Z").unwrap();
    for db in [&first, &second] {
        let modified = rows(
            db,
            "SELECT id, CAST(modified AS TEXT) FROM notes WHERE id IN ('edited', 'pdf') ORDER BY id",
        );
        let february = Some(february.to_string());
        assert_eq!(
            modified,
            [
                ("edited".to_string(), february.clone()),
                ("pdf".to_string(), february)
            ]
        );
    }
    for dir in [older, later] {
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// The device that synced first imported the folder inside a folder the
/// other device never had, with a later time. The other device renamed it.
/// The folder arrives before its new parent and still ends up inside it,
/// under the new name.
#[test]
fn a_later_0_4_place_in_a_folder_that_arrives_later_is_taken() {
    let plain = old_vault_with_archive();
    let shelved = old_vault_with_archive();
    rusqlite::Connection::open(shelved.join("old.db"))
        .unwrap()
        .execute_batch(
            "INSERT INTO collections (id, name, created, modified, etebase_uid)
             VALUES ('shelf', 'Shelf', '2026-02-01T00:00:00Z', '2026-02-01T00:00:00Z', 'u2');
             UPDATE collections SET parent_collection_id = 'shelf',
                                    modified = '2026-02-01T00:00:00Z'
              WHERE id = 'folder';",
        )
        .unwrap();
    let first = imported(&shelved);
    let second = imported(&plain);
    change(&second, Change::Rename(", renamed"));
    let mut vault = Vault::default();
    vault.push(&first);
    let folder = |id: &str| {
        let (uid, _, _, payload, revision) = vault.items.iter().find(|item| item.2 == id).unwrap();
        let payload: FolderPayload = rmp_serde::from_slice(payload).unwrap();
        (payload, uid.clone(), format!("{uid}-{revision}"))
    };
    let mut applied = Vec::new();
    for id in ["folder", "shelf"] {
        let (payload, uid, etag) = folder(id);
        if let Pulled::Done(Some(payload)) =
            claim_folder(&second, payload, &uid, &etag, None, true).unwrap()
        {
            applied.push(payload);
        }
    }
    repair_folder_parents(&second, &applied).unwrap();
    let found = placed(&second)
        .into_iter()
        .find(|r| r.0 == "folder")
        .unwrap();
    assert_eq!(
        found,
        row("folder", "Projects, renamed", Some("shelf"), false)
    );
    for dir in [plain, shelved] {
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// A device that imported with a 0.5 build from before the baseline has no
/// record of what it imported. Its first meeting goes as it did then.
#[test]
fn a_device_imported_without_a_baseline_meets_the_server_as_before() {
    let dir = old_vault_with_archive();
    let first = imported(&dir);
    let second = imported(&dir);
    for db in [&first, &second] {
        db.with_conn(|c| {
            c.execute_batch("DROP TABLE old_vault_baseline")?;
            Ok(())
        })
        .unwrap();
    }
    // A rename on the first device and a later move on the second: the
    // second's later version stands whole.
    change(&first, Change::Rename(", renamed"));
    earlier(&first);
    change(&second, Change::Move);
    let mut vault = Vault::default();
    vault.push(&first);
    vault.pull(&second);
    vault.push(&second);
    vault.pull(&first);
    for db in [&first, &second] {
        assert_eq!(
            placed(db),
            [
                row("archive", "Archive", None, false),
                row("edited", "Edited", None, false),
                row("folder", "Projects", Some("archive"), false),
                row("plain", "Plain", Some("archive"), false),
            ]
        );
        assert_eq!(unsent(db), []);
    }

    // A trash there, a later rename here: the trash is a move, and the later
    // move stands over the unsent rename, as for any row. The body-only note
    // still takes the whole later version.
    let devices = meet_without_baseline(&dir, Change::Trash, Change::Rename(", renamed"));
    for db in &devices {
        let rows: Vec<_> = placed(db)
            .into_iter()
            .filter(|r| r.0 == "edited" || r.0 == "folder")
            .collect();
        assert_eq!(
            rows,
            [
                row("edited", "Edited, renamed", Some("folder"), true),
                row("folder", "Projects, renamed", None, true),
            ]
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

fn meet_without_baseline(
    dir: &std::path::Path,
    first_change: Change,
    second_change: Change,
) -> [Db; 2] {
    let first = imported(dir);
    let second = imported(dir);
    for db in [&first, &second] {
        db.with_conn(|c| {
            c.execute_batch("DROP TABLE old_vault_baseline")?;
            Ok(())
        })
        .unwrap();
    }
    change(&first, first_change);
    earlier(&first);
    change(&second, second_change);
    let mut vault = Vault::default();
    vault.push(&first);
    vault.pull(&second);
    vault.push(&second);
    vault.pull(&first);
    [first, second]
}
