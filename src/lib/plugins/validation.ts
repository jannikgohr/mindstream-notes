/**
 * Manifest + contribution validation.
 *
 * A plugin is untrusted data. Before any contribution reaches the registry it
 * passes through here, which enforces the invariants the rest of the system
 * relies on:
 *
 *   - stable, namespaced plugin ids and kebab-case local slugs
 *   - only capabilities the app understands, only the note kinds it renders
 *   - permissions that actually cover what the manifest contributes
 *   - internal referential integrity (a command's template exists, a select
 *     setting has options, …)
 *
 * Validation throws {@link PluginValidationError} on the first problem with a
 * message that names the plugin and the offending path. The loader catches it
 * per-plugin and records it as that plugin's `last load error`, so one broken
 * manifest never takes down app startup or another plugin.
 */

import { compilePattern, isDiagnosticSyntaxId } from '$lib/diagnostics/syntax';
import pkg from '../../../package.json';
import { compareVersions, SEMVER_RE } from '$lib/version';
import {
  CONTRIBUTION_POINTS,
  CURRENT_MANIFEST_VERSION,
  isScriptedRuntime,
  KNOWN_PLUGIN_PERMISSIONS,
  PLUGIN_ARTIFACT_KINDS,
  PLUGIN_EDITOR_TOOLBAR_ITEMS,
  PLUGIN_NOTE_EXPORT_FORMATS,
  PLUGIN_PREVIEW_MIME_TYPES,
  PLUGIN_MARKDOWN_EXTENSION_HOST_PROVIDERS,
  PLUGIN_SOURCE_LANGUAGE_HOST_PROVIDERS,
  PLUGIN_TOOLBAR_LOCATIONS,
  PLUGIN_VIEW_MODE_PREVIEW_ICONS,
  type PluginDocSection,
  type PluginArtifactContribution,
  type PluginArtifactKind,
  type PluginManifest,
  type PluginNativeToolContribution,
  type PluginNativeServiceContribution,
  type PluginCheckerProtocol,
  type PluginNoteExporterContribution,
  type PluginNoteExportFormat,
  type PluginNoteKindContribution,
  type PluginNoteKindRenderContribution,
  type PluginNoteTemplateContribution,
  type PluginPreviewMimeType,
  type PluginPermission,
  type PluginSetting,
  type PluginDiagnosticsContribution,
  type PluginSourceLanguageContribution,
  type PluginSettingsContribution,
  type PluginCommandContribution,
  type PluginSidebarViewContribution,
  type PluginTabViewContribution,
  type PluginTemplateVariable,
  type PluginToolbarButton,
  type PluginToolbarLocation,
  type PluginSourceEditAction
} from './types';
import { KNOWN_NOTE_KINDS } from '$lib/api';

export class PluginValidationError extends Error {
  constructor(
    /** The plugin the failure belongs to (`'<unknown>'` before the id parses). */
    readonly pluginId: string,
    message: string
  ) {
    super(message);
    this.name = 'PluginValidationError';
  }
}

/** Dotted, lowercase, ≥2 segments — e.g. `com.mindstream.templates.core`. */
const PLUGIN_ID_RE =
  /^[a-z0-9]+(?:[-.][a-z0-9]+)*\.[a-z0-9]+(?:[-.][a-z0-9]+)*$/;
/** Kebab-case, lowercase — local ids for templates/settings/commands/variables. */
const SLUG_RE = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;
/**
 * Dotted plugin-local i18n keys (`templates.meeting.name`,
 * `settings.defaultTemplate.label`). Segments allow camelCase and underscores
 * since these are opaque map keys, not user-facing slugs.
 */
const I18N_KEY_RE = /^[A-Za-z0-9]+(?:[-._][A-Za-z0-9]+)*$/;

/**
 * This app's version, read through a function so a test can stub it rather
 * than depending on whatever the working tree's package.json currently says.
 */
export function appVersion(): string {
  return pkg.version;
}

/**
 * Safe component entry filenames: a single path segment (letters/digits/`._-`)
 * ending in `.wasm`, no separators and no `..` anywhere, as the backend's
 * `is_safe_entry` requires. The backend joins this onto the plugin dir, so this
 * is the traversal guard.
 */
const SAFE_ENTRY_RE = /^(?!.*\.\.)[A-Za-z0-9][A-Za-z0-9._-]*\.wasm$/;
/**
 * A safe relative documentation path: one or more `/`-joined segments ending in
 * `.md`. Each segment must start alphanumeric, so `..` (and any dot-leading
 * segment) is rejected, as are absolute paths and backslashes. The loader joins
 * this onto the plugin dir, so this is the traversal guard.
 */
const SAFE_DOC_PATH_RE =
  /^[A-Za-z0-9][A-Za-z0-9._-]*(?:\/[A-Za-z0-9][A-Za-z0-9._-]*)*\.md$/;
/** Same shape as {@link SAFE_DOC_PATH_RE} but for a bundled `.svg` icon. */
const SAFE_SVG_PATH_RE =
  /^[A-Za-z0-9][A-Za-z0-9._-]*(?:\/[A-Za-z0-9][A-Za-z0-9._-]*)*\.svg$/;
/** Same shape as {@link SAFE_DOC_PATH_RE} but for a bundled `.css` file. */
const SAFE_CSS_PATH_RE =
  /^[A-Za-z0-9][A-Za-z0-9._-]*(?:\/[A-Za-z0-9][A-Za-z0-9._-]*)*\.css$/;
/** Artifact files are stored by basename inside the host-owned artifact dir. */
const SAFE_ARTIFACT_FILE_RE = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;
/** Safe plugin-owned iframe entry module. */
const SAFE_WEBVIEW_ENTRY_RE =
  /^[A-Za-z0-9][A-Za-z0-9._-]*(?:\/[A-Za-z0-9][A-Za-z0-9._-]*)*\.(?:mjs|js)$/;
/** Exact executable basename, resolved from PATH by the backend. */
const SAFE_BINARY_NAME_RE = /^[A-Za-z0-9][A-Za-z0-9._+-]*(?:\.exe)?$/i;
const SHA256_HEX_RE = /^[a-f0-9]{64}$/;
/** An export name: a plain identifier, the way a script looks it up. */
const EXPORT_NAME_RE = /^[A-Za-z_][A-Za-z0-9_]*$/;
/** `MAX_SETTLE_MS` in `src-tauri/src/plugins/manifest.rs`. */
const MAX_SETTLE_MS = 60_000;
const SOURCE_LANGUAGE_RE = /^[A-Za-z0-9][A-Za-z0-9_+-]{0,31}$/;
const SOURCE_EXTENSION_RE = /^[A-Za-z0-9][A-Za-z0-9_+-]{0,15}$/;

const SETTING_TYPES = new Set<PluginSetting['type']>([
  'toggle',
  'select',
  'radio',
  'number',
  'slider',
  'color',
  'text',
  'folder',
  'tag',
  'note',
  'secret'
]);

const DIAGNOSTIC_KINDS = new Set(['spelling', 'grammar', 'style']);
const VARIABLE_TYPES = new Set<PluginTemplateVariable['type']>([
  'text',
  'date',
  'select'
]);
const ARTIFACT_KINDS = new Set<PluginArtifactKind>(PLUGIN_ARTIFACT_KINDS);
const SOURCE_LANGUAGE_HOST_PROVIDERS = new Set<string>(
  PLUGIN_SOURCE_LANGUAGE_HOST_PROVIDERS
);
const MARKDOWN_EXTENSION_HOST_PROVIDERS = new Set<string>(
  PLUGIN_MARKDOWN_EXTENSION_HOST_PROVIDERS
);
const NOTE_EXPORT_FORMATS = new Set<PluginNoteExportFormat>(
  PLUGIN_NOTE_EXPORT_FORMATS
);
const BUILT_IN_NOTE_KINDS = new Set<string>(KNOWN_NOTE_KINDS);

/** Narrow, throwing on failure. */
function assertNonEmptyString(
  pluginId: string,
  value: unknown,
  path: string
): asserts value is string {
  if (typeof value !== 'string' || value.trim() === '') {
    throw new PluginValidationError(
      pluginId,
      `${path} must be a non-empty string`
    );
  }
}

/** True for a syntactically valid, stable plugin id. */
export function isValidPluginId(id: unknown): id is string {
  return typeof id === 'string' && PLUGIN_ID_RE.test(id);
}

function assertSlug(pluginId: string, value: unknown, path: string): void {
  assertNonEmptyString(pluginId, value, path);
  if (!SLUG_RE.test(value)) {
    throw new PluginValidationError(
      pluginId,
      `${path} ("${value}") must be a lowercase kebab-case slug`
    );
  }
}

function assertI18nKey(pluginId: string, value: unknown, path: string): void {
  assertNonEmptyString(pluginId, value, path);
  if (!I18N_KEY_RE.test(value)) {
    throw new PluginValidationError(
      pluginId,
      `${path} ("${value}") is not a valid i18n key`
    );
  }
}

