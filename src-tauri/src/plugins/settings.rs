//! Backend plugin settings. D values belong to the root document; V values
//! remain in the vault database. Legacy rows are retained as migration evidence.
//! Runtime consumers receive the effective values plus manifest defaults.

use std::collections::BTreeMap;

use rusqlite::{params, Connection};

use base64::{engine::general_purpose::STANDARD, Engine};
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use crate::error::{AppError, AppResult};

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceSettings {
    owner: String,
    values: BTreeMap<String, PluginSettings>,
    migrated: std::collections::BTreeSet<String>,
}

fn parse_device(raw: &[u8]) -> AppResult<DeviceSettings> {
    serde_json::from_slice(raw)
        .map_err(|e| AppError::InvalidArg(format!("device plugin settings: {e}")))
}

fn read_device(root: &std::path::Path) -> AppResult<DeviceSettings> {
    let path = root.join("plugin-settings.json");
    Ok(
        crate::root_documents::recover_and_parse(&path, parse_device, parse_device)?
            .unwrap_or_default(),
    )
}

/// The files behind the settings and secrets of this device, as they are now.
/// The database does not show that they changed.
pub(super) type DeviceFiles = [Option<Vec<u8>>; 2];

pub(super) fn device_files(root: &std::path::Path) -> DeviceFiles {
    ["plugin-settings.json", SECRETS_FILE].map(|name| std::fs::read(root.join(name)).ok())
}

fn save_device(root: &std::path::Path, document: &DeviceSettings) -> AppResult<()> {
    let bytes =
        serde_json::to_vec_pretty(document).map_err(|e| AppError::InvalidArg(e.to_string()))?;
    crate::root_documents::write(&root.join("plugin-settings.json"), &bytes, |raw| {
        parse_device(raw).map(|_| ())
    })
}

/// Backup callers hold RootLock. Physical migration owners stay on this device.
pub(crate) fn backup_values(root: &std::path::Path) -> AppResult<BTreeMap<String, PluginSettings>> {
    Ok(read_device(root)?.values)
}

pub(crate) fn restore_backup_values(
    root: &std::path::Path,
    values: &BTreeMap<String, PluginSettings>,
) -> AppResult<()> {
    let mut document = read_device(root)?;
    for (id, settings) in values {
        for (key, value) in settings {
            if document.migrated.contains(&format!("{id}:{key}"))
                && !document
                    .values
                    .get(id)
                    .is_some_and(|settings| settings.contains_key(key))
            {
                continue;
            }
            document.migrated.insert(format!("{id}:{key}"));
            document
                .values
                .entry(id.clone())
                .or_default()
                .entry(key.clone())
                .or_insert_with(|| value.clone());
        }
    }
    save_device(root, &document)
}

/// Imported database rows are vault configuration, never legacy D migration
/// input. Even an unavailable plugin must not seed shared values when installed
/// later. Existing root values and reset receipts remain authoritative.
pub(crate) fn seal_restored_rows(
    root: &std::path::Path,
    rows: &[(String, String)],
) -> AppResult<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let _lock = crate::storage_locks::RootLock::acquire(root)?;
    let mut document = read_device(root)?;
    for (id, key) in rows {
        document.migrated.insert(format!("{id}:{key}"));
    }
    save_device(root, &document)
}

/// Pin the selected migration source before workers can race to seed D values.
pub fn prepare(root: &std::path::Path, selected: &std::path::Path) -> AppResult<()> {
    let _lock = crate::storage_locks::RootLock::acquire(root)?;
    let mut document = read_device(root)?;
    if document.owner.is_empty() {
        document.owner = selected
            .canonicalize()
            .unwrap_or_else(|_| selected.to_path_buf())
            .to_string_lossy()
            .into_owned();
        save_device(root, &document)?;
    }
    Ok(())
}

