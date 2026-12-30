import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Collection } from '$lib/api';
import { toasts } from '$lib/components/toast.svelte';
import { createNoteIn, setNoteFavourite, tree } from '$lib/stores/tree.svelte';
import {
  commitCreate,
  createTargetFor,
  leaveGoneTarget,
  mobileCreate,
  promptNotice,
  startCreate
} from './create.svelte';
import { navigateToEditor } from './state.svelte';

vi.mock('$lib/stores/tree.svelte', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/stores/tree.svelte')>()),
  createNoteIn: vi.fn(),
  setNoteFavourite: vi.fn()
}));
vi.mock('./state.svelte', () => ({ navigateToEditor: vi.fn() }));

const T = '2024-01-01T00:00:00Z';

const folder = (id: string, parent: string | null, role?: string): Collection =>
  ({
    id,
    parent_collection_id: parent,
    name: id,
    position: 0,
    created: T,
    modified: T,
    ...(role
      ? {
          share_id: `share-${id}`,
          shared_role: role,
          shared_owner: 'alice',
          shared_by_me: false
        }
      : {})
  }) as Collection;

const collections = Object.fromEntries(
  [
    folder('home-folder', null),
    folder('team', null, 'read_write'),
    folder('team-sub', 'team'),
    folder('board', null, 'read_only')
  ].map((c) => [c.id, c])
);

describe('createTargetFor', () => {
  it('creates in the open folder in Home', () => {
    expect(createTargetFor('home', 'home-folder', collections)).toEqual({
      parentId: 'home-folder'
    });
  });

  it('creates favourited notes at the root in Favourites', () => {
    expect(createTargetFor('favourite', null, collections)).toEqual({
      parentId: null,
      favourite: true
    });
  });

  it('creates inside an editable shared folder only', () => {
    expect(createTargetFor('shared', 'team', collections)).toEqual({
      parentId: 'team'
    });
    expect(createTargetFor('shared', 'team-sub', collections)).toEqual({
      parentId: 'team-sub'
    });
    expect(createTargetFor('shared', 'board', collections)).toBeNull();
    expect(createTargetFor('shared', null, collections)).toBeNull();
  });

  it('creates nothing in the trash', () => {
    expect(createTargetFor('trash', null, collections)).toBeNull();
  });
});

describe('leaveGoneTarget', () => {
  afterEach(() => {
    mobileCreate.prompt = null;
  });
  const ways = (left: string | null) => ({
    nearest: (_: string, id: string) => (id === 'gone' ? left : id),
    nameOf: (id: string) => id
  });

  it('points an open name sheet at the folder left, and the sheet says which', () => {
    tree.collectionsById = collections;
    startCreate('note', 'gone');
    expect(leaveGoneTarget('home', ways('home-folder'))).toBeNull();
    expect(mobileCreate.prompt?.parentId).toBe('home-folder');
    expect(promptNotice(mobileCreate.prompt!)).toBe(
      'The folder “gone” is no longer here. This will be created in “home-folder”.'
    );

    startCreate('note', 'gone');
    leaveGoneTarget('home', ways(null));
    expect(mobileCreate.prompt?.parentId).toBeNull();
    expect(promptNotice(mobileCreate.prompt!)).toContain('in “Notes”');
  });

  it('closes the sheet where the Shared tab has no folder left', () => {
    startCreate('note', 'gone');
    expect(leaveGoneTarget('shared', ways(null))).toBe('gone');
    expect(mobileCreate.prompt).toBeNull();
  });
});

describe('commitCreate', () => {
  afterEach(() => {
    mobileCreate.prompt = null;
    vi.restoreAllMocks();
  });

  it('keeps the prompt and answers with the reason when it failed', async () => {
    vi.mocked(createNoteIn).mockRejectedValueOnce({
      code: 'database',
      message: 'disk I/O error'
    });
    startCreate('note', null);
    expect(await commitCreate('Trip')).toBe(
      "Couldn't create “Trip”: disk I/O error"
    );
    expect(mobileCreate.prompt).not.toBeNull();

    vi.mocked(createNoteIn).mockResolvedValueOnce('n1');
    expect(await commitCreate('Trip')).toBeUndefined();
    expect(mobileCreate.prompt).toBeNull();
    expect(navigateToEditor).toHaveBeenCalledWith('n1');
  });

  it('opens a note that could not be made a favourite, without a second one', async () => {
    vi.mocked(createNoteIn).mockResolvedValueOnce('n2');
    vi.mocked(setNoteFavourite).mockRejectedValueOnce(new Error('locked'));
    startCreate('note', null, { favourite: true });
    expect(await commitCreate('Trip')).toBeUndefined();
    expect(navigateToEditor).toHaveBeenCalledWith('n2');
    expect(toasts.items.at(-1)?.message).toContain('locked');
  });
});
