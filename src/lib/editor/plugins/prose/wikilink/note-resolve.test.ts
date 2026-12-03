import { beforeEach, describe, expect, it } from 'vitest';
import type { Collection, NoteSummary } from '$lib/api';
import { tree } from '$lib/stores/tree.svelte';
import { noteLinkTarget } from './note-resolve';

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
    tree.deletedNoteIds = new Set(['gone', 'restored']);
  });

  it('tells the four targets apart', () => {
    expect(noteLinkTarget('live')).toBe('note');
    expect(noteLinkTarget('trashed')).toBe('trashed');
    expect(noteLinkTarget('inBinnedFolder')).toBe('trashed');
    expect(noteLinkTarget('gone')).toBe('deleted');
    expect(noteLinkTarget('never-seen')).toBe('unknown');
  });

  it('takes a note this device has over a record of its deletion', () => {
    expect(noteLinkTarget('restored')).toBe('note');
  });

  it('reads every link as a note until the tree has loaded', () => {
    tree.ready = false;
    expect(noteLinkTarget('never-seen')).toBe('note');
  });
});