function validateVariable(
  pluginId: string,
  v: PluginTemplateVariable,
  path: string
): void {
  assertSlug(pluginId, v?.id, `${path}.id`);
  assertI18nKey(pluginId, v?.labelKey, `${path}.labelKey`);
  if (!VARIABLE_TYPES.has(v.type)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.type ("${String(v.type)}") is not a supported variable type`
    );
  }
  if (v.type === 'select') {
    if (!Array.isArray(v.options) || v.options.length === 0) {
      throw new PluginValidationError(
        pluginId,
        `${path} is a select and must list at least one option`
      );
    }
  }
  if (v.default !== undefined && typeof v.default !== 'string') {
    throw new PluginValidationError(
      pluginId,
      `${path}.default must be a string`
    );
  }
}

function validateTemplate(
  pluginId: string,
  t: PluginNoteTemplateContribution,
  path: string,
  pluginNoteKindIds: Set<string>
): void {
  assertSlug(pluginId, t?.id, `${path}.id`);
  assertI18nKey(pluginId, t?.labelKey, `${path}.labelKey`);
  if (t.descriptionKey !== undefined) {
    assertI18nKey(pluginId, t.descriptionKey, `${path}.descriptionKey`);
  }
  if (
    typeof t.noteKind !== 'string' ||
    (t.noteKind !== 'markdown' && !pluginNoteKindIds.has(t.noteKind))
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.noteKind ("${String(t.noteKind)}") must be "markdown" or a note kind declared by this plugin`
    );
  }
  if (t.render !== undefined) {
    // A backend-scripted template: the script produces title/body, so the static
    // templates are optional. Only the export name is validated here; that it
    // requires a scripted runtime is checked once in validateManifest.
    if (typeof t.render !== 'string' || !EXPORT_NAME_RE.test(t.render)) {
      throw new PluginValidationError(
        pluginId,
        `${path}.render must be a backend script export name (letters, digits, underscore)`
      );
    }
  } else {
    assertNonEmptyString(pluginId, t?.titleTemplate, `${path}.titleTemplate`);
    if (typeof t.bodyTemplate !== 'string') {
      throw new PluginValidationError(
        pluginId,
        `${path}.bodyTemplate must be a string`
      );
    }
  }
  const seen = new Set<string>();
  for (const [i, v] of (t.variables ?? []).entries()) {
    validateVariable(pluginId, v, `${path}.variables[${i}]`);
    if (seen.has(v.id)) {
      throw new PluginValidationError(
        pluginId,
        `${path} declares variable "${v.id}" more than once`
      );
    }
    seen.add(v.id);
  }
}

export function pluginNoteKindId(
  pluginId: string,
  localKindId: string
): string {
  return `plugin.${pluginId}.${localKindId}`;
}

const PREVIEW_MIME_TYPES = new Set<PluginPreviewMimeType>(
  PLUGIN_PREVIEW_MIME_TYPES
);
const VIEW_MODE_PREVIEW_ICONS = new Set<string>(PLUGIN_VIEW_MODE_PREVIEW_ICONS);
const VIEW_MODE_LABEL_KEYS = new Set<string>(['wysiwyg', 'source', 'split']);

function validateNoteKindRender(
  pluginId: string,
  r: PluginNoteKindRenderContribution,
  path: string,
  artifactIds: Set<string>,
  nativeToolIds: Set<string>,
  nativeServiceIds: Set<string>,
  permissions: Set<PluginPermission>
): void {
  if (!r || typeof r !== 'object') {
    throw new PluginValidationError(pluginId, `${path} must be an object`);
  }
  if (typeof r.export !== 'string' || !EXPORT_NAME_RE.test(r.export)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.export must be a backend script export name (letters, digits, underscore)`
    );
  }
  if (r.requiresNativeTool !== undefined) {
    if (typeof r.requiresNativeTool !== 'string') {
      throw new PluginValidationError(
        pluginId,
        `${path}.requiresNativeTool must be a string`
      );
    }
    if (!nativeToolIds.has(r.requiresNativeTool)) {
      throw new PluginValidationError(
        pluginId,
        `${path}.requiresNativeTool references undeclared native tool "${r.requiresNativeTool}"`
      );
    }
    if (!permissions.has('nativeTools.runDeclared')) {
      throw new PluginValidationError(
        pluginId,
        `${path}.requiresNativeTool requires the "nativeTools.runDeclared" permission`
      );
    }
  }
  if (r.previewService !== undefined) {
    if (typeof r.previewService !== 'string') {
      throw new PluginValidationError(
        pluginId,
        `${path}.previewService must be a string`
      );
    }
    if (!nativeServiceIds.has(r.previewService)) {
      throw new PluginValidationError(
        pluginId,
        `${path}.previewService references undeclared native service "${r.previewService}"`
      );
    }
    if (!permissions.has('nativeServices.run')) {
      throw new PluginValidationError(
        pluginId,
        `${path}.previewService requires the "nativeServices.run" permission`
      );
    }
  }
  if (r.previewMime !== undefined && !PREVIEW_MIME_TYPES.has(r.previewMime)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.previewMime ("${String(r.previewMime)}") is not supported`
    );
  }
  if (
    r.debounceMs !== undefined &&
    (!Number.isFinite(r.debounceMs) || r.debounceMs < 0)
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.debounceMs must be a non-negative finite number`
    );
  }
  if (r.webview !== undefined) {
    if (!r.webview || typeof r.webview !== 'object') {
      throw new PluginValidationError(
        pluginId,
        `${path}.webview must be an object`
      );
    }
    assertNonEmptyString(pluginId, r.webview.entry, `${path}.webview.entry`);
    if (!SAFE_WEBVIEW_ENTRY_RE.test(r.webview.entry)) {
      throw new PluginValidationError(
        pluginId,
        `${path}.webview.entry ("${r.webview.entry}") must be a safe relative .js/.mjs path inside the plugin dir`
      );
    }
    if (
      r.webview.allowEval !== undefined &&
      typeof r.webview.allowEval !== 'boolean'
    ) {
      throw new PluginValidationError(
        pluginId,
        `${path}.webview.allowEval must be a boolean`
      );
    }
    if (r.webview.artifacts !== undefined) {
      if (!Array.isArray(r.webview.artifacts)) {
        throw new PluginValidationError(
          pluginId,
          `${path}.webview.artifacts must be an array`
        );
      }
      const seen = new Set<string>();
      for (const [i, artifactId] of r.webview.artifacts.entries()) {
        assertSlug(pluginId, artifactId, `${path}.webview.artifacts[${i}]`);
        if (!artifactIds.has(artifactId)) {
          throw new PluginValidationError(
            pluginId,
            `${path}.webview.artifacts[${i}] references undeclared artifact "${artifactId}"`
          );
        }
        if (seen.has(artifactId)) {
          throw new PluginValidationError(
            pluginId,
            `${path}.webview.artifacts declares "${artifactId}" more than once`
          );
        }
        seen.add(artifactId);
      }
    }
  }
}

function validateNoteKind(
  pluginId: string,
  c: PluginNoteKindContribution,
  path: string,
  artifactIds: Set<string>,
  nativeToolIds: Set<string>,
  nativeServiceIds: Set<string>,
  permissions: Set<PluginPermission>
): string {
  assertSlug(pluginId, c?.id, `${path}.id`);
  assertI18nKey(pluginId, c?.labelKey, `${path}.labelKey`);
  if (c.descriptionKey !== undefined) {
    assertI18nKey(pluginId, c.descriptionKey, `${path}.descriptionKey`);
  }
  if (c.icon !== undefined) {
    assertNonEmptyString(pluginId, c.icon, `${path}.icon`);
    if (!SAFE_SVG_PATH_RE.test(c.icon)) {
      throw new PluginValidationError(
        pluginId,
        `${path}.icon ("${c.icon}") must be a safe relative .svg path inside the plugin dir (no "..", absolute paths, or "\\")`
      );
    }
  }
  if (
    c.sourceLanguage !== undefined &&
    (typeof c.sourceLanguage !== 'string' ||
      !SOURCE_LANGUAGE_RE.test(c.sourceLanguage))
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.sourceLanguage must be a short language identifier`
    );
  }
  if (
    c.viewModePreviewIcon !== undefined &&
    !VIEW_MODE_PREVIEW_ICONS.has(c.viewModePreviewIcon)
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.viewModePreviewIcon ("${String(c.viewModePreviewIcon)}") is not supported`
    );
  }
  if (c.viewModeLabelKeys !== undefined) {
    if (!c.viewModeLabelKeys || typeof c.viewModeLabelKeys !== 'object') {
      throw new PluginValidationError(
        pluginId,
        `${path}.viewModeLabelKeys must be an object`
      );
    }
    for (const [mode, key] of Object.entries(c.viewModeLabelKeys)) {
      if (!VIEW_MODE_LABEL_KEYS.has(mode)) {
        throw new PluginValidationError(
          pluginId,
          `${path}.viewModeLabelKeys.${mode} is not a supported view mode`
        );
      }
      assertI18nKey(pluginId, key, `${path}.viewModeLabelKeys.${mode}`);
    }
  }
  if (c.defaultTitle !== undefined && typeof c.defaultTitle !== 'string') {
    throw new PluginValidationError(
      pluginId,
      `${path}.defaultTitle must be a string`
    );
  }
  if (c.defaultBody !== undefined && typeof c.defaultBody !== 'string') {
    throw new PluginValidationError(
      pluginId,
      `${path}.defaultBody must be a string`
    );
  }
  validateNoteKindRender(
    pluginId,
    c.render,
    `${path}.render`,
    artifactIds,
    nativeToolIds,
    nativeServiceIds,
    permissions
  );
  return pluginNoteKindId(pluginId, c.id);
}

function validateSourceLanguage(
  pluginId: string,
  language: PluginSourceLanguageContribution,
  path: string
): void {
  assertNonEmptyString(pluginId, language?.id, `${path}.id`);
  if (!SOURCE_LANGUAGE_RE.test(language.id)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.id ("${language.id}") must be a short source language identifier`
    );
  }
  if (language.labelKey !== undefined) {
    assertI18nKey(pluginId, language.labelKey, `${path}.labelKey`);
  }
  if (language.aliases !== undefined) {
    if (!Array.isArray(language.aliases)) {
      throw new PluginValidationError(
        pluginId,
        `${path}.aliases must be an array`
      );
    }
    for (const [i, alias] of language.aliases.entries()) {
      assertNonEmptyString(pluginId, alias, `${path}.aliases[${i}]`);
      if (!SOURCE_LANGUAGE_RE.test(alias)) {
        throw new PluginValidationError(
          pluginId,
          `${path}.aliases[${i}] must be a short source language identifier`
        );
      }
    }
  }
  if (language.extensions !== undefined) {
    if (!Array.isArray(language.extensions)) {
      throw new PluginValidationError(
        pluginId,
        `${path}.extensions must be an array`
      );
    }
    for (const [i, extension] of language.extensions.entries()) {
      assertNonEmptyString(pluginId, extension, `${path}.extensions[${i}]`);
      if (!SOURCE_EXTENSION_RE.test(extension)) {
        throw new PluginValidationError(
          pluginId,
          `${path}.extensions[${i}] must be a short file extension without a dot`
        );
      }
    }
  }
  if (!language.provider || typeof language.provider !== 'object') {
    throw new PluginValidationError(
      pluginId,
      `${path}.provider must be an object`
    );
  }
  if (language.provider.type !== 'host') {
    throw new PluginValidationError(
      pluginId,
      `${path}.provider.type must be "host"`
    );
  }
  if (!SOURCE_LANGUAGE_HOST_PROVIDERS.has(language.provider.id)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.provider.id ("${String(language.provider.id)}") is not a supported host source language provider`
    );
  }
  if (language.diagnostics !== undefined) {
    validateDiagnostics(pluginId, language.diagnostics, `${path}.diagnostics`);
  }
}

/**
 * Caps on a declared grammar.
 *
 * The scanner walks the document on every keystroke, testing the delimiters
 * that begin with each character. These bounds keep that cost flat no matter
 * what a manifest asks for, and they are far above anything a real language
 * needs — LaTeX gets by on one line comment and a handful of pairs.
 */
const MAX_DELIMITERS = 24;
const MAX_DELIMITER_LENGTH = 32;

function assertDelimiter(
  pluginId: string,
  value: unknown,
  path: string
): asserts value is string {
  assertNonEmptyString(pluginId, value, path);
  if ((value as string).length > MAX_DELIMITER_LENGTH) {
    throw new PluginValidationError(
      pluginId,
      `${path} must be at most ${MAX_DELIMITER_LENGTH} characters`
    );
  }
}

function assertDelimiterList(
  pluginId: string,
  value: unknown,
  path: string,
  paired: boolean
): void {
  if (value === undefined) return;
  if (!Array.isArray(value)) {
    throw new PluginValidationError(pluginId, `${path} must be an array`);
  }
  if (value.length > MAX_DELIMITERS) {
    throw new PluginValidationError(
      pluginId,
      `${path} must have at most ${MAX_DELIMITERS} entries`
    );
  }
  for (const [i, entry] of value.entries()) {
    if (!paired) {
      assertDelimiter(pluginId, entry, `${path}[${i}]`);
      continue;
    }
    if (!Array.isArray(entry) || entry.length !== 2) {
      throw new PluginValidationError(
        pluginId,
        `${path}[${i}] must be an [open, close] pair`
      );
    }
    assertDelimiter(pluginId, entry[0], `${path}[${i}][0]`);
    assertDelimiter(pluginId, entry[1], `${path}[${i}][1]`);
  }
}

/**
 * A source language's diagnostics opt-in: either a host syntax or a grammar,
 * never both and never neither.
 *
 * Rejecting both is not pedantry — a manifest that sets both has an intent the
 * host would have to guess at, and guessing silently produces a document
 * checked by rules its author did not choose.
 */
function validateDiagnostics(
  pluginId: string,
  diagnostics: PluginDiagnosticsContribution,
  path: string
): void {
  if (!diagnostics || typeof diagnostics !== 'object') {
    throw new PluginValidationError(pluginId, `${path} must be an object`);
  }
  const hasSyntax = diagnostics.syntax !== undefined;
  const hasGrammar = diagnostics.grammar !== undefined;
  if (hasSyntax === hasGrammar) {
    throw new PluginValidationError(
      pluginId,
      `${path} must set exactly one of syntax or grammar`
    );
  }

  if (hasSyntax) {
    if (!isDiagnosticSyntaxId(diagnostics.syntax)) {
      throw new PluginValidationError(
        pluginId,
        `${path}.syntax ("${String(diagnostics.syntax)}") is not a syntax the app ships`
      );
    }
    return;
  }

  const grammar = diagnostics.grammar;
  if (!grammar || typeof grammar !== 'object' || Array.isArray(grammar)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.grammar must be an object`
    );
  }
  assertDelimiterList(
    pluginId,
    grammar.lineComments,
    `${path}.grammar.lineComments`,
    false
  );
  for (const key of ['blockComments', 'verbatim', 'math'] as const) {
    assertDelimiterList(pluginId, grammar[key], `${path}.grammar.${key}`, true);
  }
  if (grammar.escape !== undefined) {
    assertNonEmptyString(pluginId, grammar.escape, `${path}.grammar.escape`);
    if ([...grammar.escape].length !== 1) {
      throw new PluginValidationError(
        pluginId,
        `${path}.grammar.escape must be a single character`
      );
    }
  }
  for (const key of ['indentation', 'addresses'] as const) {
    if (grammar[key] !== undefined && typeof grammar[key] !== 'boolean') {
      throw new PluginValidationError(
        pluginId,
        `${path}.grammar.${key} must be a boolean`
      );
    }
  }
  validateIgnorePatterns(
    pluginId,
    grammar.ignorePatterns,
    `${path}.grammar.ignorePatterns`
  );
}

