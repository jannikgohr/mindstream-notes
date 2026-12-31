/**
 * `sync-completed` → open editors on a note the sync replaced with a copy.
 *
 * A note moved where this device cannot follow, with changes not sent yet,
 * stays as a copy with an id of its own (`claim::keep_as_copy` in Rust).
 * Saves under the old id go to the copy from the moment the event arrives,
 * every editor is saved, and then each shell moves its tab to the copy.
 */

import { tick } from 'svelte';
import { isTauri } from '$lib/api/core';
import { browserStorageEnabled } from '$lib/browser/commands';
import { listen, TauriEventName, type NoteReplaced } from '$lib/api/events';
import {
  flushEditorSavesOnce,
  flushPendingEditorSaves
} from '$lib/editor/suspend-flush';
import {
  currentNoteId,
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
  // The bridge registers them when its event arrives. A later event may
  // have redirected the same note since, and stays.
  for (const { old_id, new_id } of replaced) {
    if (currentNoteId(old_id) === old_id) rememberReplacedNote(old_id, new_id);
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
  // An editor that closed for that sends what was typed since. It has to
  // reach the copy before the redirect can end, which must not wait for
  // someone who keeps drawing in another note.
  await tick();
  await flushEditorSavesOnce().catch((err) => {
    console.warn('[sync] saving editors after a note copy failed', err);
  });
}

export function installReplacedNotesBridge(): () => void {
  if (!isTauri() && !browserStorageEnabled()) return () => {};
  let events = 0;
  // The sync event that last redirected each old id.
  const redirectedBy = new Map<string, number>();
  const unlisten = listen(TauriEventName.SyncCompleted, (sync) => {
    const event = ++events;
    const replaced = sync.notes_replaced ?? [];
    // At once: the tree reloads meanwhile, and a tab whose note has a
    // redirect waits for the handoff instead of closing.
    for (const { old_id, new_id } of replaced) {
      rememberReplacedNote(old_id, new_id);
      redirectedBy.set(old_id, event);
    }
    // A note a sync brings back under its id is no longer redirected, once
    // the editors that were open on it have moved to its copy, unless a
    // later sync replaced it again. One sync's handoff ends before the
    // next one's starts.
    handoffs = handoffs
      .then(() => notesReplaced(replaced))
      .then(() => {
        for (const id of sync.notes_pulled_ids) {
          if ((redirectedBy.get(id) ?? 0) > event) continue;
          redirectedBy.delete(id);
          forgetReplacedNote(id);
        }
      });
  });
  return () => {
    void unlisten.then((off) => off());
  };
}
