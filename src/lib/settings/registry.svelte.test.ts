import { existsSync } from 'node:fs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  CUSTOM_COMPONENT_LOADERS,
  INFO_VALUES,
  SETTING_ACTIONS,
  SETTING_BINDINGS,
  thirdPartyNoticesUrl
} from './registry.svelte';
import schema from './schema.json';
import {
  DesktopThemeMode,
  getCloseToTray,
  getCustomWindowDecorations,
  getDesktopLanguage,
  getDesktopThemeMode,
  getStartInTray,
  getStartOnLogin,
  getTrayIcon,
  setCloseToTray,
  setCustomWindowDecorations,
  setDesktopLanguage,
  setDesktopThemeMode,
  setStartInTray,
  setStartOnLogin,
  setTrayIcon,
  TrayIconStyle
} from '$lib/api/desktop-settings';
import { isTauri } from '$lib/api/core';

const dataAction = vi.hoisted(() => vi.fn());
const checkForUpdatesInteractively = vi.hoisted(() => vi.fn());
const installSource = vi.hoisted(() => vi.fn());

vi.mock('$lib/api/core', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api/core')>()),
  isTauri: vi.fn()
}));

vi.mock('$lib/api/desktop-settings', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api/desktop-settings')>()),
  getCustomWindowDecorations: vi.fn(),
  setCustomWindowDecorations: vi.fn(),
  getCloseToTray: vi.fn(),
  setCloseToTray: vi.fn(),
  getStartInTray: vi.fn(),
  getStartOnLogin: vi.fn(),
  setStartInTray: vi.fn(),
  setStartOnLogin: vi.fn(),
  getTrayIcon: vi.fn(),
  setTrayIcon: vi.fn(),
  getDesktopThemeMode: vi.fn(),
  setDesktopThemeMode: vi.fn(),
  getDesktopLanguage: vi.fn(),
  setDesktopLanguage: vi.fn()
}));
vi.mock('$lib/api/system', () => ({ installSource }));
vi.mock('./actions/data', () => ({
  DATA_ACTIONS: {
    'open-data-folder': dataAction,
    'open-log-folder': dataAction,
    'empty-trash': dataAction,
    'backup-now': dataAction,
    'restore-backup': dataAction,
    'export-vault': dataAction,
    'import-notes': dataAction
  }
}));
vi.mock('$lib/updater', () => ({ checkForUpdatesInteractively }));
// The custom panels are heavy Svelte components pulling live stores; stub them
// so the lazy loaders resolve to a placeholder without mounting anything.
vi.mock('./customs/SignInForm.svelte', () => ({
  default: { placeholder: 'sign-in' }
}));
vi.mock('./customs/HotkeysPanel.svelte', () => ({
  default: { placeholder: 'hotkeys' }
}));
vi.mock('./customs/AccountSecurity.svelte', () => ({
  default: { placeholder: 'account-security' }
}));

// Outside Tauri (the test environment), the desktop-only bindings take
// their no-op / false branches, so every get/set is safe to invoke.

const mockedIsTauri = vi.mocked(isTauri);
const mockedGetCustomWindowDecorations = vi.mocked(getCustomWindowDecorations);
const mockedSetCustomWindowDecorations = vi.mocked(setCustomWindowDecorations);

beforeEach(() => {
  localStorage.clear();
  mockedIsTauri.mockReset().mockReturnValue(false);
  mockedGetCustomWindowDecorations.mockReset().mockResolvedValue(true);
  mockedSetCustomWindowDecorations.mockReset().mockResolvedValue(undefined);
  Object.defineProperty(window.navigator, 'userAgent', {
    value: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36',
    configurable: true
  });
});
afterEach(() => localStorage.clear());

