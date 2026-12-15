//! Root package catalog. Publication precedes catalog commit; OS leases keep
//! retired versions readable until every worker releases them.
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::discovery::{self, DiscoveredPlugin, PluginFiles};
use crate::error::{AppError, AppResult};
use crate::storage_locks::RootLock;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    entries: BTreeMap<String, Installation>,
    /// Digests already imported from retained legacy directories, including
    /// removals. A retained source must never undo a device-wide uninstall.
    imported: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Installation {
    generation: Uuid,
    hash: Option<String>,
    legacy_generation: Uuid,
}

#[derive(Debug)]
pub struct PackageLease {
    file: Option<File>,
    root: PathBuf,
    hash: String,
}

impl Drop for PackageLease {
    fn drop(&mut self) {
        self.file.take();
        let root = self.root.clone();
        if !root.join("plugin-retired").join(&self.hash).exists() {
            return;
        }
        // Drop can occur under a catalog transaction. Reap outside it.
        let _ = std::thread::Builder::new()
            .name("plugin-package-reap".into())
            .spawn(move || {
                if let Ok(_lock) = RootLock::acquire(&root) {
                    if let Ok(catalog) = load(&root) {
                        let _ = collect_retired(&root, &catalog);
                    }
                }
            });
    }
}

fn revoked(root: &Path, generation: Uuid) -> bool {
    root.join("plugin-revocations")
        .join(generation.to_string())
        .exists()
}

fn input_receipt(directory: &Path, id: &str) -> AppResult<String> {
    Ok(format!("{}:{id}", directory.canonicalize()?.display()))
}

fn catalog_path(root: &Path) -> PathBuf {
    root.join("plugins/catalog.json")
}

fn parse(raw: &[u8]) -> AppResult<Catalog> {
    let catalog: Catalog = serde_json::from_slice(raw)
        .map_err(|e| AppError::InvalidArg(format!("plugin catalog: {e}")))?;
    for (id, entry) in &catalog.entries {
        super::safe_segment(id, "plugin id")?;
        if let Some(hash) = &entry.hash {
            if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(AppError::InvalidArg("invalid package digest".into()));
            }
        }
    }
    Ok(catalog)
}

fn load(root: &Path) -> AppResult<Catalog> {
    for name in [
        "plugins",
        "plugin-packages",
        "plugin-leases",
        "plugin-retired",
        "plugin-revocations",
        "plugin-artifacts",
    ] {
        // Each name is a single direct child of `root`: if it is not a symlink
        // it cannot escape `root`. One `lstat` per child replaces canonicalize
        // walks on every call.
        match fs::symlink_metadata(root.join(name)) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(AppError::InvalidArg(format!(
                    "plugin directory is a symlink: {name}"
                )));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    let path = catalog_path(root);
    Ok(crate::root_documents::recover_and_parse(&path, parse, parse)?.unwrap_or_default())
}

fn save(root: &Path, catalog: &Catalog) -> AppResult<()> {
    let raw =
        serde_json::to_vec_pretty(catalog).map_err(|e| AppError::InvalidArg(e.to_string()))?;
    crate::root_documents::write(&catalog_path(root), &raw, |raw| parse(raw).map(|_| ()))
}

fn lease_file(root: &Path, hash: &str) -> AppResult<File> {
    let dir = root.join("plugin-leases");
    let path = dir.join(format!("{hash}.lock"));
    let open = || {
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
    };
    match open() {
        Ok(file) => Ok(file),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(&dir)?;
            Ok(open()?)
        }
        Err(e) => Err(e.into()),
    }
}

fn package_path(root: &Path, hash: &str) -> PathBuf {
    root.join("plugin-packages").join(hash)
}

/// Precomputed `",0"`..`",255"` encodings: low 32 bits are the ASCII bytes in
/// native-endian order, bits 32..40 are the byte length (2..=4).
const DECIMAL_WITH_COMMA: [u64; 256] = {
    let mut table = [0u64; 256];
    let mut i = 0usize;
    while i < 256 {
        let (bytes, len): ([u8; 4], u64) = if i < 10 {
            ([b',', b'0' + i as u8, 0, 0], 2)
        } else if i < 100 {
            ([b',', b'0' + (i / 10) as u8, b'0' + (i % 10) as u8, 0], 3)
        } else {
            (
                [
                    b',',
                    b'0' + (i / 100) as u8,
                    b'0' + ((i / 10) % 10) as u8,
                    b'0' + (i % 10) as u8,
                ],
                4,
            )
        };
        table[i] = (u32::from_ne_bytes(bytes) as u64) | (len << 32);
        i += 1;
    }
    table
};