const MAX_PATTERNS = 16;
const MAX_PATTERN_LENGTH = 200;

/** Backreferences, numbered or named — see `validateIgnorePatterns`. */
const BACKREFERENCE = /\\[1-9]|\\k</;

/**
 * Patterns a plugin wants ignored.
 *
 * These checks are hygiene, NOT the safety guarantee. No static analysis
 * reliably separates a regex that backtracks catastrophically from one that
 * does not — star-height tests miss `(a|ab)*`, and the popular `safe-regex`
 * passes patterns that hang. The guarantee is that patterns run in a terminable
 * Worker (see `$lib/diagnostics/syntax/grammar-runner`); what happens here only
 * turns the cheap mistakes into manifest errors instead of runtime faults.
 *
 * Compiled with the same helper the scanner uses, so a manifest cannot be
 * accepted under flags different from the ones it will run under. Flags are the
 * host's to choose — a plugin that could set them could disable the `d` flag
 * capture-group scoping depends on.
 */
function validateIgnorePatterns(
  pluginId: string,
  patterns: unknown,
  path: string
): void {
  if (patterns === undefined) return;
  if (!Array.isArray(patterns)) {
    throw new PluginValidationError(pluginId, `${path} must be an array`);
  }
  if (patterns.length > MAX_PATTERNS) {
    throw new PluginValidationError(
      pluginId,
      `${path} must have at most ${MAX_PATTERNS} entries`
    );
  }
  for (const [i, pattern] of patterns.entries()) {
    assertNonEmptyString(pluginId, pattern, `${path}[${i}]`);
    if (pattern.length > MAX_PATTERN_LENGTH) {
      throw new PluginValidationError(
        pluginId,
        `${path}[${i}] must be at most ${MAX_PATTERN_LENGTH} characters`
      );
    }
    // Rejected because a backreference forces a backtracking match no matter
    // how simple the rest of the pattern looks, and nothing here needs one.
    if (BACKREFERENCE.test(pattern)) {
      throw new PluginValidationError(
        pluginId,
        `${path}[${i}] must not use a backreference`
      );
    }
    try {
      compilePattern(pattern);
    } catch {
      throw new PluginValidationError(
        pluginId,
        `${path}[${i}] is not a valid regular expression`
      );
    }
  }
}

const CHECKER_ENCODINGS = new Set(['form', 'json']);

/**
 * A JSON Pointer (RFC 6901): empty for the document root, otherwise a run of
 * `/`-prefixed tokens. Deliberately not a query language — a pointer cannot
 * loop, backtrack or run for an unbounded time, which matters because these
 * resolve against every response of every check.
 */
function assertPointer(
  pluginId: string,
  value: unknown,
  path: string,
  required = true
): void {
  if (value === undefined && !required) return;
  if (typeof value !== 'string') {
    throw new PluginValidationError(pluginId, `${path} must be a string`);
  }
  if (value !== '' && !value.startsWith('/')) {
    throw new PluginValidationError(
      pluginId,
      `${path} ("${value}") must be a JSON Pointer — "" for the root, otherwise starting with "/"`
    );
  }
}

/**
 * The declared shape of a checking service.
 *
 * Every field here used to be a line of app code that named LanguageTool. The
 * point of validating it thoroughly is that a manifest is now the only place a
 * service is described, so a mistake in one has to fail loudly at load rather
 * than as an empty result on every paragraph.
 */
