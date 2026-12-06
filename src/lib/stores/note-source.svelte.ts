import { ancestorIsTrash } from '$lib/editor/trash';
import {
  type Collection,
  type NoteSummary,
  type TreeItemRef,
  type TreeNode
} from '$lib/api';

/** A core sidebar view, or a plugin's (see plugins/sidebar-views.ts). */
export type DesktopNoteSource =
  | 'home'
  | 'favourites'
  | 'shared'
  | 'trash'
  | `plugin:${string}`;

interface DesktopNoteSourceState {
  active: DesktopNoteSource;
}

export const desktopNoteSource = $state<DesktopNoteSourceState>({
  active: 'home'
});

export function setDesktopNoteSource(source: DesktopNoteSource) {
  desktopNoteSource.active = source;
}

/** Which half of the trash shows: this account's own items, or those in
 *  folders shared with it, which emptying the trash leaves alone. */
export type TrashScope = 'vault' | 'shared';

export const trashView = $state<{ scope: TrashScope }>({ scope: 'vault' });

export function setTrashScope(scope: TrashScope) {
  trashView.scope = scope;
}

export function childrenOf(
  folderId: string | null,
  roots: TreeNode[]
): TreeNode[] {
  if (folderId === null) return roots;
  const stack: TreeNode[] = [...roots];
  while (stack.length) {
    const node = stack.pop()!;
    if (node.kind !== 'folder') continue;
    if (node.id === folderId) return node.children;
    stack.push(...node.children);
  }
  return [];
}

export function collectionIsUnder(
  collectionId: string | null,
  ancestorId: string,
  collectionsById: Record<string, Pick<Collection, 'parent_collection_id'>>
): boolean {
  let current = collectionId;
  const seen = new Set<string>();
  while (current && !seen.has(current)) {
    if (current === ancestorId) return true;
    seen.add(current);
    current = collectionsById[current]?.parent_collection_id ?? null;
  }
  return false;
}

export function collectionIsUnderTrash(
  collectionId: string | null,
  collectionsById: Record<string, Collection>
): boolean {
  return ancestorIsTrash(collectionId, collectionsById);
}

export function noteIsUnderTrash(
  note: NoteSummary,
  collectionsById: Record<string, Collection>
): boolean {
  return (
    note.trashed ||
    collectionIsUnderTrash(note.parent_collection_id, collectionsById)
  );
}

export function collectionIsSharedRoot(
  collection: Collection,
  collectionsById: Record<string, Collection>
): boolean {
  return (
    collectionIsSharedWithMe(collection) &&
    !collectionHasSharedAncestor(collection, collectionsById)
  );
}

function sharedWithMeRootFor(
  collectionId: string | null,
  collectionsById: Record<string, Collection>
): Collection | null {
  let current = collectionId;
  const seen = new Set<string>();
  while (current && !seen.has(current)) {
    seen.add(current);
    const collection = collectionsById[current];
    if (!collection) return null;
    if (collectionIsSharedWithMe(collection)) return collection;
    current = collection.parent_collection_id;
  }
  return null;
}

export function collectionIsSharedOrUnderShared(
  collectionId: string | null,
  collectionsById: Record<string, Collection>
): boolean {
  return sharedWithMeRootFor(collectionId, collectionsById) !== null;
}

/**
 * True when the folder at `collectionId` sits inside (or is) a folder shared
 * *with* the current user at read-only access. The share role is stamped only
 * on the shared root — descendant folders pulled into the scope carry just
 * placement metadata — so we walk ancestors to the first shared-with-me folder
 * and read its `shared_role`. Editors use this to lock input in a view-only
 * scope, mirroring the trash lock. A shared-by-me folder is never read-only for
 * its owner (`collectionIsSharedWithMe` already excludes those).
 */
export function collectionScopeIsReadOnly(
  collectionId: string | null,
  collectionsById: Record<string, Collection>
): boolean {
  const root = sharedWithMeRootFor(collectionId, collectionsById);
  return root?.shared_role === 'read_only';
}

/**
 * The id of the shared-with-me root that governs `collectionId`, or `null` when
 * the collection isn't under any share the current user received. Walks ancestors
 * (including the collection itself) to the first `collectionIsSharedWithMe`
 * folder — that folder's id is the "scope identity" the Shared view keys move
 * legality off. A folder shared *by* me is not a shared-with-me root, so it
 * resolves to `null` (owner reorganizes it as a personal folder in Home).
 */
export function sharedRootIdFor(
  collectionId: string | null,
  collectionsById: Record<string, Collection>
): string | null {
  const root = sharedWithMeRootFor(collectionId, collectionsById);
  return root === null ? null : root.id;
}

/**
 * The shared root a tree item currently lives under. A note resolves through its
 * parent folder; a folder resolves through itself (a folder is part of its own
 * scope). `null` means the item isn't inside any shared-with-me scope.
 */
