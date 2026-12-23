//! Etebase authentication: login, logout, and session restore.
//!
//! The user's password is **never** persisted. After a successful
//! `Account::login`, we generate a random 32-byte key, encrypt the saved
//! account state with it via `Account::save(Some(&key))`, then split the
//! result across two stores:
//!
//!   * the encryption key lives in the OS keystore (Windows Credential
//!     Manager / macOS Keychain / Linux Secret Service) under
//!     `mindstream-notes / etebase-session-key`;
//!   * the encrypted blob plus the username + server URL lives in
//!     `<app_data>/etebase.session` as JSON.
//!
//! Both pieces are required to unlock the session. A leak of the on-disk
//! file alone yields nothing without the keystore entry.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use etebase::utils::{from_base64, randombytes, to_base64};
use etebase::{Account, Client};
use keyring_core::Entry;
use mindstream_sync_core::server::health_url;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::db::Db;
use crate::error::{AppError, AppResult, CommandError, CommandResult};

pub mod account;
pub mod secret_file;

const KEYRING_SERVICE: &str = "mindstream-notes";
const KEYRING_ACCOUNT: &str = "etebase-session-key";
const SESSION_FILENAME: &str = "etebase.session";
/// Mirrors MANAGED_SERVER_URL in src/lib/api/auth.svelte.ts. There is no
/// managed service yet, so the name does not resolve.
const MANAGED_SERVER_URL: &str = "https://api.mindstream-notes.invalid/";
/// Timeout for the pre-sync reachability probe. Short: it only proves the
/// connection can be opened, and a doomed sync shouldn't stall behind a
/// long connect timeout every scheduler tick while offline.
const REACHABILITY_TIMEOUT_SECS: u64 = 6;

#[derive(Debug, Serialize, Deserialize)]
struct StoredSession {
    username: String,
    server_url: String,
    /// Output of `Account::save(Some(&key))`. Already encrypted.
    blob: String,
}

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
pub struct SessionInfo {
    pub username: String,
    pub server_url: String,
}

#[derive(Debug, Serialize)]
pub struct ServerCheckResult {
    pub ok: bool,
    pub status: u16,
    pub url: String,
}

fn session_path(app: &AppHandle) -> AppResult<PathBuf> {
    let dir = crate::paths::app_data_dir(app)?;
    fs::create_dir_all(&dir)?;
    Ok(dir.join(SESSION_FILENAME))
}

fn session_path_readonly(app: &AppHandle) -> AppResult<PathBuf> {
    Ok(crate::paths::app_data_dir(app)?.join(SESSION_FILENAME))
}

/// Keyring account key for a profile. The `"default"` profile keeps the
/// historical un-namespaced key so an existing session survives the
/// upgrade to the profiles layout; every other profile namespaces with
/// its id so each has its own isolated Etebase credentials.
fn keyring_account_name(profile_id: &str) -> String {
    if profile_id == crate::profiles::DEFAULT_PROFILE_ID {
        KEYRING_ACCOUNT.to_string()
    } else {
        format!("{KEYRING_ACCOUNT}::{profile_id}")
    }
}

/// Resolve the keyring account key for the currently-active profile.
/// Falls back to the default (un-namespaced) key if profile state isn't
/// managed yet — matches the boot fallback in [`crate::paths`].
#[derive(Clone)]
struct CredentialIdentity {
    service: String,
    account: String,
}

fn credential_identity(app: &AppHandle, id: &str) -> CredentialIdentity {
    let service = app
        .try_state::<crate::environment::Environment>()
        .map(|environment| environment.credential_service.clone())
        .unwrap_or_else(|| KEYRING_SERVICE.to_string());
    CredentialIdentity {
        service,
        account: keyring_account_name(id),
    }
}

fn active_keyring_account(app: &AppHandle) -> CredentialIdentity {
    let id = app
        .try_state::<crate::paths::ActiveProfile>()
        .map(|p| p.id.clone())
        .unwrap_or_else(|| crate::profiles::DEFAULT_PROFILE_ID.to_string());
    credential_identity(app, &id)
}

fn keyring_entry(identity: &CredentialIdentity) -> AppResult<Entry> {
    crate::ensure_keyring();
    Entry::new(&identity.service, &identity.account)
        .map_err(|e| AppError::InvalidArg(format!("keyring: {e}")))
}

