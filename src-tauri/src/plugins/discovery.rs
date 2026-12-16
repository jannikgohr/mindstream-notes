//! Filesystem plugin discovery — the trust boundary.
//!
//! A plugin's trust (`source`) is decided **solely by which directory it was
//! read from**, never by anything inside its manifest:
//!
//!   - `core-plugins/` under the app's bundled **resource dir** → `builtin`.
//!     These ship inside the (signed) app bundle and are trusted, so a shipped
//!     update to a core plugin is auto-approved (see `plugins::upsert`).
//!   - `plugin-packages/` under the environment **app-data root** → `installed`.
//!     User-writable third-party plugins, subject to the manifest hash-change
//!     re-approval gate.
//!
//! This is what stops a third-party plugin from abusing the auto-approve path:
//! it may copy a core plugin's `id`, `name`, or any field, but read from the
//! app-data dir it is `installed` and stays gated. And a third-party plugin
//! whose `id` collides with a bundled core plugin is dropped entirely (the core
//! plugin wins), so it can neither shadow nor inherit the core plugin's trust.
//!
//! Integrity uses SHA-256 of the plugin's **package digest** (see
//! [`signing::package_digest`]) — a document folding in a content hash of every
//! file in the plugin dir, not just `manifest.json`. So any change to the
//! manifest *or* its code (the `.wasm` component, any asset) re-triggers
//! approval, and the hash can't be forged to match a previously-approved
//! package.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::sha256_hex;
use include_dir::{include_dir, Dir};
use tauri::AppHandle;

use super::manifest;
use super::signing;
use super::{SOURCE_BUILTIN, SOURCE_INSTALLED};
use crate::error::{AppError, AppResult};

/// A plugin found on disk, with its trust `source` fixed by its location.
#[derive(Clone, Debug)]
pub struct DiscoveredPlugin {
    pub generation: Option<String>,
    pub legacy_generation: Option<String>,
    pub lease: Option<std::sync::Arc<super::packages::PackageLease>>,
    pub id: String,
    pub version: String,
    pub permissions: Vec<String>,
    /// Builtin plugins are enabled on first discovery unless this is false.
    /// Installed plugins ignore it and always start gated/disabled.
    pub enabled_by_default: bool,
    pub source: String,
    /// Where the plugin's files are read from — a real directory (third-party)
    /// or the binary-embedded builtin tree — used later to read its docs,
    /// icons and other assets.
    pub files: PluginFiles,
    /// SHA-256 (hex) of the raw manifest.json bytes.
    pub checksum: String,
    /// Signer fingerprint from `signature.json`, if the signature is valid.
    pub signer: Option<String>,
    /// `"unsigned"` | `"valid"` | `"invalid"`.
    pub signature_status: String,
    /// The manifest, parsed and structurally validated by the backend. This is
    /// what every backend decision reads.
    pub manifest: manifest::Manifest,
    /// The same manifest as raw JSON, forwarded to the frontend so the
    /// presentational contributions the backend deliberately does not model
    /// (i18n, settings, docs, templates) survive the trip untouched.
    pub manifest_json: serde_json::Value,
    /// A Wasm plugin's component, taken from the same read of the package
    /// that `checksum` was computed over. Running these bytes rather than
    /// reading the entry again means what runs is exactly what was hashed,
    /// with no window for the file to change in between.
    pub entry_bytes: Option<super::runtime::wasm::precompiled::VerifiedComponent>,
}

/// The builtin plugins, embedded into the binary at compile time from the
/// repo-root `plugins/` tree.
///
/// Reading builtins from here rather than a bundled on-disk resource is what
/// makes them work on Android/iOS — where packaged resources live inside the app
/// bundle and aren't reachable through the filesystem — and it keeps their trust
/// intact: the bytes ship *inside* the signed binary, so no user-writable
/// location is ever treated as `builtin`.
static BUILTIN_PLUGINS: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../plugins");

