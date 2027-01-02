//! Addresses that take one file each, without a token. An agent's program
//! keeps the token to itself, and its model cannot write out a file it has on
//! disk, but it can run a command that sends one.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::http::{Method, Uri};
use etebase::utils::{randombytes, to_base64};
use serde::Deserialize;
use serde_json::{json, Value};

use super::notes::{invalid, parse, Call};
use super::unavailable;
use crate::error::{AppError, AppResult};

pub const PATH: &str = "/v1/uploads";
pub const TAKES: &str = "/v1/uploads/";
/// How long an address takes a file.
const LASTS: Duration = Duration::from_secs(600);
const MOST: usize = 100;

pub struct Upload {
    /// What the file is posted to, with the token that asked.
    path: Uri,
    pub token: String,
    until: Instant,
}

impl Upload {
    pub fn call(&self, file: Bytes) -> Call {
        Call {
            method: Method::POST,
            uri: self.path.clone(),
            body: file,
        }
    }
}

static WAITING: LazyLock<Mutex<HashMap<String, Upload>>> = LazyLock::new(Mutex::default);

/// Those that still take a file.
fn waiting() -> MutexGuard<'static, HashMap<String, Upload>> {
    let mut all = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|_, upload| upload.until > Instant::now());
    all
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewUpload {
    path: String,
}

pub fn create(port: u16, token: &str, body: &[u8]) -> AppResult<Value> {
    let NewUpload { path } = parse(body)?;
    let takes_files = |uri: &Uri| {
        let parts: Vec<_> = uri.path().split('/').collect();
        matches!(
            parts[..],
            ["", "v1", "notes", _, "images"] | ["", "v1", "pdfs"]
        )
    };
    let Some(path) = path.parse().ok().filter(takes_files) else {
        return invalid(format!("{path} takes no file"));
    };
    let id = to_base64(&randombytes(24)).map_err(|err| AppError::InvalidArg(err.to_string()))?;
    let url = format!("http://127.0.0.1:{port}{TAKES}{id}");
    let mut waiting = waiting();
    if waiting.len() >= MOST {
        return Err(unavailable(
            "too many uploads are waiting; send those first",
        ));
    }
    let upload = Upload {
        path,
        token: token.into(),
        until: Instant::now() + LASTS,
    };
    waiting.insert(id, upload);
    Ok(json!({ "url": url, "expires_in": LASTS.as_secs() }))
}

pub fn take(at: &Uri) -> AppResult<(String, Upload)> {
    let id = at.path().strip_prefix(TAKES).unwrap_or_default();
    waiting().remove_entry(id).ok_or_else(|| {
        AppError::NotFound("this address took its file or is too old; ask for a new one".into())
    })
}

/// So that another try can follow one that failed.
pub fn put_back(id: String, upload: Upload) {
    waiting().insert(id, upload);
}
