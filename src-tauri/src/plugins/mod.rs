//! Per-profile plugin registry — durable install/enable state + integrity.
//!
//! Plugins are discovered from disk by [`discovery`]: bundled core plugins from
//! the app resource dir (`builtin`) and third-party plugins from the profile's
//! app-data dir (`installed`). This module reconciles what was discovered with
//! the durable DB record of *which* plugins exist for the active profile,
//! whether they're enabled, and the hash the user/app accepted — so the
//! security-relevant state lives in the DB rather than in web storage that a
//! cache clear can wipe. The frontend receives the reconciled records + parsed
//! manifests and registers the contributions of the enabled ones.
//!
//! Integrity gate: a **newly-discovered installed** (third-party) plugin is
//! never trusted on sight — it is registered *disabled and unapproved* and
//! contributes nothing until the user explicitly approves it. Likewise, an
//! already-approved installed plugin whose manifest checksum no longer matches
//! its `accepted_hash` is auto-disabled with a load error until re-approved.
//! **Builtin** plugins ship inside the signed app bundle and are trusted, so
//! they are enabled on discovery unless their manifest opts out, and a checksum
//! change (a shipped update) is accepted automatically.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use mindstream_plugin_runtime as runtime;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, State};

use crate::db::Db;
use crate::error::{plugin_error, AppError, AppResult, CommandResult};

pub mod discovery;
pub mod events;
pub mod jobs;
pub mod manifest;
pub mod packages;
mod precompiled;
mod preparation;
pub mod preview_service;
pub mod settings;
pub mod signing;
pub mod snapshot;
pub mod webview_preview;

/// Where a plugin came from. Governs the integrity gate: builtins are trusted,
/// installed plugins must keep a matching accepted hash.
pub const SOURCE_BUILTIN: &str = "builtin";
/// Third-party plugins loaded from the user-writable app-data dir.
pub const SOURCE_INSTALLED: &str = "installed";

/// Load error recorded for a newly-discovered third-party plugin that the user
/// has not yet approved. Surfaces the "needs approval" state in the UI and keeps
/// the plugin disabled until [`approve`] pins its hash + signer and enables it.
const NEW_INSTALL_GATE_REASON: &str = "new third-party plugin; approve it to enable";

/// Durable record for one plugin in the active profile.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginRecord {
    pub id: String,
    pub version: String,
    pub enabled: bool,
    /// `"builtin"` or `"installed"`.
    pub source: String,
    pub source_path: Option<String>,
    /// Canonical manifest checksum accepted for this plugin.
    pub accepted_hash: String,
    pub granted_permissions: Vec<String>,
    pub last_load_error: Option<String>,
    /// SHA-256 fingerprint of the accepted signer's public key (pinned on
    /// approval), or `None` for unsigned plugins.
    pub signer: Option<String>,
    /// Last observed signature verification: `"unsigned"` | `"valid"` | `"invalid"`.
    pub signature_status: String,
    pub installed_at: String,
    pub updated_at: String,
}

/// Internal reconcile payload, built from a {@link discovery::DiscoveredPlugin}.
/// NOTE: not a command input — `source` is set by the Rust discovery layer from
/// the load location, never supplied by the frontend, so a plugin can't claim a
/// trust level it wasn't loaded with.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertPlugin {
    pub id: String,
    pub version: String,
    /// Current canonical checksum of the manifest being loaded.
    pub checksum: String,
    pub source: String,
    pub source_path: Option<String>,
    pub permissions: Vec<String>,
    /// Builtin plugins are enabled on first discovery unless this is false.
    /// Installed plugins ignore it and always start gated/disabled.
    #[serde(default = "default_enabled_by_default")]
    pub enabled_by_default: bool,
    /// Signer fingerprint from signature verification (`None` if unsigned/invalid).
    pub signer: Option<String>,
    /// Signature verification result: `"unsigned"` | `"valid"` | `"invalid"`.
    pub signature_status: String,
}

fn default_enabled_by_default() -> bool {
    true
}

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<PluginRecord> {
    let permissions_json: String = row.get("granted_permissions")?;
    let granted_permissions =
        serde_json::from_str::<Vec<String>>(&permissions_json).unwrap_or_default();
    Ok(PluginRecord {
        id: row.get("id")?,
        version: row.get("version")?,
        enabled: row.get::<_, i64>("enabled")? != 0,
        source: row.get("source")?,
        source_path: row.get("source_path")?,
        accepted_hash: row.get("accepted_hash")?,
        granted_permissions,
        last_load_error: row.get("last_load_error")?,
        signer: row.get("signer")?,
        signature_status: row.get("signature_status")?,
        installed_at: mindstream_storage_core::time::column(row, "installed_at")?,
        updated_at: mindstream_storage_core::time::column(row, "updated_at")?,
    })
}

const SELECT_COLUMNS: &str = "id, version, enabled, source, source_path, accepted_hash, \
     granted_permissions, last_load_error, signer, signature_status, installed_at, updated_at";

pub fn list(conn: &Connection) -> AppResult<Vec<PluginRecord>> {
    let sql = format!("SELECT {SELECT_COLUMNS} FROM plugins ORDER BY installed_at, id");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], row_to_record)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn get(conn: &Connection, id: &str) -> AppResult<Option<PluginRecord>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {SELECT_COLUMNS} FROM plugins WHERE id = ?1"
    ))?;
    Ok(stmt.query_row(params![id], row_to_record).optional()?)
}

fn require(conn: &Connection, id: &str) -> AppResult<PluginRecord> {
    get(conn, id)?.ok_or_else(|| AppError::NotFound(format!("plugin {id}")))
}