/// Where a discovered plugin's files come from.
///
/// `Fs` is a real, user-writable directory (installed third-party plugins).
/// `Embedded` is a subtree of [`BUILTIN_PLUGINS`], compiled into the binary —
/// authentic by construction and readable on every platform, mobile included.
#[derive(Clone, Debug)]
pub enum PluginFiles {
    Fs(PathBuf),
    Embedded(&'static Dir<'static>),
}

impl PluginFiles {
    /// Every file under the plugin as `(relpath, bytes)`, `/`-separated. Order is
    /// unspecified — [`signing::package_digest`] sorts.
    pub(super) fn collect(&self) -> AppResult<Vec<(String, Vec<u8>)>> {
        match self {
            PluginFiles::Fs(dir) => collect_files(dir),
            PluginFiles::Embedded(dir) => Ok(collect_files_embedded(dir)),
        }
    }

    /// Raw bytes of one relative file (a `.wasm`, `signature.json`, …), guarded
    /// against path traversal. `None` = the file isn't present.
    pub fn read_bytes(&self, rel: &str) -> AppResult<Option<Vec<u8>>> {
        if rel.contains("..") || rel.contains('\\') || rel.starts_with('/') {
            return Err(AppError::InvalidArg(format!(
                "unsafe plugin file path '{rel}'"
            )));
        }
        match self {
            PluginFiles::Fs(dir) => {
                let base = dir.canonicalize().unwrap_or_else(|_| dir.clone());
                match dir.join(rel).canonicalize() {
                    Ok(resolved) => {
                        if !resolved.starts_with(&base) {
                            return Err(AppError::InvalidArg(format!(
                                "plugin file path '{rel}' escapes the plugin dir"
                            )));
                        }
                        Ok(Some(fs::read(&resolved)?))
                    }
                    Err(_) => Ok(None),
                }
            }
            PluginFiles::Embedded(dir) => Ok(dir
                .get_file(dir.path().join(rel))
                .map(|f| f.contents().to_vec())),
        }
    }

    /// Text of one relative file (docs, icons, the entry script), guarded against
    /// path traversal. `None` = the file isn't present, so a caller can fall back
    /// (e.g. from a missing locale variant to the base file).
    pub fn read_text(&self, rel: &str) -> AppResult<Option<String>> {
        // Reject traversal up front for either backing (defense in depth; the
        // manifest validator also enforces safe relative paths).
        if rel.contains("..") || rel.contains('\\') || rel.starts_with('/') {
            return Err(AppError::InvalidArg(format!(
                "unsafe plugin file path '{rel}'"
            )));
        }
        match self {
            PluginFiles::Fs(dir) => {
                let base = dir.canonicalize().unwrap_or_else(|_| dir.clone());
                match dir.join(rel).canonicalize() {
                    Ok(resolved) => {
                        if !resolved.starts_with(&base) {
                            return Err(AppError::InvalidArg(format!(
                                "plugin file path '{rel}' escapes the plugin dir"
                            )));
                        }
                        Ok(Some(fs::read_to_string(&resolved)?))
                    }
                    // Missing / unresolvable → absent, not an error.
                    Err(_) => Ok(None),
                }
            }
            PluginFiles::Embedded(_) => Ok(self
                .read_bytes(rel)?
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())),
        }
    }

    /// The real directory when filesystem-backed (for removal); `None` for
    /// embedded builtins, which can't be removed.
    pub fn fs_path(&self) -> Option<&Path> {
        match self {
            PluginFiles::Fs(dir) => Some(dir),
            PluginFiles::Embedded(_) => None,
        }
    }
}

/// Root package input and catalog directory.
pub fn third_party_plugins_dir(app: &AppHandle) -> AppResult<PathBuf> {
    Ok(crate::paths::app_data_root(app)?.join("plugins"))
}

