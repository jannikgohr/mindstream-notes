import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';
import type { Collection, NoteSummary } from '$lib/api';
import { composeTree } from '$lib/api/tree';
import { purgeMany } from '$lib/api/tree-batch';
import { confirm } from '$lib/components/confirm-dialog.svelte';
import { clearTagFilter, toggleTagFilter } from '$lib/stores/tag-filter.svelte';
import { tree } from '$lib/stores/tree.svelte';
import MobileNoteList from './MobileNoteList.svelte';
import {
  clearMobileBatchSelection,
  mobileState,
  setMobileBatchSelection,
  type MobileBatchItem
} from './state.svelte';

vi.mock('$lib/api/tree-batch', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api/tree-batch')>()),
  purgeMany: vi.fn(async () => ({
    notes: 0,
    folders: 0,
    changed: { collections: [], notes: [] },
    removed: { collections: [], notes: [] }
  }))
}));
vi.mock('$lib/components/confirm-dialog.svelte', () => ({
  alert: vi.fn(),
  confirm: vi.fn(async () => true)
}));

const T = '2024-01-01T00:00:00Z';

const sharedFolder = (id: string, role: string): Collection =>
  ({
    id,
    parent_collection_id: null,
    name: id,
    position: 0,
    created: T,
    modified: T,
    share_id: `share-${id}`,
    shared_role: role,
    shared_owner: 'alice',
    shared_by_me: false
  }) as Collection;

const note = (id: string, parent: string): NoteSummary =>
  ({
    id,
    parent_collection_id: parent,
    title: id,
    position: 0,
    created: T,
    modified: T,
    tags: [],
    trashed: false,
    favourite: false,
    pushed: false,
    note_kind: 'markdown'
  }) as NoteSummary;

function seed(collections: Collection[], notes: NoteSummary[]) {
  tree.tree = composeTree(collections, notes).tree;
  tree.collectionsById = Object.fromEntries(collections.map((c) => [c.id, c]));
  tree.notesById = Object.fromEntries(notes.map((n) => [n.id, n]));
}

function showSelection(items: MobileBatchItem[]) {
  render(MobileNoteList, { onOpenNote: () => {} });
  setMobileBatchSelection(items);
  flushSync();
}

const deleteButton = () =>
  screen.getByRole('button', { name: 'Delete' }) as HTMLButtonElement;

beforeEach(() => {
  seed(
    [
      sharedFolder('team', 'read_write'),
      sharedFolder('crew', 'read_write'),
      sharedFolder('board', 'read_only')
    ],
    [
      note('plan', 'team'),
      note('draft', 'team'),
      note('roster', 'crew'),
      note('minutes', 'board')
    ]
  );
  mobileState.view = 'shared';
  mobileState.currentFolderId = null;
});

afterEach(() => {
  cleanup();
  clearMobileBatchSelection();
  mobileState.view = 'home';
});

describe('MobileNoteList selection bar in the Shared tab', () => {
  it('offers no move, and deletes within one editable share', () => {
    mobileState.currentFolderId = 'team';
    showSelection([
      { kind: 'note', id: 'plan' },
      { kind: 'note', id: 'draft' }
    ]);
    expect(screen.queryByRole('button', { name: 'Move to…' })).toBeNull();
    expect(deleteButton().disabled).toBe(false);
  });

  it('disables Delete across shares, in a read-only share and on a share root', () => {
    showSelection([
      { kind: 'note', id: 'plan' },
      { kind: 'note', id: 'roster' }
    ]);
    expect(deleteButton().disabled).toBe(true);

    setMobileBatchSelection([{ kind: 'note', id: 'minutes' }]);
    flushSync();
    expect(deleteButton().disabled).toBe(true);

    setMobileBatchSelection([{ kind: 'folder', id: 'team' }]);
    flushSync();
    expect(deleteButton().disabled).toBe(true);
  });
});

describe('MobileNoteList trash', () => {
  it('deletes only the notes a tag filter shows', async () => {
    seed(
      [],
      [{ ...note('tagged', ''), tags: ['work'] }, { ...note('plain', '') }].map(
        (n) => ({ ...n, parent_collection_id: null, trashed: true })
      )
    );
    tree.ready = true;
    mobileState.view = 'trash';
    toggleTagFilter('work');
    try {
      render(MobileNoteList, { onOpenNote: () => {} });
      await fireEvent.click(
        screen.getByRole('button', { name: 'Delete 1 shown note' })
      );

      expect(vi.mocked(confirm).mock.lastCall?.[0].message).toContain(
        '1 note shown by the tag filter'
      );
      await vi.waitFor(() =>
        expect(purgeMany).toHaveBeenCalledWith([{ kind: 'note', id: 'tagged' }])
      );
    } finally {
      clearTagFilter();
    }
  });
});
