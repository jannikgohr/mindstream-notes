//! The backend job path end to end, against the shipped handwriting
//! component and a local mock server: the event handler queues a job, its
//! `prepare` builds a request that passes the origin check, the host sends it
//! with the API key it fills in, and the continuation stores the reply.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;

use mindstream_storage_core::{handwriting, plugin_jobs, yrs_doc};
use rusqlite::params;
use serde_json::{json, Value};

use super::*;
use crate::db::open_memory_for_tests;
use crate::plugins::{discovery, ink_subject, run_plugin_script_with_effects, ScriptCall};

const ID: &str = "com.mindstream.handwriting";

struct Captured {
    request_line: String,
    headers: Vec<(String, String)>,
    body: String,
}

/// Answers one request with `response` and hands back what it received.
fn mock_server(response: String) -> (String, mpsc::Receiver<Captured>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        reader.read_line(&mut request_line).unwrap();
        let mut headers = Vec::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            let (name, value) = line.split_once(": ").unwrap();
            headers.push((name.to_ascii_lowercase(), value.to_string()));
        }
        let length = headers
            .iter()
            .find(|(n, _)| n == "content-length")
            .map_or(0, |(_, v)| v.parse().unwrap());
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let mut stream = stream;
        stream.write_all(response.as_bytes()).unwrap();
        tx.send(Captured {
            request_line: request_line.trim_end().into(),
            headers,
            body: String::from_utf8(body).unwrap(),
        })
        .unwrap();
    });
    (url, rx)
}

