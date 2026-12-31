/**
 * Undo history that outlives its editor.
 *
 * A hidden tab's editor is unmounted, and the worker unloads a window that has
 * been hidden for long (see `webview_memory.rs`). Before that, each editor
 * hands its history over here, and takes it back when it mounts again. For an
 * unloaded window Rust keeps the histories, in memory only, so a quit still
 * starts with empty ones.
 *
 * A browser may discard a hidden tab without another event, and the reload
 * keeps the tab's sessionStorage. So the browser hands the histories over
 * there each time the tab hides.
 *
 * The rules are the same for every editor:
 * - A history comes back while the note still holds all the editor had of it,
 *   so through edits that were added. It is dropped when the note was replaced.
 * - Undo takes back what the user did here and nothing of anybody else. An
 *   editor that cannot say so for a step drops it, and the steps before it.
 * - It ends when the tab closes, or when the kept ones grow over the limit.
 *
 * Folio's history cannot be written down, so its tab parks the whole core
 * (`folio/parked-cores.ts`). Excalidraw gives no access to its history, so a
 * drawing loses it. Keys name the editor and the note, e.g. `markdown:<id>`.
 */

import {
  invokeOrFallback,
  isTauri,
  optionalString,
  assertVoid,
  TauriCommandName
} from '$lib/api/core';
import type { Note } from '$lib/api/notes';
import { holds } from '$lib/sync/held-state';
import { dropParked } from './folio/parked-cores';

const SESSION_KEY = 'mindstream:undo-history';
/** Characters of all kept histories. The oldest go first. */
export const KEPT_UNDO_LIMIT = 16_000_000;

/** A history as its editor hands it over, as JSON. */
export interface UndoCapture<T = unknown> {
  history: T;
  /** What the note held then, by `heldBy`. An editor over plain text has
   *  none. It drops the steps in text that changed, and so all that a
   *  replaced note no longer has. */
  held?: string;
}

type Capture = () => UndoCapture | null;

const editors = new Map<string, Capture>();
const hibernateHooks = new Map<string, Set<() => void>>();
/** The captures of unmounted editors as JSON, oldest first. */
const kept = new Map<string, string>();
let retained: Promise<void> | null = null;

/** Take in, once, what the window handed over before it was unloaded. */
function loadRetained(): Promise<void> {
  retained ??= invokeOrFallback(
    TauriCommandName.TakeUndoHistory,
    undefined,
    async () => sessionStorage.getItem(SESSION_KEY),
    (value) => optionalString(value, 'retained undo history')
  )
    .then((text) => {
      const histories = Object.entries(text ? JSON.parse(text) : {});
      for (const [key, capture] of histories) {
        if (!kept.has(key)) kept.set(key, JSON.stringify(capture));
      }
    })
    .catch((err: unknown) => {
      console.warn('[undo] retained history unavailable', err);
    });
  return retained;
}

/**
 * The history the last editor of this kind left, once. `note` is the note as
 * the new one loaded it. Null when the note was replaced meanwhile. An editor
 * that is no longer `open` once the histories are loaded leaves its own.
 */
export async function takeRetainedUndo<T>(
  key: string,
  note: Pick<Note, 'yrs_state'>,
  open: () => boolean = () => true
): Promise<T | null> {
  await loadRetained();
  if (!open()) return null;
  const text = kept.get(key);
  if (text === undefined) return null;
  kept.delete(key);
  try {
    const { history, held } = JSON.parse(text) as UndoCapture<T>;
    if (held === undefined) return history;
    return holds(new Uint8Array(note.yrs_state), held) ? history : null;
  } catch (err) {
    console.warn(`[undo] kept history of ${key} unreadable`, err);
    return null;
  }
}

function keep(key: string, capture: Capture): void {
  kept.delete(key);
  try {
    const captured = capture();
    if (captured) kept.set(key, JSON.stringify(captured));
  } catch (err) {
    console.warn(`[undo] could not keep ${key}`, err);
  }
  dropOldest(kept);
}

