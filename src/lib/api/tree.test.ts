import { describe, expect, it } from 'vitest';
import { composeTree, loadTree } from './tree';
import type { Collection } from './collections';
import type { NoteSummary } from './notes';

const collection = (
  id: string,
  parent: string | null,
  name: string
): Collection => ({
  id,
  parent_collection_id: parent,
  name,
  position: 0,
  created: '2024-01-01T00:00:00Z',
  modified: '2024-01-01T00:00:00Z'
});

const note = (
  id: string,
  parent: string | null,
  title: string,
  trashed = false
): NoteSummary => ({
  id,
  parent_collection_id: parent,
  title,
  position: 0,
  created: '2024-01-01T00:00:00Z',
  modified: '2024-01-01T00:00:00Z',
  tags: [],
  trashed,
  favourite: false,
  pushed: false,
  note_kind: 'markdown'
});

describe('composeTree', () => {
  it('plugs nested folders + notes into the right parents', () => {
    const collections = [
      collection('c1', null, 'Work'),
      collection('c2', 'c1', 'Subwork'),
      collection('c3', null, 'Personal')
    ];
    const notes = [
      note('n1', null, 'root note'),
      note('n2', 'c1', 'work note'),
      note('n3', 'c2', 'subwork note')
    ];
    const result = composeTree(collections, notes);

    // 2 top-level folders (Work + Personal) + 1 root note.
    expect(result.tree).toHaveLength(3);
    const root = result.tree.find((n) => n.kind === 'note');
    expect(root?.id).toBe('n1');
    const work = result.tree.find((n) => n.kind === 'folder' && n.id === 'c1');
    expect((work as { children: unknown[] }).children).toHaveLength(2);
  });

  it('surfaces dangling-parent folders at root rather than dropping them', () => {
    const collections = [collection('c1', 'missing-parent', 'Orphan')];
    const result = composeTree(collections, []);
    expect(result.tree).toHaveLength(1);
    expect(result.tree.some((n) => n.id === 'c1')).toBe(true);
  });

  it('builds notesById and collectionsById maps', () => {
    const collections = [collection('c1', null, 'Work')];
    const notes = [note('n1', 'c1', 'A')];
    const result = composeTree(collections, notes);
    expect(result.notesById['n1']?.title).toBe('A');
    expect(result.collectionsById['c1']?.name).toBe('Work');
  });

  it('keeps a trashed note in its folder', () => {
    const collections = [collection('c1', null, 'Work')];
    const notes = [note('n1', 'c1', 'goodbye', true)];
    const result = composeTree(collections, notes);
    const work = result.tree.find((n) => n.id === 'c1');
    if (work?.kind !== 'folder') throw new Error('Work is a folder');
    expect(work.children.map((n) => n.id)).toEqual(['n1']);
  });

  it('surfaces a note with a missing parent at the root', () => {
    const result = composeTree([], [note('n1', 'ghost-folder', 'orphan')]);
    expect(result.tree.some((n) => n.kind === 'note' && n.id === 'n1')).toBe(
      true
    );
  });
});

describe('loadTree', () => {
  it('weaves the browser-fallback collections and notes into a tree', async () => {
    const result = await loadTree();
    expect(Array.isArray(result.tree)).toBe(true);
    expect(Object.keys(result.notesById).length).toBeGreaterThan(0);
    expect(Object.keys(result.collectionsById).length).toBeGreaterThan(0);
  });
});
