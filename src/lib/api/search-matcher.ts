/**
 * Pure TS port of the Rust search matcher. Two consumers:
 *
 *   1. The browser-fallback mock store — when running `pnpm dev` outside
 *      Tauri there's no Rust binary to call, so we mirror the same logic
 *      against the in-memory note pool.
 *
 *   2. Frontend helpers like `splitByRanges()` for rendering highlight
 *      spans on the dialog list.
 *
 * The Rust side (src-tauri/storage-core/src/search.rs) is the source of
 * truth. Keep this file's behaviour aligned: AND semantics on
 * whitespace-split terms, case-insensitive match, 200-char snippet of the
 * reading text around the first body match. Ranking differs: Rust ranks
 * with the FTS5 index's bm25, which this port has no index for, so it
 * scores +10 per title hit and +1 per body hit. Both put the note with the
 * query as its title first, then the titles that start with it. Rust also
 * matches accents however they are encoded; this port compares the text as
 * it is.
 */

import type { MatchRange, SearchHit } from './search';

const SNIPPET_PRE_CHARS = 40;
const SNIPPET_LEN_CHARS = 200;

export interface MatchableNote {
  title: string;
  body: string;
  tags: string[];
}

export function tokenizeQuery(query: string): string[] {
  return query
    .split(/\s+/)
    .map((t) => t.toLowerCase())
    .filter((t) => t.length > 0);
}

export function findMatches(haystack: string, terms: string[]): MatchRange[] {
  if (terms.length === 0 || haystack.length === 0) return [];
  const lower = haystack.toLowerCase();
  const raw: Array<[number, number]> = [];
  for (const term of terms) {
    if (!term) continue;
    let from = 0;
    while (from < lower.length) {
      const idx = lower.indexOf(term, from);
      if (idx === -1) break;
      raw.push([idx, idx + term.length]);
      from = idx + term.length;
    }
  }
  return mergeRanges(raw);
}

function mergeRanges(raw: Array<[number, number]>): MatchRange[] {
  if (raw.length === 0) return [];
  raw.sort((a, b) => a[0] - b[0]);
  const out: MatchRange[] = [];
  let [cs, ce] = raw[0];
  for (let i = 1; i < raw.length; i++) {
    const [s, e] = raw[i];
    if (s <= ce) {
      if (e > ce) ce = e;
    } else {
      out.push({ start: cs, end: ce });
      cs = s;
      ce = e;
    }
  }
  out.push({ start: cs, end: ce });
  return out;
}

function countMatches(lower: string, term: string): number {
  if (!term) return 0;
  let count = 0;
  let from = 0;
  while (from < lower.length) {
    const idx = lower.indexOf(term, from);
    if (idx === -1) break;
    count += 1;
    from = idx + term.length;
  }
  return count;
}

function collapseWhitespace(s: string): string {
  return s.replace(/\s+/g, ' ').trim();
}

/**
 * Drop HTML comments, and HTML tags outside code. In a fenced block or an
 * inline code span, `<T>` is part of the text. Mirrors
 * `strip_html_outside_code` in src-tauri/storage-core/src/search.rs.
 */
