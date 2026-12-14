use super::*;
pub fn ensure_note_writable(conn: &Connection, id: &str) -> AppResult<()> {
    mindstream_storage_core::sharing::ensure_note_writable(conn, id)
}

pub fn ensure_subtree_writable(conn: &Connection, id: &str) -> AppResult<()> {
    mindstream_storage_core::sharing::ensure_subtree_writable(conn, id)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{collections, notes, tree_batch};

    /// Make the folder `id` the top of a folder shared with this account to
    /// read only.
    fn read_only_share(c: &rusqlite::Connection, id: &str) -> crate::error::AppResult<()> {
        mindstream_storage_core::spaces::share_for_tests(
            c,
            "scope",
            Some("read_only"),
            Some("ada"),
            false,
        )?;
        c.execute(
            "UPDATE collections SET space_id = 'scope', anchor = 1 WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    #[test]
    fn read_only_shares_reject_local_mutations_before_writing() {
        let db = crate::db::open_memory_for_tests();
        let folder = db
            .with_conn(|c| {
                collections::create(
                    c,
                    collections::CreateCollection {
                        name: "Shared".into(),
                        parent_collection_id: None,
                    },
                )
            })
            .unwrap()
            .id;
        let note = db
            .with_conn(|c| {
                notes::create(
                    c,
                    notes::CreateNote {
                        title: Some("Original".into()),
                        body: Some("unchanged".into()),
                        parent_collection_id: Some(folder.clone()),
                        note_kind: None,
                        tags: Vec::new(),
                        plugin_data: None,
                        folio: false,
                    },
                )
            })
            .unwrap()
            .summary
            .id;
        db.with_conn_mut(|c| {
            read_only_share(c, &folder)?;
            c.execute(
                "UPDATE collections SET pushed_rev = rev WHERE id = ?1",
                params![folder],
            )?;
            c.execute(
                "UPDATE notes SET space_id = 'scope', rev = rev + 1, pushed_rev = rev + 1
                  WHERE id = ?1",
                params![note],
            )?;
            let edit = serde_json::from_value(
                serde_json::json!({"id": note, "body": "lost edit", "tags": ["new"]}),
            )
            .unwrap();
            assert!(notes::update(c, edit).is_err());
            assert!(notes::save_yrs_state(c, &note, &[1, 2, 3]).is_err());
            assert!(notes::trash(c, &note).is_err());
            assert!(notes::restore(c, &note).is_err());
            assert!(notes::purge(c, &note).is_err());
            assert!(crate::assets::upload(
                c,
                crate::assets::UploadAsset {
                    owning_note_id: note.clone(),
                    mime_type: "image/png".into(),
                    bytes: vec![1],
                }
            )
            .is_err());
            assert!(collections::delete(c, &folder).is_err());
            let rename =
                serde_json::from_value(serde_json::json!({"id": folder, "name": "renamed"}))
                    .unwrap();
            assert!(collections::update(c, rename).is_err());
            assert!(notes::create(
                c,
                notes::CreateNote {
                    title: None,
                    body: None,
                    parent_collection_id: Some(folder.clone()),
                    note_kind: None,
                    tags: Vec::new(),
                    plugin_data: None,
                    folio: false,
                }
            )
            .is_err());
            assert!(collections::create(
                c,
                collections::CreateCollection {
                    name: "new".into(),
                    parent_collection_id: Some(folder.clone()),
                }
            )
            .is_err());
            assert!(tree_batch::move_many_items(
                c,
                vec![tree_batch::TreeItemRef::Note { id: note.clone() }],
                None
            )
            .is_err());
            assert!(tree_batch::purge_many_items(
                c,
                vec![tree_batch::TreeItemRef::Folder { id: folder.clone() }]
            )
            .is_err());
            let loaded = notes::load(c, &note)?;
            assert_eq!(loaded.body, "unchanged");
            assert!(loaded.summary.tags.is_empty());
            assert_eq!(
                c.query_row(
                    "SELECT (rev > pushed_rev) FROM notes WHERE id = ?1",
                    params![note],
                    |r| r.get::<_, i64>(0)
                )?,
                0
            );
            assert_eq!(
                c.query_row(
                    "SELECT count(*) FROM sync_items WHERE state = 'retiring'",
                    [],
                    |r| r.get::<_, i64>(0)
                )?,
                0
            );
            // A detached local item still inherits its scope's permission.
            c.execute(
                "UPDATE notes SET parent_collection_id = NULL WHERE id = ?1",
                params![note],
            )?;
            assert!(ensure_note_writable(c, &note).is_err());
            c.execute(
                "UPDATE spaces SET role = 'read_write' WHERE id = 'scope'",
                [],
            )?;
            let edit =
                serde_json::from_value(serde_json::json!({"id": note, "body": "allowed"})).unwrap();
            notes::update(c, edit)?;
            assert_eq!(notes::load(c, &note)?.body, "allowed");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn ancestor_operations_cannot_bypass_descendant_permissions() {
        let db = crate::db::open_memory_for_tests();
        db.with_conn_mut(|c| {
            let parent = collections::create(
                c,
                collections::CreateCollection {
                    name: "Local parent".into(),
                    parent_collection_id: None,
                },
            )?
            .id;
            let shared = collections::create(
                c,
                collections::CreateCollection {
                    name: "Shared child".into(),
                    parent_collection_id: Some(parent.clone()),
                },
            )?
            .id;
            read_only_share(c, &shared)?;
            assert!(collections::delete(c, &parent).is_err());
            assert!(tree_batch::trash_many_items(
                c,
                vec![tree_batch::TreeItemRef::Folder { id: parent.clone() }]
            )
            .is_err());
            assert!(!collections::get(c, &parent)?.trashed);
            // A share owner retains write access even if stale recipient metadata remains.
            c.execute("UPDATE spaces SET shared_by_me = 1 WHERE id = 'scope'", [])?;
            assert!(ensure_subtree_writable(c, &parent).is_ok());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn batch_move_into_read_only_folder_leaves_every_source_unchanged() {
        let db = crate::db::open_memory_for_tests();
        db.with_conn_mut(|c| {
            let destination = collections::create(
                c,
                collections::CreateCollection {
                    name: "Shared".into(),
                    parent_collection_id: None,
                },
            )?
            .id;
            let note = notes::create(
                c,
                notes::CreateNote {
                    title: None,
                    body: None,
                    parent_collection_id: None,
                    note_kind: None,
                    tags: Vec::new(),
                    plugin_data: None,
                    folio: false,
                },
            )?
            .summary
            .id;
            read_only_share(c, &destination)?;
            assert!(tree_batch::move_many_items(
                c,
                vec![tree_batch::TreeItemRef::Note { id: note.clone() }],
                Some(destination)
            )
            .is_err());
            assert!(notes::load(c, &note)?
                .summary
                .parent_collection_id
                .is_none());
            Ok(())
        })
        .unwrap();
    }
}
