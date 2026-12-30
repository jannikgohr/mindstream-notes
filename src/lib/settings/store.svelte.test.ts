import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  ALL_SETTINGS,
  BY_ID,
  closeSettings,
  defaultForSetting,
  flushSettingsWrites,
  getSettingValue,
  hasSettingValue,
  hydrateSettings,
  isCategoryVisible,
  isModified,
  isSectionVisible,
  isVisible,
  openSettings,
  parseStoredSettings,
  registerDynamicSettingResolver,
  registerExternalSettingStore,
  resetSettingValue,
  setSettingValue,
  setSettingsVaultId,
  settings,
  settingsDialog
} from './store.svelte';
import schema from './schema.json';
import type { Setting, SettingsSchema } from './types';

const setting = (over: Partial<Setting> = {}): Setting =>
  ({
    id: 'test.setting',
    scope: 'V',
    type: 'toggle',
    default: false,
    ...over
  }) as Setting;

beforeEach(async () => {
  registerDynamicSettingResolver(null);
  registerExternalSettingStore(null);
  // Pin a desktop UA so platform-filtered visibility is deterministic
  // (the default happy-dom UA is unrecognised → "show everything").
  Object.defineProperty(window.navigator, 'userAgent', {
    value: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36',
    configurable: true
  });
  for (const key of Object.keys(settings.values)) delete settings.values[key];
  localStorage.clear();
  // Switching vaults re-hydrates bindings asynchronously. Left running, those
  // writes land in whichever test comes next (with the UA pinned above, not
  // the one that test sets), so let them finish before clearing.
  await setSettingsVaultId('default');
  for (const key of Object.keys(settings.values)) delete settings.values[key];
  settings.pending.clear();
});

describe('browser device appearance migration', () => {
  it('seeds only the selected vault and keeps editor typography separate', async () => {
    localStorage.removeItem('mindstream:appearance-migration:v1');
    const source = JSON.stringify({
      'appearance.accent': '#123456',
      'appearance.uiFontSize': 14,
      'appearance.editorFontSize': 20
    });
    localStorage.setItem('notes-app:settings:v1:vault:work', source);
    await setSettingsVaultId('work');
    // The browser's scoped key format is kept in sync with native migration inputs.
    // The retired accent setting is dropped rather than carried along.
    expect(settings.values).not.toHaveProperty('appearance.accent');
    expect(getSettingValue('appearance.editorFontSize')).toBe(20);
    await setSettingsVaultId('other');
    expect(getSettingValue('appearance.uiFontSize')).toBe(14);
    expect(getSettingValue('appearance.editorFontSize')).toBe(16);
    expect(localStorage.getItem('mindstream:appearance-source:v1:work')).toBe(
      source
    );
  });
});

describe('external setting storage', () => {
  it('delegates plugin writes and resets to the registered store', async () => {
    const values = new Map<string, unknown>();
    const write = vi.fn(async (id: string, value: unknown) => {
      values.set(id, value);
    });
    const clear = vi.fn(async (id: string) => {
      values.delete(id);
    });
    registerDynamicSettingResolver((id) =>
      id === 'plugins.com.example.theme.mode'
        ? setting({ id, default: 'system', type: 'select' })
        : undefined
    );
    registerExternalSettingStore({
      owns: (id) => id.startsWith('plugins.'),
      read: (id) => values.get(id),
      has: (id) => values.has(id),
      write,
      clear
    });

    const id = 'plugins.com.example.theme.mode';
    expect(getSettingValue(id)).toBe('system');
    await setSettingValue(id, 'dark');
    expect(write).toHaveBeenCalledWith(id, 'dark');
    expect(getSettingValue(id)).toBe('dark');

    await resetSettingValue(id);
    expect(clear).toHaveBeenCalledWith(id);
    expect(getSettingValue(id)).toBe('system');
  });
});

describe('schema flattening', () => {
  it('flattens all settings and indexes them by id', () => {
    expect(ALL_SETTINGS.length).toBeGreaterThan(0);
    for (const s of ALL_SETTINGS) {
      expect(BY_ID[s.id]).toBe(s);
    }
  });

  it('uses only vault and device scopes', () => {
    for (const s of ALL_SETTINGS) {
      expect(['V', 'D']).toContain(s.scope);
    }
  });

  it('keeps account settings vault-scoped', () => {
    expect(BY_ID['account.serverType'].scope).toBe('V');
    expect(BY_ID['account.signInForm'].scope).toBe('V');
    expect(BY_ID['account.syncEnabled'].scope).toBe('V');
    expect(BY_ID['account.syncInterval'].scope).toBe('V');
  });

  it('keeps right-sidebar visibility per device and enabled by default', () => {
    for (const id of [
      'appearance.sidebar.metadata',
      'appearance.sidebar.history',
      'appearance.sidebar.links'
    ]) {
      expect(BY_ID[id].scope).toBe('D');
      expect(BY_ID[id].default).toBe(true);
    }
  });
});

