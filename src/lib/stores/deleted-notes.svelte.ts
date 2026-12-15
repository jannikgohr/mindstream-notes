/**
 * Which note ids are recorded as deleted for good, asked about only for the
 * links on screen. The record can be large in a shared folder, so it never
 * comes whole. Answers hold until the tree reloads.
 */

import { deletedNotesAmong } from '$lib/api';
import { tree } from './tree.svelte';

class DeletedNotes {
  /** Moves when answers arrive, for editors to redraw their links. */
  version = $state(0);
}

export const deletedNotes = new DeletedNotes();

let answeredFor = -1;
let asked = new Set<string>();
let deleted = new Set<string>();
const queued = new Set<string>();
let pending: Promise<void> | null = null;

function forThisTree(): void {
  if (answeredFor === tree.snapshotVersion) return;
  answeredFor = tree.snapshotVersion;
  asked = new Set();
  deleted = new Set();
}

/** Whether `id` is recorded as deleted, or `null` until that is known. */
export function isDeletedNote(id: string): boolean | null {
  // Read so that a component deriving from this hears the answer.
  void deletedNotes.version;
  forThisTree();
  if (asked.has(id)) return deleted.has(id);
  queued.add(id);
  pending ??= Promise.resolve().then(ask);
  return null;
}

async function ask(): Promise<void> {
  const ids = [...queued];
  queued.clear();
  const tree = answeredFor;
  let found: string[] = [];
  try {
    found = await deletedNotesAmong(ids);
  } catch (err) {
    console.warn('[links] deleted notes lookup failed', err);
  }
  pending = null;
  // A tree that reloaded meanwhile asks again, for what it queued since.
  if (answeredFor === tree) {
    for (const id of ids) asked.add(id);
    for (const id of found) deleted.add(id);
    deletedNotes.version++;
  }
  if (queued.size) pending = Promise.resolve().then(ask);
}

/** The answer to the ids asked about so far. */
export function deletedNotesAnswered(): Promise<void> {
  return pending ?? Promise.resolve();
}
