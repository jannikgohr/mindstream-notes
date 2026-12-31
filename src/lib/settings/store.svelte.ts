/**
 * Schema-driven settings store.
 *
 * Persistence and runtime bindings sit behind a reactive cache:
 *
 *   1. **Scoped persistence** — native vault and device settings live in
 *      separate backend documents with field-level writes. Browser previews
 *      keep scoped localStorage buckets. Account values belong to the vault.
 *
 *   2. **Local-first cache** — every value (including binding-backed ones)
 *      lives in `settings.values`. Reads are synchronous so consumers like
 *      `sort.ts`, `tree.svelte.ts`, the dialog's `isVisible` / `isModified`
 *      helpers, and any `$derived` chain can stay simple.
 *
 *   3. **Bindings** (registry.svelte.ts) — for settings whose source of
 *      truth lives elsewhere (Tauri autostart, mode-watcher, sidebar UI
 *      state, …). On startup we hydrate only bindings needed outside the
 *      dialog; on-demand bindings refresh when Settings opens. Writes go
 *      through `setSettingValue`, which optimistically updates the cache,
 *      awaits `binding.set()`, then re-reads to pick up whatever the source
 *      decided was the canonical value (autostart, for example, may silently
 *      fall back to `false` if the OS denies the permission).
 *
 * Pending writes are tracked so the UI can show a spinner — important for
 * the autostart toggle, which round-trips through Tauri IPC and isn't
 * instant.
 */

import { SvelteMap, SvelteSet } from 'svelte/reactivity';
import { isTauri } from '$lib/api/core';
import { readAppStorage, writeAppStorage } from '$lib/storage/app-storage';
import {
  assertVaultNotUnavailable,
  canWriteStorage,
  onVaultAccessChange,
  requireVaultAccess
} from '$lib/storage/vault-access.svelte';
import { createPersistenceDrain } from '$lib/persistence/drain';
import { onAppSuspend } from '$lib/editor/suspend-flush';
import { UI_PREFERENCE_IDS } from '$lib/preferences';
import { browserTabVaultId, browserVaultListed } from '$lib/browser/vaults';
import {
  FILE_TREE_TOOLBAR_STORAGE_KEY,
  hasExistingAppData
} from '$lib/components/file-tree-toolbar-preferences';
import {
  applyNativeDeviceUi,
  registerNativeDeviceUiWriter
} from '$lib/native-device-ui.svelte';
import {
  applyNativeSavedLayout,
  legacyLayoutRaw,
  registerNativeLayoutWriter
} from '$lib/api/layout';
import {
  applyNativeUiPreferences,
  registerNativeUiPreferenceWriter
} from '$lib/state.svelte';
import { listen, TauriEventName } from '$lib/api/events';
import {
  initializeUiSettings,
  loadUiSettings,
  patchUiSetting,
  type UiSettingsSnapshot
} from '$lib/api/ui-settings';
import schemaData from './schema.json';
import { SETTING_BINDINGS } from './registry.svelte';
import { getPlatform, matchesPlatformFilter } from '$lib/platform';
import type { Category, Section, SettingsSchema, Setting } from './types';

const DEVICE_STORAGE_KEY = 'notes-app:settings:v1';
const VAULT_STORAGE_KEY_PREFIX = 'notes-app:settings:v1:vault:';
const DEFAULT_VAULT_ID = 'default';

export const SCHEMA = schemaData as unknown as SettingsSchema;

/** Flat list of every setting definition, in declaration order. */
export const ALL_SETTINGS: Setting[] = (() => {
  const flat: Setting[] = [];
  for (const cat of SCHEMA.categories) {
    for (const sec of cat.sections) {
      for (const s of sec.settings) flat.push(s);
    }
  }
  return flat;
})();

/** Map id -> Setting for quick lookups. */
export const BY_ID: Record<string, Setting> = Object.fromEntries(
  ALL_SETTINGS.map((s) => [s.id, s])
);

/**
 * Resolver for setting definitions that live outside the static schema —
 * currently plugin-contributed settings, keyed `plugins.<pluginId>.<id>`. The
 * plugins layer registers one at startup so the store can honour a plugin
 * setting's scope + default without importing the plugins layer itself (which
 * would couple the core store to it). Consulted only after the static schema.
 */
export type DynamicSettingResolver = (id: string) => Setting | undefined;
let dynamicSettingResolver: DynamicSettingResolver | null = null;

