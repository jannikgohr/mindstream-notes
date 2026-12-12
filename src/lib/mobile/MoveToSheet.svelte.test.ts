import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';
import type { Collection, NoteSummary } from '$lib/api';
import { tick } from 'svelte';
import { tree } from '$lib/stores/tree.svelte';
import MoveToSheet, { type MoveTarget } from './MoveToSheet.svelte';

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
    shared_by_me: false,
    ...meta
  }) as Collection;

function seed(collections: Collection[]) {
  tree.collectionsById = Object.fromEntries(collections.map((c) => [c.id, c]));
  tree.notesById = {};
}

function show(target: MoveTarget) {
  render(MoveToSheet, {
    props: { target, onPick: () => {}, onClose: () => {} }
  });
}

const target = (name: string) =>
  screen.queryByRole('button', { name }) as HTMLButtonElement | null;

afterEach(cleanup);

describe('MoveToSheet', () => {
  it('offers a folder you share only folders of your own', () => {
    seed([
      folder('Projects', null),
      folder('Mine', null, { shared_by_me: true, share_id: 'mine' }),
      folder('Theirs', null, { share_id: 'theirs', shared_role: 'admin' })
    ]);
    show({ kind: 'folder', id: 'Mine', currentParent: null });
    expect(target('Projects')?.disabled).toBe(false);
    expect(target('Theirs')).toBeNull();
  });

  it('shows why a folder is disabled under its name', () => {
    seed([
      folder('club', null, { name: 'Book club' }),
      folder('sub', 'club', { name: 'Book sub' })
    ]);
    show({ kind: 'folder', id: 'club', currentParent: null });
    const row = target('Book club');
    expect(row?.disabled).toBe(true);
    const reason = 'Cannot move a folder into itself or one of its children.';
    expect(screen.getByText(reason)).toBeTruthy();
    const describedBy = row?.getAttribute('aria-describedby') ?? '';
    expect(document.getElementById(describedBy)?.textContent?.trim()).toBe(
      reason
    );
  });

  it('disables the root for a note already there', () => {
    seed([folder('Projects', null)]);
    tree.notesById = {
      n1: { id: 'n1', parent_collection_id: null } as NoteSummary
    };
    show({ kind: 'note', id: 'n1', currentParent: null });
    expect(target('Root')?.disabled).toBe(true);
    expect(screen.getByText('Already in this folder')).toBeTruthy();
    expect(target('Projects')?.disabled).toBe(false);
  });

  it("shows a folder's subfolders once it is expanded", async () => {
    seed([folder('Projects', null), folder('Inner', 'Projects')]);
    show({ kind: 'folder', id: 'missing', currentParent: null });
    expect(target('Inner')).toBeNull();
    screen.getByRole('button', { name: 'Expand folder' }).click();
    await tick();
    expect(target('Inner')).not.toBeNull();
  });
});
