//! A server restored from a backup lacks the items sent since, and the devices
//! have them as sent. Against a development sync server, see `space_format`.
//! The restore is made here by rows that name items the server never had.

use std::rc::Rc;

use mindstream_storage_core::sync_items::{live_for_tests, SYNCED};

use super::quarantine::{join, live_items_of, move_note, shared_space, signup};
use super::restored_folder::{all_hold, Device};
use super::*;

type Owner = &'static (Account, String);

// Leaked, so that a hook can hold a device of it.
fn owner(name: &str) -> Owner {
    Box::leak(Box::new(signup(name)))
}

/// Mark all that `devices` have to send as sent, as items the server lacks.
fn sent_and_lost(devices: &[&Device]) {
    for device in devices {
        device
            .db
            .with_conn(|c| {
                for table in ["collections", "notes", "assets"] {
                    let rows: Vec<String> = c
                        .prepare(&format!("SELECT id FROM {table} WHERE rev > pushed_rev"))?
                        .query_map([], |r| r.get(0))?
                        .collect::<rusqlite::Result<_>>()?;
                    for id in rows {
                        // The same on every device, and long enough for a uid.
                        let uid: String = format!("{table}{id}")
                            .bytes()
                            .chain(std::iter::repeat(b'x'))
                            .filter(u8::is_ascii_alphanumeric)
                            .take(32)
                            .map(char::from)
                            .collect();
                        live_for_tests(c, table, &id, &uid, "etag before the restore");
                        c.execute(
                            &format!("UPDATE {table} SET {SYNCED} WHERE id = ?1"),
                            params![id],
                        )?;
                    }
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(device.unsent(), 0);
    }
}

/// Two devices of `account` that know each other, with the share T, which the
/// server has, and the folder F, which it lacks, with the note N and an image
/// in it, the subfolder S and the note M.
fn restored(account: Owner) -> (Rc<Device<'static>>, Rc<Device<'static>>, String) {
    let here = Rc::new(Device::new(account));
    let there = Rc::new(Device::new(account));
    let scope = shared_space(&here.db, &account.0, &account.1, "T");
    here.sync();
    there.sync();
    here.sync();
    here.add_folder("F", None);
    here.add_folder("S", Some("F"));
    here.add_note("N", "S");
    here.add_image("N");
    here.add_note("M", "F");
    let copy = |sql: &str| {
        there.db.with_conn(|to| {
            here.db.with_conn(|from| {
                let mut stmt = from.prepare(sql)?;
                let columns = stmt.column_count();
                let names = stmt.column_names().join(", ");
                let table = sql.rsplit(' ').next().unwrap();
                let marks = vec!["?"; columns].join(", ");
                let mut rows = stmt.query([])?;
                while let Some(row) = rows.next()? {
                    let values: Vec<rusqlite::types::Value> = (0..columns)
                        .map(|i| row.get(i))
                        .collect::<rusqlite::Result<_>>()?;
                    to.execute(
                        &format!("INSERT OR IGNORE INTO {table} ({names}) VALUES ({marks})"),
                        rusqlite::params_from_iter(values),
                    )?;
                }
                Ok(())
            })
        })
    };
    copy("SELECT id, name, parent_collection_id, created, modified, moved_at FROM collections")
        .unwrap();
    copy("SELECT id, title, body, parent_collection_id, created, modified FROM notes").unwrap();
    copy("SELECT id, owning_note_id, mime_type, bytes, size, content_hash, created, modified FROM assets").unwrap();
    copy("SELECT asset_id, note_id FROM asset_refs").unwrap();
    sent_and_lost(&[&here, &there]);
    (here, there, scope)
}

fn title(device: &Device, id: &str) -> String {
    device
        .db
        .with_conn(
            |c| Ok(c.query_row("SELECT title FROM notes WHERE id = ?1", [id], |r| r.get(0))?),
        )
        .unwrap()
}

fn vault(device: &Device) -> String {
    device
        .db
        .with_conn(spaces::vault_collection)
        .unwrap()
        .unwrap()
}

fn add_tag(device: &Device, tag: &str) {
    let edit = serde_json::from_value(serde_json::json!({ "id": "N", "tags": [tag] })).unwrap();
    device
        .db
        .with_conn_mut(|c| crate::notes::update(c, edit))
        .unwrap();
}

fn tags(device: &Device) -> String {
    device
        .db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT ifnull(group_concat(tag, ' ' ORDER BY tag), '')
                   FROM note_tags WHERE note_id = 'N'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap()
}

/// As on a server that never lost anything.
fn send_everything(device: &Device) {
    device.change(
        "UPDATE notes SET rev = rev + 1;
         UPDATE collections SET rev = rev + 1 WHERE anchor = 0",
    );
    device.sync();
}

const RENAME: &str = "UPDATE notes SET title = 'renamed' WHERE id = 'N'";

/// The changed note goes up again, with the folders it is in and its image.
/// What nobody changed does not.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_changed_note_goes_up_again_with_what_it_needs() {
    let account = owner("lost-note");
    let (here, there, _) = restored(account);
    here.sync();
    assert_eq!(here.sync().report.notes_pushed, 0);
    here.change(RENAME);
    let report = here.sync().report;
    assert_eq!(
        (
            report.notes_pushed,
            report.folders_pushed,
            report.assets_pushed
        ),
        (1, 2, 1)
    );
    let fresh = Device::new(account);
    for device in [&fresh, &*there] {
        device.sync();
        assert_eq!(title(device, "N"), "renamed");
        assert_eq!(device.image(), b"image");
        assert_eq!(device.unsent(), 0);
    }
    assert_eq!(fresh.holds(), ["F", "F/S", "F/S/N", "T"]);
    assert_eq!(there.holds(), ["F", "F/M", "F/S", "F/S/N", "T"]);

    // Renaming a folder whose folder is missing takes that one along.
    let (here, _, _) = restored(owner("lost-folder"));
    here.change("UPDATE collections SET name = 'renamed' WHERE id = 'S'");
    let report = here.sync().report;
    assert_eq!((report.notes_pushed, report.folders_pushed), (0, 2));
    let fresh = Device::new(here.account);
    fresh.sync();
    assert_eq!(fresh.holds(), ["F", "F/S", "T"]);
}

/// Both devices change the note: one after the other, or the second right
/// before the first's upload. One item, with both changes.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn two_devices_put_a_missing_note_up_as_one() {
    for at_once in [false, true] {
        let account = owner("lost-twice");
        let (here, there, _) = restored(account);
        add_tag(&here, "here");
        add_tag(&there, "there");
        if at_once {
            let there = there.clone();
            before_next_commit(move || {
                there.sync();
            });
        }
        here.sync();
        all_hold(&[&here, &there], &["F", "F/M", "F/S", "F/S/N", "T"]);
        for device in [&here, &there] {
            assert_eq!(tags(device), "here there", "at once: {at_once}");
        }
        let vault = vault(&here);
        assert_eq!(live_items_of(&account.0, &[&vault], "N").len(), 1);
    }
}

/// The note is up again and its answer is lost: this device still has it as
/// it was before, with the change to send.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_missing_note_put_up_unheard_goes_up_once() {
    let account = owner("lost-answer");
    let (here, there, _) = restored(account);
    here.change(RENAME);
    here.sync();
    here.change(
        "UPDATE sync_items SET etag = 'etag before the restore';
         UPDATE notes SET rev = rev + 1 WHERE id = 'N'",
    );
    all_hold(&[&here, &there], &["F", "F/M", "F/S", "F/S/N", "T"]);
    let vault = vault(&here);
    assert_eq!(live_items_of(&account.0, &[&vault], "N").len(), 1);
    assert_eq!(title(&there, "N"), "renamed");
}