describe('getSettingValue / hasSettingValue', () => {
  it('returns the cached value when present', () => {
    settings.values['x'] = 42;
    expect(getSettingValue('x')).toBe(42);
    expect(hasSettingValue('x')).toBe(true);
  });

  it('falls back to the schema default when uncached', () => {
    const first = ALL_SETTINGS.find((s) => 'default' in s)!;
    expect(getSettingValue(first.id)).toEqual(first.default);
    expect(hasSettingValue(first.id)).toBe(false);
  });

  it('uses platform-specific defaults when the current platform matches', () => {
    Object.defineProperty(window.navigator, 'userAgent', {
      value: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)',
      configurable: true
    });

    expect(getSettingValue('appearance.customWindowDecorations')).toBe(false);
    expect(hasSettingValue('appearance.customWindowDecorations')).toBe(false);
  });

  it('falls back to the base default when no platform-specific default matches', () => {
    expect(getSettingValue('appearance.customWindowDecorations')).toBe(true);
  });

  it('supports grouped desktop platform defaults', () => {
    expect(
      defaultForSetting(
        setting({
          default: 'fallback',
          defaultByPlatform: { desktop: 'desktop-default' }
        })
      )
    ).toBe('desktop-default');
  });

  it('supports grouped mobile platform defaults', () => {
    Object.defineProperty(window.navigator, 'userAgent', {
      value: 'Mozilla/5.0 (Linux; Android 16; Pixel)',
      configurable: true
    });

    expect(
      defaultForSetting(
        setting({
          default: 'fallback',
          defaultByPlatform: { mobile: 'mobile-default' }
        })
      )
    ).toBe('mobile-default');
  });

  it('ignores platform defaults when the current platform is unknown', () => {
    Object.defineProperty(window.navigator, 'userAgent', {
      value: 'UnknownOS/1.0',
      configurable: true
    });

    expect(
      defaultForSetting(
        setting({
          default: 'fallback',
          defaultByPlatform: { desktop: 'desktop-default' }
        })
      )
    ).toBe('fallback');
  });
});

