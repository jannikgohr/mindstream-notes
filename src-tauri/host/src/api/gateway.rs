//! The one address other programs know. Every process that serves a vault
//! tries for its port. The one that gets it hands each call on to the process
//! that has the token's vault open, which checks the token again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use etebase::utils::{randombytes, to_base64};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::net::TcpListener;

use super::client::Client;
use super::{
    bearer, endpoint, failure, from_this_machine, mcp, read_body, unavailable, Running, MAX_BODY,
};
use crate::api_tokens;
use crate::error::{AppError, AppResult};
use crate::profiles;

pub const REASON_VAULT_CLOSED: &str = "vault_not_open";

/// How soon the port is tried again while another program has it.
const RETRY: Duration = Duration::from_secs(5);

/// How long an upload's address takes a file.
const UPLOAD_LASTS: Duration = Duration::from_secs(600);
const MAX_UPLOADS: usize = 100;

/// An address that takes one file without a token. An agent's program keeps
/// the token to itself, and its model cannot write out a file it has on disk.
struct Upload {
    /// What the file is posted to, with the token that asked.
    path: String,
    token: String,
    until: Instant,
}

type Uploads = Arc<Mutex<HashMap<String, Upload>>>;

#[derive(Clone)]
pub(super) struct Gateway {
    root: PathBuf,
    /// The vault this process has open, and the port of its server.
    own: (String, u16),
    client: reqwest::Client,
    /// Where it listens, for the calls that the agent's tools make.
    port: u16,
    uploads: Uploads,
    running: Running,
}

impl Gateway {
    pub(super) fn new(root: &Path, own: (String, u16), running: Running) -> AppResult<Self> {
        Ok(Self {
            root: root.to_path_buf(),
            own,
            client: endpoint::client()?,
            port: 0,
            uploads: Uploads::default(),
            running,
        })
    }

    /// Serve `port`, or wait for it while another process does.
    pub(super) async fn keep_open(self, port: u16) -> AppResult<()> {
        let mut told = false;
        loop {
            match TcpListener::bind(("127.0.0.1", port)).await {
                Ok(listener) => {
                    log::info!("[api] listening on http://{}", listener.local_addr()?);
                    self.clone().serve(listener).await?;
                }
                Err(err) if !told => {
                    log::info!("[api] port {port} is taken, by another vault or program: {err}");
                    told = true;
                }
                Err(_) => {}
            }
            tokio::time::sleep(RETRY).await;
        }
    }

    pub(super) async fn serve(mut self, listener: TcpListener) -> AppResult<()> {
        self.port = listener.local_addr()?.port();
        let app = Router::new()
            .fallback(hand_on)
            .layer(DefaultBodyLimit::max(MAX_BODY))
            .with_state(self);
        Ok(axum::serve(listener, app).await?)
    }
}

async fn hand_on(
    State(gateway): State<Gateway>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match gateway.hand_on(method, uri, headers, body).await {
        Ok(response) => response,
        Err(err) => failure(&err),
    }
}

impl Gateway {
    async fn hand_on(
        &self,
        method: Method,
        uri: Uri,
        headers: HeaderMap,
        body: Result<Bytes, BytesRejection>,
    ) -> AppResult<Response> {
        self.running.check()?;
        from_this_machine(&headers)?;
        if uri.path() == "/" {
            return Ok(Json(greeting()).into_response());
        }
        if uri.path() == mcp::PATH {
            let secret = bearer(&headers)?;
            api_tokens::find(&self.root, secret)?;
            let client = Client::new(self.port, secret.into())?;
            return Ok(mcp::receive(client, &method, &headers, &read_body(body)?).await);
        }
        if uri.path() != "/v1" && !uri.path().starts_with("/v1/") {
            return Err(AppError::NotFound(format!("there is no {}", uri.path())));
        }
        if method == Method::POST {
            if uri.path() == "/v1/uploads" {
                let token = bearer(&headers)?;
                api_tokens::find(&self.root, token)?;
                return Ok(Json(self.new_upload(token, &read_body(body)?)?).into_response());
            }
            if let Some(id) = uri.path().strip_prefix("/v1/uploads/") {
                return self.upload(id, read_body(body)?).await;
            }
        }
        let path = uri.path_and_query().map_or("/", |path| path.as_str());
        self.send(method, path, bearer(&headers)?, read_body(body)?)
            .await
    }

