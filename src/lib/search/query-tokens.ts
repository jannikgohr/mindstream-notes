/**
 * `type:` and `tag:` words in the search field. A finished one turns into a
 * filter pill; one still being typed drives the completion list. Neither
 * reaches the full-text search.
 */

export type FilterKey = 'type' | 'tag';

const KEYS: FilterKey[] = ['type', 'tag'];
const TOKEN = /^(type|tag):(\S*)$/i;

export interface Word {
  start: number;
  end: number;
  text: string;
}

/** The whitespace-delimited word around `caret`. */
export function wordAt(text: string, caret: number): Word {
  let start = caret;
  while (start > 0 && !/\s/.test(text[start - 1])) start--;
  let end = caret;
  while (end < text.length && !/\s/.test(text[end])) end++;
  return { start, end, text: text.slice(start, end) };
}

export function parseFilterToken(
  word: string
): { key: FilterKey; value: string } | null {
  const m = TOKEN.exec(word);
  return m ? { key: m[1].toLowerCase() as FilterKey, value: m[2] } : null;
}

/** The one filter key `word` has started to spell: `ta` gives `tag:`. */
export function completeFilterKey(word: string): string | null {
  if (!word) return null;
  const lower = word.toLowerCase();
  const keys = KEYS.map((k) => `${k}:`).filter(
    (k) => k.startsWith(lower) && k !== lower
  );
  return keys.length === 1 ? keys[0] : null;
}

/** `text` without its filter words, for the full-text search. */
export function stripFilterTokens(text: string): string {
  return text
    .split(/\s+/)
    .filter((w) => w && !TOKEN.test(w))
    .join(' ');
}

/** `text` with `word` replaced by `insert`, and where the caret lands. */
export function replaceWord(
  text: string,
  word: Word,
  insert: string
): { text: string; caret: number } {
  const before = text.slice(0, word.start);
  const after = text.slice(word.end);
  if (insert)
    return {
      text: before + insert + after,
      caret: before.length + insert.length
    };
  const head = before.replace(/\s+$/, '');
  const tail = after.replace(/^\s+/, '');
  const gap = head && tail ? ' ' : '';
  return { text: head + gap + tail, caret: head.length + gap.length };
}