/// Register a freshly-loaded plugin, or reconcile an existing record with the
/// manifest currently being loaded.
///
/// - New **builtin** id → inserted enabled unless its manifest opts out,
///   accepting the current checksum + signer (trusted by its bundled location).
/// - New **installed** id → inserted DISABLED and unapproved (empty accepted
///   hash, no pinned signer, gate load error). A third-party plugin never runs
///   or contributes on mere discovery; the user must explicitly [`approve`] it,
///   which is what pins its hash + signer and enables it.
/// - Builtin (trusted by location) → always accept; enabled state + install
///   timestamp preserved.
/// - Installed, unchanged hash → refresh.
/// - Installed, **changed** hash but validly signed by the SAME pinned signer →
///   auto-approved (the update is provably from the same author).
/// - Installed, changed hash otherwise (unsigned edit / invalid signature /
///   different signer) → disabled with a load error, the old accepted hash +
///   pinned signer retained, pending re-approval via [`approve`].
pub fn upsert(conn: &Connection, input: UpsertPlugin) -> AppResult<PluginRecord> {
    let now = mindstream_storage_core::time::now_ms();
    let permissions_json =
        serde_json::to_string(&input.permissions).unwrap_or_else(|_| "[]".into());

    let existing = get(conn, &input.id)?;
    match existing {
        None if input.source == SOURCE_BUILTIN => {
            // Trusted by location: current checksum + signer accepted. Most
            // builtins start enabled; experimental builtins may opt out.
            let enabled = input.enabled_by_default;
            conn.execute(
                "INSERT INTO plugins(
                    id, version, enabled, source, source_path, accepted_hash,
                    granted_permissions, last_load_error, signer, signature_status,
                    installed_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9, ?10, ?10)",
                params![
                    input.id,
                    input.version,
                    enabled as i64,
                    input.source,
                    input.source_path,
                    input.checksum,
                    permissions_json,
                    input.signer,
                    input.signature_status,
                    now,
                ],
            )?;
        }
        None => {
            // A brand-new third-party plugin is never trusted on discovery.
            // Install it DISABLED and UNAPPROVED: no accepted hash and no pinned
            // signer (both are set only by `approve`), plus a gate load error so
            // the UI prompts for approval. This is the fix for auto-enabling a
            // plugin merely dropped into the plugins folder — it contributes
            // nothing and no script runs until the user approves it.
            conn.execute(
                "INSERT INTO plugins(
                    id, version, enabled, source, source_path, accepted_hash,
                    granted_permissions, last_load_error, signer, signature_status,
                    installed_at, updated_at
                 ) VALUES (?1, ?2, 0, ?3, ?4, '', ?5, ?6, NULL, ?7, ?8, ?8)",
                params![
                    input.id,
                    input.version,
                    input.source,
                    input.source_path,
                    permissions_json,
                    NEW_INSTALL_GATE_REASON,
                    input.signature_status,
                    now,
                ],
            )?;
        }
        Some(existing) => {
            let trusted = input.source == SOURCE_BUILTIN;
            let hash_matches = existing.accepted_hash == input.checksum;
            let signed_valid = input.signature_status == "valid";
            // Same author only when both are present and the fingerprints match.
            let same_signer =
                input.signer.is_some() && input.signer.as_deref() == existing.signer.as_deref();
            // Signature metadata is excluded from the signed content digest.
            // Re-signing identical bytes must not replace the accepted key:
            // that key could otherwise auto-approve its next changed package.
            let unchanged_signer = input.signer == existing.signer;
            let accept =
                trusted || (hash_matches && unchanged_signer) || (signed_valid && same_signer);

            // An accepted update may narrow its permissions freely, but it may
            // not widen them. Auto-approving a same-signer update is a
            // convenience about *authorship* — it says the bytes came from the
            // author the user already trusted, not that the user agreed to
            // whatever those bytes now ask for. Without this, a plugin approved
            // holding `notes.read` could ship a re-signed update that added
            // `nativeTools.runDeclared` and have it granted silently, so the
            // permission list shown at approval was not the one enforced.
            let added: Vec<String> = input
                .permissions
                .iter()
                .filter(|p| !existing.granted_permissions.contains(p))
                .cloned()
                .collect();
            // Builtins are trusted by location: they ship inside the signed
            // binary, so their manifest is as authoritative as the app itself.
            let widens = !trusted && !added.is_empty();

            if accept && !widens {
                // Trusted, unchanged, or a valid same-signer update that asks
                // for no more than it already holds: accept the current
                // manifest + signer, clear any error, keep enabled state.
                conn.execute(
                    "UPDATE plugins SET
                        version = ?2, source = ?3, source_path = ?4,
                        accepted_hash = ?5, granted_permissions = ?6,
                        signer = ?7, signature_status = ?8,
                        last_load_error = NULL, updated_at = ?9
                     WHERE id = ?1",
                    params![
                        input.id,
                        input.version,
                        input.source,
                        input.source_path,
                        input.checksum,
                        permissions_json,
                        input.signer,
                        input.signature_status,
                        now,
                    ],
                )?;
            } else {
                // Changed since approval and not provably the same author: gate
                // it off. Keep the old accepted hash + pinned signer so a later
                // legitimate re-sign by the original author auto-recovers. Update
                // signature_status so the UI can explain why.
                let reason = if widens {
                    // Name them: "needs re-approval" without saying what changed
                    // gives the user nothing to decide on.
                    format!(
                        "update requests new permissions ({}); re-approval required",
                        added.join(", ")
                    )
                } else if input.signature_status == "invalid" {
                    "plugin signature is invalid; re-approval required".to_string()
                } else if signed_valid {
                    "plugin is signed by a different key than approved; re-approval required"
                        .to_string()
                } else {
                    "manifest hash changed since it was approved; re-approval required".to_string()
                };
                cancel_running(&input.id);
                conn.execute(
                    "UPDATE plugins SET
                        version = ?2, source = ?3, source_path = ?4,
                        enabled = 0, signature_status = ?5,
                        last_load_error = ?6, updated_at = ?7
                     WHERE id = ?1",
                    params![
                        input.id,
                        input.version,
                        input.source,
                        input.source_path,
                        input.signature_status,
                        reason,
                        now,
                    ],
                )?;
            }
        }
    }
    require(conn, &input.id)
}

