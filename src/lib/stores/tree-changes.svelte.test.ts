import { beforeAll, expect, it, vi } from 'vitest';
import type { TreeItemRef } from '$lib/api';

/** Turns to wait before a command runs and before its answer arrives. */
const delays = vi.hoisted(() => ({ next: (): number => 0 }));
const calls = vi.hoisted(() => ({ loadTree: 0 }));

// The store against the in-memory vault, with every answer held up a while.
vi.mock('$lib/api', async (importOriginal) => {
  const real = await importOriginal<Record<string, unknown>>();
  const wait = async () => {
    for (let turns = delays.next(); turns > 0; turns--) await Promise.resolve();
  };
  const slow = (name: string) => [
    name,
    async (...args: unknown[]) => {
      if (name === 'loadTree') calls.loadTree++;
      await wait();
      const answer = await (real[name] as (...a: unknown[]) => unknown)(
        ...args
      );
      await wait();
      return answer;
    }
  ];
  return {
    ...real,
    ...Object.fromEntries(
      [
        'loadTree',
        'createNote',
        'createCollection',
        'saveNote',
        'updateCollection',
        'moveMany',
        'trashMany',
        'restoreMany',
        'purgeMany'
      ].map(slow)
    )
  };
});
vi.mock('$lib/sync/runner', () => ({ runSync: vi.fn(async () => {}) }));

import { mockApi } from '$lib/api/mock-store';
import { composeTree } from '$lib/api/tree';
import { sortTree } from '$lib/sort';
import {
  createCollectionIn,
  createNoteIn,
  loadTree,
  moveManyTo,
  moveNoteTo,
  purgeMany,
  renameCollection,
  renameNote,
  restoreMany,
  trashMany,
  tree
} from './tree.svelte';

function dice(seed: number) {
  let state = seed + 1;
  return (sides: number) => {
    state = Math.imul(state ^ (state >>> 15), 0x2c1b3c6d) + 0x9e3779b9;
    state ^= state >>> 13;
    return (state >>> 0) % sides;
  };
}

/** What the window shows and what a reload would. `modified` is this
 *  window's own clock after a rename, and the in-memory vault lists notes
 *  with their `yrs_state`. */
function shownAndStored() {
  const { collections, notes } = mockApi.loadTree();
  // Listed as SQLite does, by position and then title.
  const stored = composeTree(
    collections.sort(
      (a, b) => a.position - b.position || (a.id < b.id ? -1 : 1)
    ),
    notes.sort((a, b) => a.position - b.position || (a.id < b.id ? -1 : 1))
  );
  const view = (from: typeof stored) => ({
    tree: sortTree(from.tree, 'alphabetical', from),
    notes: Object.fromEntries(
      Object.entries(from.notesById).map(([id, note]) => [
        id,
        { ...note, modified: '', yrs_state: undefined }
      ])
    ),
    folders: from.collectionsById
  });
  return [view(tree), view(stored)] as const;
}

beforeAll(async () => {
  await loadTree();
});

/** A random action on random rows, as one of its callers would start it. */
function act(roll: (sides: number) => number): Promise<unknown> {
  const { collections, notes } = mockApi.loadTree();
  const rows: TreeItemRef[] = [
    ...collections.map(({ id }) => ({ kind: 'folder' as const, id })),
    ...notes.map(({ id }) => ({ kind: 'note' as const, id }))
  ];
  const items = [rows[roll(rows.length)], rows[roll(rows.length)]].filter(
    (item, i, all) => item && all.findIndex((x) => x?.id === item.id) === i
  );
  const parent = collections[roll(collections.length + 1)]?.id ?? null;
  const above = (id: string | null): string[] =>
    id === null
      ? []
      : [
          id,
          ...above(
            collections.find((c) => c.id === id)?.parent_collection_id ?? null
          )
        ];
  const movable = items.filter(({ id }) => !above(parent).includes(id));
  const note = notes[roll(notes.length)]?.id;
  const folder = collections[roll(collections.length)]?.id;
  switch (roll(rows.length < 12 ? 2 : 11)) {
    case 0:
      return createCollectionIn(parent, `Same ${roll(3)}`);
    case 1:
    case 2:
      return createNoteIn(parent, `same ${roll(3)}`, 'markdown', '', []);
    case 3:
    case 4:
      return trashMany(items);
    case 5:
      return restoreMany(items);
    case 6:
      return purgeMany(items.slice(0, 1));
    case 7:
      return moveManyTo(movable, parent);
    case 8:
      return note ? moveNoteTo(note, parent) : loadTree();
    case 9:
      return note ? renameNote(note, `same ${roll(3)}`) : loadTree();
    default:
      return folder ? renameCollection(folder, `Same ${roll(3)}`) : loadTree();
  }
}

it('shows what a reload would after every action', async () => {
  const roll = dice(1);
  calls.loadTree = 0;
  for (let step = 0; step < 300; step++) {
    await act(roll);
    const [shown, stored] = shownAndStored();
    expect(shown, `step ${step}`).toEqual(stored);
  }
  expect(calls.loadTree).toBe(0);
});

it('shows what a reload would after actions and loads that overlap', async () => {
  const roll = dice(2);
  delays.next = () => (roll(3) === 0 ? 40 : roll(6));
  try {
    for (let step = 0; step < 600; step++) {
      const running: Promise<unknown>[] = [];
      for (let n = 0; n < 1 + roll(3); n++) {
        if (roll(3) === 0) running.push(loadTree());
        running.push(act(roll).catch(() => loadTree()));
        for (let turns = roll(20); turns > 0; turns--) await Promise.resolve();
      }
      await Promise.all(running);
      const [shown, stored] = shownAndStored();
      expect(shown, `step ${step}`).toEqual(stored);
    }
  } finally {
    delays.next = () => 0;
  }
});
