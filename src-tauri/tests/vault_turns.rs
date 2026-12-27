//! Changes to the vault leave the main thread free, are made in the order they
//! arrived and are waited for when the vault closes.
use mindstream_notes_lib::db::{earlier_changes_made, in_turn, save_in_turn, Db};
use mindstream_notes_lib::error::{AppError, CommandResult};
use mindstream_notes_lib::vault_jobs::{Jobs, Saves};
use mindstream_notes_lib::{assets, collections, data, drawing, notes, tree, tree_batch};
use serde_json::{from_value, json, Value};
use std::future::Future;
use std::sync::{mpsc, Arc, Mutex};
use std::task::Poll;
use std::time::Duration;
use tauri::async_runtime::JoinHandle;
use tauri::ipc::{InvokeBody, InvokeResponse, InvokeResponseBody};
use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};
use tauri::webview::InvokeRequest;
use tauri::{App, Manager};
use yrs::{ReadTxn, Text, Transact};

fn app(
    handler: impl Fn(tauri::ipc::Invoke<MockRuntime>) -> bool + Send + Sync + 'static,
) -> App<MockRuntime> {
    mock_builder()
        .manage(Db::open(std::path::Path::new(":memory:")).unwrap())
        .manage(Jobs::default())
        .manage(Saves::default())
        .invoke_handler(handler)
        .build(mock_context(noop_assets()))
        .unwrap()
}

fn parsed<T: serde::de::DeserializeOwned>(value: Value) -> T {
    from_value(value).unwrap()
}

fn request(command: &str, body: impl Into<InvokeBody>) -> InvokeRequest {
    InvokeRequest {
        cmd: command.into(),
        callback: tauri::ipc::CallbackFn(0),
        error: tauri::ipc::CallbackFn(1),
        url: if cfg!(any(windows, target_os = "android")) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        }
        .parse()
        .unwrap(),
        body: body.into(),
        headers: Default::default(),
        invoke_key: tauri::test::INVOKE_KEY.into(),
    }
}

/// A long change that has the vault until it is told to finish. It gives up
/// after a while, so that a test whose thread waits for it fails.
fn long_change(app: &App<MockRuntime>) -> (mpsc::Sender<()>, JoinHandle<CommandResult<()>>) {
    let (start, started) = mpsc::channel();
    let (finish, finished) = mpsc::channel();
    let change = tauri::async_runtime::spawn(in_turn(app.handle().clone(), move |db| {
        db.with_conn_mut(|_| {
            start.send(()).unwrap();
            finished
                .recv_timeout(Duration::from_secs(20))
                .map_err(|_| AppError::InvalidArg("the main thread waited for it".into()))
        })
    }));
    started.recv().unwrap();
    (finish, change)
}

#[test]
fn changes_are_made_in_the_order_they_arrived_and_keep_the_vault_open() {
    let app = app(|_| false);
    let (finish, first) = long_change(&app);
    let ran = Arc::new(Mutex::new(Vec::new()));
    let step = |name: &'static str| {
        let ran = ran.clone();
        move |_: &Db| {
            ran.lock().unwrap().push(name);
            Ok(())
        }
    };
    let mut change = Box::pin(in_turn(app.handle().clone(), step("change")));
    let mut save = Box::pin(save_in_turn(app.handle().clone(), step("save")));
    let mut again = Box::pin(in_turn(app.handle().clone(), step("change again")));
    let mut sync = Box::pin(async {
        earlier_changes_made().await;
        ran.lock().unwrap().push("sync");
    });
    // One poll puts each of them in the queue.
    tauri::async_runtime::block_on(std::future::poll_fn(|cx| {
        assert!(change.as_mut().poll(cx).is_pending());
        assert!(save.as_mut().poll(cx).is_pending());
        assert!(again.as_mut().poll(cx).is_pending());
        assert!(sync.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    }));
    let services = app.state::<Jobs>().pause().unwrap();
    assert!(services.wait(Duration::ZERO).is_err());
    let saves = app.state::<Saves>().pause().unwrap();
    assert!(saves.wait(Duration::ZERO).is_err());

    // Last in line first, to show that the queue decides.
    let again = tauri::async_runtime::spawn(again);
    let save = tauri::async_runtime::spawn(save);
    let change = tauri::async_runtime::spawn(change);
    finish.send(()).unwrap();
    tauri::async_runtime::block_on(async {
        for done in [first, change, save, again] {
            assert!(done.await.unwrap().is_ok());
        }
        sync.await;
    });
    assert_eq!(
        *ran.lock().unwrap(),
        ["change", "save", "change again", "sync"]
    );
    services.wait(Duration::ZERO).unwrap();
    saves.wait(Duration::ZERO).unwrap();
}

