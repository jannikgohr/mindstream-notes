/**
 * What a hibernated Folio tab leaves: its core, so the tab keeps its undo
 * history when it mounts again, and where it was scrolled to. Folio's history can't be saved: yrs links restored text to
 * its original in memory only. A core is reused only while the stored note
 * holds all of it; a replaced note (a conversion, a Can-view downgrade)
 * frees it, so no discarded text comes back.
 */
import { heldBy, holds } from '$lib/sync/held-state';
import type { ScrollAnchor } from './scroll-anchor';

export interface ParkedCore {
  encodeUpdate(): Uint8Array;
  free(): void;
}

export const PARKED_CORE_LIMIT = 8;

/** Oldest first. */
const parked = new Map<string, ParkedCore>();
const scrolls = new Map<string, ScrollAnchor>();

export function parkCore(noteId: string, core: ParkedCore): void {
  const previous = parked.get(noteId);
  parked.delete(noteId);
  if (previous && previous !== core) previous.free();
  parked.set(noteId, core);
  for (const [id, oldest] of parked) {
    if (parked.size <= PARKED_CORE_LIMIT) break;
    parked.delete(id);
    oldest.free();
  }
}

/** The note's parked core if `stored` holds all of it; otherwise frees it. */
export function takeParkedCore<T extends ParkedCore>(
  noteId: string,
  stored: Uint8Array
): T | null {
  const core = parked.get(noteId);
  if (!core) return null;
  parked.delete(noteId);
  let kept = false;
  try {
    kept = holds(stored, heldBy(core.encodeUpdate()));
  } catch (err) {
    console.warn('[folio] parked core unreadable', err);
  }
  if (kept) return core as T;
  core.free();
  return null;
}

export function parkScroll(noteId: string, anchor: ScrollAnchor | null): void {
  if (anchor) scrolls.set(noteId, anchor);
  else scrolls.delete(noteId);
}

export function takeParkedScroll(noteId: string): ScrollAnchor | null {
  const anchor = scrolls.get(noteId) ?? null;
  scrolls.delete(noteId);
  return anchor;
}

/** For a closed tab or a replaced note. */
export function dropParked(noteId: string): void {
  scrolls.delete(noteId);
  const core = parked.get(noteId);
  if (!core) return;
  parked.delete(noteId);
  core.free();
}
