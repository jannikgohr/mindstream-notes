/**
 * Folio cores of unmounted tabs, kept so a tab that mounts again keeps its
 * undo history. Folio's history can't be saved: yrs links restored text to
 * its original in memory only. A core is reused only while the stored note
 * holds all of it; a replaced note (a conversion, a Can-view downgrade)
 * frees it, so no discarded text comes back.
 */
import { holds } from '$lib/sync/yjs-undo-snapshot';

export interface ParkedCore {
  encodeUpdate(): Uint8Array;
  free(): void;
}

export const PARKED_CORE_LIMIT = 8;

/** Oldest first. */
const parked = new Map<string, ParkedCore>();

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
    kept = holds(stored, core.encodeUpdate());
  } catch (err) {
    console.warn('[folio] parked core unreadable', err);
  }
  if (kept) return core as T;
  core.free();
  return null;
}

export function freeParkedCore(noteId: string): void {
  const core = parked.get(noteId);
  if (!core) return;
  parked.delete(noteId);
  core.free();
}