describe('SETTING_BINDINGS — desktop-gated entries are inert off-Tauri', () => {
  it('startOnLogin reports false and set is a no-op', async () => {
    expect(await SETTING_BINDINGS['general.startOnLogin'].get()).toBe(false);
    await expect(
      SETTING_BINDINGS['general.startOnLogin'].set(true)
    ).resolves.toBeUndefined();
  });

  it('closeToTray / startInTray report false off-Tauri', async () => {
    expect(await SETTING_BINDINGS['general.closeToTray'].get()).toBe(false);
    expect(await SETTING_BINDINGS['general.startInTray'].get()).toBe(false);
    await SETTING_BINDINGS['general.closeToTray'].set(true);
    await SETTING_BINDINGS['general.startInTray'].set(true);
  });

  it('trayIcon reports automatic off-Tauri and writes nothing', async () => {
    expect(await SETTING_BINDINGS['general.trayIcon'].get()).toBe('automatic');
    await SETTING_BINDINGS['general.trayIcon'].set('monochromeDark');
    expect(setTrayIcon).not.toHaveBeenCalled();
  });
});

describe('SETTING_BINDINGS — appearance', () => {
  it('mode defaults to system and round-trips through localStorage', async () => {
    expect(await SETTING_BINDINGS['appearance.mode'].get()).toBe('system');
    await SETTING_BINDINGS['appearance.mode'].set('dark');
    expect(localStorage.getItem('mode-watcher-mode')).toBe('dark');
  });

  it('applying the mode it already has writes nothing', () => {
    const apply = SETTING_BINDINGS['appearance.mode'].apply!;
    apply('dark');
    const write = vi.spyOn(localStorage, 'setItem');
    try {
      apply('dark');
      expect(write).not.toHaveBeenCalled();
    } finally {
      write.mockRestore();
    }
  });

  it('sortStrategy reads and writes app ui state', async () => {
    await SETTING_BINDINGS['appearance.sortStrategy'].set('alphabetical');
    expect(await SETTING_BINDINGS['appearance.sortStrategy'].get()).toBe(
      'alphabetical'
    );
  });

  it('sidebar width bindings coerce to numbers', async () => {
    await SETTING_BINDINGS['appearance.leftSidebarWidth'].set('320');
    expect(await SETTING_BINDINGS['appearance.leftSidebarWidth'].get()).toBe(
      320
    );
    await SETTING_BINDINGS['appearance.rightSidebarWidth'].set('280');
    expect(await SETTING_BINDINGS['appearance.rightSidebarWidth'].get()).toBe(
      280
    );
  });

  it('custom window decorations default to native chrome off-Tauri on macOS', async () => {
    Object.defineProperty(window.navigator, 'userAgent', {
      value: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)',
      configurable: true
    });

    expect(
      await SETTING_BINDINGS['appearance.customWindowDecorations'].get()
    ).toBe(false);
    await SETTING_BINDINGS['appearance.customWindowDecorations'].set(true);
    expect(mockedSetCustomWindowDecorations).not.toHaveBeenCalled();
  });

  it('custom window decorations default to custom chrome off-Tauri on other platforms', async () => {
    expect(
      await SETTING_BINDINGS['appearance.customWindowDecorations'].get()
    ).toBe(true);
  });

  it('custom window decorations round-trip through desktop settings in Tauri', async () => {
    mockedIsTauri.mockReturnValue(true);
    mockedGetCustomWindowDecorations.mockResolvedValue(false);

    expect(
      await SETTING_BINDINGS['appearance.customWindowDecorations'].get()
    ).toBe(false);

    await SETTING_BINDINGS['appearance.customWindowDecorations'].set(true);
    await SETTING_BINDINGS['appearance.customWindowDecorations'].set(false);

    expect(mockedSetCustomWindowDecorations).toHaveBeenNthCalledWith(1, true);
    expect(mockedSetCustomWindowDecorations).toHaveBeenNthCalledWith(2, false);
  });
});

describe('SETTING_BINDINGS — language', () => {
  it('reads without changing language, then applies an accepted value', async () => {
    const code = await SETTING_BINDINGS['language.code'].get();
    expect(code).toBe('en');
    expect(localStorage.getItem('notes-app:language')).toBeNull();
    SETTING_BINDINGS['language.code'].apply?.(code);
    expect(localStorage.getItem('notes-app:language')).toBe('en');
  });

  it('set stores the chosen code', async () => {
    await SETTING_BINDINGS['language.code'].set('de');
    expect(localStorage.getItem('notes-app:language')).toBe('de');
  });
});

describe('INFO_VALUES', () => {
  it('appVersion returns the package version', () => {
    expect(INFO_VALUES['about.appVersion']()).toMatch(/^\d+\.\d+\.\d+/);
  });
});

