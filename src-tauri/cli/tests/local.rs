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
    let note = json!({ "title": "Clip", "content": "text" });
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

#[test]
fn notes_are_written_found_and_changed() {
    let device = Device::new();
    let garden = device.json(&["folder", "create", "Garden"]);
    device.json(&["folders", "create", "Garden/Beds"]);
    let made = device.json(&[
        "create",
        "Plan",
        "--content",
        "- water\n- weed",
        "--folder",
        "Garden",
        "--tags",
        "home,todo",
    ]);
    assert_eq!(made["folder_id"], garden["id"]);
    assert_eq!(made["tags"], json!(["home", "todo"]));
    let id = made["id"].as_str().unwrap();

    let text = |note: &str| device.json(&["read", note])["content"].clone();
    for name in [id, "Plan", "Garden/Plan"] {
        assert_eq!(text(name), json!("- water\n- weed\n"), "{name}");
    }
    let printed = device.run_with(&["read", "Plan"], "").stdout;
    assert_eq!(
        String::from_utf8(printed).unwrap().trim_end(),
        "- water\n- weed"
    );

    device.json(&["edit", "Plan", "--find", "weed", "--replace", "rest"]);
    device.json_with(&["append", "Plan", "--file", "-"], "On Friday.");
    assert_eq!(text("Plan"), json!("- water\n- rest\n\nOn Friday.\n"));
    let stale = ["edit", "Plan", "--content", "x", "--revision", "0"];
    assert!(device.refusal(&stale).contains("has changed"));
    device.json(&["edit", "Plan", "--content", "New.", "--tags", ""]);
    assert_eq!(text("Plan"), json!("New.\n"));
    assert!(device.refusal(&["edit", "Plan"]).contains("--find"));

    device.json(&["create", "Plan"]);
    assert!(device.refusal(&["read", "Plan"]).contains(id));
    device.json(&["move", "Garden/Plan", "Garden/Beds"]);
    device.json(&["rename", "Garden/Beds/Plan", "Beds 1/2"]);
    assert_eq!(text("Beds 1/2"), json!("New.\n"));
    let found = |args: &[&str]| device.json(args)["notes"].as_array().unwrap().len();
    assert_eq!(found(&["search", "new", "--folder", "Garden"]), 1);
    assert_eq!(found(&["list", "--folder", "Garden/Beds"]), 1);
    device.json(&["move", "Beds 1/2", "/"]);
    assert_eq!(found(&["list", "--folder", "Garden"]), 0);
    device.json(&["delete", "Beds 1/2"]);
    assert_eq!(found(&["list"]), 1);
}

/// What the commands of other programs would be here.
#[test]
fn commands_guessed_from_other_programs_work() {
    let device = Device::new();
    device.json(&["notes", "create", "--title", "A", "--body", "one"]);
    device.json(&[
        "note",
        "edit",
        "A",
        "--old-str",
        "one",
        "--new-str",
        "- two",
    ]);
    for read in ["show", "view", "get", "cat"] {
        assert_eq!(device.json(&[read, "A"])["content"], json!("- two\n"));
    }
    device.json(&["folder", "new", "B"]);
    device.json(&["mv", "A", "--to", "B"]);
    let listed = device.run_with(&["ls", "-n", "5", "--format", "json"], "");
    let listed: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(listed["notes"][0]["folder"], json!("B"));
    device.json(&["trash", "B/A"]);
    device.json(&["config", "get", "language.code"]);
}

#[test]
fn a_token_in_the_environment_limits_the_note_commands() {
    let device = Device::new();
    device.json(&["folder", "create", "Ours"]);
    device.json(&["create", "Secret"]);
    let made = device.json(&["token", "create", "Agent", "--folder", "Ours"]);
    let serving = device.serve();
    let (_, port) = serving.url.rsplit_once(':').unwrap();
    let run = |args: &[&str]| {
        let mut command = device.command(&[&["--json"], args].concat());
        let token = made["secret"].as_str().unwrap();
        command.env("MINDSTREAM_TOKEN", token);
        let output = command.env("MINDSTREAM_PORT", port).output().unwrap();
        let text = [output.stdout, output.stderr].concat();
        (output.status.success(), String::from_utf8(text).unwrap())
    };
    assert!(run(&["create", "Ours/draft"]).0);
    let (_, listed) = run(&["list"]);
    assert!(listed.contains("Ours/draft") && !listed.contains("Secret"));
    assert!(run(&["read", "Secret"]).1.contains("there is no note"));
    let (deleted, why) = run(&["delete", "Ours/draft"]);
    assert!(!deleted && why.contains("permission_missing"), "{why}");
}
