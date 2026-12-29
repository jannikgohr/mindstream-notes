/**
 * Put tree items in the trash at once, then offer Undo.
 *
 * Trashing is reversible, so a confirm dialog would make every deliberate
 * delete pay an extra click to protect the rare slip. Acting first and
 * offering a way back moves that cost onto the slip alone. Permanent deletes
 * (purge, empty trash) keep their confirm dialogs: nothing can bring those
 * back.
 *
 * Undo stays on screen for a few seconds, and the tree can change in that
 * time. It only restores items this trash action still accounts for.
 */

import type { TreeItemRef } from '$lib/api';
import { toErrorMessage } from '$lib/api/errors';
import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
import {
  restoreMany,
  trashCollection,
  trashMany,
  trashNote,
  tree
} from '$lib/stores/tree.svelte';
import { pushToast } from './toast.svelte';
import { shortName } from '$lib/utils';

/** Long enough to read the toast and reach its button. */
export const TRASH_UNDO_TOAST_MS = 6000;

function nameOf(item: TreeItemRef): string {
  return item.kind === 'note'
    ? tree.notesById[item.id]?.title || tUi('fileTree.fallback.noteTitle')
    : tree.collectionsById[item.id]?.name ||
        tUi('fileTree.fallback.folderName');
}

/** The newest trash action for each item, so an older toast's Undo cannot
 *  overrule a later move or trash of the same item. */
const latestTrash = new Map<string, number>();
let trashActions = 0;

function itemKey(item: TreeItemRef): string {
  return `${item.kind}:${item.id}`;
}

function trashed(item: TreeItemRef): boolean {
  return item.kind === 'note'
    ? tree.notesById[item.id]?.trashed === true
    : tree.collectionsById[item.id]?.trashed === true;
}

/** Still in the trash where `action` put it, and not trashed again since. */
function stillTrashedBy(item: TreeItemRef, action: number): boolean {
  return latestTrash.get(itemKey(item)) === action && trashed(item);
}

async function trashItems(items: readonly TreeItemRef[]): Promise<void> {
  if (items.length === 1) {
    const [item] = items;
    if (item.kind === 'note') await trashNote(item.id);
    else await trashCollection(item.id);
    return;
  }
  await trashMany([...items]);
}

async function putBack(
  items: readonly TreeItemRef[],
  action: number
): Promise<void> {
  const back = items.filter((item) => stillTrashedBy(item, action));
  if (back.length === 0) return;
  try {
    await restoreMany(back);
  } catch (err) {
    console.error('[trash] undo failed', err);
    pushToast(toErrorMessage(err), { variant: 'error' });
  }
}

export async function trashWithUndo(
  items: readonly TreeItemRef[]
): Promise<void> {
  if (items.length === 0) return;
  const message =
    items.length === 1
      ? tUiFormat('trash.undo.movedOne', { name: shortName(nameOf(items[0])) })
      : tUiFormat('trash.undo.movedMany', { count: items.length });
  try {
    await trashItems(items);
  } catch (err) {
    console.error('[trash] move to trash failed', err);
    pushToast(toErrorMessage(err), { variant: 'error' });
    return;
  }
  const action = ++trashActions;
  for (const item of items) latestTrash.set(itemKey(item), action);
  pushToast(message, {
    durationMs: TRASH_UNDO_TOAST_MS,
    action: {
      label: tUi('trash.undo.action'),
      run: () => void putBack(items, action)
    }
  });
}
