import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Collection, NoteSummary } from '$lib/api';

const lookup = vi.hoisted(() =>
  vi.fn(async (_ids: string[]) => ['gone', 'restored'])
);
const loadTree = vi.hoisted(() => vi.fn());
vi.mock('$lib/api', async (original) => ({
  ...(await original<typeof import('$lib/api')>()),
  deletedNotesAmong: lookup,
  loadTree
}));

const { applyNoteChange, tree } = await import('$lib/stores/tree.svelte');
const { deletedNotesAnswered } =
  await import('$lib/stores/deleted-notes.svelte');
const { noteLinkTarget, resolveNoteIdByTitle } = await import('./note-resolve');
const { followMissingNoteLink } = await import('../../note-link-target');
const { toasts } = await import('$lib/components/toast.svelte');
const { subscribeOpenNoteRequest } =
  await import('$lib/stores/open-note-intent.svelte');

function note(id: string, extra: Partial<NoteSummary> = {}): NoteSummary {
  return {
    id,
    parent_collection_id: null,
    title: id,
    position: 0,
    created: '2026-01-01T00:00:00Z',
    modified: '2026-01-01T00:00:00Z',
    tags: [],
    trashed: false,
    favourite: false,
    pushed: true,
    note_kind: 'markdown',
    ...extra
  };
}

describe('noteLinkTarget', () => {
  beforeEach(() => {
    lookup.mockClear();
    tree.ready = true;
    tree.collectionsById = {
      binned: {
        id: 'binned',
        parent_collection_id: null,
        trashed: true
      } as Collection
    };
    tree.notesById = {
      live: note('live'),
      trashed: note('trashed', { trashed: true }),
      inBinnedFolder: note('inBinnedFolder', {
        parent_collection_id: 'binned'
      }),
      restored: note('restored')
    };
  });

  it('tells the four targets apart once the lookup answers', async () => {
    expect(noteLinkTarget('gone')).toBe('note');
    expect(noteLinkTarget('never-seen')).toBe('note');
    await deletedNotesAnswered();
    expect(noteLinkTarget('live')).toBe('note');
    expect(noteLinkTarget('trashed')).toBe('trashed');
    expect(noteLinkTarget('inBinnedFolder')).toBe('trashed');
    expect(noteLinkTarget('gone')).toBe('deleted');
    expect(noteLinkTarget('never-seen')).toBe('unknown');
  });

  it('asks only about ids the tree does not have, once per tree', async () => {
    noteLinkTarget('live');
    noteLinkTarget('gone');
    noteLinkTarget('never-seen');
    await deletedNotesAnswered();
    noteLinkTarget('gone');
    expect(lookup).toHaveBeenCalledTimes(1);
    expect(lookup).toHaveBeenCalledWith(['gone', 'never-seen']);

    // Single-note patches (autosaves, favourite/tag edits) must not discard
    // cached deleted-note answers.
    applyNoteChange({ id: 'live', modified: '2026-03-01T00:00:00Z' });
    tree.patchNote('live', { ...tree.notesById.live, favourite: true });
    expect(noteLinkTarget('gone')).toBe('deleted');
    expect(lookup).toHaveBeenCalledTimes(1);
  });

  it('takes a note this device has over a record of its deletion', async () => {
    noteLinkTarget('restored');
    await deletedNotesAnswered();
    expect(noteLinkTarget('restored')).toBe('note');
  });

  it('reads every link as a note until the tree has loaded', () => {
    tree.ready = false;
    expect(noteLinkTarget('never-seen')).toBe('note');
  });

  it('asks again for links a reloaded tree queued while a lookup was out', async () => {
    let release = () => {};
    lookup.mockImplementationOnce(
      () => new Promise<string[]>((resolve) => (release = () => resolve([])))
    );
    noteLinkTarget('gone');
    await Promise.resolve();
    tree.notesById = { ...tree.notesById };
    expect(noteLinkTarget('gone')).toBe('note');
    const first = deletedNotesAnswered();
    release();
    await first;
    await deletedNotesAnswered();
    expect(noteLinkTarget('gone')).toBe('deleted');
  });

  it('acts on a click once the lookup has answered', async () => {
    toasts.items.length = 0;
    expect(followMissingNoteLink('gone')).toBe(true);
    expect(toasts.items).toHaveLength(0);
    await deletedNotesAnswered();
    await Promise.resolve();
    expect(toasts.items.map((t) => t.message)).toEqual([
      'This note was deleted for good.'
    ]);
  });

  it('opens a note a sync brought in while its click waited', async () => {
    const opened: string[] = [];
    const stop = subscribeOpenNoteRequest((id) => opened.push(id));
    expect(followMissingNoteLink('arriving')).toBe(true);
    tree.notesById = { ...tree.notesById, arriving: note('arriving') };
    await deletedNotesAnswered();
    await Promise.resolve();
    stop();
    expect(opened).toEqual(['arriving']);
  });

  it('reloads the tree before it calls a linked note unknown', async () => {
    toasts.items.length = 0;
    const known = tree.notesById;
    loadTree.mockImplementation(async () => ({
      tree: [],
      notesById: { ...known, pulled: note('pulled') },
      collectionsById: tree.collectionsById
    }));
    const opened = new Promise<string>((resolve) => {
      const stop = subscribeOpenNoteRequest((id) => {
        stop();
        resolve(id);
      });
    });
    expect(followMissingNoteLink('pulled')).toBe(true);
    expect(await opened).toBe('pulled');
    expect(toasts.items).toHaveLength(0);
    loadTree.mockReset();
  });
});

describe('resolveNoteIdByTitle', () => {
  it('passes over a note in a trashed folder for a live one', () => {
    tree.collectionsById = {
      binned: {
        id: 'binned',
        parent_collection_id: null,
        trashed: true
      } as Collection
    };
    tree.notesById = {
      live: note('live', { title: 'Plan' }),
      binned: note('binned', {
        title: 'Plan',
        parent_collection_id: 'binned',
        modified: '2026-02-01T00:00:00Z'
      })
    };
    expect(resolveNoteIdByTitle('plan')).toBe('live');
    tree.notesById = { binned: tree.notesById.binned };
    expect(resolveNoteIdByTitle('plan')).toBeNull();
  });

  it('takes the note edited last among those of one title', () => {
    tree.collectionsById = {};
    tree.notesById = {
      a: note('a', { title: 'Plan', modified: '2026-02-01T00:00:00Z' }),
      b: note('b', { title: ' plan', modified: '2026-01-01T00:00:00Z' })
    };
    expect(resolveNoteIdByTitle('Plan ')).toBe('a');
    const edited = { ...tree.notesById.b, modified: '2026-03-01T00:00:00Z' };
    tree.patchNote('b', edited, true);
    expect(resolveNoteIdByTitle('Plan')).toBe('b');
  });

  it('reads the titles once for every link until one changes', () => {
    let reads = 0;
    const counted = (id: string) => {
      const row = note(id);
      return Object.defineProperty(row, 'title', {
        enumerable: true,
        get: () => (reads++, `Title ${id}`)
      });
    };
    const ids = Array.from({ length: 50 }, (_, i) => `n${i}`);
    tree.collectionsById = {};
    tree.notesById = Object.fromEntries(ids.map((id) => [id, counted(id)]));
    const found = ids.map((id) => resolveNoteIdByTitle(`title ${id}`));
    expect(found).toEqual(ids);
    expect(reads).toBe(ids.length);
  });
});