/// SHA-256 of `serde_json::to_vec` of the path-sorted `(path, bytes)` list.
/// Catalogs store these digests, so the hashed bytes must never change. They
/// are streamed in L1-sized chunks through a lookup table because a JSON
/// integer array is about four times the file.
fn storage_hash(files: &[(String, Vec<u8>)]) -> AppResult<String> {
    const INPUT_CHUNK: usize = 512;
    let mut sorted: Vec<_> = files.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hasher = Sha256::new();
    let mut header = Vec::with_capacity(256);
    let mut chunk_buf = [0u8; INPUT_CHUNK * 4 + 4];
    header.push(b'[');
    for (i, (path, bytes)) in sorted.into_iter().enumerate() {
        if i > 0 {
            header.push(b',');
        }
        header.push(b'[');
        serde_json::to_writer(&mut header, path)
            .map_err(|e| AppError::InvalidArg(e.to_string()))?;
        header.extend_from_slice(b",[");
        if let Some((&first, rest)) = bytes.split_first() {
            let entry = DECIMAL_WITH_COMMA[first as usize];
            let digits = (entry as u32).to_ne_bytes();
            let len = (entry >> 32) as usize;
            header.extend_from_slice(&digits[1..len]);
            hasher.update(&header);
            header.clear();
            for chunk in rest.chunks(INPUT_CHUNK) {
                let mut pos = 0usize;
                for &byte in chunk {
                    let entry = DECIMAL_WITH_COMMA[byte as usize];
                    let digits = (entry as u32).to_ne_bytes();
                    if let Some(dst) = chunk_buf.get_mut(pos..pos + 4) {
                        dst[0] = digits[0];
                        dst[1] = digits[1];
                        dst[2] = digits[2];
                        dst[3] = digits[3];
                    }
                    pos += (entry >> 32) as usize;
                }
                hasher.update(&chunk_buf[..pos]);
            }
        }
        header.extend_from_slice(b"]]");
    }
    header.push(b']');
    hasher.update(&header);
    Ok(hex::encode(hasher.finalize()))
}

fn plugin_hash(plugin: &DiscoveredPlugin) -> AppResult<String> {
    storage_hash(&plugin.files.collect()?)
}

/// One read of a package directory serves its storage hash and its plugin.
fn read_package(path: PathBuf, mode: discovery::ReadMode) -> AppResult<(DiscoveredPlugin, String)> {
    let files = PluginFiles::Fs(path);
    let all = files.collect()?;
    let hash = storage_hash(&all)?;
    Ok((
        discovery::read_collected(files, all, super::SOURCE_INSTALLED, mode)?,
        hash,
    ))
}

pub(super) fn publish(root: &Path, plugin: &DiscoveredPlugin) -> AppResult<String> {
    let digest = plugin_hash(plugin)?;
    let destination = package_path(root, &digest);
    if fs::symlink_metadata(&destination).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(AppError::InvalidArg(
            "package destination is a symlink".into(),
        ));
    }
    if destination.exists() {
        let (existing, existing_hash) = read_package(destination, discovery::ReadMode::Full)?;
        if existing_hash != digest
            || existing.id != plugin.id
            || existing.checksum != plugin.checksum
            || existing.signer != plugin.signer
            || existing.signature_status != plugin.signature_status
        {
            return Err(AppError::InvalidArg(
                "immutable package was modified".into(),
            ));
        }
        return Ok(digest);
    }
    let staging = root
        .join("plugin-packages")
        .join(format!(".staging-{}", Uuid::new_v4()));
    fs::create_dir_all(&staging)?;
    for (rel, bytes) in plugin.files.collect()? {
        crate::atomic_file::write(&staging.join(rel), &bytes)?;
    }
    let (copied, copied_hash) = read_package(staging.clone(), discovery::ReadMode::Full)?;
    if copied_hash != digest
        || copied.id != plugin.id
        || copied.checksum != plugin.checksum
        || copied.signer != plugin.signer
        || copied.signature_status != plugin.signature_status
    {
        return Err(AppError::InvalidArg(
            "package changed during publication; retry".into(),
        ));
    }
    fs::rename(&staging, destination)?;
    crate::atomic_file::sync_directory(&root.join("plugin-packages"))?;
    Ok(digest)
}

