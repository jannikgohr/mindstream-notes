//! A sync asks the server for its protocol level before anything else, and
//! sends nothing to a server on another level.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use etebase::utils::randombytes;
use serde::Serialize;

use super::*;
use crate::db::open_memory_for_tests;

const INFO: &str = "/api/v1/mindstream/info/";

/// What the fake server answers `/mindstream/info/` with.
enum Info {
    Protocol(u32),
    Status(u16, &'static str),
    HangUp,
}

/// A server that answers the info request, takes any signup, refuses
/// everything else, and writes down every request it was sent.
fn fake_server(info: Info) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut parts = line.split_whitespace();
            let request = format!("{} {}", parts.next().unwrap(), parts.next().unwrap());
            let mut length = 0;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                if header.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = header.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().unwrap();
                    }
                }
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            log.lock().unwrap().push(request.clone());

            let (status, body) = if request == format!("GET {INFO}") {
                match info {
                    Info::Protocol(level) => (
                        200,
                        format!(
                            r#"{{"server":"mindstream-server","version":"9.9.9","protocol":{level},"signup":"open"}}"#
                        )
                        .into_bytes(),
                    ),
                    Info::Status(status, body) => (status, body.as_bytes().to_vec()),
                    Info::HangUp => continue,
                }
            } else if request.ends_with("/authentication/signup/") {
                (200, signed_up())
            } else {
                (500, b"not in this test".to_vec())
            };
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    (url, seen)
}

/// The answer to a signup. The account only keeps the user and the token.
fn signed_up() -> Vec<u8> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct User {
        username: &'static str,
        email: &'static str,
        pubkey: Vec<u8>,
        encrypted_content: Vec<u8>,
    }
    #[derive(Serialize)]
    struct Response {
        token: &'static str,
        user: User,
    }
    rmp_serde::to_vec_named(&Response {
        token: "token",
        user: User {
            username: "ann",
            email: "ann@example.com",
            pubkey: vec![0; 32],
            encrypted_content: vec![0; 32],
        },
    })
    .unwrap()
}

/// A signed-in device, and what the sync it starts sends to the server.
fn sync_against(info: Info) -> (Result<SyncDelta, RunError>, Vec<String>) {
    let (url, seen) = fake_server(info);
    let client = etebase::Client::new_with_format("protocol-test", &url, format::SPACE_FORMAT);
    let account = Account::signup_key(
        client.unwrap(),
        &etebase::User::new("ann", "ann@example.com"),
        &randombytes(32),
    )
    .unwrap();
    seen.lock().unwrap().clear();
    let db = open_memory_for_tests();
    let result = check_and_run(&db, &account, &url, Some("ann"), None);
    let requests = seen.lock().unwrap().clone();
    (result, requests)
}

fn refusal(result: Result<SyncDelta, RunError>) -> Option<String> {
    match result {
        Err(RunError::Failed(err)) => CommandError::from(err).reason,
        Err(RunError::Unreachable(detail)) => panic!("unreachable: {detail}"),
        Ok(_) => panic!("the sync went through"),
    }
}

#[test]
fn a_server_on_another_protocol_level_is_sent_nothing() {
    for (info, reason) in [
        (Info::Protocol(1), "server_protocol_too_old"),
        (Info::Protocol(3), "server_protocol_too_new"),
        (Info::Status(404, "Not found"), "not_a_mindstream_server"),
        (
            Info::Status(200, "<html>hello</html>"),
            "not_a_mindstream_server",
        ),
    ] {
        let (result, requests) = sync_against(info);
        assert_eq!(refusal(result).as_deref(), Some(reason));
        assert_eq!(requests, [format!("GET {INFO}")], "{reason}");
    }
}

#[test]
fn a_server_on_this_apps_level_is_synced_with() {
    let (result, requests) = sync_against(Info::Protocol(2));
    // The fake server refuses the sync's own requests. That they were sent
    // is what this test is about.
    assert!(matches!(result, Err(RunError::Failed(_))));
    assert_eq!(requests[0], format!("GET {INFO}"));
    assert!(requests.len() > 1, "the sync stopped after the check");
}

#[test]
fn a_server_that_does_not_answer_is_offline() {
    let (result, requests) = sync_against(Info::HangUp);
    assert!(matches!(result, Err(RunError::Unreachable(_))));
    assert_eq!(requests, [format!("GET {INFO}")]);
}
