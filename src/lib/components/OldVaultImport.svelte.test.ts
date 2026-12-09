import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createRawSnippet } from 'svelte';
import type { NoteSummary } from '$lib/api';
import type { VaultOutcome } from '$lib/api/old-vault';
import { composeTree, type LoadedTree } from '$lib/api/tree';
import {
  requireVaultAccess,
  resetVaultAccessForTests
} from '$lib/storage/vault-access.svelte';

const imported = { done: false };
const others = { results: [] as VaultOutcome[] };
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
  oldVaultResults: async () => others.results,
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

// happy-dom's parsed comments fail `instanceof Comment`, so Svelte does not
// skip the anchor that opens a fragment and renders the wrong nodes.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

import { tree } from '$lib/stores/tree.svelte';
import OldVaultImport from './OldVaultImport.svelte';

const children = createRawSnippet(() => ({ render: () => '<p>app</p>' }));

beforeEach(() => {
  imported.done = false;
  others.results = [];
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

  it('shows a Windows path without its verbatim prefix', async () => {
    imported.done = true;
    others.results = [
      {
        vault: 'Privat',
        outcome: {
          status: 'tooOld',
          source: '\\\\?\\C:\\Users\\a\\mindstream-obsolete.db',
          version: 3
        }
      },
      {
        vault: 'Team',
        outcome: {
          status: 'tooOld',
          source: '\\\\?\\UNC\\server\\share\\mindstream-obsolete.db',
          version: 3
        }
      }
    ];
    render(OldVaultImport, { children });
    await screen.findByText('C:\\Users\\a\\mindstream-obsolete.db');
    screen.getByText('\\\\server\\share\\mindstream-obsolete.db');
  });
});