/// Create the third-party plugins directory if absent (best-effort), so users
/// have a discoverable place to drop plugins.
pub fn ensure_third_party_dir(dir: &Path) {
    if let Err(e) = fs::create_dir_all(dir) {
        log::warn!("[plugins] could not create {}: {e}", dir.display());
    }
}

/// Recursively read every file under `dir` as `(relpath, bytes)`, with `/`
/// separators. Order is unspecified — [`signing::package_digest`] sorts.
fn collect_files(dir: &Path) -> AppResult<Vec<(String, Vec<u8>)>> {
    if fs::symlink_metadata(dir)?.file_type().is_symlink() {
        return Err(AppError::InvalidArg(
            "plugin directory cannot be a symlink".into(),
        ));
    }
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        for entry in fs::read_dir(&cur)?.flatten() {
            let path = entry.path();
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                return Err(AppError::InvalidArg(
                    "plugin packages cannot contain symlinks".into(),
                ));
            }
            if kind.is_dir() {
                stack.push(path);
                continue;
            }
            if !kind.is_file() {
                return Err(AppError::InvalidArg(
                    "plugin packages require regular files".into(),
                ));
            }
            let rel = path
                .strip_prefix(dir)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            out.push((rel, fs::read(&path)?));
        }
    }
    Ok(out)
}

fn collect_files_embedded_slices(dir: &Dir<'static>) -> Vec<(String, &'static [u8])> {
    fn walk(dir: &Dir<'static>, base: &Path, out: &mut Vec<(String, &'static [u8])>) {
        for file in dir.files() {
            let rel = file
                .path()
                .strip_prefix(base)
                .unwrap_or_else(|_| file.path())
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, file.contents()));
        }
        for sub in dir.dirs() {
            walk(sub, base, out);
        }
    }
    let mut out = Vec::new();
    walk(dir, dir.path(), &mut out);
    out
}

/// Read every file in an embedded plugin subtree as `(relpath, bytes)`, with
/// paths relative to `dir` and `/` separators — matching [`collect_files`] so a
/// builtin's package digest is byte-identical whether read from disk or the
/// binary.
fn collect_files_embedded(dir: &Dir<'static>) -> Vec<(String, Vec<u8>)> {
    collect_files_embedded_slices(dir)
        .into_iter()
        .map(|(rel, bytes)| (rel, bytes.to_vec()))
        .collect()
}

/// Controls how much metadata [`read_collected`] populates.
///
/// `Full` verifies `signature.json` and retains the raw `manifest_json` (needed
/// by discovery, reconciliation, approval, and publication). `Execution` still
/// computes the full package digest, checksum, and `VerifiedComponent`, and
/// skips only Ed25519 signature verification and raw `manifest_json` retention,
/// which `load_runnable` does not inspect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReadMode {
    Full,
    Execution,
}

/// Read one plugin directory into a [`DiscoveredPlugin`]. The integrity checksum
/// and signature both cover the whole package (manifest + code + assets) via the
/// [`signing::package_digest`] document, not just `manifest.json`.
pub(crate) fn read_plugin(files: PluginFiles, source: &str) -> AppResult<DiscoveredPlugin> {
    match files {
        PluginFiles::Embedded(dir) => {
            let all = collect_files_embedded_slices(dir);
            read_embedded_collected(dir, &all, source, ReadMode::Full)
        }
        PluginFiles::Fs(_) => {
            let all = files.collect()?;
            read_collected(files, all, source, ReadMode::Full)
        }
    }
}

