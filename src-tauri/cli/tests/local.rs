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
    let server = &all["mcp_entry"]["mcpServers"]["mindstream"];
    assert_eq!(server["url"], json!("http://127.0.0.1:3736/mcp"));
    let all = all["secret"].as_str().unwrap().to_string();
    let bearer = json!(format!("Bearer {all}"));
    assert_eq!(server["headers"]["Authorization"], bearer);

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

    // One white pixel.
    let gif =
        b"GIF89a\x01\0\x01\0\x80\0\0\xff\xff\xff\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
    let (image, copy) = (device.path().join("a.gif"), device.path().join("b.gif"));
    std::fs::write(&image, gif).unwrap();
    let attached = device.json(&["attach", "Plan", image.to_str().unwrap(), "--alt", "Dot"]);
    let shown = attached["image_id"].as_str().unwrap();
    assert_eq!(
        text("Plan"),
        json!(format!("New.\n\n![Dot](asset:mindstream/{shown})\n"))
    );
    device.json(&["save-image", "Plan", shown, "-o", copy.to_str().unwrap()]);
    assert_eq!(std::fs::read(copy).unwrap(), gif);
    device.json(&["edit", "Plan", "--content", "New."]);

    let file = device.path().join("Report.pdf");
    std::fs::write(&file, "no PDF").unwrap();
    let file = file.to_str().unwrap();
    assert!(device.refusal(&["add-pdf", file]).contains("not a PDF"));
    std::fs::write(
        file,
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
         2 0 obj << /Type /Pages /Count 1 /Kids [3 0 R] >> endobj\n\
         3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 60 80] >> endobj\n\
         trailer << /Root 1 0 R >>",
    )
    .unwrap();
    let added = device.json(&["add-pdf", file, "--folder", "Garden", "--tags", "work"]);
    assert_eq!(added["title"], json!("Report"));
    assert_eq!(added["folder_id"], garden["id"]);
    let read = device
        .run_with(&["read", "Report", "--from-page", "1"], "")
        .stdout;
    assert!(String::from_utf8(read).unwrap().starts_with("Page 1"));
    let page = device.path().join("page.png");
    let page = page.to_str().unwrap();
    device.json(&["save-image", "Report", "--page", "1", "-o", page]);
    assert!(std::fs::read(page).unwrap().starts_with(b"\x89PNG"));
    device.json(&["delete", "Report"]);

    let spec = device.path().join("flow.json");
    let spec = spec.to_str().unwrap();
    std::fs::write(spec, "[]").unwrap();
    let create = [
        "create-drawing",
        "Flow",
        "--file",
        spec,
        "--folder",
        "Garden",
    ];
    assert!(device.refusal(&create).contains("no object"));
    std::fs::write(spec, r#"{ "nodes": [{ "id": "a", "text": "Dig" }] }"#).unwrap();
    device.json(&create);
    std::fs::write(spec, r#"{ "change": [{ "id": "a", "text": "Plant" }] }"#).unwrap();
    device.json(&["edit-drawing", "Flow", "--file", spec]);
    assert_eq!(text("Flow"), json!("Plant"));
    device.json(&["delete", "Flow"]);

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
    assert!(!listed.contains(&"delete_note".to_string()));

    let parse = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let made = agent.tool("create_folder", json!({ "name": "Ideas" }));
    let folder = parse(&made.unwrap()[0])["id"].clone();
    let note = json!({ "title": "Garden", "content": "Say \"hi\".", "folder_id": folder });
    let id = parse(&agent.tool("create_note", note).unwrap()[0])["id"].clone();
    let change = json!({ "id": id, "edits": [{ "old_str": "\"hi\"", "new_str": "hello" }] });
    agent.tool("edit_note", change.clone()).unwrap();
    let read = agent.tool("read_note", json!({ "id": id })).unwrap();
    assert_eq!(parse(&read[0])["title"], json!("Garden"));
    assert_eq!(read[1].trim_end(), "Say hello.");
    let again = agent.tool("edit_note", change).unwrap_err();
    assert!(again.starts_with("text_not_found: "), "{again}");
    let more = json!({ "id": id, "content": "And more." });
    agent.tool("append_to_note", more).unwrap();
    let read = agent.tool("read_note", json!({ "id": id })).unwrap();
    assert_eq!(read[1].trim_end(), "Say hello.\n\nAnd more.");
    let other = agent
        .tool("create_folder", json!({ "name": "Old" }))
        .unwrap();
    let other = parse(&other[0])["id"].clone();
    for to in [&other, &folder] {
        let moved = json!({ "id": id, "folder_id": to });
        let moved = agent.tool("move_note", moved).unwrap();
        assert_eq!(parse(&moved[0])["folder_id"], *to);
    }
    let guessed = json!({ "id": id, "text": "x" });
    let guessed = agent.tool("edit_note", guessed).unwrap_err();
    assert!(guessed.contains("unknown field `text`"), "{guessed}");
    let search = json!({ "query": "hello", "folder_id": folder, "tag": null });
    let found = agent.tool("search_notes", search).unwrap();
    assert_eq!(parse(&found[0])["notes"][0]["id"], id);
    let refused = agent.tool("delete_note", json!({ "id": id })).unwrap_err();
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
    assert!(names(&list).contains(&"read_note".into()));
    assert!(!names(&list).contains(&"edit_note".into()));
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
