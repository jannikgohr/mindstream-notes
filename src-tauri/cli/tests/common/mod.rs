//! Runs the built `mindstream` on data of its own.
// Each test file uses its own part of this.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Lines, Write};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Output, Stdio};
use std::thread::JoinHandle;

use mindstream_host::environment::{Environment, Kind};
use mindstream_host::profiles;
use mindstream_host::sync::Vault;
use mindstream_host::vault::OpenVault;
use mindstream_storage_core::collections::CreateCollection;
use mindstream_storage_core::vault_api::{self, VaultRequest};
use mindstream_sync_core::session::Session;
use mindstream_sync_core::sharing::{invite_collection, InviteCollectionInput, ShareAccessLevel};
use serde_json::{json, Value};

pub struct Device(tempfile::TempDir);

impl Device {
    pub fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mindstream"));
        command
            .args(args)
            .env("MINDSTREAM_ROOT_DIR", self.path().join("root"))
            .env_remove("MINDSTREAM_VAULT")
            .env_remove("MINDSTREAM_TOKEN");
        command
    }

    /// Run to the end with `input` on standard input.
    pub fn run_with(&self, args: &[&str], input: &str) -> Output {
        let mut child = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A command that reads nothing may be gone by now.
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        child.wait_with_output().unwrap()
    }

    /// The JSON a command that succeeds prints.
    pub fn json_with(&self, args: &[&str], input: &str) -> Value {
        let output = self.run_with(&[&["--json"], args].concat(), input);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {error}");
        serde_json::from_slice(&output.stdout).unwrap_or_default()
    }

    pub fn json(&self, args: &[&str]) -> Value {
        self.json_with(args, "")
    }

    /// What a command that fails says.
    pub fn refusal(&self, args: &[&str]) -> String {
        let output = self.run_with(args, "");
        assert!(!output.status.success(), "{args:?} went through");
        String::from_utf8(output.stderr).unwrap()
    }
}

/// `mindstream serve`, told to stop when dropped.
pub struct Serving {
    child: Child,
    log: Option<JoinHandle<String>>,
    pub url: String,
}

impl Device {
    /// Serve the vault the commands work on, from when its API listens.
    pub fn serve(&self) -> Serving {
        let mut child = self
            .command(&["serve", "--port", "0"])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let mut before = String::new();
        let url = loop {
            let line = lines.next().unwrap_or_else(|| panic!("{before}")).unwrap();
            if let Some((_, url)) = line.split_once("listening on ") {
                break url.to_string();
            }
            before += &format!("{line}\n");
        };
        // Read on, or the program stops at a full pipe.
        let log = std::thread::spawn(move || {
            lines
                .map_while(Result::ok)
                .fold(before, |log, line| log + &line + "\n")
        });
        Serving {
            child,
            log: Some(log),
            url,
        }
    }
}

impl Serving {
    pub fn call(&self, method: &str, path: &str, token: &str, body: Value) -> (u16, Value) {
        let answer = reqwest::blocking::Client::new()
            .request(method.parse().unwrap(), format!("{}{path}", self.url))
            .bearer_auth(token)
            .json(&body)
            .send()
            .unwrap();
        (answer.status().as_u16(), answer.json().unwrap())
    }

    /// Stop it as a service manager does, and give what it logged.
    #[cfg(unix)]
    pub fn stop(mut self) -> String {
        let id = self.child.id().to_string();
        Command::new("kill").arg(id).status().unwrap();
        assert!(self.child.wait().unwrap().success());
        self.log.take().unwrap().join().unwrap()
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `mindstream mcp`, spoken to as an agent's program does.
pub struct Mcp {
    child: Child,
    answers: Lines<BufReader<ChildStdout>>,
}

impl Device {
    pub fn mcp(&self, serving: &Serving, token: &str) -> Mcp {
        let (_, port) = serving.url.rsplit_once(':').unwrap();
        let mut child = self
            .command(&["mcp", "--port", port])
            .env("MINDSTREAM_TOKEN", token)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let answers = BufReader::new(child.stdout.take().unwrap()).lines();
        Mcp { child, answers }
    }
}

impl Mcp {
    pub fn send(&mut self, line: &str) {
        let stdin = self.child.stdin.as_mut().unwrap();
        stdin.write_all(format!("{line}\n").as_bytes()).unwrap();
    }

    pub fn answer(&mut self) -> Value {
        let line = self.answers.next().unwrap().unwrap();
        serde_json::from_str(&line).unwrap()
    }

    pub fn ask(&mut self, method: &str, params: Value) -> Value {
        let request = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params });
        self.send(&request.to_string());
        let answer = self.answer();
        assert_eq!(answer["id"], json!(7));
        answer
    }