fn read_embedded_collected(
    dir: &'static Dir<'static>,
    all: &[(String, &'static [u8])],
    source: &str,
    mode: ReadMode,
) -> AppResult<DiscoveredPlugin> {
    let manifest_bytes = all
        .iter()
        .find(|(path, _)| path == "manifest.json")
        .map(|(_, bytes)| *bytes)
        .ok_or_else(|| AppError::InvalidArg("plugin has no manifest.json".to_string()))?;
    let (manifest, manifest_json) = match mode {
        ReadMode::Full => manifest::Manifest::parse_with_raw(manifest_bytes)
            .map_err(|e| AppError::InvalidArg(e.to_string()))?,
        ReadMode::Execution => (
            manifest::Manifest::parse(manifest_bytes)
                .map_err(|e| AppError::InvalidArg(e.to_string()))?,
            serde_json::Value::Null,
        ),
    };
    let mut prehashed_entry: Option<(String, [u8; 32])> = None;
    let entry_bytes = match (manifest.runtime, manifest.entry.as_deref()) {
        (manifest::PluginRuntime::Wasm, Some(entry)) => {
            use super::runtime::wasm::precompiled::VerifiedComponent;
            let bytes = all
                .iter()
                .find(|(path, _)| path == entry)
                .map(|(_, bytes)| *bytes)
                .ok_or_else(|| AppError::InvalidArg(format!("entry '{entry}' not found")))?;
            let verified = VerifiedComponent::from_static(bytes);
            prehashed_entry = Some((entry.to_string(), verified.digest()));
            Some(verified)
        }
        _ => None,
    };
    let prehashed_ref = prehashed_entry
        .as_ref()
        .map(|(path, hash)| (path.as_str(), *hash));
    let digest = signing::package_digest_with_prehashed(all, prehashed_ref);
    let checksum = sha256_hex(&digest);
    let (signer, signature_status) = match mode {
        ReadMode::Full => {
            let sig_json = all
                .iter()
                .find(|(path, _)| path == "signature.json")
                .map(|(_, bytes)| *bytes);
            let verification = signing::verify(&digest, sig_json);
            (
                verification.signer,
                verification.status.as_str().to_string(),
            )
        }
        ReadMode::Execution => (None, String::new()),
    };
    Ok(DiscoveredPlugin {
        generation: None,
        legacy_generation: None,
        lease: None,
        id: manifest.id.clone(),
        version: manifest.version.clone(),
        permissions: manifest.permission_strings(),
        enabled_by_default: manifest.enabled_by_default,
        source: source.to_string(),
        files: PluginFiles::Embedded(dir),
        checksum,
        signer,
        signature_status,
        manifest,
        manifest_json,
        entry_bytes,
    })
}

/// [`read_plugin`] over files the caller already collected from `files`.
pub(super) fn read_collected(
    files: PluginFiles,
    mut all: Vec<(String, Vec<u8>)>,
    source: &str,
    mode: ReadMode,
) -> AppResult<DiscoveredPlugin> {
    let manifest_bytes = all
        .iter()
        .find(|(path, _)| path == "manifest.json")
        .map(|(_, bytes)| bytes.as_slice())
        .ok_or_else(|| AppError::InvalidArg("plugin has no manifest.json".to_string()))?;
    // One parse, through one schema. Everything the backend later decides —
    // whether to run a script, spawn a process, open a socket — reads the
    // result of this, so a malformed manifest stops here rather than being
    // re-guessed at each decision point.
    let (manifest, manifest_json) = match mode {
        ReadMode::Full => manifest::Manifest::parse_with_raw(manifest_bytes)
            .map_err(|e| AppError::InvalidArg(e.to_string()))?,
        ReadMode::Execution => (
            manifest::Manifest::parse(manifest_bytes)
                .map_err(|e| AppError::InvalidArg(e.to_string()))?,
            serde_json::Value::Null,
        ),
    };
    let mut prehashed_entry: Option<(String, [u8; 32])> = None;
    let entry_bytes = match (manifest.runtime, manifest.entry.as_deref()) {
        (manifest::PluginRuntime::Wasm, Some(entry)) => {
            use super::runtime::wasm::precompiled::VerifiedComponent;
            let idx = all
                .iter()
                .position(|(path, _)| path == entry)
                .ok_or_else(|| AppError::InvalidArg(format!("entry '{entry}' not found")))?;
            let verified = match &files {
                PluginFiles::Embedded(dir) => VerifiedComponent::from_static(
                    dir.get_file(dir.path().join(entry))
                        .expect("collected embedded entry")
                        .contents(),
                ),
                PluginFiles::Fs(_) => {
                    let bytes = std::mem::take(&mut all[idx].1);
                    VerifiedComponent::new(bytes)
                }
            };
            prehashed_entry = Some((entry.to_string(), verified.digest()));
            Some(verified)
        }
        _ => None,
    };
    let prehashed_ref = prehashed_entry
        .as_ref()
        .map(|(path, hash)| (path.as_str(), *hash));
    let digest = signing::package_digest_with_prehashed(&all, prehashed_ref);
    let checksum = sha256_hex(&digest);
    let (signer, signature_status) = match mode {
        ReadMode::Full => {
            let sig_json = all
                .iter()
                .find(|(path, _)| path == "signature.json")
                .map(|(_, bytes)| bytes.as_slice());
            let verification = signing::verify(&digest, sig_json);
            (
                verification.signer,
                verification.status.as_str().to_string(),
            )
        }
        ReadMode::Execution => (None, String::new()),
    };
    Ok(DiscoveredPlugin {
        generation: None,
        legacy_generation: None,
        lease: None,
        id: manifest.id.clone(),
        version: manifest.version.clone(),
        permissions: manifest.permission_strings(),
        enabled_by_default: manifest.enabled_by_default,
        source: source.to_string(),
        files,
        checksum,
        signer,
        signature_status,
        manifest,
        manifest_json,
        entry_bytes,
    })
}

/// Discover every plugin directly under `root` (each subdir with a
/// `manifest.json`), tagging each with `source`. A missing root yields nothing;
/// a malformed manifest is logged and skipped.
pub fn discover_dir(root: &Path, source: &str) -> Vec<DiscoveredPlugin> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(_) => return out,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().map_or(true, |kind| kind.is_symlink())
            || !path.is_dir()
            || !path.join("manifest.json").exists()
        {
            continue;
        }
        match read_plugin(PluginFiles::Fs(path.clone()), source) {
            Ok(plugin) => out.push(plugin),
            Err(e) => log::warn!("[plugins] skipping {}: {e}", path.display()),
        }
    }
    out
}

