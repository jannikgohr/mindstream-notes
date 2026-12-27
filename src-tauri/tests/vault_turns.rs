//! Changes that left the main thread are still made in the order they arrived,
//! before the quick ones that came after them on it.
use mindstream_notes_lib::db::{in_turn, turn, Db};
use mindstream_notes_lib::vault_jobs::Jobs;
use mindstream_notes_lib::{assets, collections, data, notes, tree, tree_batch};
use serde_json::{json, Value};
use std::future::Future;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use tauri::ipc::InvokeResponseBody;
use tauri::test::{mock_builder, mock_context, noop_assets};
use tauri::Manager;

#[test]
fn changes_are_made_in_the_order_they_arrived_and_keep_the_vault_open() {
    let app = mock_builder()
        .manage(Db::open(std::path::Path::new(":memory:")).unwrap())
        .manage(Jobs::default())
        .build(mock_context(noop_assets()))
        .unwrap();
    let ran = Arc::new(Mutex::new(Vec::new()));
    let (start, started) = mpsc::channel();
    let (finish, finished) = mpsc::channel();
    let first = {
        let ran = ran.clone();
        tauri::async_runtime::spawn(in_turn(app.handle().clone(), move |_| {
            start.send(()).unwrap();
            finished.recv().unwrap();
            ran.lock().unwrap().push("first");
            Ok(())
        }))
    };
    started.recv().unwrap();
    let mut second = {
        let ran = ran.clone();
        Box::pin(in_turn(app.handle().clone(), move |_| {
            ran.lock().unwrap().push("second");
            Ok(())
        }))
    };
    // One poll puts it in the queue.
    tauri::async_runtime::block_on(std::future::poll_fn(|cx| {
        assert!(second.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    }));
    let closing = app.state::<Jobs>().pause().unwrap();
    assert!(closing.wait(Duration::ZERO).is_err());
    drop(closing);

    let second = tauri::async_runtime::spawn(second);
    finish.send(()).unwrap();
    {
        let _turn = turn();
        ran.lock().unwrap().push("third, on the main thread");
    }
    tauri::async_runtime::block_on(async {
        assert!(first.await.unwrap().is_ok());
        assert!(second.await.unwrap().is_ok());
    });
    assert_eq!(
        *ran.lock().unwrap(),
        ["first", "second", "third, on the main thread"]
    );
    app.state::<Jobs>()
        .pause()
        .unwrap()
        .wait(Duration::ZERO)
        .unwrap();
}

/// The commands that left the main thread, called as the window calls them.
#[test]
fn moved_commands_answer_the_window() {
    let app = mock_builder()
        .manage(Db::open(std::path::Path::new(":memory:")).unwrap())
        .manage(Jobs::default())
        .invoke_handler(tauri::generate_handler![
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
        ])
        .build(mock_context(noop_assets()))
        .unwrap();
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command: &str, body: Value| -> Value {
        let request = tauri::webview::InvokeRequest {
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
        };
        match tauri::test::get_ipc_response(&window, request) {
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
