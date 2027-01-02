//! The local API: how other programs on this machine work with the notes.
//! The process that has a vault open serves it, and [`gateway`] gives all
//! vaults one address. Nothing outside this machine reaches either.

pub mod client;
mod drawing;
pub mod endpoint;
mod files;
pub mod gateway;
pub mod mcp;
pub mod notes;
mod paper;
mod pdf;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;

use crate::admin;
use crate::api_tokens::{self, Permission, Token};
use crate::error::{AppError, AppResult};
use crate::sync::{News, Vault};
use crate::ui_settings::{self, API_SETTINGS};

use gateway::Gateway;

pub const DEFAULT_PORT: u16 = 3736;
/// Holds the largest file as base64.
const MAX_BODY: usize = 36 * 1024 * 1024;
const RETRY: Duration = Duration::from_secs(30);

const REASON_NO_TOKEN: &str = "token_missing";
const REASON_FOREIGN: &str = "foreign_request";
const REASON_UNAVAILABLE: &str = "vault_busy";
const REASON_TOO_LARGE: &str = "too_large";

/// What a program may ask for over the settings.
#[derive(Clone, Copy, Default)]
pub struct Options {
    /// Serve whatever the setting says.
    pub always: bool,
    /// Instead of the port in the settings.
    pub port: Option<u16>,
}

/// Serve the vault for as long as its device's settings say so.
pub async fn keep_serving(vault: impl Vault, options: Options) {
    loop {
        let port = port(&vault, options).await;
        let serving = async {
            match port {
                Some(port) => {
                    if let Err(err) = serve(&vault, port).await {
                        log::error!("[api] the local API stopped: {err}");
                    }
                    tokio::time::sleep(RETRY).await;
                }
                None => {
                    if let Ok(at) = vault.directories() {
                        endpoint::clear(&at.vault);
                    }
                    std::future::pending().await
                }
            }
        };
        let changed = async {
            loop {
                API_SETTINGS.notified().await;
                if self::port(&vault, options).await != port {
                    return;
                }
            }
        };
        tokio::select! {
            () = serving => {}
            () = changed => {}
        }
    }
}

/// The port the API belongs on, `None` while it is off.
async fn port(vault: &impl Vault, options: Options) -> Option<u16> {
    if let (true, Some(port)) = (options.always, options.port) {
        return Some(port);
    }
    let vault = vault.clone();
    let settings = tokio::task::spawn_blocking(move || {
        let at = vault.directories()?;
        ui_settings::access(&at.root, &at.vault, None)
    })
    .await
    .ok()?
    .map_err(|err| log::warn!("[api] could not read the settings: {err}"))
    .ok()?;
    let on = settings.value("api.enabled") == Some(&json!(true));
    (on || options.always).then(|| options.port.unwrap_or_else(|| settings_port(&settings)))
}

pub fn settings_port(settings: &ui_settings::Snapshot) -> u16 {
    settings
        .value("api.port")
        .and_then(Value::as_u64)
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port > 0)
        .unwrap_or(DEFAULT_PORT)
}

/// False once serving has stopped. A connection that stays open outlives the
/// server it came to.
#[derive(Clone)]
struct Running(Arc<AtomicBool>);

struct StopOnDrop(Running);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0 .0.store(false, Ordering::Release);
    }
}

impl Running {
    fn check(&self) -> AppResult<()> {
        if self.0.load(Ordering::Acquire) {
            return Ok(());
        }
        Err(unavailable("the local API was turned off"))
    }
}

fn unavailable(message: &str) -> AppError {
    AppError::Refused {
        reason: REASON_UNAVAILABLE,
        message: message.into(),
    }
}

struct Served<V> {
    vault: V,
    vault_id: String,
    root: PathBuf,
    /// Of the secret in the endpoint's record.
    secret_hash: [u8; 32],
    own_edits: Arc<notes::OwnEdits>,
    running: Running,
}

/// The vault's own server, on whatever port is free.
struct Server<V> {
    listener: TcpListener,
    served: Arc<Served<V>>,
    published: endpoint::Published,
    _stop: StopOnDrop,
}

