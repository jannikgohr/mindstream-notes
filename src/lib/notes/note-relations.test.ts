import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { NoteLinksAround, NoteSummary } from '$lib/api';
import { indexGraph } from '$lib/plugins/schema-graph';
import {
  clearNoteRelationsCache,
  loadLinksAround,
  loadNoteLinks,
  loadNoteRelations,
  noteLinkIds
} from './note-relations';

function summary(id: string): NoteSummary {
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
    note_kind: 'markdown'
  };
}

beforeEach(() => clearNoteRelationsCache());

describe('noteLinkIds', () => {
  it('extracts and deduplicates encoded note links', () => {
    expect(
      noteLinkIds(
        '[One](mindstream://note/note-1) and [Two](mindstream://note/a%20b) and [One](mindstream://note/note-1)'
      )
    ).toEqual(['note-1', 'a b']);
  });

  it('ignores ordinary and user links', () => {
    expect(
      noteLinkIds('[Web](https://example.com) [User](mindstream://user/alice)')
    ).toEqual([]);
  });
});

/** A lister over fixed links, which reads `around` the way storage does. */
function listerOf(all: Record<string, string[]>) {
  return vi.fn(async (around?: NoteLinksAround) =>
    Object.entries(all)
      .filter(
        ([id, targets]) =>
          !around ||
          around.of.includes(id) ||
          targets.some((target) => around.linkingTo.includes(target))
      )
      .map(([id, targets]) => ({ id, modified: '', targets }))
  );
}

describe('loadNoteRelations', () => {
  it('returns outgoing links and backlinks among live notes', async () => {
    const gone = summary('gone');
    gone.trashed = true;
    const lister = listerOf({ a: ['b', 'gone'], b: [], c: ['a'] });

    await expect(
      loadNoteRelations(
        'a',
        [summary('a'), summary('b'), summary('c'), gone],
        lister
      )
    ).resolves.toEqual({ outgoing: ['b'], backlinks: ['c'] });
    expect(lister).toHaveBeenCalledWith({ of: ['a'], linkingTo: ['a'] });
  });
});

describe('loadLinksAround', () => {
  // f links to a and is linked from b; c links to a; t is a tag on c and
  // d; e is two links away through b.
  const links: Record<string, string[]> = {
    f: ['a'],
    a: [],
    b: ['f'],
    c: ['a'],
    d: [],
    e: ['b'],
    far: ['e']
  };
  const tags: [string, string][] = [
    ['c', 'tag:t'],
    ['d', 'tag:t']
  ];
  const notes = Object.keys(links).map(summary);
  const node = (focus: string, depth: number) => ({
    nodes: [...Object.keys(links), 'tag:t'].map((id) => ({ id })),
    links: tags,
    focus,
    depth,
    orphans: true
  });
  const drawn = (graph: ReturnType<typeof indexGraph>) => ({
    nodes: graph.nodes.map((n) => n.id).sort(),
    pairs: [...graph.pairs]
  });

  it.each([
    ['f', 1],
    ['f', 2],
    ['tag:t', 1],
    ['tag:t', 2]
  ])(
    'draws around %s at depth %i as the whole vault would',
    async (focus, depth) => {
      const lister = listerOf(links);
      const near = await loadLinksAround(
        focus,
        depth,
        node(focus, depth).nodes.map((n) => n.id),
        tags,
        notes,
        lister
      );
      const whole = new Map(Object.entries(links));
      expect(drawn(indexGraph(node(focus, depth), near))).toEqual(
        drawn(indexGraph(node(focus, depth), whole))
      );
      expect(lister).not.toHaveBeenCalledWith(undefined);
    }
  );

  it('reads no further than the depth asks', async () => {
    const lister = listerOf(links);
    const near = await loadLinksAround(
      'f',
      1,
      Object.keys(links),
      [],
      notes,
      lister
    );
    expect([...near.keys()].sort()).toEqual(['a', 'b', 'f']);
  });
});

describe('loadNoteLinks', () => {
  it('reads a large vault’s links at once and reloads only notes changed since', async () => {
    const notes = Array.from({ length: 30 }, (_, i) => summary(`n${i}`));
    const lister = vi.fn(async () =>
      notes.map((note, i) => ({
        id: note.id,
        modified: note.modified,
        targets: [`n${(i + 1) % 30}`, 'gone']
      }))
    );
    const loader = vi.fn(async () => ({ body: '[n5](mindstream://note/n5)' }));

    const links = await loadNoteLinks(notes, loader, lister);
    expect(links.get('n0')).toEqual(['n1']);
    expect(lister).toHaveBeenCalledOnce();
    expect(loader).not.toHaveBeenCalled();

    notes[0] = { ...notes[0], modified: '2026-02-01T00:00:00Z' };
    expect((await loadNoteLinks(notes, loader, lister)).get('n0')).toEqual([
      'n5'
    ]);
    expect(lister).toHaveBeenCalledOnce();
    expect(loader).toHaveBeenCalledOnce();
    expect(loader).toHaveBeenCalledWith('n0');
  });
});
