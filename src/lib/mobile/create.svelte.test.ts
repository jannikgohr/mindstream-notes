import { describe, expect, it } from 'vitest';
import type { Collection } from '$lib/api';
import { createTargetFor } from './create.svelte';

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
