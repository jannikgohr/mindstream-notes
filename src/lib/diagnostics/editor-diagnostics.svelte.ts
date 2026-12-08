/**
 * The app's live diagnostics pipeline, wired to settings.
 *
 * A single bus shared by every editor surface and every open note, rather
 * than one per editor. The bus caches by (provider, languages, paragraph
 * text), so sharing it means switching notes — or looking at the same note
 * in Split view, where the WYSIWYG and Source panes check identical text —
 * costs one check rather than two.
 *
 * This is the only module in `$lib/diagnostics` that touches app state; the
 * rest stays free of runes so it can be unit-tested against plain objects.
 */

import { DiagnosticBus } from './bus';
import {
  createSpellcheckProvider,
  SPELLCHECK_PROVIDER_ID
} from './spellcheck-provider';
import type { Diagnostic, DiagnosticProvider, Segment } from './types';
import {
  spellcheckAvailableDictionaries,
  spellcheckReleaseDictionaries,
  spellcheckSuggest,
  spellcheckUnknownWords,
  spellcheckWordChars
} from '$lib/api/spellcheck';
import { rankSuggestions } from './suggestion-rank';
import { isCustomWord } from './custom-dictionary.svelte';
import {
  invalidateDiagnostics,
  subscribeDiagnosticsInvalidated
} from './invalidate';
import { isTauri } from '$lib/api/core';
import { getSettingValue } from '$lib/settings/store.svelte';
import { tUi } from '$lib/settings/i18n.svelte';

const bus = new DiagnosticBus();

bus.register(
  createSpellcheckProvider({
    unknownWords: spellcheckUnknownWords,
    message: () => tUi('language.spellcheck.unknownWord'),
    // Filtered in the frontend, before the word is ever sent for
    // checking, so accepting a word takes effect on the next check with
    // no dictionary reload.
    isIgnored: isCustomWord,
    // Cached rather than fetched per check: it changes only when the
    // language selection or installed set does, both of which already
    // raise an invalidation.
    wordChars: () => wordChars
  })
);

/**
 * Precedence when two providers report the same kind over the same text.
 *
 * The built-in dictionary owns spelling. A grammar service can also report
 * spelling, and showing two squiggles with two different suggestion lists on
 * one word is worse than either alone — so the dictionary is listed first
 * and plugin checkers rank after it.
 */
const PRECEDENCE = [SPELLCHECK_PROVIDER_ID];

/**
 * The characters the enabled dictionaries declare as part of a word.
 *
 * Empty until loaded, which degrades to letters-only tokenization — the
 * behaviour before WORDCHARS was honoured, so a slow or failed load costs
 * accuracy on abbreviations rather than breaking checking outright.
 */
let wordChars = '';

/**
 * Dictionary id -> BCP-47 tag, e.g. `de_DE_frami` -> `de-DE`.
 *
 * Read from the backend catalogue rather than duplicated here: the mapping
 * already exists there, and a second copy would drift the moment a
 * dictionary is added.
 */
let bcp47ById = new Map<string, string>();

/** BCP-47 tags for the languages the user selected, for a network checker. */
export function selectedLanguageTags(): string[] {
  return spellcheckLanguages()
    .map((id) => bcp47ById.get(id))
    .filter((tag): tag is string => tag !== undefined);
}

async function refreshLanguageTags(): Promise<void> {
  try {
    const available = await spellcheckAvailableDictionaries();
    bcp47ById = new Map(available.map((entry) => [entry.id, entry.bcp47]));
  } catch (err) {
    // Keep the previous mapping rather than dropping every tag: a network
    // checker with slightly stale tags still checks, one with none stops.
    console.warn('[spellcheck] language tags refresh failed', err);
  }
}

