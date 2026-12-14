use super::*;
use crate::db::open_memory_for_tests;
use std::io::Read;

/// In-memory DBs can't be VACUUMed INTO via a path-based connection
/// (the source is `:memory:`). The tests below exercise the parts
/// that don't depend on VACUUM INTO — manifest assembly, counts,
/// zip layout — by driving them directly. The end-to-end
/// snapshot+zip path is exercised via the integration smoke test in
/// `run_backup_smoke_via_disk` below, which uses a real on-disk DB.
use crate::collections::{create as create_collection, CreateCollection};
use crate::notes::{create as create_note, CreateNote};

fn seed_notes_and_folders(db: &Db) {
    let folder = db
        .with_conn(|c| {
            create_collection(
                c,
                CreateCollection {
                    name: "f".into(),
                    parent_collection_id: None,
                },
            )
        })
        .unwrap()
        .id;
    db.with_conn(|c| {
        create_note(
            c,
            CreateNote {
                title: Some("n1".into()),
                body: Some("body".into()),
                parent_collection_id: Some(folder.clone()),
                note_kind: None,
                tags: Vec::new(),
                plugin_data: None,
                folio: false,
            },
        )
    })
    .unwrap();
    db.with_conn(|c| {
        create_note(
            c,
            CreateNote {
                title: Some("n2".into()),
                body: Some("".into()),
                parent_collection_id: None,
                note_kind: None,
                tags: Vec::new(),
                plugin_data: None,
                folio: false,
            },
        )
    })
    .unwrap();
}

/// A backup downloaded from the browser build. `BROWSER_BACKUP_FIXTURE=<path>
/// pnpm test:sqlite` writes a new one. A browser's zip library and snapshot
/// differ from the app's, so only a real file proves that they are compatible.
const BROWSER_BACKUP: &[u8] = include_bytes!("fixtures/browser-backup.zip");