/// A closing vault stops its services, then the windows send their last
/// saves, and only then does it take no more of those either.
#[test]
fn an_editor_saves_after_the_services_stopped() {
    let app = app(tauri::generate_handler![
        notes::create_note,
        notes::save_note,
        notes::purge_note,
    ]);
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command: &str, body: Value| -> Result<Value, Value> {
        tauri::test::get_ipc_response(&window, request(command, body))
            .map(|answer| answer.deserialize().unwrap())
    };
    let note = call("create_note", json!({ "input": { "title": "Open" } })).unwrap();
    let services = app.state::<Jobs>().pause().unwrap();
    services.wait(Duration::ZERO).unwrap();
    assert!(call("purge_note", json!({ "id": note["id"] })).is_err());
    let save = |body: &str| {
        call(
            "save_note",
            json!({ "input": { "id": note["id"], "body": body } }),
        )
    };
    assert_eq!(save("the last words").unwrap()["body"], "the last words");

    let saves = app.state::<Saves>().pause().unwrap();
    saves.wait(Duration::ZERO).unwrap();
    assert!(save("too late").is_err());
    let saved = app
        .state::<Db>()
        .with_conn(|c| notes::load(c, note["id"].as_str().unwrap()));
    assert_eq!(saved.unwrap().body, "the last words");
}

/// The window's thread hands its quick changes over while a long one has the
/// vault, and they are all made once it ends.
#[test]
fn quick_changes_do_not_hold_up_the_window() {
    let app = app(tauri::generate_handler![
        collections::create_collection,
        collections::update_collection,
        drawing::drawing_save_ink_state,
        notes::create_note,
        notes::restore_note,
        notes::save_note,
        notes::save_note_bytes,
        notes::trash_note,
    ]);
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let db = app.state::<Db>();
    let (folder, ids) = db
        .with_conn(|c| {
            let folder = collections::create(c, parsed(json!({ "name": "Folder" })))?;
            let mut ids = Vec::new();
            for title in ["Typed", "Large", "Trashed", "Restored", "Ink"] {
                let kind = if title == "Ink" { "ink" } else { "markdown" };
                let input = parsed(json!({ "title": title, "note_kind": kind }));
                ids.push(notes::create(c, input)?.summary.id);
            }
            notes::trash(c, &ids[3])?;
            Ok((folder.id, ids))
        })
        .unwrap();

    let text = yrs::Doc::new();
    text.get_or_insert_text("t")
        .insert(&mut text.transact_mut(), 0, "typed");
    let state = text
        .transact()
        .encode_state_as_update_v1(&Default::default());
    let metadata = json!({ "id": ids[1], "body": "large" }).to_string();
    let mut bytes = (metadata.len() as u32).to_le_bytes().to_vec();
    bytes.extend(metadata.into_bytes());
    bytes.extend(&state);

    let (finish, long) = long_change(&app);
    let (answer, answers) = mpsc::channel();
    let send = |command: &str, body: InvokeBody| {
        let answer = answer.clone();
        window.as_ref().clone().on_message(
            request(command, body),
            Box::new(move |_, command, response, _, _| {
                answer.send((command, response)).unwrap();
            }),
        );
    };
    let sent = [
        (
            "save_note",
            json!({ "input": { "id": ids[0], "body": "typed" } }).into(),
        ),
        ("save_note_bytes", bytes.into()),
        ("trash_note", json!({ "id": ids[2] }).into()),
        ("restore_note", json!({ "id": ids[3] }).into()),
        (
            "drawing_save_ink_state",
            json!({ "noteId": ids[4], "yrsState": state }).into(),
        ),
        (
            "create_note",
            json!({ "input": { "title": "New note" } }).into(),
        ),
        (
            "create_collection",
            json!({ "input": { "name": "New folder" } }).into(),
        ),
        (
            "update_collection",
            json!({ "input": { "id": folder, "name": "Renamed" } }).into(),
        ),
    ];
    let count = sent.len();
    for (command, body) in sent {
        send(command, body);
    }
    assert!(answers.try_recv().is_err());
    finish.send(()).unwrap();
    assert!(tauri::async_runtime::block_on(long).unwrap().is_ok());
    for _ in 0..count {
        let (command, response) = answers.recv().unwrap();
        assert!(matches!(response, InvokeResponse::Ok(_)), "{command}");
    }

    db.with_conn(|c| {
        assert_eq!(notes::load(c, &ids[0])?.body, "typed");
        assert_eq!(notes::load(c, &ids[1])?.body, "large");
        assert_eq!(notes::load_yrs_state(c, &ids[1])?, state);
        assert!(notes::load(c, &ids[2])?.summary.trashed);
        assert!(!notes::load(c, &ids[3])?.summary.trashed);
        assert_eq!(notes::load_yrs_state(c, &ids[4])?, state);
        assert!(notes::list(c, false)?.iter().any(|n| n.title == "New note"));
        let folders = collections::list(c)?;
        assert!(folders.iter().any(|f| f.name == "New folder"));
        assert!(folders.iter().any(|f| f.name == "Renamed"));
        Ok(())
    })
    .unwrap();
}

