import * as Y from 'yjs';
import { loadNote, type Note } from '$lib/api';
import { listen, TauriEventName } from '$lib/api/events';
import type { CommandError } from '$lib/api/core';

/**
 * Tell an open editor when a sync changed its note underneath it. Every
 * editor needs this: one that keeps showing what it loaded writes that old
 * content back over the other device's edit with its next save.
 *
 * `handle` gets the note as stored now. An editor over a Yjs document
 * applies `yrs_state` to it; one over plain text takes `body`, through
 * `rebaseText` when it has edits of its own that are not saved yet.
 */
export function onRemoteNoteChange(
  noteId: () => string,
  handle: (note: Note) => void | Promise<void>
): () => void {
  let stopped = false;
  let unlisten: (() => void) | undefined;
  void listen(TauriEventName.SyncCompleted, async (payload) => {
    const id = noteId();
    if (stopped || !payload.notes_pulled_ids.includes(id)) return;
    try {
      const note = await loadNote(id);
      if (!stopped && noteId() === id) await handle(note);
    } catch (err) {
      console.warn('[remote-change] could not take in a synced note', err);
    }
  }).then((stop) => {
    if (stopped) stop();
    else unlisten = stop;
  });
  return () => {
    stopped = true;
    unlisten?.();
  };
}

/** A save was refused because the note changed since `base_revision`. */
export function isStaleNote(error: unknown): boolean {
  return (
    typeof error === 'object' &&
    error !== null &&
    (error as CommandError).reason === 'stale_note'
  );
}

/** A save was refused because the note is now of a version this app cannot
 *  write: a newer app converted it. */
export function isNewerVersionRefusal(error: unknown): boolean {
  return (
    typeof error === 'object' &&
    error !== null &&
    (error as CommandError).reason === 'note_schema_unknown'
  );
}

/** The revision of the note an editor last loaded, saved or merged in. */
export interface StoredRevision {
  id: string;
  revision?: number;
}

/**
 * Take in what a save of `sent` stored. Another state coming back means the
 * save was merged with what a sync had stored. The document takes that in
 * before it counts as made from the new revision, or its next save would
 * replace it.
 */
export function takeInSaved(
  doc: Y.Doc,
  sent: number[] | undefined,
  saved: Note,
  origin?: unknown
): StoredRevision {
  if (
    sent &&
    (saved.yrs_state.length !== sent.length ||
      saved.yrs_state.some((byte, i) => byte !== sent[i]))
  ) {
    Y.applyUpdate(doc, new Uint8Array(saved.yrs_state), origin);
  }
  return { id: saved.id, revision: saved.revision };
}

/** The text as lines, each with its line break. */
function lines(text: string): string[] {
  return text.match(/[^\n]*\n|[^\n]+/g) ?? [];
}

/**
 * For each line of `a` that a longest common subsequence pairs with a line
 * of `b`, the index of that line in `b`. Lines the two share at either end
 * are paired without the table, which is as large as what lies between.
 */
function pairLines(a: string[], b: string[]): Map<number, number> {
  const pairs = new Map<number, number>();
  let head = 0;
  while (head < a.length && head < b.length && a[head] === b[head]) {
    pairs.set(head, head);
    head++;
  }
  let tail = 0;
  while (
    tail < a.length - head &&
    tail < b.length - head &&
    a[a.length - 1 - tail] === b[b.length - 1 - tail]
  ) {
    pairs.set(a.length - 1 - tail, b.length - 1 - tail);
    tail++;
  }
  const rows = a.length - head - tail;
  const cols = b.length - head - tail;
  // Beyond this the table would not fit a save's time. The middle then
  // counts as one changed run, which loses no text.
  if (rows === 0 || cols === 0 || rows * cols > 4_000_000) return pairs;
  const width = cols + 1;
  const table = new Uint32Array((rows + 1) * width);
  for (let i = rows - 1; i >= 0; i--) {
    for (let j = cols - 1; j >= 0; j--) {
      table[i * width + j] =
        a[head + i] === b[head + j]
          ? table[(i + 1) * width + j + 1] + 1
          : Math.max(table[(i + 1) * width + j], table[i * width + j + 1]);
    }
  }
  for (let i = 0, j = 0; i < rows && j < cols; ) {
    if (a[head + i] === b[head + j]) pairs.set(head + i++, head + j++);
    else if (table[(i + 1) * width + j] >= table[i * width + j + 1]) i++;
    else j++;
  }
  return pairs;
}

