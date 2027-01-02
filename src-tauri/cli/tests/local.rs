//! The commands that need no sync server.

mod common;

use common::Device;
use serde_json::json;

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
