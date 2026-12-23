#!/usr/bin/env node
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));

/** @param {unknown} value @param {string} prefix @returns {Record<string, unknown>} */
function leaves(value, prefix = '') {
  if (!value || typeof value !== 'object' || Array.isArray(value))
    return { [prefix]: value };
  return Object.assign(
    {},
    ...Object.entries(value).map(([key, child]) =>
      leaves(child, prefix ? `${prefix}.${key}` : key)
    )
  );
}

/** @param {string} value */
function placeholders(value) {
  return [...value.matchAll(/\{([\w]+)\}/g)]
    .map((match) => match[1])
    .sort()
    .join(',');
}

/**
 * Suffixes a key may carry, as `key:<variant>`. The app's list is the
 * `I18nVariant` type in src/lib/settings/types.ts.
 */
export const VARIANTS = [
  'demo',
  'browser',
  'windows',
  'macos',
  'linux',
  'freebsd',
  'android',
  'ios',
  'mobile'
];

/**
 * A variant replaces its base key at the same call site, so it needs that
 * base and the same placeholders.
 * @param {unknown} bundle
 */
export function checkVariants(bundle) {
  const all = leaves(bundle);
  const errors = [];
  for (const [key, value] of Object.entries(all)) {
    const split = key.lastIndexOf(':');
    if (split < 0) continue;
    const base = key.slice(0, split);
    const variant = key.slice(split + 1);
    if (!VARIANTS.includes(variant)) {
      errors.push(`${key}: unknown variant "${variant}"`);
      continue;
    }
    if (!(base in all)) {
      errors.push(`${key}: variant without a base key`);
      continue;
    }
    if (
      typeof value === 'string' &&
      typeof all[base] === 'string' &&
      placeholders(value) !== placeholders(/** @type {string} */ (all[base]))
    )
      errors.push(`${key}: placeholders differ from ${base}`);
  }
  return errors;
}

/**
 * Keys the Rust side asks for by literal, through `t_ui` or a wrapper that
 * passes its key on.
 * @param {string} source
 */
export function rustUiKeys(source) {
  return [
    ...source.matchAll(
      /\b(?:t_ui|native_text)\((?:[^;{}"]|"[^"]*")*?,\s*"([^"]+)"/g
    )
  ].map((match) => match[1]);
}

/**
 * The keys a translation into `language` must have, each with the English
 * text it translates. A plural (an English `x.one` and `x.other`) needs the
 * forms `language` has, which English may not: `x.few` translates `x.other`.
 * @param {Record<string, unknown>} source
 * @param {string} language
 */
function expectedKeys(source, language) {
  const plurals = Object.keys(source)
    .filter(
      (key) => key.endsWith('.other') && `${key.slice(0, -6)}.one` in source
    )
    .map((key) => key.slice(0, -6));
  const forms = new Intl.PluralRules(language).resolvedOptions()
    .pluralCategories;
  const expected = { ...source };
  for (const base of plurals) {
    delete expected[`${base}.one`];
    delete expected[`${base}.other`];
    for (const form of forms)
      expected[`${base}.${form}`] =
        source[`${base}.${form}`] ?? source[`${base}.other`];
  }
  return expected;
}

/**
 * Compare keys, interpolation variables and explicitly reviewed identical text.
 * @param {unknown} reference
 * @param {unknown} translated
 * @param {Record<string, unknown>} allowedIdentical
 * @param {string} language
 */
export function compareBundles(
  reference,
  translated,
  allowedIdentical = {},
  language = 'en'
) {
  const source = expectedKeys(leaves(reference), language);
  const target = leaves(translated);
  const errors = [];
  for (const [key, value] of Object.entries(source)) {
    if (!(key in target)) {
      errors.push(`${key}: missing translation`);
      continue;
    }
    const actual = target[key];
    if (typeof value !== 'string' || typeof actual !== 'string') {
      errors.push(`${key}: translation values must be strings`);
      continue;
    }
    if (placeholders(value) !== placeholders(actual))
      errors.push(`${key}: placeholder mismatch`);
    if (actual === value && allowedIdentical[key] !== value)
      errors.push(`${key}: identical text needs review`);
  }
  for (const key of Object.keys(target))
    if (!(key in source)) errors.push(`${key}: extra translation`);
  for (const [key, value] of Object.entries(allowedIdentical))
    if (source[key] !== value || target[key] !== value)
      errors.push(`${key}: stale identical-text entry`);
  return errors;
}

/**
 * @param {string} name
 * @param {unknown} reference
 * @param {Record<string, unknown>} translations
 * @param {(code: string) => Record<string, unknown>} allowedFor
 */
function report(name, reference, translations, allowedFor) {
  let failed = false;
  for (const [code, bundle] of Object.entries(translations)) {
    const errors = compareBundles(reference, bundle, allowedFor(code), code);
    for (const error of errors)
      console.error(`[i18n] ${name} ${code}: ${error}`);
    if (errors.length) failed = true;
    else
      console.log(
        `[i18n] ${name} ${code}: keys, placeholders and reviewed identical values match`
      );
  }
  return failed;
}

/**
 * Allowed identical text for a bundled plugin lives in the same file as the
 * app's, under `plugins/<dir>:<key>`.
 * @param {Record<string, unknown>} allowed
 * @param {string} plugin
 */
function pluginAllowed(allowed, plugin) {
  const prefix = `plugins/${plugin}:`;
  return Object.fromEntries(
    Object.entries(allowed)
      .filter(([key]) => key.startsWith(prefix))
      .map(([key, value]) => [key.slice(prefix.length), value])
  );
}

if (
  process.argv[1] &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  const root = resolve(here, '../..');
  const dir = join(root, 'src/lib/settings/i18n');
  const readJson = (/** @type {string} */ path) =>
    JSON.parse(readFileSync(path, 'utf8'));
  const allowed = readJson(join(here, 'i18n-identical.json'));
  const allowedFor = (/** @type {string} */ code) => allowed[code] ?? {};
  const appAllowed = (/** @type {string} */ code) =>
    Object.fromEntries(
      Object.entries(allowedFor(code)).filter(
        ([key]) => !key.startsWith('plugins/')
      )
    );
  const translations = Object.fromEntries(
    readdirSync(dir)
      .filter((file) => file.endsWith('.json') && file !== 'en.json')
      .map((file) => [file.slice(0, -5), readJson(join(dir, file))])
  );
  const reference = readJson(join(dir, 'en.json'));
  const variantErrors = checkVariants(reference);
  for (const error of variantErrors) console.error(`[i18n] app en: ${error}`);
  let failed = variantErrors.length > 0;
  const rustDir = join(root, 'src-tauri/src');
  for (const file of readdirSync(rustDir, { recursive: true })) {
    if (!String(file).endsWith('.rs')) continue;
    const source = readFileSync(join(rustDir, String(file)), 'utf8');
    for (const key of rustUiKeys(source))
      if (!(key in reference.ui)) {
        console.error(`[i18n] src-tauri/src/${file}: unknown ui key ${key}`);
        failed = true;
      }
  }
  if (report('app', reference, translations, appAllowed)) failed = true;

  const pluginsDir = join(root, 'plugins');
  for (const plugin of readdirSync(pluginsDir)) {
    const manifest = join(pluginsDir, plugin, 'manifest.json');
    if (!existsSync(manifest)) continue;
    const { en, ...rest } = readJson(manifest).contributes?.i18n ?? {};
    if (!en) continue;
    if (
      report(`plugin ${plugin}`, en, rest, (code) =>
        pluginAllowed(allowedFor(code), plugin)
      )
    )
      failed = true;
  }
  if (failed) process.exitCode = 1;
}
