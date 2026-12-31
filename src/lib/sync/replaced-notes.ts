/**
 * `sync-completed` → open editors on a note the sync replaced with a copy.
 *
 * A note moved where this device cannot follow, with changes not sent yet,
 * stays as a copy with an id of its own (`claim::keep_as_copy` in Rust). One
 * whose shared folder is gone has its copy in the trash.
 * Saves under the old id go to the copy from the moment the event arrives,
 * every editor is saved, and then each shell moves its tab to the copy.
 */

import { tick } from 'svelte';
import { isTauri } from '$lib/api/core';
import { browserStorageEnabled } from '$lib/browser/commands';
import {
  listen,
  TauriEventName,
  type NoteReplaced,
  type NoteWindowNotice
} from '$lib/api/events';
import { pushToast } from '$lib/components/toast.svelte';
import {
  flushEditorSavesOnce,
  flushPendingEditorSaves
} from '$lib/editor/suspend-flush';
import {
  currentNoteId,
  forgetReplacedNote,
  rememberReplacedNote
} from '$lib/notes/replaced-ids';
import { tUi } from '$lib/settings/i18n.svelte';
import { ensureNoteLoaded, tree } from '$lib/stores/tree.svelte';

/** What to tell someone whose open notes carry on in `copies`. */
export async function copyNotice(copies: string[]): Promise<NoteWindowNotice> {
  // The tree reloads after the event that named them, or not at all yet.
  for (const id of copies) await ensureNoteLoaded(id);
  return copies.some((id) => tree.notesById[id] && !tree.isLive(id))
    ? 'note-in-trash'
    : 'note-copied';
}

export function showCopyNotice(notice: NoteWindowNotice): void {
  pushToast(
    tUi(
      notice === 'note-in-trash'
        ? 'notifications.sync.noteInTrash'
        : 'notifications.sync.noteCopied'
    ),
    { durationMs: 0 }
  );
}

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
  // The app's schedule does not know what an editor holds. Once saved, it is
  // an unsent change, and outlasts a shared folder this sync finds gone.
  const unlistenRunning = isTauri()
    ? listen(TauriEventName.SyncRunning, (running) => {
        if (running)
          void flushEditorSavesOnce().catch((err) =>
            console.warn('[sync] saving editors before a sync failed', err)
          );
      })
    : null;
  return () => {
    void unlisten.then((off) => off());
    void unlistenRunning?.then((off) => off());
  };
}
