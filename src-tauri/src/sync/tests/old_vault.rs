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

fn device(dir: &std::path::Path) -> Db {
    let db = open_memory_for_tests();
    db.with_conn(|c| Ok(old_vault::mark_pending(c, "old.db")?))
        .unwrap();
    let outcome = crate::old_vault::import(&db, dir).unwrap().unwrap();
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
                trashed_at: row.trashed_at,
                yrs_state: row.yrs_state.clone(),
                body: row.body.clone(),
                crypto_key: vec![1; 32],
                favourite: row.favourite,
                note_kind: row.note_kind.clone(),
                order: row.order,
                came_from: row.came_from.clone(),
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
        for kind in ["folder", "note", "asset"] {
            for (uid, _, _, payload, revision) in self.items.iter().filter(|item| item.1 == kind) {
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
                        assert!(db
                            .with_conn(|c| may_write_asset(c, &payload.id, None))
                            .unwrap());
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
                favourite: None,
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
    edit(
        &second,
        "plain",
        None,
        "Plain text ![x](asset:mindstream/asset_1) and more",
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
            .with_conn(|c| Ok(mindstream_storage_core::notes::load(c, "edited")?))
            .unwrap();
        let text = yrs_doc::live_strings(&note.yrs_state);
        assert_eq!(text.matches(BASE).count(), 1, "{text}");
        assert!(text.contains("FIRST") && text.contains("SECOND"), "{text}");

        let plain = db
            .with_conn(|c| Ok(mindstream_storage_core::notes::load(c, "plain")?))
            .unwrap();
        assert_eq!(
            plain.body,
            "Plain text ![x](asset:mindstream/asset_1) and more"
        );
        assert!(plain.yrs_state.is_empty());
        assert_eq!(plain.summary.tags, ["kept"]);
    }
    std::fs::remove_dir_all(&dir).ok();
}