/// Another device moves the note into the share while this one, which has not
/// heard of it, changes the note. It ends in one place, whether the server
/// still has the item it left or never did.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_another_device_moved_ends_in_one_place() {
    for lost in [true, false] {
        for unheard in [false, true] {
            let account = owner("lost-moved");
            let (here, there, scope) = restored(account);
            if !lost {
                for device in [&here, &there] {
                    send_everything(device);
                }
                all_hold(&[&here, &there], &["F", "F/M", "F/S", "F/S/N", "T"]);
            }
            add_tag(&here, "here");
            move_note(&there.db, "N", Some("T"));
            if unheard {
                // After this device's pull.
                let there = there.clone();
                before_next_commit(move || {
                    there.sync();
                });
            } else {
                there.sync();
            }
            for _ in 0..4 {
                here.sync();
                there.sync();
            }
            let case = format!("lost: {lost}, unheard: {unheard}");
            let vault = vault(&here);
            let live = live_items_of(&account.0, &[&vault, &scope], "N");
            assert_eq!(live.len(), 1, "{case}: {live:?}");
            assert_eq!(here.holds(), there.holds(), "{case}");
            assert!(
                here.holds().contains(&"T/N".to_string()),
                "{case}: {:?}",
                here.holds()
            );
            assert_eq!((here.unsent(), there.unsent()), (0, 0), "{case}");
            assert_eq!(
                (tags(&here), tags(&there)),
                ("here".into(), "here".into()),
                "{case}"
            );
        }
    }
}

