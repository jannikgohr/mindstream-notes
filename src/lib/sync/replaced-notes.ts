/**
 * `sync-completed` → open editors on a note the sync replaced with a copy.
 *
 * A note moved where this device cannot follow, with changes not sent yet,
 * stays as a copy with an id of its own (`claim::keep_as_copy` in Rust).
 * Saves under the old id go to the copy from the moment the event arrives,
 * every editor is saved, and then each shell moves its tab to the copy.
 */

import { isTauri } from '$lib/api/core';
import { listen, TauriEventName, type NoteReplaced } from '$lib/api/events';
import { flushPendingEditorSaves } from '$lib/editor/suspend-flush';
import {
  forgetReplacedNote,
  rememberReplacedNote
} from '$lib/notes/replaced-ids';

type Listener = (replaced: NoteReplaced[]) => void | Promise<void>;
const listeners = new Set<Listener>();
let handoffs: Promise<void> = Promise.resolve();

/** Called once the editors have saved, with what this sync replaced. */
export function onNotesReplaced(listener: Listener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export async function notesReplaced(replaced: NoteReplaced[]): Promise<void> {
  if (replaced.length === 0) return;
  for (const { old_id, new_id } of replaced) {
    rememberReplacedNote(old_id, new_id);
  }
  // A save already on its way to the old id fails. The second flush sends
  // what it held to the copy.
  await flushPendingEditorSaves()
    .catch(() => flushPendingEditorSaves())
    .catch((err) => {
      console.warn('[sync] saving editors before a note copy failed', err);
    });
  for (const listener of [...listeners]) {
    try {
      await listener(replaced);
    } catch (err) {
      console.warn('[sync] moving a tab to a note copy failed', err);
    }
  }
}

export function installReplacedNotesBridge(): () => void {
  if (!isTauri()) return () => {};
  const unlisten = listen(TauriEventName.SyncCompleted, (sync) => {
    // A note a sync brings back under its id is no longer redirected, once
    // the editors that were open on it have moved to its copy. One sync's
    // handoff ends before the next one's starts.
    handoffs = handoffs
      .then(() => notesReplaced(sync.notes_replaced ?? []))
      .then(() => {
        for (const id of sync.notes_pulled_ids) forgetReplacedNote(id);
      });
  });
  return () => {
    void unlisten.then((off) => off());
  };
}
