/**
 * Plugin loading bootstrap.
 *
 * In the app (Tauri), plugins are discovered from disk by the backend
 * (`plugins_discover`): bundled core plugins from the app resource dir and
 * third-party plugins from the profile's app-data dir. The backend assigns each
 * plugin's trust `source` from its load location and applies the integrity gate,
 * then hands back the reconciled record + parsed manifest. This module registers
 * the contributions of the enabled ones into the reactive registry.
 *
 * Outside Tauri (`vite preview` / web-mobile) there is no backend and no disk
 * discovery. The bundled Wasm plugins, which the page can run
 * (`browser-runtime.ts`), are registered as builtins from the repo-root
 * `plugins/` manifests the app also ships. Their on/off choice is kept in
 * localStorage, since there is no backend record to hold it.
 *
 * Every plugin loads in isolation: a manifest that fails validation is recorded
 * as that plugin's load error and skipped, so a broken plugin can never take
 * down startup or another plugin.
 */

import { isTauri } from '$lib/api/core';
import { pluginsDiscover, type DiscoveredPluginView } from '$lib/api/plugins';
import { readAppStorage, writeAppStorage } from '$lib/storage/app-storage';
import { isRecord } from '$lib/validation';
import { browserTabVaultId, FIRST_VAULT_ID } from '$lib/browser/vaults';
import {
  bundledDeclarativeManifests,
  bundledWasmManifests
} from './bundled-manifests';
import {
  allPlugins,
  unregisterPlugin,
  recordPluginLoadError,
  registerPlugin
} from './registry.svelte';
import { hydratePluginSettings } from './settings-store.svelte';
import { reportGatedPlugins, type GatedPlugin } from './gate-notify';
import { SOURCE_INSTALLED } from './source';

/** Best-effort id extraction for the error path (manifest may be malformed). */
function manifestId(manifest: unknown): string {
  if (manifest && typeof manifest === 'object' && 'id' in manifest) {
    const id = (manifest as { id: unknown }).id;
    if (typeof id === 'string') return id;
  }
  return '<unknown>';
}

/** Manifest `name`, falling back to `fallback` (for notifications). */
function manifestName(manifest: unknown, fallback: string): string {
  if (manifest && typeof manifest === 'object' && 'name' in manifest) {
    const name = (manifest as { name: unknown }).name;
    if (typeof name === 'string') return name;
  }
  return fallback;
}

const BROWSER_ENABLED_KEY = 'notes-app:browser-plugins-enabled:v1';

/** Plugin switches belong to a vault, as in the app's vault database. The
 * first vault keeps the key from before there could be several. */
function browserPluginsKey(): string {
  const vaultId = browserTabVaultId();
  return vaultId === FIRST_VAULT_ID
    ? BROWSER_ENABLED_KEY
    : `${BROWSER_ENABLED_KEY}:vault:${vaultId}`;
}

function browserEnabledChoices(): Record<string, unknown> {
  try {
    const parsed: unknown = JSON.parse(
      readAppStorage(browserPluginsKey()) ?? '{}'
    );
    return isRecord(parsed) ? parsed : {};
  } catch {
    return {};
  }
}

/** The user's choice for a bundled plugin in the browser, else its default. */
function browserPluginEnabled(manifest: unknown): boolean {
  const stored = browserEnabledChoices()[manifestId(manifest)];
  if (typeof stored === 'boolean') return stored;
  return !(isRecord(manifest) && manifest.enabledByDefault === false);
}

/** Remember a browser enable/disable across reloads. */
export function saveBrowserPluginEnabled(id: string, enabled: boolean): void {
  writeAppStorage(
    browserPluginsKey(),
    JSON.stringify({ ...browserEnabledChoices(), [id]: enabled })
  );
}

/**
 * Third-party plugins the gate disabled. A never-approved install has an empty
 * `acceptedHash` (it is `'new'`); a plugin whose manifest changed since approval
 * keeps its old accepted hash (it is `'changed'`) — the two drive different
 * notifications.
 */
function gatedFromViews(views: DiscoveredPluginView[]): GatedPlugin[] {
  return views
    .filter(
      (v) =>
        !v.record.enabled &&
        !!v.record.lastLoadError &&
        v.record.source === SOURCE_INSTALLED
    )
    .map((v) => ({
      id: v.record.id,
      name: manifestName(v.manifest, v.record.id),
      reason: v.record.acceptedHash === '' ? 'new' : 'changed'
    }));
}

/**
 * Register one discovered plugin. Registers with the backend's authoritative
 * `enabled` flag so disabled plugins stay in the registry (visible in the
 * management overview to re-enable) while contributing nothing. A backend load
 * error (e.g. the integrity gate) is surfaced; a manifest that fails frontend
 * validation is recorded and skipped.
 */
function applyDiscovered(view: DiscoveredPluginView): void {
  const { record, manifest } = view;
  try {
    registerPlugin(manifest, {
      enabled: record.enabled,
      granted: record.grantedPermissions
    });
    if (record.lastLoadError)
      recordPluginLoadError(record.id, record.lastLoadError);
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    recordPluginLoadError(record.id ?? manifestId(manifest), message);
    console.error('[plugins] failed to register plugin', record.id, err);
  }
}

/**
 * Load all plugins. Idempotent — re-running replaces existing registrations, so
 * it is safe to call again after a profile switch.
 */
export async function loadPlugins(): Promise<void> {
  if (!isTauri()) {
    for (const manifest of [
      ...bundledWasmManifests(),
      ...bundledDeclarativeManifests()
    ]) {
      try {
        registerPlugin(manifest, { enabled: browserPluginEnabled(manifest) });
      } catch (err) {
        recordPluginLoadError(
          manifestId(manifest),
          err instanceof Error ? err.message : String(err)
        );
      }
    }
    return;
  }
  try {
    const views = await pluginsDiscover();
    const present = new Set(views.map((view) => view.record.id));
    for (const { manifest } of allPlugins()) {
      if (!present.has(manifest.id)) unregisterPlugin(manifest.id);
    }
    for (const view of views) applyDiscovered(view);
    // Pull each plugin's stored settings into the cache so the first
    // synchronous read (a settings control, a `$derived`) already has the real
    // value rather than the manifest default.
    await Promise.all(
      views.map((view) => hydratePluginSettings(view.record.id))
    );
    // Surface (or clear) the "needs re-approval" notification for any
    // third-party plugin the gate disabled.
    reportGatedPlugins(gatedFromViews(views));
  } catch (err) {
    console.error('[plugins] discovery failed', err);
  }
}

/** Keep every window's registry and settings synchronized with root changes. */
export function watchPluginChanges(): () => void {
  if (!isTauri()) return () => {};
  let stopped = false;
  let pending = false;
  let running = false;
  let unlisten: (() => void) | undefined;
  const refresh = async () => {
    pending = true;
    if (running) return;
    running = true;
    try {
      while (pending && !stopped) {
        pending = false;
        await loadPlugins();
        const { refreshPluginAdmin } = await import('./manage.svelte');
        await refreshPluginAdmin();
      }
    } finally {
      running = false;
    }
  };
  void import('$lib/api/events')
    .then(({ listen, TauriEventName }) =>
      listen(TauriEventName.PluginsChanged, () => {
        void refresh();
      })
    )
    .then((stop) => {
      if (stopped) stop();
      else unlisten = stop;
    })
    .catch((err) => console.error('[plugins] change listener failed', err));
  return () => {
    stopped = true;
    unlisten?.();
  };
}