function validateCheckerProtocol(
  pluginId: string,
  protocol: PluginCheckerProtocol,
  path: string
): void {
  if (!protocol || typeof protocol !== 'object' || Array.isArray(protocol)) {
    throw new PluginValidationError(pluginId, `${path} must be an object`);
  }
  if (protocol.trimEndpointSuffix !== undefined) {
    assertNonEmptyString(
      pluginId,
      protocol.trimEndpointSuffix,
      `${path}.trimEndpointSuffix`
    );
  }

  const check = protocol.check;
  if (!check || typeof check !== 'object') {
    throw new PluginValidationError(
      pluginId,
      `${path}.check must be an object`
    );
  }
  assertNonEmptyString(pluginId, check.path, `${path}.check.path`);
  if (!CHECKER_ENCODINGS.has(String(check.encoding))) {
    throw new PluginValidationError(
      pluginId,
      `${path}.check.encoding ("${String(check.encoding)}") must be form or json`
    );
  }
  if (!check.fields || typeof check.fields !== 'object') {
    throw new PluginValidationError(
      pluginId,
      `${path}.check.fields must be an object`
    );
  }
  // Without somewhere to put the text there is no check to make.
  assertNonEmptyString(
    pluginId,
    check.fields.text,
    `${path}.check.fields.text`
  );
  for (const field of [
    'language',
    'apiKey',
    'username',
    'preferredVariants',
    'disabledCategories'
  ] as const) {
    const value = check.fields[field];
    if (value !== undefined) {
      assertNonEmptyString(pluginId, value, `${path}.check.fields.${field}`);
    }
  }
  if (check.staticFields !== undefined) {
    if (
      !check.staticFields ||
      typeof check.staticFields !== 'object' ||
      Array.isArray(check.staticFields)
    ) {
      throw new PluginValidationError(
        pluginId,
        `${path}.check.staticFields must be an object`
      );
    }
    for (const [key, value] of Object.entries(check.staticFields)) {
      assertNonEmptyString(
        pluginId,
        value,
        `${path}.check.staticFields.${key}`
      );
    }
  }

  const matches = protocol.matches;
  if (!matches || typeof matches !== 'object') {
    throw new PluginValidationError(
      pluginId,
      `${path}.matches must be an object`
    );
  }
  assertPointer(pluginId, matches.list, `${path}.matches.list`);
  assertPointer(pluginId, matches.offset, `${path}.matches.offset`);
  assertPointer(pluginId, matches.message, `${path}.matches.message`);
  // A finding needs an extent, and the two ways of expressing one are not
  // interchangeable — guessing wrong misplaces every squiggle in the document.
  if ((matches.length === undefined) === (matches.end === undefined)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.matches must set exactly one of length or end`
    );
  }
  assertPointer(pluginId, matches.length, `${path}.matches.length`, false);
  assertPointer(pluginId, matches.end, `${path}.matches.end`, false);
  assertPointer(
    pluginId,
    matches.replacements,
    `${path}.matches.replacements`,
    false
  );
  assertPointer(
    pluginId,
    matches.replacementValue,
    `${path}.matches.replacementValue`,
    false
  );
  assertPointer(pluginId, matches.category, `${path}.matches.category`, false);

  if (protocol.detection !== undefined) {
    assertPointer(pluginId, protocol.detection?.code, `${path}.detection.code`);
    // Optional: nothing reads the score, so a service that reports none
    // declares detection with a code and nothing else.
    assertPointer(
      pluginId,
      protocol.detection?.confidence,
      `${path}.detection.confidence`,
      false
    );
  }

  if (protocol.probe !== undefined) {
    assertNonEmptyString(pluginId, protocol.probe?.path, `${path}.probe.path`);
    assertPointer(pluginId, protocol.probe?.list, `${path}.probe.list`);
    const codes = protocol.probe?.languageCode;
    if (!Array.isArray(codes) || codes.length === 0) {
      throw new PluginValidationError(
        pluginId,
        `${path}.probe.languageCode must be a non-empty array of pointers`
      );
    }
    for (const [i, pointer] of codes.entries()) {
      assertPointer(pluginId, pointer, `${path}.probe.languageCode[${i}]`);
    }
  }
}

function validateNoteExporter(
  pluginId: string,
  exporter: PluginNoteExporterContribution,
  path: string,
  pluginNoteKindIds: Set<string>,
  nativeToolIds: Set<string>,
  permissions: Set<PluginPermission>
): void {
  assertSlug(pluginId, exporter?.id, `${path}.id`);
  assertI18nKey(pluginId, exporter?.labelKey, `${path}.labelKey`);
  if (
    typeof exporter.noteKind !== 'string' ||
    (!BUILT_IN_NOTE_KINDS.has(exporter.noteKind) &&
      !pluginNoteKindIds.has(exporter.noteKind))
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.noteKind ("${String(exporter.noteKind)}") must be a built-in note kind or a note kind declared by this plugin`
    );
  }
  if (!NOTE_EXPORT_FORMATS.has(exporter.format)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.format ("${String(exporter.format)}") is not supported`
    );
  }
  if (
    typeof exporter.export !== 'string' ||
    !EXPORT_NAME_RE.test(exporter.export)
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.export must be a backend script export name (letters, digits, underscore)`
    );
  }
  if (exporter.requiresNativeTool !== undefined) {
    if (typeof exporter.requiresNativeTool !== 'string') {
      throw new PluginValidationError(
        pluginId,
        `${path}.requiresNativeTool must be a string`
      );
    }
    if (!nativeToolIds.has(exporter.requiresNativeTool)) {
      throw new PluginValidationError(
        pluginId,
        `${path}.requiresNativeTool references undeclared native tool "${exporter.requiresNativeTool}"`
      );
    }
    if (!permissions.has('nativeTools.runDeclared')) {
      throw new PluginValidationError(
        pluginId,
        `${path}.requiresNativeTool requires the "nativeTools.runDeclared" permission`
      );
    }
  }
}

function validateSetting(
  pluginId: string,
  s: PluginSetting,
  path: string
): void {
  assertSlug(pluginId, s?.id, `${path}.id`);
  assertI18nKey(pluginId, s?.labelKey, `${path}.labelKey`);
  if (s.descriptionKey !== undefined) {
    assertI18nKey(pluginId, s.descriptionKey, `${path}.descriptionKey`);
  }
  if (s.scope !== 'V' && s.scope !== 'D') {
    throw new PluginValidationError(
      pluginId,
      `${path}.scope must be "V" or "D"`
    );
  }
  if (!SETTING_TYPES.has(s.type)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.type ("${String(s.type)}") is not a supported setting type`
    );
  }
  // A secret never syncs or leaves the device, as `Manifest::parse` checks.
  if (s.type === 'secret' && s.scope !== 'D') {
    throw new PluginValidationError(
      pluginId,
      `${path} is a secret and needs scope "D"`
    );
  }
  if (s.type === 'select' || s.type === 'radio') {
    if (!Array.isArray(s.options) || s.options.length === 0) {
      throw new PluginValidationError(
        pluginId,
        `${path} is a ${s.type} and must list at least one option`
      );
    }
  }
  for (const bound of ['min', 'max', 'step'] as const) {
    if (s[bound] !== undefined && !Number.isFinite(s[bound])) {
      throw new PluginValidationError(
        pluginId,
        `${path}.${bound} must be a number`
      );
    }
  }
  if (s.optionLabelKeys !== undefined) {
    if (!s.optionLabelKeys || typeof s.optionLabelKeys !== 'object') {
      throw new PluginValidationError(
        pluginId,
        `${path}.optionLabelKeys must be an object`
      );
    }
    const options = new Set(s.options ?? []);
    for (const [option, key] of Object.entries(s.optionLabelKeys)) {
      if (!options.has(option)) {
        throw new PluginValidationError(
          pluginId,
          `${path}.optionLabelKeys.${option} must match one of the setting options`
        );
      }
      assertI18nKey(pluginId, key, `${path}.optionLabelKeys.${option}`);
    }
  }
}

function validateSettingsContribution(
  pluginId: string,
  c: PluginSettingsContribution,
  path: string,
  seenSettingIds: Set<string>
): void {
  assertSlug(pluginId, c?.sectionId, `${path}.sectionId`);
  assertI18nKey(pluginId, c?.titleKey, `${path}.titleKey`);
  if (!Array.isArray(c.settings) || c.settings.length === 0) {
    throw new PluginValidationError(
      pluginId,
      `${path}.settings must be a non-empty array`
    );
  }
  for (const [i, s] of c.settings.entries()) {
    validateSetting(pluginId, s, `${path}.settings[${i}]`);
    // Setting ids are unique across the *whole plugin*, not just the section,
    // because they map onto a flat `plugins.<pluginId>.<settingId>` key space.
    if (seenSettingIds.has(s.id)) {
      throw new PluginValidationError(
        pluginId,
        `duplicate setting id "${s.id}" across the plugin's settings`
      );
    }
    seenSettingIds.add(s.id);
  }
}

function validateArtifact(
  pluginId: string,
  a: PluginArtifactContribution,
  path: string
): void {
  assertSlug(pluginId, a?.id, `${path}.id`);
  if (!ARTIFACT_KINDS.has(a.kind)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.kind ("${String(a.kind)}") is not supported`
    );
  }
  assertNonEmptyString(pluginId, a.version, `${path}.version`);
  assertNonEmptyString(pluginId, a.url, `${path}.url`);
  let parsed: URL;
  try {
    parsed = new URL(a.url);
  } catch {
    throw new PluginValidationError(
      pluginId,
      `${path}.url must be a valid URL`
    );
  }
  if (parsed.protocol !== 'https:') {
    throw new PluginValidationError(pluginId, `${path}.url must use HTTPS`);
  }
  assertNonEmptyString(pluginId, a.sha256, `${path}.sha256`);
  if (!SHA256_HEX_RE.test(a.sha256)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.sha256 must be a lowercase SHA-256 hex digest`
    );
  }
  assertNonEmptyString(pluginId, a.fileName, `${path}.fileName`);
  if (!SAFE_ARTIFACT_FILE_RE.test(a.fileName)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.fileName must be a safe filename without path separators`
    );
  }
  if (
    a.sizeBytes !== undefined &&
    (!Number.isFinite(a.sizeBytes) || a.sizeBytes <= 0)
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.sizeBytes must be a positive finite number`
    );
  }
}