describe('SETTING_BINDINGS — appearance.mode validation', () => {
  it('rejects an unknown theme mode', async () => {
    await expect(
      SETTING_BINDINGS['appearance.mode'].set('neon')
    ).rejects.toThrow(/light, dark, or system/);
  });
});

describe('SETTING_BINDINGS — Tauri (desktop) branches', () => {
  const mockedIsTauri = vi.mocked(isTauri);
  beforeEach(() => {
    mockedIsTauri.mockReturnValue(true);
    vi.mocked(getCloseToTray).mockResolvedValue(true);
    vi.mocked(setCloseToTray).mockResolvedValue(undefined);
    vi.mocked(getStartInTray).mockResolvedValue(true);
    vi.mocked(setStartInTray).mockResolvedValue(undefined);
    vi.mocked(getTrayIcon).mockResolvedValue(TrayIconStyle.MonochromeLight);
    vi.mocked(setTrayIcon).mockResolvedValue(undefined);
    vi.mocked(getDesktopThemeMode).mockResolvedValue(DesktopThemeMode.Dark);
    vi.mocked(setDesktopThemeMode).mockResolvedValue(undefined);
    vi.mocked(getDesktopLanguage).mockResolvedValue('de');
    vi.mocked(setDesktopLanguage).mockResolvedValue(undefined);
    vi.mocked(getStartOnLogin).mockReset().mockResolvedValue(true);
    vi.mocked(setStartOnLogin).mockReset().mockResolvedValue(undefined);
  });

  it('startOnLogin reads and writes through the coordinator bridge', async () => {
    expect(await SETTING_BINDINGS['general.startOnLogin'].get()).toBe(true);
    await SETTING_BINDINGS['general.startOnLogin'].set(true);
    expect(setStartOnLogin).toHaveBeenCalledWith(true);
    await SETTING_BINDINGS['general.startOnLogin'].set(false);
    expect(setStartOnLogin).toHaveBeenCalledWith(false);
  });

  it('closeToTray / startInTray round-trip through desktop settings', async () => {
    expect(await SETTING_BINDINGS['general.closeToTray'].get()).toBe(true);
    await SETTING_BINDINGS['general.closeToTray'].set(true);
    expect(setCloseToTray).toHaveBeenCalledWith(true);
    expect(await SETTING_BINDINGS['general.startInTray'].get()).toBe(true);
    await SETTING_BINDINGS['general.startInTray'].set(true);
    expect(setStartInTray).toHaveBeenCalledWith(true);
    expect(setStartOnLogin).not.toHaveBeenCalled();
  });

  it('trayIcon round-trips through desktop settings and rejects unknown styles', async () => {
    expect(await SETTING_BINDINGS['general.trayIcon'].get()).toBe(
      'monochromeLight'
    );
    await SETTING_BINDINGS['general.trayIcon'].set('color');
    expect(setTrayIcon).toHaveBeenCalledWith('color');
    await expect(
      SETTING_BINDINGS['general.trayIcon'].set('rainbow')
    ).rejects.toThrow(/automatic, color/);
  });

  it('appearance.mode reads the desktop theme and persists a change', async () => {
    localStorage.setItem('mode-watcher-mode', 'light');
    expect(await SETTING_BINDINGS['appearance.mode'].get()).toBe('dark');
    expect(localStorage.getItem('mode-watcher-mode')).toBe('light');
    SETTING_BINDINGS['appearance.mode'].apply?.('dark');
    expect(localStorage.getItem('mode-watcher-mode')).toBe('dark');
    await SETTING_BINDINGS['appearance.mode'].set('light');
    expect(setDesktopThemeMode).toHaveBeenCalledWith('light');
  });

  it('language.code reads and writes the desktop language', async () => {
    localStorage.clear();
    const code = await SETTING_BINDINGS['language.code'].get();
    expect(code).toBe('de');
    await SETTING_BINDINGS['language.code'].set('en');
    expect(setDesktopLanguage).toHaveBeenCalledWith('en');
  });

  it('language hydration prefers device settings over a stale browser value', async () => {
    localStorage.setItem('notes-app:language', 'en');
    vi.mocked(setDesktopLanguage).mockClear();
    expect(await SETTING_BINDINGS['language.code'].get()).toBe('de');
    expect(setDesktopLanguage).not.toHaveBeenCalled();
    localStorage.clear();
  });
});

