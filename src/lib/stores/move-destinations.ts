/**
 * Where items can move to, for every menu that lists destinations: the
 * mobile folder picker and the desktop "Move to" submenu. The rule for each
 * destination stays in move-rules; this only lists them.
 */
import type { Collection, NoteSummary, TreeItemRef } from '$lib/api';
import { tUi } from '$lib/settings/i18n.svelte';
import {
  moveRefusalFor,
  moveRefusalMessage,
  type MoveRefusal
} from './move-rules';
import {
  collectionIsUnder,
  itemSharedRootId,
  sharedRootIdFor
} from './note-source.svelte';

export type DestinationRefusal = MoveRefusal | 'already_here';

/** The reason shown under a destination that can't be picked. */
export function destinationRefusalMessage(refusal: DestinationRefusal): string {
  return refusal === 'already_here'
    ? tUi('mobile.moveTo.alreadyHere')
    : moveRefusalMessage(refusal);
}

export interface MoveDestination {
  /** null: the top of Home. */
  id: string | null;
  name: string;
  /** Folder names from the top down, joined with " / ". Empty for Home. */
  path: string;
  /** 0 for the top of Home, 1 for top-level folders. */
  depth: number;
  hasChildren: boolean;
  refusal: DestinationRefusal | null;
}

/**
 * Every destination in the place `items` are in (Home, or the one folder
 * shared with you that holds them), in tree order with folders sorted by
 * name. Trashed folders are left out with what is in them. A destination
 * that holds every item a move would touch is refused as `already_here`.
 */
export function moveDestinations(
  items: TreeItemRef[],
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>
): MoveDestination[] {
  if (items.length === 0) return [];
  const place = itemSharedRootId(items[0], notesById, collectionsById);
  const byParent = new Map<string | null, Collection[]>();
  for (const c of Object.values(collectionsById)) {
    if (c.trashed) continue;
    if (sharedRootIdFor(c.id, collectionsById) !== place) continue;
    const list = byParent.get(c.parent_collection_id) ?? [];
    list.push(c);
    byParent.set(c.parent_collection_id, list);
  }
  for (const list of byParent.values()) {
    list.sort((a, b) =>
      a.name.localeCompare(b.name, undefined, { sensitivity: 'base' })
    );
  }

  const parentOf = (item: TreeItemRef) =>
    (item.kind === 'note' ? notesById : collectionsById)[item.id]
      ?.parent_collection_id ?? null;
  // A batch move skips what a selected folder already carries along.
  const folders = items.filter((i) => i.kind === 'folder').map((i) => i.id);
  const parents = items
    .map(parentOf)
    .filter(
      (p) => !folders.some((f) => collectionIsUnder(p, f, collectionsById))
    );
  const moveRefusal = moveRefusalFor(items, notesById, collectionsById);
  const refusal = (id: string | null): DestinationRefusal | null =>
    parents.every((p) => p === id) ? 'already_here' : moveRefusal(id);

  const out: MoveDestination[] = [];
  if (place === null) {
    out.push({
      id: null,
      name: '',
      path: '',
      depth: 0,
      hasChildren: byParent.has(null),
      refusal: refusal(null)
    });
  }
  function walk(parent: string | null, depth: number, path: string) {
    for (const c of byParent.get(parent) ?? []) {
      const childPath = path ? `${path} / ${c.name}` : c.name;
      out.push({
        id: c.id,
        name: c.name,
        path: childPath,
        depth,
        hasChildren: byParent.has(c.id),
        refusal: refusal(c.id)
      });
      walk(c.id, depth + 1, childPath);
    }
  }
  walk(null, 1, '');
  return out;
}
