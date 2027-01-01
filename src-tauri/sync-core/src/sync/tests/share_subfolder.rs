//! A folder inside a shared folder has no share of its own, so nothing that
//! changes a share takes it. Against a development sync server with open
//! signup: MINDSTREAM_TEST_SERVER_URL selects it, as for the quarantine
//! tests.

use super::quarantine::{join, server_url, shared_space, signup};
use super::restored_folder::Device;
use super::*;
use crate::session::Session;
use crate::sharing::*;

/// "Work" of `owner` with the folder "Client" in it, which `admin` helps to
/// manage and `member` can edit. `stranger` has no part in it.
struct Work {
    owner: (Account, String),
    admin: (Account, String),
    member: (Account, String),
    stranger: (Account, String),
    scope: String,
}

impl Work {
    fn new() -> Self {
        let [owner, admin, member, stranger] =
            ["owner", "admin", "member", "stranger"].map(|name| signup(&format!("sub-{name}")));
        let there = Device::new(&owner);
        let scope = shared_space(&there.db, &owner.0, &owner.1, "Work");
        there.add_folder("Client", Some("Work"));
        there.add_note("Plan", "Client");
        there.change(&format!(
            "UPDATE collections SET space_id = '{scope}'; UPDATE notes SET space_id = '{scope}'"
        ));
        there.sync();
        for (who, access) in [
            (&admin, CollectionAccessLevel::Admin),
            (&member, CollectionAccessLevel::ReadWrite),
        ] {
            join(&owner.0, &scope, &who.0, &who.1, access);
        }
        Self {
            owner,
            admin,
            member,
            stranger,
            scope,
        }
    }

    fn device<'a>(&self, account: &'a (Account, String)) -> Device<'a> {
        let device = Device::new(account);
        device.sync();
        assert_eq!(device.holds(), ["Work", "Work/Client", "Work/Client/Plan"]);
        device
    }

    fn members(&self) -> Vec<(String, CollectionAccessLevel)> {
        let cm = self.owner.0.collection_manager().unwrap();
        let space = cm.fetch(&self.scope, None).unwrap();
        let members = cm.member_manager(&space).unwrap().list(None).unwrap();
        let mut members: Vec<_> = members
            .data()
            .iter()
            .map(|m| (m.username().to_string(), m.access_level()))
            .collect();
        members.sort_by(|a, b| a.0.cmp(&b.0));
        members
    }
}

fn on<'a>(device: &'a Device, server_url: &'a str) -> Session<'a> {
    Session {
        db: &device.db,
        account: &device.account.0,
        server_url,
        username: &device.account.1,
    }
}

fn invite(device: &Device, folder: &str, username: &str) -> AppResult<CollectionShareState> {
    invite_collection(
        &on(device, &server_url()),
        InviteCollectionInput {
            collection_id: folder.into(),
            username: username.into(),
            access_level: ShareAccessLevel::ReadWrite,
            trust_changed_key: false,
        },
    )
}

fn make_link(device: &Device, folder: &str) -> AppResult<CreatedShareLink> {
    create_share_link(
        &on(device, &server_url()),
        CreateShareLinkInput {
            collection_id: folder.into(),
            access_level: ShareAccessLevel::ReadOnly,
            max_uses: None,
            expires_in_days: None,
            allow_signup: false,
        },
    )
}

/// The collections `account` was invited to and has not answered.
fn invited_to(account: &(Account, String)) -> Vec<String> {
    let invitations = account.0.invitation_manager().unwrap();
    let incoming = invitations.list_incoming(None).unwrap();
    incoming
        .data()
        .iter()
        .map(|i| i.collection().to_string())
        .collect()
}

fn links(device: &Device, folder: &str) -> usize {
    list_share_links(&on(device, &server_url()), folder)
        .unwrap()
        .len()
}

fn shared_collections(account: &(Account, String)) -> usize {
    let cm = account.0.collection_manager().unwrap();
    let list = cm.list(COLLECTION_TYPE_SHARED, None).unwrap();
    list.data().len()
}

fn assert_inside_share<T>(result: AppResult<T>) {
    let Err(AppError::Refused { reason, message }) = result else {
        panic!("not refused, or not with a reason");
    };
    assert_eq!(reason, "inside_shared_folder");
    assert!(message.contains("\"Work\""), "{message}");
}

