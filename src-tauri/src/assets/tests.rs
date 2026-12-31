use super::*;
use crate::db::open_memory_for_tests;
use crate::notes::{create as create_note, update as update_note, CreateNote, UpdateNote};

fn make_note(db: &Db) -> String {
    db.with_conn(|c| {
        create_note(
            c,
            CreateNote {
                title: Some("Drawing".into()),
                body: None,
                parent_collection_id: None,
                note_kind: Some("freeform".into()),
                tags: Vec::new(),
                plugin_data: None,
                folio: false,
            },
        )
    })
    .unwrap()
    .summary
    .id
}

fn make_markdown_note(db: &Db) -> String {
    db.with_conn(|c| {
        create_note(
            c,
            CreateNote {
                title: Some("Markdown".into()),
                body: Some(String::new()),
                parent_collection_id: None,
                note_kind: Some("markdown".into()),
                tags: Vec::new(),
                plugin_data: None,
                folio: false,
            },
        )
    })
    .unwrap()
    .summary
    .id
}

#[test]
fn upload_then_fetch_round_trip() {
    let db = open_memory_for_tests();
    let note_id = make_note(&db);
    let bytes = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]; // PNG header
    let asset = db
        .with_conn(|c| {
            upload(
                c,
                UploadAsset {
                    owning_note_id: note_id.clone(),
                    mime_type: "image/png".into(),
                    bytes: bytes.clone(),
                },
            )
        })
        .unwrap();
    assert_eq!(asset.summary.owning_note_id, Some(note_id));
    assert_eq!(asset.summary.mime_type, "image/png");
    assert_eq!(asset.summary.size, bytes.len() as i64);
    assert!(!asset.summary.pushed);
    assert_eq!(asset.bytes, bytes);

    let loaded = db
        .with_conn(|c| load_only_for_tests(c, &asset.summary.id))
        .unwrap();
    assert_eq!(loaded.bytes, bytes);
}

#[test]
fn upload_rejects_missing_note() {
    let db = open_memory_for_tests();
    let res = db.with_conn(|c| {
        upload(
            c,
            UploadAsset {
                owning_note_id: "note_does_not_exist".into(),
                mime_type: "image/png".into(),
                bytes: vec![1, 2, 3],
            },
        )
    });
    match res {
        Err(AppError::NotFound(_)) => {}
        other => panic!("expected NotFound, got {other:?}"),
    }
}

#[test]
fn purging_owning_note_frees_its_unshared_assets() {
    // Purging a freeform note still reclaims its blobs — but via
    // release_note_assets counting references, not the ON DELETE CASCADE
    // that used to sit on owning_note_id. The observable result for a note
    // whose asset nothing else references is unchanged.
    let db = open_memory_for_tests();
    let note_id = make_note(&db);
    let asset = db
        .with_conn(|c| {
            upload(
                c,
                UploadAsset {
                    owning_note_id: note_id.clone(),
                    mime_type: "image/png".into(),
                    bytes: vec![1, 2, 3],
                },
            )
        })
        .unwrap();

    db.with_conn(|c| crate::notes::purge(c, &note_id)).unwrap();

    let res = db.with_conn(|c| load_only_for_tests(c, &asset.summary.id));
    assert!(res.is_err(), "asset should be gone after owning note purge");
}

#[test]
fn fetch_unknown_id_is_not_found() {
    let db = open_memory_for_tests();
    let note = make_note(&db);
    let res = db.with_conn(|c| load_for_note(c, &note, "asset_nope"));
    match res {
        Err(AppError::NotFound(_)) => {}
        other => panic!("expected NotFound, got {other:?}"),
    }
}

#[test]
fn import_pdf_creates_pdf_note_with_separate_asset() {
    let db = open_memory_for_tests();
    let pdf_bytes = b"%PDF-1.7\n%mindstream-test\n".to_vec();
    let note = db
        .with_conn(|c| {
            import_pdf_note_inner(
                c,
                ImportPdfNote {
                    title: Some("Paper".into()),
                    parent_collection_id: None,
                    bytes: pdf_bytes.clone(),
                    tags: vec!["reading".into()],
                },
            )
        })
        .unwrap();

    assert_eq!(note.summary.title, "Paper");
    assert_eq!(note.summary.note_kind, "pdf");
    assert_eq!(note.summary.tags, ["reading"]);
    assert!(note.yrs_state.is_empty());
    let pointer: serde_json::Value = serde_json::from_str(&note.body).unwrap();
    let asset_id = pointer["pdfAssetId"].as_str().unwrap();

    let asset = db.with_conn(|c| load_only_for_tests(c, asset_id)).unwrap();
    assert_eq!(asset.summary.owning_note_id, Some(note.summary.id));
    assert_eq!(asset.summary.mime_type, "application/pdf");
    assert_eq!(asset.bytes, pdf_bytes);
}

