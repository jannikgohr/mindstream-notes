//! What becomes of unsent changes when a shared folder goes from a device:
//! left on it, left on another device of the account, or taken away by its
//! owner. Against a development sync server with open signup:
//! MINDSTREAM_TEST_SERVER_URL selects it, as for the quarantine tests.

use std::rc::Rc;

use mindstream_storage_core::tree_batch::{move_many_items, TreeItemRef};
use mindstream_storage_core::{trash, trash_retention};

use super::quarantine::{join, shared_space, signup};
use super::restored_folder::{folder, note, Device};
use super::*;
use crate::session::Session;
use crate::sharing::{leave_shared_collection, open_space, take_lost_folders, LostFolder};

const DAY_MS: i64 = 86_400_000;

/// The folder "Team" of `owner` with the notes "theirs" and "edited", which
/// `member` can edit.
struct Team {
    owner: (Account, String),
    member: (Account, String),
    scope: String,
}

impl Team {
    fn new(name: &str) -> Self {
        Self::with(name, CollectionAccessLevel::ReadWrite)
    }

    fn with(name: &str, access: CollectionAccessLevel) -> Self {
        let owner = signup(&format!("{name}-owner"));
        let member = signup(&format!("{name}-member"));
        let there = Device::new(&owner);
        let scope = shared_space(&there.db, &owner.0, &owner.1, "Team");
        there.add_note("theirs", "Team");
        there.add_note("edited", "Team");
        there.change(&format!("UPDATE notes SET space_id = '{scope}'"));
        there.sync();
        join(&owner.0, &scope, &member.0, &member.1, access);
        Self {
            owner,
            member,
            scope,
        }
    }

    /// A device of the member that has everything.
    fn device(&self) -> Device<'_> {
        let device = Device::new(&self.member);
        device.sync();
        assert_eq!(device.holds(), ["Team", "Team/edited", "Team/theirs"]);
        device
    }

    fn members(&self) -> etebase::managers::CollectionMemberManager {
        let cm = self.owner.0.collection_manager().unwrap();
        cm.member_manager(&cm.fetch(&self.scope, None).unwrap())
            .unwrap()
    }

    fn remove_member(&self) {
        self.members().remove(&self.member.1).unwrap();
    }

    fn is_member(&self) -> bool {
        let cm = self.member.0.collection_manager().unwrap();
        open_space(&cm, &self.scope).unwrap().is_some()
    }

    /// A note made in `parent`, in the shared folder.
    fn add_note(&self, device: &Device, id: &str, parent: &str) {
        device.add_note(id, parent);
        device.change(&format!(
            "UPDATE notes SET space_id = '{}' WHERE id = '{id}'",
            self.scope
        ));
    }

    /// What the owner has of the folder.
    fn owner_holds(&self) -> Vec<String> {
        let there = Device::new(&self.owner);
        there.sync();
        there.holds()
    }
}

fn leave_with(
    device: &Device,
    account: &Account,
    unsaved: &[&str],
    discard: &[&str],
) -> AppResult<Vec<String>> {
    let session = Session {
        db: &device.db,
        account,
        server_url: "",
        username: &device.account.1,
    };
    let owned = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
    leave_shared_collection(&session, "Team", &owned(unsaved), &owned(discard))
}

fn leave(device: &Device, discard: &[&str]) -> Vec<String> {
    leave_with(device, &device.account.0, &[], discard).unwrap()
}

fn edit(device: &Device, id: &str) {
    device.change(&format!("UPDATE notes SET body = 'mine' WHERE id = '{id}'"));
}

fn lost(device: &Device) -> Vec<(String, usize)> {
    let lost = device.db.with_conn(take_lost_folders).unwrap();
    lost.into_iter()
        .map(|LostFolder { name, notes }| (name, notes))
        .collect()
}