async function refreshWordChars(): Promise<void> {
  const languages = spellcheckLanguages();
  if (languages.length === 0) {
    wordChars = '';
    return;
  }
  try {
    wordChars = await spellcheckWordChars(languages);
  } catch (err) {
    // A selected-but-not-installed dictionary is the common cause. Degrades
    // to letters-only tokenization instead of leaving the *previous*
    // selection's word characters in place.
    console.warn('[spellcheck] word characters refresh failed', err);
    wordChars = '';
  }
}

// The cache is keyed by the selected languages, so installing a dictionary
// or accepting a word does not change the key even though it changes the
// answer. Clearing it is just another thing to do on invalidation.
subscribeDiagnosticsInvalidated(() => {
  bus.clearCache();
});

/**
 * Reload everything cached about the dictionary configuration, then tell the
 * surfaces their results are stale.
 *
 * The order is the point. `wordChars` and the BCP-47 map are read DURING a
 * check, and both are fetched from the backend. Refreshing them from inside
 * an invalidation listener meant the re-check those same listeners started
 * ran against the previous selection's word characters, and only whatever
 * got checked after the fetch resolved used the new ones — two notes, or two
 * paragraphs of one note, disagreeing about the same word. Loading first and
 * invalidating afterwards makes the re-check see one configuration.
 *
 * Never rejects: a failed refresh still has to invalidate, or the squiggles
 * on screen keep describing a selection the user has already changed.
 */
export async function reloadSpellcheckConfig(): Promise<void> {
  await Promise.all([refreshWordChars(), refreshLanguageTags()]);
  invalidateDiagnostics();
}

/**
 * App-lifetime watcher: when the spellcheck settings change, reload the
 * configuration and re-check every open surface.
 *
 * One watcher for the whole app rather than an effect per editor. Each
 * mounted editor used to run this itself, which meant the shared bus cache
 * was cleared once per open note on every change — and cleared again by the
 * effect's first run whenever a note was opened, throwing away results for
 * every OTHER note for no reason. Notes that were not open at the time were
 * never the problem; a check they have never run reads the settings when it
 * happens.
 *
 * Returns a stop handle (used by tests and the root layout's teardown).
 */
export function startSpellcheckSettingsWatcher(): () => void {
  return $effect.root(() => {
    let previous: string | null = null;
    $effect(() => {
      // Reading a setting subscribes to the whole values object's keys, so
      // an unrelated setting being written for the first time re-runs this.
      // Compare the configuration itself rather than re-checking the world
      // because some other panel was touched.
      //
      // The spelling owner is part of the configuration for this purpose:
      // a plugin taking spelling over changes who does the work, which is
      // what decides whether the backend needs its dictionaries at all.
      const key = [
        spellcheckEnabled(),
        spellcheckLanguages().join(','),
        spellingOwner()?.id ?? ''
      ].join(':');
      if (key === previous) return;
      previous = key;
      // The first run is startup, where this is the initial load of
      // `wordChars` — nothing has been checked yet, so the invalidation it
      // ends with costs an empty cache clear.
      void reloadSpellcheckConfig();
      // Nothing will ask the dictionary again under this configuration, so
      // hand its memory back now rather than waiting out the backend's
      // idle sweep. Ordering is safe: neither call in
      // `reloadSpellcheckConfig` loads a dictionary — `wordChars` reads the
      // .aff header only — and a re-check that does need one reloads it in
      // ~50 ms.
      if (!builtInDictionaryActive()) void spellcheckReleaseDictionaries();
    });
  });
}

/**
 * Is the built-in dictionary the thing that will actually answer a check?
 *
 * False when the feature is off, when no language is selected, and when a
 * plugin checker owns spelling — in that last case the dictionary is only
 * the offline fallback, and the bus no longer runs it unless the owner
 * leaves a segment unanswered (see `bus.ts`).
 */
export function builtInDictionaryActive(): boolean {
  return (
    spellcheckEnabled() &&
    spellcheckLanguages().length > 0 &&
    spellingOwner() === null
  );
}

export { invalidateDiagnostics, subscribeDiagnosticsInvalidated };