export function itemSharedRootId(
  item: TreeItemRef,
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>
): string | null {
  if (item.kind === 'note') {
    const note = notesById[item.id];
    return note
      ? sharedRootIdFor(note.parent_collection_id, collectionsById)
      : null;
  }
  return sharedRootIdFor(item.id, collectionsById);
}

/**
 * True when `folderId` sits inside a shared-with-me scope the user may edit
 * (`read_write` / `admin`). Personal folders (no shared root) and read-only
 * scopes both return false — this helper only answers "is this an *editable
 * shared* target", used to gate create/move affordances in the Shared view.
 */
export function sharedFolderIsEditable(
  folderId: string | null,
  collectionsById: Record<string, Collection>
): boolean {
  const root = sharedRootIdFor(folderId, collectionsById);
  if (!root) return false;
  return !collectionScopeIsReadOnly(root, collectionsById);
}

/**
 * Whether a Shared-view batch may be deleted: every item lives in the same
 * editable shared-with-me scope, and none is that scope's root folder, which
 * stays structurally read-only (it can only be left).
 */
export function sharedBatchIsEditable(
  items: TreeItemRef[],
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>
): boolean {
  const roots = items.map((item) =>
    itemSharedRootId(item, notesById, collectionsById)
  );
  const root = roots[0];
  return (
    !!root &&
    roots.every((r) => r === root) &&
    !items.some((item) => item.kind === 'folder' && item.id === root) &&
    !collectionScopeIsReadOnly(root, collectionsById)
  );
}

/**
 * Whether a batch of items may be moved onto `targetFolderId` inside the Shared
 * view. All-or-nothing (the caller blocks the whole drop otherwise):
 *  - the target must be an editable shared folder (not the shared-view root, not
 *    a read-only scope);
 *  - the target must not be one of the dragged folders nor a descendant of one
 *    (would orphan the subtree — mirrors the Home self/descendant guard);
 *  - every item must live in the *same* shared root as the target (intra-scope
 *    only — cross-scope moves are a destructive delete-from-owner + create and
 *    are rejected here).
 */
export function sharedMoveIsLegal(
  items: TreeItemRef[],
  targetFolderId: string | null,
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>
): boolean {
  if (items.length === 0) return false;
  if (targetFolderId === null) return false;
  const destRoot = sharedRootIdFor(targetFolderId, collectionsById);
  if (!destRoot || collectionScopeIsReadOnly(destRoot, collectionsById)) {
    return false;
  }
  for (const item of items) {
    if (item.kind === 'folder') {
      if (item.id === targetFolderId) return false;
      if (collectionIsUnder(targetFolderId, item.id, collectionsById)) {
        return false;
      }
    }
    if (itemSharedRootId(item, notesById, collectionsById) !== destRoot) {
      return false;
    }
  }
  return true;
}

export function noteIsUnderShared(
  note: NoteSummary,
  collectionsById: Record<string, Collection>
): boolean {
  return collectionIsSharedOrUnderShared(
    note.parent_collection_id,
    collectionsById
  );
}

function collectionHasSharedAncestor(
  collection: Collection,
  collectionsById: Record<string, Collection>
): boolean {
  let parent = collection.parent_collection_id;
  const seen = new Set<string>();
  while (parent && !seen.has(parent)) {
    seen.add(parent);
    const current = collectionsById[parent];
    if (!current) return false;
    if (collectionIsSharedWithMe(current)) return true;
    parent = current.parent_collection_id;
  }
  return false;
}

export function collectionIsSharedWithMe(collection: Collection): boolean {
  const meta = collection as Collection & {
    shared?: boolean;
    is_shared?: boolean;
    shared_role?: string | null;
    share_id?: string | null;
    shared_by_me?: boolean | null;
  };
  if (meta.shared_by_me === true) return false;
  return (
    meta.shared === true ||
    meta.is_shared === true ||
    !!meta.shared_role ||
    !!meta.share_id
  );
}

export function collectionIsSharedByMe(collection: Collection): boolean {
  return collection.shared_by_me === true;
}

export function collectionUserCanManageSharing(
  collection: Collection
): boolean {
  return (
    collectionIsSharedByMe(collection) || collection.shared_role === 'admin'
  );
}

export function nodesForDesktopSource(
  source: DesktopNoteSource,
  sortedTree: TreeNode[],
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>,
  trashScope: TrashScope = 'vault'
): TreeNode[] {
  switch (source) {
    case 'trash':
      return trashTree(sortedTree, notesById, collectionsById, trashScope);
    case 'favourites':
      return Object.values(notesById)
        .filter(
          (note) => note.favourite && !noteIsUnderTrash(note, collectionsById)
        )
        .map<TreeNode>((note) => ({
          kind: 'note',
          id: note.id,
          name: note.title,
          position: note.position,
          parent_collection_id: note.parent_collection_id
        }));
    case 'shared':
      return sharedRootNodes(sortedTree, notesById, collectionsById);
    case 'home':
      return personalTree(sortedTree, notesById, collectionsById);
    default:
      return [];
  }
}

