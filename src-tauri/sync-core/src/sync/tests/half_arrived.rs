//! What a pull shows while it runs, and what a user does to a folder of which
//! half has arrived. Against a running sync server, see `space_format`.

use mindstream_storage_core::collections::{self, UpdateCollection};
use mindstream_storage_core::tree_batch::{
    move_many_items, purge_many_items, restore_many_items, trash_many_items,
};

use super::quarantine::{join, shared_space, signup};
use super::restored_folder::{all_hold, folder, note, Device};
use super::*;
use std::rc::Rc;

/// Run `hook` right before the request for content that comes after `pass`
/// others.
fn before_fetch(pass: usize, hook: impl FnOnce() + 'static) {
    before_next_fetch(move || match pass {
        0 => hook(),
        _ => before_fetch(pass - 1, hook),
    });
}

/// Two devices that hold the folders G and T, T shared by this account, and
/// the folder F the first made since: 60 notes in it, and 10 in its
/// subfolder S. F is in the trash if `trashed`. While the second pulls F,
/// with 50 notes there, it does `act`.
fn act_on_half(name: &str, trashed: bool, act: fn(&Db)) -> [Rc<Device<'static>>; 3] {
    let account: &'static (Account, String) = Box::leak(Box::new(signup(name)));
    let devices: [Rc<Device>; 3] = std::array::from_fn(|_| Rc::new(Device::new(account)));
    let [first, second, _] = &devices;
    first.add_folder("G", None);
    shared_space(&first.db, &account.0, &account.1, "T");
    first.sync();
    second.sync();
    first.add_folder("F", None);
    first.add_folder("S", Some("F"));
    for i in 0..60 {
        first.add_note(&format!("n{i:02}"), "F");
    }
    for i in 60..70 {
        first.add_note(&format!("n{i:02}"), "S");
    }
    if trashed {
        first.trash(folder("F"));
    }
    first.sync();

    let acting = second.clone();
    let acted = Rc::new(std::cell::Cell::new(false));
    let seen = acted.clone();
    before_fetch(2, move || {
        let here = acting.holds().iter().filter(|p| p.contains('n')).count();
        assert_eq!(here, 50);
        act(&acting.db);
        seen.set(true);
    });
    second.sync();
    assert!(acted.get());
    devices
}

fn paths(top: &str) -> Vec<String> {
    let mut all = vec!["G".to_string(), "T".to_string(), top.to_string()];
    all.push(format!("{top}/S"));
    all.extend((0..60).map(|i| format!("{top}/n{i:02}")));
    all.extend((60..70).map(|i| format!("{top}/S/n{i:02}")));
    all.sort();
    all
}