impl<V: Vault> Server<V> {
    async fn open(vault: &V) -> AppResult<Self> {
        let at = vault.directories()?;
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let published = endpoint::Published::new(&at.vault, listener.local_addr()?.port())?;
        let running = Running(Arc::new(AtomicBool::new(true)));
        Ok(Self {
            listener,
            served: Arc::new(Served {
                vault: vault.clone(),
                vault_id: at.vault_id,
                root: at.root,
                secret_hash: Sha256::digest(&published.endpoint.secret).into(),
                own_edits: Arc::default(),
                running: running.clone(),
            }),
            published,
            _stop: StopOnDrop(running),
        })
    }

    fn gateway(&self) -> AppResult<Gateway> {
        let served = &self.served;
        let own = (served.vault_id.clone(), self.published.endpoint.port);
        Gateway::new(&served.root, own, served.running.clone())
    }

    async fn run(self) -> AppResult<()> {
        let app = Router::new()
            .fallback(receive)
            .layer(DefaultBodyLimit::max(MAX_BODY))
            .with_state(self.served);
        Ok(axum::serve(self.listener, app).await?)
    }
}

async fn serve(vault: &impl Vault, port: u16) -> AppResult<()> {
    let server = Server::open(vault).await?;
    let gateway = server.gateway()?;
    tokio::select! {
        ended = server.run() => ended,
        ended = gateway.keep_open(port) => ended,
    }
}

async fn receive<V: Vault>(
    State(served): State<Arc<Served<V>>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match served.receive(method, uri, headers, body).await {
        Ok((status, body)) => (status, Json(body)).into_response(),
        Err(err) => failure(&err),
    }
}

impl<V: Vault> Served<V> {
    async fn receive(
        &self,
        method: Method,
        uri: Uri,
        headers: HeaderMap,
        body: Result<Bytes, BytesRejection>,
    ) -> AppResult<(StatusCode, Value)> {
        self.running.check()?;
        from_this_machine(&headers)?;
        let secret = bearer(&headers)?;
        let body = read_body(body)?;
        if uri.path() == "/admin" {
            if <[u8; 32]>::from(Sha256::digest(secret)) != self.secret_hash {
                return Err(no_token());
            }
            let request = serde_json::from_slice(&body)
                .map_err(|_| AppError::InvalidArg("this program is of another version".into()))?;
            let answer = admin::run(&self.vault, request).await?;
            return Ok((StatusCode::OK, answer));
        }

        let token = api_tokens::find(&self.root, secret)?;
        if token.vault_id != self.vault_id {
            return Err(no_token());
        }
        let call = Call { method, uri, body };
        let own = self.own_edits.clone();
        let root = Some(self.root.clone());
        answer(&self.vault, token, own, call, root).await
    }
}

struct Call {
    method: Method,
    uri: Uri,
    body: Bytes,
}

/// `used` is where the tokens are kept, for one that is kept there.
async fn answer<V: Vault>(
    vault: &V,
    token: Token,
    own: Arc<notes::OwnEdits>,
    call: Call,
    used: Option<PathBuf>,
) -> AppResult<(StatusCode, Value)> {
    if vault.is_importing() {
        return Err(unavailable("the vault is importing notes; try again later"));
    }
    let job = vault
        .jobs()
        .enter()
        .map_err(|_| unavailable("the vault is closing"))?;
    // Reads do not wait for the changes the windows make.
    let turn = match call.method {
        Method::GET => None,
        _ => Some(crate::db::turn().await),
    };
    let open = vault.clone();
    let answer = tokio::task::spawn_blocking(move || {
        let _held = (job, turn);
        if let Some(Err(err)) = used.map(|root| api_tokens::used(&root, &token)) {
            log::warn!("[api] could not keep when a token was used: {err}");
        }
        let call = notes::Call {
            method: &call.method,
            uri: &call.uri,
            body: &call.body,
        };
        let unread = match call.uri.path() {
            "/v1/search" => notes::index(open.db(), &token)?,
            _ => 0,
        };
        let mut answer = open
            .db()
            .with_conn_mut(|conn| notes::answer(conn, &token, &own, &call))?
            .finish()?;
        if unread > 0 {
            answer.body["not_searched_yet"] = json!(unread);
        }
        Ok::<_, AppError>(answer)
    })
    .await
    .map_err(|err| AppError::InvalidArg(format!("API task: {err}")))??;
    if let Some(edited) = &answer.edited {
        vault.tell(News::Edited(edited));
    }
    Ok((answer.status, answer.body))
}

