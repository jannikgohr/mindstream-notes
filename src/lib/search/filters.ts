import type { NoteSummary, SearchFilters } from '$lib/api';
import { noteHasTags } from '$lib/stores/tag-filter.svelte';
import { compareLabels } from '$lib/utils';
import type { FilterKey } from './query-tokens';

export type EditedWithin = 'day' | 'week' | 'month';

export interface NoteSearchFilters {
  kinds: string[];
  tags: string[];
  editedWithin: EditedWithin | null;
  favouritesOnly: boolean;
}

export const EMPTY_NOTE_SEARCH_FILTERS: NoteSearchFilters = {
  kinds: [],
  tags: [],
  editedWithin: null,
  favouritesOnly: false
};

const DAY_MS = 24 * 60 * 60 * 1000;
const WINDOW_MS: Record<EditedWithin, number> = {
  day: DAY_MS,
  week: 7 * DAY_MS,
  month: 30 * DAY_MS
};

export function hasActiveNoteSearchFilters(f: NoteSearchFilters): boolean {
  return (
    f.kinds.length > 0 ||
    f.tags.length > 0 ||
    f.editedWithin !== null ||
    f.favouritesOnly
  );
}

/** The chosen filters as a search takes them: plain lists, since a worker
 *  can't be sent Svelte's state proxies. */
export function toSearchFilters(
  f: NoteSearchFilters,
  now: number
): SearchFilters {
  return {
    kinds: [...f.kinds],
    tags: [...f.tags],
    editedAfter: f.editedWithin ? now - WINDOW_MS[f.editedWithin] : null,
    favouritesOnly: f.favouritesOnly
  };
}

/** The storage engine's rule, for notes that are already in memory. */
export function matchesSearchFilters(
  note: NoteSummary,
  f: SearchFilters
): boolean {
  if (f.kinds.length > 0 && !f.kinds.includes(note.note_kind)) return false;
  if (f.favouritesOnly && !note.favourite) return false;
  if (f.tags.length > 0 && !noteHasTags(note.tags, f.tags)) return false;
  return f.editedAfter === null || Date.parse(note.modified) >= f.editedAfter;
}

/** The last edited notes that pass `f`, newest first. */
export function recentNotes(
  notes: Iterable<NoteSummary>,
  f: SearchFilters,
  limit: number
): NoteSummary[] {
  const out: NoteSummary[] = [];
  for (const note of notes) {
    if (!note.trashed && matchesSearchFilters(note, f)) out.push(note);
  }
  return out
    .sort((a, b) => b.modified.localeCompare(a.modified))
    .slice(0, limit);
}

export interface FilterOption {
  key: FilterKey;
  value: string;
  label: string;
  count: number;
}

/** Note kinds in use: built-ins in `order`, then the rest by name. */
export function kindFilterOptions(
  notes: Iterable<NoteSummary>,
  order: readonly string[],
  labelOf: (kind: string) => string | null
): FilterOption[] {
  const counts: Record<string, number> = {};
  for (const note of notes)
    if (!note.trashed)
      counts[note.note_kind] = (counts[note.note_kind] ?? 0) + 1;
  const rest = Object.keys(counts)
    .filter((k) => !order.includes(k))
    .sort();
  const out: FilterOption[] = [];
  for (const kind of [...order.filter((k) => counts[k]), ...rest]) {
    const label = labelOf(kind);
    if (label)
      out.push({ key: 'type', value: kind, label, count: counts[kind] });
  }
  return out;
}

/** Every tag and parent tag in use, most used first, by notes carrying it. */
export function tagFilterOptions(notes: Iterable<NoteSummary>): FilterOption[] {
  // Maps, so tags like `constructor` or `__proto__` count like any other.
  const counts = new Map<string, number>();
  for (const note of notes) {
    if (note.trashed) continue;
    const paths = new Set<string>();
    for (const tag of note.tags) {
      const segments = tag.split('/');
      for (let i = 1; i <= segments.length; i++)
        paths.add(segments.slice(0, i).join('/'));
    }
    for (const path of paths) counts.set(path, (counts.get(path) ?? 0) + 1);
  }
  return [...counts]
    .sort(([a, x], [b, y]) => y - x || compareLabels(a, b))
    .map(([value, count]) => ({
      key: 'tag',
      value,
      label: `#${value}`,
      count
    }));
}

/**
 * Options for what was typed after `key:`, minus those in use. A match at the
 * start beats one after a `/`, which beats one mid-word; within each, the
 * options keep their order (for tags, most used first).
 */
export function suggestFilterValues(
  options: readonly FilterOption[],
  typed: string,
  selected: readonly string[],
  limit: number
): FilterOption[] {
  const needle = typed.toLowerCase();
  const ranked: { option: FilterOption; band: number }[] = [];
  for (const option of options) {
    if (selected.includes(option.value)) continue;
    const band = Math.min(
      matchBand(option.value, needle),
      option.key === 'type' ? matchBand(option.label, needle) : NO_MATCH
    );
    if (band < NO_MATCH) ranked.push({ option, band });
  }
  return ranked
    .sort((a, b) => a.band - b.band)
    .slice(0, limit)
    .map((r) => r.option);
}

const NO_MATCH = 3;

function matchBand(text: string, needle: string): number {
  const lower = text.toLowerCase();
  if (lower.startsWith(needle)) return 0;
  if (lower.includes(`/${needle}`)) return 1;
  return lower.includes(needle) ? 2 : NO_MATCH;
}

/** The option `typed` names exactly, by value or label. */
export function exactFilterValue(
  options: readonly FilterOption[],
  typed: string
): FilterOption | undefined {
  const lower = typed.toLowerCase();
  return options.find(
    (o) => o.value.toLowerCase() === lower || o.label.toLowerCase() === lower
  );
}
