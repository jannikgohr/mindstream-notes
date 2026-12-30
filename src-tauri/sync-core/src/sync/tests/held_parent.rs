//! A folder on its way into another space that has to wait a sync keeps back
//! what is in it. Or the other devices get rows that name a folder they do
//! not have, and leave them at the top of the space for good. Against a
//! development sync server, see `space_format`.

use std::rc::Rc;

use mindstream_storage_core::tree_batch::{move_many_items, TreeItemRef};

use super::quarantine::{join, new_note, shared_space, signup};
use super::restored_folder::{folder, note, Device};
use super::*;

/// The owner of the folder F, with the note N and the subfolder S with the
/// note M, on two devices, and a member of the owner's share T, who also has
/// a folder E and a note O there.
struct Setup {
    here: Device<'static>,
    there: Rc<Device<'static>>,
    member: Device<'static>,
    /// The share F is in, if not in the vault.
    from: Option<String>,
}

/// Where everything is once F is in T.
const MOVED: [&str; 7] = ["T", "T/E", "T/F", "T/F/N", "T/F/S", "T/F/S/M", "T/O"];
/// What the member has before.
const BEFORE: [&str; 3] = ["T", "T/E", "T/O"];

fn put(device: &Device, items: Vec<TreeItemRef>, to: Option<&str>) {
    device
        .db
        .with_conn_mut(|c| move_many_items(c, items, to.map(str::to_string)))
        .unwrap();
}

fn rename(device: &Device, folder: &str) {
    device.change(&format!(
        "UPDATE collections SET name = 'renamed', rev = rev + 1 WHERE id = '{folder}'"
    ));
}

fn setup(from_a_share: bool) -> Setup {
    // Leaked, so that a hook can hold a device of it.
    let account = |name| -> &'static (Account, String) { Box::leak(Box::new(signup(name))) };
    let (owner, guest) = (account("held-owner"), account("held-member"));
    let here = Device::new(owner);
    let share = |root| shared_space(&here.db, &owner.0, &owner.1, root);
    let to = share("T");
    let from = from_a_share.then(|| share("A"));
    here.add_folder("F", None);
    here.add_folder("S", Some("F"));
    here.add_note("N", "F");
    here.add_note("M", "S");
    if from_a_share {
        put(&here, folder("F"), Some("A"));
    }
    here.add_folder("E", None);
    new_note(&here.db, "O");
    put(&here, folder("E"), Some("T"));
    put(&here, note("O"), Some("T"));
    new_note(&here.db, "P");
    here.sync();
    let access = CollectionAccessLevel::ReadWrite;
    join(&owner.0, &to, &guest.0, &guest.1, access);
    let there = Rc::new(Device::new(owner));
    let member = Device::new(guest);
    for _ in 0..2 {
        here.sync();
        there.sync();
        member.sync();
    }
    assert_eq!(member.holds(), BEFORE);
    Setup {
        here,
        there,
        member,
        from,
    }
}

impl Setup {
    fn rename_there(&self, folders: &'static [&'static str]) -> impl FnOnce() + 'static {
        let there = self.there.clone();
        move || {
            for folder in folders {
                rename(&there, folder);
            }
            there.sync();
        }
    }

    /// This device syncs, then the member: what the member has now.
    fn sent(&self) -> Vec<String> {
        self.here.sync();
        self.member.sync();
        self.member.holds()
    }

    fn settle(&self) {
        for _ in 0..2 {
            self.here.sync();
            self.there.sync();
            self.member.sync();
        }
        assert_eq!(self.here.unsent(), 0);
        assert_eq!(self.there.holds(), self.here.holds());
    }
}

/// Another device renames a folder after this one's pull and before its
/// moves are built. The folder waits, and what is in it, however deep. The
/// next sync sends them.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_changed_before_its_move_is_built() {
    let with_f: &[&str] = &["T", "T/E", "T/F", "T/F/N", "T/O"];
    for (renamed, held) in [
        (&["F"] as &[&str], &BEFORE as &[&str]),
        (&["F", "S"], &BEFORE),
        (&["S"], with_f),
    ] {
        let setup = setup(false);
        put(&setup.here, folder("F"), Some("T"));
        // Its delete goes up first, for the other device to come in on.
        setup.here.purge("P");
        before_next_commit(setup.rename_there(renamed));
        assert_eq!(setup.sent(), held, "{renamed:?}");
        assert_eq!(setup.sent(), MOVED, "{renamed:?}");
        setup.settle();
        assert_eq!(setup.member.holds(), MOVED, "{renamed:?}");
        assert!(setup.there.holds().ends_with(&MOVED.map(String::from)));
    }
}