export function registerDynamicSettingResolver(
  resolver: DynamicSettingResolver | null
): void {
  dynamicSettingResolver = resolver;
}

/**
 * Storage for settings this store does not own.
 *
 * Plugin settings are persisted in the vault database, not `localStorage`,
 * because the backend passes them to scripts and has to be able to read them.
 * The plugins layer registers this at startup so the dialog, `isModified` and
 * every `$derived` chain keep working against one API without the core store
 * importing the plugins layer.
 *
 * `read` stays synchronous — the whole store is built on synchronous reads —
 * so an implementation is expected to keep its own cache.
 */
export interface ExternalSettingStore {
  owns: (id: string) => boolean;
  read: (id: string) => unknown;
  has: (id: string) => boolean;
  write: (id: string, value: unknown) => Promise<void>;
  clear: (id: string) => Promise<void>;
}
let externalStore: ExternalSettingStore | null = null;

export function registerExternalSettingStore(
  store: ExternalSettingStore | null
): void {
  externalStore = store;
}

type WriteObserver = (id: string) => (() => void) | void;
let writeObserver: WriteObserver | null = null;

/**
 * Told the id of each setting about to be written or reset, in both hosts.
 * What it returns runs if the save fails.
 */
export function registerSettingWriteObserver(
  observer: WriteObserver | null
): void {
  writeObserver = observer;
}

/** Static schema first, then any dynamically-registered (plugin) setting. */
function settingDef(id: string): Setting | undefined {
  return BY_ID[id] ?? dynamicSettingResolver?.(id);
}

export function defaultForSetting(def: Setting): unknown {
  const platformDefaults = def.defaultByPlatform;
  const current = getPlatform();
  if (platformDefaults && current) {
    if (current in platformDefaults) return platformDefaults[current];
    if (
      ['windows', 'macos', 'linux', 'freebsd'].includes(current) &&
      'desktop' in platformDefaults
    ) {
      return platformDefaults.desktop;
    }
    if (['android', 'ios'].includes(current) && 'mobile' in platformDefaults) {
      return platformDefaults.mobile;
    }
  }
  return 'default' in def ? def.default : undefined;
}

let activeSettingsVaultId = isTauri() ? DEFAULT_VAULT_ID : browserTabVaultId();

function vaultStorageKey(vaultId: string): string {
  return `${VAULT_STORAGE_KEY_PREFIX}${vaultId}`;
}

function scopeForId(id: string): 'V' | 'D' {
  const def = settingDef(id);
  if (def) return def.scope;
  // The sign-in form owns account.serverUrl dynamically, outside schema.json.
  if (id.startsWith('account.')) return 'V';
  // The file tree's open folders name folders of one vault.
  if (id === 'ui.expandedFolders') return 'V';
  // Its notes are in the trash of one vault.
  if (id.startsWith('sync.lostFolder.')) return 'V';
  return 'D';
}

function isStoredSettingsRecord(
  value: unknown
): value is Record<string, unknown> {
  return Boolean(value) && typeof value === 'object' && !Array.isArray(value);
}

export function parseStoredSettings(
  raw: string
): Record<string, unknown> | null {
  const parsed: unknown = JSON.parse(raw);
  return isStoredSettingsRecord(parsed) ? parsed : null;
}

function readStorage(key: string): Record<string, unknown> | null {
  if (typeof localStorage === 'undefined') return {};
  try {
    const raw = readAppStorage(key);
    return raw ? parseStoredSettings(raw) : null;
  } catch {
    return null;
  }
}

function pickScoped(
  raw: Record<string, unknown> | null | undefined,
  scope: 'V' | 'D'
): Record<string, unknown> {
  const picked: Record<string, unknown> = {};
  for (const [id, value] of Object.entries(raw ?? {})) {
    if (scopeForId(id) === scope) picked[id] = value;
  }
  return picked;
}

/** Settings that no longer exist. Values saved by older builds are dropped on load.
 *  `editor.autoSave`: saving is always on. `editor.defaultMode`: Markdown
 *  notes have no Source or Split view. */
const RETIRED_SETTINGS = [
  'appearance.accent',
  'editor.autoSave',
  'editor.defaultMode'
];