function stripHtmlOutsideCode(body: string): string {
  let fenced = false;
  return body
    .replace(/<!--[\s\S]*?-->/g, ' ')
    .split('\n')
    .map((line) => {
      if (/^[ \t]*(?:```|~~~)/.test(line)) {
        fenced = !fenced;
        return line;
      }
      if (fenced) return line;
      // Every second piece between backticks is an inline code span.
      return line
        .split('`')
        .map((piece, i) =>
          i % 2 === 1 ? piece : piece.replace(/<\/?[a-zA-Z][^>]*>/g, ' ')
        )
        .join('`');
    })
    .join('\n');
}

/**
 * The text a reader sees in `body`, for snippets: block markers and inline
 * emphasis go, link, image and wikilink labels stay, and former lines are
 * joined with " · ". Mirrors `snippet_text`
 * in src-tauri/storage-core/src/search.rs.
 */
export function snippetText(body: string): string {
  return stripHtmlOutsideCode(body)
    .replace(/^[ \t]*(?:```|~~~).*$/gm, ' ')
    .replace(
      /^[ \t]*\|?(?:[ \t]*:?-{3,}:?[ \t]*\|)+[ \t]*(?::?-{3,}:?[ \t]*)?$/gm,
      ' '
    )
    .replace(
      /^[ \t]*(?:>[ \t]?)*(?:#{1,6}[ \t]+|(?:[-*+]|\d+[.)])[ \t]+(?:\[[ xX]\][ \t]+)?)?/gm,
      ''
    )
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(
      /\[\[([^\]|]*)(?:\|([^\]]*))?\]\]/g,
      (_, target: string, alias?: string) => alias ?? target
    )
    .replace(/\*\*|__|~~|`/g, '')
    .replace(/(^|[^\w*])[*_]([^*_\s](?:[^*_]*[^*_\s])?)[*_]/g, '$1$2')
    .replace(/[ \t]*\|[ \t]*/g, ' ')
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean)
    .join(' · ');
}

function buildSnippet(
  body: string,
  terms: string[]
): { snippet: string; matches: MatchRange[] } {
  if (!body) return { snippet: '', matches: [] };
  const bodyLower = body.toLowerCase();
  let firstMatch: number | null = null;
  for (const term of terms) {
    if (!term) continue;
    const idx = bodyLower.indexOf(term);
    if (idx === -1) continue;
    firstMatch = firstMatch === null ? idx : Math.min(firstMatch, idx);
  }
  const start =
    firstMatch === null ? 0 : Math.max(0, firstMatch - SNIPPET_PRE_CHARS);
  const end = Math.min(body.length, start + SNIPPET_LEN_CHARS);

  const rawSnippet = body.slice(start, end);
  const inner = collapseWhitespace(rawSnippet);

  const prefix = start > 0 ? '…' : '';
  const suffix = end < body.length ? '…' : '';
  const innerMatches = findMatches(inner, terms);
  const shifted = innerMatches.map((m) => ({
    start: m.start + prefix.length,
    end: m.end + prefix.length
  }));

  return { snippet: `${prefix}${inner}${suffix}`, matches: shifted };
}

/**
 * Score and rank an iterable of notes against the query. Used both by
 * the mock store and (potentially) any future TS-only search caller.
 */
export function scoreNotes<T extends MatchableNote>(
  notes: T[],
  query: string
): Array<{
  note: T;
  score: number;
  snippet: string;
  titleMatches: MatchRange[];
  snippetMatches: MatchRange[];
}> {
  const terms = tokenizeQuery(query);
  if (terms.length === 0) return [];

  const out: Array<{
    note: T;
    score: number;
    snippet: string;
    titleMatches: MatchRange[];
    snippetMatches: MatchRange[];
  }> = [];

  for (const n of notes) {
    const titleLower = n.title.toLowerCase();
    const bodyLower = n.body.toLowerCase();
    const tagsLower = n.tags.join(' ').toLowerCase();
    const allPresent = terms.every(
      (t) =>
        titleLower.includes(t) || bodyLower.includes(t) || tagsLower.includes(t)
    );
    if (!allPresent) continue;

    const titleMatches = findMatches(n.title, terms);
    const bodyMatchCount = terms.reduce(
      (acc, t) => acc + countMatches(bodyLower, t),
      0
    );
    const score = titleMatches.length * 10 + bodyMatchCount;
    const { snippet, matches } = buildSnippet(snippetText(n.body), terms);
    out.push({
      note: n,
      score,
      snippet,
      titleMatches,
      snippetMatches: matches
    });
  }

  const wanted = terms.join(' ');
  const titleRank = (title: string) => {
    const lower = title.trim().replace(/\s+/g, ' ').toLowerCase();
    return lower === wanted ? 0 : lower.startsWith(wanted) ? 1 : 2;
  };
  out.sort((a, b) => {
    const byTitle = titleRank(a.note.title) - titleRank(b.note.title);
    if (byTitle !== 0) return byTitle;
    if (b.score !== a.score) return b.score - a.score;
    const am = (a.note as unknown as { modified?: string }).modified ?? '';
    const bm = (b.note as unknown as { modified?: string }).modified ?? '';
    return bm.localeCompare(am);
  });

  return out;
}

/**
 * Split a string by match ranges into a list of `{ text, highlight }`
 * segments so the dialog can render highlighted spans without parsing
 * the ranges inline.
 */
export function splitByRanges(
  text: string,
  ranges: MatchRange[]
): Array<{ text: string; highlight: boolean }> {
  if (ranges.length === 0) return [{ text, highlight: false }];
  const out: Array<{ text: string; highlight: boolean }> = [];
  let cursor = 0;
  for (const r of ranges) {
    if (r.start > cursor) {
      out.push({ text: text.slice(cursor, r.start), highlight: false });
    }
    out.push({ text: text.slice(r.start, r.end), highlight: true });
    cursor = r.end;
  }
  if (cursor < text.length) {
    out.push({ text: text.slice(cursor), highlight: false });
  }
  return out;
}

/**
 * Drive a full mock search end-to-end so the in-memory store can reuse
 * the same matching and snippet logic as the Rust side.
 */
export function mockSearchNotes(
  notes: MatchableNote[],
  query: string
): SearchHit[] {
  const ranked = scoreNotes(notes, query);
  return ranked.map((r) => ({
    note: r.note as unknown as SearchHit['note'],
    snippet: r.snippet,
    title_matches: r.titleMatches,
    snippet_matches: r.snippetMatches
  }));
}
