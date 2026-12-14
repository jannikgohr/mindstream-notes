use super::*;
use crate::collections::{create as create_collection, CreateCollection};
use crate::db::open_memory_for_tests;
use crate::notes::{create as create_note, CreateNote};

#[test]
fn move_many_moves_mixed_items() {
    let db = open_memory_for_tests();
    let source = collection(&db, "Source", None);
    let target = collection(&db, "Target", None);
    let folder = collection(&db, "Folder", Some(source.id.clone()));
    let note = note(&db, Some(source.id.clone()));

    let counts = db
        .with_conn_mut(|conn| {
            move_many_items(
                conn,
                vec![
                    TreeItemRef::Folder {
                        id: folder.id.clone(),
                    },
                    TreeItemRef::Note {
                        id: note.summary.id.clone(),
                    },
                ],
                Some(target.id.clone()),
            )
        })
        .unwrap();

    assert_eq!(
        counts,
        BatchCounts {
            notes: 1,
            folders: 1
        }
    );
    let folder_parent = db
        .with_conn(|conn| collections::get(conn, &folder.id))
        .unwrap()
        .parent_collection_id;
    let note_parent = db
        .with_conn(|conn| notes::load(conn, &note.summary.id))
        .unwrap()
        .summary
        .parent_collection_id;
    assert_eq!(folder_parent.as_deref(), Some(target.id.as_str()));
    assert_eq!(note_parent.as_deref(), Some(target.id.as_str()));
}

#[test]
fn move_many_ignores_children_when_parent_folder_is_selected() {
    let db = open_memory_for_tests();
    let parent = collection(&db, "Parent", None);
    let child = collection(&db, "Child", Some(parent.id.clone()));
    let nested_note = note(&db, Some(child.id.clone()));
    let target = collection(&db, "Target", None);

    let counts = db
        .with_conn_mut(|conn| {
            move_many_items(
                conn,
                vec![
                    TreeItemRef::Folder {
                        id: parent.id.clone(),
                    },
                    TreeItemRef::Folder {
                        id: child.id.clone(),
                    },
                    TreeItemRef::Note {
                        id: nested_note.summary.id.clone(),
                    },
                ],
                Some(target.id.clone()),
            )
        })
        .unwrap();

    assert_eq!(
        counts,
        BatchCounts {
            notes: 0,
            folders: 1
        }
    );
    let parent_after = db
        .with_conn(|conn| collections::get(conn, &parent.id))
        .unwrap();
    assert_eq!(
        parent_after.parent_collection_id.as_deref(),
        Some(target.id.as_str())
    );
}

#[test]
fn move_many_rejects_folder_into_descendant() {
    let db = open_memory_for_tests();
    let parent = collection(&db, "Parent", None);
    let child = collection(&db, "Child", Some(parent.id.clone()));

    let err = db
        .with_conn_mut(|conn| {
            move_many_items(
                conn,
                vec![TreeItemRef::Folder {
                    id: parent.id.clone(),
                }],
                Some(child.id.clone()),
            )
        })
        .unwrap_err()
        .to_string();

    assert!(err.contains("descendants"));
}

#[test]
fn move_many_rejects_missing_target_collection() {
    let db = open_memory_for_tests();
    let note = note(&db, None);

    let err = db
        .with_conn_mut(|conn| {
            move_many_items(
                conn,
                vec![TreeItemRef::Note {
                    id: note.summary.id.clone(),
                }],
                Some("missing-target".to_string()),
            )
        })
        .unwrap_err()
        .to_string();

    assert!(err.contains("collection missing-target"));
}

#[test]
fn move_many_deduplicates_repeated_items() {
    let db = open_memory_for_tests();
    let target = collection(&db, "Target", None);
    let note = note(&db, None);

    let counts = db
        .with_conn_mut(|conn| {
            move_many_items(
                conn,
                vec![
                    TreeItemRef::Note {
                        id: note.summary.id.clone(),
                    },
                    TreeItemRef::Note {
                        id: note.summary.id.clone(),
                    },
                ],
                Some(target.id.clone()),
            )
        })
        .unwrap();

    assert_eq!(
        counts,
        BatchCounts {
            notes: 1,
            folders: 0
        }
    );
}

