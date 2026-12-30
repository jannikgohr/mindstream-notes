import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import type { Collection } from '$lib/api';
import { toasts } from '$lib/components/toast.svelte';
import { pullProgress } from '$lib/sync/pull-progress.svelte';
import {
  movePickTarget,
  pickedInto,
  whenFoldersGo,
  type PickTarget
} from './gone-folders.svelte';
import { tree } from './tree.svelte';

const folder = (
  id: string,
  parent: string | null,
  meta: Partial<Collection> = {}
) => ({ id, name: id, parent_collection_id: parent, ...meta }) as Collection;

const share = { share_id: 's', shared_role: 'read_write' } as const;

function show(...folders: Collection[]) {
  tree.collectionsById = Object.fromEntries(folders.map((f) => [f.id, f]));
  flushSync();
}

/** A shell whose list is in folder `at` of `view`. */
function shellIn(view: 'home' | 'shared' | 'trash', at: string) {
  const shell = { at: at as string | null };
  stop = $effect.root(() => {
    whenFoldersGo(({ nearest }) => {
      const was = shell.at;
      if (was) shell.at = nearest(view, was);
      return shell.at === was ? null : was;
    });
  });
  flushSync();
  return shell;
}

const all = [
  folder('work', null),
  folder('plans', 'work'),
  folder('q1', 'plans')
];
let stop = () => {};

beforeEach(() => {
  toasts.items.length = 0;
  tree.ready = true;
  show(...all);
});

afterEach(() => {
  stop();
  pullProgress.running(false);
});

describe('a folder that goes', () => {
  it('leads to the nearest folder left, and says so once', () => {
    const shell = shellIn('home', 'q1');
    // In the trash with the folder it is in.
    show(all[0], folder('plans', 'work', { trashed: true }), all[2]);
    expect(shell.at).toBe('work');
    expect(toasts.items.map((t) => t.message)).toEqual([
      'The folder “q1” is no longer here.'
    ]);
    show();
    expect(shell.at).toBeNull();
    expect(toasts.items).toHaveLength(2);
  });

  it('finds the way up from folders that are deleted for good', () => {
    const shell = shellIn('home', 'q1');
    show(all[0]);
    expect(shell.at).toBe('work');
  });

  it('leaves a folder that moved to another view, and a share that ended', () => {
    show(...all, folder('team', null, share), folder('notes', 'team'));
    const home = shellIn('home', 'q1');
    show(all[0], folder('team', null, share), folder('plans', 'team'), all[2]);
    expect(home.at).toBe('work');
    stop();

    const shared = shellIn('shared', 'q1');
    show(all[0]);
    expect(shared.at).toBeNull();
    stop();

    show(folder('old', null, { trashed: true }));
    const trash = shellIn('trash', 'old');
    show(folder('old', null));
    expect(trash.at).toBeNull();
  });

  it('waits for the end of a sync that took a row out, not for a trashed one', () => {
    const shell = shellIn('home', 'q1');
    pullProgress.running(true);
    show(all[0], all[2]);
    expect(shell.at).toBe('q1');
    show(...all);
    show(all[0]);
    pullProgress.running(false);
    flushSync();
    expect(shell.at).toBe('work');

    show(...all);
    shell.at = 'q1';
    pullProgress.running(true);
    show(all[0], all[1], folder('q1', 'plans', { trashed: true }));
    expect(shell.at).toBe('plans');
  });

  it('knows the way up from what came during the sync that took it', () => {
    show();
    const shell = shellIn('home', 'q1');
    shell.at = null;
    pullProgress.running(true);
    show(...all);
    shell.at = 'q1';
    show(all[0]);
    pullProgress.running(false);
    flushSync();
    expect(shell.at).toBe('work');
    expect(toasts.items.at(-1)?.message).toContain('“q1”');
  });

  it('says nothing about the folder of a file picker before there is a file', () => {
    const target = { view: 'home', parentId: 'q1' } as PickTarget;
    const shared: PickTarget = { view: 'shared', parentId: 'q1' };
    stop = $effect.root(() => {
      whenFoldersGo((ways) => {
        movePickTarget(target, ways);
        movePickTarget(shared, ways);
        return null;
      });
    });
    show(all[0]);
    expect(toasts.items).toEqual([]);
    expect(pickedInto(target)).toBe('work');
    expect(pickedInto(shared)).toBeUndefined();
    expect(toasts.items).toHaveLength(2);
  });
});