function personalTree(
  nodes: TreeNode[],
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>
): TreeNode[] {
  return untrashed(nodes, notesById, collectionsById, (collection) =>
    collectionIsSharedRoot(collection, collectionsById)
  );
}

/** `nodes` without what is in the trash, and without the folders `skip`
 *  names. The walk never enters a trashed folder, so no ancestor of what it
 *  keeps is trashed. */
function untrashed(
  nodes: TreeNode[],
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>,
  skip: (collection: Collection) => boolean = () => false
): TreeNode[] {
  const out: TreeNode[] = [];
  for (const node of nodes) {
    if (node.kind === 'note') {
      const note = notesById[node.id];
      if (note && !note.trashed) out.push(node);
      continue;
    }

    const collection = collectionsById[node.id];
    if (collection?.trashed) continue;
    if (collection && skip(collection)) continue;
    out.push({
      ...node,
      children: untrashed(node.children, notesById, collectionsById, skip)
    });
  }
  return out;
}

/** Whether this account may restore or delete `item` from the trash: not in
 *  a folder shared with it read-only. */
export function trashItemWritable(
  item: TreeItemRef,
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>
): boolean {
  const folder =
    item.kind === 'note'
      ? (notesById[item.id]?.parent_collection_id ?? null)
      : item.id;
  return !collectionScopeIsReadOnly(folder, collectionsById);
}

/** How many notes in the trash sharing the folder `folderId` takes along:
 *  trashed ones and those in a trashed folder under it, not counting a share
 *  of its own further down. */
export function trashedNotesIn(
  folderId: string,
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>
): number {
  let count = 0;
  for (const note of Object.values(notesById)) {
    let trashed = note.trashed;
    let current = note.parent_collection_id;
    const seen = new Set<string>();
    while (current && current !== folderId && !seen.has(current)) {
      seen.add(current);
      const collection = collectionsById[current];
      if (!collection || collection.share_id) break;
      trashed ||= collection.trashed === true;
      current = collection.parent_collection_id;
    }
    if (current === folderId && trashed) count += 1;
  }
  return count;
}

/** Whether `item` belongs to a folder someone else shares with this
 *  account: its nearest shared folder, itself included, is not one this
 *  account shares. Mirrors the space a row is purged by (`trash.rs`). */
function inForeignShare(
  item: TreeItemRef,
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>
): boolean {
  let current =
    item.kind === 'note'
      ? (notesById[item.id]?.parent_collection_id ?? null)
      : item.id;
  const seen = new Set<string>();
  while (current && !seen.has(current)) {
    seen.add(current);
    const collection = collectionsById[current];
    if (!collection) return false;
    if (collectionIsSharedWithMe(collection)) return true;
    if (collection.share_id) return false;
    current = collection.parent_collection_id;
  }
  return false;
}

/** The trash roots "Empty trash" deletes: not those in a folder shared with
 *  this account, which only the folder's owner purges, nor a folder holding
 *  one. */
export function purgeableTrash(
  roots: TreeNode[],
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>
): TreeNode[] {
  const holdsShare = (node: TreeNode): boolean =>
    node.kind === 'folder' &&
    node.children.some((child) => {
      const collection = collectionsById[child.id];
      return (
        (child.kind === 'folder' &&
          !!collection &&
          collectionIsSharedWithMe(collection)) ||
        holdsShare(child)
      );
    });
  return roots.filter(
    (node) =>
      !inForeignShare(
        { kind: node.kind, id: node.id },
        notesById,
        collectionsById
      ) && !holdsShare(node)
  );
}

/** Every trashed note and folder of `scope` that no trashed folder above
 *  holds, a trashed folder with everything in it. */
function trashTree(
  sortedTree: TreeNode[],
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>,
  scope: TrashScope
): TreeNode[] {
  const out: TreeNode[] = [];
  const add = (node: TreeNode) => {
    const shared = inForeignShare(
      { kind: node.kind, id: node.id },
      notesById,
      collectionsById
    );
    if (shared === (scope === 'shared')) out.push(node);
  };
  const walk = (nodes: TreeNode[]) => {
    for (const node of nodes) {
      if (node.kind === 'note') {
        if (notesById[node.id]?.trashed) add(node);
      } else if (collectionsById[node.id]?.trashed) {
        add(node);
      } else {
        walk(node.children);
      }
    }
  };
  walk(sortedTree);
  return out;
}

function sharedRootNodes(
  nodes: TreeNode[],
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>
): TreeNode[] {
  const out: TreeNode[] = [];
  for (const node of nodes) {
    if (node.kind !== 'folder') continue;
    if (collectionIsUnderTrash(node.id, collectionsById)) continue;
    const collection = collectionsById[node.id];
    if (collection && collectionIsSharedRoot(collection, collectionsById)) {
      out.push({
        ...node,
        children: untrashed(node.children, notesById, collectionsById)
      });
      continue;
    }
    out.push(...sharedRootNodes(node.children, notesById, collectionsById));
  }
  return out;
}
