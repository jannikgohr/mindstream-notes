import { describe, expect, it, vi } from 'vitest';
import { sortTree } from './sort';
import type { Collection, NoteSummary, TreeNode } from './api';

const settings = vi.hoisted(() => ({ foldersFirst: true }));
vi.mock('$lib/settings/store.svelte', () => ({
  getSettingValue: (id: string) =>
    id === 'appearance.foldersFirst' ? settings.foldersFirst : undefined
}));

const note = (
  id: string,
  title: string,
  modified = '2024-01-01T00:00:00Z',
  created = modified
): NoteSummary => ({
  id,
  parent_collection_id: null,
  title,
  position: 0,
  created,
  modified,
  tags: [],
  trashed: false,
  favourite: false,
  pushed: false,
  note_kind: 'markdown'
});

const folder = (
  id: string,
  name: string,
  children: TreeNode[] = []
): TreeNode => ({
  kind: 'folder',
  id,
  name,
  position: 0,
  parent_collection_id: null,
  children
});

const noteNode = (id: string, name: string): TreeNode => ({
  kind: 'note',
  id,
  name,
  position: 0,
  parent_collection_id: null
});

describe('sortTree', () => {
  it('puts folders before notes regardless of strategy', () => {
    const tree: TreeNode[] = [
      noteNode('n1', 'banana'),
      folder('f1', 'zeta'),
      noteNode('n2', 'apple'),
      folder('f2', 'alpha')
    ];
    const out = sortTree(tree, 'alphabetical', {
      notesById: {},
      collectionsById: {}
    });
    expect(out.map((n) => n.kind)).toEqual([
      'folder',
      'folder',
      'note',
      'note'
    ]);
  });

  it('alphabetical: case-insensitive, name order', () => {
    const tree: TreeNode[] = [
      noteNode('n1', 'banana'),
      noteNode('n2', 'Apple'),
      noteNode('n3', 'cherry')
    ];
    const out = sortTree(tree, 'alphabetical', {
      notesById: {},
      collectionsById: {}
    });
    expect(out.map((n) => n.name)).toEqual(['Apple', 'banana', 'cherry']);
  });

  it('modified asc: oldest first by note timestamp', () => {
    const ctx = {
      collectionsById: {},
      notesById: {
        n1: note('n1', 'old', '2020-01-01T00:00:00Z'),
        n2: note('n2', 'new', '2024-06-01T00:00:00Z'),
        n3: note('n3', 'mid', '2022-03-15T00:00:00Z')
      }
    };
    const tree: TreeNode[] = [
      noteNode('n1', 'old'),
      noteNode('n2', 'new'),
      noteNode('n3', 'mid')
    ];
    const out = sortTree(tree, 'modified', ctx, 'asc');
    expect(out.map((n) => n.id)).toEqual(['n1', 'n3', 'n2']);
  });

  it('modified desc: newest first by note timestamp', () => {
    const ctx = {
      collectionsById: {},
      notesById: {
        n1: note('n1', 'old', '2020-01-01T00:00:00Z'),
        n2: note('n2', 'new', '2024-06-01T00:00:00Z'),
        n3: note('n3', 'mid', '2022-03-15T00:00:00Z')
      }
    };
    const tree: TreeNode[] = [
      noteNode('n1', 'old'),
      noteNode('n2', 'new'),
      noteNode('n3', 'mid')
    ];
    const out = sortTree(tree, 'modified', ctx, 'desc');
    expect(out.map((n) => n.id)).toEqual(['n2', 'n3', 'n1']);
  });

  it('created asc: oldest-created first, independent of modified time', () => {
    const ctx = {
      collectionsById: {},
      notesById: {
        // Modified order is deliberately the reverse of created order to
        // prove the strategy reads `created`, not `modified`.
        n1: note('n1', 'first', '2024-12-01T00:00:00Z', '2020-01-01T00:00:00Z'),
        n2: note('n2', 'third', '2024-06-01T00:00:00Z', '2024-01-01T00:00:00Z'),
        n3: note('n3', 'second', '2024-01-01T00:00:00Z', '2022-01-01T00:00:00Z')
      }
    };
    const tree: TreeNode[] = [
      noteNode('n2', 'third'),
      noteNode('n1', 'first'),
      noteNode('n3', 'second')
    ];
    const out = sortTree(tree, 'created', ctx, 'asc');
    expect(out.map((n) => n.id)).toEqual(['n1', 'n3', 'n2']);
  });

  it('created desc: newest-created first', () => {
    const ctx = {
      collectionsById: {},
      notesById: {
        n1: note('n1', 'first', '2020-01-01T00:00:00Z', '2020-01-01T00:00:00Z'),
        n2: note('n2', 'third', '2024-01-01T00:00:00Z', '2024-01-01T00:00:00Z'),
        n3: note('n3', 'second', '2022-01-01T00:00:00Z', '2022-01-01T00:00:00Z')
      }
    };
    const tree: TreeNode[] = [
      noteNode('n1', 'first'),
      noteNode('n2', 'third'),
      noteNode('n3', 'second')
    ];
    const out = sortTree(tree, 'created', ctx, 'desc');
    expect(out.map((n) => n.id)).toEqual(['n2', 'n3', 'n1']);
  });

  it('created: falls back to name order when a node is not a note', () => {
    // Two folders under the `created` strategy exercise the non-note guard
    // in the comparator (folders have no created timestamp).
    const tree: TreeNode[] = [folder('f2', 'zeta'), folder('f1', 'alpha')];
    const out = sortTree(
      tree,
      'created',
      { notesById: {}, collectionsById: {} },
      'asc'
    );
    expect(out.map((n) => n.name)).toEqual(['alpha', 'zeta']);
  });

  it('alphabetical desc: reverses A→Z to Z→A', () => {
    const tree: TreeNode[] = [
      noteNode('n1', 'banana'),
      noteNode('n2', 'Apple'),
      noteNode('n3', 'cherry')
    ];
    const out = sortTree(
      tree,
      'alphabetical',
      { notesById: {}, collectionsById: {} },
      'desc'
    );
    expect(out.map((n) => n.name)).toEqual(['cherry', 'banana', 'Apple']);
  });

  it('orders rows that compare equal alike, however they are listed', () => {
    const twins = [
      noteNode('n1', 'Plan'),
      noteNode('n2', 'Plan'),
      { ...noteNode('n0', 'Plan'), position: 1 }
    ];
    const ids = (nodes: TreeNode[], direction: 'asc' | 'desc') =>
      sortTree(
        nodes,
        'alphabetical',
        { notesById: {}, collectionsById: {} },
        direction
      ).map((n) => n.id);
    for (const direction of ['asc', 'desc'] as const) {
      expect(ids(twins, direction)).toEqual(['n1', 'n2', 'n0']);
      expect(ids(twins.toReversed(), direction)).toEqual(['n1', 'n2', 'n0']);
    }
  });

  it('recurses into folder children with the same strategy', () => {
    const tree: TreeNode[] = [
      folder('f1', 'work', [noteNode('a', 'b'), noteNode('b', 'a')])
    ];
    const out = sortTree(tree, 'alphabetical', {
      notesById: {},
      collectionsById: {}
    });
    const f = out[0] as TreeNode & { children: TreeNode[] };
    expect((f as { children: TreeNode[] }).children.map((n) => n.name)).toEqual(
      ['a', 'b']
    );
  });

  it('modified: keeps notes in date order among folders when folders mix in', () => {
    settings.foldersFirst = false;
    try {
      const collection = (id: string, modified: string): Collection => ({
        id,
        parent_collection_id: null,
        name: id,
        position: 0,
        created: modified,
        modified
      });
      const ctx = {
        notesById: {
          a: note('a', 'a', '2024-03-01T00:00:00Z'),
          c: note('c', 'c', '2024-01-01T00:00:00Z')
        },
        collectionsById: { b: collection('b', '2024-02-01T00:00:00Z') }
      };
      for (const tree of [
        [noteNode('a', 'a'), folder('b', 'b'), noteNode('c', 'c')],
        [folder('b', 'b'), noteNode('c', 'c'), noteNode('a', 'a')],
        [noteNode('c', 'c'), noteNode('a', 'a'), folder('b', 'b')]
      ]) {
        const out = sortTree(tree, 'modified', ctx, 'asc');
        expect(out.map((n) => n.id)).toEqual(['c', 'b', 'a']);
      }
    } finally {
      settings.foldersFirst = true;
    }
  });

  it('skips sorting children of collapsed folders when shouldSortChildren returns false', () => {
    const collapsedChildren = [noteNode('n2', 'zeta'), noteNode('n1', 'alpha')];
    const openChildren = [noteNode('n4', 'delta'), noteNode('n3', 'beta')];
    const tree: TreeNode[] = [
      folder('closed', 'B', collapsedChildren),
      folder('open', 'A', openChildren)
    ];
    const out = sortTree(
      tree,
      'alphabetical',
      { notesById: {}, collectionsById: {} },
      'asc',
      (id) => id === 'open'
    );
    expect(out.map((n) => n.id)).toEqual(['open', 'closed']);
    expect(
      (out[0] as TreeNode & { children: TreeNode[] }).children.map(
        (n) => n.name
      )
    ).toEqual(['beta', 'delta']);
    // Collapsed folder keeps its original children reference untouched.
    expect((out[1] as TreeNode & { children: TreeNode[] }).children).toBe(
      collapsedChildren
    );
  });
});
