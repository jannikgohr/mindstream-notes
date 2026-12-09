import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createRawSnippet } from 'svelte';
import type { NoteSummary } from '$lib/api';
import { composeTree, type LoadedTree } from '$lib/api/tree';
import {
  requireVaultAccess,
  resetVaultAccessForTests
} from '$lib/storage/vault-access.svelte';

const imported = { done: false };
const note: NoteSummary = {
  id: 'note-1',
  parent_collection_id: null,
  title: 'Gartenplan',
  position: 0,
  created: '2026-01-01T00:00:00Z',
  modified: '2026-01-01T00:00:00Z',
  tags: [],
  trashed: false,
  favourite: true,
  pushed: false,
  note_kind: 'markdown'
};

vi.mock('$lib/api/tree', async (importOriginal) => {
  const actual = await importOriginal<typeof import('$lib/api/tree')>();
  return {
    ...actual,
    loadTree: async (): Promise<LoadedTree> =>
      composeTree([], imported.done ? [note] : [])
  };
});

vi.mock('$lib/api/old-vault', () => ({
  oldVaultPending: async () => !imported.done,
  oldVaultResults: async () => [],
  importOldVault: async () => {
    imported.done = true;
    return {
      status: 'imported',
      source: '/data/mindstream-obsolete.db',
      notes: 1,
      folders: 0,
      attachments: 0,
      sharedFolders: []
    };
  },
  dismissOldVaultResults: async () => {}
}));

// Starting the settings store writes the theme mode to app storage, which
// waits for the vault and so loads the tree before the import has run.
vi.mock('$lib/stores/profiles.svelte', () => ({
  loadProfilesAtStartup: () => requireVaultAccess('saving mode-watcher-mode')
}));

import { tree } from '$lib/stores/tree.svelte';
import OldVaultImport from './OldVaultImport.svelte';

const children = createRawSnippet(() => ({ render: () => '<p>app</p>' }));

beforeEach(() => {
  imported.done = false;
  resetVaultAccessForTests();
  tree.ready = false;
  tree.notesById = {};
});
afterEach(cleanup);

describe('OldVaultImport', () => {
  it('shows the imported notes when the tree loaded before the import', async () => {
    render(OldVaultImport, { children });
    await screen.findByRole('button', { name: 'Continue' });
    expect(tree.notesById['note-1']?.title).toBe('Gartenplan');
  });
});