fn known_keys(device: &Device) -> i64 {
    device
        .db
        .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM known_keys", [], |r| r.get(0))?))
        .unwrap()
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_in_a_share_invites_nobody() {
    let work = Work::new();
    for account in [&work.owner, &work.admin] {
        let device = work.device(account);
        let refused = invite(&device, "Client", &work.stranger.1);
        assert_eq!(
            invited_to(&work.stranger),
            [""; 0],
            "Work is {}",
            work.scope
        );
        assert_inside_share(refused);
        assert_eq!(shared_collections(account), 1);
        assert_eq!(device.unsent(), 0, "nothing was moved");
        assert_eq!(known_keys(&device), 0, "nobody was looked up");
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_folder_in_a_share_gets_no_link() {
    let work = Work::new();
    for account in [&work.owner, &work.admin] {
        let device = work.device(account);
        let refused = make_link(&device, "Client");
        assert_eq!(links(&device, "Work"), 0);
        assert_inside_share(refused);
        assert_eq!(shared_collections(account), 1);
        assert_eq!(device.unsent(), 0, "nothing was moved");
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn members_are_not_managed_from_a_folder_in_a_share() {
    let work = Work::new();
    let before = work.members();
    assert_eq!(before.len(), 3);
    for account in [&work.owner, &work.admin] {
        let device = work.device(account);
        let url = server_url();
        let lowered = set_collection_member_access(
            &on(&device, &url),
            SetMemberAccessInput {
                collection_id: "Client".into(),
                username: work.member.1.clone(),
                access_level: ShareAccessLevel::ReadOnly,
            },
        );
        assert_eq!(work.members(), before);
        assert_inside_share(lowered);

        let removed = remove_collection_member(
            &on(&device, &url),
            RemoveMemberInput {
                collection_id: "Client".into(),
                username: work.member.1.clone(),
            },
        );
        assert_eq!(work.members(), before);
        assert_inside_share(removed);
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn stopping_or_leaving_takes_the_top_of_a_share() {
    let work = Work::new();
    let all = ["Work", "Work/Client", "Work/Client/Plan"];

    let owner = work.device(&work.owner);
    assert_inside_share(stop_sharing_synced(&on(&owner, &server_url()), "Client"));
    assert_eq!(work.members().len(), 3);
    assert_eq!(owner.unsent(), 0, "nothing was moved");

    let member = work.device(&work.member);
    assert_inside_share(leave_shared_collection(
        &on(&member, &server_url()),
        "Client",
        &[],
        &[],
    ));
    assert_eq!(work.members().len(), 3);
    assert_eq!(member.holds(), all);
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn the_top_of_a_share_takes_more_people_and_links() {
    let work = Work::new();
    for (made, account) in [&work.owner, &work.admin].into_iter().enumerate() {
        let device = work.device(account);
        let (_, guest) = signup("sub-guest");
        invite(&device, "Work", &guest).unwrap();
        make_link(&device, "Work").unwrap();
        // The links of the whole share, asked for from inside it.
        assert_eq!(links(&device, "Client"), made + 1);
        assert_eq!(device.unsent(), 0);
    }
}

/// The top keeps the mark of a share whose collection is gone, and is
/// shared again under a new one.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn the_top_of_a_share_that_is_gone_is_shared_again() {
    let work = Work::new();
    let device = work.device(&work.owner);
    let cm = work.owner.0.collection_manager().unwrap();
    let mut space = cm.fetch(&work.scope, None).unwrap();
    space.delete().unwrap();
    cm.upload(&space, None).unwrap();

    assert_inside_share(invite(&device, "Client", &work.stranger.1));
    invite(&device, "Work", &work.stranger.1).unwrap();
    let invited = invited_to(&work.stranger);
    assert_eq!(invited.len(), 1);
    assert_ne!(invited[0], work.scope);
    device.sync();
    assert_eq!(device.unsent(), 0);
}

/// An outer folder is shared around a folder with a share of its own, which
/// stays in its space and can still be shared with more people.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_share_inside_a_share_keeps_its_own_people() {
    let owner = signup("sub-nested");
    let [inner_guest, outer_guest, late_guest] =
        ["inner", "outer", "late"].map(|name| signup(&format!("sub-{name}")));
    let device = Device::new(&owner);
    device.add_folder("Outer", None);
    device.add_note("Agenda", "Outer");
    device.add_folder("Inner", Some("Outer"));
    device.add_note("Budget", "Inner");
    device.sync();

    invite(&device, "Inner", &inner_guest.1).unwrap();
    device.sync();
    invite(&device, "Outer", &outer_guest.1).unwrap();
    device.sync();
    let (inner, outer) = (invited_to(&inner_guest), invited_to(&outer_guest));
    assert_ne!(inner, outer);

    invite(&device, "Outer", &late_guest.1).unwrap();
    assert_eq!(invited_to(&late_guest), outer);
    assert_eq!(device.unsent(), 0, "one more person moves nothing");
    make_link(&device, "Outer").unwrap();
    assert_eq!(device.unsent(), 0, "nor does a link");
    invite(&device, "Inner", &outer_guest.1).unwrap();
    assert!(invited_to(&outer_guest).contains(&inner[0]));
}
