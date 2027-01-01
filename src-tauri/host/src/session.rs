//! The signed-in session of a vault: writing it at a sign-in, opening it for
//! every request, and removing it.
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
//!     `<vault>/etebase.session` as JSON.
//!
//! Both pieces are required to unlock the session. A leak of the on-disk
//! file alone yields nothing without the keystore entry.
//!
//! A machine without a keystore, such as a server nobody logs in to, can keep
//! the key in a file of its own instead. Only the `mindstream` program does
//! that, and only when it is told where: then whoever reads both files has
//! the session.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use etebase::utils::{from_base64, randombytes, to_base64};
use etebase::{Account, Client};
use keyring_core::Entry;
use mindstream_sync_core::error::from_server;
use mindstream_sync_core::server::{fetch_server_info, health_url, parse_server_info, ServerInfo};
use mindstream_sync_core::sync::room_keys::Seal;
use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::error::{AppError, AppResult};

const KEYRING_ACCOUNT: &str = "etebase-session-key";
const SESSION_FILENAME: &str = "etebase.session";
const SERVER_INFO_TIMEOUT: Duration = Duration::from_secs(8);
/// Timeout for the pre-sync reachability probe. Short: it only proves the
/// connection can be opened, and a doomed sync shouldn't stall behind a
/// long connect timeout every scheduler tick while offline.
const REACHABILITY_TIMEOUT_SECS: u64 = 6;
/// Long enough to type the password that unlocks the keystore.
const KEYSTORE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Serialize, Deserialize)]
struct StoredSession {
    username: String,
    server_url: String,
    /// Output of `Account::save(Some(&key))`. Already encrypted.
    blob: String,
    /// The file the key is in, when it is not in the system's keystore.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_file: Option<PathBuf>,
}

/// Where the key of a session is.
pub struct Key(KeyStore);

impl Key {
    /// Silent when there is none.
    pub fn delete(&self) {
        self.0.delete();
    }
}

enum KeyStore {
    System(Entry),
    File(PathBuf),
}

impl KeyStore {
    fn get(&self) -> AppResult<String> {
        match self {
            Self::System(entry) => entry
                .get_password()
                .map_err(|e| AppError::InvalidArg(format!("keyring read: {e}"))),
            Self::File(path) => Ok(fs::read_to_string(path)
                .map_err(|e| {
                    AppError::InvalidArg(format!("read the key file {}: {e}", path.display()))
                })?
                .trim()
                .to_string()),
        }
    }

    fn set(&self, key: &str) -> AppResult<()> {
        match self {
            Self::System(entry) => entry
                .set_password(key)
                .map_err(|e| AppError::InvalidArg(format!("keyring write: {e}"))),
            Self::File(path) => {
                crate::atomic_file::write_private(path, key.as_bytes()).map_err(|e| {
                    AppError::InvalidArg(format!("write the key file {}: {e}", path.display()))
                })
            }
        }
    }

