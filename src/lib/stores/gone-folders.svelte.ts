/**
 * What happens to a place in a folder that goes: another device put it in the
 * trash or deleted it, a share ended, or it moved to another view. The place
 * moves up to the nearest folder its view still has, else to the view's root.
 */

import { untrack } from 'svelte';
import type { Collection } from '$lib/api';
import { pushToast } from '$lib/components/toast.svelte';
import { tUiFormat } from '$lib/settings/i18n.svelte';
import { pullProgress } from '$lib/sync/pull-progress.svelte';
import { shortName } from '$lib/utils';
import { sharedRootIdFor } from './note-source.svelte';
import { tree } from './tree.svelte';

type FolderView = 'home' | 'shared' | 'trash';

export interface FolderWays {
  /** Folder `id` while `view` has it, else the nearest one above, else null. */
  nearest: (view: FolderView, id: string) => string | null;
  /** Also of a folder that is gone. */
  nameOf: (id: string) => string;
}

function has(view: FolderView, id: string): boolean {
  if (!(id in tree.collectionsById)) return false;
  if (view === 'trash') return !tree.isLive(id);
  const shared = sharedRootIdFor(id, tree.collectionsById) !== null;
  return tree.isLive(id) && shared === (view === 'shared');
}

/** Whether folder `id` and all above it are there. */
export function reachesTop(
  id: string,
  folders: Record<string, Collection>
): boolean {
  const seen = new Set<string>();
  let at: string | null = id;
  while (at && !seen.has(at)) {
    if (!(at in folders)) return false;
    seen.add(at);
    at = folders[at].parent_collection_id;
  }
  return true;
}

function toastGone(name: string): void {
  pushToast(tUiFormat('folder.gone', { name: shortName(name) }));
}

/**
 * Calls `move` after every change to the folders. It returns the folder the
 * user was in when a toast should say that it is gone.
 */
export function whenFoldersGo(move: (ways: FolderWays) => string | null): void {
  // The way up from a folder that is no longer there.
  let before = untrack(() => tree.collectionsById);

  $effect(() => {
    const now = tree.collectionsById;
    // A sync can take a folder's row out and put it back.
    const settling =
      tree.loading || pullProgress.syncing || pullProgress.coming;
    if (!tree.ready) return;
    const folder = (id: string) => before[id] ?? now[id];
    const nameOf = (id: string) => folder(id)?.name ?? '';
    const nearest: FolderWays['nearest'] = (view, id) => {
      if (settling && !reachesTop(id, now)) return id;
      const seen = new Set<string>();
      let at: string | null = id;
      while (at && !seen.has(at)) {
        if (has(view, at)) return at;
        seen.add(at);
        at = folder(at)?.parent_collection_id ?? null;
      }
      return null;
    };
    untrack(() => {
      const left = move({ nearest, nameOf });
      if (left !== null) toastGone(nameOf(left));
    });
    before = settling ? { ...before, ...now } : now;
  });
}

/**
 * Where the file picked next goes. A picker that is cancelled may not say so,
 * so nobody hears of its folder before there is a file.
 */
export interface PickTarget {
  view: 'home' | 'shared';
  /** Undefined when Shared has no folder left for it. */
  parentId: string | null | undefined;
  /** The name of the folder it was for, which is gone. */
  gone?: string;
}

export function movePickTarget(
  target: PickTarget | null,
  { nearest, nameOf }: FolderWays
): void {
  if (!target?.parentId) return;
  const parentId = nearest(target.view, target.parentId);
  if (parentId === target.parentId) return;
  target.gone = nameOf(target.parentId);
  target.parentId = parentId ?? (target.view === 'home' ? null : undefined);
}

/** The folder for the file just picked, or undefined when it has none. */
export function pickedInto(target: PickTarget): string | null | undefined {
  if (target.gone !== undefined) toastGone(target.gone);
  return target.parentId;
}