function loadRaw(vaultId = activeSettingsVaultId): Record<string, unknown> {
  const deviceRaw = readStorage(DEVICE_STORAGE_KEY);
  const vaultRaw = readStorage(vaultStorageKey(vaultId));
  // Back-compat: the old single settings key contained both device and
  // vault values. Seed the default vault from it until a scoped vault key
  // exists; new/non-default vaults start from schema defaults.
  const legacyVaultRaw =
    vaultRaw === null && vaultId === DEFAULT_VAULT_ID ? deviceRaw : null;
  const content = { ...(vaultRaw ?? legacyVaultRaw ?? {}) };
  if (readAppStorage('mindstream:appearance-migration:v1'))
    delete content['appearance.uiFontSize'];
  const values = {
    // Device bucket: only its device-scoped ids. This key historically also
    // held vault-scoped values (pre-scoping), so it stays filtered or those
    // would leak into every vault.
    ...pickScoped(deviceRaw, 'D'),
    // Vault bucket: loaded wholesale — a value's *bucket is its scope*.
    // `persistNow` only ever writes vault-scoped ids here, so everything present
    // belongs to this vault. We deliberately do NOT re-derive each id's scope
    // via `scopeForId` on read: a plugin's vault-scoped setting (e.g. the
    // Templates folder/tag) is loaded at startup *before* its plugin registers,
    // so `scopeForId` would misclassify it as device-scoped and drop it —
    // silently losing the value on every restart.
    ...content
  };
  for (const id of RETIRED_SETTINGS) delete values[id];
  return values;
}

function migrateBrowserAppearance(vaultId: string): boolean {
  if (readAppStorage('mindstream:appearance-migration:v1')) return false;
  const read = (key: string) => {
    const raw = readAppStorage(key);
    const value = raw === null ? {} : parseStoredSettings(raw);
    if (value === null)
      throw new Error(
        'Appearance migration refused malformed browser settings; original data retained'
      );
    return value;
  };
  const device = read(DEVICE_STORAGE_KEY);
  const source =
    readAppStorage(vaultStorageKey(vaultId)) === null &&
    vaultId === DEFAULT_VAULT_ID
      ? device
      : read(vaultStorageKey(vaultId));
  const id = 'appearance.uiFontSize';
  if (!Object.hasOwn(device, id) && Object.hasOwn(source, id))
    device[id] = source[id];
  archiveBrowserAppearance(vaultId);
  writeAppStorage(DEVICE_STORAGE_KEY, JSON.stringify(device));
  writeAppStorage('mindstream:appearance-migration:v1', vaultId);
  return true;
}

function archiveBrowserAppearance(vaultId: string): void {
  const raw = readAppStorage(vaultStorageKey(vaultId));
  const key = `mindstream:appearance-source:v1:${vaultId}`;
  if (raw !== null && !readAppStorage(key)) {
    const values = parseStoredSettings(raw);
    if (values && Object.hasOwn(values, 'appearance.uiFontSize'))
      writeAppStorage(key, raw);
  }
}

interface SettingsState {
  values: Record<string, unknown>;
  /** Ids whose async binding write is currently in flight. */
  pending: SvelteSet<string>;
}

export const settings = $state<SettingsState>({
  values: isTauri() ? {} : loadRaw(activeSettingsVaultId),
  pending: new SvelteSet<string>()
});

/**
 * Browser ids edited in this tab since its last save. A save writes these over
 * what is stored now, and nothing read from storage replaces them, so another
 * tab's save keeps this tab's edits and this tab's save keeps the other's.
 */
// Bookkeeping, never rendered.
// eslint-disable-next-line svelte/prefer-svelte-reactivity
const browserEdited = new Set<string>();
/**
 * Ids a migration rewrote in this tab since its last save. Every tab does the
 * same rewrite, so unlike an edit it gives way to a value stored since.
 */
// eslint-disable-next-line svelte/prefer-svelte-reactivity
const browserMigrated = new Set<string>();

function browserEdit(id: string): void {
  browserEdited.add(id);
  persist();
}

/** Put the unsaved changes among `own` over what is stored. */
function applyUnsaved(
  stored: Record<string, unknown>,
  own: Record<string, unknown>,
  covers: (id: string) => boolean = () => true
): void {
  // Without the old values another tab has saved its rewrite already.
  const rewritten = ![...browserMigrated].some(
    (id) => !(id in own) && id in stored
  );
  for (const id of browserMigrated) {
    if (!covers(id)) continue;
    if (!(id in own)) delete stored[id];
    else if (!rewritten && !(id in stored)) stored[id] = own[id];
  }
  for (const id of browserEdited) {
    if (!covers(id)) continue;
    if (id in own) stored[id] = own[id];
    else delete stored[id];
  }
}