fn http(status: &str, extra: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn plugin() -> discovery::DiscoveredPlugin {
    discovery::discover_builtins()
        .into_iter()
        .find(|p| p.id == ID)
        .expect("embedded handwriting plugin")
}

fn call(
    plugin: &discovery::DiscoveredPlugin,
    export: &str,
    input: Value,
    ink: Option<runtime::host::InkSubject>,
) -> (Value, runtime::host::CallEffects) {
    run_plugin_script_with_effects(
        &plugin.files,
        &plugin.manifest,
        ScriptCall {
            granted: plugin.manifest.permission_strings(),
            export: export.into(),
            input,
            notes: Default::default(),
            data_root: None,
            cancel: runtime::cancel::CancelToken::new(),
            ink,
            active_recognizer: true,
            note_data: None,
            note_index: Vec::new(),
            verified_entry: plugin.entry_bytes.clone(),
            cache_dir: None,
        },
    )
    .unwrap()
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

#[test]
fn a_changed_page_is_read_by_the_model_and_its_text_stored() {
    let plugin = plugin();
    let db = open_memory_for_tests();
    let reply =
        json!({ "choices": [{ "message": { "role": "assistant", "content": "Buy milk" } }] });
    let (server, received) = mock_server(http("200 OK", "", &reply.to_string()));
    let endpoint = format!("{server}/v1");
    let settings = json!({ "endpoint": endpoint, "model": "vision", "api-key": true });

    let note = db
        .with_conn(|c| {
            let note = crate::notes::create(
                c,
                crate::notes::CreateNote {
                    title: Some("ink".into()),
                    body: Some(String::new()),
                    parent_collection_id: None,
                    note_kind: Some(crate::notes::NoteKind::Ink),
                    tags: Vec::new(),
                    plugin_data: None,
                    folio: false,
                },
            )?;
            let state = yrs_doc::ink_note_for_tests(&[
                ("a", vec![vec![(10.0, 10.0), (80.0, 40.0)]]),
                ("b", vec![]),
            ]);
            c.execute(
                "UPDATE notes SET yrs_state = ?2 WHERE id = ?1",
                params![note.summary.id, state],
            )?;
            handwriting::recognizer_enabled(c, ID)?;
            Ok(note.summary.id)
        })
        .unwrap();

    // The event queues one job, for the page with strokes.
    let subject = db
        .with_conn(|c| ink_subject(c, ID, (note.clone(), None)))
        .unwrap();
    let (_, effects) = call(
        &plugin,
        "noteChanged",
        json!({ "noteId": note, "kind": "ink", "revision": 1, "settings": settings }),
        Some(subject),
    );
    assert_eq!(effects.jobs.len(), 1);
    let job = &effects.jobs[0];
    assert_eq!(job.page_id.as_deref(), Some("a"));

    let new_job = plugin_jobs::NewJob {
        dedupe_key: job.dedupe_key.clone(),
        payload: job.payload.clone(),
        prepare: job.prepare.clone(),
        continuation: job.continuation.clone(),
        note_id: job.note_id.clone(),
        page_id: job.page_id.clone(),
    };
    let claimed = db
        .with_conn_mut(|c| {
            assert!(plugin_jobs::queue(c, ID, &[new_job], 1)?);
            Ok(plugin_jobs::claim(c, ID, 1)?.unwrap())
        })
        .unwrap();
    let payload: Value = serde_json::from_str(&claimed.payload).unwrap();

    // Its prepare builds a request to the endpoint's origin.
    let subject = db
        .with_conn(|c| ink_subject(c, ID, (note.clone(), Some("a".into()))))
        .unwrap();
    let (output, _) = call(
        &plugin,
        &claimed.prepare,
        json!({ "payload": payload, "settings": settings }),
        Some(subject),
    );
    let request::Prepared::Send { request, context } =
        request::check(&output, Some(&endpoint)).unwrap()
    else {
        panic!("prepare asked for no request");
    };
    // The same request after the user points the setting elsewhere is refused.
    assert_eq!(
        request::check(&output, Some("http://elsewhere.example/v1")),
        Err(request::CHANGED.into())
    );

    let headers = fill_headers(&request, |key| {
        Ok((key == "api-key").then(|| "sk-test".to_string()))
    })
    .unwrap();
    let response = block_on(send(&request, headers)).unwrap();
    let captured = received.recv().unwrap();
    assert_eq!(captured.request_line, "POST /v1/chat/completions HTTP/1.1");
    assert!(captured
        .headers
        .contains(&("authorization".into(), "Bearer sk-test".into())));
    let body: Value = serde_json::from_str(&captured.body).unwrap();
    assert_eq!(body["model"], "vision");
    let image = body["messages"][1]["content"][1]["image_url"]["url"]
        .as_str()
        .unwrap();
    assert!(
        image.starts_with("data:image/png;base64,iVBORw0KGgo"),
        "{image}"
    );

    // The continuation stores the reply under the signature that was drawn.
    let subject = db
        .with_conn(|c| ink_subject(c, ID, (note.clone(), Some("a".into()))))
        .unwrap();
    let (_, effects) = call(
        &plugin,
        &claimed.continuation,
        json!({ "payload": payload, "context": context, "response": response.to_json(), "settings": settings }),
        Some(subject),
    );
    assert_eq!(effects.texts.len(), 1);
    let write = &effects.texts[0];
    let sheet = db
        .with_conn_mut(|c| {
            let outcome = handwriting::set_recognized_text(
                c,
                ID,
                &write.note_id,
                &write.page_id,
                &write.signature,
                &write.text,
            )?;
            assert_eq!(outcome, handwriting::WriteOutcome::Written);
            Ok(handwriting::sheet(c, &note)?)
        })
        .unwrap();
    assert_eq!(sheet[0].status, handwriting::PageStatus::Current);
    assert_eq!(sheet[0].text.as_deref(), Some("Buy milk"));

    // Its own write changed the note; the next event finds nothing to read.
    let subject = db
        .with_conn(|c| ink_subject(c, ID, (note.clone(), None)))
        .unwrap();
    let (_, effects) = call(
        &plugin,
        "noteChanged",
        json!({ "noteId": note, "kind": "ink", "revision": 2, "settings": settings }),
        Some(subject),
    );
    assert!(effects.jobs.is_empty());
}

#[test]
fn an_unconfigured_plugin_queues_nothing() {
    let plugin = plugin();
    let subject = runtime::host::InkSubject {
        note_id: "n".into(),
        page_id: None,
        note: None,
    };
    let (_, effects) = call(
        &plugin,
        "noteChanged",
        json!({ "noteId": "n", "settings": { "model": "vision" } }),
        Some(subject),
    );
    assert!(effects.jobs.is_empty());
}

fn post(url: &str) -> request::Request {
    request::Request {
        method: "POST".into(),
        url: url.into(),
        content_type: None,
        accept: None,
        headers: Vec::new(),
        body: Some("{}".into()),
        timeout_ms: None,
    }
}

#[test]
fn a_redirect_is_returned_not_followed() {
    let (server, received) = mock_server(http(
        "302 Found",
        "location: http://elsewhere.example/\r\n",
        "",
    ));
    let response = block_on(send(&post(&format!("{server}/x")), Vec::new())).unwrap();
    received.recv().unwrap();
    assert_eq!(response.status, 302);
}

#[test]
fn an_oversized_response_is_a_size_error() {
    let big = "x".repeat(request::MAX_RESPONSE_BYTES + 1);
    let (server, received) = mock_server(http("200 OK", "", &big));
    let error = block_on(send(&post(&format!("{server}/x")), Vec::new())).unwrap_err();
    received.recv().unwrap();
    assert_eq!(error.kind, "size");
}

#[test]
fn an_unreachable_server_is_a_transport_error() {
    // A port that was free a moment ago refuses the connection.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let error = block_on(send(
        &post(&format!("http://127.0.0.1:{port}/x")),
        Vec::new(),
    ))
    .unwrap_err();
    assert_eq!(error.kind, "transport");
}