/// Another device renames the folder right before the move is sent. A folder
/// made in it, which is no move, waits too.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_changed_as_its_move_is_sent() {
    let mut moved = MOVED.to_vec();
    moved.insert(6, "T/F/X");
    // In one request, and each folder in one of its own.
    for limit in [None, Some((1_700, Refusal::Server))] {
        let setup = setup(false);
        put(&setup.here, folder("F"), Some("T"));
        setup.here.add_folder("X", None);
        put(&setup.here, folder("X"), Some("F"));
        before_next_move(setup.rename_there(&["F"]));
        limit_bodies(limit);
        setup.here.sync();
        let bodies = take_bodies();
        limit_bodies(None);
        setup.member.sync();
        assert_eq!(setup.member.holds(), BEFORE, "{bodies:?}");
        assert_eq!(limit.is_some(), bodies.contains(&(1, false)), "{bodies:?}");
        assert_eq!(setup.sent(), moved);
        setup.settle();
        assert_eq!(setup.member.holds(), moved);
    }
}

/// The folder comes from a share that cannot be pulled for a while. What is
/// moved into it from the target share stays where it was for the others,
/// and a new note in it waits.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_from_a_share_that_cannot_be_pulled() {
    let setup = setup(true);
    let here = &setup.here;
    put(here, folder("F"), Some("T"));
    here.add_note("W", "F");
    put(here, note("W"), Some("F"));
    put(here, note("O"), Some("F"));
    put(here, folder("E"), Some("S"));
    fail_pulls_of(setup.from.as_deref());
    for _ in 0..3 {
        assert_eq!(setup.sent(), BEFORE);
    }
    // The app shows these as not synced yet.
    let pushed = |id: &str| here.db.with_conn(|c| crate::notes::load(c, id)).unwrap();
    assert!(!pushed("W").summary.pushed && !pushed("N").summary.pushed);

    fail_pulls_of(None);
    let moved = [
        "T", "T/F", "T/F/N", "T/F/O", "T/F/S", "T/F/S/E", "T/F/S/M", "T/F/W",
    ];
    assert_eq!(setup.sent(), moved);
    setup.settle();
    assert_eq!(setup.member.holds(), moved);
}

/// What happens to the folder while it waits. Nothing goes on waiting for it.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_that_goes_elsewhere_while_it_waits() {
    type Change = fn(&Setup);
    let cases: [(&str, Change, &[&str]); 6] = [
        (
            "moved back",
            |s| put(&s.here, folder("F"), Some("A")),
            &BEFORE,
        ),
        ("moved out", |s| put(&s.here, folder("F"), None), &BEFORE),
        (
            "emptied",
            |s| {
                put(&s.here, note("W"), Some("T"));
                put(&s.here, folder("S"), Some("E"));
            },
            &["T", "T/E", "T/E/S", "T/E/S/M", "T/F", "T/F/N", "T/O", "T/W"],
        ),
        (
            "trashed",
            |s| s.here.trash(folder("F")),
            &[
                "!T/F", "!T/F/N", "!T/F/S", "!T/F/S/M", "!T/F/W", "T", "T/E", "T/O",
            ],
        ),
        (
            "deleted here",
            |s| {
                s.here.trash(folder("F"));
                let empty = mindstream_storage_core::trash::empty;
                s.here.db.with_conn_mut(empty).unwrap();
            },
            &BEFORE,
        ),
        (
            "deleted on the other device",
            |s| {
                s.there.trash(folder("F"));
                let empty = mindstream_storage_core::trash::empty;
                s.there.db.with_conn_mut(empty).unwrap();
                s.there.sync();
            },
            // The new note was never deleted.
            &["T", "T/E", "T/O", "T/W"],
        ),
    ];
    for (case, change, expected) in cases {
        let setup = setup(true);
        put(&setup.here, folder("F"), Some("T"));
        setup.here.add_note("W", "F");
        put(&setup.here, note("W"), Some("F"));
        fail_pulls_of(setup.from.as_deref());
        assert_eq!(setup.sent(), BEFORE, "{case}");
        change(&setup);
        setup.sent();
        fail_pulls_of(None);
        setup.settle();
        assert_eq!(setup.member.holds(), expected, "{case}");
    }
}