// A tab that could not open its vault kept the settings it read at startup,
// and another tab may have saved newer ones since. When this tab gets its
// vault after all, read them again and put its own edits back on top. The
// same goes for a tab whose worker stopped, since another tab may have owned
// the vault until this one reconnected, and for a tab that saw the owner save.
let settingsMayBeStale = false;
onVaultAccessChange((status, previous) => {
  if (isTauri()) return;
  if (previous === 'ready' && status !== 'ready') settingsMayBeStale = true;
  if (status !== 'ready') return;
  const stale = settingsMayBeStale || previous === 'unavailable';
  settingsMayBeStale = false;
  if (stale) {
    const edits = settings.values;
    const values = loadRaw(activeSettingsVaultId);
    for (const id of Object.keys(edits))
      if (id in SETTING_BINDINGS) values[id] = edits[id];
    applyUnsaved(values, edits);
    settings.values = values;
  }
  // A binding's held write was dropped too, so it is made again.
  for (const id of browserEdited)
    SETTING_BINDINGS[id]?.apply?.(settings.values[id]);
  if (browserEdited.size || browserMigrated.size) persistNow();
});

if (!isTauri() && typeof window !== 'undefined')
  window.addEventListener('storage', (event) => {
    if (event.storageArea !== localStorage) return;
    for (const [id, binding] of Object.entries(SETTING_BINDINGS))
      if (binding.storageKey === event.key) void refreshSetting(id);
    // The vault's owner saved after this tab read its settings.
    if (event.key === vaultStorageKey(activeSettingsVaultId))
      settingsMayBeStale = true;
    if (event.key !== DEVICE_STORAGE_KEY) return;
    const device = pickScoped(readStorage(DEVICE_STORAGE_KEY), 'D');
    const theirs = (id: string) =>
      !(id in SETTING_BINDINGS) && !browserEdited.has(id);
    for (const id of Object.keys(settings.values))
      if (settingDef(id)?.scope === 'D' && !(id in device) && theirs(id))
        delete settings.values[id];
    for (const [id, value] of Object.entries(device))
      if (theirs(id)) settings.values[id] = value;
  });

let nativeReady: Promise<void> | null = null;
const acceptedWrites = createPersistenceDrain();

export async function flushSettingsWrites(): Promise<void> {
  await nativeReady;
  await acceptedWrites.flush();
  persistNow();
}
let nativeQueue: Promise<unknown> = Promise.resolve();
const nativePending = new SvelteMap<string, number>();
const bindingPending = new SvelteMap<string, number>();
const bindingVersions = new SvelteMap<string, number>();
const bindingReads = new SvelteMap<string, number>();
const bindingQueues = new SvelteMap<string, Promise<void>>();
const bindingConfirmed = new SvelteMap<string, unknown>();
let nativeListenersStarted = false;

function updatePending(id: string): void {
  if (nativePending.has(id) || bindingPending.has(id)) settings.pending.add(id);
  else settings.pending.delete(id);
}

function enqueueNative<T>(work: () => Promise<T>): Promise<T> {
  const task = nativeQueue.then(work);
  nativeQueue = task.catch(() => {});
  return task;
}

function applyNativeSnapshot(snapshot: UiSettingsSnapshot): void {
  const previous = settings.values;
  const values = { ...snapshot.values };
  // Bindings and optimistic writes keep their own in-flight state. A refresh
  // can restore an older revision after recovery, so do not reject it by number.
  for (const id of Object.keys(previous)) {
    if (
      (id in SETTING_BINDINGS &&
        !Object.values(UI_PREFERENCE_IDS).includes(id)) ||
      nativePending.has(id)
    )
      values[id] = previous[id];
  }
  for (const id of nativePending.keys()) {
    if (!(id in previous)) delete values[id];
  }
  settings.values = values;
  applyNativeUiPreferences(values);
  applyNativeSavedLayout(
    activeSettingsVaultId,
    $state.snapshot(values['ui.dockLayout'])
  );
  applyNativeDeviceUi(values);
}

export async function refreshNativeSettings(): Promise<void> {
  if (!isTauri() || !nativeReady) return;
  await nativeReady;
  await enqueueNative(async () => {
    applyNativeSnapshot(await loadUiSettings(activeSettingsVaultId));
  });
}

