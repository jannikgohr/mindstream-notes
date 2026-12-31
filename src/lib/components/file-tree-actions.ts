/**
 * File-tree commands the context menu runs, shared by the desktop explorer
 * and the mobile note list so both menus behave the same.
 */

import { alert, confirm, showBusy } from './confirm-dialog.svelte';
import {
  pushToast,
  dismissToast,
  updateToast,
  withProgressToast
} from './toast.svelte';
import type { TreeItemRef } from './file-explorer-helpers';
import {
  flushEditorSavesOnce,
  flushPendingEditorSaves
} from '$lib/editor/suspend-flush';
import type { NoteSummary } from '$lib/api';
import { toErrorMessage } from '$lib/api/errors';
import { nameFailure, refusalReason } from '$lib/account/refusal';
import { unsavedNotes } from '$lib/notes/save-failures.svelte';
import { tUi, tUiCount, tUiFormat } from '$lib/settings/i18n.svelte';
import {
  convertMarkdownNote,
  leaveSharedCollection,
  purgeMany,
  stopSharingCollection,
  tree
} from '$lib/stores/tree.svelte';
import {
  collectionIsSharedRoot,
  collectionScopeIsReadOnly,
  itemSharedRootId
} from '$lib/stores/note-source.svelte';
import { pullProgress } from '$lib/sync/pull-progress.svelte';
import { runSync } from '$lib/sync/runner';
import { refusedWhileArriving } from '$lib/sync/trash-while-arriving';
import { shortName } from '$lib/utils';

// An item is editable in the Shared view only inside a share received at
// read_write or admin. The shared root anchor itself can't be renamed, deleted
// or moved by a recipient, only its contents.
export function sharedItemEditable(item: TreeItemRef): boolean {
  const root = itemSharedRootId(item, tree.notesById, tree.collectionsById);
  return !!root && !collectionScopeIsReadOnly(root, tree.collectionsById);
}

export function isSharedAnchor(folderId: string): boolean {
  const folder = tree.collectionsById[folderId];
  return folder ? collectionIsSharedRoot(folder, tree.collectionsById) : false;
}

const runningExports = new Set<string>();

export async function runNoteExporter(
  id: string,
  label: string,
  run: () => Promise<void>
): Promise<void> {
  const key = `${id}:${label}`;
  if (runningExports.has(key)) return;
  runningExports.add(key);
  const toast = pushToast(tUiFormat('fileTree.exporting', { label }), {
    variant: 'progress',
    durationMs: 0
  });
  try {
    await flushPendingEditorSaves();
    await run();
  } catch (err) {
    dismissToast(toast);
    console.error('[file-tree] note export failed', id, err);
    await alert({
      title: tUiFormat('fileTree.exportFailed', { label }),
      message: toErrorMessage(err)
    });
  } finally {
    dismissToast(toast);
    runningExports.delete(key);
  }
}

const convertingPdfs = new Set<string>();

export async function convertPdfNote(
  id: string,
  onOpenNote: (id: string) => void
): Promise<void> {
  if (convertingPdfs.has(id)) return;
  convertingPdfs.add(id);
  const toast = pushToast(tUi('ink.pdf.converting'), {
    variant: 'progress',
    durationMs: 0
  });
  try {
    await flushPendingEditorSaves();
    const { convertPdfToInk } = await import('$lib/ink/pdf-import');
    onOpenNote(
      await convertPdfToInk(id, (page, total) => {
        updateToast(toast, tUiFormat('ink.pages.rasterizing', { page, total }));
      })
    );
  } catch (error) {
    pushToast(toErrorMessage(error), { variant: 'error' });
  } finally {
    convertingPdfs.delete(id);
    dismissToast(toast);
  }
}

/** What a command the user gave is still doing: asking for it again before
 *  it ends does nothing. */
const running = new Set<string>();

async function runOnce(
  key: string,
  message: string,
  run: () => Promise<unknown>,
  onFailure: (err: unknown) => string,
  detail?: () => string | null
): Promise<boolean> {
  if (running.has(key)) return false;
  running.add(key);
  try {
    await withProgressToast(message, run, detail);
    return true;
  } catch (err) {
    console.error('[file-tree] failed', key, err);
    pushToast(onFailure(err), { variant: 'error' });
    return false;
  } finally {
    running.delete(key);
  }
}

/** Delete items in the trash for good, once the user has confirmed it.
 *  `false` when it failed or can't be done yet, which the user has been told. */