#[test]
fn a_request_that_fails_with_the_app_hidden_was_cut_off() {
    let failed = || std::future::ready(Err::<(), _>("reset"));
    let app = Background::new();
    assert_eq!(block_on(app.cut_off(failed())), (Err("reset"), false));

    app.set(true);
    assert_eq!(block_on(app.cut_off(failed())), (Err("reset"), true));
    let answered = std::future::ready(Ok::<_, &str>(()));
    assert_eq!(block_on(app.cut_off(answered)), (Ok(()), false));

    // Android may report the cut only once the app is back.
    app.set(false);
    let away = async {
        app.set(true);
        app.set(false);
        failed().await
    };
    assert_eq!(block_on(app.cut_off(away)), (Err("reset"), true));
    assert_eq!(block_on(app.cut_off(failed())), (Err("reset"), false));
}

#[test]
fn unset_settings_leave_their_headers_out() {
    let mut request = post("http://h/x");
    request.headers = vec![request::SettingHeader {
        header: "authorization".into(),
        from_setting: "api-key".into(),
        prefix: "Bearer ".into(),
    }];
    assert!(fill_headers(&request, |_| Ok(None)).unwrap().is_empty());
    assert!(fill_headers(&request, |_| Ok(Some(String::new())))
        .unwrap()
        .is_empty());
}

/// Block capitals as pen strokes, each letter in a 60 × 100 box.
#[test]
fn a_key_the_server_echoes_is_redacted_from_the_job_error() {
    let message = "the server answered 401: invalid key dev\"key";
    assert_eq!(
        redact(message, &["dev\"key".into(), String::new()]),
        "the server answered 401: invalid key [redacted]"
    );
}

#[test]
fn a_malformed_key_stays_out_of_the_error() {
    let error = block_on(send(
        &post("http://127.0.0.1:9/x"),
        vec![("authorization".into(), "Bearer sk-live-123\nx: 1".into())],
    ))
    .unwrap_err();
    assert!(!error.message.contains("sk-live-123"), "{}", error.message);
}

