//! The local API: how other programs on this machine work with the notes.
//! The process that has a vault open serves it on a port of its own, and tries
//! for the one port that other programs know. Who gets that one hands a call
//! for another vault on to the process that has it open. Nothing outside this
//! machine reaches either.

pub mod client;
pub mod endpoint;
mod files;
pub mod mcp;
pub mod notes;
mod uploads;

use std::path::Path;
use std::sync::{Arc, Weak};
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
use crate::api_tokens::{self, Token};
use crate::error::{AppError, AppResult};
use crate::profiles;
use crate::sync::{Directories, News, Vault};
use crate::ui_settings::{self, API_SETTINGS};

use client::Client;
use notes::Call;

pub const DEFAULT_PORT: u16 = 3736;
/// Holds the largest file as base64.
const MAX_BODY: usize = 36 * 1024 * 1024;
/// How soon serving is tried again after it failed.
const RETRY: Duration = Duration::from_secs(30);
/// How soon the shared port is tried again while another program has it.
const PORT_RETRY: Duration = Duration::from_secs(5);

const REASON_NO_TOKEN: &str = "token_missing";
const REASON_FOREIGN: &str = "foreign_request";
const REASON_UNAVAILABLE: &str = "vault_busy";
const REASON_VAULT_CLOSED: &str = "vault_not_open";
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

fn unavailable(message: &str) -> AppError {
    AppError::Refused {
        reason: REASON_UNAVAILABLE,
        message: message.into(),
    }
}

struct Served<V> {
    vault: V,
    at: Directories,
    /// Of the secret in the endpoint's record.
    secret_hash: [u8; 32],
}

/// What answers the calls to one port.
#[derive(Clone)]
struct Door<V> {
    served: Arc<Served<V>>,
    /// Gone once serving has stopped. A connection that stays open outlives
    /// the server it came to.
    open: Weak<()>,
    /// The port, if it is the one for the tokens of all vaults.
    shared: Option<u16>,
}

/// The vault's own port, and its record for the other programs of this device.
struct Server<V> {
    door: Door<V>,
    listener: TcpListener,
    _open: Arc<()>,
    _published: endpoint::Published,
}

impl<V: Vault> Server<V> {
    async fn open(vault: &V) -> AppResult<Self> {
        let at = vault.directories()?;
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let published = endpoint::Published::new(&at.vault, listener.local_addr()?.port())?;
        let open = Arc::new(());
        Ok(Self {
            door: Door {
                served: Arc::new(Served {
                    vault: vault.clone(),
                    at,
                    secret_hash: Sha256::digest(&published.endpoint.secret).into(),
                }),
                open: Arc::downgrade(&open),
                shared: None,
            },
            listener,
            _open: open,
            _published: published,
        })
    }
}

async fn serve(vault: &impl Vault, port: u16) -> AppResult<()> {
    let server = Server::open(vault).await?;
    tokio::select! {
        ended = server.door.clone().listen(server.listener) => ended,
        ended = server.door.share(port) => ended,
    }
}

impl<V: Vault> Door<V> {
    /// Serve `port` for all vaults, or wait for it while another process does.
    async fn share(self, port: u16) -> AppResult<()> {
        let mut told = false;
        loop {
            match TcpListener::bind(("127.0.0.1", port)).await {
                Ok(listener) => return self.share_on(listener).await,
                Err(err) if !told => {
                    log::info!("[api] port {port} is taken, by another vault or program: {err}");
                    told = true;
                }
                Err(_) => {}
            }
            tokio::time::sleep(PORT_RETRY).await;
        }
    }

    async fn share_on(self, listener: TcpListener) -> AppResult<()> {
        let at = listener.local_addr()?;
        log::info!("[api] listening on http://{at}");
        let shared = Door {
            shared: Some(at.port()),
            ..self
        };
        shared.listen(listener).await
    }

    async fn listen(self, listener: TcpListener) -> AppResult<()> {
        let app = Router::new()
            .fallback(receive)
            .layer(DefaultBodyLimit::max(MAX_BODY))
            .with_state(self);
        Ok(axum::serve(listener, app).await?)
    }

    async fn receive(
        &self,
        headers: &HeaderMap,
        method: Method,
        uri: Uri,
        body: Result<Bytes, BytesRejection>,
    ) -> AppResult<Response> {
        if self.open.strong_count() == 0 {
            return Err(unavailable("the local API was turned off"));
        }
        from_this_machine(headers)?;
        let body = read_body(body)?;
        let call = Call { method, uri, body };
        match (&call.method, call.uri.path(), self.shared) {
            (_, "/", Some(_)) => return Ok(Json(greeting()).into_response()),
            (_, "/admin", None) => {
                return self.served.admin(bearer(headers)?, &call.body).await;
            }
            (_, mcp::PATH, Some(port)) => {
                let secret = self.known(headers).await?;
                let client = Client::new(port, secret.into());
                return Ok(mcp::receive(client, &call.method, headers, &call.body).await);
            }
            (&Method::POST, uploads::PATH, Some(port)) => {
                let secret = self.known(headers).await?;
                let made = uploads::create(port, secret, &call.body)?;
                return Ok(Json(made).into_response());
            }
            (&Method::POST, path, Some(_)) if path.starts_with(uploads::TAKES) => {
                return self.upload(call).await;
            }
            (_, path, Some(_)) if !path.starts_with("/v1") => {
                return Err(AppError::NotFound(format!("there is no {path}")));
            }
            _ => {}
        }
        self.call(bearer(headers)?, call).await
    }