    /// The texts a tool answers with, or the one that says what went wrong.
    pub fn tool(&mut self, name: &str, arguments: Value) -> Result<Vec<String>, String> {
        let params = json!({ "name": name, "arguments": arguments });
        let result = self.ask("tools/call", params)["result"].take();
        let texts = result["content"].as_array().unwrap().iter();
        let mut texts: Vec<_> = texts
            .map(|content| content["text"].as_str().unwrap().to_string())
            .collect();
        if result["isError"] == json!(true) {
            return Err(texts.remove(0));
        }
        Ok(texts)
    }

    /// It ends when its input does.
    pub fn close(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().unwrap().success());
    }
}

const PASSWORD: &str = "a long enough password";

impl Device {
    /// Make an account and sign in, with the session's key in a file.
    pub fn sign_up(&self) -> String {
        let server = std::env::var("MINDSTREAM_TEST_SERVER_URL").unwrap();
        let name = format!("u{}", &uuid::Uuid::new_v4().simple().to_string()[..16]);
        let email = format!("{name}@example.com");
        let key_file = self.path().join("session.key");
        let account = ["--server", &server, "--username", &name, "--email", &email];
        let key = ["--key-file", key_file.to_str().unwrap()];
        self.json_with(&[&["signup"], &account[..], &key[..]].concat(), PASSWORD);
        name
    }

    /// The vault the commands work on, opened here.
    pub fn open(&self) -> OpenVault {
        let root = std::fs::canonicalize(self.path().join("root")).unwrap();
        let id = profiles::load(&root).unwrap().unwrap().active;
        let environment = Environment {
            kind: Kind::Test,
            root,
            credential_service: "disposable-service".into(),
        };
        OpenVault::open(&environment, &id).unwrap()
    }
}

/// Somebody with notes, who uses the app. The vault is open only while it is
/// used, as the commands cannot open it then.
pub struct Owner {
    pub device: Device,
}

impl Owner {
    pub fn new() -> Self {
        let device = Device::new();
        device.sign_up();
        Self { device }
    }

    pub fn request(&self, request: VaultRequest) -> Value {
        let vault = self.device.open();
        vault
            .db()
            .with_conn_mut(|conn| vault_api::dispatch(conn, request))
            .unwrap()
    }

    pub fn folder(&self, name: &str) -> String {
        let input = CreateCollection {
            name: name.into(),
            parent_collection_id: None,
        };
        let folder = self.request(VaultRequest::CreateCollection { input });
        folder["id"].as_str().unwrap().into()
    }

    pub fn note(&self, folder: Option<&str>, title: &str, body: &str) -> String {
        let input = serde_json::from_value(json!({
            "title": title, "body": body, "parent_collection_id": folder, "folio": true,
        }))
        .unwrap();
        let note = self.request(VaultRequest::CreateNote {
            input,
            source_note_id: None,
        });
        note["id"].as_str().unwrap().into()
    }

    pub fn share(&self, folder: &str, with: &str) {
        self.device.json(&["sync"]);
        let vault = self.device.open();
        let (account, sign_in) = vault.session().unwrap().restore().unwrap().unwrap();
        let session = Session {
            db: vault.db(),
            account: &account,
            server_url: &sign_in.info.server_url,
            username: &sign_in.info.username,
        };
        let input = InviteCollectionInput {
            collection_id: folder.into(),
            username: with.into(),
            access_level: ShareAccessLevel::ReadWrite,
            trust_changed_key: false,
        };
        invite_collection(&session, input).unwrap();
        drop(vault);
        self.device.json(&["sync"]);
    }
}
