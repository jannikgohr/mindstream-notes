import { isTauri } from '$lib/api/core';
import { getPlatform, isMobile } from '$lib/platform';
import type { I18nBundle, I18nVariant } from './types';
import { isBrowserDemo } from '$lib/browser/demo';
import enBundle from './i18n/en.json';

// English is always bundled as the synchronous fallback. Additional locales
// stay lazy so startup only parses the active language's JSON chunk; adding a
// translation is still "drop a new JSON file in i18n/".
const lazyBundles = import.meta.glob<{ default: I18nBundle }>([
  './i18n/*.json',
  '!./i18n/en.json'
]);

/** A `ui` string's key, without its `:variant` forms; checked against en.json. */
export type UiKey = Exclude<keyof typeof enBundle.ui, `${string}:${string}`>;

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

/**
 * The variants that apply here, in the order a lookup tries them. A key
 * `x:<variant>` replaces `x` while its variant applies; the first one present
 * wins, so the most specific context goes first.
 */
export function activeVariants(): I18nVariant[] {
  const out: I18nVariant[] = [];
  if (isBrowserDemo()) out.push('demo');
  if (!isTauri()) out.push('browser');
  const platform = getPlatform();
  if (platform) out.push(platform);
  if (isMobile()) out.push('mobile');
  return out;
}

const variantBasesByMap = new WeakMap<object, Set<string>>();

/** Keys in `map` that have at least one `:variant` form. */
function variantBases(map: object): Set<string> {
  let bases = variantBasesByMap.get(map);
  if (!bases) {
    bases = new Set();
    for (const key of Object.keys(map)) {
      const split = key.lastIndexOf(':');
      if (split > 0) bases.add(key.slice(0, split));
    }
    variantBasesByMap.set(map, bases);
  }
  return bases;
}

/** `map[key]`, or the form of it for the first active variant that has one. */
function pick(map: object | undefined, key: string): string | undefined {
  if (!map) return undefined;
  const entries = map as Record<string, unknown>;
  if (variantBases(map).has(key)) {
    for (const variant of activeVariants()) {
      const text = entries[`${key}:${variant}`];
      if (typeof text === 'string') return text;
    }
  }
  const text = entries[key];
  return typeof text === 'string' ? text : undefined;
}

/** Look up a label by id from the active bundle, with English fallback. */
export function tLabel(
  scope: 'categories' | 'sections' | 'settings',
  id: string
): string {
  return (
    pick(i18n.bundle[scope]?.[id], 'label') ??
    pick(FALLBACK[scope]?.[id], 'label') ??
    labelResolver?.label(scope, id) ??
    id
  );
}

export function tDescription(
  scope: 'categories' | 'sections' | 'settings',
  id: string
): string | undefined {
  return (
    pick(i18n.bundle[scope]?.[id], 'description') ??
    pick(FALLBACK[scope]?.[id], 'description') ??
    labelResolver?.description(scope, id)
  );
}

/** Look up a value label, e.g. tValue('account.serverType', 'managed'). */
export function tValue(settingId: string, value: string): string {
  const key = `${settingId}.${value}`;
  return (
    pick(i18n.bundle.values, key) ??
    pick(FALLBACK.values, key) ??
    labelResolver?.value(settingId, value) ??
    value
  );
}

export function tUi(key: UiKey): string {
  return pick(i18n.bundle.ui, key) ?? pick(FALLBACK.ui, key) ?? key;
}

/**
 * `tUi` with the bundle's `{placeholder}` slots filled from `vars`. A slot
 * with no matching var is left as written, so a missing value shows up in the
 * UI instead of vanishing. A number is written the way the language does; pass
 * a string for one that must stay as it is.
 *
 * Substitution goes through a replacer function on purpose. With a plain
 * string, `String.replace` expands `$&`, `$1` and friends in the replacement,
 * and the values here are user text: a note titled "Costs $& fees" would come
 * out mangled.
 */
export function tUiFormat(
  key: UiKey,
  vars: Record<string, string | number>
): string {
  return fill(tUi(key), vars);
}

function fill(text: string, vars: Record<string, string | number>): string {
  return text.replace(/\{(\w+)\}/g, (slot, name: string) => {
    if (!(name in vars)) return slot;
    const value = vars[name];
    return typeof value === 'number' ? formatNumber(value) : value;
  });
}

const numberFormats = new Map<string, Intl.NumberFormat>();

/** A number as the active language writes it: 12,345.6 or 12.345,6. */
export function formatNumber(value: number, decimals?: number): string {
  const key = `${i18n.language}:${decimals}`;
  let format = numberFormats.get(key);
  if (!format) {
    format = new Intl.NumberFormat(i18n.language, {
      minimumFractionDigits: decimals,
      maximumFractionDigits: decimals
    });
    numberFormats.set(key, format);
  }
  return format.format(value);
}

type PluralBase<K> = K extends `${infer Base}.other` ? Base : never;
/** A `ui` key with plural forms: `key.one`, `key.few`, …, and `key.other`. */
export type PluralKey = PluralBase<UiKey>;

const pluralRules = new Map<string, Intl.PluralRules>();

function pluralForm(
  bundle: I18nBundle,
  language: string,
  key: string,
  count: number
) {
  let rules = pluralRules.get(language);
  if (!rules) {
    rules = new Intl.PluralRules(language);
    pluralRules.set(language, rules);
  }
  return (
    pick(bundle.ui, `${key}.${rules.select(count)}`) ??
    pick(bundle.ui, `${key}.other`)
  );
}

/**
 * The form of `key` for `count` in the active language, with `{count}` and
 * `vars` filled in. The active language is tried whole before English, so a
 * missing form never mixes in English grammar.
 */
export function tUiCount(
  key: PluralKey,
  count: number,
  vars: Record<string, string | number> = {}
): string {
  const text =
    pluralForm(i18n.bundle, i18n.language, key, count) ??
    pluralForm(FALLBACK, DEFAULT_LANGUAGE, key, count) ??
    key;
  return fill(text, { count, ...vars });
}

// Initialize language from localStorage on first load (browser-only).
if (typeof localStorage !== 'undefined') {
  const stored = localStorage.getItem(LANGUAGE_STORAGE_KEY);
  if (stored && isKnownLanguage(stored)) setLanguage(stored);
}
