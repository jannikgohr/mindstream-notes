//! A folder taken out of the trash on one device while another deletes it
//! for good, against a running sync server, see `space_format`. Every test
//! starts with the folder F in the trash on both devices: the note N with an
//! image in it, and the subfolder S with the note M.

use mindstream_storage_core::assets::{self, UploadAsset};
use mindstream_storage_core::tree_batch::{
    move_many_items, restore_many_items, trash_many_items, TreeItemRef,
};
use mindstream_storage_core::{collections, notes, trash};

use super::quarantine::{new_note, shared_space, signup};
use super::space_format::run_ok;
use super::*;

pub(super) struct Device<'a> {
    pub(super) db: Db,
    pub(super) account: &'a (Account, String),
}

pub(super) fn folder(id: &str) -> Vec<TreeItemRef> {
    vec![TreeItemRef::Folder { id: id.into() }]
}

pub(super) fn note(id: &str) -> Vec<TreeItemRef> {
    vec![TreeItemRef::Note { id: id.into() }]
}

const RENAME: &str = "UPDATE collections SET name = 'G', rev = rev + 1 WHERE id = 'F'";
const ALL: [&str; 4] = ["F", "F/N", "F/S", "F/S/M"];

impl<'a> Device<'a> {
    pub(super) fn new(account: &'a (Account, String)) -> Self {
        let db = open_memory_for_tests();
        Self { db, account }
    }

    pub(super) fn sync(&self) -> SyncDelta {
        run_ok(&self.db, &self.account.0, &self.account.1)
    }

    pub(super) fn add_folder(&self, id: &str, parent: Option<&str>) {
        self.db
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO collections (id, name, parent_collection_id, created, modified, moved_at)
                     VALUES (?1, ?1, ?2, 1, 1, 1)",
                    params![id, parent],
                )?;
                Ok(())
            })
            .unwrap();
    }

    pub(super) fn add_note(&self, id: &str, parent: &str) {
        new_note(&self.db, id);
        self.db
            .with_conn(|c| {
                c.execute(
                    "UPDATE notes SET parent_collection_id = ?2, title = ?1 WHERE id = ?1",
                    params![id, parent],
                )?;
                Ok(())
            })
            .unwrap();
    }

    /// The first note it is added to is the one its item names.
    pub(super) fn add_image(&self, note: &str) {
        self.db
            .with_conn(|c| {
                let image = assets::upload(
                    c,
                    UploadAsset {
                        owning_note_id: note.into(),
                        mime_type: "image/png".into(),
                        bytes: b"image".to_vec(),
                    },
                )?;
                let body = format!("![](asset:mindstream/{})", image.summary.id);
                c.execute("UPDATE notes SET body = ?2 WHERE id = ?1", [note, &body])?;
                Ok(())
            })
            .unwrap();
    }

    pub(super) fn purge(&self, note: &str) {
        self.db.with_conn_mut(|c| notes::purge(c, note)).unwrap();
    }

    pub(super) fn trash(&self, items: Vec<TreeItemRef>) {
        self.db
            .with_conn_mut(|c| trash_many_items(c, items))
            .unwrap();
    }

    pub(super) fn restore(&self, items: Vec<TreeItemRef>) {
        self.db
            .with_conn_mut(|c| restore_many_items(c, items))
            .unwrap();
    }

    pub(super) fn delete_for_good(&self) {
        self.db.with_conn_mut(trash::empty).unwrap();
        assert_eq!(self.holds(), [""; 0]);
    }

    /// Every row by its path, with `!` in front when it is in the trash.
    pub(super) fn holds(&self) -> Vec<String> {
        self.db
            .with_conn(|c| {
                let mut stmt = c.prepare(
                    "WITH RECURSIVE tree(id, path, trashed) AS (
                         SELECT id, id, trashed_at IS NOT NULL FROM collections
                          WHERE parent_collection_id IS NULL
                         UNION ALL
                         SELECT c.id, t.path || '/' || c.id, t.trashed OR c.trashed_at IS NOT NULL
                           FROM collections c JOIN tree t ON c.parent_collection_id = t.id
                     )
                     SELECT iif(trashed, '!', '') || path FROM tree
                     UNION ALL
                     SELECT iif(COALESCE(t.trashed, 0) OR n.trashed_at IS NOT NULL, '!', '')
                            || COALESCE(t.path || '/', '') || n.id
                       FROM notes n LEFT JOIN tree t ON t.id = n.parent_collection_id
                      ORDER BY 1",
                )?;
                let rows = stmt.query_map([], |r| r.get(0))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            })
            .unwrap()
    }

    pub(super) fn change(&self, sql: &str) {
        self.db.with_conn(|c| Ok(c.execute_batch(sql)?)).unwrap();
    }

    /// The image in the note N, by the id its body names.
    pub(super) fn image(&self) -> Vec<u8> {
        self.db
            .with_conn(|c| {
                let body: String =
                    c.query_row("SELECT body FROM notes WHERE id = 'N'", [], |r| r.get(0))?;
                let id = body.rsplit('/').next().unwrap().trim_end_matches(')');
                Ok(assets::load_for_note(c, "N", id)?.bytes)
            })
            .unwrap()
    }

    pub(super) fn unsent(&self) -> i64 {
        self.db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT (SELECT COUNT(*) FROM notes WHERE rev > pushed_rev)
                          + (SELECT COUNT(*) FROM collections WHERE rev > pushed_rev)
                          + (SELECT COUNT(*) FROM sync_items WHERE state = 'retiring')",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
    }
}