    /// Silent when there is none.
    fn delete(&self) {
        match self {
            Self::System(entry) => drop(entry.delete_credential()),
            Self::File(path) => drop(fs::remove_file(path)),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionInfo {
    pub username: String,
    pub server_url: String,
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

/// Where a vault keeps its session.
#[derive(Clone)]
pub struct SessionStore {
    path: PathBuf,
    service: String,
    account: String,
}

pub fn client_for(server_url: &str) -> AppResult<Client> {
    mindstream_sync_core::server::client_for(server_url, &mindstream_sync_core::device::name())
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
    pub fn room_key_seal(&self) -> Option<Seal> {
        room_key_seal_of(&self.key)
    }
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

fn write_session(
    path: &Path,
    key: &KeyStore,
    key_b64: &str,
    stored: &StoredSession,
) -> AppResult<()> {
    let bytes = serde_json::to_vec(stored).map_err(|e| AppError::InvalidArg(e.to_string()))?;
    let _files = session_files();
    key.set(key_b64)?;
    if let Err(e) = fs::write(path, bytes) {
        // Take the key back so we don't leave half a session behind.
        key.delete();
        return Err(AppError::InvalidArg(format!("write session: {e}")));
    }
    Ok(())
}

fn room_key_seal_of(key_b64: &str) -> Option<Seal> {
    let secret = from_base64(key_b64).ok()?;
    Seal::from_session_secret(&secret).ok()
}

/// Remove the session in `path` and `key`, if it is still the sign-in
/// `ended`. What it returns keeps a new sign-in out until the caller has
/// finished ending this one.
fn end_if_signed_in(
    path: &Path,
    key: &KeyStore,
    ended: &SignIn,
) -> Option<MutexGuard<'static, ()>> {
    let files = session_files();
    if key.get().ok().as_deref() != Some(ended.key.as_str()) {
        return None;
    }
    let _ = fs::remove_file(path);
    key.delete();
    Some(files)
}

impl SessionStore {
    /// The session of the vault `id` in `directory`. `service` is the
    /// environment's name in the keystore.
    pub fn new(directory: &Path, id: &str, service: &str) -> Self {
        Self {
            path: directory.join(SESSION_FILENAME),
            service: service.to_string(),
            account: keyring_account_name(id),
        }
    }

    fn entry(&self) -> AppResult<Entry> {
        crate::keyring::ensure();
        Entry::new(&self.service, &self.account)
            .map_err(|e| AppError::InvalidArg(format!("keyring: {e}")))
    }

    /// Where the key of the session in the session file is.
    fn key_store(&self) -> AppResult<KeyStore> {
        match read_stored(&self.path)?.and_then(|stored| stored.key_file) {
            Some(path) => Ok(KeyStore::File(path)),
            None => Ok(KeyStore::System(self.entry()?)),
        }
    }

    fn read_key(&self) -> AppResult<String> {
        self.key_store()?.get()
    }

    /// Fails when this machine has no keystore that takes a key, which is
    /// asked before a sign-in so that it does not fail at the last step. Only
    /// a write finds out: a locked keystore still answers a search. It then
    /// asks the user, and waits for ever where nobody can see it ask.
    pub fn check_keystore(&self) -> AppResult<()> {
        let (answer, answered) = std::sync::mpsc::channel();
        let (service, account) = (self.service.clone(), format!("{}::check", self.account));
        std::thread::spawn(move || {
            crate::keyring::ensure();
            let written = Entry::new(&service, &account).and_then(|entry| {
                entry.set_password("check")?;
                entry.delete_credential()
            });
            let _ = answer.send(written.map_err(|e| no_keystore(&e.to_string())));
        });
        answered
            .recv_timeout(KEYSTORE_TIMEOUT)
            .unwrap_or_else(|_| Err(no_keystore("it is locked, or waits for an answer")))
    }

    /// The signed-in user and server, read from the session file without
    /// touching the keyring. `None` while signed out.
    pub fn info(&self) -> AppResult<Option<SessionInfo>> {
        Ok(read_stored(&self.path)?.map(|stored| SessionInfo {
            username: stored.username,
            server_url: stored.server_url,
        }))
    }

    /// Cheap presence check: true iff both halves of a session exist. Does
    /// not attempt to decrypt the blob.
    pub fn exists(&self) -> bool {
        self.path.exists() && self.read_key().is_ok()
    }

    /// Re-hydrate the Etebase `Account`, with the sign-in it is of: its user
    /// and server, and what to hand [`Self::end`] if the server refuses it.
    /// Cheap (no Argon2id), so a sync calls this every time and no live
    /// account is kept.
    ///
    /// `Ok(None)` means signed out; an `Err` means we *thought* there was a
    /// session but couldn't unlock it (corrupt file, missing keychain entry,
    /// server URL invalid, …).
    pub fn restore(&self) -> AppResult<Option<(Account, SignIn)>> {
        restore_signed_in(&self.path, || self.read_key())
    }

    /// Keep a freshly opened session: the account goes to disk encrypted under
    /// a new random key, and the key goes to the system's keystore. Blocking,
    /// like everything that touches an `Account`.
    pub fn store(
        &self,
        username: &str,
        server_url: &str,
        account: &Account,
    ) -> AppResult<SessionInfo> {
        self.store_with(username, server_url, account, None)
    }

    /// [`Self::store`] with the key in `key_file` instead of the keystore.
    pub fn store_with(
        &self,
        username: &str,
        server_url: &str,
        account: &Account,
        key_file: Option<&Path>,
    ) -> AppResult<SessionInfo> {
        let key = randombytes(32);
        let blob = account
            .save(Some(&key))
            .map_err(|e| AppError::InvalidArg(format!("save session: {e}")))?;
        let key_b64 =
            to_base64(&key).map_err(|e| AppError::InvalidArg(format!("encode key: {e}")))?;
        let stored = StoredSession {
            username: username.to_string(),
            server_url: server_url.to_string(),
            blob,
            key_file: key_file.map(std::path::absolute).transpose()?,
        };
        let key_store = match &stored.key_file {
            Some(path) => KeyStore::File(path.clone()),
            None => KeyStore::System(self.entry()?),
        };
        write_session(&self.path, &key_store, &key_b64, &stored)?;
        Ok(SessionInfo {
            username: stored.username,
            server_url: stored.server_url,
        })
    }

    /// Write an account that changed, after a new password, over the session
    /// file, under the key the keystore already holds. Without this the next
    /// start would restore the keys of the old password and could not ask for
    /// the password again where the server wants proof of it.
    pub fn persist(&self, account: &Account) -> AppResult<()> {
        // Signed out in the meantime: nothing to update.
        let Some(stored) = read_stored(&self.path)? else {
            return Ok(());
        };
        let key = from_base64(&self.read_key()?)
            .map_err(|e| AppError::InvalidArg(format!("keyring decode: {e}")))?;
        let blob = account
            .save(Some(&key))
            .map_err(|e| AppError::InvalidArg(format!("save session: {e}")))?;
        let updated = StoredSession { blob, ..stored };
        let bytes =
            serde_json::to_vec(&updated).map_err(|e| AppError::InvalidArg(e.to_string()))?;
        fs::write(&self.path, bytes)?;
        Ok(())
    }

    /// What seals the room keys this device keeps, for the session that is
    /// signed in. `None` when nobody is, or when the keystore will not say:
    /// then no key is kept or read, and the server is asked as before.
    pub fn room_key_seal(&self) -> Option<Seal> {
        room_key_seal_of(&self.read_key().ok()?)
    }

    /// The session's key, to be deleted once the vault and with it the
    /// session file, which says where the key is, is gone.
    pub fn key(&self) -> AppResult<Key> {
        Ok(Key(self.key_store()?))
    }

    /// Remove the key, without the file, silently: a vault that is being
    /// deleted may never have been signed in.
    pub fn forget_key(&self) {
        if let Ok(key) = self.key_store() {
            key.delete();
        }
    }

    /// Sign this device out: tell the server, then remove the session and
    /// what the database keeps for it. Blocking.
    ///
    /// Best-effort: if the server cannot be told (offline, key missing,
    /// server gone) the local state still goes, which is the user's clear
    /// intent.
    pub fn sign_out(&self, db: Option<&Db>) -> AppResult<()> {
        match self.restore() {
            Ok(None) => {}
            Ok(Some((account, _))) => {
                if let Err(err) = account.logout() {
                    log::warn!("[auth] remote logout failed: {err}");
                }
            }
            Err(err) => log::warn!("[auth] remote logout failed: restore session: {err}"),
        }
        // The room keys this device keeps are sealed under a key derived from
        // the secret that is deleted below, so they stop being readable here,
        // and `reset_sync_cursors` deletes the rows. A room also takes a
        // ticket, which only a signed-in device is given.
        self.forget_key();
        let _ = fs::remove_file(&self.path);
        // Drop sync cursors after the session file is gone, so a crash here
        // leaves the user in a "no session, no cursors" state rather than
        // "no session, stale cursors" (which is the bug we're fixing).
        // Best-effort: the user clearly intended to log out, so we don't
        // want a DB hiccup to turn into a logout failure they have to
        // retry. Worst case: pull_folders self-heals from bad_stoken on
        // the next login.
        if let Some(db) = db {
            if let Err(err) = mindstream_sync_core::session::reset_sync_cursors(db) {
                log::warn!("[auth] reset_sync_cursors on logout: {err}");
            }
        }
        Ok(())
    }

    /// Do locally what a sign-out does, because the server has ended this
    /// device's session: it was signed out from another device, the password
    /// was changed, or the account was closed.
    ///
    /// There is no request to make, the server has forgotten us already. The
    /// session file and its key go, and the sync cursors are reset as on any
    /// sign-out. The notes stay. The caller tells the user.
    ///
    /// The app used to answer a rejected token by signing in again with the
    /// key it keeps, with nobody asked. That would undo each of the three
    /// things above, and it would step around a second factor. Signing in is
    /// now always something a person does.
    ///
    /// `ended` is the sign-in the refused request was made with. `None` when
    /// the device is already signed out, or signed in again since: then
    /// nothing was done.
    pub fn end(&self, ended: &SignIn, db: Option<&Db>) -> Option<SessionInfo> {
        let info = self.info().ok()??;
        let key = self.key_store().ok()?;
        let Some(files) = end_if_signed_in(&self.path, &key, ended) else {
            log::info!("[auth] a refusal for an earlier sign-in came back; the current one stays");
            return None;
        };
        if let Some(db) = db {
            if let Err(err) = mindstream_sync_core::session::reset_sync_cursors(db) {
                log::warn!("[auth] reset_sync_cursors after the session ended: {err}");
            }
        }
        drop(files);
        log::warn!(
            "[auth] {} ended this device's session; signed out locally",
            info.server_url
        );
        Some(info)
    }
}

/// This machine has no keystore that answers.
pub const REASON_NO_KEYSTORE: &str = "no_keystore";

fn no_keystore(detail: &str) -> AppError {
    AppError::Refused {
        reason: REASON_NO_KEYSTORE,
        message: format!("the system's keystore does not answer: {detail}"),
    }
}

pub fn restore_signed_in(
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

/// Probe whether `server_url` accepts connections at all. Any HTTP
/// response — even a 4xx/5xx — counts as reachable; only a transport
/// failure (DNS, connect, TLS, timeout) returns `Err`. Used as a
/// pre-sync guard so an unreachable self-hosted / VPN-gated server
/// surfaces as one clear "offline" signal instead of a storm of failed
/// sync requests. Hits the same `/healthz` path as
/// the app's server check, unauthenticated, with a short timeout.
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

/// The server's info, once it is known to speak this app's protocol. Every
/// command that signs the device in asks first: a server on another level
/// accepts the sign-in and then cannot read what the app sends it.
pub async fn compatible_server(server_url: &str) -> AppResult<ServerInfo> {
    let client = reqwest::Client::builder()
        .timeout(SERVER_INFO_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| AppError::InvalidArg(format!("server info client: {e}")))?;
    fetch_server_info(&client, server_url).await
}

/// [`compatible_server`] for a device that is already signed in, from the
/// blocking pool. A session outlives an update of the app or the server, so
/// a sync, a repair and a share action each ask again before they touch the
/// server: one on another level takes what this app writes without a word.
/// The account's client asks, and keeps the connection for what follows.
pub fn check_server(account: &Account) -> AppResult<()> {
    let (status, body) = account
        .mindstream()
        .server_info(SERVER_INFO_TIMEOUT)
        .map_err(|e| from_server("server info", e))?;
    parse_server_info(status, &body).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyring_core::api::CredentialApi;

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
        let key = KeyStore::System(Entry::new_with_credential(keystore.clone()));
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
            key_file: None,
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
    fn a_key_in_a_file_is_found_through_the_session_file_and_goes_with_it() {
        let dir = std::env::temp_dir().join(format!("ms-key-file-{}", uuid::Uuid::new_v4()));
        let vault = dir.join("vault");
        fs::create_dir_all(&vault).unwrap();
        let key_path = dir.join("secrets").join("agent.key");
        let store = SessionStore::new(&vault, "agent", "disposable-service");
        let stored = StoredSession {
            username: "agent".into(),
            server_url: "https://notes.example.com".into(),
            blob: "session".into(),
            key_file: Some(key_path.clone()),
        };
        let key = KeyStore::File(key_path.clone());
        write_session(&store.path, &key, "secret", &stored).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&key_path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert!(store.exists());
        assert_eq!(store.read_key().unwrap(), "secret");

        let other = SignIn {
            key: "another".into(),
            info: store.info().unwrap().unwrap(),
        };
        assert!(store.end(&other, None).is_none());
        let ended = SignIn {
            key: "secret".into(),
            info: store.info().unwrap().unwrap(),
        };
        assert!(store.end(&ended, None).is_some());
        assert!(!store.exists() && !key_path.exists());
        fs::remove_dir_all(&dir).unwrap();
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