/// A discovered plugin's reconciled record plus its manifest, returned to the
/// frontend so it can register the contributions of enabled plugins.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredPluginView {
    pub record: PluginRecord,
    pub manifest: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginArtifactStatus {
    pub plugin_id: String,
    pub artifact_id: String,
    pub kind: String,
    pub version: String,
    pub file_name: String,
    pub installed: bool,
    pub bytes: Option<u64>,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginNativeToolStatus {
    pub plugin_id: String,
    pub tool_id: String,
    pub binary_name: String,
    pub available: bool,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginNativeToolOutput {
    pub status_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

/// Reconcile every discovered plugin with its DB record (applying the trust
/// gate via {@link upsert}) and return the records + manifests. The `source`
/// on each input comes from discovery (the load location), so trust is never
/// frontend-controlled.
pub fn reconcile(
    conn: &Connection,
    discovered: Vec<discovery::DiscoveredPlugin>,
) -> AppResult<Vec<DiscoveredPluginView>> {
    let present: std::collections::HashSet<_> =
        discovered.iter().map(|plugin| plugin.id.as_str()).collect();
    for record in list(conn)? {
        if record.source == SOURCE_INSTALLED && !present.contains(record.id.as_str()) {
            disable_crashed(conn, &record.id, "package is not installed on this device")?;
        }
    }
    let mut views = Vec::with_capacity(discovered.len());
    for plugin in discovered {
        packages::reconcile_generation(conn, &plugin)?;
        let record = upsert(
            conn,
            UpsertPlugin {
                id: plugin.id,
                version: plugin.version,
                checksum: plugin.checksum,
                source: plugin.source,
                source_path: None,
                permissions: plugin.permissions,
                enabled_by_default: plugin.enabled_by_default,
                signer: plugin.signer,
                signature_status: plugin.signature_status,
            },
        )?;
        views.push(DiscoveredPluginView {
            record,
            manifest: plugin.manifest_json,
        });
    }
    Ok(views)
}

/// Stop every running call of a plugin.
///
/// Called wherever a plugin stops being runnable: disabled, gated after a
/// change, removed, or disabled after a crash. A call that started under the
/// old state would otherwise finish under it, possibly many seconds later if
/// it is waiting on a native tool, which the cancellation also kills.
fn cancel_running(id: &str) {
    let stopped = runtime::cancel::CALLS.cancel_plugin(id);
    if stopped > 0 {
        log::info!("[plugins] cancelled {stopped} running call(s) of {id}");
    }
}

/// Disabling a plugin is removing it for everything the host runs on its
/// behalf: running calls and the request in flight stop, and its jobs and
/// cursors go. A recognizer hands the active choice on.
fn stop_background(conn: &Connection, id: &str) -> AppResult<()> {
    cancel_running(id);
    // A disabled plugin is told about every note again once enabled.
    mindstream_storage_core::note_events::forget(conn, id)?;
    mindstream_storage_core::plugin_jobs::forget(conn, id)?;
    let others: Vec<String> = list(conn)?
        .into_iter()
        .filter(|r| r.id != id && r.enabled && is_recognizer(r))
        .map(|r| r.id)
        .collect();
    mindstream_storage_core::handwriting::recognizer_disabled(conn, id, &others)?;
    Ok(())
}

fn is_recognizer(record: &PluginRecord) -> bool {
    record
        .granted_permissions
        .iter()
        .any(|p| p == runtime::host::PERM_INK_WRITE)
}

fn set_enabled(conn: &Connection, id: &str, enabled: bool) -> AppResult<PluginRecord> {
    if !enabled {
        stop_background(conn, id)?;
    }
    let now = mindstream_storage_core::time::now_ms();
    let changed = conn.execute(
        "UPDATE plugins SET enabled = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, enabled as i64, now],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("plugin {id}")));
    }
    let record = require(conn, id)?;
    if enabled && is_recognizer(&record) {
        mindstream_storage_core::handwriting::recognizer_enabled(conn, id)?;
    }
    Ok(record)
}

/// Accept the current on-disk manifest for a plugin (re-approval after a change
/// or a new/rotated signer): pin its checksum, signer and **permission set**,
/// enable it, clear the load error. Pinning the signer means the author's *next*
/// update auto-approves — as long as it does not ask for more than this.
///
/// Pinning the permissions here is what makes the approval prompt honest: the
/// set the user was shown is the set that gets written, and `upsert` will not
/// widen it afterwards.
pub fn approve(
    conn: &Connection,
    id: &str,
    checksum: &str,
    permissions: &[String],
    signer: Option<&str>,
    signature_status: &str,
) -> AppResult<PluginRecord> {
    let now = mindstream_storage_core::time::now_ms();
    let permissions_json = serde_json::to_string(permissions).unwrap_or_else(|_| "[]".into());
    let changed = conn.execute(
        "UPDATE plugins SET accepted_hash = ?2, signer = ?3, signature_status = ?4,
            granted_permissions = ?6, enabled = 1, last_load_error = NULL,
            updated_at = ?5 WHERE id = ?1",
        params![
            id,
            checksum,
            signer,
            signature_status,
            now,
            permissions_json
        ],
    )?;
    if changed == 0 {
        return Err(AppError::NotFound(format!("plugin {id}")));
    }
    let record = require(conn, id)?;
    if is_recognizer(&record) {
        mindstream_storage_core::handwriting::recognizer_enabled(conn, id)?;
    }
    Ok(record)
}

pub fn set_load_error(conn: &Connection, id: &str, error: Option<&str>) -> AppResult<()> {
    let now = mindstream_storage_core::time::now_ms();
    conn.execute(
        "UPDATE plugins SET last_load_error = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, error, now],
    )?;
    Ok(())
}

/// Disable a plugin that hard-crashed (its host runtime panicked, not a mere
/// script error) and record why. A crashing plugin must not be able to take the
/// app down *or* keep re-triggering the fault, so it stays disabled until the
/// user re-enables it — surfaced in the plugins UI via `last_load_error`.
pub fn disable_crashed(conn: &Connection, id: &str, reason: &str) -> AppResult<()> {
    stop_background(conn, id)?;
    let now = mindstream_storage_core::time::now_ms();
    conn.execute(
        "UPDATE plugins SET enabled = 0, last_load_error = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, reason, now],
    )?;
    Ok(())
}

pub fn remove(conn: &Connection, id: &str) -> AppResult<()> {
    stop_background(conn, id)?;
    conn.execute("DELETE FROM plugins WHERE id = ?1", params![id])?;
    Ok(())
}

/// Delete a third-party plugin's directory, refusing anything that isn't
/// physically inside `third_party_dir`. Both paths are canonicalized first so a
/// `..` segment or symlink can't escape the plugins folder — defense in depth so
/// this can never remove a builtin or unrelated directory even if handed a bad
/// path.
#[cfg(test)]
fn remove_plugin_dir(third_party_dir: &Path, dir: &Path) -> AppResult<()> {
    let base = third_party_dir
        .canonicalize()
        .unwrap_or_else(|_| third_party_dir.to_path_buf());
    let target = dir
        .canonicalize()
        .map_err(|e| AppError::InvalidArg(format!("plugin dir {}: {e}", dir.display())))?;
    if target == base || !target.starts_with(&base) {
        return Err(AppError::InvalidArg(format!(
            "refusing to delete '{}' outside the plugins folder",
            target.display()
        )));
    }
    std::fs::remove_dir_all(&target)?;
    Ok(())
}

/// Read a bundled text file `<dir>/<file>` where `file` is a safe relative path
/// (a doc `.md`, an icon `.svg`, …). Rejects any path that escapes the plugin
/// dir (traversal / symlink), returning `None` when the file simply doesn't
/// exist — an absent locale variant (`guide.de.md`) is expected, so the caller
/// falls back to another candidate rather than erroring.
/// Read one of a plugin's bundled text files from a filesystem dir, delegating
/// to the traversal-guarded [`discovery::PluginFiles`] read. The command path
/// reads through the discovered plugin's `files` directly (so builtins resolve
/// from the embedded tree); this thin wrapper keeps the filesystem read
/// unit-testable in isolation.
#[cfg(test)]
fn read_plugin_file(dir: &Path, file: &str) -> AppResult<Option<String>> {
    discovery::PluginFiles::Fs(dir.to_path_buf()).read_text(file)
}

// ---------- Host-managed artifacts + plugin data -------------------------

const PERM_PLUGIN_ARTIFACTS_DOWNLOAD: &str = "pluginArtifacts.download";
const PERM_NATIVE_TOOLS_RUN_DECLARED: &str = "nativeTools.runDeclared";
const PERM_NOTES_WATCH: &str = "notes.watch";
const MAX_ARTIFACT_BYTES: u64 = 512 * 1024 * 1024;

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn require_enabled(record: &PluginRecord) -> AppResult<()> {
    if !record.enabled {
        return Err(AppError::InvalidArg(format!(
            "plugin {} is not enabled",
            record.id
        )));
    }
    Ok(())
}

fn require_permission(record: &PluginRecord, permission: &str) -> AppResult<()> {
    if !record
        .granted_permissions
        .iter()
        .any(|granted| granted == permission)
    {
        return Err(AppError::InvalidArg(format!(
            "plugin {} lacks permission {permission}",
            record.id
        )));
    }
    Ok(())
}

/// The integrity gate, applied at **execution** time rather than only at
/// discovery.
///
/// Every command that runs a plugin's code — or acts on its behalf using files
/// read from disk — re-locates the plugin with [`discovery::find`], which reads
/// whatever is on disk *now*. `reconcile` runs at startup and on explicit
/// discovery, so without this check an approved plugin whose files change while
/// the app is running would execute unapproved bytes under the permissions the
/// old bytes were approved for.
///
/// Builtins are exempt: they are trusted by location and ship inside the signed
/// app binary, so their `accepted_hash` tracks the binary rather than gating it.
fn require_approved(record: &PluginRecord, plugin: &discovery::DiscoveredPlugin) -> AppResult<()> {
    if plugin.source == SOURCE_BUILTIN {
        return Ok(());
    }
    if plugin.checksum != record.accepted_hash {
        return Err(AppError::InvalidArg(format!(
            "plugin {} changed on disk since it was approved; re-approval required",
            record.id
        )));
    }
    Ok(())
}

/// Locate a plugin on disk and assert it is enabled, unmodified since approval,
/// and — when `permission` is given — granted that capability.
///
/// This is the single front door for every execution path. Callers get the DB
/// record and the on-disk plugin together precisely so the checksum comparison
/// cannot be forgotten: there is no way to obtain the [`discovery::DiscoveredPlugin`]
/// through this helper without the gate having run.
fn load_runnable(
    conn: &Connection,
    third_party_dir: &Path,
    id: &str,
    permission: Option<&str>,
) -> AppResult<(PluginRecord, discovery::DiscoveredPlugin)> {
    let record = require(conn, id)?;
    require_enabled(&record)?;
    if let Some(permission) = permission {
        require_permission(&record, permission)?;
    }
    let plugin = discovery::find_for_execution(third_party_dir, id)
        .ok_or_else(|| AppError::NotFound(format!("plugin {id} not found on disk")))?;
    packages::require_generation(conn, &plugin)?;
    require_approved(&record, &plugin)?;
    Ok((record, plugin))
}

fn safe_segment(value: &str, label: &str) -> AppResult<()> {
    runtime::paths::safe_segment(value, label).map_err(plugin_error)
}

/// A declared native tool, or a "not declared" error. The lookup is on the
/// parsed manifest, so "declared" means the manifest said so in a shape the
/// backend understood — not that a JSON blob happened to have the right keys.
fn require_native_tool<'a>(
    manifest: &'a manifest::Manifest,
    tool_id: &str,
) -> AppResult<&'a manifest::NativeToolDecl> {
    manifest
        .native_tool(tool_id)
        .ok_or_else(|| AppError::NotFound(format!("plugin native tool {tool_id}")))
}

/// Refuse a write whose target is a symlink, and containment-check the parent
/// when the file does not exist yet.
fn ensure_write_target_safe(root: &Path, target: &Path) -> AppResult<()> {
    runtime::paths::ensure_write_target_safe(root, target).map_err(plugin_error)
}

/// The first file on PATH with this exact basename, or none. Never a path or
/// a shell string: see `runtime::process`.
fn resolve_path_binary(binary_name: &str) -> AppResult<Option<PathBuf>> {
    runtime::process::resolve_path_binary(binary_name).map_err(plugin_error)
}

fn native_tool_status(
    plugin_id: &str,
    tool: &manifest::NativeToolDecl,
) -> AppResult<PluginNativeToolStatus> {
    let _ = &tool.description_key;
    let path = resolve_path_binary(&tool.binary_name)?;
    Ok(PluginNativeToolStatus {
        plugin_id: plugin_id.to_string(),
        tool_id: tool.id.clone(),
        binary_name: tool.binary_name.clone(),
        available: path.is_some(),
        path: path.map(|p| p.to_string_lossy().into_owned()),
    })
}

/// The plugin's declared tools resolved to their PATH binary, for a script's
/// native tool calls. `None` means declared but not found, which is also what
/// mobile always reports, since native tools are desktop-only.
fn resolve_native_tools(manifest: &manifest::Manifest) -> HashMap<String, Option<PathBuf>> {
    let tools = &manifest.contributes.native_tools;
    tools
        .iter()
        .map(|tool| {
            let resolved = if cfg!(mobile) {
                None
            } else {
                resolve_path_binary(&tool.binary_name).ok().flatten()
            };
            (tool.id.clone(), resolved)
        })
        .collect()
}

/// A declared artifact, or a "not declared" error.
fn require_artifact<'a>(
    manifest: &'a manifest::Manifest,
    artifact_id: &str,
) -> AppResult<&'a manifest::ArtifactDecl> {
    manifest
        .artifact(artifact_id)
        .ok_or_else(|| AppError::NotFound(format!("plugin artifact {artifact_id}")))
}