pub(crate) fn device_keys(
    plugin: &super::discovery::DiscoveredPlugin,
) -> std::collections::BTreeSet<String> {
    plugin
        .manifest
        .setting_decls
        .iter()
        .filter(|setting| setting.device)
        .map(|setting| setting.id.clone())
        .collect()
}

/// Runtime consumers receive defaults as well as stored values. The UI cache
/// receives stored values only, so its reset/default indicators remain exact.
pub fn with_defaults(
    plugin: &super::discovery::DiscoveredPlugin,
    mut values: PluginSettings,
) -> PluginSettings {
    for setting in &plugin.manifest.setting_decls {
        if let Some(value) = &setting.default {
            values
                .entry(setting.id.clone())
                .or_insert_with(|| value.clone());
        }
    }
    values
}

/// Secret values, by plugin and key, each sealed under a key the system
/// keystore holds, so a copy of the file alone reveals nothing. Kept apart
/// from `plugin-settings.json` so no backup reads them, and written without
/// the previous copy root documents keep, so Clear leaves nothing behind.
/// Which keys are set stays readable without the keystore.
type Secrets = BTreeMap<String, BTreeMap<String, String>>;

const SECRETS_FILE: &str = "plugin-secrets.json";
const SECRETS_KEY_ACCOUNT: &str = "plugin-secrets-key";
const NONCE_BYTES: usize = 24;

/// The keystore entry holding the key secret values are sealed under, or
/// `None` when this system has no keystore.
pub fn secrets_key(app: &tauri::AppHandle) -> Option<keyring_core::Entry> {
    use tauri::Manager;
    mindstream_host::keyring::ensure();
    let service = app
        .try_state::<crate::environment::Environment>()
        .map(|environment| environment.credential_service.clone())
        .unwrap_or_else(|| "mindstream-notes".into());
    keyring_core::Entry::new(&service, SECRETS_KEY_ACCOUNT).ok()
}

fn keystore_unavailable() -> AppError {
    AppError::Refused {
        reason: "keystore_unavailable",
        message:
            "The system keystore is not available, so secret settings cannot be saved or read. \
             On Linux this needs a Secret Service provider such as GNOME Keyring or KeePassXC."
                .into(),
    }
}

fn unreadable(key: &str) -> AppError {
    AppError::InvalidArg(format!(
        "the saved '{key}' cannot be read on this device. Enter it again in the plugin's settings."
    ))
}

/// `None` when the keystore holds no key and `create` is false.
fn sealing_key(entry: &keyring_core::Entry, create: bool) -> AppResult<Option<XChaCha20Poly1305>> {
    let key: Zeroizing<[u8; 32]> = match entry.get_password() {
        Ok(stored) => {
            let stored = Zeroizing::new(stored);
            let bytes = Zeroizing::new(
                STANDARD
                    .decode(stored.as_bytes())
                    .map_err(|_| keystore_unavailable())?,
            );
            Zeroizing::new(
                bytes
                    .as_slice()
                    .try_into()
                    .map_err(|_| keystore_unavailable())?,
            )
        }
        Err(keyring_core::Error::NoEntry) if !create => return Ok(None),
        Err(keyring_core::Error::NoEntry) => {
            let key = Zeroizing::new(<[u8; 32]>::from(XChaCha20Poly1305::generate_key(
                &mut OsRng,
            )));
            let encoded = Zeroizing::new(STANDARD.encode(key.as_slice()));
            entry
                .set_password(&encoded)
                .map_err(|_| keystore_unavailable())?;
            key
        }
        Err(_) => return Err(keystore_unavailable()),
    };
    Ok(Some(XChaCha20Poly1305::new(key.as_slice().into())))
}

/// Binds a sealed value to its plugin and key, so one moved elsewhere in the
/// file does not open.
fn aad(plugin_id: &str, key: &str) -> Vec<u8> {
    format!("mindstream-plugin-secret-v1\0{plugin_id}\0{key}").into_bytes()
}