#[test]
fn move_many_moves_items_to_root() {
    let db = open_memory_for_tests();
    let source = collection(&db, "Source", None);
    let folder = collection(&db, "Folder", Some(source.id.clone()));
    let note = note(&db, Some(source.id.clone()));

    let counts = db
        .with_conn_mut(|conn| {
            move_many_items(
                conn,
                vec![
                    TreeItemRef::Folder {
                        id: folder.id.clone(),
                    },
                    TreeItemRef::Note {
                        id: note.summary.id.clone(),
                    },
                ],
                None,
            )
        })
        .unwrap();

    assert_eq!(
        counts,
        BatchCounts {
            notes: 1,
            folders: 1
        }
    );
    let folder_parent = db
        .with_conn(|conn| collections::get(conn, &folder.id))
        .unwrap()
        .parent_collection_id;
    let note_parent = db
        .with_conn(|conn| notes::load(conn, &note.summary.id))
        .unwrap()
        .summary
        .parent_collection_id;
    assert!(folder_parent.is_none());
    assert!(note_parent.is_none());
}

fn note_parent_of(db: &Db, id: &str) -> Option<String> {
    db.with_conn(|conn| notes::load(conn, id))
        .unwrap()
        .summary
        .parent_collection_id
}

fn folder_parent_of(db: &Db, id: &str) -> Option<String> {
    db.with_conn(|conn| collections::get(conn, id))
        .unwrap()
        .parent_collection_id
}

fn trash(db: &Db, items: Vec<TreeItemRef>) {
    db.with_conn_mut(|conn| trash_many_items(conn, items))
        .unwrap();
}

fn note_trashed(db: &Db, id: &str) -> bool {
    db.with_conn(|conn| notes::load(conn, id))
        .unwrap()
        .summary
        .trashed
}

fn listed(db: &Db, id: &str) -> bool {
    db.with_conn(|conn| notes::list(conn, false))
        .unwrap()
        .iter()
        .any(|n| n.id == id)
}

/// A shared folder this account owns, with a folder inside it.
fn shared_space(db: &Db) -> (String, String) {
    let anchor = collection(db, "Shared", None);
    let inside = collection(db, "Inside", Some(anchor.id.clone()));
    db.with_conn(|c| {
        mindstream_storage_core::spaces::share_for_tests(c, "scope_1", Some("admin"), None, true)?;
        mindstream_storage_core::sharing::rehome_folder_subtree(c, &anchor.id, Some("scope_1"))?;
        c.execute(
            "UPDATE collections SET anchor = 1 WHERE id = ?1",
            params![anchor.id],
        )?;
        Ok::<(), AppError>(())
    })
    .unwrap();
    (anchor.id, inside.id)
}

fn restore(db: &Db, items: Vec<TreeItemRef>) -> BatchCounts {
    db.with_conn_mut(|conn| restore_many_items(conn, items))
        .unwrap()
}

#[test]
fn trash_leaves_items_where_they_are_and_restore_brings_them_back() {
    let db = open_memory_for_tests();
    let home = collection(&db, "Home", None);
    let folder = collection(&db, "Folder", Some(home.id.clone()));
    let note = note(&db, Some(home.id.clone()));
    let at_root = self::note(&db, None);
    let items = vec![
        TreeItemRef::Folder {
            id: folder.id.clone(),
        },
        TreeItemRef::Note {
            id: note.summary.id.clone(),
        },
        TreeItemRef::Note {
            id: at_root.summary.id.clone(),
        },
    ];
    trash(&db, items.clone());
    assert_eq!(folder_parent_of(&db, &folder.id), Some(home.id.clone()));
    assert_eq!(note_parent_of(&db, &note.summary.id), Some(home.id.clone()));
    assert!(note_trashed(&db, &note.summary.id));
    assert!(!listed(&db, &note.summary.id));
    assert!(
        db.with_conn(|conn| collections::get(conn, &folder.id))
            .unwrap()
            .trashed
    );

    assert_eq!(
        restore(&db, items),
        BatchCounts {
            notes: 2,
            folders: 1
        }
    );
    assert_eq!(folder_parent_of(&db, &folder.id), Some(home.id.clone()));
    assert_eq!(note_parent_of(&db, &note.summary.id), Some(home.id));
    assert_eq!(note_parent_of(&db, &at_root.summary.id), None);
    assert!(!note_trashed(&db, &note.summary.id));
    assert!(listed(&db, &note.summary.id));
}