fn plugin_artifact_root(app: &AppHandle, plugin_id: &str) -> AppResult<PathBuf> {
    safe_segment(plugin_id, "plugin id")?;
    Ok(crate::paths::app_data_root(app)?
        .join("plugin-artifacts")
        .join(plugin_id))
}

/// Where an artifact's file sits under one plugin's artifact root.
///
/// Every segment comes from the manifest, which is untrusted, so each one is
/// checked before it becomes a path component.
fn artifact_path_in(root: &Path, artifact: &manifest::ArtifactDecl) -> AppResult<PathBuf> {
    safe_segment(&artifact.id, "artifact id")?;
    safe_segment(&artifact.version, "artifact version")?;
    safe_segment(&artifact.file_name, "artifact file name")?;
    Ok(root
        .join(&artifact.id)
        .join(&artifact.version)
        .join(&artifact.sha256)
        .join(&artifact.file_name))
}

fn artifact_file_path(
    app: &AppHandle,
    plugin_id: &str,
    artifact: &manifest::ArtifactDecl,
) -> AppResult<PathBuf> {
    artifact_path_in(&plugin_artifact_root(app, plugin_id)?, artifact)
}

fn artifact_status(
    app: &AppHandle,
    plugin_id: &str,
    artifact: &manifest::ArtifactDecl,
) -> AppResult<PluginArtifactStatus> {
    let path = artifact_file_path(app, plugin_id, artifact)?;
    let bytes = fs::metadata(&path).ok().map(|m| m.len());
    let sha256 = fs::read(&path).ok().map(|bytes| sha256_hex(&bytes));
    let installed = sha256.as_deref() == Some(artifact.sha256.as_str());
    Ok(PluginArtifactStatus {
        plugin_id: plugin_id.to_string(),
        artifact_id: artifact.id.clone(),
        kind: match artifact.kind {
            manifest::ArtifactKind::Wasm => "wasm",
            manifest::ArtifactKind::WebScript => "webScript",
            manifest::ArtifactKind::Data => "data",
        }
        .to_string(),
        version: artifact.version.clone(),
        file_name: artifact.file_name.clone(),
        installed,
        bytes,
        sha256,
    })
}

async fn download_artifact(
    app: AppHandle,
    plugin_id: String,
    artifact: manifest::ArtifactDecl,
) -> AppResult<PluginArtifactStatus> {
    let url = reqwest::Url::parse(&artifact.url)
        .map_err(|e| AppError::InvalidArg(format!("artifact URL: {e}")))?;
    if url.scheme() != "https" {
        return Err(AppError::InvalidArg("artifact URL must use HTTPS".into()));
    }
    let bytes = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|e| AppError::InvalidArg(format!("artifact HTTP client: {e}")))?
        .get(url)
        .send()
        .await
        .map_err(|e| AppError::InvalidArg(format!("artifact download failed: {e}")))?
        .error_for_status()
        .map_err(|e| AppError::InvalidArg(format!("artifact download failed: {e}")))?
        .bytes()
        .await
        .map_err(|e| AppError::InvalidArg(format!("artifact download body: {e}")))?;

    let _lock = crate::storage_locks::RootLock::acquire(&crate::paths::app_data_root(&app)?)?;
    install_artifact_bytes(&plugin_artifact_root(&app, &plugin_id)?, &artifact, &bytes)?;
    artifact_status(&app, &plugin_id, &artifact)
}

/// Check a downloaded body against what the manifest declared, then publish it.
///
/// Split from the request so this half has tests: above it is network, below it
/// is bytes and files. The digest is what makes a download safe to execute —
/// it catches a truncated transfer, a host that started serving an HTML error
/// page, and a swapped file — so "the bytes were rejected" and "nothing was
/// written" have to hold together, which only a test that looks at the
/// directory afterwards can show.
///
/// Writes through a staging file so a failed or interrupted write can never
/// leave a half-file where the loader expects a complete one.
fn install_artifact_bytes(
    root: &Path,
    artifact: &manifest::ArtifactDecl,
    bytes: &[u8],
) -> AppResult<PathBuf> {
    let len = u64::try_from(bytes.len())
        .map_err(|_| AppError::InvalidArg("artifact is too large".into()))?;
    if len > MAX_ARTIFACT_BYTES {
        return Err(AppError::InvalidArg(format!(
            "artifact is too large ({len} bytes)"
        )));
    }
    if let Some(expected) = artifact.size_bytes {
        if len != expected {
            return Err(AppError::InvalidArg(format!(
                "artifact size mismatch: expected {expected}, got {len}"
            )));
        }
    }
    let actual_hash = sha256_hex(bytes);
    if actual_hash != artifact.sha256 {
        return Err(AppError::InvalidArg(format!(
            "artifact digest mismatch: expected {}, got {actual_hash}",
            artifact.sha256
        )));
    }

    let final_path = artifact_path_in(root, artifact)?;
    let version_dir = final_path
        .parent()
        .ok_or_else(|| AppError::InvalidArg("artifact path has no parent".into()))?;
    fs::create_dir_all(root)?;
    let mut ancestor = version_dir;
    while !ancestor.exists() {
        ancestor = ancestor
            .parent()
            .ok_or_else(|| AppError::InvalidArg("artifact parent missing".into()))?;
    }
    ensure_inside_data_root(root, ancestor)?;
    fs::create_dir_all(version_dir)?;
    ensure_write_target_safe(root, &final_path)?;
    // A digest-addressed artifact is immutable. Atomic publication uses a
    // unique synced temporary file; concurrent downloads publish equal bytes.
    if fs::read(&final_path).is_ok_and(|existing| sha256_hex(&existing) == actual_hash) {
        return Ok(final_path);
    }
    crate::atomic_file::write(&final_path, bytes)?;
    Ok(final_path)
}

fn plugin_data_root(app: &AppHandle, plugin_id: &str) -> AppResult<PathBuf> {
    safe_segment(plugin_id, "plugin id")?;
    Ok(crate::paths::app_data_dir(app)?
        .join("plugin-data")
        .join(plugin_id))
}

fn ensure_inside_data_root(root: &Path, target: &Path) -> AppResult<()> {
    runtime::paths::ensure_inside_root(root, target).map_err(plugin_error)
}

// ---------- Scripted execution ----------

/// The limits one call of this plugin runs under: what its manifest asked for,
/// clamped into the range of its runtime. A manifest may ask; only the host
/// decides.
fn script_limits(manifest: &manifest::Manifest) -> runtime::limits::Limits {
    runtime::limits::WASM.resolve(manifest.limits.memory_bytes, manifest.limits.timeout_ms)
}