function dropOldest(histories: Map<string, string>): void {
  let size = 0;
  for (const text of histories.values()) size += text.length;
  for (const [oldest, text] of histories) {
    if (size <= KEPT_UNDO_LIMIT) break;
    histories.delete(oldest);
    size -= text.length;
  }
}

/** Keep the history of a note's editors, whose hidden tab is about to
 *  hibernate. They have saved. */
export function stashRetainedUndoForNote(noteId: string): void {
  for (const hook of hibernateHooks.get(noteId) ?? []) hook();
  for (const [key, capture] of editors) {
    if (key.endsWith(`:${noteId}`)) keep(key, capture);
  }
}

/**
 * Tell an editor that its tab is about to hibernate rather than close, for
 * history that can't be captured as JSON. Returns the unregister.
 */
export function onHibernate(noteId: string, hook: () => void): () => void {
  let hooks = hibernateHooks.get(noteId);
  if (!hooks) hibernateHooks.set(noteId, (hooks = new Set()));
  hooks.add(hook);
  return () => {
    hooks.delete(hook);
    if (hooks.size === 0 && hibernateHooks.get(noteId) === hooks)
      hibernateHooks.delete(noteId);
  };
}

/** The note's tab has closed and its editor is unmounted: nothing of its
 *  history comes back when the note is opened again. */
export function endUndoForNote(noteId: string): void {
  dropParked(noteId);
  const drop = () => {
    for (const key of kept.keys()) {
      if (key.endsWith(`:${noteId}`)) kept.delete(key);
    }
  };
  drop();
  // A tab that was never shown since the window came back closes as well.
  void loadRetained().then(drop);
}

/**
 * Hand this editor's history over when its tab hibernates or the window is
 * unloaded. `capture` returns null when there is nothing to keep. Returns the
 * unregister.
 */
export function retainUndoOnUnload(key: string, capture: Capture): () => void {
  editors.set(key, capture);
  return () => {
    if (editors.get(key) === capture) editors.delete(key);
  };
}

/** Before the window is unloaded: give every editor's history to Rust. */
export async function handOverUndoHistories(): Promise<void> {
  // Tabs that never mounted since the last unload still own theirs.
  await loadRetained();
  const histories = new Map(kept);
  for (const [key, capture] of editors) {
    histories.delete(key);
    try {
      const captured = capture();
      if (captured) histories.set(key, JSON.stringify(captured));
    } catch (err) {
      console.warn(`[undo] could not keep ${key}`, err);
    }
  }
  dropOldest(histories);
  const texts = [...histories].map(
    ([key, text]) => `${JSON.stringify(key)}:${text}`
  );
  await invokeOrFallback(
    TauriCommandName.RetainUndoHistory,
    { history: `{${texts.join(',')}}` },
    () => keepInSession(texts),
    (value) => assertVoid(value, 'retain undo history')
  );
}

/** What does not fit goes without its longest histories. */
function keepInSession(texts: string[]): void {
  texts.sort((a, b) => a.length - b.length);
  for (;;) {
    try {
      sessionStorage.setItem(SESSION_KEY, `{${texts.join(',')}}`);
      return;
    } catch (err) {
      if (texts.pop()) continue;
      // An older handoff would otherwise come back after a discard.
      sessionStorage.removeItem(SESSION_KEY);
      throw err;
    }
  }
}

/** In the browser: hand the histories over whenever the tab hides. */
export function retainUndoWhileHidden(): () => void {
  if (isTauri()) return () => {};
  const onVisibility = () => {
    if (document.visibilityState !== 'hidden') return;
    handOverUndoHistories().catch((err: unknown) =>
      console.warn('[undo] could not keep histories for this tab', err)
    );
  };
  document.addEventListener('visibilitychange', onVisibility);
  return () => document.removeEventListener('visibilitychange', onVisibility);
}
