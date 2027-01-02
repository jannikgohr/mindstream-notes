//! Where the process that has a vault open listens for it. The record lies in
//! the vault's folder, for this user alone to read, with the secret that lets
//! the `mindstream` program in.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use etebase::utils::{randombytes, to_base64};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::admin::Request;
use crate::error::{AppError, AppResult};
use crate::root_documents::read_optional;
use crate::storage_locks::VaultLock;

#[derive(Clone, Deserialize, Serialize)]
pub struct Endpoint {
    pub port: u16,
    pub secret: String,
}

fn file(vault: &Path) -> PathBuf {
    vault.join("api-endpoint.json")
}

/// The record of a server that runs. It goes with it.
pub struct Published {
    path: PathBuf,
    pub endpoint: Endpoint,
}

impl Published {
    pub fn new(vault: &Path, port: u16) -> AppResult<Self> {
        let secret =
            to_base64(&randombytes(32)).map_err(|e| AppError::InvalidArg(e.to_string()))?;
        let endpoint = Endpoint { port, secret };
        let path = file(vault);
        crate::atomic_file::write_private(&path, json!(endpoint).to_string().as_bytes())?;
        Ok(Self { path, endpoint })
    }
}

impl Drop for Published {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Remove a record that a process left when it was killed. Only the vault's
/// owner may.
pub fn clear(vault: &Path) {
    let _ = std::fs::remove_file(file(vault));
}

/// Where the vault is served, if a process has it open and serves it. Without
/// an owner the record is a leftover, and its port may be another program's.
pub fn of(vault: &Path) -> AppResult<Option<Endpoint>> {
    if !VaultLock::is_owned(vault)? {
        return Ok(None);
    }
    let Some(raw) = read_optional(&file(vault))? else {
        return Ok(None);
    };
    Ok(serde_json::from_slice(&raw).ok())
}

/// For calls to this machine, which never go through a proxy. It keeps no
/// connection, as the async runtime of its first call may end before it does.
pub(super) static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .pool_max_idle_per_host(0)
        .build()
        .expect("none of these settings can fail")
});

/// Have the process that has the vault open carry out `request`.
pub async fn ask(endpoint: &Endpoint, request: &Request) -> AppResult<Value> {
    let call = HTTP
        .post(format!("http://127.0.0.1:{}/admin", endpoint.port))
        .bearer_auth(&endpoint.secret)
        .json(request);
    answer(call).await
}

/// Send `call` and take the answer or the refusal out of what comes back.
pub(super) async fn answer(call: reqwest::RequestBuilder) -> AppResult<Value> {
    let lost = |err: reqwest::Error| {
        AppError::InvalidArg(if err.is_connect() {
            "nothing answers there; turn on the local API in the app's settings, or run \
             `mindstream serve`"
                .into()
        } else {
            format!("the program that has the vault open does not answer: {err}")
        })
    };
    let response = call.send().await.map_err(lost)?;
    let worked = response.status().is_success();
    let mut answer: Value = response.json().await.map_err(lost)?;
    if worked {
        return Ok(answer);
    }
    let error = &mut answer["error"];
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    Err(AppError::ServerRefused {
        reason: text(&error["reason"]),
        message: text(&error["message"]),
    })
}