/// One call of a scripted plugin: what runs, and what it may reach.
pub struct ScriptCall {
    /// The permission set that decides the host API surface. It comes from
    /// the database record, not from the manifest, so a plugin runs under
    /// what the user approved.
    pub granted: Vec<String>,
    pub export: String,
    pub input: serde_json::Value,
    pub notes: Arc<Vec<runtime::host::NoteMeta>>,
    pub data_root: Option<PathBuf>,
    pub cancel: runtime::cancel::CancelToken,
    /// Snapshot behind `ink.*`, for a call about one ink note.
    pub ink: Option<runtime::host::InkSubject>,
    pub active_recognizer: bool,
    /// Snapshot behind `note-data.*`, for a call about one note.
    pub note_data: Option<runtime::host::NoteDataSubject>,
    /// Snapshot behind `note-data.find`.
    pub note_index: Vec<runtime::host::IndexedNoteData>,
    /// The plugin's component as read when its checksum was verified
    /// (`DiscoveredPlugin::entry_bytes`). Required for every call, including
    /// embedded plugins; a call without it is refused.
    pub verified_entry: Option<runtime::wasm::precompiled::VerifiedComponent>,
    /// Where compiled components are kept between runs. `None` keeps them in
    /// memory only.
    pub cache_dir: Option<PathBuf>,
}

/// Load a scripted plugin's entry and run one export under the runtime's
/// sandbox and resource limits.
///
/// Factored out of the command so it is unit-testable without a Tauri handle.
pub fn run_plugin_script(
    files: &discovery::PluginFiles,
    manifest: &manifest::Manifest,
    call: ScriptCall,
) -> AppResult<serde_json::Value> {
    run_plugin_script_with_effects(files, manifest, call).map(|(value, _)| value)
}

/// [`run_plugin_script`], also returning what the call asked the host to do.
pub fn run_plugin_script_with_effects(
    files: &discovery::PluginFiles,
    manifest: &manifest::Manifest,
    call: ScriptCall,
) -> AppResult<(serde_json::Value, runtime::host::CallEffects)> {
    if !manifest.runtime.is_scripted() {
        return Err(AppError::InvalidArg(
            "plugin runtime is not executable".into(),
        ));
    }
    // Guaranteed by `Manifest::parse`: a scripted runtime has a safe entry.
    let entry = manifest
        .entry
        .as_deref()
        .ok_or_else(|| AppError::InvalidArg("scripted plugin has no entry".into()))?;
    // Resolve the plugin's declared PATH binaries only when the tool permission
    // was granted; the map decides which tools a script can see.
    let native_tools = if call
        .granted
        .iter()
        .any(|p| p == PERM_NATIVE_TOOLS_RUN_DECLARED)
    {
        resolve_native_tools(manifest)
    } else {
        HashMap::new()
    };
    let limits = script_limits(manifest);
    let component = call.verified_entry.ok_or_else(|| {
        AppError::InvalidArg(format!("entry '{entry}' has no verified component bytes"))
    })?;
    let bundled = matches!(files, discovery::PluginFiles::Embedded(_))
        .then(|| precompiled::find(&component))
        .flatten();
    let wasm = runtime::wasm::WasmRuntime::global().map_err(plugin_error)?;
    let (value, _, effects) = wasm
        .invoke_with_effects(
            runtime::wasm::WasmCall {
                component: &component,
                export: &call.export,
                input: &call.input,
                setup: runtime::host::CallSetup {
                    plugin_id: manifest.id.clone(),
                    permissions: call.granted,
                    notes: call.notes,
                    native_tools,
                    data_root: call.data_root,
                    cancel: call.cancel,
                    ink: call.ink,
                    active_recognizer: call.active_recognizer,
                    note_data: call.note_data,
                    note_index: call.note_index,
                },
                limits,
                native_allowance: runtime::limits::NATIVE_ALLOWANCE,
                cache_dir: call.cache_dir.as_deref(),
            },
            Some(&component),
            bundled.as_ref(),
        )
        .map_err(plugin_error)?;
    Ok((value, effects))
}

/// The half of a script's context the **backend** owns.
///
/// Merged into whatever call-specific input the caller supplies, and it wins on
/// a key collision — these are not fields the frontend gets to choose.
///
///   - `settings` come from the database, so they are the plugin's real stored
///     configuration rather than a snapshot someone assembled and passed down.
///   - `folders` is the vault structure, gated on `notes.read` exactly like
///     the notes host API. Folder names are user content; the two travel together.
///   - `now` is the host clock, so a script cannot be handed a false one.
///
/// Everything the backend can build itself, it builds itself. What is left over
/// is genuinely UI state — which note is on screen, which locale the window is
/// showing — and stays the caller's to pass.
fn folders_json(collections: &[crate::collections::Collection]) -> Vec<serde_json::Value> {
    collections
        .iter()
        .map(|c| {
            serde_json::json!({
                "id": c.id,
                "name": c.name,
                "parentId": c.parent_collection_id,
            })
        })
        .collect()
}

fn build_script_context(
    settings: settings::PluginSettings,
    folders: Vec<serde_json::Value>,
) -> serde_json::Value {
    serde_json::json!({
        "settings": settings,
        "folders": folders,
        "now": Utc::now().to_rfc3339(),
    })
}

#[cfg(test)]
fn backend_script_context(
    conn: &Connection,
    plugin_id: &str,
    granted: &[String],
) -> AppResult<serde_json::Value> {
    let settings = settings::all(conn, plugin_id)?;
    let folders = if granted.iter().any(|p| p == "notes.read") {
        let collections = crate::collections::list(conn)?;
        folders_json(&collections)
    } else {
        Vec::new()
    };
    Ok(build_script_context(settings, folders))
}

/// Merge the backend-owned context into the caller's input. Backend keys win:
/// `settings`, `folders` and `now` are the host's answer, not a suggestion.
fn merge_script_input(
    mut input: serde_json::Value,
    backend: serde_json::Value,
) -> serde_json::Value {
    let (Some(target), Some(source)) = (input.as_object_mut(), backend.as_object()) else {
        // A non-object input has nowhere to merge into; hand back the context
        // alone rather than silently dropping it.
        return backend;
    };
    for (key, value) in source {
        target.insert(key.clone(), value.clone());
    }
    input
}

/// Build the read-only note snapshot the notes host API reads. One `notes::list`
/// plus a folder-path index over `collections`; excludes trashed notes.
#[cfg(test)]
fn note_snapshot(conn: &Connection) -> AppResult<Vec<runtime::host::NoteMeta>> {
    let collections = crate::collections::list(conn)?;
    note_snapshot_with_collections(conn, &collections)
}

fn note_snapshot_with_collections(
    conn: &Connection,
    collections: &[crate::collections::Collection],
) -> AppResult<Vec<runtime::host::NoteMeta>> {
    let by_id: std::collections::HashMap<&str, (&str, Option<&str>)> = collections
        .iter()
        .map(|c| {
            (
                c.id.as_str(),
                (c.name.as_str(), c.parent_collection_id.as_deref()),
            )
        })
        .collect();
    Ok(crate::notes::list(conn, false)?
        .into_iter()
        .map(|s| {
            let mut parts: Vec<&str> = Vec::new();
            let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
            let mut cur = s.parent_collection_id.as_deref();
            while let Some(id) = cur {
                if !seen.insert(id) {
                    break;
                }
                match by_id.get(id) {
                    Some(&(name, parent)) => {
                        parts.push(name);
                        cur = parent;
                    }
                    None => break,
                }
            }
            parts.reverse();
            let folder_path = parts.join(" / ");
            runtime::host::NoteMeta {
                id: s.id,
                title: s.title,
                tags: s.tags,
                kind: s.note_kind.as_str().to_string(),
                folder_path,
                folder_id: s.parent_collection_id,
                created: s.created,
                modified: s.modified,
            }
        })
        .collect())
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "panic".to_string()
    }
}

/// Run a blocking plugin invocation with panic isolation.
///
/// On a multi-threaded tokio runtime this runs inline inside `block_in_place`
/// with `catch_unwind`, avoiding the wake-up and return thread hops of
/// `spawn_blocking` while still handing off the worker's async queue and
/// catching host panics.
async fn run_isolated_blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let multi_thread = tokio::runtime::Handle::try_current()
        .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread);
    if multi_thread {
        tokio::task::block_in_place(|| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(panic_message)
        })
    } else {
        tauri::async_runtime::spawn_blocking(f)
            .await
            .map_err(|e| e.to_string())
    }
}