function startNativeListeners(): void {
  if (nativeListenersStarted) return;
  nativeListenersStarted = true;
  const refresh = () => {
    void refreshNativeSettings().catch((err) =>
      console.warn('[settings] document refresh failed', err)
    );
  };
  window.addEventListener('focus', refresh);
  void listen(TauriEventName.UiSettingsChanged, refresh).catch((err) =>
    console.warn('[settings] document listener failed', err)
  );
  const refreshDesktop = () => {
    void hydrateSettings('desktop');
  };
  window.addEventListener('focus', refreshDesktop);
  void listen(TauriEventName.DesktopSettingsChanged, refreshDesktop).catch(
    (err) => console.warn('[settings] desktop listener failed', err)
  );
}

export async function setSettingsVaultId(id: string): Promise<void> {
  const next = id || DEFAULT_VAULT_ID;
  if (isTauri()) {
    if (nativeReady) {
      if (next !== activeSettingsVaultId) {
        throw new Error('a native worker cannot change its settings vault');
      }
      return nativeReady;
    }
    activeSettingsVaultId = next;
    nativeReady = (async () => {
      // Pass the raw bytes: malformed legacy buckets must stop migration,
      // rather than being interpreted as an empty map by readStorage.
      const snapshot = await initializeUiSettings(
        next,
        readAppStorage(DEVICE_STORAGE_KEY),
        readAppStorage(vaultStorageKey(next)),
        readAppStorage('notes-app:preferences:v1'),
        legacyLayoutRaw(next),
        {
          toolbarRaw: readAppStorage(FILE_TREE_TOOLBAR_STORAGE_KEY),
          hadExistingData: hasExistingAppData(),
          displayModeRaw: readAppStorage('notes-app:mobile:displayMode')
        }
      );
      applyNativeSnapshot(snapshot);
      startNativeListeners();
      await hydrateSettings('startup');
    })();
    try {
      await nativeReady;
    } catch (err) {
      nativeReady = null;
      throw err;
    }
    return;
  }
  const migratedAppearance = migrateBrowserAppearance(next);
  if (next === activeSettingsVaultId) {
    if (migratedAppearance) settings.values = loadRaw(next);
    return;
  }
  if (!migratedAppearance) persistNow();
  activeSettingsVaultId = next;
  settings.values = loadRaw(activeSettingsVaultId);
  void hydrateSettings('startup');
}

function writeNativeSetting(
  id: string,
  value: unknown,
  remove = false
): Promise<void> {
  return acceptedWrites.track(persistNativeSetting(id, value, remove));
}

async function persistNativeSetting(
  id: string,
  value: unknown,
  remove = false
): Promise<void> {
  if (!nativeReady) throw new Error('native settings have not initialized');
  await nativeReady;
  const hadPrevious = id in settings.values;
  const previous = settings.values[id];
  nativePending.set(id, (nativePending.get(id) ?? 0) + 1);
  settings.pending.add(id);
  if (remove) delete settings.values[id];
  else settings.values[id] = value;
  try {
    await enqueueNative(async () => {
      try {
        const snapshot = await patchUiSetting(
          activeSettingsVaultId,
          id,
          value,
          remove
        );
        // Adopt the canonical response for this completed write unless a newer
        // local write to the same field is already queued.
        if (nativePending.get(id) === 1 && (bindingPending.get(id) ?? 0) <= 1) {
          if (id in snapshot.values) settings.values[id] = snapshot.values[id];
          else delete settings.values[id];
        }
        applyNativeSnapshot(snapshot);
      } catch (err) {
        if (nativePending.get(id) === 1 && (bindingPending.get(id) ?? 0) <= 1) {
          try {
            const snapshot = await loadUiSettings(activeSettingsVaultId);
            if (id in snapshot.values)
              settings.values[id] = snapshot.values[id];
            else delete settings.values[id];
            applyNativeSnapshot(snapshot);
          } catch {
            if (hadPrevious) settings.values[id] = previous;
            else delete settings.values[id];
          }
        }
        throw err;
      }
    });
  } finally {
    const remaining = (nativePending.get(id) ?? 1) - 1;
    if (remaining) nativePending.set(id, remaining);
    else {
      nativePending.delete(id);
    }
    updatePending(id);
  }
}

registerNativeUiPreferenceWriter(async (id, value) => {
  try {
    await writeNativeSetting(id, value);
  } catch (err) {
    applyNativeUiPreferences(settings.values);
    throw err;
  }
});

