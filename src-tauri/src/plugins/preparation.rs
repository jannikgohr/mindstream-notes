//! Bounded, serial compilation of approved packages. Never executes a guest.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, OnceLock};

use super::runtime::wasm::cache as wasm_cache;
use super::runtime::wasm::precompiled::VerifiedComponent;
use super::{discovery::DiscoveredPlugin, discovery::PluginFiles, precompiled, runtime};

type Key = ([u8; 32], PathBuf);
struct Job {
    key: Key,
    // Keeps an installed generation alive until preparation finishes.
    plugin: DiscoveredPlugin,
}
struct Worker {
    sender: mpsc::SyncSender<Job>,
    pending: Arc<Mutex<HashSet<Key>>>,
}

fn has_cached_cwasm(cache: &Path, digest: &wasm_cache::Digest32) -> bool {
    let filename = format!("{}.cwasm", wasm_cache::hex(digest));
    if let Some(engine) = precompiled::engine_key() {
        return cache.join(engine).join(&filename).is_file();
    }
    let Ok(entries) = std::fs::read_dir(cache) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        path.is_dir() && path.join(&filename).is_file()
    })
}

/// Only eagerly spin up Wasmtime when a plugin genuinely needs Cranelift
/// compilation. Bundled plugins already ship precompiled native artifacts in
/// the binary, and previously compiled third-party plugins already sit on disk
/// as `.cwasm`; loading either on first actual call avoids booting Wasmtime
/// and mapping compiled code on every startup.
fn needs_background_compile(
    plugin: &DiscoveredPlugin,
    component: &VerifiedComponent,
    cache: &Path,
) -> bool {
    if matches!(plugin.files, PluginFiles::Embedded(_)) && precompiled::find(component).is_some() {
        return false;
    }
    !has_cached_cwasm(cache, &component.digest())
}

pub(super) fn schedule(plugin: DiscoveredPlugin, cache: PathBuf) {
    let Some(component) = plugin.entry_bytes.as_ref() else {
        return;
    };
    if !needs_background_compile(&plugin, component, &cache) {
        return;
    }
    static WORKER: OnceLock<Option<Worker>> = OnceLock::new();
    let Some(worker) = WORKER.get_or_init(|| {
        let (sender, receiver) = mpsc::sync_channel::<Job>(8);
        let pending = Arc::new(Mutex::new(HashSet::new()));
        let active = pending.clone();
        std::thread::Builder::new()
            .name("plugin-prepare".into())
            .spawn(move || {
                while let Ok(job) = receiver.recv() {
                    let component = job
                        .plugin
                        .entry_bytes
                        .as_ref()
                        .expect("Wasm preparation job");
                    let bundled = matches!(job.plugin.files, PluginFiles::Embedded(_))
                        .then(|| precompiled::find(component))
                        .flatten();
                    let result = runtime::wasm::WasmRuntime::global().and_then(|runtime| {
                        runtime.prepare_component(component, Some(&job.key.1), bundled.as_ref())
                    });
                    if let Err(error) = result {
                        log::warn!("[plugins] preparation of {}: {error}", job.plugin.id);
                    }
                    active
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&job.key);
                }
            })
            .ok()?;
        Some(Worker { sender, pending })
    }) else {
        return;
    };
    let key = (component.digest(), cache);
    let mut pending = worker.pending.lock().unwrap_or_else(|e| e.into_inner());
    if pending.insert(key.clone())
        && worker
            .sender
            .try_send(Job {
                key: key.clone(),
                plugin,
            })
            .is_err()
    {
        // A full queue is harmless: the call path still prepares on demand.
        pending.remove(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::discovery::{builtins, discover_dir};
    use crate::plugins::SOURCE_INSTALLED;

    #[test]
    fn bundled_precompiled_plugins_skip_background_compile() {
        let dir = std::env::temp_dir().join(format!("ms-prep-bundled-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let bundled_wasm = builtins()
            .iter()
            .find(|p| p.entry_bytes.is_some())
            .expect("at least one bundled Wasm plugin");
        let component = bundled_wasm.entry_bytes.as_ref().unwrap();
        if precompiled::find(component).is_some() {
            assert!(!needs_background_compile(bundled_wasm, component, &dir));
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn installed_plugin_skips_background_compile_once_cached_on_disk() {
        let root = std::env::temp_dir().join(format!("ms-prep-inst-{}", uuid::Uuid::new_v4()));
        let pkg = root.join("pkg");
        let cache = root.join("cache");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(
            pkg.join("manifest.json"),
            r#"{"manifestVersion":2,"id":"com.example.prep","name":"Prep","version":"1.0.0","runtime":"wasm","entry":"plugin.wasm","permissions":[]}"#,
        )
        .unwrap();
        std::fs::write(pkg.join("plugin.wasm"), b"fake-wasm-bytes").unwrap();

        let installed = discover_dir(&root, SOURCE_INSTALLED)
            .into_iter()
            .find(|p| p.id == "com.example.prep")
            .unwrap();
        let component = installed.entry_bytes.as_ref().unwrap();
        assert!(needs_background_compile(&installed, component, &cache));

        let engine_dir = cache.join(precompiled::engine_key().unwrap_or("test-engine"));
        std::fs::create_dir_all(&engine_dir).unwrap();
        std::fs::write(
            engine_dir.join(format!("{}.cwasm", wasm_cache::hex(&component.digest()))),
            b"cached",
        )
        .unwrap();
        assert!(!needs_background_compile(&installed, component, &cache));

        std::fs::remove_dir_all(&root).ok();
    }
}