#[test]
fn a_trashed_folder_hides_what_is_in_it_until_restored() {
    let db = open_memory_for_tests();
    let folder = collection(&db, "Folder", None);
    let inner = collection(&db, "Inner", Some(folder.id.clone()));
    let kept = note(&db, Some(inner.id.clone()));
    let binned = note(&db, Some(inner.id.clone()));
    trash(
        &db,
        vec![TreeItemRef::Note {
            id: binned.summary.id.clone(),
        }],
    );
    trash(
        &db,
        vec![TreeItemRef::Folder {
            id: folder.id.clone(),
        }],
    );
    assert!(!listed(&db, &kept.summary.id));
    assert!(!note_trashed(&db, &kept.summary.id));

    restore(
        &db,
        vec![TreeItemRef::Folder {
            id: folder.id.clone(),
        }],
    );
    assert!(listed(&db, &kept.summary.id));
    assert!(!listed(&db, &binned.summary.id), "trashed on its own");
}

#[test]
fn restore_goes_to_the_top_of_the_vault_when_its_folder_is_trashed() {
    let db = open_memory_for_tests();
    let outer = collection(&db, "Outer", None);
    let folder = collection(&db, "Folder", Some(outer.id.clone()));
    let note = note(&db, Some(folder.id.clone()));
    let item = TreeItemRef::Note {
        id: note.summary.id.clone(),
    };
    trash(&db, vec![item.clone()]);
    trash(
        &db,
        vec![TreeItemRef::Folder {
            id: outer.id.clone(),
        }],
    );

    restore(&db, vec![item]);
    assert_eq!(note_parent_of(&db, &note.summary.id), None);
    assert!(listed(&db, &note.summary.id));
}

#[test]
fn restore_in_a_shared_folder_goes_to_its_top_and_stays_in_its_space() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        Ok(())
    })
    .unwrap();
    let (anchor, inside) = shared_space(&db);
    let from_trashed = note(&db, Some(inside.clone()));
    let from_gone = note(&db, Some(inside.clone()));
    let items = vec![
        TreeItemRef::Note {
            id: from_trashed.summary.id.clone(),
        },
        TreeItemRef::Note {
            id: from_gone.summary.id.clone(),
        },
    ];
    trash(&db, items.clone());
    trash(&db, vec![TreeItemRef::Folder { id: inside.clone() }]);
    // A pulled note whose folder never arrived is left without one.
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET parent_collection_id = NULL WHERE id = ?1",
            params![from_gone.summary.id],
        )?;
        Ok(())
    })
    .unwrap();

    restore(&db, items);
    for id in [&from_trashed.summary.id, &from_gone.summary.id] {
        assert_eq!(note_parent_of(&db, id), Some(anchor.clone()));
        assert_eq!(scope_of(&db, "notes", id).as_deref(), Some("scope_1"));
        assert!(listed(&db, id));
    }
}

#[test]
fn restoring_a_folder_and_a_note_in_it_brings_back_both() {
    let db = open_memory_for_tests();
    let folder = collection(&db, "Folder", None);
    let note = note(&db, Some(folder.id.clone()));
    let note_item = TreeItemRef::Note {
        id: note.summary.id.clone(),
    };
    let folder_item = TreeItemRef::Folder {
        id: folder.id.clone(),
    };
    trash(&db, vec![note_item.clone()]);
    trash(&db, vec![folder_item.clone()]);

    restore(&db, vec![note_item, folder_item]);
    assert!(listed(&db, &note.summary.id));
    assert_eq!(note_parent_of(&db, &note.summary.id), Some(folder.id));
}

#[test]
fn restore_under_a_trashed_shared_folder_is_refused() {
    let db = open_memory_for_tests();
    let (anchor, inside) = shared_space(&db);
    let note = note(&db, Some(inside.clone()));
    let item = TreeItemRef::Note {
        id: note.summary.id.clone(),
    };
    trash(&db, vec![item.clone()]);
    trash(&db, vec![TreeItemRef::Folder { id: inside.clone() }]);
    trash(&db, vec![TreeItemRef::Folder { id: anchor }]);

    assert!(db
        .with_conn_mut(|conn| restore_many_items(conn, vec![item]))
        .is_err());
    assert!(note_trashed(&db, &note.summary.id));
    assert_eq!(note_parent_of(&db, &note.summary.id), Some(inside));
}

#[test]
fn trashing_is_written_down_as_the_rows_own_move() {
    // So it wins over a folder that carried the row off without knowing.
    let db = open_memory_for_tests();
    let folder = collection(&db, "Folder", None);
    let note = note(&db, Some(folder.id.clone()));
    trash(
        &db,
        vec![TreeItemRef::Note {
            id: note.summary.id.clone(),
        }],
    );
    let order = db
        .with_conn(|c| {
            Ok(mindstream_storage_core::moves::key_of(
                c,
                "notes",
                &note.summary.id,
            )?)
        })
        .unwrap()
        .expect("the note");
    assert!(order.moved_at > 0);
    assert_eq!((order.carry_gen, order.carried_at), (0, 0));
}