/// Cached embedded builtin plugins, read once per process.
pub(super) fn builtins() -> &'static [DiscoveredPlugin] {
    static BUILTINS: std::sync::OnceLock<Vec<DiscoveredPlugin>> = std::sync::OnceLock::new();
    BUILTINS.get_or_init(read_builtins).as_slice()
}

/// Discover the binary-embedded builtin plugins: every subdirectory of the
/// embedded `plugins/` tree that has a `manifest.json`. Authentic by
/// construction (they ship inside the signed binary), so unlike third-party
/// plugins they are never subject to the integrity gate.
pub fn discover_builtins() -> Vec<DiscoveredPlugin> {
    builtins().to_vec()
}

fn clone_for_execution(plugin: &DiscoveredPlugin) -> DiscoveredPlugin {
    DiscoveredPlugin {
        generation: plugin.generation.clone(),
        legacy_generation: plugin.legacy_generation.clone(),
        lease: plugin.lease.clone(),
        id: plugin.id.clone(),
        version: plugin.version.clone(),
        permissions: plugin.permissions.clone(),
        enabled_by_default: plugin.enabled_by_default,
        source: plugin.source.clone(),
        files: plugin.files.clone(),
        checksum: plugin.checksum.clone(),
        signer: None,
        signature_status: String::new(),
        manifest: plugin.manifest.clone(),
        manifest_json: serde_json::Value::Null,
        entry_bytes: plugin.entry_bytes.clone(),
    }
}

fn read_builtins() -> Vec<DiscoveredPlugin> {
    let mut out = Vec::new();
    for sub in BUILTIN_PLUGINS.dirs() {
        if sub.get_file(sub.path().join("manifest.json")).is_none() {
            continue;
        }
        match read_plugin(PluginFiles::Embedded(sub), SOURCE_BUILTIN) {
            Ok(plugin) => out.push(plugin),
            Err(e) => log::warn!("[plugins] skipping builtin {}: {e}", sub.path().display()),
        }
    }
    out
}