/// Called at startup with the selected vault before other workers launch.
/// Source bytes are retained as migration archives; receipts suppress reimport.
pub fn prepare(root: &Path, selected: &Path) -> AppResult<bool> {
    let _lock = RootLock::acquire(root)?;
    let mut catalog = load(root)?;
    let before = serde_json::to_vec(&catalog).map_err(|e| AppError::InvalidArg(e.to_string()))?;
    let existed = catalog_path(root).exists();
    let mut sources = vec![root.join("plugins"), selected.join("plugins")];
    if let Some(index) = crate::profiles::load(root)? {
        for entry in index.profiles {
            let path = crate::profiles::profile_dir(root, &entry.id).join("plugins");
            if !sources.contains(&path) {
                sources.push(path);
            }
        }
    }
    let mut builtin_ids: Option<Vec<&'static str>> = None;
    for source in &sources {
        for plugin in discovery::discover_dir(source, super::SOURCE_INSTALLED) {
            let ids = builtin_ids.get_or_insert_with(|| {
                discovery::builtins()
                    .iter()
                    .map(|p| p.id.as_str())
                    .collect()
            });
            if ids.contains(&plugin.id.as_str()) {
                continue;
            }
            let mut digest = plugin_hash(&plugin)?;
            let receipt = input_receipt(source, &plugin.id)?;
            if catalog.imported.get(&receipt) == Some(&digest) {
                continue;
            }
            let root_input = *source == root.join("plugins");
            if root_input || !catalog.entries.contains_key(&plugin.id) {
                digest = publish(root, &plugin)?;
                let generation = catalog
                    .entries
                    .get(&plugin.id)
                    .filter(|entry| entry.hash.is_some() && !revoked(root, entry.generation))
                    .map(|entry| entry.generation)
                    .unwrap_or_else(Uuid::new_v4);
                let legacy_generation = catalog
                    .entries
                    .get(&plugin.id)
                    .map(|e| e.legacy_generation)
                    .unwrap_or(generation);
                catalog.entries.insert(
                    plugin.id.clone(),
                    Installation {
                        generation,
                        legacy_generation,
                        hash: Some(digest.clone()),
                    },
                );
            }
            catalog.imported.insert(receipt, digest);
        }
    }
    let changed = !existed
        || before
            != serde_json::to_vec(&catalog).map_err(|e| AppError::InvalidArg(e.to_string()))?;
    if changed {
        save(root, &catalog)?;
    }
    migrate_artifacts(root, &catalog, &sources)?;
    collect_retired(root, &catalog)?;
    Ok(changed)
}