function validateNativeTool(
  pluginId: string,
  t: PluginNativeToolContribution,
  path: string
): void {
  assertSlug(pluginId, t?.id, `${path}.id`);
  assertNonEmptyString(pluginId, t.binaryName, `${path}.binaryName`);
  if (
    t.binaryName.includes('/') ||
    t.binaryName.includes('\\') ||
    t.binaryName.includes('..') ||
    !SAFE_BINARY_NAME_RE.test(t.binaryName)
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.binaryName must be an executable basename resolved from PATH`
    );
  }
  if (t.descriptionKey !== undefined) {
    assertI18nKey(pluginId, t.descriptionKey, `${path}.descriptionKey`);
  }
}

// The iframe/control URL templates a preview service declares MUST target only
// loopback — a plugin must never be able to point the note's preview iframe at
// an arbitrary remote origin. The host substitutes the {…Port} placeholder.
const SAFE_SERVICE_DATA_URL_RE =
  /^http:\/\/(127\.0\.0\.1|localhost):\{dataPort\}(\/[\w\-./]*)?$/;
const SAFE_SERVICE_CONTROL_URL_RE =
  /^ws:\/\/(127\.0\.0\.1|localhost):\{controlPort\}(\/[\w\-./]*)?$/;
const SAFE_SERVICE_EXT_RE = /^[a-z0-9]{1,16}$/i;

function validateNativeService(
  pluginId: string,
  s: PluginNativeServiceContribution,
  path: string
): void {
  assertSlug(pluginId, s?.id, `${path}.id`);
  assertNonEmptyString(pluginId, s.binaryName, `${path}.binaryName`);
  if (
    s.binaryName.includes('/') ||
    s.binaryName.includes('\\') ||
    s.binaryName.includes('..') ||
    !SAFE_BINARY_NAME_RE.test(s.binaryName)
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.binaryName must be an executable basename resolved from PATH`
    );
  }
  if (!Array.isArray(s.args)) {
    throw new PluginValidationError(pluginId, `${path}.args must be an array`);
  }
  for (const [i, arg] of s.args.entries()) {
    assertNonEmptyString(pluginId, arg, `${path}.args[${i}]`);
  }
  if (
    typeof s.dataUrl !== 'string' ||
    !SAFE_SERVICE_DATA_URL_RE.test(s.dataUrl)
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.dataUrl must be a loopback http URL template like "http://127.0.0.1:{dataPort}"`
    );
  }
  if (
    typeof s.controlUrl !== 'string' ||
    !SAFE_SERVICE_CONTROL_URL_RE.test(s.controlUrl)
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.controlUrl must be a loopback ws URL template like "ws://127.0.0.1:{controlPort}"`
    );
  }
  if (
    s.inputExtension !== undefined &&
    (typeof s.inputExtension !== 'string' ||
      !SAFE_SERVICE_EXT_RE.test(s.inputExtension))
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.inputExtension must be a short alphanumeric extension`
    );
  }
  if (s.previewIframe !== undefined) {
    if (!s.previewIframe || typeof s.previewIframe !== 'object') {
      throw new PluginValidationError(
        pluginId,
        `${path}.previewIframe must be an object`
      );
    }
    if (
      s.previewIframe.mode !== 'direct' &&
      s.previewIframe.mode !== 'themed'
    ) {
      throw new PluginValidationError(
        pluginId,
        `${path}.previewIframe.mode must be "direct" or "themed"`
      );
    }
    if (s.previewIframe.css !== undefined) {
      if (s.previewIframe.mode !== 'themed') {
        throw new PluginValidationError(
          pluginId,
          `${path}.previewIframe.css is only allowed when mode is "themed"`
        );
      }
      assertNonEmptyString(
        pluginId,
        s.previewIframe.css,
        `${path}.previewIframe.css`
      );
      if (!SAFE_CSS_PATH_RE.test(s.previewIframe.css)) {
        throw new PluginValidationError(
          pluginId,
          `${path}.previewIframe.css ("${s.previewIframe.css}") must be a safe relative .css path inside the plugin dir`
        );
      }
    }
    if (s.previewIframe.socketRewritePort !== undefined) {
      if (s.previewIframe.mode !== 'themed') {
        throw new PluginValidationError(
          pluginId,
          `${path}.previewIframe.socketRewritePort is only allowed when mode is "themed"`
        );
      }
      const port = s.previewIframe.socketRewritePort;
      if (
        typeof port !== 'number' ||
        !Number.isInteger(port) ||
        port < 1 ||
        port > 65535
      ) {
        throw new PluginValidationError(
          pluginId,
          `${path}.previewIframe.socketRewritePort must be an integer between 1 and 65535`
        );
      }
    }
  }
  if (s.descriptionKey !== undefined) {
    assertI18nKey(pluginId, s.descriptionKey, `${path}.descriptionKey`);
  }
  if (
    s.protocol?.jumpEvent !== undefined &&
    typeof s.protocol.jumpEvent !== 'string'
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.protocol.jumpEvent must be a string`
    );
  }
}

function assertExportName(
  pluginId: string,
  value: unknown,
  path: string
): void {
  if (typeof value !== 'string' || !EXPORT_NAME_RE.test(value)) {
    throw new PluginValidationError(
      pluginId,
      `${path} must be a backend script export name (letters, digits, underscore)`
    );
  }
}

function assertSvgPath(pluginId: string, value: unknown, path: string): void {
  assertNonEmptyString(pluginId, value, path);
  if (!SAFE_SVG_PATH_RE.test(value as string)) {
    throw new PluginValidationError(
      pluginId,
      `${path} ("${String(value)}") must be a safe relative .svg path inside the plugin dir (no "..", absolute paths, or "\\\\")`
    );
  }
}

function validateSidebarView(
  pluginId: string,
  v: PluginSidebarViewContribution,
  path: string
): void {
  assertSlug(pluginId, v?.id, `${path}.id`);
  assertI18nKey(pluginId, v.labelKey, `${path}.labelKey`);
  assertSvgPath(pluginId, v.icon, `${path}.icon`);
  if (
    v.followsOpenNote !== undefined &&
    typeof v.followsOpenNote !== 'boolean'
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.followsOpenNote must be true or false`
    );
  }
  if (v.actions !== undefined && !Array.isArray(v.actions)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.actions must be an array`
    );
  }
  const seen = new Set<string>();
  for (const [i, action] of (v.actions ?? []).entries()) {
    assertSlug(pluginId, action?.id, `${path}.actions[${i}].id`);
    assertI18nKey(pluginId, action.labelKey, `${path}.actions[${i}].labelKey`);
    assertSvgPath(pluginId, action.icon, `${path}.actions[${i}].icon`);
    if (action.inline !== undefined && typeof action.inline !== 'boolean') {
      throw new PluginValidationError(
        pluginId,
        `${path}.actions[${i}].inline must be true or false`
      );
    }
    if (seen.has(action.id)) {
      throw new PluginValidationError(
        pluginId,
        `duplicate sidebar view action id "${action.id}"`
      );
    }
    seen.add(action.id);
  }
  validateSidebarViewRender(pluginId, v.render, `${path}.render`);
}

function validateTabView(
  pluginId: string,
  v: PluginTabViewContribution,
  path: string
): void {
  assertSlug(pluginId, v?.id, `${path}.id`);
  assertI18nKey(pluginId, v.labelKey, `${path}.labelKey`);
  assertSvgPath(pluginId, v.icon, `${path}.icon`);
  validateSidebarViewRender(pluginId, v.render, `${path}.render`);
}

function validateSidebarViewRender(
  pluginId: string,
  render: unknown,
  path: string
): void {
  const r = render as Record<string, unknown> | null;
  if (r?.type === 'schema') {
    assertExportName(pluginId, r.render, `${path}.render`);
    assertExportName(pluginId, r.onEvent, `${path}.onEvent`);
    return;
  }
  throw new PluginValidationError(
    pluginId,
    `${path}.type ("${String(r?.type)}") is not a supported view renderer`
  );
}

function validateCommand(
  pluginId: string,
  c: PluginCommandContribution,
  path: string,
  templateIds: Set<string>
): void {
  assertSlug(pluginId, c?.id, `${path}.id`);
  assertI18nKey(pluginId, c?.labelKey, `${path}.labelKey`);
  if (
    c.defaultBinding !== undefined &&
    c.defaultBinding !== null &&
    typeof c.defaultBinding !== 'string'
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.defaultBinding must be a string or null`
    );
  }
  if (c.action?.type === 'script') {
    assertExportName(pluginId, c.action.export, `${path}.action.export`);
    return;
  }
  if (c.action?.type !== 'createTemplateNote') {
    throw new PluginValidationError(
      pluginId,
      `${path}.action.type ("${String((c.action as { type?: unknown } | undefined)?.type)}") is not a supported command action`
    );
  }
  assertSlug(pluginId, c.action.templateId, `${path}.action.templateId`);
  if (!templateIds.has(c.action.templateId)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.action references template "${c.action.templateId}", which this plugin does not contribute`
    );
  }
}

