/**
 * Which moves the app offers, for every way to move: drag and drop, the
 * row menus, the mobile folder picker and its batch bar.
 *
 * It asks what the store refuses (`move_rules.rs`, same reasons) and adds
 * `move_other_share`: a move stays in Home (the vault and the folders you
 * share) or in one folder shared with you. The store lets those through
 * because sync applies a member's moves between spaces.
 * `src-tauri/storage-core/src/move_rules/cases.json` holds the cases both
 * test against.
 */
import type { Collection, NoteSummary, TreeItemRef } from '$lib/api';
import { tUi, type UiKey } from '$lib/settings/i18n.svelte';
import {
  collectionIsSharedByMe,
  collectionIsSharedWithMe,
  collectionIsUnder,
  collectionScopeIsReadOnly,
  itemSharedRootId,
  sharedRootIdFor
} from './note-source.svelte';

export type MoveRefusal =
  | 'move_into_itself'
  | 'move_share_top'
  | 'move_read_only'
  | 'move_nested_share'
  | 'move_other_share';

type Notes = Record<string, NoteSummary>;
type Folders = Record<string, Collection>;

function isShareTop(folder: Collection | undefined): boolean {
  return (
    !!folder &&
    (collectionIsSharedByMe(folder) || collectionIsSharedWithMe(folder))
  );
}

function holdsShareTop(id: string, collectionsById: Folders): boolean {
  return Object.values(collectionsById).some(
    (c) => isShareTop(c) && collectionIsUnder(c.id, id, collectionsById)
  );
}

/** Why `items` can't move anywhere at all, or null when some target may
 *  take them. */
export function itemsMoveRefusal(
  items: TreeItemRef[],
  notesById: Notes,
  collectionsById: Folders
): MoveRefusal | null {
  const roots = new Set<string | null>();
  for (const item of items) {
    const folder = item.kind === 'folder' ? collectionsById[item.id] : null;
    if (folder && collectionIsSharedWithMe(folder)) return 'move_share_top';
    const root = itemSharedRootId(item, notesById, collectionsById);
    if (root && collectionScopeIsReadOnly(root, collectionsById)) {
      return 'move_read_only';
    }
    roots.add(root);
  }
  return roots.size > 1 ? 'move_other_share' : null;
}

/** Why `items` can't move into `targetId` (null: the top of Home), or null
 *  when they can. Moving items to where they already are is not refused. */
export function moveRefusal(
  items: TreeItemRef[],
  targetId: string | null,
  notesById: Notes,
  collectionsById: Folders
): MoveRefusal | null {
  const targetRoot = sharedRootIdFor(targetId, collectionsById);
  for (const item of items) {
    if (item.kind !== 'folder') continue;
    if (
      targetId !== null &&
      collectionIsUnder(targetId, item.id, collectionsById)
    ) {
      return 'move_into_itself';
    }
  }
  const fromItems = itemsMoveRefusal(items, notesById, collectionsById);
  if (fromItems && fromItems !== 'move_other_share') return fromItems;
  if (
    targetRoot &&
    items.some(
      (item) =>
        item.kind === 'folder' && holdsShareTop(item.id, collectionsById)
    )
  ) {
    return 'move_nested_share';
  }
  if (targetRoot && collectionScopeIsReadOnly(targetRoot, collectionsById)) {
    return 'move_read_only';
  }
  if (fromItems) return fromItems;
  const sameRoot = items.every(
    (item) => itemSharedRootId(item, notesById, collectionsById) === targetRoot
  );
  return sameRoot ? null : 'move_other_share';
}

export const MOVE_REFUSAL_KEYS = {
  move_into_itself: 'fileTree.move.refused.intoItself',
  move_share_top: 'fileTree.move.refused.shareTop',
  move_read_only: 'fileTree.move.refused.readOnly',
  move_nested_share: 'fileTree.move.refused.nestedShare',
  move_other_share: 'fileTree.move.blockedShared'
} as const satisfies Record<MoveRefusal, UiKey>;

export function moveRefusalMessage(reason: MoveRefusal): string {
  return tUi(MOVE_REFUSAL_KEYS[reason]);
}