/// Best-effort removal of a profile's stored Etebase session key. Called
/// when a vault is deleted so its credential doesn't outlive its data.
/// Silent on any failure — the entry may simply not exist (the vault was
/// never signed in).
pub fn forget_profile_keyring(app: &AppHandle, profile_id: &str) {
    let identity = credential_identity(app, profile_id);
    if let Ok(entry) = keyring_entry(&identity) {
        let _ = entry.delete_credential();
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

pub(crate) fn client_for(server_url: &str) -> AppResult<Client> {
    Ok(mindstream_sync_core::server::client_for(
        server_url,
        &mindstream_sync_core::device::name(),
    )?)
}

fn read_stored(path: &Path) -> AppResult<Option<StoredSession>> {
    if !path.exists() {
        return Ok(None);
    }
    let raw = fs::read(path)?;
    let stored: StoredSession = serde_json::from_slice(&raw)
        .map_err(|e| AppError::InvalidArg(format!("session file corrupt: {e}")))?;
    Ok(Some(stored))
}

/// Which sign-in a session is, read once with its account: a sign-out and a
/// new sign-in can replace the files while a request is out.
pub struct SignIn {
    /// The key the session file is sealed under. New with every sign-in and
    /// kept across a password change, so it tells a later sign-in apart from
    /// the one a request was made with.
    key: String,
    /// The user and server the account is for.
    pub info: SessionInfo,
}

impl SignIn {
    /// What seals the room keys this device keeps. `None` for a key that
    /// cannot: then none is kept or read, and the server is asked instead.
    pub(crate) fn room_key_seal(&self) -> Option<crate::sync::room_keys::Seal> {
        room_key_seal_of(&self.key)
    }
}

fn read_session_key(keyring_account: &CredentialIdentity) -> AppResult<String> {
    keyring_entry(keyring_account)?
        .get_password()
        .map_err(|e| AppError::InvalidArg(format!("keyring read: {e}")))
}

fn restore_account(
    stored: &StoredSession,
    keyring_account: &CredentialIdentity,
) -> AppResult<Account> {
    restore_with_key(stored, &read_session_key(keyring_account)?)
}

fn restore_with_key(stored: &StoredSession, key_b64: &str) -> AppResult<Account> {
    let key =
        from_base64(key_b64).map_err(|e| AppError::InvalidArg(format!("keyring decode: {e}")))?;
    let client = client_for(&stored.server_url)?;
    Account::restore(client, &stored.blob, Some(&key))
        .map_err(|e| AppError::InvalidArg(format!("etebase restore: {e}")))
}

/// Held while a session is written or ended here, so a sign-in cannot land
/// between [`end_if_signed_in`] finding the sign-in it ends and removing it.
static SESSION_FILES: Mutex<()> = Mutex::new(());

fn session_files() -> MutexGuard<'static, ()> {
    SESSION_FILES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Keep a freshly opened session: the account goes to disk encrypted under
/// a new random key, and the key goes to the system's keystore. Blocking,
/// like everything that touches an `Account`.
fn store_session(
    path: &Path,
    keyring_account: &CredentialIdentity,
    username: &str,
    server_url: &str,
    account: &Account,
) -> AppResult<SessionInfo> {
    let key = randombytes(32);
    let blob = account
        .save(Some(&key))
        .map_err(|e| AppError::InvalidArg(format!("save session: {e}")))?;
    let key_b64 = to_base64(&key).map_err(|e| AppError::InvalidArg(format!("encode key: {e}")))?;
    let stored = StoredSession {
        username: username.to_string(),
        server_url: server_url.to_string(),
        blob,
    };
    write_session(path, &keyring_entry(keyring_account)?, &key_b64, &stored)?;
    Ok(SessionInfo {
        username: stored.username,
        server_url: stored.server_url,
    })
}

fn write_session(path: &Path, key: &Entry, key_b64: &str, stored: &StoredSession) -> AppResult<()> {
    let bytes = serde_json::to_vec(stored).map_err(|e| AppError::InvalidArg(e.to_string()))?;
    let _files = session_files();
    key.set_password(key_b64)
        .map_err(|e| AppError::InvalidArg(format!("keyring write: {e}")))?;
    if let Err(e) = fs::write(path, bytes) {
        // Roll back the keyring write so we don't leave half a session behind.
        let _ = key.delete_credential();
        return Err(AppError::InvalidArg(format!("write session: {e}")));
    }
    Ok(())
}

/// Write an account that changed, after a new password, over the session
/// file, under the key the keystore already holds. Without this the next
/// start would restore the keys of the old password and could not ask for
/// the password again where the server wants proof of it.
fn persist_account(app: &AppHandle, account: &Account) -> AppResult<()> {
    let path = session_path(app)?;
    // Signed out in the meantime: nothing to update.
    let Some(stored) = read_stored(&path)? else {
        return Ok(());
    };
    let key_b64 = keyring_entry(&active_keyring_account(app))?
        .get_password()
        .map_err(|e| AppError::InvalidArg(format!("keyring read: {e}")))?;
    let key =
        from_base64(&key_b64).map_err(|e| AppError::InvalidArg(format!("keyring decode: {e}")))?;
    let blob = account
        .save(Some(&key))
        .map_err(|e| AppError::InvalidArg(format!("save session: {e}")))?;
    let updated = StoredSession { blob, ..stored };
    let bytes = serde_json::to_vec(&updated).map_err(|e| AppError::InvalidArg(e.to_string()))?;
    fs::write(&path, bytes)?;
    Ok(())
}

/// What seals the room keys this device keeps, for the session that is
/// signed in. `None` when nobody is, or when the keystore will not say:
/// then no key is kept or read, and the server is asked as before.
pub(crate) fn room_key_seal(app: &AppHandle) -> Option<crate::sync::room_keys::Seal> {
    let secret = keyring_entry(&active_keyring_account(app))
        .ok()?
        .get_password()
        .ok()?;
    room_key_seal_of(&secret)
}

fn room_key_seal_of(key_b64: &str) -> Option<crate::sync::room_keys::Seal> {
    let secret = from_base64(key_b64).ok()?;
    crate::sync::room_keys::Seal::from_session_secret(&secret).ok()
}

fn clear_local_state(path: &Path, keyring_account: &CredentialIdentity) {
    let _ = fs::remove_file(path);
    if let Ok(entry) = keyring_entry(keyring_account) {
        let _ = entry.delete_credential();
    }
}

/// Remove the session in `path` and `key`, if it is still the sign-in
/// `ended`. What it returns keeps a new sign-in out until the caller has
/// finished ending this one.
fn end_if_signed_in(path: &Path, key: &Entry, ended: &SignIn) -> Option<MutexGuard<'static, ()>> {
    let files = session_files();
    if key.get_password().ok().as_deref() != Some(ended.key.as_str()) {
        return None;
    }
    let _ = fs::remove_file(path);
    let _ = key.delete_credential();
    Some(files)
}

/// Re-hydrate the Etebase `Account` from the on-disk session blob and the
/// OS-keystore-held encryption key. Cheap (no Argon2id) — sync calls this
/// on every cycle rather than caching the live Account, which would
/// require a `Mutex<Option<Account>>` in app state.
///
/// `Ok(None)` means "user is signed out"; an `Err` means we *thought* there
/// was a session but couldn't unlock it (corrupt file, missing keychain
/// entry, server URL invalid, …).
/// Friendly identifiers for the currently-signed-in account, read
/// from the on-disk session file without touching the keyring. Used by
/// the backup module to stamp username + server URL into the manifest
/// — we only need the bytes the JSON file already holds, no decrypted
/// `Account` and no Etebase round-trip. Returns `None` for signed-out
/// installs.
pub fn read_session_info(app: &AppHandle) -> AppResult<Option<SessionInfo>> {
    let path = session_path_readonly(app)?;
    let Some(stored) = read_stored(&path)? else {
        return Ok(None);
    };
    Ok(Some(SessionInfo {
        username: stored.username,
        server_url: stored.server_url,
    }))
}

/// Do locally what a sign-out does, because the server has ended this
/// device's session: it was signed out from another device, the password
/// was changed, or the account was closed.
///
/// There is no request to make, the server has forgotten us already. The
/// session file and its key go, the sync cursors are reset as on any
/// sign-out, and the UI is told so it can show the device as signed out.
/// The notes stay.
///
/// The app used to answer a rejected token by signing in again with the
/// key it keeps, with nobody asked. That would undo each of the three
/// things above, and it would step around a second factor. Signing in is
/// now always something a person does.
///
/// `ended` is the sign-in the refused request was made with. Does nothing
/// when the device is already signed out, or signed in again since.
pub fn end_session_locally(app: &AppHandle, ended: &SignIn) {
    let Ok(path) = session_path(app) else {
        return;
    };
    let Ok(Some(info)) = read_session_info(app) else {
        return;
    };
    let Ok(key) = keyring_entry(&active_keyring_account(app)) else {
        return;
    };
    let Some(files) = end_if_signed_in(&path, &key, ended) else {
        log::info!("[auth] a refusal for an earlier sign-in came back; the current one stays");
        return;
    };
    if let Some(db) = app.try_state::<Db>() {
        if let Err(err) = mindstream_sync_core::session::reset_sync_cursors(db.inner()) {
            log::warn!("[auth] reset_sync_cursors after the session ended: {err}");
        }
    }
    drop(files);
    log::warn!(
        "[auth] {} ended this device's session; signed out locally",
        info.server_url
    );
    let event_name = crate::app_events::AppEvent::SessionEnded.as_str();
    if let Err(err) = app.emit(event_name, &info) {
        log::warn!("[auth] failed to emit {event_name}: {err}");
    }
}

/// Refuse a server on another protocol level than this app's before a
/// signed-in device writes to it outside a sync, see [`account::check_server`].
/// Signed out, there is nothing to check.
pub fn check_session_server(app: &AppHandle) -> AppResult<()> {
    match read_session_info(app)? {
        Some(info) => Ok(account::check_server(&info.server_url)?),
        None => Ok(()),
    }
}

pub fn try_restore(app: &AppHandle) -> AppResult<Option<Account>> {
    Ok(try_restore_signed_in(app)?.map(|(account, _)| account))
}

/// [`try_restore`], with the sign-in the account is of: its user and server,
/// and what to hand [`end_session_locally`] if the server refuses it.
pub fn try_restore_signed_in(app: &AppHandle) -> AppResult<Option<(Account, SignIn)>> {
    restore_signed_in(&session_path(app)?, || {
        read_session_key(&active_keyring_account(app))
    })
}

pub(crate) fn restore_signed_in(
    path: &Path,
    read_key: impl FnOnce() -> AppResult<String>,
) -> AppResult<Option<(Account, SignIn)>> {
    let Some(stored) = read_stored(path)? else {
        return Ok(None);
    };
    let key = read_key()?;
    let account = restore_with_key(&stored, &key)?;
    let info = SessionInfo {
        username: stored.username,
        server_url: stored.server_url,
    };
    Ok(Some((account, SignIn { key, info })))
}

/// Cheap presence check: true iff both halves of a session — the on-disk
/// session blob and the keyring-held wrapper key — exist. Does not
/// attempt to decrypt the blob (would require a network-capable
/// `Client::new`, which we want to avoid on hot paths like
/// `note_room_info`). Both pieces are required to actually unlock the
/// session, so their joint presence is the right gate for "is a user
/// signed in?".
pub fn has_session(app: &AppHandle) -> bool {
    let Ok(path) = session_path(app) else {
        return false;
    };
    if !path.exists() {
        return false;
    }
    let Ok(entry) = keyring_entry(&active_keyring_account(app)) else {
        return false;
    };
    entry.get_password().is_ok()
}

#[tauri::command]
pub async fn etebase_login(args: LoginArgs, app: AppHandle) -> CommandResult<SessionInfo> {
    let job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    let server_url = resolve_server_url(&args.server_type, args.server_url.as_deref())?;
    account::compatible_server(&server_url).await?;
    let path = session_path(&app)?;
    let keyring_account = active_keyring_account(&app);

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
        Ok(store_session(
            &path,
            &keyring_account,
            &args.username,
            &server_url,
            &account,
        )?)
    })
    .await
    .map_err(|e| CommandError::task(format!("login task: {e}")))?
}

