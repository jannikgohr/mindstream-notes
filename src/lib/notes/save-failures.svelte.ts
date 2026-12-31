/**
 * Saves that failed: the mark on the note while it is open, with the reason
 * and another try, and a notice for a note that closed before it was saved.
 */
import { knownRefusal } from '$lib/account/refusal';
import { toErrorMessage } from '$lib/api/errors';
import { confirm } from '$lib/components/confirm-dialog.svelte';
import { onAppSuspend } from '$lib/editor/suspend-flush';
import {
  removeNotification,
  upsertNotification
} from '$lib/notifications/store.svelte';
import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
import { setSaveFailure, saveFailures } from '$lib/stores/note-status.svelte';
import { deletedNotesAnswered } from '$lib/stores/deleted-notes.svelte';
import { tree } from '$lib/stores/tree.svelte';
import { shortName } from '$lib/utils';
import { noteIsGone, noteIsMissing } from './note-is-gone';
import { currentNoteId } from './replaced-ids';
import { describeStorageFailure } from './storage-failure';

/** The note itself is saved, but one of its pictures is not. */
export class ImageNotStored extends Error {
  constructor(cause: unknown) {
    super(toErrorMessage(cause), { cause });
  }
}

function reasonOf(error: unknown): string {
  if (error instanceof ImageNotStored)
    return `${tUi('editor.saveFailed.image')} ${reasonOf(error.cause)}`;
  return (
    knownRefusal(error) ??
    describeStorageFailure(error) ??
    tUi('editor.saveFailed.unknown')
  );
}

export function reportSaveFailure(
  noteId: string,
  error: unknown,
  retry: () => Promise<void>
): void {
  setSaveFailure(noteId, { error, at: Date.now(), retry });
}

export async function explainSaveFailure(noteId: string): Promise<void> {
  let tried = false;
  for (;;) {
    const failure = saveFailures[noteId];
    if (!failure) return;
    const again = await confirm({
      title: tUi(
        tried ? 'editor.saveFailed.stillTitle' : 'editor.saveFailed.title'
      ),
      message: tUiFormat('editor.saveFailed.message', {
        reason: reasonOf(failure.error)
      }),
      problem: { cause: failure.error, at: failure.at },
      confirmLabel: tUi('retry'),
      cancelLabel: tUi('close')
    });
    if (!again) return;
    try {
      await failure.retry();
      return;
    } catch {
      tried = true;
    }
  }
}

let unsaved = 0;
/** The note of each notice below that is up. */
const closedUnsaved = new Map<string, string>();

/** The notes with changes that could not be saved, open or closed. */
export function unsavedNotes(): string[] {
  const ids = [...Object.keys(saveFailures), ...closedUnsaved.values()];
  return [...new Set(ids.map(currentNoteId))];
}

/** How to show the notice of a save anew, nothing once it is settled. A failed
 *  retry can report the same save again. Another save of the same note has
 *  content of its own. */
const reported = new WeakMap<() => Promise<void>, (error: unknown) => void>();

/**
 * A note closed and its last save failed. `save` still holds what the editor
 * had, and nothing else does. Whatever has to wait for the open editors, such
 * as closing the window, waits for this one too, until it is saved or the
 * user gives it up.
 */
export async function reportClosedUnsaved(
  noteId: string,
  error: unknown,
  save: () => Promise<void>
): Promise<void> {
  const showAgain = reported.get(save);
  if (showAgain) return showAgain(error);
  const note = () => tree.notesById[currentNoteId(noteId)];
  if (noteIsMissing(noteId) && !noteIsGone(noteId)) {
    // `noteIsGone` has asked storage.
    await deletedNotesAnswered();
  }
  if (noteIsGone(noteId)) return;
  const title = () => shortName(note()?.title ?? '');
  const id = `save-failed:${++unsaved}`;
  const createdAt = Date.now();
  const settle = () => {
    reported.set(save, () => {});
    stopWaiting();
    stopWatching();
    removeNotification(id);
    closedUnsaved.delete(id);
  };
  let trying: Promise<void> | null = null;
  const tryAgain = () => (trying ??= attempt().finally(() => (trying = null)));
  const attempt = async () => {
    if (noteIsGone(noteId)) return settle();
    try {
      await save();
    } catch (err) {
      show(err);
      throw err;
    }
    settle();
  };
  const stopWaiting = onAppSuspend(tryAgain);
  const show = (error: unknown) => {
    // Settled while a try was still running.
    if (reported.get(save) !== show) return;
    upsertNotification({
      id,
      kind: 'save-failed',
      widgetType: 'generic',
      createdAt,
      data: {
        title: tUiFormat('editor.closedUnsaved.title', { title: title() }),
        message: tUiFormat('editor.closedUnsaved.message', {
          reason: reasonOf(error)
        })
      },
      problem: { cause: error, at: Date.now() },
      action: tUi('retry'),
      retry: true,
      onOpen: () => tryAgain().catch(() => {}),
      onDismiss: async () => {
        const discard = await confirm({
          title: tUi('editor.closedUnsaved.discard.title'),
          message: tUiFormat('editor.closedUnsaved.discard.message', {
            title: title()
          }),
          confirmLabel: tUi('editor.closedUnsaved.discard.button'),
          destructive: true
        });
        if (discard) settle();
      }
    });
  };
  reported.set(save, show);
  closedUnsaved.set(id, noteId);
  show(error);
  const stopWatching = $effect.root(() => {
    $effect(() => {
      if (noteIsGone(noteId)) settle();
    });
  });
}