fn check(devices: [Rc<Device>; 3], expected: Vec<String>) {
    let devices: Vec<&Device> = devices.iter().map(|d| &**d).collect();
    let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
    all_hold(&devices, &expected);
    // Everything of F is in one space, that of its folder.
    for device in &devices {
        let astray: i64 = device
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM notes n JOIN collections c ON c.id = n.parent_collection_id
                      WHERE n.space_id != c.space_id",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(astray, 0);
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn trashed() {
    let d = act_on_half("half-trash", false, |db| {
        db.with_conn_mut(|c| trash_many_items(c, folder("F")))
            .unwrap();
    });
    check(d, paths("!F"));
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn moved_into_another_folder() {
    let d = act_on_half("half-move", false, |db| {
        db.with_conn_mut(|c| move_many_items(c, folder("F"), Some("G".into())))
            .unwrap();
    });
    check(d, paths("G/F"));
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn moved_into_a_shared_folder() {
    let d = act_on_half("half-move-shared", false, |db| {
        db.with_conn_mut(|c| move_many_items(c, folder("F"), Some("T".into())))
            .unwrap();
    });
    check(d, paths("T/F"));
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn renamed() {
    let d = act_on_half("half-rename", false, |db| {
        db.with_conn(|c| {
            collections::update(
                c,
                UpdateCollection {
                    id: "F".into(),
                    name: Some("new".into()),
                    parent_collection_id: None,
                    position: None,
                },
            )
        })
        .unwrap();
    });
    for device in &d {
        for _ in 0..2 {
            device.sync();
        }
        let name: String = device
            .db
            .with_conn(|c| {
                Ok(
                    c.query_row("SELECT name FROM collections WHERE id = 'F'", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(name, "new");
    }
    check(d, paths("F"));
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn restored() {
    let d = act_on_half("half-restore", true, |db| {
        db.with_conn_mut(|c| restore_many_items(c, folder("F")))
            .unwrap();
    });
    check(d, paths("F"));
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_of_it_moved_out() {
    let d = act_on_half("half-note", false, |db| {
        db.with_conn_mut(|c| move_many_items(c, note("n00"), Some("G".into())))
            .unwrap();
    });
    let mut expected: Vec<String> = paths("F");
    expected.retain(|p| p != "F/n00");
    expected.push("G/n00".into());
    expected.sort();
    check(d, expected);
}

/// What the tree holds each time a sync says that more is here, and whether
/// the sync said to wait for its end.
fn shown(device: &Device) -> (Vec<Vec<String>>, bool) {
    let shown = std::cell::RefCell::new(Vec::new());
    let waits = std::cell::Cell::new(false);
    let (account, username) = device.account;
    let synced = run(&device.db, account, Some(username), None, &|settled| {
        assert!(!waits.get());
        match settled {
            true => shown.borrow_mut().push(device.holds()),
            false => waits.set(true),
        }
    });
    assert!(synced.is_ok());
    (shown.into_inner(), waits.get())
}

/// Every row was shown only where it is at the end, and more each time.
fn nothing_out_of_place(shown: &[Vec<String>], end: &[String]) {
    for (before, after) in shown.iter().zip(&shown[1..]) {
        assert!(before.len() <= after.len());
    }
    for path in shown.iter().flatten() {
        assert!(end.contains(path), "{path}");
    }
}

/// The folders G and F, and 70 notes in F.
fn fill(device: &Device) {
    device.add_folder("G", None);
    device.add_folder("F", None);
    for i in 0..70 {
        device.add_note(&format!("n{i:02}"), "F");
    }
    device.sync();
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_first_pull_shows_folders_and_then_notes_as_they_come() {
    let account = signup("show-first");
    let [first, second, new] = [(); 3].map(|()| Device::new(&account));
    fill(&first);
    // A folder in one that comes later.
    first.add_folder("H", None);
    first.sync();
    first
        .db
        .with_conn_mut(|c| move_many_items(c, folder("F"), Some("H".into())))
        .unwrap();
    first.sync();
    first.change("UPDATE collections SET name = 'new', rev = rev + 1 WHERE id = 'H'");
    first.sync();
    // A note in a folder that another device deleted without knowing it. Its
    // item names that folder for good.
    second.sync();
    first.add_note("last", "G");
    first.sync();
    second
        .db
        .with_conn_mut(|c| purge_many_items(c, folder("G")))
        .unwrap();
    second.sync();
    assert_eq!(second.holds()[0], "H");

    let (shown, _) = shown(&new);
    assert_eq!(shown[0], ["H", "H/F"]);
    assert!(shown.len() > 3, "{}", shown.len());
    nothing_out_of_place(&shown, &new.holds());
    assert_eq!(*shown.last().unwrap(), new.holds());
    assert_eq!(new.holds(), second.holds());
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_later_pull_shows_nothing_that_did_not_change() {
    let account = signup("show-same");
    let [first, second] = [(); 2].map(|()| Device::new(&account));
    fill(&first);
    second.sync();
    crate::session::reset_sync_cursors(&second.db).unwrap();
    assert_eq!(shown(&second).0.len(), 1, "the folders");

    first.purge("n69");
    first.change("UPDATE notes SET title = 'new', rev = rev + 1 WHERE id < 'n60'");
    first.sync();
    let (shown, _) = shown(&second);
    assert!(shown.len() > 2, "{}", shown.len());
}

/// What is in a deleted folder is at the top until its own delete comes, and
/// what moved to another space is gone until that space is pulled.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn rows_without_their_place_wait_for_the_end() {
    for deleted in [true, false] {
        let account = signup("show-astray");
        let [first, second] = [(); 2].map(|()| Device::new(&account));
        shared_space(&first.db, &account.0, &account.1, "T");
        fill(&first);
        second.sync();
        first
            .db
            .with_conn_mut(|c| match deleted {
                true => purge_many_items(c, folder("F")),
                false => move_many_items(c, folder("F"), Some("T".into())),
            })
            .unwrap();
        first.sync();
        for i in 0..70 {
            first.add_note(&format!("m{i:02}"), "G");
        }
        first.sync();
        assert_eq!(shown(&second), (vec![], true));
        assert_eq!(second.holds(), first.holds());
    }
}

/// A shared folder shows whose it is from the start. This account's own is
/// not shown before all of it is here, and what was shown before waits then.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_shared_folder_shows_as_what_it_is() {
    let [owner, member] = ["show-owner", "show-member"].map(signup);
    let first = Device::new(&owner);
    first.add_folder("up", None);
    let scope = shared_space(&first.db, &owner.0, &owner.1, "T");
    first.change("UPDATE collections SET parent_collection_id = 'up' WHERE id = 'T'");
    for i in 0..70 {
        first.add_note(&format!("n{i:02}"), "T");
    }
    first.change("UPDATE notes SET space_id = (SELECT id FROM spaces WHERE kind = 'shared')");
    first.sync();
    join(
        &owner.0,
        &scope,
        &member.0,
        &member.1,
        CollectionAccessLevel::ReadOnly,
    );

    let seen = |device: &Device| {
        let seen = std::cell::RefCell::new(Vec::new());
        let waits = std::cell::RefCell::new(Vec::new());
        let synced = run(
            &device.db,
            &device.account.0,
            Some(&device.account.1),
            None,
            &|settled| {
                if !settled {
                    return waits.borrow_mut().push(device.holds());
                }
                let row = device.db.with_conn(|c| {
                    Ok(c.query_row(
                    "SELECT s.role, s.owner, s.shared_by_me, c.anchor, (SELECT COUNT(*) FROM notes)
                       FROM collections c JOIN spaces s ON s.id = c.space_id WHERE c.id = 'T'",
                    [],
                    |r| {
                        let top: (Option<String>, Option<String>, bool, bool) =
                            (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
                        Ok((top, r.get::<_, i64>(4)?))
                    },
                )
                .optional()?)
                });
                seen.borrow_mut().extend(row.unwrap());
            },
        );
        assert!(synced.is_ok());
        (seen.into_inner(), waits.into_inner())
    };
    let name = Some(owner.1.clone());
    let (joined, _) = seen(&Device::new(&member));
    assert!(joined.len() > 3, "{}", joined.len());
    assert_eq!(joined[0].1, 0);
    for (top, _) in &joined {
        assert_eq!(*top, (Some("read_only".into()), name.clone(), false, true));
    }
    let (own, waits) = seen(&Device::new(&owner));
    assert_eq!(waits, [["up"]]);
    assert_eq!(own, [((Some("admin".into()), name, true, true), 70)]);
}