/// F in the trash on every device of `N`.
fn trashed<'a, const N: usize>(account: &'a (Account, String)) -> [Device<'a>; N] {
    let devices: [Device; N] = std::array::from_fn(|_| Device::new(account));
    let a = &devices[0];
    a.add_folder("F", None);
    a.add_folder("S", Some("F"));
    a.add_note("N", "F");
    a.add_note("M", "S");
    a.add_image("N");
    a.sync();
    a.trash(folder("F"));
    a.sync();
    for device in &devices {
        device.sync();
        assert_eq!(device.holds(), ALL.map(|path| format!("!{path}")));
        assert_eq!(device.image(), b"image");
    }
    devices
}

/// Sync until nobody has anything to send, and check that all hold `paths`.
pub(super) fn all_hold(devices: &[&Device], paths: &[&str]) {
    for _ in 0..3 {
        for device in devices {
            device.sync();
        }
    }
    for (index, device) in devices.iter().enumerate() {
        assert_eq!(device.holds(), paths, "device {index}");
        assert_eq!(device.unsent(), 0, "device {index}");
        if paths.iter().any(|path| path.ends_with("/N")) {
            assert_eq!(device.image(), b"image");
        }
        let report = device.sync().report;
        assert_eq!((report.notes_pushed, report.folders_pushed), (0, 0));
    }
}