fn seal(cipher: &XChaCha20Poly1305, plugin_id: &str, key: &str, value: &str) -> AppResult<String> {
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let sealed = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: value.as_bytes(),
                aad: &aad(plugin_id, key),
            },
        )
        .map_err(|_| keystore_unavailable())?;
    let mut out = nonce.to_vec();
    out.extend_from_slice(&sealed);
    Ok(STANDARD.encode(out))
}

fn open(cipher: &XChaCha20Poly1305, plugin_id: &str, key: &str, sealed: &str) -> Option<String> {
    let sealed = STANDARD.decode(sealed).ok()?;
    if sealed.len() <= NONCE_BYTES {
        return None;
    }
    let (nonce, body) = sealed.split_at(NONCE_BYTES);
    let plain = cipher
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: body,
                aad: &aad(plugin_id, key),
            },
        )
        .ok()?;
    String::from_utf8(plain).ok()
}

fn read_secrets(root: &std::path::Path) -> AppResult<Secrets> {
    match std::fs::read(root.join(SECRETS_FILE)) {
        Ok(raw) => serde_json::from_slice(&raw)
            .map_err(|_| AppError::InvalidArg("plugin secrets file is unreadable".into())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Secrets::default()),
        Err(e) => Err(e.into()),
    }
}

/// With nothing left to seal, the file and the keystore key both go.
fn save_secrets(
    root: &std::path::Path,
    entry: Option<&keyring_core::Entry>,
    secrets: &Secrets,
) -> AppResult<()> {
    let path = root.join(SECRETS_FILE);
    if secrets.is_empty() {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        if let Some(entry) = entry {
            let _ = entry.delete_credential();
        }
        return Ok(());
    }
    let bytes = serde_json::to_vec(secrets).map_err(|e| AppError::InvalidArg(e.to_string()))?;
    crate::atomic_file::write_private(&path, &bytes)?;
    Ok(())
}

/// The stored value of a secret setting. Only the host's own request code
/// reads it; plugins and the settings UI see `true` when one is set.
pub fn secret(
    root: &std::path::Path,
    entry: Option<&keyring_core::Entry>,
    plugin_id: &str,
    key: &str,
) -> AppResult<Option<String>> {
    let _lock = crate::storage_locks::RootLock::acquire(root)?;
    let secrets = read_secrets(root)?;
    let Some(sealed) = secrets.get(plugin_id).and_then(|values| values.get(key)) else {
        return Ok(None);
    };
    let entry = entry.ok_or_else(keystore_unavailable)?;
    let cipher = sealing_key(entry, false)?.ok_or_else(|| unreadable(key))?;
    open(&cipher, plugin_id, key, sealed)
        .map(Some)
        .ok_or_else(|| unreadable(key))
}

/// Saves or, with `None` or empty text, clears a secret setting. Clearing
/// works without a keystore.
pub fn set_secret(
    root: &std::path::Path,
    entry: Option<&keyring_core::Entry>,
    plugin: &super::discovery::DiscoveredPlugin,
    key: &str,
    value: Option<&serde_json::Value>,
) -> AppResult<()> {
    if !plugin.manifest.secret_settings().any(|id| id == key) {
        return Err(AppError::InvalidArg(format!(
            "'{key}' is not a secret setting"
        )));
    }
    let value = match value {
        Some(serde_json::Value::String(v)) if !v.is_empty() => Some(v.as_str()),
        None | Some(serde_json::Value::String(_)) => None,
        Some(_) => return Err(AppError::InvalidArg("a secret setting takes text".into())),
    };
    let _lock = crate::storage_locks::RootLock::acquire(root)?;
    let mut secrets = read_secrets(root)?;
    match value {
        Some(v) => {
            let entry = entry.ok_or_else(keystore_unavailable)?;
            let cipher = sealing_key(entry, true)?.ok_or_else(keystore_unavailable)?;
            let sealed = seal(&cipher, &plugin.id, key, v)?;
            secrets
                .entry(plugin.id.clone())
                .or_default()
                .insert(key.into(), sealed);
        }
        None => {
            if let Some(values) = secrets.get_mut(&plugin.id) {
                values.remove(key);
                if values.is_empty() {
                    secrets.remove(&plugin.id);
                }
            }
        }
    }
    save_secrets(root, entry, &secrets)
}

