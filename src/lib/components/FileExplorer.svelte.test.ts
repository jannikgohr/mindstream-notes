import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Collection, NoteSummary, TreeItemRef } from '$lib/api';
import { composeTree } from '$lib/api/tree';
import { moveRefusalMessage } from '$lib/stores/move-rules';
import { moveManyTo, tree } from '$lib/stores/tree.svelte';
import { toasts } from './toast.svelte';
import FileExplorer from './FileExplorer.svelte';

vi.mock('$lib/stores/tree.svelte', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/stores/tree.svelte')>()),
  moveManyTo: vi.fn(async () => ({ moved: 0, skipped: 0 }))
}));
// happy-dom's parsed comments fail `instanceof Comment`, so Svelte does not
// skip the anchor that opens a fragment and renders the wrong nodes.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

const folder = (
  id: string,
  parent: string | null,
  meta: Partial<Collection> = {}
): Collection =>
  ({
    id,
    parent_collection_id: parent,
    name: id,
    position: 0,
    shared_by_me: false,
    ...meta
  }) as Collection;

const note = (id: string, parent: string): NoteSummary =>
  ({ id, title: id, parent_collection_id: parent, position: 0 }) as NoteSummary;

function seed(collections: Collection[], notes: NoteSummary[]) {
  tree.collectionsById = Object.fromEntries(collections.map((c) => [c.id, c]));
  tree.notesById = Object.fromEntries(notes.map((n) => [n.id, n]));
  tree.tree = composeTree(collections, notes).tree;
  tree.ready = true;
}

const row = (name: string) => screen.getByRole('button', { name });

/** A drop whose drag started in another window: no dragstart here. */
async function foreignDrop(target: HTMLElement, items: TreeItemRef[]) {
  const dataTransfer = new DataTransfer();
  dataTransfer.setData('application/x-tree-items', JSON.stringify(items));
  const over = await fireEvent.dragOver(target, { dataTransfer });
  await fireEvent.drop(target, { dataTransfer });
  return { accepted: !over };
}

const errors = () =>
  toasts.items.filter((t) => t.variant === 'error').map((t) => t.message);

beforeEach(() => {
  toasts.items.length = 0;
  vi.mocked(moveManyTo).mockClear();
  seed(
    [
      folder('Read only', null, { share_id: 'ro', shared_role: 'read_only' }),
      folder('Writable', null, { share_id: 'rw', shared_role: 'admin' }),
      folder('Drafts', 'Writable')
    ],
    [note('Kept', 'Read only'), note('Idea', 'Drafts')]
  );
  render(FileExplorer, { props: { source: 'shared', onOpenNote: () => {} } });
});

afterEach(cleanup);

describe('FileExplorer Shared view, drag from another window', () => {
  it('refuses a drop into a read-only share and says why', async () => {
    const { accepted } = await foreignDrop(row('Read only'), [
      { kind: 'note', id: 'Idea' }
    ]);
    expect(accepted).toBe(true);
    expect(errors()).toEqual([moveRefusalMessage('move_read_only')]);
    expect(moveManyTo).not.toHaveBeenCalled();
  });

  it('refuses a folder dropped onto itself and says why', async () => {
    await fireEvent.click(row('Writable'));
    await foreignDrop(row('Drafts'), [{ kind: 'folder', id: 'Drafts' }]);
    expect(errors()).toEqual([moveRefusalMessage('move_into_itself')]);
    expect(moveManyTo).not.toHaveBeenCalled();
  });

  it('moves an item within a read-write share', async () => {
    await foreignDrop(row('Writable'), [{ kind: 'note', id: 'Idea' }]);
    expect(errors()).toEqual([]);
    expect(moveManyTo).toHaveBeenCalledWith(
      [{ kind: 'note', id: 'Idea' }],
      'Writable'
    );
  });
});