/// The connection goes before the move, after what stands in for the missing
/// item went up. No device takes that for the note, whether or not it
/// changes the note then, and the next sync ends the move.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_cut_off_move_of_a_missing_note_goes_on() {
    for changed in [false, true] {
        let account = owner("lost-cut-off");
        let (here, there, scope) = restored(account);
        move_note(&here.db, "N", Some("T"));
        before_next_move(|| limit_bodies(Some((0, Refusal::Cut))));
        here.sync();
        limit_bodies(None);
        assert_ne!(here.unsent(), 0);

        if changed {
            add_tag(&there, "there");
        }
        let report = there.sync().report;
        assert_eq!((report.set_aside, report.notes_pulled), (0, 0));
        assert_eq!(there.holds(), ["F", "F/M", "F/S", "F/S/N", "T"]);
        for _ in 0..3 {
            here.sync();
            there.sync();
        }
        let vault = vault(&here);
        for device in [&*here, &*there, &Device::new(account)] {
            device.sync();
            assert!(device.holds().contains(&"T/N".to_string()));
            assert_eq!(device.unsent(), 0);
            assert_eq!(tags(device), if changed { "there" } else { "" });
        }
        assert_eq!(live_items_of(&account.0, &[&vault, &scope], "N").len(), 1);
    }
}

/// A note that was up again and that another device then deletes goes by the
/// rules for any other: it is gone, and after a change here that the other
/// device had not seen it is as if the server had never lost it.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_delete_counts_for_a_note_that_was_put_up_again() {
    let outcome = |lost: bool, changed: bool| {
        let account = owner("lost-deleted");
        let (here, there, _) = restored(account);
        if !lost {
            for device in [&here, &there] {
                send_everything(device);
            }
        }
        add_tag(&here, "here");
        here.sync();
        there.sync();
        there.purge("N");
        there.sync();
        if changed {
            here.change(RENAME);
        }
        for _ in 0..2 {
            here.sync();
            there.sync();
        }
        let fresh = Device::new(account);
        fresh.sync();
        let holds_note = |device: &Device| {
            device
                .db
                .with_conn(|c| {
                    Ok(
                        c.query_row("SELECT count(*) FROM notes WHERE id = 'N'", [], |r| {
                            r.get::<_, i64>(0)
                        })?,
                    )
                })
                .unwrap()
        };
        let vault = vault(&here);
        (
            [holds_note(&here), holds_note(&there), holds_note(&fresh)],
            live_items_of(&account.0, &[&vault], "N").len(),
        )
    };
    assert_eq!(outcome(true, false), ([0, 0, 0], 0));
    assert_eq!(outcome(true, true), outcome(false, true));
}

/// A member who may only view the share now, or is out of it, puts nothing up.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_member_without_write_access_puts_nothing_up() {
    for removed in [false, true] {
        let account = owner("lost-owner");
        let guest = owner("lost-guest");
        let here = Device::new(account);
        let scope = shared_space(&here.db, &account.0, &account.1, "T");
        here.sync();
        let access = CollectionAccessLevel::ReadWrite;
        let collection = join(&account.0, &scope, &guest.0, &guest.1, access);
        let member = Device::new(guest);
        member.sync();
        member.sync();
        member.add_note("late", "T");
        member.change("UPDATE notes SET space_id = (SELECT id FROM spaces WHERE kind = 'shared')");
        sent_and_lost(&[&member]);
        member.change("UPDATE notes SET title = 'mine'");

        let cm = account.0.collection_manager().unwrap();
        let members = cm.member_manager(&collection).unwrap();
        if removed {
            members.remove(&guest.1).unwrap();
        } else {
            members
                .modify_access_level(&guest.1, CollectionAccessLevel::ReadOnly)
                .unwrap();
        }
        for _ in 0..3 {
            member.sync();
        }
        assert_eq!(
            live_items_of(&account.0, &[&scope], "late"),
            [],
            "{removed}"
        );
        // The unsent change is the member's own, as without a restore.
        assert_eq!(member.unsent(), 0);
        assert!(member.holds().iter().any(|path| path.starts_with("note_")));
    }
}