/// Removing a plugin deletes its secrets: it no longer has a UI to clear them.
pub fn forget_secrets(
    root: &std::path::Path,
    entry: Option<&keyring_core::Entry>,
    plugin_id: &str,
) -> AppResult<()> {
    let _lock = crate::storage_locks::RootLock::acquire(root)?;
    let mut secrets = read_secrets(root)?;
    if secrets.remove(plugin_id).is_some() {
        save_secrets(root, entry, &secrets)?;
    }
    Ok(())
}

/// A setting a plugin update turned into a secret keeps its plain value in
/// `plugin-settings.json` or the database until this seals it. Without a
/// keystore the value stays where it is.
pub fn seal_plain_secrets(
    root: &std::path::Path,
    conn: &Connection,
    entry: Option<&keyring_core::Entry>,
    plugin: &super::discovery::DiscoveredPlugin,
) -> AppResult<()> {
    // FIXME: without a keystore the plain value stays in `plugin-settings.json`
    // and its backups, while the settings field shows no key.
    let Some(entry) = entry else { return Ok(()) };
    let rows = all(conn, &plugin.id)?;
    for key in plugin.manifest.secret_settings() {
        let plain = {
            let _lock = crate::storage_locks::RootLock::acquire(root)?;
            let document = read_device(root)?;
            let stored = read_secrets(root)?;
            if stored
                .get(&plugin.id)
                .is_some_and(|values| values.contains_key(key))
            {
                None
            } else {
                document
                    .values
                    .get(&plugin.id)
                    .and_then(|values| values.get(key))
                    .or_else(|| rows.get(key))
                    .cloned()
            }
        };
        if let Some(serde_json::Value::String(value)) = &plain {
            if !value.is_empty() {
                set_secret(root, Some(entry), plugin, key, plain.as_ref())?;
            }
        }
        remove(conn, &plugin.id, key)?;
        let _lock = crate::storage_locks::RootLock::acquire(root)?;
        let mut document = read_device(root)?;
        let Some(values) = document.values.get_mut(&plugin.id) else {
            continue;
        };
        if values.remove(key).is_some() {
            if values.is_empty() {
                document.values.remove(&plugin.id);
            }
            // Twice, so the previous copy `root_documents::write` keeps drops it too.
            save_device(root, &document)?;
            save_device(root, &document)?;
        }
    }
    Ok(())
}

pub fn effective(
    root: &std::path::Path,
    vault: &std::path::Path,
    conn: &Connection,
    plugin: &super::discovery::DiscoveredPlugin,
) -> AppResult<PluginSettings> {
    let mut values = all(conn, &plugin.id)?;
    let mut secret_keys: Vec<&str> = Vec::new();
    let mut plain_device_keys: Vec<&str> = Vec::new();
    for setting in &plugin.manifest.setting_decls {
        if setting.kind == "secret" {
            secret_keys.push(setting.id.as_str());
        } else if setting.device {
            plain_device_keys.push(setting.id.as_str());
        }
    }
    if secret_keys.is_empty() && plain_device_keys.is_empty() {
        return Ok(values);
    }
    let _lock = crate::storage_locks::RootLock::acquire(root)?;
    if !secret_keys.is_empty() {
        let secrets = read_secrets(root)?;
        let stored = secrets.get(&plugin.id);
        for &key in &secret_keys {
            // A restored backup or a hand-edited file may carry one; only the
            // secrets file counts.
            values.remove(key);
            if stored.is_some_and(|values| values.contains_key(key)) {
                values.insert(key.to_string(), serde_json::Value::Bool(true));
            }
        }
    }
    if plain_device_keys.is_empty() {
        return Ok(values);
    }
    let mut document = read_device(root)?;
    // Canonicalizing `vault` is only needed when migrating an unrecorded key.
    let mut owner: Option<bool> = None;
    let mut changed = false;
    for key in plain_device_keys {
        let legacy = values.remove(key);
        let receipt = format!("{}:{key}", plugin.id);
        if !document.migrated.contains(&receipt) {
            let is_owner = match owner {
                Some(v) => v,
                None => {
                    let v = vault.canonicalize()?.to_string_lossy() == document.owner;
                    owner = Some(v);
                    v
                }
            };
            if is_owner {
                document.migrated.insert(receipt);
                if let Some(value) = legacy {
                    document
                        .values
                        .entry(plugin.id.clone())
                        .or_default()
                        .entry(key.to_string())
                        .or_insert(value);
                }
                changed = true;
            }
        }
        if let Some(value) = document
            .values
            .get(&plugin.id)
            .and_then(|settings| settings.get(key))
        {
            values.insert(key.to_string(), value.clone());
        }
    }
    if changed {
        save_device(root, &document)?;
    }
    Ok(values)
}