#[tauri::command]
pub async fn etebase_logout(app: AppHandle) -> CommandResult<()> {
    let job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    let path = session_path(&app).map_err(String::from)?;
    let stored = read_stored(&path).map_err(String::from)?;
    let keyring_account = active_keyring_account(&app);

    if let Some(stored) = stored {
        // Both `restore_account` and `account.logout()` end up
        // constructing tokio runtimes inside reqwest's blocking client.
        // Dropping such a runtime from an async context panics — tokio
        // refuses to block-wait for its worker threads on an async
        // worker. Doing the whole etebase-side dance inside one
        // spawn_blocking keeps every runtime construction *and* drop
        // pinned to the blocking pool, where blocking is allowed.
        //
        // Best-effort: if restore or logout fails (offline, key missing,
        // server gone) we still wipe local state below — that's the
        // user's clear intent.
        let keyring_account = keyring_account.clone();
        let blocking_job = job.clone();
        let logout_result = tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
            let _job = blocking_job;
            let account = restore_account(&stored, &keyring_account)
                .map_err(|e| format!("restore session: {e}"))?;
            account.logout().map_err(|e| format!("logout: {e}"))?;
            Ok(())
        })
        .await;
        match logout_result {
            Ok(Ok(())) => {}
            Ok(Err(err)) => log::warn!("[auth] remote logout failed: {err}"),
            Err(err) => log::warn!("[auth] remote logout task failed: {err}"),
        }
    }

    // The room keys this device keeps are sealed under a key derived from
    // the secret that is deleted below, so they stop being readable here,
    // and `reset_sync_cursors` deletes the rows. A room also takes a
    // ticket, which only a signed-in device is given.
    clear_local_state(&path, &keyring_account);

    // Drop sync cursors after the session file is gone, so a crash here
    // leaves the user in a "no session, no cursors" state rather than
    // "no session, stale cursors" (which is the bug we're fixing).
    // Best-effort: the user clearly intended to log out, so we don't
    // want a DB hiccup to turn into a logout failure they have to
    // retry. Worst case: pull_folders self-heals from bad_stoken on
    // the next login.
    if let Some(db) = app.try_state::<Db>() {
        if let Err(err) = mindstream_sync_core::session::reset_sync_cursors(db.inner()) {
            log::warn!("[auth] reset_sync_cursors on logout: {err}");
        }
    }

    Ok(())
}