/// What the vault's owner asks of the API without a token.
pub(crate) async fn answer_owner(
    vault: &impl Vault,
    method: &str,
    path: &str,
    body: &Value,
) -> AppResult<Value> {
    static OWN_EDITS: LazyLock<Arc<notes::OwnEdits>> = LazyLock::new(Arc::default);
    let wrong = |_| AppError::InvalidArg(format!("the API has no {method} {path}"));
    let call = Call {
        method: Method::from_bytes(method.as_bytes()).map_err(|_| wrong(()))?,
        uri: path.parse().map_err(|_| wrong(()))?,
        body: body.to_string().into(),
    };
    let owner = Token {
        id: String::new(),
        name: "mindstream".into(),
        vault_id: vault.directories()?.vault_id,
        folders: None,
        permissions: vec![Permission::Read, Permission::Write, Permission::Trash],
        created: 0,
        expires: None,
        last_used: None,
    };
    let (_, body) = answer(vault, owner, OWN_EDITS.clone(), call, None).await?;
    Ok(body)
}

fn no_token() -> AppError {
    AppError::Refused {
        reason: api_tokens::REASON_UNKNOWN,
        message: "this API token is not known here; it may have been revoked".into(),
    }
}

fn bearer(headers: &HeaderMap) -> AppResult<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .ok_or_else(|| AppError::Refused {
            reason: REASON_NO_TOKEN,
            message: "send an API token as `Authorization: Bearer <token>`".into(),
        })
}

/// A web page can make a browser call this machine. It names its origin, or,
/// with a name that points here, a host that is not ours. Browser extensions
/// may call, with a token like everyone.
fn from_this_machine(headers: &HeaderMap) -> AppResult<()> {
    let text = |name| headers.get(name).map(|value| value.to_str().unwrap_or("?"));
    let host = text(header::HOST).unwrap_or_default();
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    let from_page =
        text(header::ORIGIN).is_some_and(|origin| origin == "null" || origin.starts_with("http"));
    if from_page || !matches!(name, "127.0.0.1" | "localhost") {
        return Err(AppError::Refused {
            reason: REASON_FOREIGN,
            message: "the local API answers programs on this machine, not web pages".into(),
        });
    }
    Ok(())
}

fn read_body(body: Result<Bytes, BytesRejection>) -> AppResult<Bytes> {
    body.map_err(|err| {
        if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
            AppError::Refused {
                reason: REASON_TOO_LARGE,
                message: "a file can have at most 25 MB".into(),
            }
        } else {
            AppError::InvalidArg(err.body_text())
        }
    })
}

fn failure(err: &AppError) -> Response {
    let (status, reason, message) = match err {
        AppError::Refused { reason, message } => {
            let status = match *reason {
                REASON_NO_TOKEN | api_tokens::REASON_UNKNOWN | api_tokens::REASON_EXPIRED => {
                    StatusCode::UNAUTHORIZED
                }
                notes::REASON_PERMISSION | notes::REASON_READ_ONLY | REASON_FOREIGN => {
                    StatusCode::FORBIDDEN
                }
                REASON_UNAVAILABLE | gateway::REASON_VAULT_CLOSED => {
                    StatusCode::SERVICE_UNAVAILABLE
                }
                REASON_TOO_LARGE => StatusCode::PAYLOAD_TOO_LARGE,
                _ => StatusCode::CONFLICT,
            };
            (status, *reason, message.clone())
        }
        AppError::ServerRefused { reason, message } | AppError::OverLimit { reason, message } => {
            (StatusCode::CONFLICT, reason.as_str(), message.clone())
        }
        AppError::NotFound(message) => (StatusCode::NOT_FOUND, "not_found", message.clone()),
        AppError::InvalidArg(message) => (StatusCode::BAD_REQUEST, "invalid", message.clone()),
        AppError::Io(_) | AppError::Db(_) => {
            log::error!("[api] {err}");
            let message = "the vault could not be read or written; the log says why";
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                message.to_string(),
            )
        }
    };
    let body = json!({ "error": { "reason": reason, "message": message } });
    (status, Json(body)).into_response()
}

#[cfg(test)]
mod tests;