#[test]
fn import_pdf_rejects_empty_bytes() {
    let db = open_memory_for_tests();

    let res = db.with_conn(|c| {
        import_pdf_note_inner(
            c,
            ImportPdfNote {
                title: Some("Empty".into()),
                parent_collection_id: None,
                bytes: vec![],
                tags: Vec::new(),
            },
        )
    });

    let err = res.expect_err("empty PDF import should fail");
    assert!(matches!(
        err,
        AppError::InvalidArg(message) if message.contains("PDF file is empty")
    ));
}

#[test]
fn asset_reference_counts_reads_pdf_asset_id_from_json_body() {
    let db = open_memory_for_tests();
    let note = db
        .with_conn(|c| {
            import_pdf_note_inner(
                c,
                ImportPdfNote {
                    title: Some("Paper".into()),
                    parent_collection_id: None,
                    bytes: b"%PDF-1.7\n%mindstream-test\n".to_vec(),
                    tags: Vec::new(),
                },
            )
        })
        .unwrap();

    let pointer: serde_json::Value = serde_json::from_str(&note.body).unwrap();
    let asset_id = pointer["pdfAssetId"].as_str().unwrap();

    let refs = db
        .with_conn(|c| asset_reference_counts(c, &note.summary.id))
        .unwrap();
    assert_eq!(refs.get(asset_id), Some(&1));
}

#[test]
fn purge_unreferenced_markdown_assets_is_noop_for_non_markdown_notes() {
    let db = open_memory_for_tests();
    let note_id = make_note(&db);
    let asset = db
        .with_conn(|c| {
            upload(
                c,
                UploadAsset {
                    owning_note_id: note_id.clone(),
                    mime_type: "image/png".into(),
                    bytes: vec![1, 2, 3],
                },
            )
        })
        .unwrap();

    let removed = db
        .with_conn(|c| purge_unreferenced_markdown_assets(c, &note_id))
        .unwrap();

    assert_eq!(removed, 0);
    assert!(db
        .with_conn(|c| load_only_for_tests(c, &asset.summary.id))
        .is_ok());
}