registerNativeLayoutWriter(async (vaultId, value) => {
  if (vaultId !== activeSettingsVaultId)
    throw new Error('layout vault does not match the running worker');
  await writeNativeSetting('ui.dockLayout', value);
});

registerNativeDeviceUiWriter(async (id, value) => {
  try {
    await writeNativeSetting(id, value);
  } catch (err) {
    applyNativeDeviceUi(settings.values);
    throw err;
  }
});

/**
 * Pull binding-backed settings into the cache. Errors are logged and
 * swallowed so one busted binding (e.g. the autostart plugin missing on a
 * stripped-down build) doesn't poison the rest of the dialog.
 */
export async function hydrateSettings(
  scope: 'startup' | 'all' | 'desktop' = 'startup'
): Promise<void> {
  await Promise.all(
    Object.entries(SETTING_BINDINGS).map(async ([id, binding]) => {
      if (scope === 'startup' && binding.hydrate === 'on-demand') return;
      if (scope === 'desktop' && binding.document !== 'desktop') return;
      await refreshSetting(id);
    })
  );
}

/**
 * Refresh a single binding-backed setting from its source. Used by the
 * dialog on open so the value reflects any out-of-band change (e.g. the
 * user disabled autostart from the OS settings panel).
 */
export async function refreshSetting(id: string): Promise<void> {
  const binding = SETTING_BINDINGS[id];
  // An edit whose write was dropped stays until the vault is back.
  if (!binding || bindingPending.has(id) || browserEdited.has(id)) return;
  const version = bindingVersions.get(id);
  const read = (bindingReads.get(id) ?? 0) + 1;
  bindingReads.set(id, read);
  try {
    const value = await binding.get();
    if (
      bindingPending.has(id) ||
      bindingVersions.get(id) !== version ||
      bindingReads.get(id) !== read
    )
      return;
    bindingConfirmed.set(id, value);
    settings.values[id] = value;
    binding.apply?.(value);
  } catch (err) {
    console.warn('[settings] refresh failed for', id, err);
  }
}

// Kick off the initial hydration once at import time. Components shouldn't
// have to await this — they'll re-render when the cache populates.
void hydrateSettings('startup');

/**
 * Synchronous read: returns the cached value, falling back to the schema
 * default while a binding hasn't hydrated yet. Stays sync so `$derived`
 * chains, `isVisible`, and non-component consumers (sort.ts, tree.svelte.ts)
 * don't have to thread Promises.
 */
export function getSettingValue(id: string): unknown {
  if (externalStore?.owns(id)) {
    if (externalStore.has(id)) return externalStore.read(id);
    const def = settingDef(id);
    return def ? defaultForSetting(def) : undefined;
  }
  if (id in settings.values) return settings.values[id];
  const def = settingDef(id);
  return def ? defaultForSetting(def) : undefined;
}

/** True when a value was explicitly loaded/saved, not just schema-defaulted. */
export function hasSettingValue(id: string): boolean {
  if (externalStore?.owns(id)) return externalStore.has(id);
  return id in settings.values;
}

/**
 * Async write: for binding-backed settings, updates the cache
 * optimistically, awaits the binding's `set()`, then re-reads from the
 * binding to pick up whatever value actually stuck. Rolls back the cache
 * if the binding throws so a failed Tauri call doesn't leave the UI lying.
 */
export function setSettingValue(id: string, value: unknown): Promise<void> {
  const undo = writeObserver?.(id);
  return acceptedWrites.track(
    persistSettingValue(id, value).catch((err) => {
      undo?.();
      throw err;
    })
  );
}

