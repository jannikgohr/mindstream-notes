import { isTauri } from '$lib/api/core';
import { getPlatform } from '$lib/platform';
import type { I18nBundle, I18nEntry } from './types';
import { isBrowserDemo } from '$lib/browser/demo';
import enBundle from './i18n/en.json';

// English is always bundled as the synchronous fallback. Additional locales
// stay lazy so startup only parses the active language's JSON chunk; adding a
// translation is still "drop a new JSON file in i18n/".
const lazyBundles = import.meta.glob<{ default: I18nBundle }>([
  './i18n/*.json',
  '!./i18n/en.json'
]);

export const DEFAULT_LANGUAGE = 'en';
export const LANGUAGE_STORAGE_KEY = 'notes-app:language';

const FALLBACK = enBundle as I18nBundle;
const byLang: Record<string, I18nBundle> = {
  [DEFAULT_LANGUAGE]: FALLBACK,
  ...(import.meta.env.MODE === 'test'
    ? ((globalThis as Record<string, unknown>).__MINDSTREAM_TEST_I18N__ as
        | Record<string, I18nBundle>
        | undefined)
    : undefined)
};
const loadersByLang: Record<string, () => Promise<{ default: I18nBundle }>> =
  {};
for (const [path, load] of Object.entries(lazyBundles)) {
  const m = path.match(/\.\/i18n\/(.+)\.json$/);
  if (!m) continue;
  loadersByLang[m[1]] = load;
}

export const AVAILABLE_LANGUAGES = Array.from(
  new Set([DEFAULT_LANGUAGE, ...Object.keys(loadersByLang)])
).sort();

/** Pre-register a loaded locale bundle (used by tests for synchronous switches). */
export function registerLanguage(code: string, bundle: I18nBundle): void {
  byLang[code] = bundle;
}

interface I18nState {
  language: string;
  bundle: I18nBundle;
}

export const i18n = $state<I18nState>({
  language: DEFAULT_LANGUAGE,
  bundle: FALLBACK
});

/**
 * Fallback string resolver for ids that aren't in the static i18n bundles —
 * currently plugin-contributed settings/sections/values. The plugins layer
 * registers one at startup; core stays ignorant of plugins (and there is no
 * import cycle, since this module never imports the plugins layer). Consulted
 * only after the active + English bundles miss.
 */
export interface SettingsLabelResolver {
  label(
    scope: 'categories' | 'sections' | 'settings',
    id: string
  ): string | undefined;
  description(
    scope: 'categories' | 'sections' | 'settings',
    id: string
  ): string | undefined;
  value(settingId: string, value: string): string | undefined;
}

let labelResolver: SettingsLabelResolver | null = null;

/** Install (or clear with `null`) the dynamic label fallback. */
export function registerSettingsLabelResolver(
  resolver: SettingsLabelResolver | null
): void {
  labelResolver = resolver;
}

function isKnownLanguage(code: string): boolean {
  return code in byLang || code in loadersByLang;
}

export function setLanguage(code: string) {
  let language = code;
  if (!isKnownLanguage(code)) {
    console.warn('[i18n] unknown language', code, '— falling back to en');
    language = DEFAULT_LANGUAGE;
  }
  i18n.language = language;
  if (typeof document !== 'undefined') document.documentElement.lang = language;
  const loaded = byLang[language];
  if (loaded) {
    i18n.bundle = loaded;
    return;
  }
  i18n.bundle = FALLBACK;
  const load = loadersByLang[language];
  if (load) {
    void load()
      .then((mod) => {
        const bundle = mod.default;
        byLang[language] = bundle;
        if (i18n.language === language) i18n.bundle = bundle;
      })
      .catch((err) => {
        console.warn('[i18n] failed to load language', language, err);
      });
  }
}

/** Look up a label by id from the active bundle, with English fallback. */
export function tLabel(
  scope: 'categories' | 'sections' | 'settings',
  id: string
): string {
  const active = i18n.bundle[scope]?.[id];
  if (active?.label) return active.label;
  const fb = FALLBACK[scope]?.[id];
  if (fb?.label) return fb.label;
  return labelResolver?.label(scope, id) ?? id;
}

export function tDescription(
  scope: 'categories' | 'sections' | 'settings',
  id: string
): string | undefined {
  const platform = getPlatform();
  const inBrowser = !isTauri();
  const demo = isBrowserDemo();
  const pick = (entry: I18nEntry | undefined) =>
    (demo ? entry?.descriptionInDemo : undefined) ??
    (inBrowser ? entry?.descriptionInBrowser : undefined) ??
    (platform ? entry?.descriptionByPlatform?.[platform] : undefined) ??
    entry?.description;
  return (
    pick(i18n.bundle[scope]?.[id]) ??
    pick(FALLBACK[scope]?.[id]) ??
    labelResolver?.description(scope, id)
  );
}

/** Look up a value label, e.g. tValue('account.serverType', 'managed'). */
export function tValue(settingId: string, value: string): string {
  const key = `${settingId}.${value}`;
  return (
    i18n.bundle.values?.[key] ??
    FALLBACK.values?.[key] ??
    labelResolver?.value(settingId, value) ??
    value
  );
}

export function tUi(key: keyof I18nBundle['ui']): string {
  return i18n.bundle.ui?.[key] ?? FALLBACK.ui?.[key] ?? key;
}

/**
 * `tUi` with the bundle's `{placeholder}` slots filled from `vars`. A slot
 * with no matching var is left as written, so a missing value shows up in the
 * UI instead of vanishing.
 *
 * Substitution goes through a replacer function on purpose. With a plain
 * string, `String.replace` expands `$&`, `$1` and friends in the replacement,
 * and the values here are user text: a note titled "Costs $& fees" would come
 * out mangled.
 */
export function tUiFormat(
  key: keyof I18nBundle['ui'],
  vars: Record<string, string | number>
): string {
  return tUi(key).replace(/\{(\w+)\}/g, (slot, name: string) =>
    name in vars ? String(vars[name]) : slot
  );
}

// Initialize language from localStorage on first load (browser-only).
if (typeof localStorage !== 'undefined') {
  const stored = localStorage.getItem(LANGUAGE_STORAGE_KEY);
  if (stored && isKnownLanguage(stored)) setLanguage(stored);
}