/// Run one export of an enabled, approved plugin with the backend's context
/// merged into `input`. A host crash disables the plugin.
pub(crate) async fn run_export(
    app: &AppHandle,
    id: String,
    export: String,
    input: serde_json::Value,
) -> AppResult<serde_json::Value> {
    let (value, effects) = run_export_about(app, id.clone(), export, input, None).await?;
    if !jobs::apply_effects(app, &id, effects)? {
        return Err(AppError::InvalidArg(
            mindstream_storage_core::plugin_jobs::QUEUE_FULL.into(),
        ));
    }
    Ok(value)
}

/// The ink note, and the page it may render, a call is about.
pub(crate) type Subject = Option<(String, Option<String>)>;

pub(crate) fn ink_subject(
    conn: &Connection,
    plugin_id: &str,
    (note_id, page_id): (String, Option<String>),
) -> AppResult<runtime::host::InkSubject> {
    use mindstream_storage_core::handwriting;
    let note = handwriting::subject(conn, plugin_id, &note_id, page_id.as_deref())?.map(|s| {
        runtime::host::InkNote {
            editable: s.editable,
            pages: s
                .pages
                .into_iter()
                .map(|p| runtime::host::InkPageInfo {
                    id: p.id,
                    signature: p.signature,
                    has_strokes: p.has_strokes,
                    recognized: p.recognized.map(|r| runtime::host::InkRecognized {
                        text: r.text,
                        signature: r.signature,
                        plugin: r.plugin,
                    }),
                })
                .collect(),
            rendered: s.render.map(|r| (r.png, r.signature)),
        }
    });
    Ok(runtime::host::InkSubject {
        note_id,
        page_id,
        note,
    })
}

pub(crate) fn note_data_subject(
    conn: &Connection,
    plugin_id: &str,
    note_id: String,
) -> AppResult<runtime::host::NoteDataSubject> {
    let note = mindstream_storage_core::plugin_data::subject(conn, plugin_id, &note_id)?.map(|s| {
        runtime::host::NoteData {
            editable: s.editable,
            entries: s.entries,
        }
    });
    Ok(runtime::host::NoteDataSubject { note_id, note })
}

/// The plugin's values `note-data.find` can find.
pub(crate) fn note_index(
    conn: &Connection,
    plugin_id: &str,
) -> AppResult<Vec<runtime::host::IndexedNoteData>> {
    Ok(
        mindstream_storage_core::plugin_data::index(conn, plugin_id)?
            .into_iter()
            .map(|i| runtime::host::IndexedNoteData {
                note_id: i.note_id,
                key: i.key,
                json: i.json,
            })
            .collect(),
    )
}

/// [`run_export`] for a call about one note, returning the effects the
/// caller applies once it decides the call counted.
pub(crate) async fn run_export_about(
    app: &AppHandle,
    id: String,
    export: String,
    input: serde_json::Value,
    subject: Subject,
) -> AppResult<(serde_json::Value, runtime::host::CallEffects)> {
    use tauri::Manager;
    let db = app.state::<Db>();
    let job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    let third_party_dir = discovery::third_party_plugins_dir(app)?;

    // Register before reading the runnable state, so disabling a plugin also
    // cancels calls still preparing their context or waiting for a worker.
    let registration = runtime::cancel::CALLS.register(&id);
    // Enabled, unmodified since approval, and running under the permissions the
    // DB pinned — not the ones the manifest currently on disk asks for.
    let (record, plugin) = db.with_conn(|c| load_runnable(c, &third_party_dir, &id, None))?;

    let granted = record.granted_permissions;
    let root = crate::paths::app_data_root(app)?;
    let vault = crate::paths::app_data_dir(app)?;
    // Capture everything the script needs from the DB in one lock acquisition,
    // so the worker needs no DB access and collections/settings are never read
    // twice.
    let (notes, folders, note_data, note_index, ink, active_recognizer, eff) =
        db.with_conn(|c| {
            let (notes, folders) = if granted.iter().any(|p| p == "notes.read") {
                let snapshot = app.state::<snapshot::Snapshots>().take(c)?;
                (snapshot.notes, snapshot.folders.to_vec())
            } else {
                Default::default()
            };
            let note_data = match &subject {
                Some((note_id, _))
                    if granted.iter().any(|p| {
                        p == runtime::host::PERM_NOTE_DATA_READ
                            || p == runtime::host::PERM_NOTE_DATA_WRITE
                    }) =>
                {
                    Some(note_data_subject(c, &id, note_id.clone())?)
                }
                _ => None,
            };
            let note_index = if granted
                .iter()
                .any(|p| p == runtime::host::PERM_NOTE_DATA_READ)
            {
                note_index(c, &id)?
            } else {
                Vec::new()
            };
            let ink = match subject {
                Some(subject) if granted.iter().any(|p| p == runtime::host::PERM_INK_READ) => {
                    Some(ink_subject(c, &id, subject)?)
                }
                _ => None,
            };
            let active_recognizer = granted.iter().any(|p| p == runtime::host::PERM_INK_WRITE)
                && mindstream_storage_core::handwriting::active_recognizer(c)?.as_deref()
                    == Some(id.as_str());
            let eff = settings::effective(&root, &vault, c, &plugin)?;
            Ok((
                notes,
                folders,
                note_data,
                note_index,
                ink,
                active_recognizer,
                eff,
            ))
        })?;
    // Settings, folders and the clock are the backend's to supply.
    let backend_ctx = build_script_context(settings::with_defaults(&plugin, eff), folders);
    let input = merge_script_input(input, backend_ctx);
    let lease = plugin.lease;
    let files = plugin.files;
    let manifest = plugin.manifest;
    let verified_entry = plugin.entry_bytes;
    // Compiled components are device-wide, like the packages they come from.
    let cache_dir = Some(root.join("plugin-cache").join("wasm"));
    // The plugin's isolated data directory: the cwd for any native tool the
    // plugin runs, and the root its storage reads and writes under.
    let data_root = plugin_data_root(app, &id).ok();
    // Run with panic isolation: guest *logic* errors come back as `Ok(Err(..))`
    // and are surfaced to the user; a panic in the host runtime disables the
    // plugin instead of taking down the process.
    let export_label = export.clone();
    let blocking_job = job.clone();
    let outcome = run_isolated_blocking(move || {
        let _job = blocking_job;
        let _lease = lease;
        run_plugin_script_with_effects(
            &files,
            &manifest,
            ScriptCall {
                granted,
                export,
                input,
                notes,
                data_root,
                cancel: registration.token().clone(),
                ink,
                active_recognizer,
                note_data,
                note_index,
                verified_entry,
                cache_dir,
            },
        )
    })
    .await;
    match outcome {
        Ok(result) => result,
        Err(join_err) => {
            let reason = format!("plugin crashed while running '{export_label}': {join_err}");
            log::error!("[plugins] {reason}");
            let _ = db.with_conn(|c| disable_crashed(c, &id, &reason));
            Err(AppError::InvalidArg(reason))
        }
    }
}

// ---------- Tauri commands ----------