/// Sync `b`, which deletes, and check what a new device gets before the one
/// that restored can put anything up again.
fn server_has<'a>(account: &'a (Account, String), b: &Device, paths: &[&str]) -> Device<'a> {
    b.sync();
    b.sync();
    let c = Device::new(account);
    c.sync();
    assert_eq!(c.holds(), paths);
    assert_eq!(c.image(), b"image");
    c
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_restore_wins_over_a_delete_that_was_sent_first() {
    let account = signup("restored-1");
    let [a, b, c] = trashed(&account);
    a.restore(folder("F"));
    b.delete_for_good();
    b.sync();
    c.sync();
    assert_eq!(c.holds(), [""; 0]);
    a.sync();
    assert_eq!(a.holds(), ALL);
    all_hold(&[&a, &b, &c], &ALL);
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_restore_wins_over_a_delete_that_is_sent_after_it() {
    let account = signup("restored-2");
    let [a, b, c] = trashed(&account);
    a.restore(folder("F"));
    b.delete_for_good();
    a.sync();
    b.sync();
    assert_eq!(b.holds(), ALL);
    all_hold(&[&c, &b, &a], &ALL);
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_restored_folder_changed_since_brings_its_subfolder_back_too() {
    let account = signup("restored-3");
    let [a, b] = trashed(&account);
    a.restore(folder("F"));
    b.delete_for_good();
    a.sync();
    // The server lists F after what is in it now.
    a.change(RENAME);
    a.sync();
    all_hold(&[&b, &a], &ALL);
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_delete_that_arrives_in_parts_takes_nothing_from_a_restored_folder() {
    let account = signup("restored-4");
    let [a, b] = trashed(&account);
    a.restore(folder("F"));
    b.delete_for_good();
    // The deletes of the notes wait, as after a sync cut short.
    b.db.with_conn(|c| {
        c.execute_batch(
            "CREATE TEMP TABLE held AS SELECT uid, etag FROM sync_items
              WHERE state = 'retiring' AND kind = 'note';
             UPDATE sync_items SET etag = NULL WHERE uid IN (SELECT uid FROM held);",
        )?;
        Ok(())
    })
    .unwrap();
    b.sync();
    a.sync();
    b.db.with_conn(|c| {
        c.execute_batch(
            "UPDATE sync_items SET etag = (SELECT etag FROM held WHERE held.uid = sync_items.uid)
              WHERE state = 'retiring' AND etag IS NULL",
        )?;
        Ok(())
    })
    .unwrap();
    all_hold(&[&b, &a], &ALL);
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_restored_subfolder_stays_without_the_folder_it_was_in() {
    for delete_first in [true, false] {
        let account = signup("restored-5");
        let [a, b] = trashed(&account);
        a.restore(folder("S"));
        b.delete_for_good();
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &["S", "S/M"]);
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_nobody_restored_stays_deleted() {
    for delete_first in [true, false] {
        let account = signup("restored-6");
        let [a, b] = trashed(&account);
        // Changed on the other device, in the trash as it was.
        a.change(RENAME);
        b.delete_for_good();
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &[]);
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_the_other_device_never_saw_in_the_trash_stays_deleted() {
    for delete_first in [true, false] {
        let account = signup("restored-7");
        let [a, b] = trashed(&account);
        a.restore(folder("F"));
        a.add_folder("Top", None);
        all_hold(&[&a, &b], &["F", "F/N", "F/S", "F/S/M", "Top"]);

        a.db.with_conn_mut(|c| move_many_items(c, folder("F"), Some("Top".into())))
            .unwrap();
        b.trash(folder("F"));
        b.db.with_conn(|c| collections::delete(c, "F")).unwrap();
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &["Top"]);
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_trashed_again_before_the_restore_was_sent_goes() {
    let account = signup("restored-8");
    let [a, b] = trashed(&account);
    a.restore(folder("F"));
    a.trash(folder("F"));
    b.delete_for_good();
    all_hold(&[&b, &a], &[]);
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_trashed_by_itself_does_not_come_back_with_its_folder() {
    for delete_first in [true, false] {
        let account = signup("restored-9");
        let [a, b] = trashed(&account);
        a.db.with_conn(|c| notes::trash(c, "M")).unwrap();
        a.sync();
        b.sync();
        a.restore(folder("F"));
        b.delete_for_good();
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &["F", "F/N", "F/S"]);
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_delete_every_device_has_applied_is_not_undone() {
    let account = signup("restored-10");
    let [a, b] = trashed(&account);
    b.delete_for_good();
    b.sync();
    a.sync();
    assert_eq!(a.holds(), [""; 0]);
    let restored = a.db.with_conn_mut(|c| restore_many_items(c, folder("F")));
    assert!(restored.is_err());
    all_hold(&[&a, &b], &[]);
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_late_restore_brings_back_only_what_its_device_holds() {
    let account = signup("restored-11");
    let [a, b, c] = trashed(&account);
    // Filed into F by c after a last synced, so a never has it.
    c.add_note("X", "F");
    c.sync();
    b.sync();
    b.delete_for_good();
    b.sync();
    c.sync();
    assert_eq!(c.holds(), [""; 0]);
    a.restore(folder("F"));
    a.sync();
    all_hold(&[&b, &c, &a], &ALL);
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_restored_out_of_a_deleted_folder_stays_alone() {
    for delete_first in [true, false] {
        let account = signup("restored-12");
        let [a, b] = trashed(&account);
        a.restore(note("N"));
        b.delete_for_good();
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &["N"]);
    }
}

/// The delete reaches the server between a sync's pull and its push.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_delete_that_races_the_restore_loses_to_it() {
    let account = Box::leak(Box::new(signup("restored-13")));
    let [a, b] = trashed(account);
    let b: &'static Device = Box::leak(Box::new(b));
    a.restore(folder("F"));
    b.delete_for_good();
    before_next_commit(|| {
        b.sync();
    });
    a.sync();
    all_hold(&[&a, b], &ALL);
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_renamed_in_the_trash_can_still_be_restored() {
    for delete_first in [true, false] {
        for renamed_by_restorer in [true, false] {
            let account = signup("restored-14");
            let [a, b] = trashed(&account);
            if renamed_by_restorer { &a } else { &b }.change(RENAME);
            a.restore(folder("F"));
            b.delete_for_good();
            let order = if delete_first { [&b, &a] } else { [&a, &b] };
            all_hold(&order, &ALL);
        }
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_restored_folder_moved_into_a_new_one_stays_there() {
    for delete_first in [true, false] {
        let account = signup("restored-15");
        let [a, b] = trashed(&account);
        a.restore(folder("F"));
        a.add_folder("P", None);
        a.db.with_conn_mut(|c| move_many_items(c, folder("F"), Some("P".into())))
            .unwrap();
        b.delete_for_good();
        if !delete_first {
            a.sync();
            // The server lists P after F now.
            a.change("UPDATE collections SET name = 'Q', rev = rev + 1 WHERE id = 'P'");
        }
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &["P", "P/F", "P/F/N", "P/F/S", "P/F/S/M"]);
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_restored_folder_moved_into_a_share_stays_there() {
    for delete_first in [true, false] {
        let account = signup("restored-16");
        let [a, b] = trashed(&account);
        shared_space(&a.db, &account.0, &account.1, "top");
        a.sync();
        b.sync();
        a.restore(folder("F"));
        a.db.with_conn_mut(|c| move_many_items(c, folder("F"), Some("top".into())))
            .unwrap();
        b.trash(folder("F"));
        b.db.with_conn(|c| collections::delete(c, "F")).unwrap();
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &["top", "top/F", "top/F/N", "top/F/S", "top/F/S/M"]);
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_change_made_after_the_restore_comes_back_with_the_note() {
    let account = signup("restored-17");
    let [a, b] = trashed(&account);
    a.restore(folder("F"));
    a.change(
        "UPDATE notes SET title = 'new', rev = rev + 1, modified = modified + 1 WHERE id = 'M'",
    );
    b.delete_for_good();
    b.sync();
    a.sync();
    all_hold(&[&b, &a], &ALL);
    let title: String = b
        .db
        .with_conn(|c| Ok(c.query_row("SELECT title FROM notes WHERE id = 'M'", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(title, "new");
}

/// The restore reaches the server between the pull and the push of the
/// device that deletes, whose deletes then partly go through.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_restore_that_races_the_delete_wins_over_it() {
    let account = Box::leak(Box::new(signup("restored-18")));
    let [a, b] = trashed(account);
    let a: &'static Device = Box::leak(Box::new(a));
    a.restore(folder("F"));
    b.delete_for_good();
    before_next_commit(|| {
        a.sync();
    });
    b.sync();
    all_hold(&[a, &b], &ALL);
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_share_inside_a_restored_folder_stays_in_it() {
    for delete_first in [true, false] {
        let account = signup("restored-19");
        let [a, b] = std::array::from_fn(|_| Device::new(&account));
        a.add_folder("F", None);
        shared_space(&a.db, &account.0, &account.1, "top");
        a.change("UPDATE collections SET parent_collection_id = 'F' WHERE id = 'top'");
        a.add_note("X", "top");
        a.change("UPDATE notes SET space_id = (SELECT space_id FROM collections WHERE id = 'top')");
        a.sync();
        a.trash(folder("F"));
        a.sync();
        b.sync();
        assert_eq!(b.holds(), ["!F", "!F/top", "!F/top/X"]);
        a.restore(folder("F"));
        b.delete_for_good();
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &["F", "F/top", "F/top/X"]);
    }
}

/// The server has the trashing, and the device that sent it never heard back
/// before it restored the folder.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_trashing_sent_without_an_answer_can_be_restored() {
    let account = signup("restored-20");
    let [a, b] = trashed(&account);
    a.restore(folder("F"));
    all_hold(&[&a, &b], &ALL);
    a.trash(folder("F"));
    a.change("CREATE TEMP TABLE sent AS SELECT id, pushed_rev FROM collections");
    a.sync();
    a.change(
        "UPDATE collections SET pushed_rev = (SELECT pushed_rev FROM sent WHERE sent.id = collections.id)",
    );
    a.restore(folder("F"));
    b.sync();
    b.delete_for_good();
    all_hold(&[&b, &a], &ALL);
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_restored_in_a_share_and_moved_out_stays() {
    for delete_first in [true, false] {
        let account = signup("restored-21");
        let [a, b] = std::array::from_fn(|_| Device::new(&account));
        shared_space(&a.db, &account.0, &account.1, "top");
        a.add_folder("F", Some("top"));
        a.add_folder("S", Some("F"));
        a.add_note("M", "S");
        a.change(
            "UPDATE collections SET space_id = (SELECT space_id FROM collections WHERE id = 'top');
             UPDATE notes SET space_id = (SELECT space_id FROM collections WHERE id = 'top');",
        );
        a.sync();
        a.trash(folder("F"));
        a.sync();
        b.sync();
        assert_eq!(b.holds(), ["!top/F", "!top/F/S", "!top/F/S/M", "top"]);
        a.restore(folder("F"));
        a.db.with_conn_mut(|c| move_many_items(c, folder("F"), None))
            .unwrap();
        b.db.with_conn_mut(trash::empty).unwrap();
        assert_eq!(b.holds(), ["top"]);
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &["F", "F/S", "F/S/M", "top"]);
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn what_moves_out_of_a_restored_folder_stays_too() {
    for delete_first in [true, false] {
        let account = signup("restored-22");
        let [a, b] = trashed(&account);
        a.restore(folder("F"));
        a.db.with_conn_mut(|c| move_many_items(c, folder("S"), None))
            .unwrap();
        a.db.with_conn_mut(|c| move_many_items(c, note("N"), None))
            .unwrap();
        b.delete_for_good();
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &["F", "N", "S", "S/M"]);
    }
}

/// F went to the trash before the folder around it, and only F is deleted.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_restored_with_the_one_around_it_stays() {
    for delete_first in [true, false] {
        let account = signup("restored-23");
        let [a, b] = std::array::from_fn(|_| Device::new(&account));
        a.add_folder("G", None);
        a.add_folder("F", Some("G"));
        a.add_note("M", "F");
        a.sync();
        a.trash(folder("F"));
        a.trash(folder("G"));
        a.sync();
        b.sync();
        a.restore(folder("G"));
        a.restore(folder("F"));
        if !delete_first {
            a.sync();
            // The server lists G after F now.
            a.change("UPDATE collections SET name = 'H', rev = rev + 1 WHERE id = 'G'");
            a.sync();
        }
        b.db.with_conn(|c| collections::delete(c, "F")).unwrap();
        assert_eq!(b.holds(), ["!G"]);
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &["G", "G/F", "G/F/M"]);
    }
}

/// Only something deeper in the trashed folder is deleted for good.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_delete_inside_a_restored_folder_loses_to_the_restore() {
    for delete_first in [true, false] {
        let account = signup("restored-24");
        let [a, b] = trashed(&account);
        a.restore(folder("F"));
        a.sync();
        a.add_folder("G", Some("F"));
        a.db.with_conn_mut(|c| move_many_items(c, folder("S"), Some("G".into())))
            .unwrap();
        a.sync();
        b.sync();
        a.trash(folder("F"));
        a.sync();
        b.sync();
        a.restore(folder("F"));
        if !delete_first {
            a.sync();
        }
        b.db.with_conn(|c| collections::delete(c, "S")).unwrap();
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &["F", "F/G", "F/G/S", "F/G/S/M", "F/N"]);
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_image_swept_with_the_delete_is_not_deleted_from_the_server() {
    let account = signup("restored-25");
    let [a, b] = trashed(&account);
    a.restore(folder("F"));
    a.sync();
    b.purge("N");
    b.delete_for_good();
    let c = server_has(&account, &b, &ALL);
    all_hold(&[&b, &a, &c], &ALL);
}

/// A share in a share, both in F.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_share_in_a_share_inside_a_restored_folder_stays_there() {
    for delete_first in [true, false] {
        let account = signup("restored-26");
        let [a, b] = std::array::from_fn(|_| Device::new(&account));
        a.add_folder("F", None);
        shared_space(&a.db, &account.0, &account.1, "top");
        shared_space(&a.db, &account.0, &account.1, "inner");
        a.add_note("X", "inner");
        a.change(
            "UPDATE collections SET parent_collection_id = 'F' WHERE id = 'top';
             UPDATE collections SET parent_collection_id = 'top' WHERE id = 'inner';
             UPDATE notes SET space_id = (SELECT space_id FROM collections WHERE id = 'inner');",
        );
        a.sync();
        a.trash(folder("F"));
        a.sync();
        b.sync();
        b.sync();
        assert_eq!(
            b.holds(),
            ["!F", "!F/top", "!F/top/inner", "!F/top/inner/X"]
        );
        a.restore(folder("F"));
        b.delete_for_good();
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &["F", "F/top", "F/top/inner", "F/top/inner/X"]);
    }
}

/// B never sent that it trashed the folder.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_trashed_twice_without_a_sync_stays_deleted() {
    for delete_first in [true, false] {
        let account = signup("restored-27");
        let [a, b] = trashed(&account);
        a.restore(folder("F"));
        a.sync();
        b.sync();
        b.trash(folder("F"));
        b.restore(folder("F"));
        b.trash(folder("F"));
        b.delete_for_good();
        a.change(RENAME);
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &[]);
    }
}

/// B trashed the folder around S and never sent that.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_that_was_never_in_the_trash_elsewhere_stays_deleted() {
    for delete_first in [true, false] {
        let account = signup("restored-28");
        let [a, b] = std::array::from_fn(|_| Device::new(&account));
        a.add_folder("P", None);
        a.add_folder("S", Some("P"));
        a.add_note("M", "S");
        a.sync();
        b.sync();
        b.trash(folder("P"));
        b.restore(folder("S"));
        b.trash(folder("S"));
        b.delete_for_good();
        a.change("UPDATE collections SET name = 'G', rev = rev + 1 WHERE id = 'S'");
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &[]);
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn the_image_of_a_note_restored_alone_is_not_deleted_from_the_server() {
    let account = signup("restored-29");
    let [a, b] = trashed(&account);
    a.restore(note("N"));
    a.sync();
    b.purge("N");
    b.delete_for_good();
    let c = server_has(&account, &b, &["N"]);
    all_hold(&[&b, &a, &c], &["N"]);
}

/// L had the image first and no longer shows it.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_image_only_another_restored_note_shows_is_not_deleted_from_the_server() {
    let account = signup("restored-30");
    let [a, b] = std::array::from_fn(|_| Device::new(&account));
    a.add_folder("F", None);
    a.add_note("L", "F");
    a.add_note("N", "F");
    a.add_image("L");
    a.add_image("N");
    a.change("UPDATE notes SET body = '' WHERE id = 'L'");
    a.sync();
    a.trash(folder("F"));
    a.sync();
    b.sync();
    a.restore(folder("F"));
    a.sync();
    b.purge("L");
    b.purge("N");
    b.delete_for_good();
    let all = ["F", "F/L", "F/N"];
    let c = server_has(&account, &b, &all);
    all_hold(&[&b, &a, &c], &all);
}

/// B hears of the folder that was restored only after it pulled the share
/// inside it.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_image_in_a_share_pulled_before_the_restored_folder_stays_on_the_server() {
    for changed_last in ["outer", "inner"] {
        let account = signup("restored-31");
        let [a, b] = std::array::from_fn(|_| Device::new(&account));
        shared_space(&a.db, &account.0, &account.1, "outer");
        shared_space(&a.db, &account.0, &account.1, "inner");
        a.add_note("N", "inner");
        a.add_image("N");
        a.change(
            "UPDATE collections SET parent_collection_id = 'outer' WHERE id = 'inner';
             UPDATE notes SET space_id = (SELECT space_id FROM collections WHERE id = 'inner');
             UPDATE assets SET space_id = (SELECT space_id FROM collections WHERE id = 'inner');",
        );
        a.sync();
        b.sync();
        b.sync();
        a.trash(folder("outer"));
        a.sync();
        b.sync();
        assert_eq!(b.holds(), ["!outer", "!outer/inner", "!outer/inner/N"]);
        a.restore(folder("outer"));
        a.sync();
        a.change("UPDATE notes SET title = 'T', rev = rev + 1");
        a.sync();
        a.change(&format!(
            "UPDATE collections SET name = 'G', rev = rev + 1 WHERE id = '{changed_last}'"
        ));
        a.sync();
        b.purge("N");
        b.delete_for_good();
        for _ in 0..3 {
            b.sync();
        }
        let c = Device::new(&account);
        c.sync();
        assert_eq!(c.image(), b"image");
        all_hold(&[&b, &a], &["outer", "outer/inner", "outer/inner/N"]);
    }
}

/// B restores the folder too, but moves it and deletes it after all.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_moved_before_it_went_back_to_the_trash_can_still_be_restored() {
    for delete_first in [true, false] {
        let account = signup("restored-32");
        let [a, b] = trashed(&account);
        a.restore(folder("F"));
        a.sync();
        b.restore(folder("F"));
        b.add_folder("G", None);
        b.db.with_conn_mut(|c| move_many_items(c, folder("F"), Some("G".into())))
            .unwrap();
        b.trash(folder("F"));
        b.db.with_conn_mut(trash::empty).unwrap();
        assert_eq!(b.holds(), ["G"]);
        let order = if delete_first { [&b, &a] } else { [&a, &b] };
        all_hold(&order, &["F", "F/N", "F/S", "F/S/M", "G"]);
    }
}

/// L had the image first and is not restored.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_image_that_names_a_deleted_note_stays_with_the_restored_one() {
    let account = signup("restored-33");
    let [a, b] = std::array::from_fn(|_| Device::new(&account));
    a.add_folder("F", None);
    a.add_note("L", "F");
    a.add_note("N", "F");
    a.add_image("L");
    a.add_image("N");
    a.sync();
    a.trash(folder("F"));
    a.sync();
    b.sync();
    a.restore(note("N"));
    a.sync();
    b.purge("L");
    b.purge("N");
    b.delete_for_good();
    let c = server_has(&account, &b, &["N"]);
    all_hold(&[&b, &a, &c], &["N"]);
}

/// The server has no news of the share by then, so only the mark brings it back.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_space_to_be_read_again_is_still_to_be_read_after_a_failed_pull() {
    let account = signup("restored-34");
    let a = Device::new(&account);
    let share = shared_space(&a.db, &account.0, &account.1, "top");
    a.add_note("X", "top");
    a.change("UPDATE notes SET space_id = (SELECT space_id FROM collections)");
    for _ in 0..3 {
        a.sync();
    }
    let waiting = || scopes_with_local_work(&a.db).unwrap();
    assert!(waiting().is_empty());

    a.change("UPDATE spaces SET read_again = 1 WHERE id != 'vault'");
    fail_pulls_of(Some(&share));
    a.sync();
    fail_pulls_of(None);
    assert_eq!(waiting(), [share]);
    a.sync();
    assert!(waiting().is_empty());
}
