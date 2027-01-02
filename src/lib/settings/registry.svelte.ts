/**
 * Side-tables that wire schema entries to runtime state and behaviour:
 *
 *   bindings   — for settings that mirror existing app state (theme mode,
 *                sort strategy, ...). When a binding exists, the store
 *                reads/writes through it instead of the localStorage map.
 *   customs    — Svelte components rendered in place of a generic control
 *                (type='custom' with a customId).
 *   actions    — handlers for button-type settings (actionId).
 */

import type { Component } from 'svelte';
import { lazyComponent } from '$lib/components/lazy-component';
import {
  getCloseToTray,
  getCustomWindowDecorations,
  getDesktopLanguage,
  getDesktopThemeMode,
  getStartInTray,
  getStartOnLogin,
  getTrayIcon,
  isDesktopThemeMode,
  isTrayIconStyle,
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
import { installSource } from '$lib/api/system';
import { openExternalUrl } from '$lib/api/external-url';
import { getPlatform, isMobile } from '$lib/platform';
import {
  setLeftSidebarWidth,
  setRightSidebarWidth,
  setSortStrategy,
  ui
} from '$lib/state.svelte';
import {
  DEFAULT_LANGUAGE,
  LANGUAGE_STORAGE_KEY,
  setLanguage,
  tUi
} from './i18n.svelte';
import { applyMode } from './appearance';
import type { SortStrategy } from '$lib/sort';
// Vite resolves JSON imports at build time (tsconfig has resolveJsonModule),
// so the version values below get inlined into the bundle. No runtime cost,
// no risk of drift between the About panel and what's actually installed.
import pkg from '../../../package.json';
import { readAppStorage, writeAppStorage } from '$lib/storage/app-storage';

export interface Binding {
  get: () => Promise<unknown>;
  set: (value: unknown) => Promise<void>;
  hydrate?: 'startup' | 'on-demand';
  document?: 'desktop';
  /** Apply only after the store has accepted a current read or local edit. */
  apply?: (value: unknown) => void;
  /** The localStorage key a browser tab keeps it in, read again when another tab writes it. */
  storageKey?: string;
}

function applyLanguage(value: unknown): void {
  const code = String(value ?? DEFAULT_LANGUAGE);
  // A tab that follows another tab's change has nothing to save.
  if (
    typeof localStorage !== 'undefined' &&
    readAppStorage(LANGUAGE_STORAGE_KEY) !== code
  )
    writeAppStorage(LANGUAGE_STORAGE_KEY, code);
  setLanguage(code);
}

/**
 * The coordinator owns OS startup registration. Browser/mobile settings report
 * false and skip writes; desktop vaults use the same typed backend bridge.
 */
const autostartAvailable = () => isTauri() && !isMobile();

export const SETTING_BINDINGS: Record<string, Binding> = {
  'general.startOnLogin': {
    hydrate: 'on-demand',
    get: async () => {
      if (!autostartAvailable()) return false;
      return await getStartOnLogin();
    },
    set: async (v) => {
      if (!autostartAvailable()) return;
      await setStartOnLogin(v === true);
    }
  },
  // Not a setting: decides whether `about.scanForUpdates` shows. On a phone
  // only an APK install scans, see `checkForAvailableUpdate`.
  'about.updateScanAvailable': {
    hydrate: 'on-demand',
    get: async () =>
      isTauri() && (!isMobile() || (await installSource()) === 'sideload'),
    set: async () => {}
  },
  'general.closeToTray': {
    document: 'desktop',
    get: async () =>
      isTauri() && !isMobile() ? await getCloseToTray() : false,
    set: async (v) => {
      if (!isTauri() || isMobile()) return;
      await setCloseToTray(v === true);
    }
  },
  'general.startInTray': {
    document: 'desktop',
    get: async () =>
      isTauri() && !isMobile() ? await getStartInTray() : false,
    set: async (v) => {
      if (!isTauri() || isMobile()) return;
      await setStartInTray(v === true);
    }
  },
  'general.trayIcon': {
    document: 'desktop',
    get: async () =>
      isTauri() && !isMobile() ? await getTrayIcon() : TrayIconStyle.Automatic,
    set: async (v) => {
      if (!isTrayIconStyle(v)) {
        throw new Error(
          'general.trayIcon must be automatic, color, monochromeLight, or monochromeDark'
        );
      }
      if (!isTauri() || isMobile()) return;
      await setTrayIcon(v);
    }
  },
  'appearance.customWindowDecorations': {
    document: 'desktop',
    get: async () =>
      isTauri() && !isMobile()
        ? await getCustomWindowDecorations()
        : getPlatform() !== 'macos',
    set: async (v) => {
      if (!isTauri() || isMobile()) return;
      await setCustomWindowDecorations(v === true);
    }
  },
  'appearance.mode': {
    document: 'desktop',
    apply: applyMode,
    storageKey: 'mode-watcher-mode',
    get: async () => {
      if (isTauri() && !isMobile()) {
        return await getDesktopThemeMode();
      }
      // mode-watcher writes/reads from localStorage; mirror its key here so
      // the radio reflects whatever the user's last choice was.
      if (typeof localStorage === 'undefined') return 'system';
      return readAppStorage('mode-watcher-mode') ?? 'system';
    },
    set: async (v) => {
      if (!isDesktopThemeMode(v)) {
        throw new Error('appearance.mode must be light, dark, or system');
      }
      const mode = v;
      if (isTauri() && !isMobile()) await setDesktopThemeMode(mode);
      else applyMode(mode);
    }
  },
  'appearance.sortStrategy': {
    get: async () => ui.sortStrategy,
    set: async (v) => setSortStrategy(v as SortStrategy)
  },
  // The width sliders aren't in the schema yet, but the bindings are ready
  // when someone wants to surface them.
  'appearance.leftSidebarWidth': {
    get: async () => ui.leftSidebarWidth,
    set: async (v) => setLeftSidebarWidth(Number(v))
  },
  'appearance.rightSidebarWidth': {
    get: async () => ui.rightSidebarWidth,
    set: async (v) => setRightSidebarWidth(Number(v))
  },
  'language.code': {
    document: 'desktop',
    apply: applyLanguage,
    storageKey: LANGUAGE_STORAGE_KEY,
    get: async () => {
      let code =
        typeof localStorage === 'undefined'
          ? DEFAULT_LANGUAGE
          : readAppStorage(LANGUAGE_STORAGE_KEY);
      if (isTauri() && !isMobile()) {
        code = await getDesktopLanguage();
      }
      return code ?? DEFAULT_LANGUAGE;
    },
    set: async (v) => {
      const code = String(v);
      if (isTauri() && !isMobile()) {
        await setDesktopLanguage(code);
      } else applyLanguage(code);
    }
  }
};

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type AnyComponent = Component<any>;
export type CustomComponentLoader = () => Promise<AnyComponent>;

/** Components rendered in place of a generic control. */
export const CUSTOM_COMPONENT_LOADERS: Record<string, CustomComponentLoader> = {
  'hotkey-preset': lazyComponent(() => import('./customs/HotkeyPreset.svelte')),
  'theme-presets': lazyComponent(() => import('./customs/ThemePresets.svelte')),
  'sign-in-form': lazyComponent(() => import('./customs/SignInForm.svelte')),
  'account-security': lazyComponent(
    () => import('./customs/AccountSecurity.svelte')
  ),
  'api-address': lazyComponent(() => import('./customs/ApiAddress.svelte')),
  'api-tokens': lazyComponent(() => import('./customs/ApiTokens.svelte')),
  'hotkeys-panel': lazyComponent(() => import('./customs/HotkeysPanel.svelte')),
  'spellcheck-dictionaries': lazyComponent(
    () => import('./customs/SpellcheckDictionaries.svelte')
  ),
  'spellcheck-custom-words': lazyComponent(
    () => import('./customs/SpellcheckCustomWords.svelte')
  ),
  'freeform-embed-hosts': lazyComponent(
    () => import('./customs/FreeformEmbedHosts.svelte')
  ),
  'recognized-text': lazyComponent(
    () => import('./customs/RecognizedText.svelte')
  ),
  'browser-storage': lazyComponent(
    () => import('./customs/BrowserStorage.svelte')
  )
};

type DataActionId =
  | 'open-data-folder'
  | 'open-log-folder'
  | 'empty-trash'
  | 'backup-now'
  | 'restore-backup'
  | 'export-vault'
  | 'import-notes';

async function runDataAction(id: DataActionId) {
  const { DATA_ACTIONS } = await import('./actions/data');
  return await DATA_ACTIONS[id]?.();
}

/** Handlers for button-type settings. */
export const SETTING_ACTIONS: Record<string, () => void | Promise<void>> = {
  'run-onboarding': async () => {
    const { openOnboarding } = await import('$lib/onboarding/store.svelte');
    await openOnboarding();
  },
  'open-data-folder': () => runDataAction('open-data-folder'),
  'open-log-folder': () => runDataAction('open-log-folder'),
  'empty-trash': () => runDataAction('empty-trash'),
  'backup-now': () => runDataAction('backup-now'),
  'restore-backup': () => runDataAction('restore-backup'),
  'export-vault': () => runDataAction('export-vault'),
  'import-notes': () => runDataAction('import-notes'),
  'check-updates': async () => {
    const { checkForUpdatesInteractively } = await import('$lib/updater');
    await checkForUpdatesInteractively();
  },
  // Not lazy: a browser blocks the tab unless it opens within the click.
  'open-third-party-notices': () => openExternalUrl(thirdPartyNoticesUrl())
};

/**
 * The licence notices for what the build carries. The web app serves its own
 * copy; a native app's copy is inside its bundle, so it links to its release.
 */
export function thirdPartyNoticesUrl(): string {
  const file = 'THIRD-PARTY-NOTICES.txt';
  if (isTauri()) {
    return `https://github.com/jannikgohr/mindstream-notes/blob/v${pkg.version}/static/${file}`;
  }
  const base = import.meta.env.BASE_URL.replace(/\/$/, '');
  return `${window.location.origin}${base}/${file}`;
}

/** Read-only display values for type='info' settings. */
export const INFO_VALUES: Record<string, () => string> = {
  'about.appVersion': () => pkg.version,
  // Body of the "Managed mode" notice in the account section. Lives
  // here (rather than as a hardcoded string in the schema) so the
  // text routes through tUi and stays translatable.
  'account.managedUnavailable': () => tUi('account.managedUnavailable'),
  'account.securityInApp': () => tUi('account.securityInApp')
};
