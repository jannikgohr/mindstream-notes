/**
 * Plugin management view-model, shared by the desktop + mobile settings UIs.
 *
 * The management overview lists *every* installed plugin — core and
 * third-party, enabled and disabled — so a disabled plugin stays reachable to
 * turn back on. It merges two sources:
 *   - the frontend registry ({@link allPlugins}) for name/version/enabled/
 *     contributions and any frontend load error, and
 *   - the backend records ({@link pluginsList}) for the durable `source` and
 *     `lastLoadError` (integrity gate). Backend is Tauri-only; in the browser
 *     the overview is registry-only and enable/disable goes to localStorage.
 *
 * Enable/disable is optimistic + reactive: it flips the registry immediately
 * (so the plugin's settings, create-menu templates and hotkeys appear/vanish
 * live) and persists to the backend when available.
 */

import { pluginEventsForget } from '$lib/api/plugin-events';
import {
  inkRecognizerDisabled,
  inkRecognizerEnabled,
  pluginJobsForget
} from '$lib/api/plugin-jobs';
import { abortPluginJobs } from './jobs';
import { isTauri } from '$lib/api/core';
import {
  pluginsApprove,
  pluginsDisable,
  pluginsEnable,
  pluginsList,
  pluginsRemove,
  type PluginRecord
} from '$lib/api/plugins';
import { loadPlugins, saveBrowserPluginEnabled } from './load';
import { SOURCE_BUILTIN } from './source';
import {
  allPlugins,
  pluginById,
  pluginLoadError,
  setPluginEnabled,
  unregisterPlugin
} from './registry.svelte';
import { resolvePluginStringOptional } from './plugin-i18n';
import type { PluginDocSection } from './types';

/** One row of the management overview. */
export interface PluginOverviewEntry {
  id: string;
  missing: boolean;
  name: string;
  version: string;
  /** `'builtin'` or `'installed'`. */
  source: string;
  enabled: boolean;
  /** Localized one-line description (from the manifest's descriptionKey), or null. */
  description: string | null;
  /**
   * File-backed documentation sections (from `contributes.documentation`), in
   * order. Empty when the plugin ships no docs. Content is loaded lazily by the
   * docs modal (see docs-loader) — this only carries the file references.
   */
  documentation: PluginDocSection[];
  /** Why the plugin isn't contributing, if anything (bad manifest, integrity). */
  loadError: string | null;
  /** Signature verification result: `'unsigned' | 'valid' | 'invalid'`. */
  signatureStatus: string;
  /** SHA-256 fingerprint of the signer's key when signed + valid. */
  signer: string | null;
  /** Author/publisher string from the manifest, or null when unspecified. */
  author: string | null;
  hasSettings: boolean;
  /** True when the plugin publishes at least one command (⇒ bindable hotkeys). */
  hasCommands: boolean;
  permissions: string[];
  /** Binary names declared under `contributes.nativeTools` (PATH executables). */
  nativeToolBinaries: string[];
  /** Binary names declared under `contributes.nativeServices` (preview servers). */
  nativeServiceBinaries: string[];
}

const adminState = $state<{ records: Record<string, PluginRecord> }>({
  records: {}
});

/** Drop the cached backend records. Test-only; keeps suites isolated. */
export function resetPluginAdmin(): void {
  adminState.records = {};
}

/** Pull the durable backend records into the reactive cache (Tauri only). */
export async function refreshPluginAdmin(): Promise<void> {
  if (!isTauri()) return;
  try {
    const records = await pluginsList();
    const map: Record<string, PluginRecord> = {};
    for (const record of records) map[record.id] = record;
    adminState.records = map;
  } catch (err) {
    console.error('[plugins] failed to list backend records', err);
  }
}

