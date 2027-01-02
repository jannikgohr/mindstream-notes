use mindstream_storage_core::tree_batch;
use tokio::task::JoinHandle;

use super::*;
use crate::admin::Request;
use crate::api_tokens::Permission;
use crate::environment::{Environment, Kind};
use crate::profiles;
use crate::vault::OpenVault;

/// A device whose shared port is served beside a vault that no test uses.
struct Device {
    environment: Environment,
    port: u16,
    _gate: Server<OpenVault>,
}

impl Device {
    async fn new() -> Self {
        let root = std::env::temp_dir().join(format!("ms-api-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let environment = Environment {
            kind: Kind::Test,
            root,
            credential_service: "disposable-service".into(),
        };
        let gate = Server::open(&open(&environment, "Gate")).await.unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(gate.door.clone().share_on(listener));
        Self {
            environment,
            port,
            _gate: gate,
        }
    }

    fn open(&self, name: &str) -> OpenVault {
        open(&self.environment, name)
    }

    async fn get(&self, path: &str, token: &str) -> (StatusCode, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        send(reqwest::Client::new().get(url).bearer_auth(token)).await
    }
}

fn open(environment: &Environment, name: &str) -> OpenVault {
    let profile = profiles::add_profile(&environment.root, name).unwrap();
    OpenVault::open(environment, &profile.id).unwrap()
}

async fn send(call: reqwest::RequestBuilder) -> (StatusCode, Value) {
    let answer = call.send().await.unwrap();
    (answer.status(), answer.json().await.unwrap())
}

async fn serve(vault: &OpenVault) -> JoinHandle<AppResult<()>> {
    let server = Server::open(vault).await.unwrap();
    tokio::spawn(async move {
        // All of it, with the record that goes when it is dropped.
        let server = server;
        server.door.clone().listen(server.listener).await
    })
}

async fn token(vault: &OpenVault) -> String {
    let request = Request::CreateToken {
        name: "Test".into(),
        folders: None,
        permissions: vec![Permission::Read, Permission::Write],
        expires: None,
    };
    let made = admin::run(vault, request).await.unwrap();
    made["secret"].as_str().unwrap().into()
}

#[tokio::test(flavor = "multi_thread")]
async fn one_address_leads_to_the_vault_of_each_token() {
    let device = Device::new().await;
    let (a, b) = (device.open("A"), device.open("B"));
    let (for_a, for_b) = (token(&a).await, token(&b).await);
    let serving_a = serve(&a).await;
    let serving_b = serve(&b).await;

    let url = format!("http://127.0.0.1:{}/v1/notes", device.port);
    let note = json!({ "title": "For B", "content": "text" });
    let client = reqwest::Client::new();
    let (status, made) = send(client.post(&url).bearer_auth(&for_b).json(&note)).await;
    assert_eq!(status, StatusCode::CREATED);
    let titles = |found: &Value| found["notes"].as_array().unwrap().len();
    assert_eq!(titles(&device.get("/v1/notes", &for_a).await.1), 0);
    assert_eq!(titles(&device.get("/v1/notes", &for_b).await.1), 1);
    let path = format!("/v1/notes/{}", made["id"].as_str().unwrap());
    let (status, answer) = device.get(&path, &for_a).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(answer["error"]["reason"], json!("not_found"));

    // B's own server refuses A's token too.
    let directory = b.directories().unwrap().vault;
    let endpoint = endpoint::of(&directory).unwrap().unwrap();
    let direct = format!("http://127.0.0.1:{}/v1/notes", endpoint.port);
    let (status, _) = send(client.get(direct).bearer_auth(&for_a)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let used = api_tokens::list(&device.environment.root).unwrap();
    assert!(used.iter().all(|token| token.last_used.is_some()));

    // B closes. Its token stays good, and A answers that B is not open.
    serving_b.abort();
    let _ = serving_b.await;
    assert!(endpoint::of(&directory).unwrap().is_none());
    let (status, answer) = device.get("/v1/notes", &for_b).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(answer["error"]["reason"], json!("vault_not_open"));
    serving_a.abort();
    std::fs::remove_dir_all(&device.environment.root).ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn web_pages_and_strangers_are_turned_away() {
    let device = Device::new().await;
    let vault = device.open("A");
    let secret = token(&vault).await;
    let serving = serve(&vault).await;
    assert!(answers(device.port).await);
    let client = reqwest::Client::new();
    let url = format!("http://127.0.0.1:{}/v1/notes", device.port);
    let call = || client.get(&url).bearer_auth(&secret);

    assert_eq!(send(call()).await.0, StatusCode::OK);
    let extension = call().header("origin", "chrome-extension://abc");
    assert_eq!(send(extension).await.0, StatusCode::OK);
    for (name, value) in [
        ("origin", "https://example.com"),
        ("origin", "null"),
        ("host", "example.com"),
        ("host", "127.0.0.1.example.com:3736"),
    ] {
        assert_eq!(
            send(call().header(name, value)).await.0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(send(client.get(&url)).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(
        device.get("/v1", "msn_guess").await.0,
        StatusCode::UNAUTHORIZED
    );
    let large = client
        .post(&url)
        .bearer_auth(&secret)
        .body(vec![b' '; MAX_BODY + 1]);
    assert_eq!(send(large).await.0, StatusCode::PAYLOAD_TOO_LARGE);

    // No token runs the owner's commands, by either address.
    let endpoint = endpoint::of(&vault.directories().unwrap().vault)
        .unwrap()
        .unwrap();
    for (port, refused) in [
        (device.port, StatusCode::NOT_FOUND),
        (endpoint.port, StatusCode::UNAUTHORIZED),
    ] {
        let admin = format!("http://127.0.0.1:{port}/admin");
        let status = json!({ "command": "status" });
        let (status, _) = send(client.post(admin).bearer_auth(&secret).json(&status)).await;
        assert_eq!(status, refused);
    }
    let status = endpoint::ask(&endpoint, &Request::Status).await.unwrap();
    assert_eq!(status["signed_in"], json!(false));
    let refused = endpoint::ask(&endpoint, &Request::Shares)
        .await
        .unwrap_err();
    assert!(matches!(refused, AppError::ServerRefused { reason, .. } if reason == "not_signed_in"));
    serving.abort();
    std::fs::remove_dir_all(&device.environment.root).ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_that_stays_open_ends_with_the_server() {
    let device = Device::new().await;
    let vault = device.open("A");
    let server = Server::open(&vault).await.unwrap();
    let door = server.door.clone();
    drop(server);
    let (root, nothing) = (Uri::from_static("/v1"), Ok(Bytes::new()));
    let headers = HeaderMap::new();
    let refused = door.receive(&headers, Method::GET, root, nothing);
    let refused = refused.await.unwrap_err();
    assert!(matches!(
        refused,
        AppError::Refused {
            reason: REASON_UNAVAILABLE,
            ..
        }
    ));
    std::fs::remove_dir_all(&device.environment.root).ok();
}

/// An agent's program that is given the address and a token, and nothing to
/// start.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_gets_its_tools_over_http() {
    let device = Device::new().await;
    let vault = device.open("A");
    let secret = token(&vault).await;
    let serving = serve(&vault).await;
    let client = reqwest::Client::new();
    let url = format!("http://127.0.0.1:{}/mcp", device.port);
    let post = |body: Value| client.post(&url).bearer_auth(&secret).json(&body);
    let message = |method: &str, params: Value| json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });

    let opening = json!({ "protocolVersion": "2025-11-25", "capabilities": {} });
    let (status, opened) = send(post(message("initialize", opening))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(opened["result"]["protocolVersion"], json!("2025-11-25"));
    let told = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let told = post(told).send().await.unwrap();
    assert_eq!(told.status(), StatusCode::ACCEPTED);
    assert!(told.bytes().await.unwrap().is_empty());
    let note = json!({ "name": "create_note", "arguments": { "title": "Made", "content": "x" } });
    let (_, made) = send(post(message("tools/call", note))).await;
    assert_eq!(made["result"]["isError"], json!(false), "{made}");
    assert_eq!(
        send(post(message("no/such", json!({})))).await.0,
        StatusCode::OK
    );

    let modern = |version: &str| {
        json!({
            "name": "list_notes",
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": version,
                "io.modelcontextprotocol/clientCapabilities": {},
            },
        })
    };
    let call = |method: &str, version: &str, name: &str| {
        post(message(method, modern(version)))
            .header("MCP-Protocol-Version", version)
            .header("Mcp-Method", method)
            .header("Mcp-Name", name)
    };
    let now = "2026-07-28";
    let (status, listed) = send(call("tools/call", now, "list_notes")).await;
    assert_eq!(status, StatusCode::OK);
    let text = listed["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Made"), "{text}");
    for (call, status, code) in [
        (call("tools/call", now, "read_note"), 400, -32020),
        (post(message("tools/list", modern(now))), 400, -32020),
        (call("tools/list", "2099-01-01", ""), 400, -32022),
        (call("no/such", now, ""), 404, -32601),
        (
            client.post(&url).bearer_auth(&secret).body("{"),
            400,
            -32700,
        ),
    ] {
        let (found, answer) = send(call).await;
        assert_eq!(
            (found.as_u16(), &answer["error"]["code"]),
            (status, &json!(code))
        );
    }

    let stream = client.get(&url).bearer_auth(&secret).send().await.unwrap();
    assert_eq!(stream.status(), StatusCode::METHOD_NOT_ALLOWED);
    let list = message("tools/list", json!({}));
    let stranger = client.post(&url).bearer_auth("msn_guess").json(&list);
    assert_eq!(send(stranger).await.0, StatusCode::UNAUTHORIZED);
    let page = post(list).header("origin", "https://example.com");
    assert_eq!(send(page).await.0, StatusCode::FORBIDDEN);
    serving.abort();
    std::fs::remove_dir_all(&device.environment.root).ok();
}

/// What the command line does for the owner, who has no token, and how the
/// owner names the folders that a token is for.
#[tokio::test(flavor = "multi_thread")]
async fn the_owner_picks_the_folders_of_a_token() {
    let device = Device::new().await;
    let vault = device.open("A");
    let ask = async |method: &str, path: &str, body: Value| {
        let request = Request::Notes {
            method: method.into(),
            path: path.into(),
            body,
        };
        admin::run(&vault, request).await
    };
    let folder = async |name: &str, parent: &Value| {
        let body = json!({ "name": name, "parent_id": parent });
        ask("POST", "/v1/folders", body).await.unwrap()["id"].clone()
    };
    let projects = folder("Projects", &Value::Null).await;
    let agent = folder("Agent", &projects).await;
    let twins = [
        folder("Twin", &projects).await,
        folder("Twin", &projects).await,
    ];
    let gone = folder("Gone", &Value::Null).await;
    let below_gone = folder("Below", &gone).await;
    vault
        .db()
        .with_conn(|conn| tree_batch::trash_row(conn, "collections", gone.as_str().unwrap(), 1))
        .unwrap();

    let token_for = async |folders: &[&str]| {
        let request = Request::CreateToken {
            name: "Agent".into(),
            folders: Some(folders.iter().map(ToString::to_string).collect()),
            permissions: vec![Permission::Read],
            expires: None,
        };
        admin::run(&vault, request).await
    };
    for name in ["/Projects/Agent/", agent.as_str().unwrap()] {
        let made = token_for(&[name]).await.unwrap();
        assert_eq!(made["token"]["folders"][0]["id"], agent);
    }
    assert!(token_for(&[twins[0].as_str().unwrap()]).await.is_ok());
    for refused in [
        &[][..],
        &["Agent"],
        &["Projects/Twin"],
        &["Gone"],
        &[below_gone.as_str().unwrap()],
        &["Projects/Agent", "No such"],
    ] {
        assert!(token_for(refused).await.is_err(), "{refused:?}");
    }

    let note = json!({ "title": "Plan", "content": "text", "folder_id": agent });
    let made = ask("POST", "/v1/notes", note).await.unwrap();
    let path = format!("/v1/notes/{}", made["id"].as_str().unwrap());
    let read = ask("GET", &path, Value::Null).await.unwrap();
    assert_eq!(read["folder_id"], agent);
    let status = admin::run(&vault, Request::Status).await.unwrap();
    assert_eq!(
        (&status["notes"], &status["signed_in"]),
        (&json!(1), &json!(false))
    );
    ask("DELETE", &path, Value::Null).await.unwrap();
    assert!(ask("GET", &path, Value::Null).await.is_err());
    assert!(ask("GET", "no path", Value::Null).await.is_err());
    std::fs::remove_dir_all(&device.environment.root).ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn each_tool_does_its_work_within_the_token() {
    let device = Device::new().await;
    let vault = device.open("A");
    let serving = serve(&vault).await;
    let client = reqwest::Client::new();
    let url = format!("http://127.0.0.1:{}/mcp", device.port);
    let owner = async |path: &str, body: Value| {
        let request = Request::Notes {
            method: "POST".into(),
            path: path.into(),
            body,
        };
        admin::run(&vault, request).await.unwrap()
    };
    let agents = owner("/v1/folders", json!({ "name": "Agent" })).await["id"].clone();
    let private = owner("/v1/notes", json!({ "title": "Private", "content": "x" })).await;
    let token_with = async |permissions: Vec<Permission>| {
        let request = Request::CreateToken {
            name: "Agent".into(),
            folders: Some(vec!["Agent".into()]),
            permissions,
            expires: None,
        };
        let made = admin::run(&vault, request).await.unwrap();
        made["secret"].as_str().unwrap().to_string()
    };
    let ask = async |secret: &str, method: &str, params: Value| {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        send(client.post(&url).bearer_auth(secret).json(&message))
            .await
            .1
    };
    let tools = async |secret: &str| {
        let listed = ask(secret, "tools/list", json!({})).await;
        let tools = listed["result"]["tools"].as_array().unwrap().clone();
        let name = |tool: &Value| tool["name"].as_str().unwrap().to_string();
        tools.iter().map(name).collect::<Vec<_>>()
    };
    // The texts of the answer, or the error that the agent reads.
    let call = async |secret: &str, tool: &str, arguments: Value| {
        let params = json!({ "name": tool, "arguments": arguments });
        let result = ask(secret, "tools/call", params).await["result"].take();
        let text = |at: usize| result["content"][at]["text"].as_str().unwrap_or_default();
        let texts = (text(0).to_string(), text(1).to_string());
        if result["isError"] == json!(true) {
            Err(texts.0)
        } else {
            Ok(texts)
        }
    };
    let parsed = |(text, _): (String, String)| serde_json::from_str::<Value>(&text).unwrap();

    let all = token_with(vec![Permission::Read, Permission::Write, Permission::Trash]).await;
    assert_eq!(tools(&all).await.len(), 16);
    let folder = json!({ "name": "Ideas" });
    let ideas = parsed(call(&all, "create_folder", folder).await.unwrap())["id"].clone();
    let folders = parsed(call(&all, "list_folders", json!({})).await.unwrap());
    assert_eq!(folders["folders"].as_array().unwrap().len(), 2);

    let note = json!({ "title": "Plan", "content": "Buy milk", "tags": ["todo"] });
    let id = parsed(call(&all, "create_note", note).await.unwrap())["id"].clone();
    let more = json!({ "id": id, "content": "Then rest" });
    call(&all, "append_to_note", more).await.unwrap();
    let edits = json!([{ "old_str": "milk", "new_str": "bread" }]);
    let edit = json!({ "id": id, "edits": edits, "title": "New plan" });
    call(&all, "edit_note", edit).await.unwrap();
    let to_ideas = json!({ "id": id, "folder_id": ideas });
    call(&all, "move_note", to_ideas).await.unwrap();
    let (about, content) = call(&all, "read_note", json!({ "id": id })).await.unwrap();
    let about: Value = serde_json::from_str(&about).unwrap();
    assert_eq!(content.trim_end(), "Buy bread\n\nThen rest");
    assert_eq!(
        (&about["title"], &about["folder_id"], about.get("content")),
        (&json!("New plan"), &ideas, None)
    );

    // Some clients send null for what is left out.
    let search = json!({ "query": "bread", "folder_id": null, "limit": 5 });
    let (found, _) = call(&all, "search_notes", search).await.unwrap();
    assert!(found.contains("New plan"), "{found}");
    let (listed, _) = call(&all, "list_notes", json!({ "tag": "todo" }))
        .await
        .unwrap();
    assert!(listed.contains("New plan"), "{listed}");

    // The agent's program sends the file that the agent names.
    let to_send = json!({ "id": id, "description": "A dot", "after": "Buy bread" });
    let (told, _) = call(&all, "add_image", to_send).await.unwrap();
    let upload = told
        .split_whitespace()
        .find(|word| word.starts_with("http"));
    let upload = upload.unwrap().to_string();
    let mut dot = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(1, 1)
        .write_to(&mut dot, image::ImageFormat::Png)
        .unwrap();
    let dot = dot.into_inner();
    let post = async |file: &[u8]| send(client.post(&upload).body(file.to_vec())).await;
    assert_eq!(post(b"no image").await.0, StatusCode::BAD_REQUEST);
    let (status, added) = post(&dot).await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    assert_eq!(post(&dot).await.0, StatusCode::NOT_FOUND);
    let (_, content) = call(&all, "read_note", json!({ "id": id })).await.unwrap();
    let image = added["image_id"].as_str().unwrap();
    let link = format!("![A dot](asset:mindstream/{image})");
    assert!(
        content.starts_with(&format!("Buy bread\n\n{link}\n\nThen")),
        "{content}"
    );
    let look = json!({
        "name": "view_image",
        "arguments": { "id": id, "image_id": format!("asset:mindstream/{image}") },
    });
    let seen = ask(&all, "tools/call", look).await["result"]["content"][0].take();
    assert_eq!(
        (&seen["type"], &seen["mimeType"]),
        (&json!("image"), &json!("image/png"))
    );
    let made_up = json!({ "id": id, "data": "iVBORw0KGgo=" });
    assert!(call(&all, "add_image", made_up).await.is_err());
    let elsewhere = client
        .post(format!("http://127.0.0.1:{}/v1/uploads", device.port))
        .bearer_auth(&all)
        .json(&json!({ "path": "/admin" }));
    assert_eq!(send(elsewhere).await.0, StatusCode::BAD_REQUEST);

    let report = json!({ "title": "Report", "tags": ["work"], "folder_id": ideas });
    let (told, _) = call(&all, "add_pdf", report).await.unwrap();
    assert!(told.contains("curl --data-binary"), "{told}");

    let steps = json!({
        "title": "Steps",
        "folder_id": ideas,
        "tags": null,
        "nodes": [{ "id": "a", "text": "First" }, { "id": "b", "text": "Then" }],
        "edges": [{ "from": "a", "to": "b" }],
    });
    let drawing = parsed(call(&all, "create_drawing", steps).await.unwrap())["id"].clone();
    let edit = json!({ "id": drawing, "change": [{ "id": "b", "text": "Last" }] });
    call(&all, "edit_drawing", edit).await.unwrap();
    let read = call(&all, "read_note", json!({ "id": drawing })).await;
    let (read, content) = read.unwrap();
    let read: Value = serde_json::from_str(&read).unwrap();
    assert_eq!(read["drawing"]["nodes"][1]["text"], json!("Last"));
    assert_eq!((&read["editable"], content.as_str()), (&json!(true), ""));
    let edit = json!({ "id": drawing, "edits": [{ "old_str": "Last", "new_str": "x" }] });
    let refused = call(&all, "edit_note", edit).await.unwrap_err();
    assert!(refused.contains("edit_drawing"), "{refused}");

    let reader = token_with(vec![Permission::Read]).await;
    let for_reading = [
        "list_folders",
        "list_notes",
        "search_notes",
        "read_note",
        "view_image",
        "view_page",
    ];
    assert_eq!(tools(&reader).await, for_reading);
    for (secret, tool, arguments) in [
        (&all, "read_note", json!({ "id": private["id"] })),
        (&all, "delete_note", json!({ "id": private["id"] })),
        (&all, "read_note", json!({ "id": "../folders" })),
        (&all, "read_note", json!({})),
        (&all, "view_image", json!({ "id": id })),
        (
            &reader,
            "append_to_note",
            json!({ "id": id, "content": "x" }),
        ),
        (
            &reader,
            "create_note",
            json!({ "title": "x", "folder_id": agents }),
        ),
        (&reader, "delete_note", json!({ "id": id })),
    ] {
        let refused = call(secret, tool, arguments.clone()).await;
        assert!(refused.is_err(), "{tool} {arguments}: {refused:?}");
    }
    let unknown = ask(&all, "tools/call", json!({ "name": "drop_vault" })).await;
    assert_eq!(unknown["error"]["code"], json!(-32602));

    call(&all, "delete_note", json!({ "id": id }))
        .await
        .unwrap();
    assert!(call(&all, "read_note", json!({ "id": id })).await.is_err());
    serving.abort();
    std::fs::remove_dir_all(&device.environment.root).ok();
}