async function persistSettingValue(id: string, value: unknown): Promise<void> {
  // A browser tab without its vault cannot save, so it must not show a change
  // as made either. Native writes wait in the command gate instead.
  if (!isTauri()) assertVaultNotUnavailable(`setting ${id}`);
  if (externalStore?.owns(id)) {
    await externalStore.write(id, value);
    return;
  }
  const binding = SETTING_BINDINGS[id];
  if (binding) {
    const prev = settings.values[id];
    const version = (bindingVersions.get(id) ?? 0) + 1;
    bindingVersions.set(id, version);
    bindingPending.set(id, (bindingPending.get(id) ?? 0) + 1);
    settings.values[id] = value;
    updatePending(id);
    binding.apply?.(value);
    // Held until the vault is ready, and dropped if it was lost meanwhile.
    if (
      !isTauri() &&
      binding.storageKey &&
      localStorage.getItem(binding.storageKey) !== String(value)
    )
      browserEdited.add(id);
    const previous = bindingQueues.get(id) ?? Promise.resolve();
    const task = previous.then(async () => {
      await binding.set(value);
      try {
        const canonical = await binding.get();
        bindingConfirmed.set(id, canonical);
        if (bindingVersions.get(id) === version) {
          settings.values[id] = canonical;
          binding.apply?.(canonical);
        }
      } catch {
        /* Keep the optimistic value when read-back is unavailable. */
      }
    });
    const tail = task.catch(() => {});
    bindingQueues.set(id, tail);
    try {
      await task;
    } catch (err) {
      console.error('[settings] write failed for', id, err);
      if (bindingVersions.get(id) === version) {
        let canonical = bindingConfirmed.has(id)
          ? bindingConfirmed.get(id)
          : prev;
        try {
          canonical = await binding.get();
          if (bindingVersions.get(id) === version)
            bindingConfirmed.set(id, canonical);
        } catch {
          /* Use the last confirmed value. */
        }
        if (bindingVersions.get(id) === version) {
          settings.values[id] = canonical;
          binding.apply?.(canonical);
        }
      }
      throw err;
    } finally {
      const remaining = (bindingPending.get(id) ?? 1) - 1;
      if (remaining) bindingPending.set(id, remaining);
      else bindingPending.delete(id);
      updatePending(id);
      if (bindingQueues.get(id) === tail) bindingQueues.delete(id);
    }
    return;
  }
  if (isTauri()) {
    await writeNativeSetting(id, value);
    return;
  }
  settings.values[id] = value;
  browserEdit(id);
}

export function resetSettingValue(id: string): Promise<void> {
  const undo = writeObserver?.(id);
  return acceptedWrites.track(
    persistResetSettingValue(id).catch((err) => {
      undo?.();
      throw err;
    })
  );
}

async function persistResetSettingValue(id: string): Promise<void> {
  if (!isTauri()) assertVaultNotUnavailable(`resetting ${id}`);
  const def = settingDef(id);
  if (!def && !/^(hotkey|sync\.lostFolder)\./.test(id)) return;
  if (externalStore?.owns(id)) {
    await externalStore.clear(id);
    return;
  }
  if (def && ('default' in def || def.defaultByPlatform)) {
    await setSettingValue(id, defaultForSetting(def));
    return;
  }
  if (isTauri()) {
    await writeNativeSetting(id, null, true);
    return;
  }
  delete settings.values[id];
  browserEdit(id);
}

/** Save ids a migration rewrote in memory, unless another tab has since. */
export function saveMigratedSettings(ids: string[]): void {
  if (isTauri() || ids.length === 0) return;
  for (const id of ids) browserMigrated.add(id);
  persist();
}

let persistTimer: ReturnType<typeof setTimeout> | null = null;
function persist() {
  if (persistTimer) clearTimeout(persistTimer);
  persistTimer = setTimeout(() => {
    persistNow();
  }, 150);
}
if (!isTauri())
  onAppSuspend(() => {
    if (persistTimer) persistNow();
  });

/**
 * Until the first vault saves its own bucket it reads its vault settings from
 * the device key (see `loadRaw`), which another vault's save would rewrite
 * without them.
 */
function keepFirstVaultSettings() {
  if (
    activeSettingsVaultId === DEFAULT_VAULT_ID ||
    readAppStorage(vaultStorageKey(DEFAULT_VAULT_ID)) !== null ||
    !browserVaultListed(DEFAULT_VAULT_ID)
  )
    return;
  const legacy = readStorage(DEVICE_STORAGE_KEY);
  if (!legacy) return;
  const own = Object.fromEntries(
    Object.entries(legacy).filter(([id]) => {
      const def = settingDef(id);
      // A plugin setting may have no definition here, as when the plugin is off.
      return def
        ? def.scope === 'V'
        : scopeForId(id) === 'V' || id.startsWith('plugins.');
    })
  );
  writeAppStorage(vaultStorageKey(DEFAULT_VAULT_ID), JSON.stringify(own));
}

