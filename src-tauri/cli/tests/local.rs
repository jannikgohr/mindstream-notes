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

#[test]
fn an_agent_works_with_notes_through_its_tools() {
    let device = Device::new();
    device.json(&["vault", "list"]);
    let serving = device.serve();
    let create = ["token", "create", "Agent", "--whole-vault", "--allow"];
    let token = |allow: &str| {
        let made = device.json(&[&create[..], &[allow]].concat());
        made["secret"].as_str().unwrap().to_string()
    };
    let mut agent = device.mcp(&serving, &token("read,write"));

    let opening = json!({ "protocolVersion": "2025-06-18", "capabilities": {} });
    let opened = agent.ask("initialize", opening);
    assert_eq!(opened["result"]["protocolVersion"], json!("2025-06-18"));
    agent.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    assert_eq!(agent.ask("ping", json!({}))["result"], json!({}));
    let names = |answer: &Value| -> Vec<String> {
        let tools = answer["result"]["tools"].as_array().unwrap().iter();
        tools.map(|t| t["name"].as_str().unwrap().into()).collect()
    };
    let listed = names(&agent.ask("tools/list", json!({})));
    assert!(listed.contains(&"edit_note".to_string()));
    assert!(!listed.contains(&"trash_note".to_string()));

    let parse = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let made = agent.tool("create_folder", json!({ "name": "Ideas" }));
    let folder = parse(&made.unwrap()[0])["id"].clone();
    let note = json!({ "title": "Garden", "body": "Say \"hi\".", "folder_id": folder });
    let id = parse(&agent.tool("create_note", note).unwrap()[0])["id"].clone();
    let change = json!({ "id": id, "edits": [{ "old": "\"hi\"", "new": "hello" }] });
    agent.tool("edit_note", change.clone()).unwrap();
    let read = agent.tool("read_note", json!({ "id": id })).unwrap();
    assert_eq!(parse(&read[0])["title"], json!("Garden"));
    assert_eq!(read[1].trim_end(), "Say hello.");
    let again = agent.tool("edit_note", change).unwrap_err();
    assert!(again.starts_with("text_not_found: "), "{again}");
    let search = json!({ "query": "hello", "folder_id": folder, "tag": null });
    let found = agent.tool("search_notes", search).unwrap();
    assert_eq!(parse(&found[0])["notes"][0]["id"], id);
    let refused = agent.tool("trash_note", json!({ "id": id })).unwrap_err();
    assert!(refused.starts_with("permission_missing: "), "{refused}");

    // A client that opens nothing and says with each request what it speaks.
    let mut modern = device.mcp(&serving, &token("read"));
    let meta = |version: &str| {
        json!({
            "io.modelcontextprotocol/protocolVersion": version,
            "io.modelcontextprotocol/clientCapabilities": {},
        })
    };
    let known = json!({ "_meta": meta("2026-07-28") });
    let found = modern.ask("server/discover", known.clone());
    assert_eq!(found["result"]["supportedVersions"][0], json!("2026-07-28"));
    let list = modern.ask("tools/list", known.clone());
    assert_eq!(list["result"]["resultType"], json!("complete"));
    assert_eq!(
        names(&list),
        ["list_folders", "list_notes", "search_notes", "read_note"]
    );
    let later = modern.ask("tools/list", json!({ "_meta": meta("2099-01-01") }));
    assert_eq!(later["error"]["code"], json!(-32022));
    let gone = modern.ask("ping", known);
    assert_eq!(gone["error"]["code"], json!(-32601));
    modern.send("not JSON");
    assert_eq!(modern.answer()["error"]["code"], json!(-32700));
    modern.close();

    drop(serving);
    let silent = agent.tool("list_notes", json!({})).unwrap_err();
    assert!(silent.contains("mindstream serve"), "{silent}");
}