#[tauri::command]
pub async fn etebase_session(app: AppHandle) -> CommandResult<Option<SessionInfo>> {
    let path = session_path(&app).map_err(String::from)?;
    let Some(stored) = read_stored(&path).map_err(String::from)? else {
        return Ok(None);
    };
    Ok(Some(SessionInfo {
        username: stored.username,
        server_url: stored.server_url,
    }))
}

/// Probe whether `server_url` accepts connections at all. Any HTTP
/// response — even a 4xx/5xx — counts as reachable; only a transport
/// failure (DNS, connect, TLS, timeout) returns `Err`. Used as a
/// pre-sync guard so an unreachable self-hosted / VPN-gated server
/// surfaces as one clear "offline" signal instead of a storm of failed
/// sync requests. Hits the same `/healthz` path as
/// [`check_etebase_server_url`], unauthenticated, with a short timeout.
pub async fn probe_server_reachable(server_url: &str) -> Result<(), String> {
    let url = health_url(server_url).map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(REACHABILITY_TIMEOUT_SECS))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| format!("reachability client: {e}"))?;
    client
        .get(url)
        .send()
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// A healthy endpoint only passes once its server identity and protocol are compatible.
#[tauri::command]
pub async fn check_etebase_server_url(server_url: String) -> CommandResult<ServerCheckResult> {
    let url = health_url(&server_url).map_err(|e| e.to_string())?;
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
    use keyring_core::api::CredentialApi;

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

    /// A keystore entry that fails a test touching it without holding
    /// [`SESSION_FILES`].
    struct LockedOnly(keyring_core::mock::Cred);

    impl LockedOnly {
        fn check() {
            assert!(
                SESSION_FILES.try_lock().is_err(),
                "the keystore was touched without the session lock"
            );
        }
    }

    impl CredentialApi for LockedOnly {
        fn set_secret(&self, secret: &[u8]) -> keyring_core::Result<()> {
            Self::check();
            self.0.set_secret(secret)
        }
        fn get_secret(&self) -> keyring_core::Result<Vec<u8>> {
            Self::check();
            self.0.get_secret()
        }
        fn delete_credential(&self) -> keyring_core::Result<()> {
            Self::check();
            self.0.delete_credential()
        }
        fn get_credential(
            &self,
        ) -> keyring_core::Result<Option<std::sync::Arc<keyring_core::Credential>>> {
            Ok(None)
        }
        fn get_specifiers(&self) -> Option<(String, String)> {
            self.0.get_specifiers()
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    #[test]
    fn a_refusal_ends_only_the_sign_in_it_was_for() {
        let dir = std::env::temp_dir().join(format!("ms-session-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(SESSION_FILENAME);
        let keystore = std::sync::Arc::new(LockedOnly(keyring_core::mock::Cred {
            specifiers: ("disposable-service".into(), KEYRING_ACCOUNT.into()),
            inner: std::sync::Mutex::new(std::cell::RefCell::new(Default::default())),
        }));
        let key = Entry::new_with_credential(keystore.clone());
        let sign_in = |key: &str| SignIn {
            key: key.into(),
            info: SessionInfo {
                username: "ann".into(),
                server_url: "https://notes.example.com".into(),
            },
        };
        let first = sign_in("first");

        // Signed out and in again while a request of the first sign-in was
        // out, and that request comes back refused.
        let stored = StoredSession {
            username: "ann".into(),
            server_url: "https://notes.example.com".into(),
            blob: "second session".into(),
        };
        write_session(&path, &key, "second", &stored).unwrap();
        assert!(end_if_signed_in(&path, &key, &first).is_none());
        assert!(path.exists());
        assert_eq!(keystore.0.get_password().unwrap(), "second");

        let second = sign_in("second");
        let ending = end_if_signed_in(&path, &key, &second);
        assert!(ending.is_some());
        drop(ending);
        assert!(!path.exists());
        assert!(keystore.0.get_password().is_err());
        fs::remove_dir_all(&dir).unwrap();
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

    #[test]
    fn plain_http_only_reaches_local_servers() {
        for local in [
            "http://localhost:8080",
            "http://notes.localhost",
            "http://nas.local:3735",
            "http://nas.lan",
            "http://localhost.:8080",
            "http://nas.local.:3735",
            "http://127.0.0.1:8080",
            "http://10.0.0.5",
            "http://172.16.1.1",
            "http://192.168.1.20/notes",
            "http://169.254.0.9",
            "http://100.101.102.103",
            "http://[::1]:8080",
            "http://[fd12::1]",
            "http://[fe80::1]",
            "http://[::ffff:192.168.0.1]",
            "https://notes.example.com",
        ] {
            assert!(
                mindstream_sync_core::server::parse_server_url(local).is_ok(),
                "{local}"
            );
        }
        for remote in [
            "http://notes.example.com",
            "http://nas",
            "http://8.8.8.8",
            "http://172.32.0.1",
            "http://100.128.0.1",
            "http://[2001:db8::1]",
            "http://[::ffff:8.8.8.8]",
            "http://localhost.example.com",
            "http://nas.local.example.com",
            "http://nas.local..",
            "http://notes.example.com.",
            "http://example.lane",
            "ftp://localhost",
        ] {
            assert!(
                mindstream_sync_core::server::parse_server_url(remote).is_err(),
                "{remote}"
            );
            assert!(client_for(remote).is_err(), "{remote}");
        }
    }

    #[test]
    fn default_profile_keeps_unnamespaced_keyring_key() {
        // Back-compat: a migrated single-vault install must keep finding
        // its existing keyring entry, so the default profile maps to the
        // historical un-namespaced account key.
        assert_eq!(keyring_account_name("default"), KEYRING_ACCOUNT);
    }

    #[test]
    fn non_default_profiles_namespace_the_keyring_key() {
        assert_eq!(
            keyring_account_name("work"),
            format!("{KEYRING_ACCOUNT}::work")
        );
        assert_ne!(keyring_account_name("work"), keyring_account_name("home"));
    }
}