describe('SETTING_BINDINGS — about.updateScanAvailable', () => {
  const available = () => SETTING_BINDINGS['about.updateScanAvailable'].get();

  beforeEach(() => mockedIsTauri.mockReturnValue(true));

  it('is always on in the desktop app and off in a browser', async () => {
    expect(await available()).toBe(true);
    mockedIsTauri.mockReturnValue(false);
    expect(await available()).toBe(false);
  });

  it.each([
    ['sideload', true],
    ['google-play', false],
    ['unknown', false]
  ])('on a phone installed from %s is %s', async (source, expected) => {
    Object.defineProperty(window.navigator, 'userAgent', {
      value: 'Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36',
      configurable: true
    });
    installSource.mockResolvedValue(source);
    expect(await available()).toBe(expected);
  });
});

describe('SETTING_ACTIONS', () => {
  it('exposes a handler for every data + update action id', () => {
    for (const id of [
      'open-data-folder',
      'open-log-folder',
      'empty-trash',
      'backup-now',
      'restore-backup',
      'export-vault',
      'import-notes',
      'check-updates'
    ]) {
      expect(typeof SETTING_ACTIONS[id]).toBe('function');
    }
  });

  it('has a handler for every button the schema declares', () => {
    // SettingControl looks the actionId up in SETTING_ACTIONS and silently
    // does nothing on a miss, so a button added to schema.json without a
    // matching entry here renders fine and is dead on click. The list above is
    // maintained by hand and cannot catch that; reading the schema can.
    const actionIds = new Set<string>();
    const collect = (node: unknown) => {
      if (Array.isArray(node)) {
        node.forEach(collect);
      } else if (node && typeof node === 'object') {
        const record = node as Record<string, unknown>;
        if (typeof record.actionId === 'string') actionIds.add(record.actionId);
        Object.values(record).forEach(collect);
      }
    };
    collect(schema);

    expect(actionIds.size).toBeGreaterThan(0);
    for (const id of actionIds) {
      expect(typeof SETTING_ACTIONS[id], id).toBe('function');
    }
  });

  it('links the licence notices the build serves, or the release copy for a native app', () => {
    const served = new URL(thirdPartyNoticesUrl());
    expect(served.origin).toBe(window.location.origin);
    expect(existsSync(`static${served.pathname}`)).toBe(true);
    mockedIsTauri.mockReturnValue(true);
    const release = new URL(thirdPartyNoticesUrl());
    expect(release.pathname).toMatch(
      /^\/jannikgohr\/mindstream-notes\/blob\/v\d+\.\d+\.\d+\/static\/THIRD-PARTY-NOTICES\.txt$/
    );
  });

  it('data actions delegate to DATA_ACTIONS and check-updates to the updater', async () => {
    dataAction.mockReset().mockResolvedValue(undefined);
    await SETTING_ACTIONS['empty-trash']();
    expect(dataAction).toHaveBeenCalled();
    await SETTING_ACTIONS['check-updates']();
    expect(checkForUpdatesInteractively).toHaveBeenCalled();
  });

  it('every data-folder / backup / vault action routes through DATA_ACTIONS', async () => {
    for (const id of [
      'open-data-folder',
      'open-log-folder',
      'backup-now',
      'restore-backup',
      'export-vault',
      'import-notes'
    ]) {
      dataAction.mockClear().mockResolvedValue(undefined);
      await SETTING_ACTIONS[id]();
      expect(dataAction, id).toHaveBeenCalledOnce();
    }
  });
});

describe('CUSTOM_COMPONENT_LOADERS', () => {
  it('lazy-loads the sign-in and hotkeys panels', async () => {
    expect(await CUSTOM_COMPONENT_LOADERS['sign-in-form']()).toEqual({
      placeholder: 'sign-in'
    });
    expect(await CUSTOM_COMPONENT_LOADERS['hotkeys-panel']()).toEqual({
      placeholder: 'hotkeys'
    });
    expect(await CUSTOM_COMPONENT_LOADERS['account-security']()).toEqual({
      placeholder: 'account-security'
    });
  });
});
