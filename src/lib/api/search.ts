/**
 * Search API. Mirror of src-tauri/src/search/mod.rs.
 *
 * `searchNotes(query, filters, onHits)` returns ranked hits with a body snippet and
 * UTF-16 match ranges for highlight rendering, and hands each batch to
 * `onHits` as it arrives, best first. Native and browser sessions use the
 * shared Rust search. Disposable UI fixtures use the TypeScript matcher over
 * the in-memory store, all at once.
 */

import { Channel } from '@tauri-apps/api/core';
import { browserStorageEnabled } from '../browser/commands';
import {
  assertNumber,
  assertRecord,
  assertString,
  invokeTauri,
  isTauri,
  TauriCommandName
} from './core';
import { mockApi } from './mock-store';
import { parseNoteSummary, type NoteSummary } from './notes';

export interface MatchRange {
  start: number;
  end: number;
}

export interface SearchHit {
  note: NoteSummary;
  snippet: string;
  title_matches: MatchRange[];
  snippet_matches: MatchRange[];
}

/** Which notes to look at, applied before the cap on hits. Mirrors
 *  `SearchFilters` in src-tauri/storage-core/src/search.rs. */
export interface SearchFilters {
  /** Any of these kinds; empty for every kind. */
  kinds: string[];
  /** All of these tags, `work` covering `work/urgent`. */
  tags: string[];
  /** Milliseconds since the Unix epoch. */
  editedAfter: number | null;
  favouritesOnly: boolean;
}

export async function searchNotes(
  query: string,
  filters: SearchFilters,
  onHits?: (hits: SearchHit[]) => void
): Promise<SearchHit[]> {
  const hits: SearchHit[] = [];
  const receive = (batch: unknown) => {
    const parsed = parseSearchHits(batch);
    hits.push(...parsed);
    onHits?.(parsed);
  };
  if (isTauri()) {
    // Channel messages keep their order but can land after the command's
    // response, which says how many hits it sent.
    let failure: unknown;
    let arrived = () => {};
    const channel = new Channel<unknown>((batch) => {
      try {
        receive(batch);
      } catch (error) {
        failure ??= error;
      }
      arrived();
    });
    const sent = assertNumber(
      await invokeTauri<unknown>(TauriCommandName.SearchNotes, {
        query,
        filters,
        onHits: channel
      }),
      'search hit count'
    );
    while (failure === undefined && hits.length < sent)
      await new Promise<void>((resolve) => (arrived = resolve));
    if (failure !== undefined) throw failure;
    return hits;
  }
  if (browserStorageEnabled()) {
    const { searchBrowserNotes } = await import('../browser/vault');
    await searchBrowserNotes(query, filters, receive);
    return hits;
  }
  const all = await mockApi.searchNotes(query, filters);
  if (all.length) onHits?.(all);
  return all;
}

function parseMatchRange(value: unknown): MatchRange {
  const raw = assertRecord(value, 'match range');
  return {
    start: assertNumber(raw.start, 'match range.start'),
    end: assertNumber(raw.end, 'match range.end')
  };
}

function parseMatchRanges(value: unknown, context: string): MatchRange[] {
  if (!Array.isArray(value)) throw new Error(`${context} must be an array`);
  return value.map(parseMatchRange);
}

function parseSearchHit(value: unknown): SearchHit {
  const raw = assertRecord(value, 'search hit');
  return {
    note: parseNoteSummary(raw.note),
    snippet: assertString(raw.snippet, 'search hit.snippet'),
    title_matches: parseMatchRanges(
      raw.title_matches,
      'search hit.title_matches'
    ),
    snippet_matches: parseMatchRanges(
      raw.snippet_matches,
      'search hit.snippet_matches'
    )
  };
}

function parseSearchHits(value: unknown): SearchHit[] {
  if (!Array.isArray(value)) throw new Error('search hits must be an array');
  return value.map(parseSearchHit);
}