pub fn set_scoped(
    root: &std::path::Path,
    conn: &Connection,
    plugin: &super::discovery::DiscoveredPlugin,
    key: &str,
    value: Option<&serde_json::Value>,
) -> AppResult<()> {
    if plugin.manifest.secret_settings().any(|id| id == key) {
        return Err(AppError::InvalidArg(format!(
            "'{key}' is a secret setting, saved with set_secret"
        )));
    }
    if !device_keys(plugin).contains(key) {
        return match value {
            Some(value) => set(conn, &plugin.id, key, value),
            None => remove(conn, &plugin.id, key),
        };
    }
    let _lock = crate::storage_locks::RootLock::acquire(root)?;
    let mut document = read_device(root)?;
    document.migrated.insert(format!("{}:{key}", plugin.id));
    let values = document.values.entry(plugin.id.clone()).or_default();
    match value {
        Some(value) => {
            values.insert(key.into(), value.clone());
        }
        None => {
            values.remove(key);
        }
    }
    save_device(root, &document)
}

pub fn notify(app: &tauri::AppHandle) {
    use tauri::Emitter;
    let _ = app.emit(crate::app_events::AppEvent::PluginsChanged.as_str(), ());
    #[cfg(desktop)]
    crate::vault_supervisor::device_settings_changed(app);
}

/// Every setting stored for one plugin, keyed by its plugin-local id.
///
/// A `BTreeMap` so the order is stable: this ends up in `ctx.settings`, and a
/// script that serializes it should not see the key order shuffle between runs.
pub type PluginSettings = BTreeMap<String, serde_json::Value>;

