//! Signing in and out, over the session in [`mindstream_host::session`].

use std::path::PathBuf;
use std::time::Duration;

use etebase::Account;
use mindstream_host::session::compatible_server;
pub use mindstream_host::session::{client_for, SessionInfo, SessionStore, SignIn};
use mindstream_sync_core::server::health_url;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::db::Db;
use crate::error::{AppError, AppResult, CommandError, CommandResult};

pub mod account;
pub mod secret_file;

/// Mirrors MANAGED_SERVER_URL in src/lib/api/auth.svelte.ts. There is no
/// managed service yet, so the name does not resolve.
const MANAGED_SERVER_URL: &str = "https://api.mindstream-notes.invalid/";
#[derive(Deserialize)]
pub struct LoginArgs {
    /// "managed" | "self-hosted". Anything else is rejected.
    pub server_type: String,
    /// Required when `server_type == "self-hosted"`.
    pub server_url: Option<String>,
    pub username: String,
    pub password: String,
    /// A code from the authenticator, or a backup code. Sent once the
    /// server has asked for one.
    #[serde(default)]
    pub code: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ServerCheckResult {
    pub ok: bool,
    pub status: u16,
    pub url: String,
}

/// The session of the vault `id` in `directory`.
fn store_of(app: &AppHandle, directory: PathBuf, id: &str) -> SessionStore {
    let environment = app.try_state::<crate::environment::Environment>();
    let service = environment
        .as_ref()
        .map_or("mindstream-notes", |environment| {
            environment.credential_service.as_str()
        });
    SessionStore::new(&directory, id, service)
}

/// The open vault's session.
pub fn store(app: &AppHandle) -> AppResult<SessionStore> {
    let directory = crate::paths::app_data_dir(app)?;
    let active = app.try_state::<crate::paths::ActiveProfile>();
    let id = active
        .as_ref()
        .map_or(crate::profiles::DEFAULT_PROFILE_ID, |profile| &profile.id);
    Ok(store_of(app, directory, id))
}

/// Best-effort removal of a profile's stored Etebase session key. Called
/// when a vault is deleted so its credential doesn't outlive its data.
pub fn forget_profile_keyring(app: &AppHandle, profile_id: &str) {
    if let Ok(root) = crate::paths::app_data_root(app) {
        let directory = crate::profiles::profile_dir(&root, profile_id);
        store_of(app, directory, profile_id).forget_key();
    }
}

fn resolve_server_url(server_type: &str, server_url: Option<&str>) -> AppResult<String> {
    match server_type {
        "managed" => Ok(MANAGED_SERVER_URL.to_string()),
        "self-hosted" => server_url
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::InvalidArg("server URL is required for self-hosted".into())),
        other => Err(AppError::InvalidArg(format!(
            "unknown server type: {other}"
        ))),
    }
}

/// The signed-in user and server, see [`SessionStore::info`].
pub fn read_session_info(app: &AppHandle) -> AppResult<Option<SessionInfo>> {
    Ok(store(app)?.info()?)
}

/// The server ended the session `ended`: sign out here and tell the UI, see
/// [`SessionStore::end`].
pub fn end_session_locally(app: &AppHandle, ended: &SignIn) {
    use mindstream_host::sync::Vault;
    crate::sync::AppVault(app.clone()).session_ended(ended);
}

pub fn try_restore(app: &AppHandle) -> AppResult<Option<Account>> {
    Ok(try_restore_signed_in(app)?.map(|(account, _)| account))
}

/// [`try_restore`], with the sign-in the account is of.
pub fn try_restore_signed_in(app: &AppHandle) -> AppResult<Option<(Account, SignIn)>> {
    Ok(store(app)?.restore()?)
}

/// See [`SessionStore::room_key_seal`].
pub(crate) fn room_key_seal(app: &AppHandle) -> Option<crate::sync::room_keys::Seal> {
    store(app).ok()?.room_key_seal()
}

pub fn has_session(app: &AppHandle) -> bool {
    store(app).is_ok_and(|store| store.exists())
}

#[tauri::command]
pub async fn etebase_login(args: LoginArgs, app: AppHandle) -> CommandResult<SessionInfo> {
    let job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    let server_url = resolve_server_url(&args.server_type, args.server_url.as_deref())?;
    compatible_server(&server_url).await?;
    let store = store(&app)?;

    // Argon2id key derivation runs inside login — and reqwest's blocking
    // HTTP path constructs a private tokio runtime per Account. Keep the
    // whole etebase dance (login + save + Account drop) inside one
    // spawn_blocking so the runtime is never dropped on an async worker,
    // which would panic with "Cannot drop a runtime in a context where
    // blocking is not allowed".
    tauri::async_runtime::spawn_blocking(move || -> CommandResult<SessionInfo> {
        let _job = job;
        let client = client_for(&server_url)?;
        let code = account::typed(args.code.as_deref());
        let account = Account::login_with_code(client, &args.username, &args.password, code)
            .map_err(|e| account::refusal("sign in", e))?;
        Ok(store.store(&args.username, &server_url, &account)?)
    })
    .await
    .map_err(|e| CommandError::task(format!("login task: {e}")))?
}

