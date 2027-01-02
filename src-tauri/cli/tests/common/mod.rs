//! Runs the built `mindstream` on data of its own.
// Each test file uses its own part of this.
#![allow(dead_code)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use mindstream_host::environment::{Environment, Kind};
use mindstream_host::profiles;
use mindstream_host::sync::Vault;
use mindstream_host::vault::OpenVault;
use mindstream_storage_core::collections::CreateCollection;
use mindstream_storage_core::vault_api::{self, VaultRequest};
use mindstream_sync_core::session::Session;
use mindstream_sync_core::sharing::{invite_collection, InviteCollectionInput, ShareAccessLevel};
use serde_json::Value;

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
            .env_remove("MINDSTREAM_VAULT");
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
        let input = serde_json::from_value(serde_json::json!({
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
