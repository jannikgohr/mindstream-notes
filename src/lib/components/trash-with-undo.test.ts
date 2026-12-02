import { beforeEach, describe, expect, it, vi } from 'vitest';

const store = vi.hoisted(() => ({
  tree: {
    notesById: {} as Record<string, { title: string; trashed: boolean }>,
    collectionsById: {} as Record<string, { name: string; trashed: boolean }>
  },
  trashNote: vi.fn(),
  trashCollection: vi.fn(),
  trashMany: vi.fn(),
  restoreMany: vi.fn()
}));

vi.mock('$lib/stores/tree.svelte', () => store);

import { toasts } from './toast.svelte';
import { trashWithUndo } from './trash-with-undo';

function undo() {
  const action = toasts.items.at(-1)?.action;
  expect(action).toBeDefined();
  action!.run();
}

type Item = { kind: 'note' | 'folder'; id: string };

/** Flag an item in the fake tree, as the real store's reload would. */
function mark(item: Item, trashed: boolean) {
  const node =
    item.kind === 'note'
      ? store.tree.notesById[item.id]
      : store.tree.collectionsById[item.id];
  node.trashed = trashed;
}

beforeEach(() => {
  vi.resetAllMocks();
  toasts.items.length = 0;
  store.tree.notesById = {
    a: { title: 'Alpha', trashed: false },
    b: { title: 'Beta', trashed: false },
    c: { title: 'Gamma', trashed: false }
  };
  store.tree.collectionsById = {
    f: { name: 'Archive', trashed: false }
  };
  store.trashNote.mockImplementation(async (id: string) =>
    mark({ kind: 'note', id }, true)
  );
  store.trashCollection.mockImplementation(async (id: string) =>
    mark({ kind: 'folder', id }, true)
  );
  store.trashMany.mockImplementation(async (items: Item[]) =>
    items.forEach((item) => mark(item, true))
  );
  store.restoreMany.mockImplementation(async (items: Item[]) =>
    items.forEach((item) => mark(item, false))
  );
});

describe('trashWithUndo', () => {
  it('trashes a single note at once and names it in the toast', async () => {
    await trashWithUndo([{ kind: 'note', id: 'a' }]);
    expect(store.trashNote).toHaveBeenCalledWith('a');
    expect(toasts.items).toHaveLength(1);
    expect(toasts.items[0].message).toContain('Alpha');
    expect(toasts.items[0].action).toBeDefined();
  });

  it('restores a note on undo', async () => {
    await trashWithUndo([{ kind: 'note', id: 'a' }]);
    undo();
    await vi.waitFor(() =>
      expect(store.restoreMany).toHaveBeenCalledWith([
        { kind: 'note', id: 'a' }
      ])
    );
  });

  it('restores a folder on undo', async () => {
    await trashWithUndo([{ kind: 'folder', id: 'f' }]);
    expect(store.trashCollection).toHaveBeenCalledWith('f');
    undo();
    await vi.waitFor(() =>
      expect(store.restoreMany).toHaveBeenCalledWith([
        { kind: 'folder', id: 'f' }
      ])
    );
  });

  it('restores a batch at once', async () => {
    const items = [
      { kind: 'note', id: 'a' },
      { kind: 'note', id: 'b' },
      { kind: 'note', id: 'c' }
    ] as const;
    await trashWithUndo(items);
    expect(store.trashMany).toHaveBeenCalledWith(items);
    expect(toasts.items[0].message).toContain('3');
    undo();
    await vi.waitFor(() =>
      expect(store.restoreMany).toHaveBeenCalledWith([...items])
    );
  });

  it('ignores an older undo once the note was restored and trashed again', async () => {
    await trashWithUndo([{ kind: 'note', id: 'a' }]);
    const first = toasts.items[0].action!;
    mark({ kind: 'note', id: 'a' }, false);
    await trashWithUndo([{ kind: 'note', id: 'a' }]);
    first.run();
    await Promise.resolve();
    await Promise.resolve();
    expect(store.restoreMany).not.toHaveBeenCalled();
    expect(store.tree.notesById.a.trashed).toBe(true);
  });

  it('leaves a note alone that was already restored from the trash', async () => {
    await trashWithUndo([{ kind: 'note', id: 'a' }]);
    mark({ kind: 'note', id: 'a' }, false);
    undo();
    await Promise.resolve();
    await Promise.resolve();
    expect(store.restoreMany).not.toHaveBeenCalled();
  });

  it('reports a failed undo', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    await trashWithUndo([{ kind: 'note', id: 'a' }]);
    store.restoreMany.mockRejectedValueOnce(new Error('disk full'));
    undo();
    await vi.waitFor(() => expect(toasts.items.at(-1)?.variant).toBe('error'));
  });

  it('reports a failed trash instead of offering undo', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    store.trashNote.mockRejectedValueOnce(new Error('disk full'));
    await trashWithUndo([{ kind: 'note', id: 'a' }]);
    expect(toasts.items).toHaveLength(1);
    expect(toasts.items[0].variant).toBe('error');
    expect(toasts.items[0].action).toBeUndefined();
  });

  it('does nothing without items', async () => {
    await trashWithUndo([]);
    expect(toasts.items).toHaveLength(0);
  });
});
