/**
 * Where the file tree marks an item a sync could not read.
 *
 * On its own row when the tree shows one. When the row is inside a closed
 * folder, on the outermost closed folder above it, which is the nearest
 * row the user can see: opening that folder moves the mark down. An item
 * this device has no row for, or one the current view leaves out, is
 * marked on the top folder of the shared folder it is in. An item of the
 * vault with nowhere to go gets no mark in the tree; the notification
 * that lists every such item covers it.
 */

import type { TreeNode } from '$lib/api';
import type { QuarantinedItem } from '$lib/api/quarantine';

export type RowKey = `note:${string}` | `folder:${string}`;

/** The tree as it is shown: what is in it, and which folders are open. */
export interface ShownTree {
  /** The folder a row is in, `null` at the top, `undefined` when the tree
   *  does not show the row at all. */
  parentOf(key: RowKey): string | null | undefined;
  isOpen(folderId: string): boolean;
}

export function shownTree(
  nodes: readonly TreeNode[],
  open: Readonly<Record<string, boolean>>
): ShownTree {
  const parents = new Map<RowKey, string | null>();
  const walk = (list: readonly TreeNode[], parent: string | null) => {
    for (const node of list) {
      parents.set(`${node.kind}:${node.id}`, parent);
      if (node.kind === 'folder') walk(node.children, node.id);
    }
  };
  walk(nodes, null);
  return {
    parentOf: (key) => parents.get(key),
    isOpen: (id) => open[id] === true
  };
}

/** Where the thing to mark is, most precise first. */
type Placed = Partial<
  Pick<QuarantinedItem, 'note_id' | 'folder_id' | 'space_top'>
>;

/** The row that carries the mark of `item`, or `null` for none. */
export function markerRow(item: Placed, tree: ShownTree): RowKey | null {
  const candidates: RowKey[] = [];
  if (item.note_id) candidates.push(`note:${item.note_id}`);
  if (item.folder_id) candidates.push(`folder:${item.folder_id}`);
  if (item.space_top) candidates.push(`folder:${item.space_top}`);
  const row = candidates.find((key) => tree.parentOf(key) !== undefined);
  if (!row) return null;

  // The folders above the row, outermost first.
  const above: string[] = [];
  for (
    let parent = tree.parentOf(row);
    parent && !above.includes(parent);
    parent = tree.parentOf(`folder:${parent}`)
  ) {
    above.unshift(parent);
  }
  const closed = above.find((folder) => !tree.isOpen(folder));
  return closed ? `folder:${closed}` : row;
}

/** Every marked row and the items it stands for. */
export function markersByRow<T extends Placed>(
  items: readonly T[],
  tree: ShownTree
): Map<RowKey, T[]> {
  const rows = new Map<RowKey, T[]>();
  for (const item of items) {
    const row = markerRow(item, tree);
    if (!row) continue;
    const list = rows.get(row);
    if (list) list.push(item);
    else rows.set(row, [item]);
  }
  return rows;
}