/// Read a plugin's stored settings. A value that no longer parses as JSON is
/// skipped rather than failing the read — one corrupt row should not stop a
/// plugin from loading with the rest of its configuration.
pub fn all(conn: &Connection, plugin_id: &str) -> AppResult<PluginSettings> {
    let mut stmt = conn.prepare_cached(
        "SELECT key, value FROM plugin_settings WHERE plugin_id = ?1 ORDER BY key",
    )?;
    let rows = stmt.query_map(params![plugin_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut out = PluginSettings::new();
    for row in rows {
        let (key, raw) = row?;
        match serde_json::from_str(&raw) {
            Ok(value) => {
                out.insert(key, value);
            }
            Err(e) => log::warn!("[plugins] {plugin_id}: unreadable setting '{key}': {e}"),
        }
    }
    Ok(out)
}

/// Write one setting.
pub fn set(
    conn: &Connection,
    plugin_id: &str,
    key: &str,
    value: &serde_json::Value,
) -> AppResult<()> {
    let encoded = serde_json::to_string(value)
        .map_err(|e| AppError::InvalidArg(format!("plugin setting value: {e}")))?;
    conn.execute(
        "INSERT INTO plugin_settings(plugin_id, key, value, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(plugin_id, key) DO UPDATE SET value = ?3, updated_at = ?4",
        params![
            plugin_id,
            key,
            encoded,
            mindstream_storage_core::time::now_ms()
        ],
    )?;
    Ok(())
}

/// Remove one setting, so the next read falls back to the manifest's default.
pub fn remove(conn: &Connection, plugin_id: &str, key: &str) -> AppResult<()> {
    conn.execute(
        "DELETE FROM plugin_settings WHERE plugin_id = ?1 AND key = ?2",
        params![plugin_id, key],
    )?;
    Ok(())
}

/// Drop vault settings for an explicit reset. Package removal preserves them.
pub fn clear(conn: &Connection, plugin_id: &str) -> AppResult<()> {
    conn.execute(
        "DELETE FROM plugin_settings WHERE plugin_id = ?1",
        params![plugin_id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_memory_for_tests;

    fn mock_keystore() -> keyring_core::Entry {
        keyring_core::Entry::new_with_credential(std::sync::Arc::new(keyring_core::mock::Cred {
            specifiers: ("disposable-service".into(), SECRETS_KEY_ACCOUNT.into()),
            inner: std::sync::Mutex::new(std::cell::RefCell::new(Default::default())),
        }))
    }

    fn root_holds(root: &std::path::Path, text: &str) -> bool {
        std::fs::read_dir(root)
            .unwrap()
            .map(|e| std::fs::read(e.unwrap().path()).unwrap_or_default())
            .any(|bytes| String::from_utf8_lossy(&bytes).contains(text))
    }

    #[test]
    fn secrets_are_sealed_and_reach_neither_plugins_nor_backups() {
        let plugin = super::super::discovery::discover_builtins()
            .into_iter()
            .find(|p| p.id == "com.mindstream.handwriting")
            .unwrap();
        let root = std::env::temp_dir().join(format!("ms-secrets-{}", uuid::Uuid::new_v4()));
        let vault = root.join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        let keystore = mock_keystore();
        let key = Some(&keystore);
        let db = open_memory_for_tests();
        db.with_conn(|c| {
            let secret_value = serde_json::json!("sk-secret");
            assert!(set_scoped(&root, c, &plugin, "api-key", Some(&secret_value)).is_err());
            set_secret(&root, key, &plugin, "api-key", Some(&secret_value))?;
            set_scoped(
                &root,
                c,
                &plugin,
                "endpoint",
                Some(&serde_json::json!("http://h/v1")),
            )?;
            let values = effective(&root, &vault, c, &plugin)?;
            assert_eq!(values["api-key"], serde_json::json!(true));
            assert_eq!(values["endpoint"], serde_json::json!("http://h/v1"));
            assert_eq!(
                secret(&root, key, &plugin.id, "api-key")?.as_deref(),
                Some("sk-secret")
            );
            assert!(
                !root_holds(&root, "sk-secret"),
                "the file holds only sealed values"
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(root.join(SECRETS_FILE))?
                    .permissions()
                    .mode();
                assert_eq!(mode & 0o777, 0o600);
            }

            // A sealed value moved to another plugin does not open.
            let mut secrets = read_secrets(&root)?;
            let moved = secrets[&plugin.id].clone();
            secrets.insert("com.example.other".into(), moved);
            save_secrets(&root, key, &secrets)?;
            assert!(secret(&root, key, "com.example.other", "api-key").is_err());

            let backup = serde_json::to_string(&backup_values(&root)?).unwrap();
            assert!(backup.contains("http://h/v1") && !backup.contains("sk-secret"));
            // A restore that carries one is ignored.
            let mut restored = BTreeMap::new();
            restored.insert(
                plugin.id.clone(),
                PluginSettings::from([("api-key".to_string(), serde_json::json!("sk-old"))]),
            );
            forget_secrets(&root, key, "com.example.other")?;
            set_secret(&root, key, &plugin, "api-key", None)?;
            restore_backup_values(&root, &restored)?;
            assert!(!effective(&root, &vault, c, &plugin)?.contains_key("api-key"));
            assert_eq!(secret(&root, key, &plugin.id, "api-key")?, None);
            Ok(())
        })
        .unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_setting_that_became_a_secret_is_sealed_and_its_plain_copies_removed() {
        let plugin = super::super::discovery::discover_builtins()
            .into_iter()
            .find(|p| p.id == "com.mindstream.languagetool")
            .unwrap();
        let root = std::env::temp_dir().join(format!("ms-secrets-{}", uuid::Uuid::new_v4()));
        let vault = root.join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        let keystore = mock_keystore();
        let db = open_memory_for_tests();
        db.with_conn(|c| {
            let mut document = read_device(&root)?;
            document.values.insert(
                plugin.id.clone(),
                PluginSettings::from([("api-key".to_string(), serde_json::json!("sk-plain"))]),
            );
            save_device(&root, &document)?;
            save_device(&root, &document)?;
            set(c, &plugin.id, "api-key", &serde_json::json!("sk-row"))?;

            seal_plain_secrets(&root, c, None, &plugin)?;
            assert!(
                root_holds(&root, "sk-plain"),
                "kept until a keystore can seal it"
            );

            seal_plain_secrets(&root, c, Some(&keystore), &plugin)?;
            assert_eq!(
                secret(&root, Some(&keystore), &plugin.id, "api-key")?.as_deref(),
                Some("sk-plain")
            );
            assert!(!root_holds(&root, "sk-plain"));
            assert!(all(c, &plugin.id)?.is_empty());
            assert_eq!(
                effective(&root, &vault, c, &plugin)?["api-key"],
                serde_json::json!(true)
            );
            Ok(())
        })
        .unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn secrets_need_the_keystore_to_save_or_read_but_not_to_clear() {
        let plugin = super::super::discovery::discover_builtins()
            .into_iter()
            .find(|p| p.id == "com.mindstream.handwriting")
            .unwrap();
        let root = std::env::temp_dir().join(format!("ms-secrets-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let keystore = mock_keystore();
        let value = serde_json::json!("sk-new");

        // The settings show their own text for this reason.
        assert!(matches!(
            set_secret(&root, None, &plugin, "api-key", Some(&value)),
            Err(AppError::Refused {
                reason: "keystore_unavailable",
                ..
            })
        ));
        set_secret(&root, Some(&keystore), &plugin, "api-key", Some(&value)).unwrap();
        assert!(secret(&root, None, &plugin.id, "api-key").is_err());

        // A keystore that lost its key reads as unreadable, not as unset.
        let key = keystore.get_password().unwrap();
        keystore.delete_credential().unwrap();
        let err = secret(&root, Some(&keystore), &plugin.id, "api-key").unwrap_err();
        assert!(err.to_string().contains("Enter it again"));
        keystore.set_password(&key).unwrap();

        set_secret(&root, None, &plugin, "api-key", None).unwrap();
        assert_eq!(secret(&root, None, &plugin.id, "api-key").unwrap(), None);

        set_secret(&root, Some(&keystore), &plugin, "api-key", Some(&value)).unwrap();
        forget_secrets(&root, Some(&keystore), &plugin.id).unwrap();
        assert!(!root.join(SECRETS_FILE).exists());
        assert!(matches!(
            keystore.get_password(),
            Err(keyring_core::Error::NoEntry)
        ));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn round_trips_values_with_their_types() {
        // JSON text rather than a string column, so a toggle comes back a
        // boolean and a slider a number instead of everything arriving as text.
        let db = open_memory_for_tests();
        db.with_conn(|c| {
            set(c, "com.a.p", "enabled", &serde_json::json!(true))?;
            set(c, "com.a.p", "count", &serde_json::json!(7))?;
            set(c, "com.a.p", "folder", &serde_json::json!("abc"))?;
            set(c, "com.a.p", "absent", &serde_json::json!(null))?;

            let stored = all(c, "com.a.p")?;
            assert_eq!(stored["enabled"], serde_json::json!(true));
            assert_eq!(stored["count"], serde_json::json!(7));
            assert_eq!(stored["folder"], serde_json::json!("abc"));
            assert!(stored["absent"].is_null());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn settings_are_scoped_to_one_plugin() {
        let db = open_memory_for_tests();
        db.with_conn(|c| {
            set(c, "com.a.p", "shared-key", &serde_json::json!("a"))?;
            set(c, "com.b.p", "shared-key", &serde_json::json!("b"))?;
            assert_eq!(all(c, "com.a.p")?["shared-key"], serde_json::json!("a"));
            assert_eq!(all(c, "com.b.p")?["shared-key"], serde_json::json!("b"));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn writing_the_same_key_updates_rather_than_duplicates() {
        let db = open_memory_for_tests();
        db.with_conn(|c| {
            set(c, "com.a.p", "k", &serde_json::json!(1))?;
            set(c, "com.a.p", "k", &serde_json::json!(2))?;
            let stored = all(c, "com.a.p")?;
            assert_eq!(stored.len(), 1);
            assert_eq!(stored["k"], serde_json::json!(2));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn remove_falls_back_to_absent_and_clear_drops_everything() {
        let db = open_memory_for_tests();
        db.with_conn(|c| {
            set(c, "com.a.p", "k", &serde_json::json!(1))?;
            set(c, "com.a.p", "j", &serde_json::json!(2))?;
            remove(c, "com.a.p", "k")?;
            assert!(!all(c, "com.a.p")?.contains_key("k"));
            assert!(all(c, "com.a.p")?.contains_key("j"));

            clear(c, "com.a.p")?;
            assert!(all(c, "com.a.p")?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn an_unreadable_row_is_skipped_not_fatal() {
        // One corrupt value should not stop a plugin loading with the rest of
        // its configuration.
        let db = open_memory_for_tests();
        db.with_conn(|c| {
            set(c, "com.a.p", "good", &serde_json::json!("v"))?;
            c.execute(
                "INSERT INTO plugin_settings(plugin_id, key, value, updated_at)
                 VALUES ('com.a.p', 'bad', 'not json', 1)",
                [],
            )?;
            let stored = all(c, "com.a.p")?;
            assert_eq!(stored.len(), 1);
            assert_eq!(stored["good"], serde_json::json!("v"));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn effective_skips_root_lock_when_plugin_has_no_device_or_secret_settings() {
        let root = std::env::temp_dir().join(format!("ms-set-fast-{}", uuid::Uuid::new_v4()));
        let missing_vault = root.join("does-not-exist");
        let dir = root.join("plugin-src");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("manifest.json"),
            r#"{"manifestVersion":2,"id":"com.a.vaultonly","name":"V","version":"1.0.0","runtime":"manifest-only","contributes":{"settings":[{"sectionId":"s","titleKey":"s","settings":[{"id":"vault-key","scope":"V","type":"text","labelKey":"k","default":"def"}]}]}}"#,
        )
        .unwrap();
        let plugin = super::super::discovery::read_plugin(
            super::super::discovery::PluginFiles::Fs(dir),
            super::super::SOURCE_INSTALLED,
        )
        .unwrap();
        let db = open_memory_for_tests();
        db.with_conn(|c| {
            set(c, &plugin.id, "vault-key", &serde_json::json!("stored"))?;
            let values = effective(&root, &missing_vault, c, &plugin)?;
            assert_eq!(values["vault-key"], serde_json::json!("stored"));
            Ok(())
        })
        .unwrap();
        assert!(
            !root.join(".root.lock").exists(),
            "plugins without device or secret settings should not acquire RootLock"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