const sameLines = (a: string[], b: string[]) =>
  a.length === b.length && a.every((line, i) => line === b[i]);

/** Lines `start` to `end` of the base, and what one side has in their place. */
interface Hunk {
  start: number;
  end: number;
  lines: string[];
}

/** What `changed` did to `base`, as the runs of lines it replaced. */
function hunks(base: string[], changed: string[]): Hunk[] {
  const pairs = pairLines(base, changed);
  const found: Hunk[] = [];
  let at = 0;
  let atChanged = 0;
  for (let line = 0; line <= base.length; line++) {
    const kept = line < base.length;
    if (kept && !pairs.has(line)) continue;
    const to = kept ? pairs.get(line)! : changed.length;
    if (line > at || to > atChanged) {
      found.push({ start: at, end: line, lines: changed.slice(atChanged, to) });
    }
    at = line + 1;
    atChanged = to + 1;
  }
  return found;
}

/**
 * Two hunks touch the same base lines, or both add lines at the same place.
 * Lines added in front of a line the other side changed touch nothing of it.
 */
const collide = (a: Hunk, b: Hunk) =>
  (a.start < b.end && b.start < a.end) ||
  (a.start === b.start && a.start === a.end && b.start === b.end);

/** Whether `a` comes first in the text: by its place, added lines in front. */
const first = (a: Hunk, b: Hunk) =>
  a.start < b.start || (a.start === b.start && a.end <= b.end);

/** The base lines `start` to `end` with one side's `hunks` applied. */
function applied(base: string[], side: Hunk[], start: number, end: number) {
  const out: string[] = [];
  let at = start;
  for (const hunk of side) {
    out.push(...base.slice(at, hunk.start), ...hunk.lines);
    at = hunk.end;
  }
  out.push(...base.slice(at, end));
  return out;
}

/**
 * Text edited here (`mine`) and elsewhere (`theirs`) from the same `base`,
 * as one text with both edits: a three-way merge by lines. Each side's
 * changes are applied where they are. Where both sides changed the same
 * lines differently, both versions of those lines are kept, theirs first: a
 * repeated line is easier to fix than a missing one.
 */
export function rebaseText(base: string, mine: string, theirs: string): string {
  if (mine === base) return theirs;
  if (theirs === base || theirs === mine) return mine;
  const from = lines(base);
  const here = hunks(from, lines(mine));
  const there = hunks(from, lines(theirs));
  const merged: string[] = [];
  let at = 0;
  let i = 0;
  let j = 0;
  while (i < here.length || j < there.length) {
    const a = here[i];
    const b = there[j];
    if (a && b && collide(a, b)) {
      // Everything of either side that reaches into the same lines.
      const start = Math.min(a.start, b.start);
      let end = Math.max(a.end, b.end);
      const [firstMine, firstTheirs] = [i++, j++];
      for (;;) {
        const span = { start, end, lines: [] };
        if (i < here.length && collide(here[i], span) && here[i].start < end)
          end = Math.max(end, here[i++].end);
        else if (
          j < there.length &&
          collide(there[j], span) &&
          there[j].start < end
        )
          end = Math.max(end, there[j++].end);
        else break;
      }
      const now = applied(from, here.slice(firstMine, i), start, end);
      const their = applied(from, there.slice(firstTheirs, j), start, end);
      merged.push(...from.slice(at, start), ...their);
      if (!sameLines(now, their)) merged.push(...now);
      at = end;
    } else {
      const next = !b || (a && first(a, b)) ? here[i++] : there[j++];
      merged.push(...from.slice(at, next.start), ...next.lines);
      at = next.end;
    }
  }
  merged.push(...from.slice(at));
  return merged.join('');
}