#[tauri::command]
pub async fn etebase_logout(app: AppHandle) -> CommandResult<()> {
    let job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    let store = store(&app)?;
    // Off the async runtime: reqwest's blocking client may not be dropped on
    // an async worker.
    tauri::async_runtime::spawn_blocking(move || {
        let _job = job;
        let db = app.try_state::<Db>();
        store.sign_out(db.as_ref().map(|db| &***db))
    })
    .await
    .map_err(|e| CommandError::task(format!("logout task: {e}")))??;
    Ok(())
}

#[tauri::command]
pub async fn etebase_session(app: AppHandle) -> CommandResult<Option<SessionInfo>> {
    Ok(read_session_info(&app)?)
}

/// A healthy endpoint only passes once its server identity and protocol are compatible.
#[tauri::command]
pub async fn check_etebase_server_url(server_url: String) -> CommandResult<ServerCheckResult> {
    let url = health_url(&server_url)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| format!("server check client: {e}"))?;
    let response = client
        .get(url.clone())
        .send()
        .await
        .map_err(|e| format!("server check failed: {e}"))?;
    let status = response.status();
    if status.is_success() {
        mindstream_sync_core::server::fetch_server_info(&client, &server_url).await?;
    }
    Ok(ServerCheckResult {
        ok: status.is_success(),
        status: status.as_u16(),
        url: url.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small HTTP fixture, including the paths requested by the actual command.
    fn serve_url_check(
        replies: Vec<(u16, String)>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/nested", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let mut paths = Vec::new();
            for (status, body) in replies {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(std::time::Instant::now() < deadline, "request timed out");
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(err) => panic!("accept: {err}"),
                    }
                };
                // macOS can inherit the listener's nonblocking mode on accepted sockets.
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                paths.push(line.split_whitespace().nth(1).unwrap().to_string());
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let location = if (300..400).contains(&status) {
                    "Location: http://127.0.0.1:9/moved\r\n"
                } else {
                    ""
                };
                write!(stream, "HTTP/1.1 {status} STATUS\r\n{location}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
            paths
        });
        (url, handle)
    }

    #[tokio::test]
    async fn url_check_requires_a_healthy_compatible_mindstream_server() {
        for (info_status, body, reason) in [
            (
                200,
                r#"{"server":"mindstream-server","version":"0.2.0","protocol":2,"signup":"open"}"#,
                None,
            ),
            (
                200,
                r#"{"server":"mindstream-server","version":"0.1.0","protocol":3,"signup":"open"}"#,
                Some("server_protocol_too_new"),
            ),
            (
                200,
                r#"{"server":"mindstream-server","version":"0.1.0","protocol":1,"signup":"open"}"#,
                Some("server_protocol_too_old"),
            ),
            (
                200,
                r#"{"server":"other","version":"0.1.0","protocol":1,"signup":"open"}"#,
                Some("not_a_mindstream_server"),
            ),
            (
                200,
                "<html>Not a sync server</html>",
                Some("not_a_mindstream_server"),
            ),
            (404, "Not found", Some("not_a_mindstream_server")),
            (302, "", Some("not_a_mindstream_server")),
        ] {
            let (url, server) =
                serve_url_check(vec![(200, "ok\n".into()), (info_status, body.into())]);
            let result = check_etebase_server_url(url.clone()).await;
            if let Some(reason) = reason {
                assert_eq!(result.unwrap_err().reason.as_deref(), Some(reason));
            } else {
                let result = result.unwrap();
                assert!(result.ok);
                assert_eq!(result.status, 200);
                assert_eq!(result.url, format!("{url}/healthz"));
            }
            assert_eq!(
                server.join().unwrap(),
                ["/nested/healthz", "/nested/api/v1/mindstream/info/"]
            );
        }
    }

    #[tokio::test]
    async fn url_check_preserves_health_failures() {
        let (url, server) = serve_url_check(vec![(503, "unavailable".into())]);
        let result = check_etebase_server_url(url).await.unwrap();
        assert!(!result.ok);
        assert_eq!(result.status, 503);
        assert_eq!(server.join().unwrap(), ["/nested/healthz"]);
    }

    #[tokio::test]
    async fn url_check_does_not_follow_redirects() {
        let (url, server) = serve_url_check(vec![(301, String::new())]);
        let result = check_etebase_server_url(url).await.unwrap();
        assert!(!result.ok);
        assert_eq!(result.status, 301);
        assert_eq!(server.join().unwrap(), ["/nested/healthz"]);
    }

    #[test]
    fn server_address_comes_from_the_kind_of_server() {
        assert_eq!(
            resolve_server_url("managed", Some("https://ignored.example")).unwrap(),
            MANAGED_SERVER_URL
        );
        assert_eq!(
            resolve_server_url("self-hosted", Some("  https://notes.example.com ")).unwrap(),
            "https://notes.example.com"
        );
        assert!(resolve_server_url("self-hosted", Some("  ")).is_err());
        assert!(resolve_server_url("self-hosted", None).is_err());
        assert!(resolve_server_url("local-only", None).is_err());
    }
}