/**
 * Add a provider to the shared bus, returning its unregister function.
 *
 * The seam plugin-contributed checkers come in through. Registering also
 * invalidates: a new checker has an opinion about text already on screen,
 * and nothing in any open document has changed to trigger a redraw.
 */
export function registerProvider(provider: DiagnosticProvider): () => void {
  const off = bus.register(provider);
  invalidateDiagnostics();
  return () => {
    off();
    invalidateDiagnostics();
  };
}

/**
 * Whether the browser's own spellchecker does the checking.
 *
 * True in web builds, which have no backend for the dictionaries. Prose fields
 * there carry `spellcheck="true"`, and the app's checker stays out of the way,
 * so a checker extension such as LanguageTool can work on the same fields.
 * Native builds keep the webview's checker off: it would draw a second set of
 * squiggles beside the app's. `language.spellcheck.enabled` governs both.
 */
export function usesBrowserSpellcheck(): boolean {
  return !isTauri();
}

/** The `spellcheck` attribute for a plain prose field such as a title. */
export function browserSpellcheckEnabled(): boolean {
  return usesBrowserSpellcheck() && spellcheckEnabled();
}

export function spellcheckEnabled(): boolean {
  return (
    (getSettingValue('language.spellcheck.enabled') as boolean | undefined) ??
    true
  );
}

export function spellcheckLanguages(): string[] {
  const value = getSettingValue('language.spellcheck.languages');
  return Array.isArray(value) ? (value as string[]) : [];
}

/**
 * Check a document's segments. Handed to the editor plugins, which own
 * debouncing, cancellation and rendering.
 *
 * Returns nothing when the feature is off, the browser does the checking or
 * no language is selected, so the surfaces do not need to know why there is
 * nothing to draw.
 */
export async function checkSegments(
  segments: Segment[],
  signal: AbortSignal,
  /** Draw what is known so far, so a fast checker is not held up by a slow one. */
  onPartial?: (diagnostics: Diagnostic[]) => void
): Promise<Diagnostic[]> {
  if (usesBrowserSpellcheck() || !spellcheckEnabled()) return [];
  const languages = spellcheckLanguages();
  if (languages.length === 0) return [];

  const current = spellingOwner();
  return bus.check(segments, {
    languages,
    precedence: current ? [current.id, ...PRECEDENCE] : PRECEDENCE,
    // Ownership, not just precedence: two providers reporting spelling
    // would otherwise union into two rankings over the same paragraph.
    owners: current ? { spelling: current.id } : undefined,
    onPartial,
    signal
  });
}

/**
 * Which provider owns spelling, if not the built-in dictionary.
 *
 * Set by `plugin-checkers`, which knows what the enabled plugins claim.
 * Kept here because the bus call is here, and so the rest of the app has
 * one place to ask "who is checking spelling right now?".
 */
let owner = $state<{ id: string; label: string } | null>(null);

export function setSpellingOwner(providerId: string | null, label = ''): void {
  owner = providerId ? { id: providerId, label } : null;
}

/**
 * Who is checking spelling, for the settings UI.
 *
 * Reactive and public because "my spellchecking stopped" is exactly the
 * question a handover makes hard to answer: the dictionary panel looks
 * unchanged while something else has quietly taken the job over.
 */
export function spellingOwner(): { id: string; label: string } | null {
  return owner;
}

/**
 * Corrections for one word, best first.
 *
 * spellbook emits in generation order, which is not relevance order, so the
 * result is re-ranked here — see `suggestion-rank.ts`. Deliberately applied
 * to the dictionary path only: a provider that ships its own `replacements`
 * has already ranked them by information we do not have.
 */
export async function suggestFor(word: string): Promise<string[]> {
  const languages = spellcheckLanguages();
  if (languages.length === 0) return [];
  return rankSuggestions(word, await spellcheckSuggest(languages, word));
}
