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
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use etebase::utils::{from_base64, randombytes, to_base64};
use etebase::{Account, Client};
use keyring_core::Entry;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::db::Db;
use crate::error::{AppError, AppResult, CommandError, CommandResult};

pub mod account;
pub mod secret_file;

const KEYRING_SERVICE: &str = "mindstream-notes";
const KEYRING_ACCOUNT: &str = "etebase-session-key";
const SESSION_FILENAME: &str = "etebase.session";
const APP_NAME: &str = "Mindstream Notes";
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

/// What this device calls itself to the server. It is the name the device
/// goes by in the account's list of signed-in devices, so it should let the
/// user tell their devices apart: the app, the machine's name where the
/// system gives one, and the system. No word of any language, because the
/// list shows it as it is to a user of any.
pub(crate) fn device_name() -> String {
    let machine = ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .find_map(|name| std::env::var(name).ok())
        .unwrap_or_default();
    describe_device(&machine, std::env::consts::OS)
}

fn describe_device(machine: &str, os: &str) -> String {
    let system = match os {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        "android" => "Android",
        "ios" => "iOS",
        other => other,
    };
    // The name travels in a header. Keep what a header can carry.
    let machine: String = machine
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
        .take(60)
        .collect();
    if machine.is_empty() {
        format!("{APP_NAME} ({system})")
    } else {
        format!("{APP_NAME} ({machine}, {system})")
    }
}

pub(crate) fn client_for(server_url: &str) -> AppResult<Client> {
    parse_server_url(server_url)?;
    Client::new_with_format(
        &device_name(),
        server_url,
        crate::sync::format::SPACE_FORMAT,
    )
    .map_err(|e| AppError::InvalidArg(format!("etebase client: {e}")))
}

/// Parse a sync server address. Plain http is only for a server on this
/// device or a private network: anywhere else the login exchange and the
/// session token would cross the internet readable by anyone on the path.
/// Requests to the server never follow redirects, like the Etebase client,
/// so a server cannot send them on to a plain http address.
pub(crate) fn parse_server_url(server_url: &str) -> AppResult<Url> {
    let url =
        Url::parse(server_url).map_err(|e| AppError::InvalidArg(format!("server URL: {e}")))?;
    match url.scheme() {
        "https" => Ok(url),
        "http" if url.host_str().is_some_and(is_local_host) => Ok(url),
        "http" => Err(AppError::InvalidArg(
            "server URL must use https:// unless the server is on this device or a private network"
                .into(),
        )),
        _ => Err(AppError::InvalidArg(
            "server URL must use http:// or https://".into(),
        )),
    }
}

fn is_local_host(host: &str) -> bool {
    if host == "localhost"
        || [".localhost", ".local", ".lan"]
            .iter()
            .any(|suffix| host.ends_with(suffix))
    {
        return true;
    }
    let is_local_v4 = |ip: Ipv4Addr| {
        let [a, b, ..] = ip.octets();
        // 100.64.0.0/10 is shared address space, where Tailscale and other
        // mesh VPNs number their peers.
        ip.is_loopback() || ip.is_private() || ip.is_link_local() || (a == 100 && b & 0xc0 == 64)
    };
    match host.trim_start_matches('[').trim_end_matches(']').parse() {
        Ok(IpAddr::V4(ip)) => is_local_v4(ip),
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || ip.to_ipv4_mapped().is_some_and(is_local_v4)
        }
        Err(_) => false,
    }
}

