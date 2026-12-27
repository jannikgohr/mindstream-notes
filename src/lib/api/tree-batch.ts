import {
  assertNumber,
  assertRecord,
  assertString,
  TauriCommandName,
  invokeOrFallback
} from './core';
import { mockApi } from './mock-store';
import { parseCollection, type Collection } from './collections';
import { parseNoteSummary, type NoteSummary } from './notes';

export type TreeItemRef =
  | { kind: 'note'; id: string }
  | { kind: 'folder'; id: string };

export interface BatchCounts {
  notes: number;
  folders: number;
}

/**
 * What an operation did to the file tree: the rows that differ, as
 * `load_tree` gives them now, and the ids of those that are gone. What is
 * only inside a trashed or moved folder has not changed itself.
 */
export interface TreeChange extends BatchCounts {
  changed: { collections: Collection[]; notes: NoteSummary[] };
  removed: { collections: string[]; notes: string[] };
}

export function moveMany(
  items: TreeItemRef[],
  targetCollectionId: string | null
): Promise<TreeChange> {
  return invokeOrFallback<TreeChange>(
    TauriCommandName.MoveMany,
    { items, targetCollectionId },
    () => changeIn(() => moveManyFallback(items, targetCollectionId)),
    parseTreeChange
  );
}

export function trashMany(items: TreeItemRef[]): Promise<TreeChange> {
  return invokeOrFallback<TreeChange>(
    TauriCommandName.TrashMany,
    { items },
    () =>
      changeIn(() =>
        eachFallback(items, mockApi.trashNote, (id) =>
          mockApi.trashCollection(id)
        )
      ),
    parseTreeChange
  );
}

export function restoreMany(items: TreeItemRef[]): Promise<TreeChange> {
  return invokeOrFallback<TreeChange>(
    TauriCommandName.RestoreMany,
    { items },
    () =>
      changeIn(() =>
        eachFallback(items, mockApi.restoreNote, (id) =>
          mockApi.restoreCollection(id)
        )
      ),
    parseTreeChange
  );
}

export function purgeMany(items: TreeItemRef[]): Promise<TreeChange> {
  return invokeOrFallback<TreeChange>(
    TauriCommandName.PurgeMany,
    { items },
    () =>
      changeIn(() =>
        eachFallback(
          items,
          (id) => mockApi.purgeNote(id),
          (id) => mockApi.deleteCollection(id)
        )
      ),
    parseTreeChange
  );
}

function parseTreeChange(value: unknown): TreeChange {
  const raw = assertRecord(value, 'tree change');
  const changed = assertRecord(raw.changed, 'tree change.changed');
  const removed = assertRecord(raw.removed, 'tree change.removed');
  return {
    notes: assertNumber(raw.notes, 'tree change.notes'),
    folders: assertNumber(raw.folders, 'tree change.folders'),
    changed: {
      collections: list(changed.collections).map(parseCollection),
      notes: list(changed.notes).map(parseNoteSummary)
    },
    removed: {
      collections: list(removed.collections).map(parseId),
      notes: list(removed.notes).map(parseId)
    }
  };
}

function list(value: unknown): unknown[] {
  if (!Array.isArray(value)) throw new Error('tree change rows must be arrays');
  return value;
}

function parseId(value: unknown): string {
  return assertString(value, 'tree change id');
}

/** The mock store's answer: what `run` left different. */
async function changeIn(run: () => Promise<BatchCounts>): Promise<TreeChange> {
  const before = mockApi.loadTree();
  const counts = await run();
  const after = mockApi.loadTree();
  const diff = <T extends { id: string }>(old: T[], now: T[]) => {
    const was = new Map(old.map((row) => [row.id, JSON.stringify(row)]));
    const left = new Set(now.map((row) => row.id));
    return {
      changed: now.filter((row) => was.get(row.id) !== JSON.stringify(row)),
      removed: old.map((row) => row.id).filter((id) => !left.has(id))
    };
  };
  const collections = diff(before.collections, after.collections);
  const notes = diff(before.notes, after.notes);
  return {
    ...counts,
    changed: { collections: collections.changed, notes: notes.changed },
    removed: { collections: collections.removed, notes: notes.removed }
  };
}

async function moveManyFallback(
  items: TreeItemRef[],
  targetCollectionId: string | null
): Promise<BatchCounts> {
  const counts: BatchCounts = { notes: 0, folders: 0 };
  for (const item of items) {
    if (item.kind === 'note') {
      await mockApi.saveNote({
        id: item.id,
        parent_collection_id: targetCollectionId
      });
      counts.notes += 1;
    } else {
      await mockApi.updateCollection({
        id: item.id,
        parent_collection_id: targetCollectionId
      });
      counts.folders += 1;
    }
  }
  return counts;
}

async function eachFallback(
  items: TreeItemRef[],
  note: (id: string) => Promise<void>,
  folder: (id: string) => Promise<void>
): Promise<BatchCounts> {
  const counts: BatchCounts = { notes: 0, folders: 0 };
  for (const item of items) {
    if (item.kind === 'note') {
      await note(item.id);
      counts.notes += 1;
    } else {
      await folder(item.id);
      counts.folders += 1;
    }
  }
  return counts;
}