/// The commands that left the main thread, called as the window calls them.
#[test]
fn moved_commands_answer_the_window() {
    let app = app(tauri::generate_handler![
        assets::fetch_drawing_asset,
        assets::upload_drawing_asset,
        collections::create_collection,
        collections::delete_collection,
        data::empty_trash,
        notes::create_note,
        notes::purge_note,
        tree::load_tree,
        tree_batch::move_many,
        tree_batch::purge_many,
        tree_batch::restore_many,
        tree_batch::trash_many,
    ]);
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command: &str, body: Value| -> Value {
        match tauri::test::get_ipc_response(&window, request(command, body)) {
            Ok(InvokeResponseBody::Json(json)) => serde_json::from_str(&json).unwrap(),
            Ok(InvokeResponseBody::Raw(bytes)) => serde_json::from_slice(&bytes).unwrap(),
            Err(err) => panic!("{command}: {err}"),
        }
    };
    let create = |title: &str| {
        let note = call("create_note", json!({ "input": { "title": title } }));
        note["id"].as_str().unwrap().to_owned()
    };
    let own = || {
        let tree = call("load_tree", json!({}));
        let mut titles: Vec<String> = tree["notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|note| note["trashed"] != true)
            .filter_map(|note| Some(note["title"].as_str()?.to_owned()))
            .filter(|title| title.starts_with("My "))
            .collect();
        titles.sort();
        titles
    };

    let folder = call(
        "create_collection",
        json!({ "input": { "name": "Folder" } }),
    );
    let folder = folder["id"].as_str().unwrap();
    let ids = ["My a", "My b", "My c", "My d"].map(create);
    let item = |n: usize| json!({ "kind": "note", "id": ids[n] });

    let image = call(
        "upload_drawing_asset",
        json!({ "input": { "owning_note_id": ids[3], "mime_type": "image/png", "bytes": [1, 2] } }),
    );
    let fetched = call(
        "fetch_drawing_asset",
        json!({ "noteId": ids[3], "id": image["id"] }),
    );
    assert_eq!(fetched["bytes"], json!([1, 2]));

    let moved = json!({ "items": [item(0)], "targetCollectionId": folder });
    assert_eq!(call("move_many", moved)["notes"], 1);
    let both = json!({ "items": [item(1), item(2)] });
    assert_eq!(call("trash_many", both.clone())["notes"], 2);
    assert_eq!(own(), ["My a", "My d"]);
    assert_eq!(call("restore_many", both.clone())["notes"], 2);
    assert_eq!(own(), ["My a", "My b", "My c", "My d"]);

    call("trash_many", both);
    assert_eq!(
        call("purge_many", json!({ "items": [item(1)] }))["notes"],
        1
    );
    assert_eq!(call("empty_trash", json!({}))["notes"], 1);
    call("purge_note", json!({ "id": ids[3] }));
    call("delete_collection", json!({ "id": folder }));
    assert!(own().is_empty());
}