fn health_url(server_url: &str) -> AppResult<Url> {
    let mut url = parse_server_url(server_url)?;
    url.set_query(None);
    url.set_fragment(None);
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    url.join("healthz")
        .map_err(|e| AppError::InvalidArg(format!("health URL: {e}")))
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

fn restore_account(
    stored: &StoredSession,
    keyring_account: &CredentialIdentity,
) -> AppResult<Account> {
    let key_b64 = keyring_entry(keyring_account)?
        .get_password()
        .map_err(|e| AppError::InvalidArg(format!("keyring read: {e}")))?;
    let key =
        from_base64(&key_b64).map_err(|e| AppError::InvalidArg(format!("keyring decode: {e}")))?;
    let client = client_for(&stored.server_url)?;
    Account::restore(client, &stored.blob, Some(&key))
        .map_err(|e| AppError::InvalidArg(format!("etebase restore: {e}")))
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
    keyring_entry(keyring_account)?
        .set_password(&key_b64)
        .map_err(|e| AppError::InvalidArg(format!("keyring write: {e}")))?;

    let stored = StoredSession {
        username: username.to_string(),
        server_url: server_url.to_string(),
        blob,
    };
    let bytes = serde_json::to_vec(&stored).map_err(|e| AppError::InvalidArg(e.to_string()))?;
    if let Err(e) = fs::write(path, bytes) {
        // Roll back the keyring write so we don't leave half a session behind.
        if let Ok(entry) = keyring_entry(keyring_account) {
            let _ = entry.delete_credential();
        }
        return Err(AppError::InvalidArg(format!("write session: {e}")));
    }
    Ok(SessionInfo {
        username: stored.username,
        server_url: stored.server_url,
    })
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
    let secret = from_base64(&secret).ok()?;
    crate::sync::room_keys::Seal::from_session_secret(&secret).ok()
}

fn clear_local_state(path: &Path, keyring_account: &CredentialIdentity) {
    let _ = fs::remove_file(path);
    if let Ok(entry) = keyring_entry(keyring_account) {
        let _ = entry.delete_credential();
    }
}

/// Wipe the server-bound state a sign-out leaves stale, so the next login
/// works whether it is to the same account or another.
///
/// What gets cleared:
///
///   * every space's pull cursor, the account's cursor and the vault's
///     collection uid. Tied to whichever server we were just on.
///     Surviving this across logout produced the original `bad_stoken`
///     error when signing in to a different server.
///   * `etebase_uid` / `etebase_etag` on vault rows and attachments —
///     they point at the vault of the account that signed out. Pushing
///     dirty rows with stale UIDs is the "fetch note <uid>: Server error"
///     failure: push_notes tries to update an item that doesn't exist.
///
/// What stays: queued deletes, the shared folders' spaces and their rows'
/// items, which account the database synced with, and for a vault row the
/// item it was (`from_uid`).
/// A move this device made and has not sent starts from such an item,
/// and one another device made meanwhile is only known by it
/// (`sync::claim`). On another server or account a queued delete names an
/// item that is not there and goes unsent, and the shared folders are
/// gone with their rows.
///
/// Every row also gets `dirty = 1` so the next sync pushes a fresh
/// copy of everything to whatever server the user logs into.
///
/// Cost on a **same-server** re-login: a full re-pull followed by a
/// full re-push, since every row is dirty. It does *not* duplicate the
/// vault — `ensure_vault` lists before it creates, and the server keeps
/// one vault per account, so the existing vault is re-adopted, and `sync::run` pulls before it pushes,
/// so the pull re-attaches each `etebase_uid` by matching the payload's
/// own id (see `apply_note_payload`, which keys on `notes.id`). The
/// push then updates those items in place. Covered by
/// `apply_note_relinks_a_row_whose_etebase_uid_was_cleared`.
fn reset_sync_cursors(db: &Db) -> AppResult<()> {
    db.with_conn_mut(|c| {
        let tx = c.transaction()?;
        // A vault row keeps the item it was, as the one its next item comes
        // from. Another device may move it meanwhile, and the delete it sees
        // on signing back in names that item (`sync::claim`).
        if let Some(vault) = mindstream_storage_core::spaces::vault_collection(&tx)? {
            for table in ["notes", "collections"] {
                tx.execute(
                    &format!(
                        "UPDATE {table} SET from_space = ?1, from_uid = etebase_uid
                          WHERE space_id = 'vault' AND etebase_uid IS NOT NULL
                            AND claim = 'home'"
                    ),
                    rusqlite::params![vault],
                )?;
            }
        }
        tx.execute(
            "UPDATE spaces SET stoken = NULL, holds = 0,
                    collection_uid = CASE WHEN kind = 'vault' THEN NULL ELSE collection_uid END",
            [],
        )?;
        tx.execute("UPDATE account SET stoken = NULL", [])?;
        tx.execute("DELETE FROM moves_seen", [])?;
        // The room keys kept here were sealed for the session that is
        // ending. Nothing can open them once its secret is gone, and the
        // next sign-in brings them again.
        crate::sync::room_keys::forget_all(&tx)?;
        tx.execute(
            "UPDATE notes SET dirty = 1,
                    etebase_uid = CASE WHEN space_id = 'vault' THEN NULL ELSE etebase_uid END,
                    etebase_etag = CASE WHEN space_id = 'vault' THEN NULL ELSE etebase_etag END",
            [],
        )?;
        tx.execute(
            "UPDATE collections SET dirty = 1,
                    etebase_uid = CASE WHEN space_id = 'vault' THEN NULL ELSE etebase_uid END,
                    etebase_etag = CASE WHEN space_id = 'vault' THEN NULL ELSE etebase_etag END",
            [],
        )?;
        tx.execute(
            "UPDATE assets SET etebase_uid = NULL, etebase_etag = NULL, dirty = 1",
            [],
        )?;
        tx.commit()?;
        Ok(())
    })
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
    let path = session_path(app)?;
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
/// Does nothing when the device is already signed out.
pub fn end_session_locally(app: &AppHandle) {
    let Ok(path) = session_path(app) else {
        return;
    };
    let Ok(Some(info)) = read_session_info(app) else {
        return;
    };
    clear_local_state(&path, &active_keyring_account(app));
    if let Some(db) = app.try_state::<Db>() {
        if let Err(err) = reset_sync_cursors(db.inner()) {
            log::warn!("[auth] reset_sync_cursors after the session ended: {err}");
        }
    }
    log::warn!(
        "[auth] {} ended this device's session; signed out locally",
        info.server_url
    );
    let event_name = crate::app_events::AppEvent::SessionEnded.as_str();
    if let Err(err) = app.emit(event_name, &info) {
        log::warn!("[auth] failed to emit {event_name}: {err}");
    }
}

pub fn try_restore(app: &AppHandle) -> AppResult<Option<Account>> {
    let path = session_path(app)?;
    let Some(stored) = read_stored(&path)? else {
        return Ok(None);
    };
    let account = active_keyring_account(app);
    Ok(Some(restore_account(&stored, &account)?))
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
        if let Err(err) = reset_sync_cursors(db.inner()) {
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
    let url = health_url(&server_url).map_err(String::from)?;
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
        account::fetch_server_info(&client, &server_url).await?;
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
    use crate::db::open_memory_for_tests;
    use rusqlite::params;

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

    /// Seed the DB to look like a device that successfully synced
    /// against a previous server: cursors, tombstones, and per-row
    /// etebase_uid/etag on a note, a collection, and an asset.
    fn seed_synced_state(db: &Db) {
        db.with_conn_mut(|c| {
            let tx = c.transaction().unwrap();
            tx.execute(
                "UPDATE spaces SET collection_uid = 'old-vault', stoken = 'old-stoken', holds = 1
                  WHERE id = 'vault'",
                [],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO account (id, server_url, username, stoken)
                 VALUES (1, 'https://old.example', 'ada', 'old-account-stoken')",
                [],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO tombstones (kind, etebase_uid, queued_at, space_id)
                 VALUES ('note', 'old-dead-note', 1, 'vault')",
                [],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO notes (id, title, body, created, modified,
                                    etebase_uid, etebase_etag, dirty)
                 VALUES ('n1', 'Note', '', 1, 1,
                         'old-note-uid', 'old-note-etag', 0)",
                [],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO collections (id, name, parent_collection_id,
                                         created, modified,
                                         etebase_uid, etebase_etag, dirty)
                 VALUES ('c1', 'Folder', NULL, 1, 1,
                         'old-col-uid', 'old-col-etag', 0)",
                [],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size,
                                    created, modified,
                                    etebase_uid, etebase_etag, dirty, content_hash)
                 VALUES ('a1', 'n1', 'image/png', X'89504E47', 4,
                         1, 1,
                         'old-asset-uid', 'old-asset-etag', 0, 'hash_' || 'a1')",
                [],
            )
            .unwrap();
            tx.commit().unwrap();
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn device_is_named_by_app_machine_and_system() {
        assert_eq!(
            describe_device("DESKTOP-7QK2", "windows"),
            "Mindstream Notes (DESKTOP-7QK2, Windows)"
        );
        assert_eq!(
            describe_device("anns-macbook.local", "macos"),
            "Mindstream Notes (anns-macbook.local, macOS)"
        );
        // No machine name to be had, on a phone for one.
        assert_eq!(describe_device("", "android"), "Mindstream Notes (Android)");
        assert_eq!(
            describe_device("  ", "freebsd"),
            "Mindstream Notes (freebsd)"
        );
    }

    #[test]
    fn device_name_keeps_only_what_a_header_can_carry() {
        assert_eq!(
            describe_device("Büro\r\nX-Evil: 1", "linux"),
            "Mindstream Notes (BroX-Evil 1, Linux)"
        );
        let long = "a".repeat(500);
        assert_eq!(
            describe_device(&long, "linux"),
            format!("Mindstream Notes ({}, Linux)", "a".repeat(60))
        );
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
            assert!(parse_server_url(local).is_ok(), "{local}");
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
            "http://example.lane",
            "ftp://localhost",
        ] {
            assert!(parse_server_url(remote).is_err(), "{remote}");
            assert!(client_for(remote).is_err(), "{remote}");
        }
    }

    #[test]
    fn reset_sync_cursors_forgets_the_vaults_items_and_keeps_what_a_move_needs() {
        let db = open_memory_for_tests();
        seed_synced_state(&db);
        // A room key this device kept for the session that is ending.
        let seal = crate::sync::room_keys::Seal::from_session_secret(&[3; 32]).unwrap();
        db.with_conn(|c| {
            assert_eq!(crate::sync::room_keys::store(c, &seal, "n1", &[8; 32])?, 1);
            Ok(())
        })
        .unwrap();

        db.with_conn(|c| {
            mindstream_storage_core::spaces::share_for_tests(
                c,
                "scope",
                Some("read_write"),
                Some("bo"),
                false,
            )?;
            c.execute(
                "UPDATE spaces SET stoken = 'scope-stoken' WHERE id = 'scope'",
                [],
            )?;
            c.execute(
                "INSERT INTO notes (id, title, body, created, modified, space_id,
                                    etebase_uid, etebase_etag, dirty)
                 VALUES ('shared', 'Shared', '', 1, 1, 'scope', 'shared-uid', 'shared-etag', 0)",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        reset_sync_cursors(&db).unwrap();

        db.with_conn(|c| {
            let room_keys: i64 = c
                .query_row("SELECT COUNT(*) FROM room_keys", [], |r| r.get(0))
                .unwrap();
            assert_eq!(room_keys, 0, "kept room keys go at sign-out");
            // Every cursor and the vault's collection go; the shared
            // folder's space and who the account was stay.
            let cursors: Vec<(String, Option<String>, Option<String>, i64)> = {
                let mut stmt =
                    c.prepare("SELECT id, collection_uid, stoken, holds FROM spaces ORDER BY id")?;
                let rows =
                    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            assert_eq!(
                cursors,
                [
                    ("scope".into(), Some("scope".into()), None, 0),
                    ("vault".into(), None, None, 0)
                ]
            );
            let account: (String, Option<String>) =
                c.query_row("SELECT username, stoken FROM account", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
            assert_eq!(account, ("ada".into(), None));
            let from: (Option<String>, Option<String>) = c.query_row(
                "SELECT from_space, from_uid FROM notes WHERE id = 'n1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(
                from,
                (Some("old-vault".into()), Some("old-note-uid".into())),
                "a vault row keeps the item it was"
            );
            let tombstone_count: i64 = c
                .query_row("SELECT COUNT(*) FROM tombstones", [], |r| r.get(0))
                .unwrap();
            // A queued delete may start a move this device has not sent.
            assert_eq!(tombstone_count, 1);
            let shared: (Option<String>, i64) = c
                .query_row(
                    "SELECT etebase_uid, dirty FROM notes WHERE id = 'shared'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(shared, (Some("shared-uid".into()), 1));

            // Per-row server identifiers cleared, rows marked dirty.
            for (table, id) in [("notes", "n1"), ("collections", "c1"), ("assets", "a1")] {
                let (uid, etag, dirty): (Option<String>, Option<String>, i64) = c
                    .query_row(
                        &format!(
                            "SELECT etebase_uid, etebase_etag, dirty
                             FROM {table} WHERE id = ?1"
                        ),
                        params![id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .unwrap();
                assert_eq!(uid, None, "{table}.{id} etebase_uid should be NULL");
                assert_eq!(etag, None, "{table}.{id} etebase_etag should be NULL");
                assert_eq!(dirty, 1, "{table}.{id} should be marked dirty");
            }
            Ok(())
        })
        .unwrap();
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