#[test]
fn markdown_update_keeps_unreferenced_asset_for_editor_undo() {
    let db = open_memory_for_tests();
    let note_id = make_markdown_note(&db);
    let asset = db
        .with_conn(|c| {
            upload(
                c,
                UploadAsset {
                    owning_note_id: note_id.clone(),
                    mime_type: "image/png".into(),
                    bytes: vec![1, 2, 3],
                },
            )
        })
        .unwrap();

    db.with_conn_mut(|c| {
        update_note(
            c,
            UpdateNote {
                id: note_id.clone(),
                title: None,
                body: Some(format!("![](asset:mindstream/{})", asset.summary.id)),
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
    db.with_conn_mut(|c| {
        update_note(
            c,
            UpdateNote {
                id: note_id.clone(),
                title: None,
                body: Some("removed".into()),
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

    let res = db.with_conn(|c| load_only_for_tests(c, &asset.summary.id));
    assert!(
        res.is_ok(),
        "normal saves must not delete an asset still reachable from editor undo"
    );
}

#[test]
fn startup_sweep_deletes_unreferenced_asset_without_history_ref() {
    let db = open_memory_for_tests();
    let note_id = make_markdown_note(&db);
    let asset = db
        .with_conn(|c| {
            upload(
                c,
                UploadAsset {
                    owning_note_id: note_id.clone(),
                    mime_type: "image/png".into(),
                    bytes: vec![1, 2, 3],
                },
            )
        })
        .unwrap();

    db.with_conn_mut(|c| {
        update_note(
            c,
            UpdateNote {
                id: note_id.clone(),
                title: None,
                body: Some("removed".into()),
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

    let removed = db
        .with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();

    assert_eq!(removed, 1);
    let res = db.with_conn(|c| load_only_for_tests(c, &asset.summary.id));
    assert!(
        res.is_err(),
        "startup sweep deletes assets with no live/history refs"
    );
}

#[test]
fn startup_sweep_is_noop_when_asset_still_referenced() {
    let db = open_memory_for_tests();
    let note_id = make_markdown_note(&db);
    let asset = db
        .with_conn(|c| {
            upload(
                c,
                UploadAsset {
                    owning_note_id: note_id.clone(),
                    mime_type: "image/png".into(),
                    bytes: vec![1, 2, 3],
                },
            )
        })
        .unwrap();
    let body = format!("![](asset:mindstream/{})", asset.summary.id);

    db.with_conn_mut(|c| {
        update_note(
            c,
            UpdateNote {
                id: note_id.clone(),
                title: None,
                body: Some(body),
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

    let removed = db
        .with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();

    assert_eq!(
        removed, 0,
        "a still-referenced asset must survive the sweep"
    );
    let res = db.with_conn(|c| load_only_for_tests(c, &asset.summary.id));
    assert!(res.is_ok(), "referenced asset must not be deleted");

    // A pull stores the sending device's `modified`, which can predate the
    // last sweep. The next sweep must still see the change.
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET body = 'pulled', yrs_state = NULL,
                              modified = 946684800000
             WHERE id = ?1",
            params![note_id],
        )?;
        Ok::<(), AppError>(())
    })
    .unwrap();
    let removed = db
        .with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();
    assert_eq!(removed, 1, "the pulled body no longer shows the image");
}

#[test]
fn a_sweep_only_revisits_notes_changed_since_the_last_one() {
    let db = open_memory_for_tests();
    let changed = make_markdown_note(&db);
    let unchanged = make_markdown_note(&db);
    db.with_conn(|c| store_deduped(c, &unchanged, "image/png", &[4, 2]))
        .unwrap();
    let queued = |db: &Db| {
        db.with_conn(|c| {
            let mut stmt = c.prepare("SELECT note_id FROM asset_sweep_notes")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap()
    };
    db.with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();
    assert!(queued(&db).is_empty());

    db.with_conn_mut(|c| {
        update_note(
            c,
            UpdateNote {
                id: changed.clone(),
                title: None,
                body: Some("edited".into()),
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

    assert_eq!(queued(&db), vec![changed]);
}

#[test]
fn startup_sweep_aggregates_across_multiple_markdown_notes() {
    let db = open_memory_for_tests();

    // Two independent markdown notes, each with its own orphaned asset,
    // so the sweep has to iterate every note and sum the removals.
    //
    // The bytes differ per note on purpose: uploads are content-addressed, so
    // identical payloads would dedup into ONE asset referenced twice and the
    // sweep would (correctly) report a single removal — which would no longer
    // exercise the summing this test is about.
    let mut assets = Vec::new();
    for i in 0..2u8 {
        let note_id = make_markdown_note(&db);
        let asset = db
            .with_conn(|c| {
                upload(
                    c,
                    UploadAsset {
                        owning_note_id: note_id.clone(),
                        mime_type: "image/png".into(),
                        bytes: vec![1, 2, 3, i],
                    },
                )
            })
            .unwrap();
        db.with_conn_mut(|c| {
            update_note(
                c,
                UpdateNote {
                    id: note_id.clone(),
                    title: None,
                    body: Some("removed".into()),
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
        assets.push(asset.summary.id);
    }

    let removed = db
        .with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();

    assert_eq!(removed, 2, "sweep should sum removals across all notes");
    for id in assets {
        assert!(
            db.with_conn(|c| load_only_for_tests(c, &id)).is_err(),
            "each note's orphaned asset should be gone"
        );
    }
}

#[test]
fn markdown_cleanup_keeps_history_referenced_asset_until_history_pruned() {
    let db = open_memory_for_tests();
    let note_id = make_markdown_note(&db);
    let asset = db
        .with_conn(|c| {
            upload(
                c,
                UploadAsset {
                    owning_note_id: note_id.clone(),
                    mime_type: "image/png".into(),
                    bytes: vec![1, 2, 3],
                },
            )
        })
        .unwrap();
    let body = format!("![](asset:mindstream/{})", asset.summary.id);
    let version = db
        .with_conn(|c| crate::history::capture(c, &note_id, "markdown", "edited", None, &body))
        .unwrap()
        .unwrap();

    db.with_conn_mut(|c| {
        update_note(
            c,
            UpdateNote {
                id: note_id.clone(),
                title: None,
                body: Some("removed".into()),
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
    db.with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();
    assert!(
        db.with_conn(|c| load_only_for_tests(c, &asset.summary.id))
            .is_ok(),
        "history snapshot keeps the asset alive"
    );

    let old = mindstream_storage_core::time::now_ms() - 100 * 86_400_000;
    db.with_conn(|c| {
        c.execute(
            "UPDATE note_versions SET created = ?2 WHERE id = ?1",
            params![version.id, old],
        )?;
        Ok(())
    })
    .unwrap();
    db.with_conn(|c| crate::history::prune(c, Some(90)))
        .unwrap();
    db.with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();

    let res = db.with_conn(|c| load_only_for_tests(c, &asset.summary.id));
    assert!(
        res.is_err(),
        "asset is deleted once the last history reference is pruned"
    );
}

fn set_body(db: &Db, note_id: &str, body: &str) {
    db.with_conn_mut(|c| {
        update_note(
            c,
            UpdateNote {
                id: note_id.into(),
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

#[test]
fn the_sweep_keeps_an_image_history_linked_before_it_arrived() {
    let db = open_memory_for_tests();
    let note_id = make_markdown_note(&db);
    db.with_conn(|c| {
        crate::history::capture(
            c,
            &note_id,
            "markdown",
            "edited",
            None,
            "![](asset:mindstream/asset_late)",
        )
    })
    .unwrap();
    set_body(&db, &note_id, "image removed");
    // Some other asset, so this sweep runs rather than finding nothing to free.
    db.with_conn(|c| store_deduped(c, &note_id, "image/png", &[1]))
        .unwrap();
    db.with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();

    // The image arrives by sync after that sweep, and its owner drops it.
    let owner = make_markdown_note(&db);
    db.with_conn(|c| {
        upload_with_id(
            c,
            "asset_late".into(),
            UploadAsset {
                owning_note_id: owner.clone(),
                mime_type: "image/png".into(),
                bytes: vec![9],
            },
        )
    })
    .unwrap();
    set_body(&db, &owner, "never linked it");
    let removed = db
        .with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();

    assert_eq!(removed, 0, "restoring the version still needs the image");
}

#[test]
fn the_sweep_frees_an_upload_the_note_never_saved() {
    let db = open_memory_for_tests();
    let note_id = make_markdown_note(&db);
    db.with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();
    db.with_conn(|c| store_deduped(c, &note_id, "image/png", &[4, 5, 6]))
        .unwrap();

    let removed = db
        .with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();

    assert_eq!(removed, 1);
}

#[test]
fn upload_inherits_owning_note_share_scope() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        Ok(())
    })
    .unwrap();
    let note_id = make_markdown_note(&db);
    // Put the note into a share scope, as create-time inheritance would.
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET space_id = 'scope_1' WHERE id = ?1",
            params![note_id],
        )?;
        Ok::<(), AppError>(())
    })
    .unwrap();

    let asset = db
        .with_conn(|c| {
            upload(
                c,
                UploadAsset {
                    owning_note_id: note_id.clone(),
                    mime_type: "image/png".into(),
                    bytes: vec![0x00],
                },
            )
        })
        .unwrap();

    let scope: Option<String> = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT NULLIF(space_id, 'vault') FROM assets WHERE id = ?1",
                params![asset.summary.id],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(scope.as_deref(), Some("scope_1"));
}

// ---------- reference counting ----------

#[test]
fn an_asset_referenced_by_two_notes_survives_purging_one() {
    // The bug this whole design exists for. Before asset_refs, the second
    // note's image died with the first note: owning_note_id cascaded the row
    // away, and the sweep only ever looked inside the *owning* note's body.
    let db = open_memory_for_tests();
    let first = make_markdown_note(&db);
    let second = make_markdown_note(&db);

    let asset_id = db
        .with_conn(|c| store_deduped(c, &first, "image/png", &[1, 2, 3]))
        .unwrap()
        .id;
    let body = format!("![pic](asset:mindstream/{asset_id})");
    for note in [&first, &second] {
        db.with_conn_mut(|c| {
            update_note(
                c,
                UpdateNote {
                    id: note.clone(),
                    title: None,
                    body: Some(body.clone()),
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

    db.with_conn(|c| crate::notes::purge(c, &first)).unwrap();

    assert!(
        db.with_conn(|c| load_only_for_tests(c, &asset_id)).is_ok(),
        "the surviving note still references this asset"
    );
    // And a sweep must not finish the job either — the second note's body
    // still points at it.
    db.with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();
    assert!(
        db.with_conn(|c| load_only_for_tests(c, &asset_id)).is_ok(),
        "a referenced asset must survive the reconciliation sweep"
    );
}

#[test]
fn purging_the_last_referencing_note_frees_the_asset() {
    let db = open_memory_for_tests();
    let first = make_markdown_note(&db);
    let second = make_markdown_note(&db);
    let asset_id = db
        .with_conn(|c| store_deduped(c, &first, "image/png", &[9, 9, 9]))
        .unwrap()
        .id;
    db.with_conn(|c| add_ref(c, &asset_id, &second)).unwrap();

    db.with_conn(|c| crate::notes::purge(c, &first)).unwrap();
    assert!(db.with_conn(|c| load_only_for_tests(c, &asset_id)).is_ok());

    db.with_conn(|c| crate::notes::purge(c, &second)).unwrap();
    assert!(
        db.with_conn(|c| load_only_for_tests(c, &asset_id)).is_err(),
        "nothing references it any more, so the bytes go"
    );
}

#[test]
fn purging_the_creator_re_anchors_a_still_referenced_asset() {
    // owning_note_id rides the sync wire and UnpushedAsset requires it, so an
    // asset that outlives its creator has to be re-pointed at a live referrer
    // rather than left dangling.
    let db = open_memory_for_tests();
    let creator = make_markdown_note(&db);
    let other = make_markdown_note(&db);
    let asset_id = db
        .with_conn(|c| store_deduped(c, &creator, "image/png", &[4, 5, 6]))
        .unwrap()
        .id;
    db.with_conn(|c| add_ref(c, &asset_id, &other)).unwrap();

    db.with_conn(|c| crate::notes::purge(c, &creator)).unwrap();

    let owner: Option<String> = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT owning_note_id FROM assets WHERE id = ?1",
                params![asset_id],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(owner, Some(other), "re-anchored to the surviving referrer");
}

#[test]
fn a_pushed_asset_is_tombstoned_when_its_last_reference_goes() {
    let db = open_memory_for_tests();
    let note_id = make_markdown_note(&db);
    let asset_id = db
        .with_conn(|c| store_deduped(c, &note_id, "image/png", &[7]))
        .unwrap()
        .id;
    db.with_conn(|c| {
        mindstream_storage_core::sync_items::live_for_tests(
            c,
            "assets",
            &asset_id,
            "remote-uid",
            "etag",
        );
        Ok::<(), AppError>(())
    })
    .unwrap();

    db.with_conn(|c| crate::notes::purge(c, &note_id)).unwrap();

    let tombstoned: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM sync_items WHERE state = 'retiring' AND uid = 'remote-uid'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(tombstoned, 1, "the server copy needs deleting too");
}

// ---------- deduplication ----------

#[test]
fn identical_bytes_in_one_scope_store_a_single_blob() {
    let db = open_memory_for_tests();
    let first = make_markdown_note(&db);
    let second = make_markdown_note(&db);

    let a = db
        .with_conn(|c| store_deduped(c, &first, "image/png", &[1, 1, 2, 3, 5]))
        .unwrap();
    let b = db
        .with_conn(|c| store_deduped(c, &second, "image/png", &[1, 1, 2, 3, 5]))
        .unwrap();

    assert!(!a.deduplicated, "first store writes the blob");
    assert!(b.deduplicated, "second store reuses it");
    let a = a.id;
    let b = b.id;
    assert_eq!(a, b, "same bytes in the same scope reuse one row");
    let rows: i64 = db
        .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM assets", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(rows, 1);
    let refs: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM asset_refs WHERE asset_id = ?1",
                params![a],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(refs, 2, "one blob, one reference per note");
}

#[test]
fn identical_bytes_in_different_scopes_are_not_shared() {
    // Reusing across scopes would pull a vault-local blob into a shared
    // collection and push it to that scope's recipients. Storing it twice is
    // the cost of not crossing an E2EE boundary.
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_1")?;
        Ok(())
    })
    .unwrap();
    let vault_note = make_markdown_note(&db);
    let shared_note = make_markdown_note(&db);
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET space_id = 'scope_1' WHERE id = ?1",
            params![shared_note],
        )?;
        Ok::<(), AppError>(())
    })
    .unwrap();

    let a = db
        .with_conn(|c| store_deduped(c, &vault_note, "image/png", &[42]))
        .unwrap()
        .id;
    let b = db
        .with_conn(|c| store_deduped(c, &shared_note, "image/png", &[42]))
        .unwrap();

    assert!(!b.deduplicated, "a different scope must store its own copy");
    let b = b.id;
    assert_ne!(a, b, "scopes must not share a blob");
    let scope: Option<String> = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT NULLIF(space_id, 'vault') FROM assets WHERE id = ?1",
                params![b],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(scope.as_deref(), Some("scope_1"));
}

#[test]
fn upload_with_id_honours_the_requested_id() {
    // import_pdf_note_inner writes {"pdfAssetId": …} into the body before the
    // bytes land, so this path must never hand back a deduped id.
    let db = open_memory_for_tests();
    let first = make_markdown_note(&db);
    let second = make_markdown_note(&db);
    db.with_conn(|c| store_deduped(c, &first, "application/pdf", &[37]))
        .unwrap();

    let asset = db
        .with_conn(|c| {
            upload_with_id(
                c,
                "asset_fixed".into(),
                UploadAsset {
                    owning_note_id: second.clone(),
                    mime_type: "application/pdf".into(),
                    bytes: vec![37],
                },
            )
        })
        .unwrap();

    assert_eq!(asset.summary.id, "asset_fixed");
}

// ---------- drawing assets keep their immunity ----------

#[test]
fn the_sweep_never_frees_a_freeform_notes_asset() {
    // A freeform note references its assets from yrs_state, which the sweep
    // cannot read. Its upload-time reference row is the only thing keeping
    // the blob alive, so reconciliation must leave non-markdown notes alone.
    let db = open_memory_for_tests();
    let note_id = make_note(&db);
    let asset_id = db
        .with_conn(|c| store_deduped(c, &note_id, "image/png", &[1, 2, 3, 4]))
        .unwrap()
        .id;

    let removed = db
        .with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();

    assert_eq!(removed, 0);
    assert!(
        db.with_conn(|c| load_only_for_tests(c, &asset_id)).is_ok(),
        "a drawing's asset is not referenced from any body and must survive"
    );
}

#[test]
fn the_sweep_collects_assets_orphaned_by_a_folder_delete() {
    // Deleting a folder cascades its notes away in SQL, which never runs
    // release_note_assets — the FK just nulls owning_note_id. Nothing
    // note-keyed would ever revisit those rows, so the sweep has a dedicated
    // orphan pass.
    let db = open_memory_for_tests();
    let folder = db
        .with_conn(|c| {
            crate::collections::create(
                c,
                crate::collections::CreateCollection {
                    name: "Folder".into(),
                    parent_collection_id: None,
                },
            )
        })
        .unwrap()
        .id;
    let note_id = db
        .with_conn(|c| {
            create_note(
                c,
                CreateNote {
                    title: Some("Drawing".into()),
                    body: None,
                    parent_collection_id: Some(folder.clone()),
                    note_kind: Some("freeform".into()),
                    tags: Vec::new(),
                    plugin_data: None,
                    folio: false,
                },
            )
        })
        .unwrap()
        .summary
        .id;
    let asset_id = db
        .with_conn(|c| store_deduped(c, &note_id, "image/png", &[8, 8]))
        .unwrap()
        .id;

    db.with_conn(|c| crate::collections::delete(c, &folder))
        .unwrap();

    let removed = db
        .with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();
    assert_eq!(removed, 1);
    assert!(db.with_conn(|c| load_only_for_tests(c, &asset_id)).is_err());
}

#[test]
fn the_sweep_frees_an_image_whose_last_reference_went_with_a_folder() {
    // The owner lives outside the folder and never changes, so only the
    // dropped reference row can bring the image back to the sweep.
    let db = open_memory_for_tests();
    let owner = make_markdown_note(&db);
    let folder = db
        .with_conn(|c| {
            crate::collections::create(
                c,
                crate::collections::CreateCollection {
                    name: "Folder".into(),
                    parent_collection_id: None,
                },
            )
        })
        .unwrap()
        .id;
    let asset_id = db
        .with_conn(|c| store_deduped(c, &owner, "image/png", &[5, 5]))
        .unwrap()
        .id;
    db.with_conn(|c| {
        create_note(
            c,
            CreateNote {
                title: Some("Uses it".into()),
                body: Some(format!("![](asset:mindstream/{asset_id})")),
                parent_collection_id: Some(folder.clone()),
                note_kind: Some("markdown".into()),
                tags: Vec::new(),
                plugin_data: None,
                folio: false,
            },
        )
    })
    .unwrap();
    db.with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();
    assert!(db.with_conn(|c| load_only_for_tests(c, &asset_id)).is_ok());

    db.with_conn(|c| crate::collections::delete(c, &folder))
        .unwrap();

    let removed = db
        .with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();
    assert_eq!(removed, 1);
    assert!(db.with_conn(|c| load_only_for_tests(c, &asset_id)).is_err());
}

#[test]
fn a_save_after_a_scope_move_keeps_the_id_after_the_original_blob_is_purged() {
    let db = open_memory_for_tests();
    db.with_conn(|c| {
        mindstream_storage_core::spaces::add_shared(c, "scope_x")?;
        Ok(())
    })
    .unwrap();
    let moving = make_markdown_note(&db);
    let staying = make_markdown_note(&db);
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO collections(id, name, position, created, modified, space_id)
             VALUES ('shared_folder', 'Shared', 0, 1, 1, 'scope_x')",
            [],
        )?;
        Ok::<(), AppError>(())
    })
    .unwrap();
    let old_id = db
        .with_conn(|c| store_deduped(c, &moving, "image/png", b"shared bytes"))
        .unwrap()
        .id;
    db.with_conn(|c| add_ref(c, &old_id, &staying)).unwrap();
    let stale_body = format!("![old](asset:mindstream/{old_id})");
    let stale_state = crate::sync::yrs_doc::init_with_markdown(&stale_body);

    db.with_conn_mut(|c| {
        update_note(
            c,
            UpdateNote {
                id: moving.clone(),
                title: None,
                body: Some(stale_body.clone()),
                parent_collection_id: Some(Some("shared_folder".into())),
                position: None,
                tags: None,
                yrs_state: Some(stale_state.clone()),
                base_revision: None,
                payload_schema: None,
            },
        )
    })
    .unwrap();

    db.with_conn(|c| crate::notes::purge(c, &staying)).unwrap();
    assert!(db
        .with_conn(|c| load_for_note(c, &staying, &old_id))
        .is_err());

    db.with_conn_mut(|c| {
        update_note(
            c,
            UpdateNote {
                id: moving.clone(),
                title: None,
                body: Some(stale_body.clone()),
                parent_collection_id: None,
                position: None,
                tags: None,
                yrs_state: Some(stale_state.clone()),
                base_revision: None,
                payload_schema: None,
            },
        )
    })
    .unwrap();

    let saved = db.with_conn(|c| crate::notes::load(c, &moving)).unwrap();
    assert_eq!(saved.body, stale_body);
    assert_eq!(
        crate::sync::yrs_doc::to_markdown(&saved.yrs_state),
        stale_body
    );
    assert!(db.with_conn(|c| load_for_note(c, &moving, &old_id)).is_ok());
}

// ---------- stale rendered body ----------

/// A markdown note whose rendered `body` predates its CRDT: the body is the
/// text from before an image went in, the Yjs state holds the image. A pull
/// that keeps another device's rendering leaves a row like this (the
/// "Happy Burpday" note, which lost its GIF this way).
fn note_with_stale_body(db: &Db, state: &[u8]) -> String {
    let note_id = make_markdown_note(db);
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET body = 'old text, no image yet', yrs_state = ?2 WHERE id = ?1",
            params![note_id, state],
        )?;
        Ok::<(), AppError>(())
    })
    .unwrap();
    note_id
}

fn pushed_asset(db: &Db, note_id: &str) -> String {
    let asset_id = db
        .with_conn(|c| store_deduped(c, note_id, "image/gif", &[0x47, 0x49, 0x46]))
        .unwrap()
        .id;
    db.with_conn(|c| {
        mindstream_storage_core::sync_items::live_for_tests(
            c, "assets", &asset_id, "uid_gif", "etag",
        );
        c.execute(
            "UPDATE assets SET pushed_rev = rev WHERE id = ?1",
            params![asset_id],
        )?;
        Ok::<(), AppError>(())
    })
    .unwrap();
    asset_id
}

#[test]
fn the_sweep_keeps_an_image_only_the_crdt_still_shows() {
    let db = open_memory_for_tests();
    let probe = make_markdown_note(&db);
    let asset_id = pushed_asset(&db, &probe);
    let state = crate::sync::yrs_doc::append_editor_block_for_tests(
        &crate::sync::yrs_doc::editor_state_for_tests("old text"),
        7,
        "Happy birthday",
        Some(&format!("asset:mindstream/{asset_id}")),
    );
    let note_id = note_with_stale_body(&db, &state);
    db.with_conn(|c| {
        c.execute(
            "UPDATE assets SET owning_note_id = ?1 WHERE id = ?2",
            params![note_id, asset_id],
        )?;
        Ok::<(), AppError>(())
    })
    .unwrap();

    let removed = db
        .with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();

    assert_eq!(removed, 0, "the editor still draws this image");
    assert!(db.with_conn(|c| load_only_for_tests(c, &asset_id)).is_ok());
    let tombstones: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM sync_items WHERE state = 'retiring'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(tombstones, 0, "no delete may reach the other devices");
    let refs = db
        .with_conn(|c| asset_reference_counts(c, &note_id))
        .unwrap();
    assert!(refs.contains_key(&asset_id));
}

#[test]
fn the_sweep_keeps_an_image_a_note_shows_without_a_reference_row() {
    // A pull can hand over a CRDT that links an image before the image
    // itself arrives; that note then has no row for it. The sweep skips
    // unchanged notes, so it must look for such notes before freeing.
    let db = open_memory_for_tests();
    let owner = make_markdown_note(&db);
    let asset_id = pushed_asset(&db, &owner);
    let state = crate::sync::yrs_doc::append_editor_block_for_tests(
        &crate::sync::yrs_doc::editor_state_for_tests("old text"),
        7,
        "Happy birthday",
        Some(&format!("asset:mindstream/{asset_id}")),
    );
    let note_id = note_with_stale_body(&db, &state);
    db.with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();
    db.with_conn(|c| {
        c.execute(
            "DELETE FROM asset_refs WHERE note_id = ?1",
            params![note_id],
        )?;
        Ok::<(), AppError>(())
    })
    .unwrap();

    let removed = db
        .with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();

    assert_eq!(removed, 0, "the editor still draws this image");
    assert!(db.with_conn(|c| load_only_for_tests(c, &asset_id)).is_ok());
}

#[test]
fn the_sweep_frees_an_image_the_crdt_deleted() {
    let db = open_memory_for_tests();
    let probe = make_markdown_note(&db);
    let asset_id = pushed_asset(&db, &probe);
    let link = format!("asset:mindstream/{asset_id}");
    let with_image = crate::sync::yrs_doc::append_editor_block_for_tests(
        &crate::sync::yrs_doc::editor_state_for_tests("old text"),
        7,
        "caption",
        Some(&link),
    );
    let removed_image = crate::sync::yrs_doc::remove_editor_blocks_for_tests(&with_image, 8, &link);
    let note_id = note_with_stale_body(&db, &removed_image);
    db.with_conn(|c| {
        c.execute(
            "UPDATE assets SET owning_note_id = ?1 WHERE id = ?2",
            params![note_id, asset_id],
        )?;
        Ok::<(), AppError>(())
    })
    .unwrap();

    let removed = db
        .with_conn(sweep_unreferenced_markdown_assets_inner)
        .unwrap();

    assert_eq!(removed, 1, "a deleted image block is not a live reference");
    assert!(db.with_conn(|c| load_only_for_tests(c, &asset_id)).is_err());
}