/** Every installed plugin, enriched with backend metadata when present. */
export function pluginOverview(): PluginOverviewEntry[] {
  const entries: PluginOverviewEntry[] = allPlugins().map(
    ({ manifest, enabled }) => {
      const record = adminState.records[manifest.id];
      return {
        id: manifest.id,
        missing: false,
        name: manifest.name,
        version: manifest.version,
        source: record?.source ?? SOURCE_BUILTIN,
        enabled,
        description:
          resolvePluginStringOptional(manifest.id, manifest.descriptionKey) ??
          null,
        documentation: manifest.contributes.documentation ?? [],
        loadError:
          pluginLoadError(manifest.id) ?? record?.lastLoadError ?? null,
        signatureStatus: record?.signatureStatus ?? 'unsigned',
        signer: record?.signer ?? null,
        author: manifest.author ?? null,
        hasSettings: (manifest.contributes.settings ?? []).length > 0,
        hasCommands: (manifest.contributes.commands ?? []).length > 0,
        permissions: manifest.permissions,
        nativeToolBinaries: (manifest.contributes.nativeTools ?? []).map(
          (tool) => tool.binaryName
        ),
        nativeServiceBinaries: (manifest.contributes.nativeServices ?? []).map(
          (service) => service.binaryName
        )
      };
    }
  );
  const registered = entries.map((entry) => entry.id);
  for (const record of Object.values(adminState.records)) {
    if (registered.includes(record.id)) continue;
    entries.push({
      id: record.id,
      missing: true,
      name: record.id,
      version: record.version,
      source: record.source,
      enabled: false,
      description: null,
      documentation: [],
      loadError: record.lastLoadError,
      signatureStatus: record.signatureStatus,
      signer: record.signer,
      author: null,
      hasSettings: false,
      hasCommands: false,
      permissions: record.grantedPermissions,
      nativeToolBinaries: [],
      nativeServiceBinaries: []
    });
  }
  return entries;
}

/** Enabled plugins that contribute settings — the settings-rail children. */
export function pluginsWithSettings(): { id: string; name: string }[] {
  return allPlugins()
    .filter(
      (p) => p.enabled && (p.manifest.contributes.settings ?? []).length > 0
    )
    .map((p) => ({ id: p.manifest.id, name: p.manifest.name }));
}

/**
 * Toggle a plugin on/off. Flips the reactive registry immediately, then
 * persists to the backend. A failed write restores the old state and reports
 * the error. The browser keeps the choice in localStorage instead.
 */
export async function setPluginEnabledAdmin(
  id: string,
  enabled: boolean
): Promise<void> {
  setPluginEnabled(id, enabled);
  if (!isTauri()) {
    saveBrowserPluginEnabled(id, enabled);
    // As the backend does: a disabled plugin starts over when enabled again,
    // its request in flight stops and its jobs go. A tab without the vault
    // cannot, which only means a repeat later.
    const quiet = (what: string) => (err: unknown) =>
      console.debug(`[plugins] could not ${what}`, err);
    const recognizer = pluginById(id)?.granted.includes(
      'ink.writeRecognizedText'
    );
    if (!enabled) {
      abortPluginJobs(id);
      if (pluginById(id)?.manifest.contributes.noteEvents?.length)
        await pluginEventsForget(id).catch(quiet('forget note events'));
      await pluginJobsForget(id).catch(quiet('forget jobs'));
      if (recognizer) {
        const others = allPlugins()
          .filter(
            (p) =>
              p.manifest.id !== id &&
              p.enabled &&
              p.granted.includes('ink.writeRecognizedText')
          )
          .map((p) => p.manifest.id);
        await inkRecognizerDisabled(id, others).catch(
          quiet('hand on the recognizer')
        );
      }
    } else if (recognizer) {
      await inkRecognizerEnabled(id).catch(quiet('activate the recognizer'));
    }
    return;
  }
  try {
    const record = enabled ? await pluginsEnable(id) : await pluginsDisable(id);
    setPluginEnabled(id, record.enabled);
    adminState.records[id] = record;
  } catch (err) {
    setPluginEnabled(id, !enabled);
    throw err;
  }
}

/**
 * Re-approve a gated plugin: the backend accepts its current on-disk manifest
 * (hash + signer), then we re-discover so it registers + enables and the gate
 * notification refreshes.
 */
export async function approvePluginAdmin(id: string): Promise<void> {
  await pluginsApprove(id);
  await loadPlugins();
  await refreshPluginAdmin();
}

/** Remove a third-party package from every vault on this device. Configuration
 * stays in its vault; the row can show that the package is missing. Running
 * work retains its files until its version lease is released.
 */
export async function removePluginAdmin(id: string): Promise<void> {
  await pluginsRemove(id);
  unregisterPlugin(id);
  await refreshPluginAdmin();
}