    fn new_upload(&self, token: &str, body: &[u8]) -> AppResult<Value> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct NewUpload {
            path: String,
        }
        let NewUpload { path } = serde_json::from_slice(body)
            .map_err(|err| AppError::InvalidArg(format!("the request body: {err}")))?;
        let takes_files = path.parse::<Uri>().is_ok_and(|uri| {
            let parts: Vec<_> = uri.path().split('/').collect();
            matches!(
                parts[..],
                ["", "v1", "notes", _, "images"] | ["", "v1", "pdfs"]
            )
        });
        if !takes_files {
            return Err(AppError::InvalidArg(format!("{path} takes no file")));
        }
        let id =
            to_base64(&randombytes(24)).map_err(|err| AppError::InvalidArg(err.to_string()))?;
        let url = format!("http://127.0.0.1:{}/v1/uploads/{id}", self.port);
        let mut uploads = self.uploads()?;
        if uploads.len() >= MAX_UPLOADS {
            return Err(unavailable(
                "too many uploads are waiting; send those first",
            ));
        }
        let upload = Upload {
            path,
            token: token.into(),
            until: Instant::now() + UPLOAD_LASTS,
        };
        uploads.insert(id, upload);
        Ok(json!({ "url": url, "expires_in": UPLOAD_LASTS.as_secs() }))
    }

    /// Those that still take a file.
    fn uploads(&self) -> AppResult<std::sync::MutexGuard<'_, HashMap<String, Upload>>> {
        let mut uploads = self
            .uploads
            .lock()
            .map_err(|_| unavailable("the list of uploads is broken; restart the program"))?;
        uploads.retain(|_, upload| upload.until > Instant::now());
        Ok(uploads)
    }

    async fn upload(&self, id: &str, file: Bytes) -> AppResult<Response> {
        let upload = self.uploads()?.remove(id);
        let upload = upload.ok_or_else(|| {
            AppError::NotFound("this address took its file or is too old; ask for a new one".into())
        })?;
        let sent = self
            .send(Method::POST, &upload.path, &upload.token, file)
            .await;
        // So that another try can follow one that failed.
        if !sent
            .as_ref()
            .is_ok_and(|answer| answer.status().is_success())
        {
            self.uploads()?.insert(id.into(), upload);
        }
        sent
    }

    /// Have the process answer that has the token's vault open.
    async fn send(
        &self,
        method: Method,
        path: &str,
        secret: &str,
        body: Bytes,
    ) -> AppResult<Response> {
        let token = api_tokens::find(&self.root, secret)?;
        let closed = || AppError::Refused {
            reason: REASON_VAULT_CLOSED,
            message: "the token's vault is not open; open it in the app or with `mindstream serve`"
                .into(),
        };
        let port = if token.vault_id == self.own.0 {
            self.own.1
        } else {
            let vault = profiles::profile_dir(&self.root, &token.vault_id);
            endpoint::of(&vault)?.ok_or_else(closed)?.port
        };
        let call = self
            .client
            .request(method, format!("http://127.0.0.1:{port}{path}"))
            .bearer_auth(secret)
            .body(body);
        let answer = call.send().await.map_err(|err| {
            log::warn!("[api] the vault {} does not answer: {err}", token.vault_id);
            closed()
        })?;
        let status = answer.status();
        let body = answer.bytes().await.map_err(|_| closed())?;
        let json = [(header::CONTENT_TYPE, "application/json")];
        Ok((status, json, body).into_response())
    }
}

/// Says what answers here, without a token.
pub(super) fn greeting() -> Value {
    json!({ "name": "Mindstream Notes", "api": "v1" })
}

/// Whether an app of ours answers on `port`.
pub async fn answers(port: u16) -> bool {
    let ask = async {
        let client = endpoint::client().ok()?;
        let url = format!("http://127.0.0.1:{port}/");
        let answer = client.get(url).send().await.ok()?;
        if answer.status() != StatusCode::OK {
            return None;
        }
        answer.json::<Value>().await.ok()
    };
    matches!(
        tokio::time::timeout(Duration::from_secs(5), ask).await,
        Ok(Some(answer)) if answer == greeting()
    )
}