export async function purgeItems(items: TreeItemRef[]): Promise<boolean> {
  if (await refusedWhileArriving(items)) return false;
  return runOnce(
    `purge:${items.map((item) => item.id).join()}`,
    tUi('fileTree.purge.running'),
    () => purgeMany(items),
    (err) => tUiFormat('fileTree.purge.failed', { error: toErrorMessage(err) })
  );
}

/** Turn a Markdown note into a Folio note, or back into a classic one. */
export function convertMarkdown(
  note: NoteSummary,
  folio: boolean
): Promise<boolean> {
  return runOnce(
    `convert:${note.id}`,
    tUi('fileTree.convert.running'),
    () => convertMarkdownNote(note.id, folio),
    (err) => nameFailure('fileTree.convertFailed', note.title, err)
  );
}

/** Moving a folder between spaces takes turns with the sync. */
function syncWaitLine(): () => string | null {
  const waits = pullProgress.behindSync();
  return () => (waits() ? tUi('sync.wait') : null);
}

/** Says that you are still in the folder, which the next try may change. */
let leaveFailure: number | null = null;

/**
 * Leave a folder shared with the user. What waits goes up first. The user is
 * asked before anything the server does not have is lost, and again if there
 * is more of it by then.
 */
export async function leaveShared(id: string): Promise<void> {
  const key = `leave:${id}`;
  if (running.has(key)) return;
  running.add(key);
  const name = shortName(
    tree.collectionsById[id]?.name ?? tUi('sharing.dialog.folderFallback')
  );
  try {
    const leaves = await confirm({
      title: tUi('sharing.leave.title'),
      message: tUiFormat('sharing.leave.message', { name }),
      confirmLabel: tUi('sharing.leave.confirm'),
      destructive: true
    });
    if (!leaves) return;
    if (leaveFailure !== null) dismissToast(leaveFailure);
    leaveFailure = null;
    await withProgressToast(
      tUi('sharing.leave.sending'),
      sendWhatWaits,
      syncWaitLine()
    );
    let unsynced = await leaveUnlessUnsynced(id, []);
    while (unsynced.length > 0) {
      const discards = await confirm({
        title: tUi('sharing.leave.unsynced.title'),
        message: tUiCount('sharing.leave.unsynced', unsynced.length, { name }),
        confirmLabel: tUi('sharing.leave.unsynced.confirm'),
        destructive: true
      });
      if (!discards) return;
      unsynced = await leaveUnlessUnsynced(id, unsynced);
    }
  } catch (err) {
    console.error('[file-tree] failed', key, err);
    leaveFailure = pushToast(
      tUi(
        refusalReason(err) === 'unreachable'
          ? 'sharing.leave.offline'
          : 'sharing.leave.failed'
      ),
      { variant: 'error' }
    );
  } finally {
    running.delete(key);
  }
}

/** Not getting everything through is no error: leaving looks at what is left,
 *  and says itself when the server is out of reach. */
async function sendWhatWaits(): Promise<void> {
  await saveEditors();
  await runSync().catch((err: unknown) =>
    console.warn('[file-tree] sync before leaving a shared folder', err)
  );
}

async function saveEditors(): Promise<void> {
  // The notes it fails for are `unsavedNotes`.
  await flushEditorSavesOnce().catch((err: unknown) =>
    console.warn('[file-tree] saving before leaving a shared folder', err)
  );
}

async function leaveUnlessUnsynced(
  id: string,
  discard: string[]
): Promise<string[]> {
  // Nothing can be typed from the last save on.
  const done = showBusy({ title: tUi('sharing.leave.running') });
  try {
    await saveEditors();
    return await leaveSharedCollection(id, unsavedNotes(), discard);
  } finally {
    done();
  }
}

export async function stopSharing(id: string): Promise<void> {
  const name =
    tree.collectionsById[id]?.name ?? tUi('sharing.dialog.folderFallback');
  if (
    !(await confirm({
      title: tUi('sharing.stop.title'),
      message: tUiFormat('sharing.stop.message', { name: shortName(name) }),
      confirmLabel: tUi('sharing.stop.confirm'),
      destructive: true
    }))
  ) {
    return;
  }
  await runOnce(
    `stop:${id}`,
    tUi('sharing.stop.running'),
    () => stopSharingCollection(id),
    () => tUi('sharing.stop.failed'),
    syncWaitLine()
  );
}