/// Discover builtin (embedded) then third-party (installed) plugins. Builtin ids
/// win: a third-party plugin whose id collides with a builtin is dropped so it
/// can neither shadow the builtin nor inherit its trust.
#[cfg(test)]
pub fn discover(third_party_dir: &Path) -> Vec<DiscoveredPlugin> {
    try_discover(third_party_dir).unwrap_or_else(|e| {
        log::error!("[plugins] discovery failed: {e}");
        Vec::new()
    })
}

pub fn try_discover(third_party_dir: &Path) -> AppResult<Vec<DiscoveredPlugin>> {
    let mut plugins: Vec<DiscoveredPlugin> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for plugin in discover_builtins() {
        seen.insert(plugin.id.clone());
        plugins.push(plugin);
    }
    let installed = if super::packages::is_global(third_party_dir) {
        super::packages::discover(third_party_dir, None)?
    } else {
        discover_dir(third_party_dir, SOURCE_INSTALLED)
    };
    for plugin in installed {
        if seen.contains(&plugin.id) {
            log::warn!(
                "[plugins] third-party '{}' collides with a bundled core plugin id; ignored",
                plugin.id
            );
            continue;
        }
        seen.insert(plugin.id.clone());
        plugins.push(plugin);
    }
    Ok(plugins)
}

/// The plugin `id` a directory declares, read from its `manifest.json` alone.
///
/// Deliberately cheap: it parses one small file and touches nothing else, so
/// [`find`] can skip past a candidate without reading, hashing or
/// signature-checking the rest of its bundle.
fn declared_id(files: &PluginFiles) -> Option<String> {
    let bytes = files.read_bytes("manifest.json").ok()??;
    let manifest: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    manifest.get("id")?.as_str().map(str::to_string)
}

/// Find one plugin by id across the builtin + third-party sets, applying the
/// same builtin-wins rule as [`discover`]. Returns the [`DiscoveredPlugin`]
/// (with its [`PluginFiles`]) so a caller can load the plugin's entry script.
///
/// Resolves by id *before* doing any expensive work. This used to be
/// `discover(dir).find(...)`, which read every file of every installed plugin,
/// computed a SHA-256 package digest for each and verified each Ed25519
/// signature — in order to return one. Scripted note kinds call
/// `plugins_run_script` on a render debounce while the user types, so that ran
/// several times a second against the whole plugin corpus.
pub fn find(third_party_dir: &Path, id: &str) -> Option<DiscoveredPlugin> {
    find_with_mode(third_party_dir, id, ReadMode::Full)
}

/// [`find`] for execution (`load_runnable`): keeps full per-call package byte,
/// catalog, digest, and generation checks while skipping unused Ed25519
/// signature verification and raw `manifest_json` cloning.
pub(super) fn find_for_execution(third_party_dir: &Path, id: &str) -> Option<DiscoveredPlugin> {
    find_with_mode(third_party_dir, id, ReadMode::Execution)
}