// Tauri injects `AppHandle` and `State` into these IPC adapters. The regular
// test, clippy, and release builds compile the real commands; the logic-only
// coverage build uses signature stubs below, matching the command shims already
// excluded by `rust-coverage.mjs` elsewhere in the crate.
#[cfg(not(coverage))]
#[rustfmt::skip]
mod tauri_commands {
use super::*;
    use tauri::Manager;

#[tauri::command]
pub fn plugins_list(db: tauri::State<'_, Db>) -> CommandResult<Vec<PluginRecord>> {
    db.with_conn(list).map_err(Into::into)
}

#[tauri::command]
pub fn plugins_get(db: tauri::State<'_, Db>, id: String) -> CommandResult<Option<PluginRecord>> {
    db.with_conn(|c| get(c, &id)).map_err(Into::into)
}

/// Discover plugins (builtin = embedded in the binary, third-party = app-data
/// dir), reconcile them with the DB, and return records + manifests.
/// This is the *only* path that assigns trust, and it does so from the load
/// location — there is deliberately no command that lets the frontend declare a
/// plugin's `source`.
#[tauri::command]
pub fn plugins_discover(
    app: AppHandle,
    db: State<'_, Db>,
) -> CommandResult<Vec<DiscoveredPluginView>> {
    let _save = app.state::<crate::vault_jobs::Saves>().enter()?;
    let third_party_dir = discovery::third_party_plugins_dir(&app)?;
    discovery::ensure_third_party_dir(&third_party_dir);
    if packages::prepare(&crate::paths::app_data_root(&app)?, &crate::paths::app_data_dir(&app)?)? { settings::notify(&app); }
    let discovered = discovery::try_discover(&third_party_dir)?;
    let snapshots = discovered.clone();
    let views = db.with_conn(|c| reconcile(c, discovered))?;
    let cache = crate::paths::app_data_root(&app)?.join("plugin-cache").join("wasm");
    for plugin in snapshots {
        if views.iter().any(|view| view.record.id == plugin.id && view.record.enabled
            && require_approved(&view.record, &plugin).is_ok()) {
            preparation::schedule(plugin, cache.clone());
        }
    }
    Ok(views)
}

#[tauri::command]
pub async fn plugins_install(app: AppHandle, source_path: Option<String>) -> CommandResult<Option<String>> {
    let source_path = match source_path {
        Some(path) => path,
        None => {
            #[cfg(desktop)]
            {
                use tauri_plugin_dialog::DialogExt;
                let (tx, rx) = tokio::sync::oneshot::channel();
                app.dialog().file().set_title("Install plugin from folder").pick_folder(move |path| { let _ = tx.send(path); });
                let Some(path) = rx.await.map_err(|_| AppError::InvalidArg("plugin picker unavailable".into()))? else { return Ok(None); };
                path.into_path().map_err(|e| AppError::InvalidArg(e.to_string()))?.to_string_lossy().into_owned()
            }
            #[cfg(mobile)]
            { return Err(AppError::InvalidArg("folder installation requires desktop".into()).into()); }
        }
    };
    let save = app.state::<crate::vault_jobs::Saves>().enter()?;
    let root = crate::paths::app_data_root(&app)?;
    let id = tauri::async_runtime::spawn_blocking(move || {
        let _save = save;
        packages::install(&root, Path::new(&source_path))
    }).await.map_err(|e| AppError::InvalidArg(e.to_string()))??;
    settings::notify(&app);
    Ok(Some(id))
}

#[tauri::command]
pub fn plugins_enable(app: AppHandle, db: tauri::State<'_, Db>, id: String) -> CommandResult<PluginRecord> {
    let _save = app.state::<crate::vault_jobs::Saves>().enter()?;
    let dir = discovery::third_party_plugins_dir(&app)?;
    let plugin = discovery::find(&dir, &id).ok_or_else(|| AppError::NotFound(format!("plugin {id}")))?;
    let record = db.with_conn(|c| {
        packages::require_generation(c, &plugin)?;
        let record = require(c, &id)?;
        require_approved(&record, &plugin)?;
        set_enabled(c, &id, true)
    })?;
    preparation::schedule(plugin, crate::paths::app_data_root(&app)?.join("plugin-cache").join("wasm"));
    use tauri::Emitter;
    let _ = app.emit(crate::app_events::AppEvent::PluginsChanged.as_str(), ());
    Ok(record)
}

#[tauri::command]
pub fn plugins_disable(app: AppHandle, db: tauri::State<'_, Db>, id: String) -> CommandResult<PluginRecord> {
    let _save = app.state::<crate::vault_jobs::Saves>().enter()?;
    let record = db.with_conn(|c| set_enabled(c, &id, false))?;
    use tauri::Emitter;
    let _ = app.emit(crate::app_events::AppEvent::PluginsChanged.as_str(), ());
    Ok(record)
}

/// Re-approve a gated plugin by accepting whatever is currently on disk. Trust
/// is still location-derived (discovery re-reads the dirs); the frontend can't
/// smuggle in a checksum or signer — they come from the on-disk manifest.
#[tauri::command]
pub fn plugins_approve(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
) -> CommandResult<PluginRecord> {
    let _save = app.state::<crate::vault_jobs::Saves>().enter()?;
    let third_party_dir = discovery::third_party_plugins_dir(&app)?;
    let plugin = discovery::find(&third_party_dir, &id)
        .ok_or_else(|| AppError::NotFound(format!("plugin {id} not found on disk")))?;
    let record = db.with_conn(|c| {
        packages::reconcile_generation(c, &plugin)?;
        approve(
            c,
            &plugin.id,
            &plugin.checksum,
            &plugin.permissions,
            plugin.signer.as_deref(),
            &plugin.signature_status,
        )
    })?;
    preparation::schedule(plugin, crate::paths::app_data_root(&app)?.join("plugin-cache").join("wasm"));
    use tauri::Emitter;
    let _ = app.emit(crate::app_events::AppEvent::PluginsChanged.as_str(), ());
    Ok(record)
}

#[tauri::command]
pub fn plugins_set_load_error(
    db: tauri::State<'_, Db>,
    id: String,
    error: Option<String>,
) -> CommandResult<()> {
    db.with_conn(|c| set_load_error(c, &id, error.as_deref()))
        .map_err(Into::into)
}

/// Uninstall a plugin: delete its files from the third-party plugins dir — so it
/// does not reappear on the next discovery — and drop its DB record. A built-in
/// plugin can't be removed: it ships inside the signed app bundle and discovery
/// would re-add it, so removing only its record would be a lie. The frontend
/// hides the trash affordance for builtins; this is the backend enforcement.
#[tauri::command]
pub fn plugins_remove(app: AppHandle, db: State<'_, Db>, id: String) -> CommandResult<()> {
    let _save = app.state::<crate::vault_jobs::Saves>().enter()?;
    if let Some(record) = db.with_conn(|c| get(c, &id))? {
        if record.source == SOURCE_BUILTIN {
            return Err(
                AppError::InvalidArg(format!("cannot remove built-in plugin '{id}'")).into(),
            );
        }
    }

    packages::uninstall(&crate::paths::app_data_root(&app)?, &id)?;
    settings::forget_secrets(
        &crate::paths::app_data_root(&app)?,
        settings::secrets_key(&app).as_ref(),
        &id,
    )?;
    // Configuration and approvals remain in their vault. A future install has
    // a new generation and cannot inherit these approvals.
    db.with_conn(|c| disable_crashed(c, &id, "package removed from this device"))?;
    settings::notify(&app);
    Ok(())
}

/// Read one of a plugin's bundled text files (docs `.md`, icon `.svg`, …).
/// Trust stays location-derived (the plugin is re-located on disk); the path is
/// guarded against traversal. Available for builtin + installed plugins
/// regardless of enabled state — these are read-only assets with no code
/// execution, legitimately read before a plugin is approved (e.g. to show its
/// docs). `None` means the file isn't present, letting the caller fall back
/// from a missing locale variant.
#[tauri::command]
pub fn plugins_read_file(
    app: AppHandle,
    id: String,
    file: String,
) -> CommandResult<Option<String>> {
    let third_party_dir = discovery::third_party_plugins_dir(&app)?;
    let plugin = discovery::find(&third_party_dir, &id)
        .ok_or_else(|| AppError::NotFound(format!("plugin {id} not found on disk")))?;
    plugin.files.read_text(&file).map_err(Into::into)
}

#[tauri::command]
pub fn plugins_artifacts_status(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
) -> CommandResult<Vec<PluginArtifactStatus>> {
    let third_party_dir = discovery::third_party_plugins_dir(&app)?;
    let (_, plugin) = db.with_conn(|c| {
        load_runnable(
            c,
            &third_party_dir,
            &id,
            Some(PERM_PLUGIN_ARTIFACTS_DOWNLOAD),
        )
    })?;
    plugin
        .manifest
        .contributes
        .artifacts
        .iter()
        .map(|artifact| artifact_status(&app, &id, artifact))
        .collect::<AppResult<Vec<_>>>()
        .map_err(Into::into)
}

#[tauri::command]
pub async fn plugins_download_artifact(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
    artifact_id: String,
) -> CommandResult<PluginArtifactStatus> {
    let _job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    let third_party_dir = discovery::third_party_plugins_dir(&app)?;
    let (_, plugin) = db.with_conn(|c| {
        load_runnable(
            c,
            &third_party_dir,
            &id,
            Some(PERM_PLUGIN_ARTIFACTS_DOWNLOAD),
        )
    })?;
    let artifact = require_artifact(&plugin.manifest, &artifact_id)?;
    download_artifact(app, id, artifact.clone())
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub fn plugins_read_artifact(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
    artifact_id: String,
) -> CommandResult<Vec<u8>> {
    let third_party_dir = discovery::third_party_plugins_dir(&app)?;
    let (_, plugin) = db.with_conn(|c| {
        load_runnable(
            c,
            &third_party_dir,
            &id,
            Some(PERM_PLUGIN_ARTIFACTS_DOWNLOAD),
        )
    })?;
    let artifact = require_artifact(&plugin.manifest, &artifact_id)?;
    let path = artifact_file_path(&app, &id, artifact)?;
    let _lock = crate::storage_locks::RootLock::acquire(&crate::paths::app_data_root(&app)?)?;
    ensure_write_target_safe(&plugin_artifact_root(&app, &id)?, &path)?;
    let bytes = fs::read(&path).map_err(|_| {
        AppError::NotFound(format!("installed artifact {artifact_id} for plugin {id}"))
    })?;
    let actual_hash = sha256_hex(&bytes);
    if actual_hash != artifact.sha256 {
        return Err(AppError::InvalidArg(format!(
            "installed artifact digest mismatch: expected {}, got {actual_hash}",
            artifact.sha256
        ))
        .into());
    }
    Ok(bytes)
}

#[tauri::command]
pub fn plugins_native_tool_status(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
    tool_id: String,
) -> CommandResult<PluginNativeToolStatus> {
    let third_party_dir = discovery::third_party_plugins_dir(&app)?;
    let (_, plugin) = db.with_conn(|c| {
        load_runnable(
            c,
            &third_party_dir,
            &id,
            Some(PERM_NATIVE_TOOLS_RUN_DECLARED),
        )
    })?;
    let tool = require_native_tool(&plugin.manifest, &tool_id)?;
    // Native tools are desktop-only. Report a uniform "not available" status on
    // mobile rather than erroring, so the frontend can fall back to source-only.
    if cfg!(mobile) {
        return Ok(PluginNativeToolStatus {
            plugin_id: id,
            tool_id: tool.id.clone(),
            binary_name: tool.binary_name.clone(),
            available: false,
            path: None,
        });
    }
    native_tool_status(&id, tool).map_err(Into::into)
}

#[tauri::command]
pub async fn plugins_run_native_tool(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
    tool_id: String,
    args: Vec<String>,
    stdin: Option<String>,
    timeout_ms: Option<u64>,
) -> CommandResult<PluginNativeToolOutput> {
    let _job = app.state::<crate::vault_jobs::Jobs>().enter()?;
    if cfg!(mobile) {
        return Err(AppError::InvalidArg("native tools are desktop-only".into()).into());
    }
    let third_party_dir = discovery::third_party_plugins_dir(&app)?;
    let (_, plugin) = db.with_conn(|c| {
        load_runnable(
            c,
            &third_party_dir,
            &id,
            Some(PERM_NATIVE_TOOLS_RUN_DECLARED),
        )
    })?;
    let tool = require_native_tool(&plugin.manifest, &tool_id)?;
    let binary = resolve_path_binary(&tool.binary_name)?.ok_or_else(|| {
        AppError::NotFound(format!(
            "native tool '{}' was not found in PATH",
            tool.binary_name
        ))
    })?;
    let cwd = plugin_data_root(&app, &id)?;
    let blocking_job = _job.clone();
    let lease = plugin.lease;
    let raw = tauri::async_runtime::spawn_blocking(move || -> AppResult<_> {
        let _job = blocking_job;
        let _lease = lease;
        runtime::process::run(binary, cwd, args, stdin, timeout_ms, None).map_err(plugin_error)
    })
    .await
    .map_err(|e| AppError::InvalidArg(format!("native tool task failed: {e}")))??;
    Ok(PluginNativeToolOutput {
        status_code: raw.status_code,
        stdout: String::from_utf8_lossy(&raw.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&raw.stderr).into_owned(),
        timed_out: raw.timed_out,
    })
}

/// Every setting stored for a plugin, so the settings dialog can show the
/// values the backend will actually pass to its scripts.
#[tauri::command]
pub fn plugins_settings_all(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
) -> CommandResult<settings::PluginSettings> {
    let plugin = discovery::find(&discovery::third_party_plugins_dir(&app)?, &id)
        .ok_or_else(|| AppError::NotFound(format!("plugin {id}")))?;
    let root = crate::paths::app_data_root(&app)?;
    db.with_conn(|c| {
        if let Err(e) = settings::seal_plain_secrets(&root, c, settings::secrets_key(&app).as_ref(), &plugin) {
            log::warn!("[plugins] could not seal {id}'s secret settings: {e}");
        }
        settings::effective(&root, &crate::paths::app_data_dir(&app)?, c, &plugin)
    })
    .map_err(Into::into)
}

/// Store one plugin setting. Requires the plugin to exist, so a typo'd id
/// cannot quietly accumulate orphan rows.
#[tauri::command]
pub fn plugins_settings_set(
    app: AppHandle,
    db: State<'_, Db>,
    id: String,
    key: String,
    value: serde_json::Value,
) -> CommandResult<()> {
    let _save = app.state::<crate::vault_jobs::Saves>().enter()?;
    db.with_conn(|c| {
        require(c, &id)?;
        let plugin = discovery::find(&discovery::third_party_plugins_dir(&app)?, &id)
            .ok_or_else(|| AppError::NotFound(format!("plugin {id}")))?;
        let root = crate::paths::app_data_root(&app)?;
        if plugin.manifest.secret_settings().any(|id| id == key) {
            settings::set_secret(&root, settings::secrets_key(&app).as_ref(), &plugin, &key, Some(&value))
        } else {
            settings::set_scoped(&root, c, &plugin, &key, Some(&value))
        }
    })?;
    settings::notify(&app);
    Ok(())
}

/// Remove one plugin setting, so it falls back to the manifest's default.
#[tauri::command]
pub fn plugins_settings_remove(app: AppHandle, db: State<'_, Db>, id: String, key: String) -> CommandResult<()> {
    let _save = app.state::<crate::vault_jobs::Saves>().enter()?;
    let plugin = discovery::find(&discovery::third_party_plugins_dir(&app)?, &id)
        .ok_or_else(|| AppError::NotFound(format!("plugin {id}")))?;
    let root = crate::paths::app_data_root(&app)?;
    if plugin.manifest.secret_settings().any(|id| id == key) {
        settings::set_secret(&root, settings::secrets_key(&app).as_ref(), &plugin, &key, None)?;
    } else {
        db.with_conn(|c| settings::set_scoped(&root, c, &plugin, &key, None))?;
    }
    settings::notify(&app);
    Ok(())
}

/// Run a scripted plugin's entry function. The plugin is re-located on disk
/// (trust stays location-derived) and must be **enabled** in the DB — a gated or
/// disabled plugin never executes. The script runs on a blocking worker so a
/// long or runaway script can't stall the async runtime; its resource limits
/// still bound it. Permissions come from the DB record, not the
/// caller, so a script only gets the host API its manifest was granted.
#[tauri::command]
pub async fn plugins_run_script(
    app: AppHandle,
    id: String,
    export: String,
    input: serde_json::Value,
) -> CommandResult<serde_json::Value> {
    Ok(run_export(&app, id, export, input).await?)
}
}

#[cfg(not(coverage))]
pub use tauri_commands::*;

#[cfg(coverage)]
macro_rules! coverage_command_stubs {
    ($($name:ident),+ $(,)?) => {
        $(
            #[tauri::command]
            pub fn $name() {}
        )+
    };
}

#[cfg(coverage)]
coverage_command_stubs!(
    plugins_list,
    plugins_get,
    plugins_discover,
    plugins_enable,
    plugins_disable,
    plugins_approve,
    plugins_set_load_error,
    plugins_remove,
    plugins_install,
    plugins_read_file,
    plugins_artifacts_status,
    plugins_download_artifact,
    plugins_read_artifact,
    plugins_native_tool_status,
    plugins_run_native_tool,
    plugins_settings_all,
    plugins_settings_set,
    plugins_settings_remove,
    plugins_run_script,
);

#[cfg(test)]
mod tests;

#[cfg(test)]
mod package_tests;
