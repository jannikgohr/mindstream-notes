//! An account of its own, working in a folder that somebody shared with it.
//! Needs a sync server with open signup. MINDSTREAM_TEST_SERVER_URL names it.

mod common;

use common::{Device, Owner};
use serde_json::json;

#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_agent_joins_the_folder_its_owner_shares() {
    let owner = Owner::new();
    let folder = owner.folder("For the agent");
    owner.note(Some(&folder), "Plan", "Water the plants.\n");
    owner.note(None, "Diary", "Nobody else reads this.\n");

    let agent = Device::new();
    let name = agent.sign_up();
    owner.share(&folder, &name);

    let shares = agent.json(&["share", "list"]);
    let invitation = &shares["invitations"][0];
    assert_eq!(invitation["name"], json!("For the agent"));
    assert_eq!(invitation["access_level"], json!("read_write"));
    assert_eq!(
        invitation["sender_key"]["fingerprint"],
        owner.device.json(&["share", "list"])["own_fingerprint"]
    );
    assert_eq!(agent.json(&["status"])["notes"], json!(0));

    let id = invitation["invitation_id"].as_str().unwrap();
    agent.json(&["share", "accept", id]);
    let status = agent.json(&["status"]);
    assert_eq!(status["notes"], json!(1));
    assert_eq!(status["folders"], json!(1));
    assert_eq!(agent.json(&["share", "list"])["invitations"], json!([]));

    agent.json(&["logout"]);
    let status = agent.json(&["status"]);
    assert_eq!(status["account"], json!(null));
    assert!(!agent.path().join("session.key").exists());
}
