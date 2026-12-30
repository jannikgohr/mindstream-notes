use super::*;
use crate::collections::{create as create_collection, CreateCollection};
use crate::db::open_memory_for_tests;
use crate::error::AppError;
use crate::notes::{create as create_note, CreateNote};
use crate::tree_batch::TreeItemRef;
use rusqlite::params;

fn make_folder(db: &Db, name: &str, parent: Option<String>) -> String {
    db.with_conn(|c| {
        create_collection(
            c,
            CreateCollection {
                name: name.into(),
                parent_collection_id: parent,
            },
        )
    })
    .unwrap()
    .id
}

fn make_note(db: &Db, parent: Option<String>) -> String {
    db.with_conn(|c| {
        create_note(
            c,
            CreateNote {
                title: Some("n".into()),
                body: Some("".into()),
                parent_collection_id: parent,
                note_kind: None,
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

fn trash(db: &Db, item: TreeItemRef) {
    db.with_conn_mut(|c| crate::tree_batch::trash_many_items(c, vec![item]))
        .unwrap();
}

fn trashed_note(db: &Db) -> String {
    let id = make_note(db, None);
    trash(db, TreeItemRef::Note { id: id.clone() });
    id
}

fn trashed_folder(db: &Db, name: &str) -> String {
    let id = make_folder(db, name, None);
    trash(db, TreeItemRef::Folder { id: id.clone() });
    id
}

#[test]
fn empty_trash_clears_trashed_rows() {
    let db = open_memory_for_tests();
    let n1 = trashed_note(&db);
    let f1 = trashed_folder(&db, "f");
    let keep = make_note(&db, None);

    let before = db.with_conn(|c| counts(c, None)).unwrap();
    assert_eq!(before.notes, 1);
    assert_eq!(before.folders, 1);

    let deleted = db.with_conn_mut(empty).unwrap();
    assert_eq!(deleted.notes, 1);
    assert_eq!(deleted.folders, 1);

    let after = db.with_conn(|c| counts(c, None)).unwrap();
    assert_eq!(after.notes, 0);
    assert_eq!(after.folders, 0);

    // The non-trashed note survives.
    db.with_conn(|c| crate::notes::load(c, &keep)).unwrap();
    // The trashed ones are gone.
    assert!(db.with_conn(|c| crate::notes::load(c, &n1)).is_err());
    assert!(db.with_conn(|c| crate::collections::get(c, &f1)).is_err());
}

#[test]
fn empty_trash_counts_recursive_descendants() {
    let db = open_memory_for_tests();
    // A trashed folder takes what is in it along, two levels deep.
    let outer = make_folder(&db, "outer", None);
    let inner = make_folder(&db, "inner", Some(outer.clone()));
    let _nested = make_note(&db, Some(inner.clone()));
    let _direct = make_note(&db, Some(outer.clone()));
    trash(&db, TreeItemRef::Folder { id: outer.clone() });

    let c = db.with_conn(|c| counts(c, None)).unwrap();
    assert_eq!(c.folders, 2, "outer + inner");
    assert_eq!(c.notes, 2, "nested + direct");

    db.with_conn_mut(empty).unwrap();
    let after = db.with_conn(|c| counts(c, None)).unwrap();
    assert_eq!(after.notes, 0);
    assert_eq!(after.folders, 0);
}

#[test]
fn empty_trash_is_noop_when_trash_is_empty() {
    let db = open_memory_for_tests();
    let _keep = make_note(&db, None);
    let deleted = db.with_conn_mut(empty).unwrap();
    assert_eq!(deleted.notes, 0);
    assert_eq!(deleted.folders, 0);
}

// ---------- Retention sweep ----------

#[test]
fn the_scheduler_goes_by_no_setting_until_the_window_tells_it_one() {
    let scheduler = TrashRetentionScheduler::default();
    assert_eq!(scheduler.own_days(), 0);
    for days in [30, 0, 7] {
        scheduler.set(days);
        assert_eq!(scheduler.own_days(), days);
    }
}

#[test]
fn a_sweep_that_may_delete_nothing_yet_is_tried_again_soon() {
    let db = open_memory_for_tests();
    let note = trashed_note(&db);
    force_trashed_at_note(&db, &note, days_ago(60));
    let sweep = |signed_in| db.with_conn_mut(|c| sweep(c, 30, signed_in));

    let unread = wait_after(sweep(true));
    assert_eq!(unread, Duration::from_secs(DISABLED_POLL_SECS));
    db.with_conn(|c| crate::notes::load(c, &note)).unwrap();

    let hour = Duration::from_secs(SWEEP_TICK_SECS);
    assert_eq!(wait_after(sweep(false)), hour);
    assert!(db.with_conn(|c| crate::notes::load(c, &note)).is_err());
    assert_eq!(wait_after(sweep(false)), hour);
    assert_eq!(wait_after(Err(AppError::NotFound("db".into()))), hour);
}

fn trashed_at_of_folder(db: &Db, id: &str) -> Option<i64> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT trashed_at FROM collections WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

fn days_ago(days: i64) -> i64 {
    mindstream_storage_core::time::now_ms() - days * 86_400_000
}

fn force_trashed_at_note(db: &Db, id: &str, at: i64) {
    db.with_conn(|c| {
        c.execute(
            "UPDATE notes SET trashed_at = ?1 WHERE id = ?2",
            params![at, id],
        )?;
        Ok(())
    })
    .unwrap();
}

fn force_trashed_at_folder(db: &Db, id: &str, at: i64) {
    db.with_conn(|c| {
        c.execute(
            "UPDATE collections SET trashed_at = ?1 WHERE id = ?2",
            params![at, id],
        )?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn trashing_again_keeps_the_original_trashed_at() {
    // Retention counts from when the row first went to the trash.
    let db = open_memory_for_tests();
    let id = trashed_folder(&db, "inner");
    let stamp = 1_577_836_800_000;
    force_trashed_at_folder(&db, &id, stamp);

    trash(&db, TreeItemRef::Folder { id: id.clone() });

    assert_eq!(trashed_at_of_folder(&db, &id), Some(stamp));
}

#[test]
fn sweep_purges_only_items_older_than_retention() {
    let db = open_memory_for_tests();
    let old_note = trashed_note(&db);
    let new_note = trashed_note(&db);
    let untouched = make_note(&db, None);

    // 60 days ago vs. now — with retention=30 only the old one ages out.
    let long_ago = days_ago(60);
    force_trashed_at_note(&db, &old_note, long_ago);

    let warned_of = db.with_conn(|c| counts(c, Some(30))).unwrap();
    assert_eq!((warned_of.notes, warned_of.folders), (1, 0));
    let purged = db.with_conn_mut(|c| sweep(c, 30, false)).unwrap();
    assert_eq!(purged, Some(1), "only one item past the cutoff");

    assert!(db.with_conn(|c| crate::notes::load(c, &old_note)).is_err());
    db.with_conn(|c| crate::notes::load(c, &new_note)).unwrap();
    db.with_conn(|c| crate::notes::load(c, &untouched)).unwrap();
}

#[test]
fn a_vault_with_an_account_sweeps_nothing_without_a_session() {
    let db = open_memory_for_tests();
    let note = trashed_note(&db);
    force_trashed_at_note(&db, &note, days_ago(60));
    db.with_conn(|c| {
        c.execute(
            "UPDATE spaces SET collection_uid = 'c' WHERE id = 'vault'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(db.with_conn_mut(|c| sweep(c, 30, false)).unwrap(), None);
    db.with_conn(|c| crate::notes::load(c, &note)).unwrap();
}

#[test]
fn sweep_cascades_through_trashed_folder_descendants() {
    let db = open_memory_for_tests();
    let folder = trashed_folder(&db, "old");
    let nested_note = make_note(&db, Some(folder.clone()));
    let nested_sub = make_folder(&db, "nested", Some(folder.clone()));
    let deep_note = make_note(&db, Some(nested_sub.clone()));

    force_trashed_at_folder(&db, &folder, days_ago(90));

    let purged = db.with_conn_mut(|c| sweep(c, 30, false)).unwrap();
    // top-level: one folder + zero notes (the nested ones don't
    // count toward the return value; they ride the cascade).
    assert_eq!(purged, Some(1));

    assert!(db
        .with_conn(|c| crate::collections::get(c, &folder))
        .is_err());
    assert!(db
        .with_conn(|c| crate::notes::load(c, &nested_note))
        .is_err());
    assert!(db
        .with_conn(|c| crate::collections::get(c, &nested_sub))
        .is_err());
    assert!(db.with_conn(|c| crate::notes::load(c, &deep_note)).is_err());
}

#[test]
fn sweep_with_zero_days_is_noop() {
    // The `data.trashRetentionDays = forever` mapping in the JS
    // layer becomes days=0 over the wire; that means "do nothing"
    // rather than "purge everything".
    let db = open_memory_for_tests();
    let id = trashed_note(&db);
    force_trashed_at_note(&db, &id, days_ago(365));

    assert_eq!(db.with_conn_mut(|c| sweep(c, 0, false)).unwrap(), None);
    db.with_conn(|c| crate::notes::load(c, &id)).unwrap();
}

#[test]
fn sweep_returns_zero_without_starting_transaction_work_when_nothing_is_old() {
    let db = open_memory_for_tests();
    let fresh_note = trashed_note(&db);
    let fresh_folder = trashed_folder(&db, "fresh");

    let purged = db.with_conn_mut(|c| sweep(c, 30, false)).unwrap();
    assert_eq!(purged, Some(0));

    db.with_conn(|c| crate::notes::load(c, &fresh_note))
        .unwrap();
    db.with_conn(|c| crate::collections::get(c, &fresh_folder))
        .unwrap();
}

// ---------- Server-side tombstones for pushed items ----------
//
// A purge (manual or retention-aged) must queue an etebase delete for every
// item that was ever pushed, so the deletion propagates to other devices.
// The earlier tests all use freshly-created rows with no `etebase_uid`, so
// they never exercise the tombstone-queuing branches — these do.

fn set_note_uid(db: &Db, id: &str, uid: &str) {
    db.with_conn(|c| {
        mindstream_storage_core::sync_items::live_for_tests(c, "notes", id, uid, "etag");
        Ok(())
    })
    .unwrap();
}

fn set_folder_uid(db: &Db, id: &str, uid: &str) {
    db.with_conn(|c| {
        mindstream_storage_core::sync_items::live_for_tests(c, "collections", id, uid, "etag");
        Ok(())
    })
    .unwrap();
}

fn add_pushed_asset(db: &Db, note_id: &str, uid: &str) {
    let now = mindstream_storage_core::time::now_ms();
    let id = uuid::Uuid::new_v4().to_string();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                 content_hash)
             VALUES (?1, ?2, 'image/png', ?3, 3, ?4, ?4, 'hash_' || ?1)",
            params![id, note_id, vec![1u8, 2, 3], now],
        )?;
        mindstream_storage_core::sync_items::live_for_tests(c, "assets", &id, uid, "etag");
        Ok(())
    })
    .unwrap();
}

fn tombstone_kinds(db: &Db) -> Vec<String> {
    db.with_conn(|c| {
        let mut stmt =
            c.prepare("SELECT kind FROM sync_items WHERE state = 'retiring' ORDER BY kind")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .unwrap()
}

#[test]
fn empty_trash_queues_tombstones_only_for_pushed_items() {
    let db = open_memory_for_tests();

    // A pushed note with a pushed asset, and a pushed folder.
    let pushed_note = trashed_note(&db);
    set_note_uid(&db, &pushed_note, "note-uid-1");
    add_pushed_asset(&db, &pushed_note, "asset-uid-1");
    let pushed_folder = trashed_folder(&db, "shared");
    set_folder_uid(&db, &pushed_folder, "folder-uid-1");

    // A never-pushed note (no etebase_uid) must NOT produce a tombstone.
    let _local = trashed_note(&db);

    db.with_conn_mut(empty).unwrap();

    let kinds = tombstone_kinds(&db);
    assert_eq!(
        kinds,
        vec![
            "asset".to_string(),
            "folder".to_string(),
            "note".to_string()
        ],
        "one tombstone each for the pushed note, its asset and the pushed folder"
    );
}

#[test]
fn sweep_queues_tombstones_for_aged_pushed_items() {
    let db = open_memory_for_tests();
    let long_ago = days_ago(60);

    let note = trashed_note(&db);
    set_note_uid(&db, &note, "s-note-1");
    add_pushed_asset(&db, &note, "s-asset-1");
    force_trashed_at_note(&db, &note, long_ago);

    let folder = trashed_folder(&db, "aged");
    set_folder_uid(&db, &folder, "s-folder-1");
    force_trashed_at_folder(&db, &folder, long_ago);
    let inside = make_folder(&db, "inside", Some(folder.clone()));
    set_folder_uid(&db, &inside, "s-folder-2");

    let purged = db.with_conn_mut(|c| sweep(c, 30, false)).unwrap();
    assert_eq!(purged, Some(2), "the aged note and folder");

    let kinds = tombstone_kinds(&db);
    let folders = kinds.iter().filter(|kind| *kind == "folder").count();
    assert_eq!(folders, 2, "the folder inside has an item of its own");
    assert!(kinds.contains(&"note".to_string()));
    assert!(kinds.contains(&"asset".to_string()));
    assert!(kinds.contains(&"folder".to_string()));
}

/// A folder shared by this account and one shared with it by someone else,
/// each with a trashed note in it, and a trashed note in the vault.
fn trash_in_every_space(db: &Db) -> (String, String, String) {
    let mine = make_folder(db, "mine", None);
    let theirs = make_folder(db, "theirs", None);
    db.with_conn(|c| {
        mindstream_storage_core::spaces::share_for_tests(c, "own", Some("admin"), None, true)?;
        mindstream_storage_core::spaces::share_for_tests(
            c,
            "other",
            Some("read_write"),
            Some("bo"),
            false,
        )?;
        c.execute_batch(&format!(
            "UPDATE collections SET space_id = 'own', anchor = 1 WHERE id = '{mine}';
             UPDATE collections SET space_id = 'other', anchor = 1 WHERE id = '{theirs}';"
        ))?;
        Ok(())
    })
    .unwrap();
    let in_vault = trashed_note(db);
    let in_mine = make_note(db, Some(mine));
    let in_theirs = make_note(db, Some(theirs));
    for id in [&in_mine, &in_theirs] {
        trash(db, TreeItemRef::Note { id: id.clone() });
    }
    (in_vault, in_mine, in_theirs)
}

#[test]
fn empty_trash_purges_the_vault_and_owned_folders_only() {
    let db = open_memory_for_tests();
    let (in_vault, in_mine, in_theirs) = trash_in_every_space(&db);

    let counts = db.with_conn(|c| counts(c, None)).unwrap();
    assert_eq!(counts.notes, 2);
    db.with_conn_mut(empty).unwrap();

    assert!(db.with_conn(|c| crate::notes::load(c, &in_vault)).is_err());
    assert!(db.with_conn(|c| crate::notes::load(c, &in_mine)).is_err());
    let kept = db.with_conn(|c| crate::notes::load(c, &in_theirs)).unwrap();
    assert!(kept.summary.trashed, "a member's trash stays flagged");
}

#[test]
fn sweep_purges_the_vault_and_owned_folders_only() {
    let db = open_memory_for_tests();
    let (in_vault, in_mine, in_theirs) = trash_in_every_space(&db);
    for id in [&in_vault, &in_mine, &in_theirs] {
        force_trashed_at_note(&db, id, days_ago(60));
    }

    let purged = db.with_conn_mut(|c| sweep(c, 30, false)).unwrap();
    assert_eq!(purged, Some(2));
    let kept = db.with_conn(|c| crate::notes::load(c, &in_theirs)).unwrap();
    assert!(kept.summary.trashed);
}

#[test]
fn empty_trash_keeps_a_trashed_folder_holding_someone_elses_share() {
    let db = open_memory_for_tests();
    let (_, _, in_theirs) = trash_in_every_space(&db);
    let theirs = db
        .with_conn(|c| crate::notes::load(c, &in_theirs))
        .unwrap()
        .summary
        .parent_collection_id
        .unwrap();
    let holder = make_folder(&db, "holder", None);
    db.with_conn(|c| {
        c.execute(
            "UPDATE collections SET parent_collection_id = ?1 WHERE id = ?2",
            params![holder, theirs],
        )?;
        Ok(())
    })
    .unwrap();
    trash(&db, TreeItemRef::Folder { id: holder.clone() });

    assert_eq!(db.with_conn(|c| counts(c, None)).unwrap().folders, 0);
    db.with_conn_mut(empty).unwrap();
    db.with_conn(|c| crate::collections::get(c, &holder))
        .unwrap();
    db.with_conn(|c| crate::collections::get(c, &theirs))
        .unwrap();
    let tombstones: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM sync_items WHERE state = 'retiring'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(tombstones, 0);
}