#[test]
fn a_pulled_trash_is_restored_and_written_down() {
    let db = open_memory_for_tests();
    let home = collection(&db, "Home", None);
    let note = note(&db, Some(home.id.clone()));
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE notes SET trashed_at = 1 WHERE id = ?1",
            params![note.summary.id],
        )
        .map_err(Into::into)
    })
    .unwrap();
    db.with_conn(|conn| notes::restore(conn, &note.summary.id))
        .unwrap();
    assert_eq!(note_parent_of(&db, &note.summary.id), Some(home.id));
    assert!(!note_trashed(&db, &note.summary.id));
    assert!(
        db.with_conn(|c| Ok(mindstream_storage_core::moves::key_of(
            c,
            "notes",
            &note.summary.id
        )?))
        .unwrap()
        .expect("the note")
        .moved_at
            > 0
    );
}

#[test]
fn purge_many_removes_mixed_items() {
    let db = open_memory_for_tests();
    let folder = collection(&db, "Folder", None);
    let note = note(&db, None);

    let counts = db
        .with_conn_mut(|conn| {
            purge_many_items(
                conn,
                vec![
                    TreeItemRef::Folder {
                        id: folder.id.clone(),
                    },
                    TreeItemRef::Note {
                        id: note.summary.id.clone(),
                    },
                ],
            )
        })
        .unwrap();

    assert_eq!(
        counts,
        BatchCounts {
            notes: 1,
            folders: 1
        }
    );
    assert!(db
        .with_conn(|conn| collections::get(conn, &folder.id))
        .is_err());
    assert!(db
        .with_conn(|conn| notes::load(conn, &note.summary.id))
        .is_err());
}

fn collection(
    db: &crate::db::Db,
    name: &str,
    parent_collection_id: Option<String>,
) -> crate::collections::Collection {
    db.with_conn(|conn| {
        create_collection(
            conn,
            CreateCollection {
                name: name.to_string(),
                parent_collection_id,
            },
        )
    })
    .unwrap()
}

fn note(db: &crate::db::Db, parent_collection_id: Option<String>) -> crate::notes::Note {
    db.with_conn(|conn| {
        create_note(
            conn,
            CreateNote {
                title: Some("Note".into()),
                body: None,
                parent_collection_id,
                note_kind: None,
                tags: Vec::new(),
                plugin_data: None,
                folio: false,
            },
        )
    })
    .unwrap()
}

fn scope_of(db: &Db, table: &str, id: &str) -> Option<String> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT NULLIF(space_id, 'vault') FROM {table} WHERE id = ?1"),
            params![id],
            |r| r.get::<_, Option<String>>(0),
        )?)
    })
    .unwrap()
}

#[test]
fn batch_move_into_a_share_rehomes_note_and_folder_subtree() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        Ok(())
    })
    .unwrap();
    let shared = collection(&db, "Shared", None);
    // Mark the destination as a share root (scope + anchor).
    db.with_conn(|c| {
        mindstream_storage_core::sharing::rehome_folder_subtree(c, &shared.id, Some("scope_1"))?;
        c.execute(
            "UPDATE collections SET anchor = 1 WHERE id = ?1",
            params![shared.id],
        )?;
        Ok::<(), AppError>(())
    })
    .unwrap();

    let folder = collection(&db, "Folder", None);
    let nested = collection(&db, "Nested", Some(folder.id.clone()));
    let loose = note(&db, None);

    db.with_conn_mut(|c| {
        move_many_items(
            c,
            vec![
                TreeItemRef::Folder {
                    id: folder.id.clone(),
                },
                TreeItemRef::Note {
                    id: loose.summary.id.clone(),
                },
            ],
            Some(shared.id.clone()),
        )
    })
    .unwrap();

    assert_eq!(
        scope_of(&db, "collections", &folder.id).as_deref(),
        Some("scope_1")
    );
    assert_eq!(
        scope_of(&db, "collections", &nested.id).as_deref(),
        Some("scope_1"),
        "batch move must re-home the whole folder subtree"
    );
    assert_eq!(
        scope_of(&db, "notes", &loose.summary.id).as_deref(),
        Some("scope_1")
    );
}
