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
 *  keeps is trashed. Shares unchanged arrays and folder nodes by reference. */
function untrashed(
  nodes: TreeNode[],
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>,
  skip: (collection: Collection) => boolean = () => false
): TreeNode[] {
  let out: TreeNode[] | null = null;
  for (let i = 0; i < nodes.length; i++) {
    const node = nodes[i];
    if (node.kind === 'note') {
      const note = notesById[node.id];
      if (!note || note.trashed) {
        if (out === null) out = nodes.slice(0, i);
      } else if (out !== null) {
        out.push(node);
      }
      continue;
    }

    const collection = collectionsById[node.id];
    if (collection?.trashed || (collection && skip(collection))) {
      if (out === null) out = nodes.slice(0, i);
      continue;
    }
    const nextChildren = untrashed(
      node.children,
      notesById,
      collectionsById,
      skip
    );
    if (nextChildren !== node.children) {
      if (out === null) out = nodes.slice(0, i);
      out.push({
        ...node,
        children: nextChildren
      });
    } else if (out !== null) {
      out.push(node);
    }
  }
  return out ?? nodes;
}

/** The top folder of each shared space, by space id: the folder whose
 *  `share_id` is the space and which carries its share. */
function spaceTops(
  collectionsById: Record<string, Collection>
): Map<string, Collection> {
  const tops = new Map<string, Collection>();
  for (const collection of Object.values(collectionsById)) {
    if (collection.share_id) tops.set(collection.share_id, collection);
  }
  return tops;
}

/** The top of the share `folder` is inside of, which is the one to share:
 *  a share is one space, so its parts have none of their own. Undefined for a
 *  folder that is not shared and for the top itself. */
export function shareAround(
  folder: Collection,
  collectionsById: Record<string, Collection>
): Collection | undefined {
  if (folder.share_id || !folder.space_id) return undefined;
  return spaceTops(collectionsById).get(folder.space_id);
}

function trashRow(
  item: TreeItemRef,
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>
): NoteSummary | Collection | undefined {
  return item.kind === 'note' ? notesById[item.id] : collectionsById[item.id];
}

/** Whether this account may restore or delete `item` from the trash: neither
 *  its own space nor that of a folder above it is shared with it read-only,
 *  as `sharing::ensure_note_writable` checks. Goes by each row's space, not
 *  by the share the folder it is shown in sits under. */
export function trashItemWritable(
  item: TreeItemRef,
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>
): boolean {
  const tops = spaceTops(collectionsById);
  const readOnly = (row: NoteSummary | Collection | undefined) => {
    const top = row?.space_id ? tops.get(row.space_id) : undefined;
    return top?.shared_role === 'read_only' && top.shared_by_me !== true;
  };
  const row = trashRow(item, notesById, collectionsById);
  if (readOnly(row)) return false;
  const seen = new Set<string>();
  let current = row?.parent_collection_id ?? null;
  while (current && !seen.has(current)) {
    seen.add(current);
    const folder = collectionsById[current];
    if (readOnly(folder)) return false;
    current = folder?.parent_collection_id ?? null;
  }
  return true;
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

/** Whether `row` is in a space someone else shares with this account. Only
 *  the owner purges a shared space (`trash.rs`). */
function inOthersSpace(
  row: NoteSummary | Collection | undefined,
  tops: Map<string, Collection>
): boolean {
  const space = row?.space_id;
  return !!space && space !== 'vault' && tops.get(space)?.shared_by_me !== true;
}

/** What Empty trash deletes while a filter hides part of the trash: the
 *  notes in `shown`, rows of the Mine tab. Folders stay, because one can hold
 *  notes the filter hides. */
export function purgeableNotesIn(
  shown: TreeNode[],
  notesById: Record<string, NoteSummary>,
  collectionsById: Record<string, Collection>
): TreeItemRef[] {
  const tops = spaceTops(collectionsById);
  const out: TreeItemRef[] = [];
  const walk = (nodes: TreeNode[]) => {
    for (const node of nodes) {
      if (node.kind === 'folder') walk(node.children);
      else if (!inOthersSpace(notesById[node.id], tops))
        out.push({ kind: 'note', id: node.id });
    }
  };
  walk(shown);
  return out;
}

/** The notes a dialog asked about that are listed still: while it is open, a
 *  sync can restore one, move it into another space or change its tags. */
export function stillListed(
  asked: TreeItemRef[],
  listed: TreeItemRef[] | null
): TreeItemRef[] {
  const ids = new Set(listed?.map(({ id }) => id));
  return asked.filter(({ id }) => ids.has(id));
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
  const tops = spaceTops(collectionsById);
  const add = (node: TreeNode) => {
    const row = trashRow(node, notesById, collectionsById);
    if (inOthersSpace(row, tops) === (scope === 'shared')) out.push(node);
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
      const nextChildren = untrashed(node.children, notesById, collectionsById);
      out.push(
        nextChildren === node.children
          ? node
          : { ...node, children: nextChildren }
      );
      continue;
    }
    out.push(...sharedRootNodes(node.children, notesById, collectionsById));
  }
  return out;
}