/// The title and body of every note, with `!` in front when in the trash.
fn notes(device: &Device) -> Vec<(String, String)> {
    device
        .db
        .with_conn(|c| {
            let mut stmt = c.prepare(
                "SELECT iif(trashed_at IS NULL, '', '!') || title, body FROM notes ORDER BY title",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .unwrap()
}

fn titles(device: &Device) -> Vec<String> {
    notes(device).into_iter().map(|(title, _)| title).collect()
}

fn move_into_team(device: &Device, items: Vec<TreeItemRef>) {
    device
        .db
        .with_conn_mut(|c| move_many_items(c, items, Some("Team".into())))
        .unwrap();
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn leaving_with_everything_sent_asks_nothing_and_keeps_nothing() {
    let team = Team::new("leave-clean");
    let (here, other) = (team.device(), team.device());
    edit(&here, "edited");
    here.sync();
    other.sync();

    assert_eq!(leave(&here, &[]), [""; 0]);
    assert_eq!(here.holds(), [""; 0]);
    assert!(!team.is_member());
    other.sync();
    assert_eq!(other.holds(), [""; 0]);
    assert_eq!((lost(&here), lost(&other)), (vec![], vec![]));
    assert_eq!(team.owner_holds(), ["Team", "Team/edited", "Team/theirs"]);
}

/// The user is asked about each note with an unsent change: an edit, a new
/// note, a picture that never went up, and typing no save got through. Until
/// they agree to all of them, nothing changes, here or on the server.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn leaving_with_unsent_changes_asks_first_and_then_discards_them() {
    let team = Team::new("leave-ask");
    let here = team.device();
    here.add_image("theirs");
    here.sync();
    // As after a sync the server took the note from and not its picture.
    here.change(
        "DELETE FROM sync_items WHERE kind = 'asset';
         UPDATE assets SET bytes = X'01', rev = rev + 1",
    );
    edit(&here, "edited");
    team.add_note(&here, "new", "Team");
    let before = here.holds();

    let account = &team.member.0;
    let unsaved = ["theirs", "elsewhere"];
    assert_eq!(leave(&here, &[]), ["edited", "new", "theirs"]);
    here.change("DELETE FROM assets");
    assert_eq!(leave(&here, &[]), ["edited", "new"]);
    assert_eq!(leave(&here, &["edited"]), ["edited", "new"]);
    let asked = leave_with(&here, account, &unsaved, &["edited", "new"]).unwrap();
    assert_eq!(asked, ["edited", "new", "theirs"]);
    assert_eq!(here.holds(), before);
    assert!(team.is_member());

    let left = leave_with(&here, account, &unsaved, &["edited", "new", "theirs"]).unwrap();
    assert_eq!(left, [""; 0]);
    assert_eq!(here.holds(), [""; 0]);
    assert!(!team.is_member());
    here.sync();
    assert_eq!((here.holds(), lost(&here)), (vec![], vec![]));
}

/// A member who may only view cannot send the edits they made before.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn leaving_after_a_change_to_can_view_asks_about_the_edit() {
    let team = Team::new("leave-view");
    let here = team.device();
    edit(&here, "edited");
    team.members()
        .modify_access_level(&team.member.1, CollectionAccessLevel::ReadOnly)
        .unwrap();
    assert_eq!(leave(&here, &[]), ["edited"]);
    assert_eq!(leave(&here, &["edited"]), [""; 0]);
    assert_eq!(here.holds(), [""; 0]);
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn leaving_without_the_server_changes_nothing() {
    let team = Team::new("leave-offline");
    let here = team.device();
    edit(&here, "edited");
    let before = here.holds();
    let saved = team.member.0.save(None).unwrap();
    let client = crate::server::client_for(&super::quarantine::server_url(), "cut-off").unwrap();
    let mut cut_off = Account::restore(client, &saved, None).unwrap();
    cut_off.force_server_url("http://127.0.0.1:9").unwrap();

    // Before any question, which would be one for nothing.
    let refused = leave_with(&here, &cut_off, &[], &[]).unwrap_err();
    assert!(
        matches!(
            refused,
            AppError::Refused {
                reason: crate::server::REASON_UNREACHABLE,
                ..
            }
        ),
        "{refused}"
    );
    // The connection goes away in between.
    before_next_leave(|| Err(EtebaseError::Connection("cut".into())));
    assert!(leave_with(&here, &team.member.0, &[], &["edited"]).is_err());
    assert_eq!(here.holds(), before);
    assert!(team.is_member());
}

/// The membership ended before: the owner took it, or the answer to an
/// earlier try was lost.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn leaving_a_folder_the_account_is_no_longer_in_works() {
    let team = Team::new("leave-gone");
    let here = team.device();
    edit(&here, "edited");
    team.remove_member();
    assert_eq!(leave(&here, &[]), ["edited"]);
    assert_eq!(leave(&here, &["edited"]), [""; 0]);
    assert_eq!(here.holds(), [""; 0]);
    assert_eq!(leave(&here, &[]), [""; 0], "nothing is left to leave");

    let team = Team::new("leave-unheard");
    let here = team.device();
    let cm = team.member.0.collection_manager().unwrap();
    let members = cm
        .member_manager(&cm.fetch(&team.scope, None).unwrap())
        .unwrap();
    before_next_leave(move || {
        members.leave().unwrap();
        Err(EtebaseError::Connection("the answer was lost".into()))
    });
    assert_eq!(leave(&here, &[]), [""; 0]);
    assert_eq!(here.holds(), [""; 0]);
}

/// A save that lands while the server is asked: the user has not agreed to
/// lose that note. If they say no now, the next sync finds the folder gone.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_edited_while_leaving_is_asked_about() {
    let team: &'static Team = Box::leak(Box::new(Team::new("leave-race")));
    let here = Rc::new(team.device());
    edit(&here, "edited");
    let device = here.clone();
    before_next_leave(move || {
        edit(&device, "theirs");
        Ok(())
    });
    assert_eq!(leave(&here, &["edited"]), ["edited", "theirs"]);
    assert_eq!(here.holds(), ["Team", "Team/edited", "Team/theirs"]);
    here.sync();
    assert_eq!(
        titles(&here),
        [
            "!edited (unsynced, from Team)",
            "!theirs (unsynced, from Team)"
        ]
    );
}

/// The same for the account's other devices when one leaves, and when the
/// owner removes the member or stops sharing: nobody was asked there, so what
/// was not sent goes to the trash, once, and the device says so.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_share_that_ends_elsewhere_leaves_unsent_changes_in_the_trash() {
    for end in ["left", "removed", "stopped"] {
        let team = Team::new("share-ends");
        let (here, other, idle) = (team.device(), team.device(), team.device());
        edit(&other, "edited");
        other.add_image("edited");
        other.change("INSERT INTO favourites(id, created) VALUES ('edited', 1)");
        team.add_note(&other, "new", "Team");
        // In the trash for longer than trash is kept.
        team.add_note(&other, "thrown away", "Team");
        let long_ago = mindstream_storage_core::time::now_ms() - 40 * DAY_MS;
        other.change(&format!(
            "UPDATE notes SET trashed_at = {long_ago} WHERE id = 'thrown away'"
        ));
        match end {
            "left" => assert_eq!(leave(&here, &[]), [""; 0]),
            "removed" => team.remove_member(),
            _ => {
                let there = Device::new(&team.owner);
                there.sync();
                let session = Session {
                    db: &there.db,
                    account: &team.owner.0,
                    server_url: "",
                    username: &team.owner.1,
                };
                crate::sharing::stop_sharing_synced(&session, "Team").unwrap();
                assert_eq!(there.holds(), ["Team", "Team/edited", "Team/theirs"]);
                assert_eq!(lost(&there), []);
            }
        }
        idle.sync();
        assert_eq!((idle.holds(), lost(&idle)), (vec![], vec![]), "{end}");

        let delta = other.sync();
        let kept = ["edited", "new", "thrown away"].map(|t| format!("!{t} (unsynced, from Team)"));
        assert_eq!(titles(&other), kept, "{end}");
        assert_eq!(lost(&other), [("Team".to_string(), 3)], "{end}");
        assert_eq!(lost(&other), [], "said once");
        assert!(delta.report.folders_pushed == 0, "{end}");
        let copy: String = other
            .db
            .with_conn(|c| {
                Ok(
                    c.query_row("SELECT id FROM notes WHERE title LIKE 'edited%'", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        let replaced = other.db.with_conn(take_replaced).unwrap();
        assert_eq!(replaced.len(), 1, "{end}: a new note keeps its id");
        assert_eq!(
            (replaced[0].old_id.as_str(), replaced[0].new_id.as_str()),
            ("edited", copy.as_str())
        );

        // The clean-up that follows a sync takes none of them.
        let settle = |c: &Connection| trash_retention::settle(c, None, true);
        assert_eq!(other.db.with_conn(settle).unwrap().days, Some(30), "{end}");
        let swept = other.db.with_conn_mut(|c| trash::sweep(c, 30, true));
        assert_eq!(swept.unwrap(), Some(0), "{end}");

        other.restore(note(&copy));
        other.sync();
        idle.sync();
        for device in [&other, &idle] {
            assert_eq!(
                device.holds(),
                {
                    let mut all = vec!["!new".into(), "!thrown away".into(), copy.clone()];
                    all.sort();
                    all
                },
                "{end}: a restored copy is at the top"
            );
            let (images, favourite): (i64, bool) = device
                .db
                .with_conn(|c| {
                    Ok(c.query_row(
                        "SELECT (SELECT COUNT(*) FROM assets a
                                  WHERE a.space_id = 'vault' AND n.body LIKE '%' || a.id || '%'),
                                EXISTS(SELECT 1 FROM favourites f WHERE f.id = n.id)
                           FROM notes n WHERE n.id = ?1",
                        params![copy],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )?)
                })
                .unwrap();
            assert_eq!((images, favourite), (1, true), "{end}");
        }
    }
}

/// A note, and a folder with a note, on their way in from the vault. The
/// shared folder never had them, so they go back as they were and nobody is
/// asked. A note made in that folder since goes along. One of the shared
/// folder's own that was put into it does not.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn what_was_just_moved_in_goes_back_to_the_vault() {
    for leaves in [true, false] {
        let team = Team::new("moved-in");
        let here = team.device();
        here.add_folder("Mine", None);
        here.add_folder("Inner", Some("Mine"));
        here.add_note("inside", "Inner");
        here.add_image("inside");
        here.add_note("alone", "Mine");
        here.sync();
        let items = || -> Vec<(String, String)> {
            here.db
                .with_conn(|c| {
                    let mut stmt = c.prepare(
                        "SELECT row_id, uid FROM sync_items
                          WHERE space_id = 'vault' AND state = 'live' ORDER BY row_id",
                    )?;
                    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                    Ok(rows.collect::<rusqlite::Result<_>>()?)
                })
                .unwrap()
        };
        let sent_as = items();
        move_into_team(&here, note("alone"));
        move_into_team(&here, folder("Mine"));
        team.add_note(&here, "since", "Inner");
        here.db
            .with_conn_mut(|c| move_many_items(c, note("theirs"), Some("Mine".into())))
            .unwrap();
        edit(&here, "alone");

        if leaves {
            // Moving a note within the folder is a change to it.
            assert_eq!(leave(&here, &[]), ["theirs"]);
            assert!(here.holds().contains(&"Team/Mine/Inner/inside".to_string()));
            assert_eq!(leave(&here, &["theirs"]), [""; 0]);
        } else {
            team.remove_member();
            // The folder goes before anything of it is sent, and the caller
            // hears of it then.
            let said = std::cell::RefCell::new(Vec::new());
            let (account, username) = here.account;
            let synced = run(&here.db, account, Some(username), None, &|settled| {
                if !settled {
                    said.borrow_mut().extend(lost(&here));
                }
            });
            assert!(synced.is_ok());
            assert_eq!(said.into_inner(), [("Team".to_string(), 1)]);
        }
        let kept: Vec<_> = notes(&here)
            .into_iter()
            .filter(|(title, _)| !title.starts_with('!'))
            .map(|(title, _)| title)
            .collect();
        assert_eq!(kept, ["alone", "inside", "since"], "left: {leaves}");
        here.sync();
        here.sync();
        assert_eq!(here.unsent(), 0);
        for was in &sent_as {
            assert!(items().contains(was), "{was:?} keeps its item");
        }

        let fresh = Device::new(&team.member);
        fresh.sync();
        for device in [&here, &fresh] {
            let held: Vec<_> = device
                .holds()
                .into_iter()
                .filter(|path| !path.starts_with('!'))
                .collect();
            assert_eq!(
                held,
                [
                    "Mine",
                    "Mine/Inner",
                    "Mine/Inner/inside",
                    "Mine/Inner/since",
                    "alone"
                ],
                "left: {leaves}"
            );
        }
    }
}