describe('setSettingValue / resetSettingValue', () => {
  it('writes a non-binding value into the cache', async () => {
    await setSettingValue('custom.key', 'hello');
    expect(getSettingValue('custom.key')).toBe('hello');
  });

  it('resets a known setting back to its default', async () => {
    const def = ALL_SETTINGS.find((s) => 'default' in s)!;
    await setSettingValue(def.id, 'changed');
    await resetSettingValue(def.id);
    expect(getSettingValue(def.id)).toEqual(def.default);
  });

  it('resets platform-defaulted settings back to the current platform default', async () => {
    Object.defineProperty(window.navigator, 'userAgent', {
      value: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)',
      configurable: true
    });

    // This assertion is about resetSettingValue's platform-default logic, not
    // the binding write path. setSettingValue() re-reads the off-Tauri binding,
    // which canonicalizes macOS back to false immediately.
    settings.values['appearance.customWindowDecorations'] = true;
    expect(getSettingValue('appearance.customWindowDecorations')).toBe(true);

    await resetSettingValue('appearance.customWindowDecorations');
    expect(getSettingValue('appearance.customWindowDecorations')).toBe(false);
  });

  it('saves a pending browser change when the page goes away', async () => {
    await setSettingValue('account.serverType', 'managed');
    const saved = () =>
      JSON.parse(
        localStorage.getItem('notes-app:settings:v1:vault:default') ?? '{}'
      );
    expect(saved()).not.toHaveProperty('account.serverType');

    window.dispatchEvent(new Event('pagehide'));

    expect(saved()['account.serverType']).toBe('managed');
  });

  it('keeps vault-scoped account settings separate per vault', async () => {
    await setSettingValue('account.serverType', 'self-hosted');
    await setSettingValue('account.serverUrl', 'https://one.example');

    setSettingsVaultId('work');
    expect(getSettingValue('account.serverType')).toBe('local-only');
    expect(getSettingValue('account.serverUrl')).toBeUndefined();

    await setSettingValue('account.serverType', 'managed');

    setSettingsVaultId('default');
    expect(getSettingValue('account.serverType')).toBe('self-hosted');
    expect(getSettingValue('account.serverUrl')).toBe('https://one.example');

    setSettingsVaultId('work');
    expect(getSettingValue('account.serverType')).toBe('managed');
    expect(getSettingValue('account.serverUrl')).toBeUndefined();
  });

  it("keeps each vault's open folders to itself", async () => {
    await setSettingValue('ui.expandedFolders', ['coll_default']);

    setSettingsVaultId('work');
    expect(getSettingValue('ui.expandedFolders')).toBeUndefined();
    await setSettingValue('ui.expandedFolders', ['coll_work']);

    setSettingsVaultId('default');
    expect(getSettingValue('ui.expandedFolders')).toEqual(['coll_default']);
  });

  it("keeps the first vault's settings from before vaults when another vault saves", async () => {
    // An origin from before vaults keeps them in the device key only.
    const deviceOption = 'plugins.com.example.templates.open-on-create';
    registerDynamicSettingResolver((id) =>
      id === deviceOption
        ? setting({ id, scope: 'D', default: false })
        : undefined
    );
    setSettingsVaultId('work');
    localStorage.removeItem('notes-app:settings:v1:vault:default');
    localStorage.setItem(
      'notes-app:settings:v1',
      JSON.stringify({
        'account.serverType': 'self-hosted',
        'hotkey.newNote': 'Ctrl+M',
        [deviceOption]: false
      })
    );
    await setSettingValue('appearance.reduceMotion', 'on');
    // A shortcut is the device's, so a later change reaches every vault.
    await setSettingValue('hotkey.newNote', 'Ctrl+J');
    await setSettingValue(deviceOption, true);
    await setSettingValue('appearance.reduceMotion', 'off');

    setSettingsVaultId('default');
    expect(getSettingValue('account.serverType')).toBe('self-hosted');
    expect(getSettingValue('appearance.reduceMotion')).toBe('off');
    expect(settings.values['hotkey.newNote']).toBe('Ctrl+J');
    expect(getSettingValue(deviceOption)).toBe(true);
  });

  it("keeps a disabled plugin's settings in its own vault", async () => {
    const id = 'plugins.com.example.templates.source-folder';
    registerDynamicSettingResolver((candidate) =>
      candidate === id ? setting({ id, type: 'text', default: '' }) : undefined
    );
    setSettingsVaultId('work');
    await setSettingValue(id, 'f-work');
    // Saved while the plugin is on, then the plugin is turned off.
    setSettingsVaultId('default');
    setSettingsVaultId('work');
    registerDynamicSettingResolver(null);
    await setSettingValue('appearance.reduceMotion', 'on');

    setSettingsVaultId('default');
    expect(hasSettingValue(id)).toBe(false);
    setSettingsVaultId('work');
    expect(getSettingValue(id)).toBe('f-work');
  });

  it('keeps device-scoped settings shared across vaults', async () => {
    await setSettingValue('appearance.reduceMotion', 'on');

    setSettingsVaultId('work');
    expect(getSettingValue('appearance.reduceMotion')).toBe('on');

    await setSettingValue('custom.deviceKey', 'shared');
    setSettingsVaultId('default');
    expect(getSettingValue('custom.deviceKey')).toBe('shared');
  });
});

describe('persisted settings parsing', () => {
  it('accepts only object records from localStorage JSON', () => {
    expect(parseStoredSettings('{"appearance.uiFontSize":14}')).toEqual({
      'appearance.uiFontSize': 14
    });
    expect(parseStoredSettings('[]')).toBeNull();
    expect(parseStoredSettings('"appearance.uiFontSize"')).toBeNull();
    expect(parseStoredSettings('false')).toBeNull();
    expect(parseStoredSettings('null')).toBeNull();
  });

  it('ignores non-record vault storage when loading a vault', async () => {
    setSettingsVaultId('work');
    localStorage.setItem('notes-app:settings:v1:vault:default', '[]');

    setSettingsVaultId('default');

    expect(hasSettingValue('account.serverType')).toBe(false);
    expect(getSettingValue('account.serverType')).toBe('local-only');
  });

  it('loads a vault-scoped value whose scope is not yet resolvable', () => {
    // A plugin's vault-scoped setting (e.g. the Templates folder/tag) is read
    // from the vault bucket at startup before the plugin registers — so no
    // definition exists and `scopeForId` can't classify it. It must still load:
    // the bucket a value lives in IS its scope. Switching *to* default persists
    // the outgoing 'work' vault, not 'default', so the injected value survives.
    setSettingsVaultId('work');
    localStorage.setItem(
      'notes-app:settings:v1:vault:default',
      JSON.stringify({
        'plugins.com.example.templates.source-folder': 'f-123'
      })
    );

    setSettingsVaultId('default');

    expect(getSettingValue('plugins.com.example.templates.source-folder')).toBe(
      'f-123'
    );
  });
});

