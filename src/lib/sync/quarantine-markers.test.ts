import { describe, expect, it } from 'vitest';
import type { TreeNode } from '$lib/api';
import type { QuarantinedItem } from '$lib/api/quarantine';
import { markerRow, markersByRow, shownTree } from './quarantine-markers';

function folder(id: string, children: TreeNode[] = []): TreeNode {
  return {
    kind: 'folder',
    id,
    name: id,
    position: 0,
    parent_collection_id: null,
    children
  };
}

function note(id: string): TreeNode {
  return {
    kind: 'note',
    id,
    name: id,
    position: 0,
    parent_collection_id: null
  };
}

function item(over: Partial<QuarantinedItem>): QuarantinedItem {
  return {
    space: 'share',
    uid: 'uid',
    reason: 'payload',
    kind: 'note',
    deleted: false,
    seen_at: '2026-12-03T00:00:00Z',
    note_id: null,
    folder_id: null,
    title: null,
    space_top: null,
    writable: true,
    ...over
  };
}

// share/
//   projects/
//     plans (note)
//   loose (note)
// mine (note)
const nodes = [
  folder('share', [folder('projects', [note('plans')]), note('loose')]),
  note('mine')
];

describe('quarantine markers', () => {
  it('marks a row the user can see on itself', () => {
    const tree = shownTree(nodes, { share: true, projects: true });
    expect(markerRow(item({ note_id: 'plans' }), tree)).toBe('note:plans');
    expect(markerRow(item({ note_id: 'mine', space: null }), tree)).toBe(
      'note:mine'
    );
  });

  it('marks the outermost closed folder above a hidden row and moves down as folders open', () => {
    const plans = item({ note_id: 'plans' });
    expect(markerRow(plans, shownTree(nodes, {}))).toBe('folder:share');
    expect(markerRow(plans, shownTree(nodes, { projects: true }))).toBe(
      'folder:share'
    );
    expect(markerRow(plans, shownTree(nodes, { share: true }))).toBe(
      'folder:projects'
    );
    expect(
      markerRow(plans, shownTree(nodes, { share: true, projects: true }))
    ).toBe('note:plans');
  });

  it('marks the top of the shared folder for an item without a row', () => {
    const tree = shownTree(nodes, { share: true });
    expect(markerRow(item({ space_top: 'share' }), tree)).toBe('folder:share');
    // A row the view leaves out counts as none.
    expect(
      markerRow(item({ note_id: 'filtered-out', space_top: 'share' }), tree)
    ).toBe('folder:share');
  });

  it('marks nothing for a vault item with no row', () => {
    const tree = shownTree(nodes, { share: true });
    expect(markerRow(item({ space: null }), tree)).toBeNull();
  });

  it('collects the items each row stands for', () => {
    const tree = shownTree(nodes, {});
    const rows = markersByRow(
      [
        item({ uid: 'a', note_id: 'plans' }),
        item({ uid: 'b', folder_id: 'projects' }),
        item({ uid: 'c', space: null, note_id: 'mine' }),
        item({ uid: 'd', space: null })
      ],
      tree
    );
    expect([...rows.keys()].sort()).toEqual(['folder:share', 'note:mine']);
    expect(rows.get('folder:share')?.map((i) => i.uid)).toEqual(['a', 'b']);
  });
});
