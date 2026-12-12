import { describe, expect, it } from 'vitest';
import type { Collection, NoteSummary } from '$lib/api';
import { moveDestinations } from './move-destinations';

const folder = (
  id: string,
  parent: string | null,
  meta: Partial<Collection> = {}
): Collection =>
  ({
    id,
    parent_collection_id: parent,
    name: id,
    position: 0,
    ...meta
  }) as Collection;

const note = (id: string, parent: string | null): NoteSummary =>
  ({ id, parent_collection_id: parent, title: id }) as NoteSummary;

const byId = <T extends { id: string }>(list: T[]) =>
  Object.fromEntries(list.map((x) => [x.id, x]));

describe('moveDestinations', () => {
  const folders = byId([
    folder('b', null, { name: 'Beta' }),
    folder('a', null, { name: 'alpha' }),
    folder('a1', 'a', { name: 'Inner' }),
    folder('gone', null, { name: 'Gone', trashed: true }),
    folder('gone-child', 'gone', { name: 'Under gone' }),
    folder('club', null, {
      name: 'Book club',
      share_id: 'scope',
      shared_role: 'read_write'
    }),
    folder('club-sub', 'club', { name: 'Sub' })
  ]);

  it('lists Home in tree order with paths, leaving out shares and the trash', () => {
    const notes = byId([note('n', 'a1')]);
    const list = moveDestinations([{ kind: 'note', id: 'n' }], notes, folders);
    expect(list.map((d) => [d.id, d.path, d.depth, d.hasChildren])).toEqual([
      [null, '', 0, true],
      ['a', 'alpha', 1, true],
      ['a1', 'alpha / Inner', 2, false],
      ['b', 'Beta', 1, false]
    ]);
    expect(list.find((d) => d.id === 'a1')?.refusal).toBe('already_here');
    expect(list.find((d) => d.id === null)?.refusal).toBeNull();
  });

  it('refuses the root for a note already there', () => {
    const notes = byId([note('n', null)]);
    const [root] = moveDestinations(
      [{ kind: 'note', id: 'n' }],
      notes,
      folders
    );
    expect(root).toMatchObject({ id: null, refusal: 'already_here' });
  });

  it('is already here only when it holds every item', () => {
    const notes = byId([note('n1', null), note('n2', 'b')]);
    const list = moveDestinations(
      [
        { kind: 'note', id: 'n1' },
        { kind: 'note', id: 'n2' }
      ],
      notes,
      folders
    );
    expect(list.find((d) => d.id === null)?.refusal).toBeNull();
    expect(list.find((d) => d.id === 'b')?.refusal).toBeNull();
  });

  it('ignores items that move with a selected folder', () => {
    const notes = byId([note('n', 'a')]);
    const list = moveDestinations(
      [
        { kind: 'folder', id: 'a' },
        { kind: 'note', id: 'n' }
      ],
      notes,
      folders
    );
    expect(list.find((d) => d.id === null)?.refusal).toBe('already_here');
  });

  it("gives a selection inside a share that share's folders", () => {
    const notes = byId([note('n1', 'club'), note('n2', 'club')]);
    const list = moveDestinations(
      [
        { kind: 'note', id: 'n1' },
        { kind: 'note', id: 'n2' }
      ],
      notes,
      folders
    );
    expect(list.map((d) => [d.id, d.path, d.refusal])).toEqual([
      ['club', 'Book club', 'already_here'],
      ['club-sub', 'Book club / Sub', null]
    ]);
  });

  it('carries the move rule refusal', () => {
    const list = moveDestinations([{ kind: 'folder', id: 'a' }], {}, folders);
    expect(list.find((d) => d.id === 'a1')?.refusal).toBe('move_into_itself');
  });
});
