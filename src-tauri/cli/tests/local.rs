//! The commands that need no sync server.

mod common;

use common::Device;
use serde_json::{json, Value};

#[test]
fn a_vault_is_made_set_up_and_deleted() {
    let device = Device::new();
    let created = device.json(&["vault", "create", "Agent"]);
    let vaults = created["vaults"].as_array().unwrap();
    assert_eq!(vaults.len(), 2);
    let agent = vaults[1]["id"].as_str().unwrap().to_string();

    let status = device.json(&["--vault", "Agent", "status"]);
    assert_eq!(status["vault"]["id"], json!(agent));
    assert_eq!(status["account"], json!(null));

    // One vault's own setting, and one the device shares.
    let interval = "account.syncInterval";
    device.json(&["--vault", "Agent", "settings", "set", interval, "5m"]);
    device.json(&["--vault", "Agent", "settings", "set", "language.code", "de"]);
    let other = device.json(&["settings", "list"]);
    assert_eq!(other[interval], json!("live"));
    assert_eq!(other["language.code"], json!("de"));
    let unset = device.json(&["--vault", &agent, "settings", "unset", interval]);
    assert_eq!(unset, json!("live"));
    assert!(device
        .refusal(&["settings", "set", interval, "2m"])
        .contains("one of live"));

    assert!(device
        .refusal(&["vault", "delete", "Agent"])
        .contains("--yes"));
    let left = device.json(&["vault", "delete", "Agent", "--yes"]);
    assert_eq!(left["vaults"].as_array().unwrap().len(), 1);
    assert!(device
        .refusal(&["--vault", "Agent", "status"])
        .contains("no vault"));
}

#[test]
fn programs_use_a_served_vault_and_so_do_the_commands() {
    let device = Device::new();
    device.json(&["vault", "list"]);
    let serving = device.serve();

    // The vault is open there, so these go through its owner.
    assert_eq!(device.json(&["status"])["notes"], json!(0));
    let interval = "account.syncInterval";
    device.json(&["settings", "set", interval, "5m"]);
    assert_eq!(device.json(&["settings", "get", interval]), json!("5m"));
    let create = ["token", "create", "Clipper"];
    assert!(device
        .refusal(&[&create[..], &["--folder", "Inbox"]].concat())
        .contains("no folder \"Inbox\""));
    let all = device.json(&[&create[..], &["--whole-vault", "--expires", "1d"]].concat());
    let all = all["secret"].as_str().unwrap().to_string();

    let new = |parent: Value, name: &str| {
        let body = json!({ "name": name, "parent_id": parent });
        let (status, folder) = serving.call("POST", "/v1/folders", &all, body);
        assert_eq!(status, 201);
        folder["id"].clone()
    };
    let inbox = new(new(Value::Null, "Web"), "Inbox");
    let made = device.json(&[&create[..], &["--folder", "Web/Inbox", "--allow", "write"]].concat());
    let token = made["secret"].as_str().unwrap();
    let note = json!({ "title": "Clip", "body": "text" });
    let (status, note) = serving.call("POST", "/v1/notes", token, note);
    assert_eq!((status, &note["folder_id"]), (201, &inbox));
    assert_eq!(serving.call("GET", "/v1/notes", token, Value::Null).0, 403);
    assert_eq!(device.json(&["status"])["notes"], json!(1));

    let listed = device.json(&["token", "list"]);
    let listed = listed["tokens"].as_array().unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[1]["folders"][0]["name"], json!("Inbox"));
    assert!(listed[1]["last_used"].is_i64());
    assert!(listed[1].get("hash").is_none());
    device.json(&["token", "revoke", listed[1]["id"].as_str().unwrap()]);
    assert_eq!(serving.call("POST", "/v1/notes", token, json!({})).0, 401);

    #[cfg(unix)]
    {
        let log = serving.stop();
        assert!(!log.contains(&all) && !log.contains(token), "{log}");
        // Nothing is left behind, and the vault opens here again.
        assert_eq!(device.json(&["status"])["notes"], json!(1));
    }
}