function validateDocSection(
  pluginId: string,
  d: PluginDocSection,
  path: string
): void {
  assertNonEmptyString(pluginId, d?.file, `${path}.file`);
  if (!SAFE_DOC_PATH_RE.test(d.file)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.file ("${d.file}") must be a safe relative .md path inside the plugin dir (no "..", absolute paths, or "\\\\")`
    );
  }
}

const TOOLBAR_LOCATIONS = new Set<PluginToolbarLocation>(
  PLUGIN_TOOLBAR_LOCATIONS
);
const EDITOR_TOOLBAR_ITEMS = new Set<string>(PLUGIN_EDITOR_TOOLBAR_ITEMS);

function validateToolbarButton(
  pluginId: string,
  b: PluginToolbarButton,
  path: string,
  pluginLocalNoteKindIds: Set<string>,
  settings: readonly PluginSetting[],
  permissions: readonly PluginPermission[]
): void {
  assertSlug(pluginId, b?.id, `${path}.id`);
  if (!TOOLBAR_LOCATIONS.has(b?.location)) {
    throw new PluginValidationError(
      pluginId,
      `${path}.location ("${String(b?.location)}") is not a supported toolbar location`
    );
  }
  if (b.location === 'note-editor') {
    const localNoteKind = b.noteKind;
    assertSlug(pluginId, localNoteKind, `${path}.noteKind`);
    if (!pluginLocalNoteKindIds.has(localNoteKind as string)) {
      throw new PluginValidationError(
        pluginId,
        `${path}.noteKind references "${localNoteKind}", which this plugin does not contribute`
      );
    }
  } else if (b.noteKind !== undefined) {
    throw new PluginValidationError(
      pluginId,
      `${path}.noteKind is only valid for note-editor toolbar buttons`
    );
  }
  if (b.toolbarItem !== undefined) {
    if (b.location !== 'note-editor') {
      throw new PluginValidationError(
        pluginId,
        `${path}.toolbarItem is only valid for note-editor toolbar buttons`
      );
    }
    if (!EDITOR_TOOLBAR_ITEMS.has(b.toolbarItem)) {
      throw new PluginValidationError(
        pluginId,
        `${path}.toolbarItem ("${String(b.toolbarItem)}") is not a supported editor toolbar item`
      );
    }
  }
  if (b.labelKey !== undefined) {
    assertI18nKey(pluginId, b.labelKey, `${path}.labelKey`);
  } else if (b.location !== 'note-editor' || b.toolbarItem === undefined) {
    throw new PluginValidationError(
      pluginId,
      `${path}.labelKey is required unless the note-editor button uses toolbarItem`
    );
  }
  if (b.icon !== undefined) {
    assertNonEmptyString(pluginId, b.icon, `${path}.icon`);
    if (!SAFE_SVG_PATH_RE.test(b.icon)) {
      throw new PluginValidationError(
        pluginId,
        `${path}.icon ("${b.icon}") must be a safe relative .svg path inside the plugin dir (no "..", absolute paths, or "\\\\")`
      );
    }
  } else if (b.location !== 'note-editor' || b.toolbarItem === undefined) {
    throw new PluginValidationError(
      pluginId,
      `${path}.icon is required unless the note-editor button uses toolbarItem`
    );
  }
  if (b.opensMenu !== undefined && typeof b.opensMenu !== 'boolean') {
    throw new PluginValidationError(
      pluginId,
      `${path}.opensMenu must be a boolean`
    );
  }
  if (b.opensMenu && b.action?.type !== 'script') {
    throw new PluginValidationError(
      pluginId,
      `${path}.opensMenu requires a script action`
    );
  }
  if (b.visibleWhen !== undefined) {
    if (b.location !== 'file-tree') {
      throw new PluginValidationError(
        pluginId,
        `${path}.visibleWhen is only supported for file-tree buttons`
      );
    }
    const condition = b.visibleWhen;
    if (
      !condition ||
      typeof condition !== 'object' ||
      Array.isArray(condition) ||
      condition.type !== 'hasMatchingNotes'
    ) {
      throw new PluginValidationError(
        pluginId,
        `${path}.visibleWhen must be a hasMatchingNotes condition`
      );
    }
    if (!permissions.includes('notes.read')) {
      throw new PluginValidationError(
        pluginId,
        `${path}.visibleWhen requires notes.read`
      );
    }
    if (
      condition.folderSetting === undefined &&
      condition.tagSetting === undefined
    ) {
      throw new PluginValidationError(
        pluginId,
        `${path}.visibleWhen requires a source setting`
      );
    }
    for (const [key, type] of [
      ['folderSetting', 'folder'],
      ['tagSetting', 'tag']
    ] as const) {
      const id = condition[key];
      if (id === undefined) continue;
      assertSlug(pluginId, id, `${path}.visibleWhen.${key}`);
      if (
        !settings.some((setting) => setting.id === id && setting.type === type)
      ) {
        throw new PluginValidationError(
          pluginId,
          `${path}.visibleWhen.${key} must reference this plugin's ${type} setting`
        );
      }
    }
  }
  validateToolbarAction(pluginId, b?.action, `${path}.action`, b.location);
}

