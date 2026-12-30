/**
 * Saves that failed: the mark on the note while it is open, with the reason
 * and another try, and a notice for a note that closed before it was saved.
 */
import { knownRefusal } from '$lib/account/refusal';
import { confirm } from '$lib/components/confirm-dialog.svelte';
import { onAppSuspend } from '$lib/editor/suspend-flush';
import {
  removeNotification,
  upsertNotification
} from '$lib/notifications/store.svelte';
import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
import { setSaveFailure, saveFailures } from '$lib/stores/note-status.svelte';
import { shortName } from '$lib/utils';
import { currentNoteId } from './replaced-ids';
import { describeStorageFailure } from './storage-failure';

function reasonOf(error: unknown): string {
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
  const { tree } = await import('$lib/stores/tree.svelte');
  const note = () => tree.notesById[currentNoteId(noteId)];
  const title = note()?.title;
  // Deleted for good. There is nothing left to save it to.
  if (title === undefined) return;
  const name = shortName(title);
  const id = `save-failed:${++unsaved}`;
  const createdAt = Date.now();
  const settle = () => {
    stopWaiting();
    removeNotification(id);
  };
  const tryAgain = async () => {
    if (!note()) return settle();
    try {
      await save();
    } catch (err) {
      show(err);
      throw err;
    }
    settle();
  };
  const stopWaiting = onAppSuspend(tryAgain);
  const show = (error: unknown) =>
    upsertNotification({
      id,
      kind: 'save-failed',
      widgetType: 'generic',
      createdAt,
      data: {
        title: tUiFormat('editor.closedUnsaved.title', { title: name }),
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
            title: name
          }),
          confirmLabel: tUi('editor.closedUnsaved.discard.button'),
          destructive: true
        });
        if (discard) settle();
      }
    });
  show(error);
}