    /// The token in a request that no vault answers itself.
    async fn known<'a>(&self, headers: &'a HeaderMap) -> AppResult<&'a str> {
        let secret = bearer(headers)?;
        find_token(&self.served.at.root, secret).await?;
        Ok(secret)
    }

    async fn upload(&self, call: Call) -> AppResult<Response> {
        let (id, upload) = uploads::take(&call.uri)?;
        let sent = self.call(&upload.token, upload.call(call.body)).await;
        if !sent.as_ref().is_ok_and(|sent| sent.status().is_success()) {
            uploads::put_back(id, upload);
        }
        sent
    }

    async fn call(&self, secret: &str, call: Call) -> AppResult<Response> {
        let at = &self.served.at;
        let token = find_token(&at.root, secret).await?;
        if token.vault_id == at.vault_id {
            let (status, body) = answer(&self.served.vault, token, call).await?;
            return Ok((status, Json(body)).into_response());
        }
        if self.shared.is_none() {
            return Err(no_token());
        }
        hand_on(&at.root, &token, secret, call).await
    }
}

impl<V: Vault> Served<V> {
    async fn admin(&self, secret: &str, body: &[u8]) -> AppResult<Response> {
        if <[u8; 32]>::from(Sha256::digest(secret)) != self.secret_hash {
            return Err(no_token());
        }
        let request = serde_json::from_slice(body)
            .map_err(|_| AppError::InvalidArg("this program is of another version".into()))?;
        Ok(Json(admin::run(&self.vault, request).await?).into_response())
    }
}

async fn receive<V: Vault>(
    State(door): State<Door<V>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let answer = door.receive(&headers, method, uri, body).await;
    answer.unwrap_or_else(|err| failure(&err))
}

async fn find_token(root: &Path, secret: &str) -> AppResult<Token> {
    let (root, secret) = (root.to_path_buf(), secret.to_string());
    tokio::task::spawn_blocking(move || api_tokens::find(&root, &secret))
        .await
        .map_err(|err| AppError::InvalidArg(format!("API task: {err}")))?
}

/// Have the process answer that has the token's vault open. It checks the
/// token again.
async fn hand_on(root: &Path, token: &Token, secret: &str, call: Call) -> AppResult<Response> {
    let closed = || AppError::Refused {
        reason: REASON_VAULT_CLOSED,
        message: "the token's vault is not open; open it in the app or with `mindstream serve`"
            .into(),
    };
    let vault = profiles::profile_dir(root, &token.vault_id);
    let port = endpoint::of(&vault)?.ok_or_else(closed)?.port;
    let path = call.uri.path_and_query().map_or("/", |path| path.as_str());
    let sent = endpoint::HTTP
        .request(call.method, format!("http://127.0.0.1:{port}{path}"))
        .bearer_auth(secret)
        .body(call.body)
        .send();
    let answer = sent.await.map_err(|err| {
        log::warn!("[api] the vault {} does not answer: {err}", token.vault_id);
        closed()
    })?;
    let status = answer.status();
    let body = answer.bytes().await.map_err(|_| closed())?;
    let json = [(header::CONTENT_TYPE, "application/json")];
    Ok((status, json, body).into_response())
}

/// Says what answers here, without a token.
fn greeting() -> Value {
    json!({ "name": "Mindstream Notes", "api": "v1" })
}

/// Whether an app of ours answers on `port`.
pub async fn answers(port: u16) -> bool {
    let ask = async {
        let url = format!("http://127.0.0.1:{port}/");
        let answer = endpoint::HTTP.get(url).send().await?.error_for_status()?;
        answer.json::<Value>().await
    };
    matches!(
        tokio::time::timeout(Duration::from_secs(5), ask).await,
        Ok(Ok(answer)) if answer == greeting()
    )
}

async fn answer<V: Vault>(vault: &V, token: Token, call: Call) -> AppResult<(StatusCode, Value)> {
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
        open.db()
            .with_conn_mut(|conn| notes::answer(conn, &token, &call))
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
    let wrong = |_| AppError::InvalidArg(format!("the API has no {method} {path}"));
    let call = Call {
        method: Method::from_bytes(method.as_bytes()).map_err(|_| wrong(()))?,
        uri: path.parse().map_err(|_| wrong(()))?,
        body: body.to_string().into(),
    };
    let owner = Token::owner(vault.directories()?.vault_id);
    let (_, body) = answer(vault, owner, call).await?;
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
                REASON_UNAVAILABLE | REASON_VAULT_CLOSED => StatusCode::SERVICE_UNAVAILABLE,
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