describe('isModified', () => {
  it('is false at the default and true once changed', () => {
    const def = ALL_SETTINGS.find(
      (s) => 'default' in s && typeof s.default !== 'object'
    )!;
    expect(isModified(def.id)).toBe(false);
    settings.values[def.id] = `${def.default}-changed`;
    expect(isModified(def.id)).toBe(true);
  });

  it('is false for an unknown id', () => {
    expect(isModified('nope.nope')).toBe(false);
  });

  it('compares against platform-specific defaults', () => {
    Object.defineProperty(window.navigator, 'userAgent', {
      value: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)',
      configurable: true
    });

    expect(isModified('appearance.customWindowDecorations')).toBe(false);
    settings.values['appearance.customWindowDecorations'] = true;
    expect(isModified('appearance.customWindowDecorations')).toBe(true);
  });
});

describe('isVisible', () => {
  it('is true with no showIf and no platform filter', () => {
    expect(isVisible(setting())).toBe(true);
  });

  it('honours an equals condition', () => {
    settings.values['dep'] = 'on';
    expect(isVisible(setting({ showIf: { id: 'dep', equals: 'on' } }))).toBe(
      true
    );
    expect(isVisible(setting({ showIf: { id: 'dep', equals: 'off' } }))).toBe(
      false
    );
  });

  it('honours a notEquals condition', () => {
    settings.values['dep'] = 'on';
    expect(
      isVisible(setting({ showIf: { id: 'dep', notEquals: 'off' } }))
    ).toBe(true);
    expect(isVisible(setting({ showIf: { id: 'dep', notEquals: 'on' } }))).toBe(
      false
    );
  });

  it('honours an in condition', () => {
    settings.values['dep'] = 'b';
    expect(isVisible(setting({ showIf: { id: 'dep', in: ['a', 'b'] } }))).toBe(
      true
    );
    expect(isVisible(setting({ showIf: { id: 'dep', in: ['a', 'c'] } }))).toBe(
      false
    );
  });

  it('hides settings filtered out by platform', () => {
    // The test UA is desktop, so a mobile-only setting is hidden.
    expect(isVisible(setting({ platforms: ['mobile'] }))).toBe(false);
  });
});

describe('section / category visibility', () => {
  it('matches by platform filter', () => {
    expect(isSectionVisible({ id: 's', settings: [] })).toBe(true);
    expect(isCategoryVisible({ id: 'c', sections: [] })).toBe(true);
    expect(
      isSectionVisible({ id: 's', platforms: ['mobile'], settings: [] })
    ).toBe(false);
  });
});