fn block_letters(word: &str) -> Vec<Vec<(f32, f32)>> {
    let mut strokes = Vec::new();
    for (i, letter) in word.chars().enumerate() {
        let x = 100.0 + i as f32 * 90.0;
        let p = |dx: f32, dy: f32| (x + dx, 100.0 + dy);
        let line = |a: (f32, f32), b: (f32, f32)| {
            (0..=10)
                .map(|t| {
                    let t = t as f32 / 10.0;
                    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
                })
                .collect::<Vec<_>>()
        };
        let segments: Vec<((f32, f32), (f32, f32))> = match letter {
            'H' => vec![
                (p(0., 0.), p(0., 100.)),
                (p(60., 0.), p(60., 100.)),
                (p(0., 50.), p(60., 50.)),
            ],
            'E' => vec![
                (p(0., 0.), p(0., 100.)),
                (p(0., 0.), p(60., 0.)),
                (p(0., 50.), p(45., 50.)),
                (p(0., 100.), p(60., 100.)),
            ],
            'L' => vec![(p(0., 0.), p(0., 100.)), (p(0., 100.), p(60., 100.))],
            'O' => vec![
                (p(0., 0.), p(60., 0.)),
                (p(60., 0.), p(60., 100.)),
                (p(60., 100.), p(0., 100.)),
                (p(0., 100.), p(0., 0.)),
            ],
            'T' => vec![(p(0., 0.), p(60., 0.)), (p(30., 0.), p(30., 100.))],
            'I' => vec![(p(30., 0.), p(30., 100.))],
            _ => vec![],
        };
        strokes.extend(segments.into_iter().map(|(a, b)| line(a, b)));
    }
    strokes
}

/// Against a real model server. Run with
/// `MINDSTREAM_HANDWRITING_ENDPOINT=http://host:11434/v1 MINDSTREAM_HANDWRITING_MODEL=qwen2.5vl:7b
/// cargo test --lib real_model -- --ignored --nocapture`, plus
/// `MINDSTREAM_HANDWRITING_KEY` for a server that needs one.
#[test]
#[ignore = "needs a model server"]
fn real_model_reads_block_letters() {
    let endpoint = std::env::var("MINDSTREAM_HANDWRITING_ENDPOINT").unwrap();
    let model = std::env::var("MINDSTREAM_HANDWRITING_MODEL").unwrap();
    let key = std::env::var("MINDSTREAM_HANDWRITING_KEY").ok();
    let plugin = plugin();
    let db = open_memory_for_tests();
    let note = db
        .with_conn(|c| {
            let note = crate::notes::create(
                c,
                crate::notes::CreateNote {
                    title: Some("ink".into()),
                    body: Some(String::new()),
                    parent_collection_id: None,
                    note_kind: Some(crate::notes::NoteKind::Ink),
                    tags: Vec::new(),
                    plugin_data: None,
                    folio: false,
                },
            )?;
            let state = yrs_doc::ink_note_for_tests(&[("a", block_letters("HELLO"))]);
            c.execute(
                "UPDATE notes SET yrs_state = ?2 WHERE id = ?1",
                params![note.summary.id, state],
            )?;
            handwriting::recognizer_enabled(c, ID)?;
            Ok(note.summary.id)
        })
        .unwrap();
    let settings = json!({ "endpoint": endpoint, "model": model });
    let payload = json!({ "noteId": note, "pageId": "a" });
    let subject = db
        .with_conn(|c| ink_subject(c, ID, (note.clone(), Some("a".into()))))
        .unwrap();
    let (output, _) = call(
        &plugin,
        "prepare",
        json!({ "payload": payload, "settings": settings }),
        Some(subject.clone()),
    );
    let request::Prepared::Send { request, context } =
        request::check(&output, Some(&endpoint)).unwrap()
    else {
        panic!("prepare asked for no request");
    };
    let headers = fill_headers(&request, |_| Ok(key.clone())).unwrap();
    let response = block_on(send(&request, headers)).unwrap();
    eprintln!("status {}: {}", response.status, response.body);
    let (_, effects) = call(
        &plugin,
        "recognized",
        json!({ "payload": payload, "context": context, "response": response.to_json(), "settings": settings }),
        Some(subject),
    );
    let text = &effects.texts[0].text;
    eprintln!("recognized: {text:?}");
    assert!(text.to_uppercase().contains("HELLO"), "{text}");
}