#[test]
fn a_backup_from_a_browser_opens_here_and_merges_its_notes() {
    let vault = tempfile::tempdir().unwrap();
    let source = vault.path().join("browser-backup.zip");
    fs::write(&source, BROWSER_BACKUP).unwrap();
    let db = open_memory_for_tests();

    let preview = db
        .with_conn(|live| stage_import_at(vault.path(), &source, live, None))
        .unwrap();
    assert_eq!(preview.backup_counts.notes, 4);
    assert_eq!(preview.backup_counts.folders, 2);
    assert_eq!(preview.backup_counts.assets_bytes, 6);
    assert!(!preview.same_account);
    assert!(!preview.portable);
    assert_eq!(preview.plugin_packages, 0);

    let staged = vault
        .path()
        .join("imports/.staging")
        .join(&preview.token)
        .join(DB_ENTRY_NAME);
    let backup_conn = Connection::open(staged).unwrap();
    let report = db
        .with_conn_mut(|live| Ok(merge_into(live, &backup_conn)?))
        .unwrap();
    assert_eq!(report.assets_added, 1);
    let body: String = db
        .with_conn(|live| {
            Ok(live.query_row(
                "SELECT body FROM notes WHERE title = 'Backed up note'",
                [],
                |row| row.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(body, "Kept safe");
}

/// The browser backup this fixture was before the schema baseline: a real
/// file of an app version whose data this one cannot read.
const PRE_BASELINE_BACKUP: &[u8] = include_bytes!("fixtures/pre-baseline-backup.zip");

#[test]
fn a_backup_from_before_the_baseline_is_refused_and_says_so() {
    let vault = tempfile::tempdir().unwrap();
    let source = vault.path().join("old-backup.zip");
    fs::write(&source, PRE_BASELINE_BACKUP).unwrap();
    let db = open_memory_for_tests();
    seed_notes_and_folders(&db);

    let err = db
        .with_conn(|live| stage_import_at(vault.path(), &source, live, None))
        .unwrap_err();
    assert!(
        matches!(
            err,
            AppError::Refused {
                reason: mindstream_storage_core::backup::REASON_BACKUP_OBSOLETE,
                ..
            }
        ),
        "{err}"
    );
    assert!(err.to_string().contains("older version"), "{err}");
    // Nothing of it reached the vault, and nothing is left staged.
    let counts = db.with_conn(|c| Ok(read_counts(c)?)).unwrap();
    assert_eq!((counts.notes, counts.folders), (2, 1));
    let staged = vault.path().join("imports/.staging");
    assert!(!staged.exists() || fs::read_dir(staged).unwrap().next().is_none());
}

#[test]
fn read_counts_counts_notes_and_folders() {
    let db = open_memory_for_tests();
    seed_notes_and_folders(&db);
    let counts = db.with_conn(|c| Ok(read_counts(c)?)).unwrap();
    assert_eq!(counts.notes, 2);
    assert_eq!(counts.folders, 1);
    assert_eq!(counts.assets_bytes, 0, "no assets seeded");
}

#[test]
fn read_account_identity_returns_none_for_local_only_db() {
    let db = open_memory_for_tests();
    seed_notes_and_folders(&db);
    let identity = db.with_conn(|c| session_identity(c, None)).unwrap();
    assert!(
        identity.is_none(),
        "fresh local DB has no vault collection, no identity to record"
    );
}

#[test]
fn read_account_identity_returns_the_vault_once_the_device_knows_it() {
    let db = open_memory_for_tests();
    seed_notes_and_folders(&db);
    db.with_conn(|c| {
        c.execute(
            "UPDATE spaces SET collection_uid = 'uid-vault-123', stoken = 'stok-1'
              WHERE id = 'vault'",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    let identity = db
        .with_conn(|c| session_identity(c, None))
        .unwrap()
        .expect("identity present when the vault is known");
    assert_eq!(identity.vault_collection_uid, "uid-vault-123");
    assert!(
        identity.server_url.is_none(),
        "no session ⇒ no friendly url"
    );
    assert!(identity.username.is_none(), "no session ⇒ no username");
}

#[test]
fn read_account_identity_carries_session_strings_through() {
    let db = open_memory_for_tests();
    seed_notes_and_folders(&db);
    db.with_conn(|c| {
        c.execute(
            "UPDATE spaces SET collection_uid = 'uid-vault-123', stoken = 'stok-1'
              WHERE id = 'vault'",
            [],
        )?;
        Ok(())
    })
    .unwrap();

    let session = auth::SessionInfo {
        username: "alice".into(),
        server_url: "https://etebase.example/".into(),
    };
    let identity = db
        .with_conn(|c| session_identity(c, Some(&session)))
        .unwrap()
        .expect("identity");
    assert_eq!(identity.username.as_deref(), Some("alice"));
    assert_eq!(
        identity.server_url.as_deref(),
        Some("https://etebase.example/")
    );
}

#[test]
fn write_zip_round_trips_manifest_and_db_bytes() {
    let tmp_dir = std::env::temp_dir().join(format!("ms-backup-test-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp_dir).unwrap();
    let db_path = tmp_dir.join("source.db");
    let zip_path = tmp_dir.join("out.zip");
    fs::write(&db_path, b"SQLite fake content for zip roundtrip").unwrap();

    let manifest = Manifest {
        format_version: 1,
        app_version: "0.0.0-test".into(),
        schema_version: 11,
        created_at: "2026-06-10T00:00:00+00:00".into(),
        account_present_at_export: false,
        account: None,
        portable: None,
        data_db_sha256: None,
        contents: Contents {
            db_filename: DB_ENTRY_NAME.into(),
            counts: Counts {
                notes: 3,
                folders: 2,
                assets_bytes: 0,
            },
        },
    };

    write_zip(&zip_path, &manifest, &db_path).unwrap();

    let bytes = fs::read(&zip_path).unwrap();
    let cursor = std::io::Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor).unwrap();
    assert_eq!(archive.len(), 2, "manifest + db");

    let mut manifest_entry = archive.by_name(MANIFEST_ENTRY_NAME).unwrap();
    let mut manifest_bytes = Vec::new();
    manifest_entry.read_to_end(&mut manifest_bytes).unwrap();
    drop(manifest_entry);
    let parsed: Manifest = serde_json::from_slice(&manifest_bytes).unwrap();
    assert_eq!(parsed.format_version, 1);
    assert_eq!(parsed.contents.counts.notes, 3);
    assert!(parsed.account.is_none());

    let mut db_entry = archive.by_name(DB_ENTRY_NAME).unwrap();
    let mut db_bytes = Vec::new();
    db_entry.read_to_end(&mut db_bytes).unwrap();
    assert_eq!(db_bytes, b"SQLite fake content for zip roundtrip");

    fs::remove_dir_all(&tmp_dir).ok();
}

fn sample_manifest() -> Manifest {
    Manifest {
        format_version: 1,
        app_version: "0.0.0-test".into(),
        schema_version: 11,
        created_at: "2026-06-10T00:00:00+00:00".into(),
        account_present_at_export: false,
        account: None,
        portable: None,
        data_db_sha256: None,
        contents: Contents {
            db_filename: DB_ENTRY_NAME.into(),
            counts: Counts {
                notes: 1,
                folders: 1,
                assets_bytes: 0,
            },
        },
    }
}

#[test]
fn extract_zip_into_recovers_manifest_and_db_bytes() {
    let tmp = std::env::temp_dir().join(format!("ms-extract-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let db_src = tmp.join("source.db");
    let zip = tmp.join("backup.zip");
    fs::write(&db_src, b"db-bytes-here").unwrap();
    write_zip(&zip, &sample_manifest(), &db_src).unwrap();

    let out_dir = tmp.join("extracted");
    let db_target = out_dir.join("restored.db");
    let manifest = extract_zip_into(&zip, &out_dir, &db_target).unwrap();

    assert_eq!(manifest.contents.counts.notes, 1);
    assert_eq!(fs::read(&db_target).unwrap(), b"db-bytes-here");

    fs::remove_dir_all(&tmp).ok();
}

#[test]
fn extract_zip_into_rejects_a_zip_without_a_manifest() {
    let tmp = std::env::temp_dir().join(format!("ms-extract-bad-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let zip_path = tmp.join("empty.zip");
    {
        let file = fs::File::create(&zip_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts: zip::write::FileOptions<()> = zip::write::FileOptions::default();
        zip.start_file("unrelated.txt", opts).unwrap();
        zip.write_all(b"nope").unwrap();
        zip.finish().unwrap();
    }
    let err = extract_zip_into(&zip_path, &tmp.join("out"), &tmp.join("out/db")).unwrap_err();
    assert!(format!("{err}").contains("manifest"));
    fs::remove_dir_all(&tmp).ok();
}

#[test]
fn with_extra_extension_appends_a_suffix() {
    let p = Path::new("/tmp/backup.zip");
    assert_eq!(
        with_extra_extension(p, "tmp"),
        Path::new("/tmp/backup.zip.tmp")
    );
}

#[test]
fn import_tokens_cannot_escape_or_remove_another_staged_import() {
    let root = std::env::temp_dir().join(format!("ms-sweep-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(root.join("a")).unwrap();
    fs::create_dir_all(root.join("b")).unwrap();
    fs::write(root.join("a/file.txt"), b"x").unwrap();

    assert!(portable::token_directory(&root, "../a").is_err());
    assert!(portable::token_directory(&root, "b").is_err());
    let token = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        portable::token_directory(&root, &token).unwrap(),
        root.join(token)
    );
    assert_eq!(fs::read(root.join("a/file.txt")).unwrap(), b"x");
    fs::remove_dir_all(&root).ok();
}

#[test]
fn apply_pending_restore_swaps_db_and_saves_a_safety_copy() {
    let app_data = std::env::temp_dir().join(format!("ms-restore-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&app_data).unwrap();
    let live = app_data.join("mindstream.db");
    let pending = app_data.join(PENDING_DB_FILE);
    let sentinel = app_data.join(SENTINEL_FILE);
    restore_fixture(&app_data, "mindstream.db", "old")
        .close()
        .unwrap();
    restore_fixture(&app_data, PENDING_DB_FILE, "new")
        .close()
        .unwrap();
    prepared_sentinel(&app_data);

    apply_pending_restore(&app_data, &pending, &sentinel).unwrap();

    assert_eq!(restore_probe(&live), "new", "pending DB is now live");
    assert!(!pending.exists(), "pending consumed");
    assert!(!sentinel.exists(), "sentinel cleared");
    let safety = fs::read_dir(&app_data).unwrap().flatten().find(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with("mindstream-pre-restore-")
    });
    assert_eq!(restore_probe(&safety.unwrap().path()), "old");

    fs::remove_dir_all(&app_data).ok();
}

fn restore_fixture(dir: &Path, filename: &str, value: &str) -> Connection {
    let conn = open_fresh_disk_db(dir, filename);
    conn.execute("CREATE TABLE restore_probe (value TEXT NOT NULL)", [])
        .unwrap();
    conn.execute("INSERT INTO restore_probe VALUES (?1)", params![value])
        .unwrap();
    conn
}

fn restore_probe(path: &Path) -> String {
    Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap()
        .query_row("SELECT value FROM restore_probe", [], |row| row.get(0))
        .unwrap()
}

/// The sentinel `stage_restore` writes for the pending database in `root`.
fn prepared_sentinel(root: &Path) {
    use super::restore::{restore_file_hash, RestoreOperation, RestorePhase};
    let pending = root.join(PENDING_DB_FILE);
    RestoreOperation {
        format_version: 2,
        phase: RestorePhase::Prepared,
        safety_filename: root
            .join("mindstream.db")
            .exists()
            .then(|| "mindstream-pre-restore-test.db".into()),
        pending_sha256: if pending.exists() {
            restore_file_hash(&pending).unwrap()
        } else {
            "0".repeat(64)
        },
        portable_sha256: None,
        include_device: false,
    }
    .save(&root.join(SENTINEL_FILE))
    .unwrap();
}

fn restore_root() -> PathBuf {
    let root = std::env::temp_dir().join(format!("ms-restore-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    root
}

#[test]
fn crashed_restore_wal_writer() {
    // Invoked in a subprocess below. Exit skips Connection::drop, leaving the
    // committed WAL in place exactly as an application crash would.
    let Some(root) = std::env::var_os("MINDSTREAM_TEST_RESTORE_WAL_DIR") else {
        return;
    };
    let conn = restore_fixture(Path::new(&root), "mindstream.db", "before");
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    conn.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    conn.execute("UPDATE restore_probe SET value = 'committed in WAL'", [])
        .unwrap();
    std::process::exit(0);
}

#[test]
fn restore_safety_copy_preserves_commits_from_a_crashed_wal_writer() {
    let root = restore_root();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "backup::tests::crashed_restore_wal_writer",
            "--nocapture",
        ])
        .env("MINDSTREAM_TEST_RESTORE_WAL_DIR", &root)
        .status()
        .unwrap();
    assert!(status.success());
    assert!(fs::metadata(root.join("mindstream.db-wal")).unwrap().len() > 0);
    restore_fixture(&root, PENDING_DB_FILE, "replacement")
        .close()
        .unwrap();
    prepared_sentinel(&root);
    reconcile_pending_restore(&root).unwrap();
    assert_eq!(restore_probe(&root.join("mindstream.db")), "replacement");
    let safety = fs::read_dir(&root)
        .unwrap()
        .flatten()
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("mindstream-pre-restore-")
        })
        .unwrap()
        .path();
    assert_eq!(restore_probe(&safety), "committed in WAL");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn restore_refuses_a_busy_database_without_moving_live_data() {
    let root = restore_root();
    let writer = restore_fixture(&root, "mindstream.db", "before");
    writer.pragma_update(None, "journal_mode", "WAL").unwrap();
    let reader = Connection::open(root.join("mindstream.db")).unwrap();
    reader
        .execute_batch("BEGIN; SELECT * FROM restore_probe;")
        .unwrap();
    writer
        .execute("UPDATE restore_probe SET value = 'uncheckpointed'", [])
        .unwrap();
    restore_fixture(&root, PENDING_DB_FILE, "replacement")
        .close()
        .unwrap();
    prepared_sentinel(&root);
    assert!(reconcile_pending_restore(&root).is_err());
    assert!(root.join("mindstream.db").exists());
    assert!(root.join(PENDING_DB_FILE).exists());
    assert!(root.join(SENTINEL_FILE).exists());
    assert_eq!(restore_probe(&root.join("mindstream.db")), "uncheckpointed");
    reader.execute_batch("ROLLBACK").unwrap();
    reader.close().unwrap();
    writer.close().unwrap();
    reconcile_pending_restore(&root).unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn invalid_pending_restore_preserves_live_database_and_marker() {
    let root = restore_root();
    restore_fixture(&root, "mindstream.db", "original")
        .close()
        .unwrap();
    fs::write(root.join(PENDING_DB_FILE), b"not SQLite").unwrap();
    prepared_sentinel(&root);
    assert!(reconcile_pending_restore(&root).is_err());
    assert_eq!(restore_probe(&root.join("mindstream.db")), "original");
    assert!(root.join(SENTINEL_FILE).exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn missing_pending_restore_does_not_clear_marker_or_create_database() {
    let root = restore_root();
    prepared_sentinel(&root);
    assert!(reconcile_pending_restore(&root).is_err());
    assert!(root.join(SENTINEL_FILE).exists());
    assert!(!root.join("mindstream.db").exists());
    assert!(!root.join(PENDING_DB_FILE).exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn restore_resumes_after_each_database_move_and_phase_write() {
    use super::restore::{restore_file_hash, RestoreOperation, RestorePhase};

    // Crashes before/after writing OldPreserved, and before/after Installed.
    for boundary in 0..4 {
        let root = restore_root();
        let safety_filename = "mindstream-pre-restore-interrupted.db";
        restore_fixture(&root, safety_filename, "original")
            .close()
            .unwrap();
        restore_fixture(&root, PENDING_DB_FILE, "replacement")
            .close()
            .unwrap();
        let hash = restore_file_hash(&root.join(PENDING_DB_FILE)).unwrap();
        if boundary >= 2 {
            fs::rename(root.join(PENDING_DB_FILE), root.join("mindstream.db")).unwrap();
        }
        let phase = match boundary {
            0 => RestorePhase::Prepared,
            1 | 2 => RestorePhase::OldPreserved,
            _ => RestorePhase::Installed,
        };
        RestoreOperation {
            format_version: 2,
            phase,
            safety_filename: Some(safety_filename.into()),
            pending_sha256: hash,
            portable_sha256: None,
            include_device: false,
        }
        .save(&root.join(SENTINEL_FILE))
        .unwrap();
        reconcile_pending_restore(&root).unwrap();
        reconcile_pending_restore(&root).unwrap();
        assert_eq!(restore_probe(&root.join("mindstream.db")), "replacement");
        assert_eq!(restore_probe(&root.join(safety_filename)), "original");
        assert!(!root.join(SENTINEL_FILE).exists());
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn restore_rejects_mismatched_installed_database_without_clearing_recovery_state() {
    use super::restore::{restore_file_hash, RestoreOperation, RestorePhase};
    let root = restore_root();
    restore_fixture(&root, "mindstream.db", "unexpected")
        .close()
        .unwrap();
    restore_fixture(&root, "expected.db", "expected")
        .close()
        .unwrap();
    RestoreOperation {
        format_version: 2,
        phase: RestorePhase::OldPreserved,
        safety_filename: None,
        pending_sha256: restore_file_hash(&root.join("expected.db")).unwrap(),
        portable_sha256: None,
        include_device: false,
    }
    .save(&root.join(SENTINEL_FILE))
    .unwrap();
    assert!(reconcile_pending_restore(&root).is_err());
    assert!(root.join(SENTINEL_FILE).exists());
    assert_eq!(restore_probe(&root.join("mindstream.db")), "unexpected");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn restore_retains_unexpected_wal_even_when_main_file_hash_matches() {
    use super::restore::{restore_file_hash, RestoreOperation, RestorePhase};
    let root = restore_root();
    let writer = restore_fixture(&root, "mindstream.db", "expected");
    writer.pragma_update(None, "journal_mode", "WAL").unwrap();
    let hash = restore_file_hash(&root.join("mindstream.db")).unwrap();
    writer
        .execute("UPDATE restore_probe SET value = 'later WAL commit'", [])
        .unwrap();
    RestoreOperation {
        format_version: 2,
        phase: RestorePhase::Installed,
        safety_filename: None,
        pending_sha256: hash.clone(),
        portable_sha256: None,
        include_device: false,
    }
    .save(&root.join(SENTINEL_FILE))
    .unwrap();
    assert_eq!(
        restore_file_hash(&root.join("mindstream.db")).unwrap(),
        hash
    );
    let wal = fs::read(root.join("mindstream.db-wal")).unwrap();
    assert!(reconcile_pending_restore(&root).is_err());
    assert!(root.join(SENTINEL_FILE).exists());
    assert_eq!(fs::read(root.join("mindstream.db-wal")).unwrap(), wal);
    writer.close().unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn suggested_filename_is_path_safe() {
    let name = suggested_filename();
    assert!(name.starts_with("mindstream-backup-"));
    assert!(name.ends_with(".zip"));
    // No colons — Windows would reject them in a filename.
    assert!(!name.contains(':'), "{name} contains a colon");
}

/// A backup is a copy of the whole database, and the database holds the
/// room keys this device keeps. They are sealed for this device and of no
/// use anywhere else, so the copy is to go without them: not in the table,
/// and not left behind in the file's freed pages either.
#[test]
fn backup_copy_leaves_the_room_keys_out_of_the_table_and_the_file() {
    let tmp = std::env::temp_dir().join(format!("ms-backup-keys-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let seal = crate::sync::room_keys::Seal::from_session_secret(&[5; 32]).unwrap();
    let copy = tmp.join("copy.db");
    let sealed: Vec<u8>;
    {
        let live = open_fresh_disk_db(&tmp, "live.db");
        let now = mindstream_storage_core::time::now_ms();
        live.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 pushed_rev, note_kind)
             VALUES ('note_x', NULL, 't', 'b', 0, ?1, ?1, 1, 'markdown')",
            params![now],
        )
        .unwrap();
        crate::sync::room_keys::store(&live, &seal, "note_x", &[9; 32]).unwrap();
        sealed = live
            .query_row("SELECT sealed FROM room_keys", [], |row| row.get(0))
            .unwrap();
        let escaped = copy.to_str().unwrap().replace('\'', "''");
        live.execute_batch(&format!("VACUUM INTO '{escaped}';"))
            .unwrap();
    }
    let holds = |path: &Path| {
        fs::read(path)
            .unwrap()
            .windows(sealed.len())
            .any(|window| window == sealed)
    };
    // The copy starts out with everything the live database has.
    assert!(holds(&copy));

    {
        let snapshot = Connection::open(&copy).unwrap();
        leave_device_secrets_out(&snapshot).unwrap();
        let left: i64 = snapshot
            .query_row("SELECT COUNT(*) FROM room_keys", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, 0);
        // The note itself is what the backup is for.
        let notes: i64 = snapshot
            .query_row("SELECT COUNT(*) FROM notes", [], |row| row.get(0))
            .unwrap();
        assert_eq!(notes, 1);
    }
    assert!(!holds(&copy), "the sealed key is still in the file");
    // The live database was not touched.
    assert!(holds(&tmp.join("live.db")));
    fs::remove_dir_all(&tmp).unwrap();
}

// ---------- Import-side tests ----------

fn open_fresh_disk_db(dir: &Path, filename: &str) -> Connection {
    let path = dir.join(filename);
    if path.exists() {
        fs::remove_file(&path).ok();
    }
    let mut conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    migrations::run(&mut conn).unwrap();
    conn
}

#[test]
fn validate_rejects_a_random_sqlite_file() {
    let tmp = std::env::temp_dir().join(format!("ms-import-val-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let conn = Connection::open(tmp.join("not-mindstream.db")).unwrap();
    conn.execute("CREATE TABLE foo (id INTEGER PRIMARY KEY)", [])
        .unwrap();
    let err = validate_looks_like_mindstream_db(&conn).unwrap_err();
    assert!(
        err.to_string().contains("missing"),
        "expected missing-table error, got {err}"
    );
    fs::remove_dir_all(&tmp).ok();
}

#[test]
fn sanitize_clears_sync_metadata_and_tombstones() {
    // Set up an on-disk DB that looks "fully synced" — every row
    // has etebase_uid + etag, the spaces have cursors, a tombstone
    // is queued. After sanitize, none of that should remain.
    let tmp = std::env::temp_dir().join(format!("ms-import-san-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("data.db");
    {
        let conn = open_fresh_disk_db(&tmp, "data.db");
        let now = mindstream_storage_core::time::now_ms();
        conn.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 pushed_rev, note_kind)
             VALUES ('note_x', NULL, 't', 'b', 0, ?1, ?1, 1, 'markdown')",
            params![now],
        )
        .unwrap();
        mindstream_storage_core::sync_items::live_for_tests(
            &conn, "notes", "note_x", "eu-1", "ee-1",
        );
        conn.execute(
            "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev)
             VALUES ('coll_x', NULL, 'c', 0, ?1, ?1, 1)",
            params![now],
        )
        .unwrap();
        mindstream_storage_core::sync_items::live_for_tests(
            &conn,
            "collections",
            "coll_x",
            "eu-c",
            "ee-c",
        );
        conn.execute(
            "UPDATE spaces SET collection_uid = 'uid-v', stoken = 'stok-v' WHERE id = 'vault'",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO account (id, server_url, username, stoken)
             VALUES (1, 'https://sync.example', 'ada', 'stok-a')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sync_items (kind, uid, space_id, state)
             VALUES ('note', 'gone-1', 'vault', 'retiring')",
            [],
        )
        .unwrap();
    }

    sanitize_staged_file(&db_path).unwrap();

    let conn = Connection::open(&db_path).unwrap();
    let (uid, etag, dirty): (Option<String>, Option<String>, i64) = conn
        .query_row(
            "SELECT (SELECT uid FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), (SELECT etag FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), (rev > pushed_rev) FROM notes WHERE id = 'note_x'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert!(uid.is_none());
    assert!(etag.is_none());
    assert_eq!(dirty, 1, "sanitized row must be marked dirty for re-push");
    let coll_uid: Option<String> = conn
        .query_row(
            "SELECT (SELECT uid FROM sync_items WHERE kind = 'folder' AND row_id = collections.id AND state = 'live') FROM collections WHERE id = 'coll_x'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(coll_uid.is_none());
    let vault: (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT collection_uid, stoken FROM spaces WHERE id = 'vault'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(vault, (None, None));
    let accounts: i64 = conn
        .query_row("SELECT COUNT(*) FROM account", [], |r| r.get(0))
        .unwrap();
    assert_eq!(accounts, 0);
    let tomb_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sync_items WHERE state = 'retiring'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tomb_count, 0);
    fs::remove_dir_all(&tmp).ok();
}

fn seed_backup_db(conn: &Connection, label: &str) {
    let now = mindstream_storage_core::time::now_ms();
    conn.execute(
        "INSERT INTO collections (id, parent_collection_id, name, position, created, modified,
                 pushed_rev)
             VALUES (?1, NULL, ?2, 0, ?3, ?3, 1)",
        params![format!("coll_{label}"), format!("Folder {label}"), now],
    )
    .unwrap();
    mindstream_storage_core::sync_items::live_for_tests(
        conn,
        "collections",
        &format!("coll_{label}"),
        "eu-c",
        "ee-c",
    );
    conn.execute(
        "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 pushed_rev, note_kind)
             VALUES (?1, ?2, ?3, 'body', 0, ?4, ?4, 1, 'markdown')",
        params![
            format!("note_{label}"),
            format!("coll_{label}"),
            format!("Note {label}"),
            now,
        ],
    )
    .unwrap();
    mindstream_storage_core::sync_items::live_for_tests(
        conn,
        "notes",
        &format!("note_{label}"),
        "eu-n",
        "ee-n",
    );
    conn.execute(
        "INSERT INTO note_tags(note_id, tag) VALUES (?1, ?2)",
        params![format!("note_{label}"), "tag-x"],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                 pushed_rev, content_hash)
             VALUES (?1, ?2, 'image/png', X'8950', 2, ?3, ?3, 1, 'hash_' || ?1)",
        params![format!("asset_{label}"), format!("note_{label}"), now],
    )
    .unwrap();
    mindstream_storage_core::sync_items::live_for_tests(
        conn,
        "assets",
        &format!("asset_{label}"),
        "eu-a",
        "etag",
    );
}

#[test]
fn merge_adds_missing_rows_and_strips_sync_metadata() {
    let live_db = open_memory_for_tests();
    seed_notes_and_folders(&live_db); // some pre-existing local content
    let backup_conn = Connection::open_in_memory().unwrap();
    backup_conn
        .pragma_update(None, "foreign_keys", "ON")
        .unwrap();
    {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        migrations::run(&mut conn).unwrap();
        seed_backup_db(&conn, "BACKUP");
        // Drain the prepared in-memory backup into the test's
        // `backup_conn` via the SQL serialise dance isn't really
        // needed — just seed `backup_conn` directly.
        drop(conn);
    }
    // Easier: seed the original `backup_conn` directly.
    let backup_conn = {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        migrations::run(&mut conn).unwrap();
        seed_backup_db(&conn, "BACKUP");
        mindstream_storage_core::plugin_data::write(
            &mut conn,
            "com.example.p",
            "note_BACKUP",
            &[("day".into(), Some("\"2026-12-08\"".into()))],
        )
        .unwrap();
        conn
    };

    let report = live_db
        .with_conn_mut(|live| Ok(merge_into(live, &backup_conn)?))
        .unwrap();
    assert_eq!(report.folders_added, 1);
    assert_eq!(report.notes_added, 1);
    assert_eq!(report.assets_added, 1);
    assert_eq!(report.notes_orphaned, 0);

    // The imported note must have NULL etebase metadata + dirty=1.
    let (uid, etag, dirty): (Option<String>, Option<String>, i64) = live_db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT uid FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), (SELECT etag FROM sync_items WHERE kind = 'note' AND row_id = notes.id AND state = 'live'), (rev > pushed_rev) FROM notes WHERE id = 'note_BACKUP'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap();
    assert!(uid.is_none());
    assert!(etag.is_none());
    assert_eq!(dirty, 1);

    // Tag carried over.
    let tag_count: i64 = live_db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM note_tags WHERE note_id = 'note_BACKUP'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(tag_count, 1);

    // Plugin data carried over.
    let data = live_db
        .with_conn(|c| {
            Ok(mindstream_storage_core::plugin_data::subject(
                c,
                "com.example.p",
                "note_BACKUP",
            )?)
        })
        .unwrap()
        .unwrap()
        .entries;
    assert_eq!(data.get("day").map(String::as_str), Some("\"2026-12-08\""));

    // Asset carried, with stripped UID + dirty=1.
    let asset_uid: Option<String> = live_db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT (SELECT uid FROM sync_items WHERE kind = 'asset' AND row_id = assets.id AND state = 'live') FROM assets WHERE id = 'asset_BACKUP'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(asset_uid.is_none());
}

#[test]
fn merge_skips_rows_whose_id_already_exists_locally() {
    let live_db = open_memory_for_tests();
    let backup_conn = {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        migrations::run(&mut conn).unwrap();
        seed_backup_db(&conn, "SHARED");
        conn
    };
    // First merge brings the row in.
    let r1 = live_db
        .with_conn_mut(|live| Ok(merge_into(live, &backup_conn)?))
        .unwrap();
    assert_eq!(r1.notes_added, 1);
    // Second merge against the same backup must be a no-op.
    let r2 = live_db
        .with_conn_mut(|live| Ok(merge_into(live, &backup_conn)?))
        .unwrap();
    assert_eq!(r2.notes_added, 0);
    assert_eq!(r2.folders_added, 0);
    assert_eq!(r2.assets_added, 0);
}

#[test]
fn merge_reroutes_orphan_note_parents_to_root() {
    // Seed a backup with a note whose parent_collection_id refers
    // to a folder the backup *also* won't have (FKs disabled for
    // the seed step to allow the deliberately-broken state). This
    // simulates the case where the user merged piecemeal and the
    // folder never made it across.
    let live_db = open_memory_for_tests();
    let backup_conn = {
        let mut conn = Connection::open_in_memory().unwrap();
        migrations::run(&mut conn).unwrap();
        // `migrations::run` re-enables FKs at the end. Toggle off
        // *after* it so the deliberately dangling reference can be
        // inserted for this test.
        conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
        let now = mindstream_storage_core::time::now_ms();
        conn.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 pushed_rev, note_kind)
             VALUES ('note_orphan', 'coll_missing', 'orphan', '', 0, ?1, ?1, 1, 'markdown')",
            params![now],
        )
        .unwrap();
        conn
    };

    let report = live_db
        .with_conn_mut(|live| Ok(merge_into(live, &backup_conn)?))
        .unwrap();
    assert_eq!(report.notes_added, 1);
    assert_eq!(report.notes_orphaned, 1);
    let parent: Option<String> = live_db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT parent_collection_id FROM notes WHERE id = 'note_orphan'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(parent.is_none(), "orphan note must land at root");
}

#[test]
fn merge_preserves_assets_with_a_deleted_creator_and_skips_unreferenced_blobs() {
    let live_db = open_memory_for_tests();
    let mut backup = Connection::open_in_memory().unwrap();
    migrations::run(&mut backup).unwrap();
    seed_backup_db(&backup, "BACKUP");
    backup
        .execute_batch(
            "INSERT INTO notes(id, title, body, created, modified)
         VALUES ('survivor', 'Survivor', '![pic](asset:mindstream/asset_BACKUP)', 1, 1);
         INSERT INTO asset_refs(asset_id, note_id) VALUES ('asset_BACKUP', 'survivor');
         DELETE FROM notes WHERE id = 'note_BACKUP';
         INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created, modified, content_hash)
         VALUES ('orphan', NULL, 'image/png', X'01', 1, 1, 1, 'hash_' || 'orphan');",
        )
        .unwrap();
    live_db
        .with_conn_mut(|c| {
            let report = merge_into(c, &backup)?;
            assert_eq!(report.notes_added, 1);
            assert_eq!(report.assets_added, 1);
            let owner: String = c.query_row(
                "SELECT owning_note_id FROM assets WHERE id = 'asset_BACKUP'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(owner, "survivor");
            assert_eq!(
                crate::assets::sweep_unreferenced_markdown_assets_inner(c)?,
                0
            );
            assert_eq!(
                crate::assets::load_only_for_tests(c, "asset_BACKUP")?.bytes,
                vec![0x89, 0x50]
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn merge_restores_every_referrer_of_a_deduplicated_asset() {
    let live_db = open_memory_for_tests();
    let mut backup = Connection::open_in_memory().unwrap();
    migrations::run(&mut backup).unwrap();
    seed_backup_db(&backup, "BACKUP");
    backup
        .execute_batch(
            "INSERT INTO notes(id, title, body, created, modified)
         VALUES ('survivor', 'Survivor', '![pic](asset:mindstream/asset_BACKUP)', 1, 1);
         INSERT INTO asset_refs(asset_id, note_id) VALUES ('asset_BACKUP', 'survivor');",
        )
        .unwrap();
    live_db
        .with_conn_mut(|c| {
            merge_into(c, &backup)?;
            // A second merge can restore a note while its blob already exists.
            crate::notes::purge(c, "survivor")?;
            let report = merge_into(c, &backup)?;
            assert_eq!(report.assets_added, 0);
            crate::notes::purge(c, "note_BACKUP")?;
            assert_eq!(
                crate::assets::load_only_for_tests(c, "asset_BACKUP")?.bytes,
                vec![0x89, 0x50]
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn merge_skips_assets_whose_owner_isnt_present() {
    // Backup has an asset, but the owning note didn't come over
    // (and isn't already present locally either — truly orphaned).
    // We refuse to import a dangling blob.
    let live_db = open_memory_for_tests();
    let backup_conn = {
        let mut conn = Connection::open_in_memory().unwrap();
        migrations::run(&mut conn).unwrap();
        // Toggle FKs off *after* migrations so the dangling
        // owning_note_id can be inserted.
        conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
        let now = mindstream_storage_core::time::now_ms();
        conn.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                 pushed_rev, content_hash)
             VALUES ('asset_orphan_blob', 'note_missing', 'image/png', X'8950', 2, ?1, ?1, 1,
                     'hash_' || 'asset_orphan_blob')",
            params![now],
        )
        .unwrap();
        conn
    };

    let report = live_db
        .with_conn_mut(|live| Ok(merge_into(live, &backup_conn)?))
        .unwrap();
    assert_eq!(report.assets_added, 0, "orphan blob must not be imported");
}

#[test]
fn merge_does_not_overwrite_existing_local_notes() {
    // A note id present in both local and backup must keep its
    // local content — merge is insert-only, never update.
    let live_db = open_memory_for_tests();
    live_db
        .with_conn(|c| {
            let now = mindstream_storage_core::time::now_ms();
            c.execute(
                "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 pushed_rev, note_kind)
             VALUES ('note_collision', NULL, 'local', '', 0, ?1, ?1, 1, 'markdown')",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();
    let backup_conn = {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        migrations::run(&mut conn).unwrap();
        let now = mindstream_storage_core::time::now_ms();
        conn.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified,
                 pushed_rev, note_kind)
             VALUES ('note_collision', NULL, 'backup', '', 0, ?1, ?1, 1, 'markdown')",
            params![now],
        )
        .unwrap();
        conn
    };

    let report = live_db
        .with_conn_mut(|live| Ok(merge_into(live, &backup_conn)?))
        .unwrap();
    assert_eq!(report.notes_added, 0, "id collision must skip insert");
    let title: String = live_db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT title FROM notes WHERE id = 'note_collision'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(title, "local", "local content must be preserved");
}

#[test]
fn merge_keeps_existing_root_parent_and_preserves_tag_crdt() {
    let live_db = open_memory_for_tests();
    let mut backup = Connection::open_in_memory().unwrap();
    migrations::run(&mut backup).unwrap();
    seed_backup_db(&backup, "SAME");
    seed_backup_db(&backup, "PARENT");
    backup
        .execute(
            "UPDATE collections SET parent_collection_id = 'coll_PARENT' WHERE id = 'coll_SAME'",
            [],
        )
        .unwrap();
    let state = crate::sync::tags_crdt::init(&["tag-x".to_string()]);
    backup
        .execute(
            "UPDATE notes SET tags_state = ?1 WHERE id = 'note_SAME'",
            params![state],
        )
        .unwrap();
    live_db
        .with_conn(|c| {
            seed_backup_db(c, "SAME");
            c.execute("DELETE FROM notes WHERE id = 'note_SAME'", [])?;
            Ok(())
        })
        .unwrap();
    live_db
        .with_conn_mut(|c| Ok(merge_into(c, &backup)?))
        .unwrap();
    live_db
        .with_conn(|c| {
            let parent: Option<String> = c.query_row(
                "SELECT parent_collection_id FROM collections WHERE id = 'coll_SAME'",
                [],
                |r| r.get(0),
            )?;
            assert!(parent.is_none());
            let imported: Vec<u8> = c.query_row(
                "SELECT tags_state FROM notes WHERE id = 'note_SAME'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(imported, state);
            assert_eq!(crate::sync::tags_crdt::tags(&imported), vec!["tag-x"]);
            Ok(())
        })
        .unwrap();
}

#[test]
fn merge_into_read_only_destination_rolls_back_every_import() {
    let live_db = open_memory_for_tests();
    let mut backup = Connection::open_in_memory().unwrap();
    migrations::run(&mut backup).unwrap();
    seed_backup_db(&backup, "SHARED");
    seed_backup_db(&backup, "NEW");
    live_db
        .with_conn_mut(|c| {
            seed_backup_db(c, "SHARED");
            c.execute("DELETE FROM notes WHERE id = 'note_SHARED'", [])?;
            mindstream_storage_core::spaces::share_for_tests(
                c,
                "scope",
                Some("read_only"),
                Some("bo"),
                false,
            )?;
            c.execute(
                "UPDATE collections SET space_id = 'scope', anchor = 1 WHERE id = 'coll_SHARED'",
                [],
            )?;
            assert!(merge_into(c, &backup).is_err());
            assert_eq!(
                c.query_row("SELECT count(*) FROM notes", [], |r| r.get::<_, i64>(0))?,
                0
            );
            assert_eq!(
                c.query_row(
                    "SELECT count(*) FROM collections WHERE id = 'coll_NEW'",
                    [],
                    |r| r.get::<_, i64>(0)
                )?,
                0
            );
            Ok(())
        })
        .unwrap();
}