fn migrate_artifacts(root: &Path, catalog: &Catalog, sources: &[PathBuf]) -> AppResult<()> {
    let mut legacy_roots = Vec::new();
    for source in sources {
        let vault = source
            .parent()
            .ok_or_else(|| AppError::InvalidArg("plugin source missing".into()))?;
        let legacy = vault.join("plugin-artifacts");
        if legacy.exists() {
            legacy_roots.push(legacy);
        }
    }
    if legacy_roots.is_empty() {
        return Ok(());
    }
    let mut plugins = discovery::discover_builtins();
    for entry in catalog.entries.values() {
        if revoked(root, entry.generation) {
            continue;
        }
        if let Some(hash) = &entry.hash {
            match discovery::read_plugin(
                PluginFiles::Fs(package_path(root, hash)),
                super::SOURCE_INSTALLED,
            ) {
                Ok(plugin) => plugins.push(plugin),
                Err(e) => log::warn!("[plugins] skipping unavailable package {hash}: {e}"),
            }
        }
    }
    for plugin in plugins {
        let destination = root.join("plugin-artifacts").join(&plugin.id);
        for artifact in &plugin.manifest.contributes.artifacts {
            if fs::read(super::artifact_path_in(&destination, artifact)?)
                .is_ok_and(|bytes| super::sha256_hex(&bytes) == artifact.sha256)
            {
                continue;
            }
            for legacy_root in &legacy_roots {
                let legacy = legacy_root
                    .join(&plugin.id)
                    .join(&artifact.id)
                    .join(&artifact.version)
                    .join(&artifact.file_name);
                if let Ok(bytes) = fs::read(legacy) {
                    if super::sha256_hex(&bytes) == artifact.sha256 {
                        super::install_artifact_bytes(&destination, artifact, &bytes)?;
                        break;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Explicit installation can republish identical bytes after removal. Updates
/// retain their generation; reinstallations always receive a fresh one.
pub fn install(root: &Path, source: &Path) -> AppResult<String> {
    install_with_policy(root, source, false)
}

/// Restore never replaces an existing catalog entry, including removal receipts.
pub(crate) fn restore_missing(root: &Path, source: &Path) -> AppResult<String> {
    install_with_policy(root, source, true)
}

fn install_with_policy(root: &Path, source: &Path, missing_only: bool) -> AppResult<String> {
    if fs::symlink_metadata(source)?.file_type().is_symlink() {
        return Err(AppError::InvalidArg(
            "plugin directory cannot be a symlink".into(),
        ));
    }
    if !source.join("manifest.json").is_file() {
        return Err(AppError::InvalidArg(
            "select a plugin folder containing manifest.json".into(),
        ));
    }
    let plugin = discovery::read_plugin(
        PluginFiles::Fs(source.to_path_buf()),
        super::SOURCE_INSTALLED,
    )?;
    super::safe_segment(&plugin.id, "plugin id")?;
    if discovery::discover_builtins()
        .iter()
        .any(|p| p.id == plugin.id)
    {
        return Err(AppError::InvalidArg(
            "cannot replace a built-in plugin".into(),
        ));
    }
    let _lock = RootLock::acquire(root)?;
    let mut catalog = load(root)?;
    if missing_only && catalog.entries.contains_key(&plugin.id) {
        return Ok(plugin.id);
    }
    let digest = publish(root, &plugin)?;
    let previous = catalog.entries.get(&plugin.id);
    let generation = previous
        .filter(|entry| entry.hash.is_some() && !revoked(root, entry.generation))
        .map(|entry| entry.generation)
        .unwrap_or_else(Uuid::new_v4);
    let legacy_generation = previous
        .map(|entry| entry.legacy_generation)
        .unwrap_or(generation);
    catalog.entries.insert(
        plugin.id.clone(),
        Installation {
            generation,
            legacy_generation,
            hash: Some(digest.clone()),
        },
    );
    if let Some(parent) = source.parent() {
        // A folder selected from the legacy/root input tree is already
        // imported. An immediate remove must not race its next discovery.
        catalog
            .imported
            .insert(input_receipt(parent, &plugin.id)?, plugin_hash(&plugin)?);
    }
    save(root, &catalog)?;
    collect_retired(root, &catalog)?;
    Ok(plugin.id)
}

pub fn is_global(directory: &Path) -> bool {
    directory.join("catalog.json").exists()
        || directory.join("catalog.json.previous").exists()
        || directory.parent().is_some_and(|root| {
            root.join("plugin-settings.json").exists() || root.join("plugin-packages").exists()
        })
}

/// Catalog lookup and lease acquisition share the root transaction with GC.
pub fn discover(directory: &Path, id: Option<&str>) -> AppResult<Vec<DiscoveredPlugin>> {
    discover_with_mode(directory, id, discovery::ReadMode::Full)
}

pub(super) fn discover_with_mode(
    directory: &Path,
    id: Option<&str>,
    mode: discovery::ReadMode,
) -> AppResult<Vec<DiscoveredPlugin>> {
    let root = directory
        .parent()
        .ok_or_else(|| AppError::InvalidArg("plugin root missing".into()))?;
    let _lock = RootLock::acquire(root)?;
    let catalog = load(root)?;
    let mut plugins = Vec::new();
    for (plugin_id, entry) in catalog.entries {
        if id.is_some_and(|id| id != plugin_id) {
            continue;
        }
        if revoked(root, entry.generation) {
            continue;
        }
        let Some(hash) = entry.hash else {
            continue;
        };
        let lease = lease_file(root, &hash)?;
        crate::file_lock::try_lock_shared(&lease)
            .map_err(|e| AppError::InvalidArg(format!("package busy: {e}")))?;
        let (mut plugin, stored_hash) = match read_package(package_path(root, &hash), mode) {
            Ok(read) => read,
            Err(e) if id.is_none() => {
                log::warn!("[plugins] skipping package {plugin_id}: {e}");
                continue;
            }
            Err(e) => return Err(e),
        };
        if plugin.id != plugin_id || stored_hash != hash {
            if id.is_none() {
                log::warn!("[plugins] package {plugin_id} failed integrity verification");
                continue;
            }
            return Err(AppError::InvalidArg(
                "installed package integrity failure".into(),
            ));
        }
        plugin.generation = Some(entry.generation.to_string());
        plugin.legacy_generation = Some(entry.legacy_generation.to_string());
        plugin.lease = Some(Arc::new(PackageLease {
            file: Some(lease),
            root: root.to_path_buf(),
            hash,
        }));
        plugins.push(plugin);
    }
    Ok(plugins)
}

pub fn uninstall(root: &Path, id: &str) -> AppResult<()> {
    super::safe_segment(id, "plugin id")?;
    let _lock = RootLock::acquire(root)?;
    let mut catalog = load(root)?;
    if discovery::discover_builtins().iter().any(|p| p.id == id) {
        return Err(AppError::InvalidArg(format!(
            "cannot remove built-in plugin '{id}'"
        )));
    }
    if let Some(entry) = catalog.entries.get(id) {
        // An append-only revocation survives recovery of an older catalog.
        crate::atomic_file::write(
            &root
                .join("plugin-revocations")
                .join(entry.generation.to_string()),
            b"revoked",
        )?;
    }
    let generation = Uuid::new_v4();
    let legacy_generation = catalog
        .entries
        .get(id)
        .map(|e| e.legacy_generation)
        .unwrap_or(generation);
    catalog.entries.insert(
        id.into(),
        Installation {
            generation,
            legacy_generation,
            hash: None,
        },
    );
    save(root, &catalog)?;
    collect_retired(root, &catalog)
}

fn collect_retired(root: &Path, catalog: &Catalog) -> AppResult<()> {
    let dir = root.join("plugin-packages");
    if !dir.exists() {
        return collect_artifacts(root);
    }
    // Recovery needs the previous catalog's files. Revocation overrides both snapshots.
    let previous = match fs::read(root.join("plugins/catalog.json.previous")) {
        Ok(raw) => parse(&raw)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Catalog::default(),
        Err(e) => return Err(e.into()),
    };
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type()?.is_symlink() || !entry.file_type()?.is_dir() {
            continue;
        }
        if name.starts_with(".staging-") {
            fs::remove_dir_all(entry.path())?;
            continue;
        }
        if name.len() != 64 || !name.bytes().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        if catalog
            .entries
            .values()
            .chain(previous.entries.values())
            .any(|entry| !revoked(root, entry.generation) && entry.hash.as_deref() == Some(&name))
        {
            // A digest can be published again after retirement. A stale marker
            // would send every lease drop to the reaper, which takes RootLock.
            match fs::remove_file(root.join("plugin-retired").join(&name)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
            continue;
        }
        crate::atomic_file::write(&root.join("plugin-retired").join(&name), b"retired")?;
        let lease = lease_file(root, &name)?;
        if crate::file_lock::try_lock_exclusive(&lease).is_ok() {
            fs::remove_dir_all(entry.path())?;
        }
    }
    collect_artifacts(root)
}

fn collect_artifacts(root: &Path) -> AppResult<()> {
    let artifacts = root.join("plugin-artifacts");
    if !artifacts.exists() {
        return Ok(());
    }
    let mut plugins = discovery::discover_builtins();
    let packages = root.join("plugin-packages");
    if packages.exists() {
        for entry in fs::read_dir(packages)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() || entry.file_type()?.is_symlink() {
                continue;
            }
            if let Ok(plugin) =
                discovery::read_plugin(PluginFiles::Fs(entry.path()), super::SOURCE_INSTALLED)
            {
                plugins.push(plugin);
            }
        }
    }
    let retained: std::collections::HashSet<_> = plugins
        .iter()
        .flat_map(|plugin| {
            plugin
                .manifest
                .contributes
                .artifacts
                .iter()
                .filter_map(|artifact| {
                    super::artifact_path_in(
                        &root.join("plugin-artifacts").join(&plugin.id),
                        artifact,
                    )
                    .ok()
                    .and_then(|path| path.parent().map(Path::to_path_buf))
                })
        })
        .collect();
    // Only the new digest directories are managed. Retained legacy files and
    // unknown/conflicting source directories remain migration archives.
    let mut level = vec![artifacts];
    for depth in 0..4 {
        let mut next = Vec::new();
        for directory in level {
            for entry in fs::read_dir(directory)? {
                let entry = entry?;
                if !entry.file_type()?.is_dir() || entry.file_type()?.is_symlink() {
                    continue;
                }
                let path = entry.path();
                if depth == 3 {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.len() == 64
                        && name.bytes().all(|c| c.is_ascii_hexdigit())
                        && !retained.contains(&path)
                    {
                        fs::remove_dir_all(path)?;
                    }
                } else {
                    next.push(path);
                }
            }
        }
        level = next;
    }
    Ok(())
}

/// Existing vault approvals survive the first migration. A new installation
/// generation clears the old authority even when the bytes/signers match.
pub fn reconcile_generation(
    conn: &rusqlite::Connection,
    plugin: &DiscoveredPlugin,
) -> AppResult<()> {
    use rusqlite::OptionalExtension;
    let Some(generation) = &plugin.generation else {
        return Ok(());
    };
    let previous: Option<String> = conn
        .query_row(
            "SELECT generation FROM plugin_installations WHERE plugin_id = ?1",
            [&plugin.id],
            |row| row.get(0),
        )
        .optional()?;
    if previous
        .as_ref()
        .or(plugin.legacy_generation.as_ref())
        .is_some_and(|old| old != generation)
    {
        conn.execute(
            "UPDATE plugins SET enabled = 0, accepted_hash = '', signer = NULL,
            last_load_error = 'plugin was reinstalled; approval required' WHERE id = ?1",
            [&plugin.id],
        )?;
    }
    conn.execute(
        "INSERT INTO plugin_installations(plugin_id, generation) VALUES (?1, ?2)
        ON CONFLICT(plugin_id) DO UPDATE SET generation = excluded.generation",
        rusqlite::params![plugin.id, generation],
    )?;
    Ok(())
}

pub fn require_generation(conn: &rusqlite::Connection, plugin: &DiscoveredPlugin) -> AppResult<()> {
    use rusqlite::OptionalExtension;
    if let Some(generation) = &plugin.generation {
        let mut stmt = conn
            .prepare_cached("SELECT generation FROM plugin_installations WHERE plugin_id = ?1")?;
        let accepted: Option<String> = stmt.query_row([&plugin.id], |row| row.get(0)).optional()?;
        if accepted.as_ref() != Some(generation) {
            return Err(AppError::InvalidArg(
                "plugin installation changed; discover and approve it again".into(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn storage_hash_keeps_the_digest_catalogs_store() {
        let files = vec![
            (
                "z/plugin.wasm".to_string(),
                (0..=255).cycle().take(70_000).collect(),
            ),
            ("manifest.json".to_string(), b"{}".to_vec()),
            ("empty".to_string(), Vec::new()),
            (
                "a \"q\" \\ \n\u{1}é.txt".to_string(),
                vec![0, 9, 10, 99, 100, 255],
            ),
        ];
        let mut sorted = files.clone();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let expected = super::super::sha256_hex(&serde_json::to_vec(&sorted).unwrap());
        assert_eq!(super::storage_hash(&files).unwrap(), expected);
    }

    #[test]
    fn storage_hash_matches_serde_json_across_chunk_boundaries() {
        for len in [0usize, 1, 2, 511, 512, 513, 1024, 1025] {
            let bytes: Vec<u8> = (0..len).map(|i| (i % 256) as u8).collect();
            let files = vec![("blob.bin".to_string(), bytes)];
            let expected = super::super::sha256_hex(&serde_json::to_vec(&files).unwrap());
            assert_eq!(
                super::storage_hash(&files).unwrap(),
                expected,
                "mismatch at len={len}"
            );
        }
    }
}