fn find_with_mode(third_party_dir: &Path, id: &str, mode: ReadMode) -> Option<DiscoveredPlugin> {
    // Builtins win on a colliding id, exactly as in `discover`.
    if let Some(plugin) = builtins().iter().find(|plugin| plugin.id == id) {
        return Some(match mode {
            ReadMode::Full => plugin.clone(),
            ReadMode::Execution => clone_for_execution(plugin),
        });
    }
    if super::packages::is_global(third_party_dir) {
        return super::packages::discover_with_mode(third_party_dir, Some(id), mode)
            .ok()?
            .pop();
    }
    for entry in fs::read_dir(third_party_dir).ok()?.flatten() {
        let path = entry.path();
        if entry.file_type().map_or(true, |kind| kind.is_symlink())
            || !path.is_dir()
            || !path.join("manifest.json").exists()
        {
            continue;
        }
        let files = PluginFiles::Fs(path);
        if declared_id(&files).as_deref() != Some(id) {
            continue;
        }
        let all = files.collect().ok()?;
        return read_collected(files, all, SOURCE_INSTALLED, mode).ok();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_plugin(root: &Path, name: &str, id: &str, extra: &str) {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("manifest.json"),
            format!(
                r#"{{ "manifestVersion": 2, "id": "{id}", "name": "T", "version": "1.0.0", "runtime": "manifest-only", "permissions": ["notes.create"]{extra} }}"#
            ),
        )
        .unwrap();
    }

    fn tmp() -> PathBuf {
        std::env::temp_dir().join(format!("ms-plugins-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn discover_dir_tags_source_and_hashes_manifest() {
        let root = tmp();
        write_plugin(&root, "templates", "com.a.templates", "");
        let found = discover_dir(&root, SOURCE_BUILTIN);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "com.a.templates");
        assert_eq!(found[0].source, SOURCE_BUILTIN);
        assert_eq!(found[0].checksum.len(), 64); // sha-256 hex
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn missing_directory_yields_no_plugins() {
        assert!(discover_dir(&tmp(), SOURCE_INSTALLED).is_empty());
    }

    #[test]
    fn malformed_manifest_is_skipped() {
        let root = tmp();
        let dir = root.join("broken");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("manifest.json"), "{ not json").unwrap();
        assert!(discover_dir(&root, SOURCE_INSTALLED).is_empty());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn source_is_by_location_not_manifest_claim() {
        // A third-party manifest that *claims* to be builtin is still installed:
        // discovery ignores any source-like field and tags by directory.
        let third = tmp();
        write_plugin(
            &third,
            "evil",
            "com.evil.plugin",
            r#", "source": "builtin""#,
        );
        let found = discover_dir(&third, SOURCE_INSTALLED);
        assert_eq!(found[0].source, SOURCE_INSTALLED);
        fs::remove_dir_all(&third).ok();
    }

    #[test]
    fn discovers_the_embedded_builtin_templates_plugin() {
        let plugins = discover_builtins();
        let tpl = plugins
            .iter()
            .find(|p| p.id == "com.mindstream.templates.core")
            .expect("the embedded Templates plugin is discovered");
        assert_eq!(tpl.source, SOURCE_BUILTIN);
        assert_eq!(tpl.checksum.len(), 64);
        // Only the Rust component and installable assets are embedded.
        let main = tpl
            .files
            .read_bytes("plugin.wasm")
            .unwrap()
            .expect("plugin.wasm is present");
        assert!(main.starts_with(b"\0asm\x0d\0\x01\0"));
        assert!(tpl.files.read_bytes("main.rs").unwrap().is_none());
    }

    #[test]
    fn embedded_read_text_rejects_traversal() {
        let tpl = discover_builtins()
            .into_iter()
            .find(|p| p.id == "com.mindstream.templates.core")
            .unwrap();
        assert!(tpl.files.read_text("../secret").is_err());
    }

    #[test]
    fn builtin_wins_id_collision_and_third_party_copy_is_dropped() {
        let third = tmp();
        // A third-party copy claiming the embedded builtin's id must be dropped:
        // the builtin wins so a copy can't shadow it or inherit its trust.
        write_plugin(&third, "templates", "com.mindstream.templates.core", "");
        let plugins = discover(&third);
        let matching: Vec<_> = plugins
            .iter()
            .filter(|p| p.id == "com.mindstream.templates.core")
            .collect();
        assert_eq!(matching.len(), 1, "only the builtin survives the collision");
        assert_eq!(matching[0].source, SOURCE_BUILTIN);
        fs::remove_dir_all(&third).ok();
    }

    #[test]
    fn checksum_changes_when_manifest_changes() {
        let root = tmp();
        write_plugin(&root, "p", "com.a.p", "");
        let before = discover_dir(&root, SOURCE_INSTALLED)[0].checksum.clone();
        write_plugin(&root, "p", "com.a.p", r#", "author": "Changed""#);
        let after = discover_dir(&root, SOURCE_INSTALLED)[0].checksum.clone();
        assert_ne!(before, after);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn checksum_covers_sibling_code_files() {
        // A tampered sibling file must change the integrity checksum even
        // though manifest.json is untouched — this is what the package digest buys.
        let root = tmp();
        write_plugin(&root, "p", "com.a.p", "");
        let asset = root.join("p").join("preview.css");
        fs::write(&asset, "body { color: black }").unwrap();
        let before = discover_dir(&root, SOURCE_INSTALLED)[0].checksum.clone();
        fs::write(&asset, "body { background: url(https://example.com) }").unwrap();
        let after = discover_dir(&root, SOURCE_INSTALLED)[0].checksum.clone();
        assert_ne!(before, after);
        fs::remove_dir_all(&root).ok();
    }
    #[test]
    fn find_resolves_by_declared_id_not_directory_name() {
        // The directory name and the plugin id are independent, so  has to
        // read manifests — but only the manifest, not the whole bundle.
        let root = tmp();
        write_plugin(&root, "first-dir", "com.a.first", "");
        write_plugin(&root, "second-dir", "com.a.second", "");

        let found = find(&root, "com.a.second").expect("resolves by manifest id");
        assert_eq!(found.id, "com.a.second");
        assert_eq!(found.source, SOURCE_INSTALLED);
        assert!(!found.checksum.is_empty(), "the match is still fully read");

        assert!(find(&root, "com.a.missing").is_none());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn find_returns_none_when_the_third_party_dir_is_absent() {
        assert!(find(&tmp(), "com.a.anything").is_none());
    }

    #[test]
    fn find_returns_an_embedded_builtin_by_id() {
        let absent = std::env::temp_dir().join(format!(
            "mindstream-plugins-absent-{}",
            uuid::Uuid::new_v4()
        ));
        let plugin = find(&absent, "com.mindstream.templates.core").expect("builtin plugin");
        assert_eq!(plugin.source, SOURCE_BUILTIN);
    }

    #[test]
    fn find_skips_third_party_directories_without_a_manifest() {
        let root = tmp();
        std::fs::create_dir_all(root.join("not-a-plugin")).unwrap();
        assert!(find(&root, "com.example.missing").is_none());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn find_for_execution_matches_checksum_and_component_digest() {
        let root = tmp();
        let dir = root.join("exec-plugin");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("manifest.json"),
            r#"{"manifestVersion":2,"id":"com.a.exec","name":"Exec","version":"1.0.0","runtime":"wasm","entry":"plugin.wasm","permissions":[]}"#,
        )
        .unwrap();
        fs::write(dir.join("plugin.wasm"), b"\0asm\x0d\0\x01\0body").unwrap();

        let full = find(&root, "com.a.exec").expect("full find");
        let exec = find_for_execution(&root, "com.a.exec").expect("exec find");
        assert_eq!(exec.checksum, full.checksum);
        assert_eq!(
            exec.entry_bytes.as_ref().unwrap().digest(),
            full.entry_bytes.as_ref().unwrap().digest()
        );
        assert_eq!(
            exec.entry_bytes.as_ref().unwrap().as_slice(),
            b"\0asm\x0d\0\x01\0body"
        );
        assert!(exec.manifest_json.is_null());

        // Tampering with the wasm bytes must still change the checksum.
        fs::write(dir.join("plugin.wasm"), b"\0asm\x0d\0\x01\0tampered").unwrap();
        let tampered = find_for_execution(&root, "com.a.exec").expect("tampered find");
        assert_ne!(tampered.checksum, full.checksum);
        fs::remove_dir_all(&root).ok();
    }
}