function persistNow() {
  // Preserve migration inputs. Native documents own persistence; a browser
  // snapshot from another window must never become a whole-document save.
  if (isTauri()) return;
  if (typeof localStorage === 'undefined') return;
  if (persistTimer) {
    clearTimeout(persistTimer);
    persistTimer = null;
  }
  // Each save starts from what is stored, and other tabs save while this one
  // waits for its vault. The access listener above saves once it is open.
  if (!canWriteStorage()) {
    requireVaultAccess('saving settings').catch(() => {});
    return;
  }
  try {
    const saved = readStorage(vaultStorageKey(activeSettingsVaultId)) ?? {};
    // Binding-backed values are not stored: their source is canonical. A
    // setting whose definition is gone, such as a disabled plugin's, stays in
    // the vault it was saved to.
    const inDevice = (id: string) =>
      !(id in SETTING_BINDINGS) &&
      scopeForId(id) === 'D' &&
      (Boolean(settingDef(id)) || !(id in saved));
    // Other tabs save the device bucket too, so only this tab's edits go over
    // what is stored. One tab owns a vault, so its bucket is saved whole.
    const device: Record<string, unknown> = {};
    for (const [id, value] of Object.entries(
      readStorage(DEVICE_STORAGE_KEY) ?? {}
    ))
      if (inDevice(id)) device[id] = value;
    applyUnsaved(device, settings.values, inDevice);
    const vault: Record<string, unknown> = {};
    for (const [id, value] of Object.entries(settings.values))
      if (!(id in SETTING_BINDINGS) && !inDevice(id)) vault[id] = value;
    keepFirstVaultSettings();
    archiveBrowserAppearance(activeSettingsVaultId);
    writeAppStorage(DEVICE_STORAGE_KEY, JSON.stringify(device));
    writeAppStorage(
      vaultStorageKey(activeSettingsVaultId),
      JSON.stringify(vault)
    );
    browserEdited.clear();
    browserMigrated.clear();
  } catch (err) {
    console.warn('[settings] save failed', err);
  }
}

/** True if the current value differs from the schema default. */
export function isModified(id: string): boolean {
  const def = settingDef(id);
  if (!def) return false;
  return getSettingValue(id) !== defaultForSetting(def);
}

/** True while a binding write for this id is in flight. */
export function isPending(id: string): boolean {
  return settings.pending.has(id);
}

/** False for a native-only entry in a plain browser tab, and the reverse. */
function matchesApp(entry: {
  nativeOnly?: boolean;
  browserOnly?: boolean;
}): boolean {
  return entry.nativeOnly ? isTauri() : entry.browserOnly ? !isTauri() : true;
}

/** Resolve showIf against the live store. Recursive showIf isn't supported. */
export function isVisible(setting: Setting): boolean {
  if (!matchesPlatformFilter(setting.platforms)) return false;
  if (!matchesApp(setting)) return false;
  const cond = setting.showIf;
  if (!cond) return true;
  const v = getSettingValue(cond.id);
  if ('equals' in cond && cond.equals !== undefined) return v === cond.equals;
  if ('notEquals' in cond && cond.notEquals !== undefined)
    return v !== cond.notEquals;
  if ('in' in cond && Array.isArray(cond.in)) return cond.in.includes(v);
  return true;
}

/** True if the section's `platforms` and `nativeOnly` both allow it here. */
export function isSectionVisible(section: Section): boolean {
  return matchesPlatformFilter(section.platforms) && matchesApp(section);
}

/** True if the category's `platforms` and `nativeOnly` both allow it here. */
export function isCategoryVisible(category: Category): boolean {
  return matchesPlatformFilter(category.platforms) && matchesApp(category);
}

/** Open/close state for the dialog itself. */
export const settingsDialog = $state<{
  open: boolean;
  /** A category id to jump to on open (deep-link), consumed by the dialog. */
  requestedCategory: string | null;
  /** With the Plugins category, the plugin whose settings to show. */
  requestedPlugin: string | null;
}>({ open: false, requestedCategory: null, requestedPlugin: null });
export function openSettings(category?: string, pluginId?: string) {
  void refreshNativeSettings().catch((err) =>
    console.warn('[settings] document refresh failed', err)
  );
  // Refresh binding-backed values so the panel reflects any out-of-band
  // changes (autostart toggled from the OS, theme switched in another
  // window, …). Fire-and-forget — the cache update is reactive.
  void hydrateSettings('all');
  settingsDialog.requestedCategory = category ?? null;
  settingsDialog.requestedPlugin = pluginId ?? null;
  settingsDialog.open = true;
}
export function closeSettings() {
  settingsDialog.open = false;
}