describe('native-only entries', () => {
  const sections = (schema as unknown as SettingsSchema).categories.flatMap(
    (category) => category.sections
  );
  const schemaSetting = (id: string) =>
    sections
      .flatMap((section) => section.settings)
      .find((candidate) => candidate.id === id);
  const inApp = (check: () => void) => {
    const host = window as unknown as Record<string, unknown>;
    host.__TAURI_INTERNALS__ = {};
    try {
      check();
    } finally {
      delete host.__TAURI_INTERNALS__;
    }
  };

  it('hides them in a browser and shows them in the app', () => {
    const native = { id: 'n', nativeOnly: true };
    const entries = [
      () => isVisible(setting({ nativeOnly: true })),
      () => isSectionVisible({ ...native, settings: [] }),
      () => isCategoryVisible({ ...native, sections: [] })
    ];
    for (const visible of entries) expect(visible()).toBe(false);
    inApp(() => {
      for (const visible of entries) expect(visible()).toBe(true);
    });
  });

  it('shows browser-only entries only in a browser', () => {
    const section = { id: 'b', browserOnly: true, settings: [] };
    const line = setting({ browserOnly: true });
    expect(isSectionVisible(section)).toBe(true);
    expect(isVisible(line)).toBe(true);
    inApp(() => {
      expect(isSectionVisible(section)).toBe(false);
      expect(isVisible(line)).toBe(false);
    });
  });

  it('still applies the platform filter in the app', () => {
    inApp(() => {
      expect(
        isVisible(setting({ nativeOnly: true, platforms: ['mobile'] }))
      ).toBe(false);
    });
  });

  it.each([true, false])(
    'shows the update scan on a phone only if it runs there: %s',
    (available) => {
      Object.defineProperty(window.navigator, 'userAgent', {
        value: 'Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36',
        configurable: true
      });
      settings.values['about.updateScanAvailable'] = available;
      inApp(() => {
        expect(isVisible(schemaSetting('about.scanForUpdates')!)).toBe(
          available
        );
      });
    }
  );

  // The agreed list. Dropping a flag here puts a control back in the browser
  // that can do nothing there.
  it.each([
    'general.vaultOpening',
    'general.startOnLogin',
    'general.closeToTray',
    'general.startInTray',
    'general.trayIcon',
    'appearance.customWindowDecorations',
    'hotkeys.globalShortcuts',
    'about.scanForUpdates',
    'about.checkUpdates'
  ])('keeps %s out of a browser', (id) => {
    const found = schemaSetting(id);
    expect(found).toBeDefined();
    expect(isVisible(found!)).toBe(false);
  });

  it('keeps the data folder section out of a browser', () => {
    const found = sections.find((section) => section.id === 'data.database');
    expect(found).toBeDefined();
    expect(isSectionVisible(found!)).toBe(false);
  });

  it('leaves desktop preferences that work in a browser alone', () => {
    expect(schemaSetting('editor.desktopToolbar')?.nativeOnly).toBeUndefined();
  });
});

describe('dialog open/close', () => {
  it('toggles the dialog open state', () => {
    closeSettings();
    expect(settingsDialog.open).toBe(false);
    openSettings();
    expect(settingsDialog.open).toBe(true);
    closeSettings();
    expect(settingsDialog.open).toBe(false);
  });
});

describe('vault access', () => {
  const id = 'appearance.theme';
  const vaultKey = 'notes-app:settings:v1:vault:default';
  const deviceKey = 'notes-app:settings:v1';

  it('refuses a change in a tab that could not open its vault, and keeps the old value', async () => {
    const access = await import('$lib/storage/vault-access.svelte');
    access.markVaultUnavailable('The database is open in another tab.');
    const before = getSettingValue(id);
    await expect(setSettingValue(id, 'dark')).rejects.toMatchObject({
      code: 'vaultNotReady'
    });
    await expect(resetSettingValue(id)).rejects.toMatchObject({
      code: 'vaultNotReady'
    });
    expect(getSettingValue(id)).toBe(before);
  });

  it('reads settings again when the tab gets its vault after all', async () => {
    const access = await import('$lib/storage/vault-access.svelte');
    settings.values[id] = 'stale';
    access.markVaultUnavailable('busy');
    // The tab that owned the vault saved a newer value meanwhile.
    const scope = BY_ID[id]?.scope === 'V' ? vaultKey : deviceKey;
    localStorage.setItem(scope, JSON.stringify({ [id]: 'owner' }));
    access.markVaultReady();
    expect(getSettingValue(id)).toBe('owner');
  });

  it('reads settings again after the vault reconnects', async () => {
    const access = await import('$lib/storage/vault-access.svelte');
    access.markVaultReady();
    settings.values[id] = 'stale';
    access.markVaultLost();
    // Another tab took the vault while this one's worker was gone.
    const scope = BY_ID[id]?.scope === 'V' ? vaultKey : deviceKey;
    localStorage.setItem(scope, JSON.stringify({ [id]: 'owner' }));
    access.markVaultReady();
    expect(getSettingValue(id)).toBe('owner');
  });

  it('keeps settings in memory when the vault opens the first time', async () => {
    const access = await import('$lib/storage/vault-access.svelte');
    access.resetVaultAccessForTests('pending');
    settings.values[id] = 'in memory';
    access.markVaultReady();
    expect(getSettingValue(id)).toBe('in memory');
  });
});

