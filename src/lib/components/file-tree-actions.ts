/**
 * File-tree commands the context menu runs, shared by the desktop explorer
 * and the mobile note list so both menus behave the same.
 */

import { alert, confirm } from './confirm-dialog.svelte';
import { pushToast, dismissToast, updateToast } from './toast.svelte';
import type { TreeItemRef } from './file-explorer-helpers';
import { flushPendingEditorSaves } from '$lib/editor/suspend-flush';
import { toErrorMessage } from '$lib/api/errors';
import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
import {
  leaveSharedCollection,
  stopSharingCollection,
  tree
} from '$lib/stores/tree.svelte';
import {
  collectionIsSharedRoot,
  collectionScopeIsReadOnly,
  itemSharedRootId
} from '$lib/stores/note-source.svelte';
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

export async function leaveShared(id: string): Promise<void> {
  const name =
    tree.collectionsById[id]?.name ?? tUi('sharing.dialog.folderFallback');
  if (
    !(await confirm({
      title: tUi('sharing.leave.title'),
      message: tUiFormat('sharing.leave.message', { name: shortName(name) }),
      confirmLabel: tUi('sharing.leave.confirm'),
      destructive: true
    }))
  ) {
    return;
  }
  try {
    await leaveSharedCollection(id);
  } catch (err) {
    console.error('[file-tree] leave shared folder failed', id, err);
    pushToast(tUi('sharing.leave.failed'), { variant: 'error' });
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
  try {
    await stopSharingCollection(id);
  } catch (err) {
    console.error('[file-tree] stop sharing failed', id, err);
    pushToast(tUi('sharing.stop.failed'), { variant: 'error' });
  }
}