function validateToolbarAction(
  pluginId: string,
  rawAction: unknown,
  path: string,
  location: PluginToolbarLocation
): void {
  if (!rawAction || typeof rawAction !== 'object') {
    throw new PluginValidationError(pluginId, `${path} must be an object`);
  }
  const action = rawAction as PluginToolbarButton['action'];
  const actionType = (rawAction as Record<string, unknown>).type;
  if (
    actionType !== 'script' &&
    actionType !== 'insertText' &&
    actionType !== 'wrapSelection'
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.type ("${String(actionType)}") is not a supported toolbar action`
    );
  }
  if (action.type === 'script') {
    assertExportName(pluginId, action.export, `${path}.export`);
    return;
  }
  if (location !== 'note-editor') {
    throw new PluginValidationError(
      pluginId,
      `${path}.type "${action.type}" is only valid for note-editor toolbar buttons`
    );
  }
  validateSourceEditAction(pluginId, action, path);
}

function validateSourceEditAction(
  pluginId: string,
  action: PluginSourceEditAction,
  path: string
): void {
  if (action.type === 'insertText') {
    if (typeof action.text !== 'string') {
      throw new PluginValidationError(
        pluginId,
        `${path}.text must be a string`
      );
    }
    if (
      action.cursorOffset !== undefined &&
      (!Number.isFinite(action.cursorOffset) || action.cursorOffset < 0)
    ) {
      throw new PluginValidationError(
        pluginId,
        `${path}.cursorOffset must be a non-negative finite number`
      );
    }
    return;
  }
  if (typeof action.before !== 'string' || typeof action.after !== 'string') {
    throw new PluginValidationError(
      pluginId,
      `${path}.before and ${path}.after must be strings`
    );
  }
  if (
    action.placeholder !== undefined &&
    typeof action.placeholder !== 'string'
  ) {
    throw new PluginValidationError(
      pluginId,
      `${path}.placeholder must be a string`
    );
  }
}

/**
 * Validate a manifest end-to-end. Returns the same object (typed) on success;
 * throws {@link PluginValidationError} on the first problem. Pure — it never
 * touches the registry, so the loader can validate before committing anything.
 */
export function validateManifest(input: unknown): PluginManifest {
  if (!input || typeof input !== 'object') {
    throw new PluginValidationError('<unknown>', 'manifest must be an object');
  }
  const m = input as Partial<PluginManifest>;
  if (!isValidPluginId(m.id)) {
    throw new PluginValidationError(
      typeof m.id === 'string' ? m.id : '<unknown>',
      `manifest.id ("${String(m.id)}") must be a stable, dotted, lowercase id (e.g. "com.author.plugin")`
    );
  }
  const pluginId = m.id;

  // The schema version is checked before anything else. Without it there is no
  // way to tell a manifest written for a different app version from one that is
  // simply malformed, and the error a plugin author sees should say which.
  if (
    typeof m.manifestVersion !== 'number' ||
    !Number.isInteger(m.manifestVersion) ||
    m.manifestVersion < 1
  ) {
    throw new PluginValidationError(
      pluginId,
      `manifest.manifestVersion must be a positive integer (this app writes ${CURRENT_MANIFEST_VERSION})`
    );
  }
  if (m.manifestVersion > CURRENT_MANIFEST_VERSION) {
    throw new PluginValidationError(
      pluginId,
      `manifest.manifestVersion ${m.manifestVersion} is newer than this app understands (${CURRENT_MANIFEST_VERSION}); update the app`
    );
  }
  if (m.manifestVersion < CURRENT_MANIFEST_VERSION) {
    throw new PluginValidationError(
      pluginId,
      `manifest.manifestVersion ${m.manifestVersion} is no longer supported; update the plugin to version ${CURRENT_MANIFEST_VERSION}`
    );
  }
  if (m.minAppVersion !== undefined) {
    assertNonEmptyString(pluginId, m.minAppVersion, 'manifest.minAppVersion');
    if (!SEMVER_RE.test(m.minAppVersion)) {
      throw new PluginValidationError(
        pluginId,
        `manifest.minAppVersion ("${m.minAppVersion}") must be a major.minor.patch version`
      );
    }
    if (compareVersions(appVersion(), m.minAppVersion) < 0) {
      throw new PluginValidationError(
        pluginId,
        `needs app version ${m.minAppVersion} or newer (this app is ${appVersion()})`
      );
    }
  }

  assertNonEmptyString(pluginId, m.name, 'manifest.name');
  assertNonEmptyString(pluginId, m.version, 'manifest.version');
  if (m.author !== undefined) {
    assertNonEmptyString(pluginId, m.author, 'manifest.author');
  }
  if (
    m.enabledByDefault !== undefined &&
    typeof m.enabledByDefault !== 'boolean'
  ) {
    throw new PluginValidationError(
      pluginId,
      'manifest.enabledByDefault must be a boolean'
    );
  }
  if (m.descriptionKey !== undefined) {
    assertI18nKey(pluginId, m.descriptionKey, 'manifest.descriptionKey');
  }
  if (m.icon !== undefined) {
    assertNonEmptyString(pluginId, m.icon, 'manifest.icon');
    if (!SAFE_SVG_PATH_RE.test(m.icon)) {
      throw new PluginValidationError(
        pluginId,
        `manifest.icon ("${m.icon}") must be a safe relative .svg path inside the plugin dir (no "..", absolute paths, or "\\")`
      );
    }
  }

  // Runtimes are explicit: purely declarative `manifest-only`, or sandboxed
  // backend code as a WebAssembly component (`wasm`). Anything else is refused
  // rather than loaded half-supported.
  if (m.runtime !== 'manifest-only' && m.runtime !== 'wasm') {
    throw new PluginValidationError(
      pluginId,
      `manifest.runtime ("${String(m.runtime)}") is unsupported; expected "manifest-only" or "wasm"`
    );
  }
  if (m.runtime === 'wasm') {
    assertNonEmptyString(pluginId, m.entry, 'manifest.entry');
    // The backend reads `<pluginDir>/<entry>`, so entry must be a safe relative
    // filename — no separators, no traversal, and the `.wasm` extension.
    if (!SAFE_ENTRY_RE.test(m.entry)) {
      throw new PluginValidationError(
        pluginId,
        `manifest.entry ("${m.entry}") must be a plain .wasm filename inside the plugin dir (no "/", "\\\\" or "..")`
      );
    }
  } else if (m.entry !== undefined) {
    // A declarative plugin has nothing to run; a stray entry is a mistake worth
    // surfacing rather than silently ignoring.
    throw new PluginValidationError(
      pluginId,
      'manifest.entry is only valid for a scripted runtime ("wasm")'
    );
  }

  if (m.limits !== undefined) {
    if (!m.limits || typeof m.limits !== 'object' || Array.isArray(m.limits)) {
      throw new PluginValidationError(
        pluginId,
        'manifest.limits must be an object'
      );
    }
    const limits = m.limits as Record<string, unknown>;
    for (const key of ['memoryBytes', 'timeoutMs']) {
      if (limits[key] === undefined) continue;
      if (
        typeof limits[key] !== 'number' ||
        !Number.isFinite(limits[key]) ||
        limits[key] <= 0
      ) {
        throw new PluginValidationError(
          pluginId,
          `manifest.limits.${key} must be a positive finite number`
        );
      }
    }
  }

  if (!Array.isArray(m.permissions)) {
    throw new PluginValidationError(
      pluginId,
      'manifest.permissions must be an array'
    );
  }
  for (const p of m.permissions) {
    if (!KNOWN_PLUGIN_PERMISSIONS.includes(p as PluginPermission)) {
      throw new PluginValidationError(
        pluginId,
        `manifest.permissions lists unknown permission "${String(p)}"; it may be from a newer app version`
      );
    }
  }
  const permissions = new Set(m.permissions);

  const contributes = m.contributes;
  if (!contributes || typeof contributes !== 'object') {
    throw new PluginValidationError(
      pluginId,
      'manifest.contributes must be an object'
    );
  }

  // Forward compatibility, stated once so it is a rule rather than an accident:
  //
  //   - an unknown *contribution* is dropped with a warning. It is additive by
  //     construction, so ignoring it costs the user one feature of one plugin
  //     and the rest of the plugin still works.
  //   - an unknown *permission* is fatal (above). Silently ignoring one would
  //     load a plugin under a narrower grant than it was written for, and it
  //     would fail somewhere later with no trace back to the cause.
  for (const key of Object.keys(contributes)) {
    if (key in CONTRIBUTION_POINTS) continue;
    console.warn(
      `[plugins] ${pluginId}: ignoring unknown contribution "${key}" — it may be from a newer app version`
    );
    delete (contributes as Record<string, unknown>)[key];
  }

  function contributionList<T>(
    value: T[] | null | undefined,
    point: string
  ): T[] {
    const list = value ?? [];
    if (!Array.isArray(list)) {
      throw new PluginValidationError(
        pluginId,
        `manifest.contributes.${point} must be an array`
      );
    }
    return list;
  }

  function claimId(seen: Set<string>, id: string, label: string): void {
    if (seen.has(id)) {
      throw new PluginValidationError(pluginId, `duplicate ${label} "${id}"`);
    }
    seen.add(id);
  }

  // ---- Artifacts -------------------------------------------------------
  const artifacts = contributionList(contributes.artifacts, 'artifacts');
  const seenArtifactIds = new Set<string>();
  for (const [i, artifact] of artifacts.entries()) {
    validateArtifact(pluginId, artifact, `artifacts[${i}]`);
    claimId(seenArtifactIds, artifact.id, 'artifact id');
  }

  // ---- Native tools ----------------------------------------------------
  const nativeTools = contributionList(contributes.nativeTools, 'nativeTools');
  const seenNativeToolIds = new Set<string>();
  for (const [i, tool] of nativeTools.entries()) {
    validateNativeTool(pluginId, tool, `nativeTools[${i}]`);
    claimId(seenNativeToolIds, tool.id, 'native tool id');
  }

  // ---- Note events -----------------------------------------------------
  // Mirrors `Manifest::parse`, which refuses the same subscriptions. The
  // cursor is kept per export, so two subscriptions may not share one.
  const noteEvents = contributionList(contributes.noteEvents, 'noteEvents');
  const seenEventExports = new Set<string>();
  for (const [i, event] of noteEvents.entries()) {
    const path = `noteEvents[${i}]`;
    if (event?.on !== 'note.changed') {
      throw new PluginValidationError(
        pluginId,
        `${path}.on must be "note.changed"`
      );
    }
    assertExportName(pluginId, event.export, `${path}.export`);
    claimId(seenEventExports, event.export, 'note event export');
    if (
      event.settleMs !== undefined &&
      (!Number.isInteger(event.settleMs) ||
        event.settleMs < 0 ||
        event.settleMs > MAX_SETTLE_MS)
    ) {
      throw new PluginValidationError(
        pluginId,
        `${path}.settleMs must be a whole number from 0 to ${MAX_SETTLE_MS}`
      );
    }
    if (
      event.noteKinds !== undefined &&
      (!Array.isArray(event.noteKinds) ||
        event.noteKinds.length === 0 ||
        event.noteKinds.some((kind) => typeof kind !== 'string' || !kind))
    ) {
      throw new PluginValidationError(
        pluginId,
        `${path}.noteKinds must list note kinds`
      );
    }
  }
  if (noteEvents.length > 0 && !isScriptedRuntime(m.runtime)) {
    throw new PluginValidationError(
      pluginId,
      'contributes noteEvents, which call backend exports and require a scripted runtime ("wasm")'
    );
  }

  // ---- Native services (long-lived preview servers) --------------------
  const nativeServices = contributionList(
    contributes.nativeServices,
    'nativeServices'
  );
  const seenNativeServiceIds = new Set<string>();
  for (const [i, service] of nativeServices.entries()) {
    validateNativeService(pluginId, service, `nativeServices[${i}]`);
    claimId(seenNativeServiceIds, service.id, 'native service id');
  }

  // ---- Source editor language modes -----------------------------------
  const sourceLanguages = contributionList(
    contributes.sourceLanguages,
    'sourceLanguages'
  );
  const seenSourceLanguageIds = new Set<string>();
  for (const [i, language] of sourceLanguages.entries()) {
    validateSourceLanguage(pluginId, language, `sourceLanguages[${i}]`);
    claimId(seenSourceLanguageIds, language.id, 'source language id');
  }

  // ---- Markdown editor extensions --------------------------------------
  const markdownExtensions = contributionList(
    contributes.markdownExtensions,
    'markdownExtensions'
  );
  const seenMarkdownProviders = new Set<string>();
  for (const [i, extension] of markdownExtensions.entries()) {
    const path = `markdownExtensions[${i}]`;
    const provider = extension?.provider;
    if (!provider || typeof provider !== 'object' || provider.type !== 'host') {
      throw new PluginValidationError(
        pluginId,
        `${path}.provider must be { "type": "host", "id": … }`
      );
    }
    if (!MARKDOWN_EXTENSION_HOST_PROVIDERS.has(provider.id)) {
      throw new PluginValidationError(
        pluginId,
        `${path}.provider.id ("${String(provider.id)}") is not a supported host Markdown extension`
      );
    }
    claimId(seenMarkdownProviders, provider.id, 'Markdown extension');
  }

  // ---- Text checkers ---------------------------------------------------
  const textCheckers = contributionList(
    contributes.textCheckers,
    'textCheckers'
  );
  const seenCheckerIds = new Set<string>();
  for (const [i, checker] of textCheckers.entries()) {
    const path = `textCheckers[${i}]`;
    assertSlug(pluginId, checker?.id, `${path}.id`);
    validateCheckerProtocol(pluginId, checker?.protocol, `${path}.protocol`);
    if (
      !Array.isArray(checker.kinds) ||
      checker.kinds.length === 0 ||
      checker.kinds.some((kind: unknown) => !DIAGNOSTIC_KINDS.has(String(kind)))
    ) {
      throw new PluginValidationError(
        pluginId,
        `${path}.kinds must list at least one of spelling, grammar, style`
      );
    }
    // The settings named here are read to build the request, so they must
    // exist as slugs the plugin actually owns.
    assertSlug(pluginId, checker.endpointSetting, `${path}.endpointSetting`);
    for (const [field, value] of [
      ['apiKeySetting', checker.apiKeySetting],
      ['usernameSetting', checker.usernameSetting],
      ['spellingSetting', checker.spellingSetting]
    ] as const) {
      if (value !== undefined) assertSlug(pluginId, value, `${path}.${field}`);
    }
    for (const [field, value] of [
      ['disabledCategories', checker.disabledCategories],
      ['spellingCategories', checker.spellingCategories]
    ] as const) {
      if (value === undefined) continue;
      if (!Array.isArray(value)) {
        throw new PluginValidationError(
          pluginId,
          `${path}.${field} must be an array`
        );
      }
      for (const [j, entry] of value.entries()) {
        assertNonEmptyString(pluginId, entry, `${path}.${field}[${j}]`);
      }
    }
    if (checker.categoryKinds !== undefined) {
      if (
        !checker.categoryKinds ||
        typeof checker.categoryKinds !== 'object' ||
        Array.isArray(checker.categoryKinds)
      ) {
        throw new PluginValidationError(
          pluginId,
          `${path}.categoryKinds must be an object`
        );
      }
      for (const [category, kind] of Object.entries(checker.categoryKinds)) {
        if (!DIAGNOSTIC_KINDS.has(String(kind))) {
          throw new PluginValidationError(
            pluginId,
            `${path}.categoryKinds.${category} ("${String(kind)}") must be spelling, grammar or style`
          );
        }
      }
    }
    if (
      checker.defaultKind !== undefined &&
      !DIAGNOSTIC_KINDS.has(String(checker.defaultKind))
    ) {
      throw new PluginValidationError(
        pluginId,
        `${path}.defaultKind ("${String(checker.defaultKind)}") must be spelling, grammar or style`
      );
    }
    if (checker.labelKey !== undefined) {
      assertI18nKey(pluginId, checker.labelKey, `${path}.labelKey`);
    }
    claimId(seenCheckerIds, checker.id, 'text checker id');
  }

  // ---- Plugin note kinds ----------------------------------------------
  const noteKinds = contributionList(contributes.noteKinds, 'noteKinds');
  const seenNoteKindIds = new Set<string>();
  const pluginNoteKindIds = new Set<string>();
  for (const [i, c] of noteKinds.entries()) {
    const appKind = validateNoteKind(
      pluginId,
      c,
      `noteKinds[${i}]`,
      seenArtifactIds,
      seenNativeToolIds,
      seenNativeServiceIds,
      permissions
    );
    claimId(seenNoteKindIds, c.id, 'note kind id');
    pluginNoteKindIds.add(appKind);
  }
  if (noteKinds.length > 0 && !isScriptedRuntime(m.runtime)) {
    throw new PluginValidationError(
      pluginId,
      'contributes noteKinds, which run backend render exports and require a scripted runtime ("wasm")'
    );
  }

  // ---- Note exporters --------------------------------------------------
  const noteExporters = contributionList(
    contributes.noteExporters,
    'noteExporters'
  );
  const seenNoteExporterIds = new Set<string>();
  for (const [i, exporter] of noteExporters.entries()) {
    validateNoteExporter(
      pluginId,
      exporter,
      `noteExporters[${i}]`,
      pluginNoteKindIds,
      seenNativeToolIds,
      permissions
    );
    claimId(seenNoteExporterIds, exporter.id, 'note exporter id');
  }
  if (noteExporters.length > 0 && !isScriptedRuntime(m.runtime)) {
    throw new PluginValidationError(
      pluginId,
      'contributes noteExporters, which run backend export functions and require a scripted runtime ("wasm")'
    );
  }

  // ---- Templates -------------------------------------------------------
  const templateIds = new Set<string>();
  const templates = contributionList(
    contributes.noteTemplates,
    'noteTemplates'
  );
  for (const [i, t] of templates.entries()) {
    validateTemplate(pluginId, t, `noteTemplates[${i}]`, pluginNoteKindIds);
    claimId(templateIds, t.id, 'template id');
  }
  // A `render` macro is a backend script export, so it only makes sense on a
  // scripted plugin.
  if (
    templates.some((t) => t.render !== undefined) &&
    !isScriptedRuntime(m.runtime)
  ) {
    throw new PluginValidationError(
      pluginId,
      'a template "render" export requires a scripted runtime ("wasm")'
    );
  }

  // ---- Settings --------------------------------------------------------
  const settings = contributionList(contributes.settings, 'settings');
  const seenSettingIds = new Set<string>();
  const seenSectionIds = new Set<string>();
  for (const [i, c] of settings.entries()) {
    validateSettingsContribution(pluginId, c, `settings[${i}]`, seenSettingIds);
    claimId(seenSectionIds, c.sectionId, 'settings section id');
  }
  // The backend reads a checker's key from the sealed secrets, never from
  // the page.
  const secretIds = new Set(
    settings
      .flatMap((c) => c.settings)
      .filter((s) => s.type === 'secret')
      .map((s) => s.id)
  );
  for (const [i, checker] of textCheckers.entries()) {
    if (
      checker.apiKeySetting !== undefined &&
      !secretIds.has(checker.apiKeySetting)
    ) {
      throw new PluginValidationError(
        pluginId,
        `textCheckers[${i}].apiKeySetting must name a secret setting`
      );
    }
  }

  // ---- Network destinations --------------------------------------------
  // Mirrors `Manifest::parse`. Only the user of this device picks where
  // requests go, so the setting is a device text setting without a default.
  if (m.network !== undefined) {
    const destinations = m.network?.destinations;
    if (!Array.isArray(destinations)) {
      throw new PluginValidationError(
        pluginId,
        'manifest.network.destinations must be an array'
      );
    }
    const all = settings.flatMap((c) => c.settings);
    for (const [i, destination] of destinations.entries()) {
      const path = `network.destinations[${i}]`;
      if (!permissions.has('network.settingOrigin')) {
        throw new PluginValidationError(
          pluginId,
          `${path} needs the "network.settingOrigin" permission`
        );
      }
      const setting = all.find((s) => s.id === destination?.setting);
      const reason = !setting
        ? 'names no setting'
        : setting.type !== 'text'
          ? 'must name a text setting'
          : setting.scope !== 'D'
            ? 'must name a setting with scope "D"'
            : setting.default !== undefined
              ? 'must name a setting without a default'
              : undefined;
      if (reason)
        throw new PluginValidationError(pluginId, `${path} ${reason}`);
    }
  }

  // ---- Commands --------------------------------------------------------
  const commands = contributionList(contributes.commands, 'commands');
  const seenCommandIds = new Set<string>();
  for (const [i, c] of commands.entries()) {
    validateCommand(pluginId, c, `commands[${i}]`, templateIds);
    claimId(seenCommandIds, c.id, 'command id');
  }

  if (
    commands.some((c) => c.action.type === 'script') &&
    !isScriptedRuntime(m.runtime)
  ) {
    throw new PluginValidationError(
      pluginId,
      'contributes script commands, which run a backend script export and require a scripted runtime ("wasm")'
    );
  }

  // ---- Sidebar views ---------------------------------------------------
  const sidebarViews = contributionList(
    contributes.sidebarViews,
    'sidebarViews'
  );
  const seenSidebarViewIds = new Set<string>();
  for (const [i, v] of sidebarViews.entries()) {
    validateSidebarView(pluginId, v, `sidebarViews[${i}]`);
    claimId(seenSidebarViewIds, v.id, 'sidebar view id');
  }
  if (sidebarViews.length > 0 && !isScriptedRuntime(m.runtime)) {
    throw new PluginValidationError(
      pluginId,
      'contributes sidebar views, which run backend script exports and require a scripted runtime ("wasm")'
    );
  }

  // ---- Tab views --------------------------------------------------------
  const tabViews = contributionList(contributes.tabViews, 'tabViews');
  const seenTabViewIds = new Set<string>();
  for (const [i, v] of tabViews.entries()) {
    validateTabView(pluginId, v, `tabViews[${i}]`);
    claimId(seenTabViewIds, v.id, 'tab view id');
  }
  if (tabViews.length > 0 && !isScriptedRuntime(m.runtime)) {
    throw new PluginValidationError(
      pluginId,
      'contributes tab views, which run backend script exports and require a scripted runtime ("wasm")'
    );
  }

  // ---- Documentation ---------------------------------------------------
  const documentation = contributionList(
    contributes.documentation,
    'documentation'
  );
  const seenDocFiles = new Set<string>();
  for (const [i, d] of documentation.entries()) {
    validateDocSection(pluginId, d, `documentation[${i}]`);
    claimId(seenDocFiles, d.file, 'documentation file');
  }
  for (const [i, c] of settings.entries()) {
    for (const [j, s] of c.settings.entries()) {
      if (s.docs !== undefined && !seenDocFiles.has(s.docs)) {
        throw new PluginValidationError(
          pluginId,
          `settings[${i}].settings[${j}].docs ("${String(s.docs)}") must name a file in contributes.documentation`
        );
      }
    }
  }

  // ---- Toolbar buttons -------------------------------------------------
  const toolbar = contributionList(contributes.toolbar, 'toolbar');
  const seenToolbarIds = new Set<string>();
  for (const [i, b] of toolbar.entries()) {
    validateToolbarButton(
      pluginId,
      b,
      `toolbar[${i}]`,
      seenNoteKindIds,
      (contributes.settings ?? []).flatMap((section) => section.settings),
      m.permissions
    );
    claimId(seenToolbarIds, b.id, 'toolbar button id');
  }
  // Script toolbar buttons run a backend export on click, so they require a
  // scripted runtime. Host-owned source edits are declarative and need none.
  if (
    toolbar.some((button) => button.action.type === 'script') &&
    !isScriptedRuntime(m.runtime)
  ) {
    throw new PluginValidationError(
      pluginId,
      'contributes toolbar buttons, which run a backend script export and require a scripted runtime ("wasm")'
    );
  }

  // ---- i18n ------------------------------------------------------------
  const i18n = contributes.i18n;
  if (i18n !== undefined) {
    if (!i18n || typeof i18n !== 'object' || Array.isArray(i18n)) {
      throw new PluginValidationError(
        pluginId,
        'manifest.contributes.i18n must be an object keyed by locale'
      );
    }
    for (const [locale, dict] of Object.entries(i18n)) {
      if (!dict || typeof dict !== 'object' || Array.isArray(dict)) {
        throw new PluginValidationError(
          pluginId,
          `manifest.contributes.i18n["${locale}"] must be a string map`
        );
      }
      for (const [key, val] of Object.entries(dict)) {
        if (typeof val !== 'string') {
          throw new PluginValidationError(
            pluginId,
            `manifest.contributes.i18n["${locale}"]["${key}"] must be a string`
          );
        }
      }
    }
    // English is the guaranteed fallback locale (see plugin-i18n.ts); a plugin
    // that ships translations must include it.
    if (!('en' in i18n)) {
      throw new PluginValidationError(
        pluginId,
        'manifest.contributes.i18n must include an "en" bundle as the fallback locale'
      );
    }
  }

  // Contribution points that need a capability say so in one table, so the
  // rule the registry enforces at runtime and the rule the manifest is checked
  // against are the same rule. A manifest may not contribute something it did
  // not ask permission for: the permissions list is what the user is shown at
  // approval, so it has to be complete.
  for (const [point, required] of Object.entries(CONTRIBUTION_POINTS)) {
    if (required === null) continue;
    const declared = (m.contributes as Record<string, unknown> | undefined)?.[
      point
    ];
    if (!Array.isArray(declared) || declared.length === 0) continue;
    if (!permissions.has(required)) {
      throw new PluginValidationError(
        pluginId,
        `contributes ${point} but is missing the "${required}" permission`
      );
    }
  }

  return input as PluginManifest;
}