describe('other browser tabs', () => {
  const deviceKey = 'notes-app:settings:v1';
  const otherTabSaves = (key: string, value: string) => {
    localStorage.setItem(key, value);
    window.dispatchEvent(
      new StorageEvent('storage', {
        key,
        newValue: value,
        storageArea: localStorage
      })
    );
  };
  const stored = () => JSON.parse(localStorage.getItem(deviceKey) ?? '{}');

  beforeEach(async () => {
    const access = await import('$lib/storage/vault-access.svelte');
    const storage = await import('$lib/storage/app-storage');
    access.resetVaultAccessForTests('ready');
    storage.resetAppStorageForTests();
  });

  it('keeps an edit that is not saved yet when another tab saves', async () => {
    await setSettingValue('appearance.reduceMotion', 'on');
    otherTabSaves(
      deviceKey,
      JSON.stringify({
        'appearance.reduceMotion': 'off',
        'hotkey.newNote': 'Ctrl+M'
      })
    );
    expect(getSettingValue('appearance.reduceMotion')).toBe('on');
    expect(getSettingValue('hotkey.newNote')).toBe('Ctrl+M');

    await flushSettingsWrites();
    expect(stored()).toEqual({
      'appearance.reduceMotion': 'on',
      'hotkey.newNote': 'Ctrl+M'
    });
  });

  it('saves only its own edits over what another tab saved', async () => {
    await setSettingValue('appearance.reduceMotion', 'on');
    // Saved after this tab read the device bucket, with no event yet.
    localStorage.setItem(deviceKey, JSON.stringify({ 'hotkey.newNote': 'X' }));

    await flushSettingsWrites();
    expect(stored()).toEqual({
      'appearance.reduceMotion': 'on',
      'hotkey.newNote': 'X'
    });
  });

  it('keeps what another tab saves while this tab first opens its vault', async () => {
    const access = await import('$lib/storage/vault-access.svelte');
    access.resetVaultAccessForTests('pending');
    await setSettingValue('appearance.reduceMotion', 'on');
    await flushSettingsWrites();
    localStorage.setItem(deviceKey, JSON.stringify({ 'hotkey.newNote': 'X' }));
    access.markVaultReady();

    expect(stored()).toEqual({
      'appearance.reduceMotion': 'on',
      'hotkey.newNote': 'X'
    });
  });

  it('opens the vault to save a change made before it was open', async () => {
    const access = await import('$lib/storage/vault-access.svelte');
    access.resetVaultAccessForTests('pending');
    const open = vi.fn(async () => access.markVaultReady());
    access.registerVaultAccessProbe(open);
    await setSettingValue('appearance.reduceMotion', 'on');
    await flushSettingsWrites();
    access.registerVaultAccessProbe(null);
    expect(open).toHaveBeenCalledOnce();
    expect(stored()).toEqual({ 'appearance.reduceMotion': 'on' });
  });

  it('keeps a migrated shortcut another tab has changed since', async () => {
    const { saveMigratedSettings } = await import('./store.svelte');
    // Both tabs move the old Undo shortcut over in memory.
    localStorage.setItem(
      deviceKey,
      JSON.stringify({ 'hotkey.old': 'A', 'hotkey.kept': 'B' })
    );
    settings.values['hotkey.new'] = 'A';
    settings.values['hotkey.kept'] = 'B';
    delete settings.values['hotkey.old'];
    saveMigratedSettings(['hotkey.new', 'hotkey.old']);
    // The other one saves first, with a new shortcut.
    otherTabSaves(
      deviceKey,
      JSON.stringify({ 'hotkey.new': 'C', 'hotkey.kept': 'B' })
    );
    await flushSettingsWrites();
    expect(stored()).toEqual({ 'hotkey.new': 'C', 'hotkey.kept': 'B' });
    expect(getSettingValue('hotkey.new')).toBe('C');
  });

  it('does not bring back a migrated shortcut another tab has reset', async () => {
    const { saveMigratedSettings } = await import('./store.svelte');
    localStorage.setItem(deviceKey, JSON.stringify({ 'hotkey.old': 'A' }));
    settings.values['hotkey.new'] = 'A';
    saveMigratedSettings(['hotkey.new', 'hotkey.old']);
    // The other tab moved the shortcut over as well, then reset it.
    otherTabSaves(deviceKey, '{}');
    await flushSettingsWrites();
    expect(stored()).toEqual({});
  });

  it("keeps what the vault's owner saves while this tab waits for it", async () => {
    const access = await import('$lib/storage/vault-access.svelte');
    access.resetVaultAccessForTests('pending');
    const vaultKey = 'notes-app:settings:v1:vault:default';
    await setSettingValue('appearance.reduceMotion', 'on');
    otherTabSaves(vaultKey, JSON.stringify({ 'editor.spellcheck': 'theirs' }));
    access.markVaultReady();
    expect(JSON.parse(localStorage.getItem(vaultKey) ?? '{}')).toEqual({
      'editor.spellcheck': 'theirs'
    });
    expect(stored()).toEqual({ 'appearance.reduceMotion': 'on' });
  });

  it('saves a migrated shortcut no other tab has saved', async () => {
    const { saveMigratedSettings } = await import('./store.svelte');
    localStorage.setItem(deviceKey, JSON.stringify({ 'hotkey.old': 'A' }));
    settings.values['hotkey.new'] = 'A';
    saveMigratedSettings(['hotkey.new', 'hotkey.old']);
    await flushSettingsWrites();
    expect(stored()).toEqual({ 'hotkey.new': 'A' });
  });

  it("follows another tab's language", async () => {
    const { i18n } = await import('./i18n.svelte');
    const { SETTING_BINDINGS } = await import('./registry.svelte');
    const read = vi.spyOn(SETTING_BINDINGS['language.code'], 'get');
    otherTabSaves('notes-app:language', 'de');
    // The store's continuation after this read runs before the test's.
    await read.mock.results[0].value;
    read.mockRestore();
    expect(i18n.language).toBe('de');
    expect(getSettingValue('language.code')).toBe('de');
  });

  it('does not replay a mode edit that was saved at once', async () => {
    const access = await import('$lib/storage/vault-access.svelte');
    access.markVaultLost();
    // mode-watcher writes its key itself, past the storage gate.
    await setSettingValue('appearance.mode', 'dark');
    const { SETTING_BINDINGS } = await import('./registry.svelte');
    const read = vi.spyOn(SETTING_BINDINGS['appearance.mode'], 'get');
    otherTabSaves('mode-watcher-mode', 'light');
    await read.mock.results[0].value;
    read.mockRestore();
    access.markVaultReady();
    expect(localStorage.getItem('mode-watcher-mode')).toBe('light');
    expect(getSettingValue('appearance.mode')).toBe('light');
  });

  it('keeps a language edit that is not saved yet when Settings opens', async () => {
    const access = await import('$lib/storage/vault-access.svelte');
    access.markVaultLost();
    await setSettingValue('language.code', 'de');
    access.markVaultUnavailable('busy');
    localStorage.setItem('notes-app:language', 'en');
    await hydrateSettings('all');
    access.markVaultReady();
    expect(getSettingValue('language.code')).toBe('de');
    expect(localStorage.getItem('notes-app:language')).toBe('de');
  });

  it('keeps a language edit that is not saved yet when another tab changes it', async () => {
    const access = await import('$lib/storage/vault-access.svelte');
    access.markVaultLost();
    await setSettingValue('language.code', 'de');
    // The reconnect fails, which drops the held write.
    access.markVaultUnavailable('busy');
    const { SETTING_BINDINGS } = await import('./registry.svelte');
    const read = vi.spyOn(SETTING_BINDINGS['language.code'], 'get');
    otherTabSaves('notes-app:language', 'en');
    await read.mock.results[0]?.value;
    read.mockRestore();
    access.markVaultReady();
    expect(getSettingValue('language.code')).toBe('de');
    expect(localStorage.getItem('notes-app:language')).toBe('de');
  });

  it('keeps edits made while the vault reconnects', async () => {
    const access = await import('$lib/storage/vault-access.svelte');
    access.markVaultLost();
    await setSettingValue('appearance.reduceMotion', 'on');
    await setSettingValue('language.code', 'de');
    // The tab tries to save, but holds the writes until it has the vault.
    await flushSettingsWrites();
    // Another tab saved meanwhile.
    localStorage.setItem(deviceKey, JSON.stringify({ 'hotkey.newNote': 'X' }));
    access.markVaultReady();

    expect(getSettingValue('appearance.reduceMotion')).toBe('on');
    expect(getSettingValue('hotkey.newNote')).toBe('X');
    expect(stored()).toEqual({
      'appearance.reduceMotion': 'on',
      'hotkey.newNote': 'X'
    });
    expect(localStorage.getItem('notes-app:language')).toBe('de');
  });
});
