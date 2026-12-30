import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { flushSync, tick } from 'svelte';
import type { Collection, NoteSummary } from '$lib/api';
import { composeTree } from '$lib/api/tree';
import { purgeMany } from '$lib/api/tree-batch';
import { confirm } from '$lib/components/confirm-dialog.svelte';
import { clearTagFilter, toggleTagFilter } from '$lib/stores/tag-filter.svelte';
import { renameNote, tree } from '$lib/stores/tree.svelte';
import { authSession } from '$lib/api/auth.svelte';
import { pullProgress } from '$lib/sync/pull-progress.svelte';
import { ui } from '$lib/state.svelte';
import MobileNoteList from './MobileNoteList.svelte';
import {
  clearMobileBatchSelection,
  listPlaces,
  mobileBatchSelection,
  mobileState,
  setMobileBatchSelection,
  type MobileBatchItem
} from './state.svelte';

vi.mock('$lib/stores/tree.svelte', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/stores/tree.svelte')>()),
  renameNote: vi.fn()
}));
vi.mock('$lib/api/tree-batch', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api/tree-batch')>()),
  purgeMany: vi.fn(async () => ({
    notes: 0,
    folders: 0,
    changed: { collections: [], notes: [] },
    removed: { collections: [], notes: [] }
  }))
}));
vi.mock('$lib/components/confirm-dialog.svelte', () => ({
  alert: vi.fn(),
  confirm: vi.fn(async () => true)
}));

// See FileExplorer.svelte.test.ts.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

const T = '2024-01-01T00:00:00Z';

const sharedFolder = (id: string, role: string): Collection =>
  ({
    id,
    parent_collection_id: null,
    name: id,
    position: 0,
    created: T,
    modified: T,
    share_id: `share-${id}`,
    shared_role: role,
    shared_owner: 'alice',
    shared_by_me: false
  }) as Collection;

const note = (id: string, parent: string): NoteSummary =>
  ({
    id,
    parent_collection_id: parent,
    title: id,
    position: 0,
    created: T,
    modified: T,
    tags: [],
    trashed: false,
    favourite: false,
    pushed: false,
    note_kind: 'markdown'
  }) as NoteSummary;

function seed(collections: Collection[], notes: NoteSummary[]) {
  tree.tree = composeTree(collections, notes).tree;
  tree.collectionsById = Object.fromEntries(collections.map((c) => [c.id, c]));
  tree.notesById = Object.fromEntries(notes.map((n) => [n.id, n]));
}

function showSelection(items: MobileBatchItem[]) {
  render(MobileNoteList, { onOpenNote: () => {} });
  setMobileBatchSelection(items);
  flushSync();
}

const deleteButton = () =>
  screen.getByRole('button', { name: 'Delete' }) as HTMLButtonElement;

beforeEach(() => {
  seed(
    [
      sharedFolder('team', 'read_write'),
      sharedFolder('crew', 'read_write'),
      sharedFolder('board', 'read_only')
    ],
    [
      note('plan', 'team'),
      note('draft', 'team'),
      note('roster', 'crew'),
      note('minutes', 'board')
    ]
  );
  mobileState.view = 'shared';
  mobileState.currentFolderId = null;
});

afterEach(() => {
  cleanup();
  clearMobileBatchSelection();
  mobileState.view = 'home';
});

describe('MobileNoteList selection bar in the Shared tab', () => {
  it('offers no move, and deletes within one editable share', () => {
    mobileState.currentFolderId = 'team';
    showSelection([
      { kind: 'note', id: 'plan' },
      { kind: 'note', id: 'draft' }
    ]);
    expect(screen.queryByRole('button', { name: 'Move to…' })).toBeNull();
    expect(deleteButton().disabled).toBe(false);
  });

  it('disables Delete across shares, in a read-only share and on a share root', () => {
    showSelection([
      { kind: 'note', id: 'plan' },
      { kind: 'note', id: 'roster' }
    ]);
    expect(deleteButton().disabled).toBe(true);

    setMobileBatchSelection([{ kind: 'note', id: 'minutes' }]);
    flushSync();
    expect(deleteButton().disabled).toBe(true);

    setMobileBatchSelection([{ kind: 'folder', id: 'team' }]);
    flushSync();
    expect(deleteButton().disabled).toBe(true);
  });
});

describe('MobileNoteList with nothing in a shared folder', () => {
  it('speaks of the folder, and of adding a note only where that is allowed', () => {
    seed(
      [sharedFolder('team', 'read_write'), sharedFolder('board', 'read_only')],
      []
    );
    tree.ready = true;
    mobileState.currentFolderId = 'team';
    render(MobileNoteList, { onOpenNote: () => {} });
    expect(screen.getByText(/button to add a note/)).toBeTruthy();

    mobileState.currentFolderId = 'board';
    flushSync();
    expect(screen.getByText(/view only/)).toBeTruthy();
  });
});

describe('MobileNoteList trash', () => {
  it('deletes only the notes a tag filter shows', async () => {
    seed(
      [],
      [{ ...note('tagged', ''), tags: ['work'] }, { ...note('plain', '') }].map(
        (n) => ({ ...n, parent_collection_id: null, trashed: true })
      )
    );
    tree.ready = true;
    mobileState.view = 'trash';
    toggleTagFilter('work');
    try {
      render(MobileNoteList, { onOpenNote: () => {} });
      await fireEvent.click(
        screen.getByRole('button', { name: 'Delete 1 shown note' })
      );

      expect(vi.mocked(confirm).mock.lastCall?.[0].message).toContain(
        '1 note shown by the tag filter'
      );
      await vi.waitFor(() =>
        expect(purgeMany).toHaveBeenCalledWith([{ kind: 'note', id: 'tagged' }])
      );
    } finally {
      clearTagFilter();
    }
  });
});

describe('MobileNoteList with a long folder', () => {
  it("draws the rows near the view, says each one's place and selects them all", async () => {
    seed(
      [sharedFolder('team', 'read_write')],
      Array.from({ length: 300 }, (_, i) =>
        note(`note ${String(i).padStart(3, '0')}`, 'team')
      )
    );
    tree.ready = true;
    mobileState.currentFolderId = 'team';
    showSelection([{ kind: 'note', id: 'note 000' }]);

    const rows = screen.getAllByRole('listitem');
    expect(rows.length).toBeLessThan(120);
    expect(rows.at(-1)!.textContent).toContain('note 299');
    expect(rows.at(-1)!.getAttribute('aria-posinset')).toBe('300');
    expect(rows[0].getAttribute('aria-setsize')).toBe('300');

    await fireEvent.click(screen.getByRole('button', { name: 'Select all' }));
    expect(mobileBatchSelection.items).toHaveLength(300);
  });

  it('keeps a pressed row that a fling scrolled away, to end the press', async () => {
    let scrolled = 0;
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(
      function (this: Element) {
        const row = this.hasAttribute('data-row');
        return { top: row ? -scrolled : 0, height: 52 } as DOMRect;
      }
    );
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(520);
    seed(
      [sharedFolder('team', 'read_write')],
      Array.from({ length: 300 }, (_, i) =>
        note(`note ${String(i).padStart(3, '0')}`, 'team')
      )
    );
    tree.ready = true;
    mobileState.currentFolderId = 'team';
    try {
      const { container } = render(MobileNoteList, { onOpenNote: () => {} });
      const row = (name: string) =>
        screen.queryByRole('button', { name: new RegExp(`^${name}`) });
      const pressed = row('note 005')!;
      await fireEvent.pointerDown(pressed);
      scrolled = 150 * 52;
      await fireEvent.scroll(container.querySelector('.mobile-note-list')!);
      expect(row('note 150')).not.toBeNull();
      expect(row('note 006')).toBeNull();
      expect(row('note 005')).toBe(pressed);
      await fireEvent.pointerCancel(pressed);
    } finally {
      vi.restoreAllMocks();
    }
  });

  it('comes back to the same rows after a note, and opens a folder at its top', async () => {
    let list: HTMLElement;
    // Ten rows of 52 px in view, below 12 px of padding.
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(
      function (this: Element) {
        const scrolled =
          this.closest<HTMLElement>('.mobile-note-list')?.scrollTop ?? 0;
        const row = this.hasAttribute('data-row');
        return { top: row ? 12 - scrolled : 0, height: 52 } as DOMRect;
      }
    );
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(520);
    const name = (i: number) => `note ${String(i).padStart(3, '0')}`;
    const many = Array.from({ length: 300 }, (_, i) => note(name(i), 'team'));
    const folders = ['team', 'crew'].map((id) =>
      sharedFolder(id, 'read_write')
    );
    seed(folders, many);
    tree.ready = true;
    listPlaces.clear();
    mobileState.currentFolderId = 'team';
    const open = async () => {
      const shown = render(MobileNoteList, { onOpenNote: () => {} });
      list = shown.container.querySelector<HTMLElement>('.mobile-note-list')!;
      flushSync();
      await tick();
      await tick();
      return shown;
    };
    try {
      const before = await open();
      list!.scrollTop = 12 + 150 * 52 + 20;
      await fireEvent.scroll(list!);
      before.unmount();

      // The first row in view was the note opened, now the newest one, and
      // the one after it is gone. Two others are new above them.
      ui.activeNoteId = name(150);
      seed(folders, [
        many[150],
        note('new a', 'team'),
        note('new b', 'team'),
        ...many.filter((_, i) => i !== 150 && i !== 151)
      ]);
      const after = await open();
      expect(list!.scrollTop).toBe(12 + (3 + 150) * 52 + 20 - 2 * 52);
      expect(
        screen.getByRole('button', { name: new RegExp(`^${name(152)}`) })
      ).toBeTruthy();

      seed(
        folders,
        many.map((n) => ({ ...n, parent_collection_id: 'crew' }))
      );
      mobileState.currentFolderId = 'crew';
      flushSync();
      await tick();
      expect(list!.scrollTop).toBe(0);
      after.unmount();
    } finally {
      vi.restoreAllMocks();
      ui.activeNoteId = null;
    }
  });

  it('measures the grid once the notes are there, and skips whole lines of it', async () => {
    // Three columns of 128 px cards, 8 px apart, 10 lines in view.
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue({
      top: 0,
      height: 128
    } as DOMRect);
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(
      1360
    );
    vi.spyOn(window, 'getComputedStyle').mockReturnValue({
      display: 'grid',
      gridTemplateColumns: '100px 100px 100px',
      rowGap: '8px'
    } as CSSStyleDeclaration);
    mobileState.displayMode = 'grid';
    mobileState.currentFolderId = 'team';
    tree.ready = false;
    try {
      const { container } = render(MobileNoteList, { onOpenNote: () => {} });
      seed(
        [sharedFolder('team', 'read_write')],
        Array.from({ length: 301 }, (_, i) => note(`note ${i}`, 'team'))
      );
      flushSync();
      tree.ready = true;
      await tick();
      const cards = container.querySelectorAll('[data-row]').length;
      const gaps = [
        ...container.querySelectorAll<HTMLElement>('.col-span-full')
      ];
      expect(gaps).toHaveLength(1);
      // Line 101 holds the last card alone and is always drawn.
      const drawnLines = (cards - 1) / 3;
      expect(Number.isInteger(drawnLines)).toBe(true);
      expect(gaps[0].style.height).toBe(`${(100 - drawnLines) * 136 - 8}px`);
    } finally {
      vi.restoreAllMocks();
      mobileState.displayMode = 'list';
    }
  });
});

describe('MobileNoteList when something fails', () => {
  beforeEach(() => {
    tree.ready = true;
    mobileState.currentFolderId = 'team';
  });
  afterEach(() => {
    tree.error = null;
    vi.mocked(renameNote).mockReset();
  });

  it('keeps the list under a failed reload, and calls no list empty', () => {
    tree.error = 'disk I/O error';
    render(MobileNoteList, { onOpenNote: () => {} });
    expect(screen.getByRole('alert').textContent).toContain('disk I/O error');
    expect(screen.getByRole('button', { name: 'Try again' })).toBeTruthy();
    expect(screen.getAllByRole('listitem')).toHaveLength(2);

    seed([], []);
    mobileState.currentFolderId = null;
    mobileState.view = 'home';
    flushSync();
    expect(screen.queryByText(/No notes yet/)).toBeNull();
  });

  it('keeps the sheet with the name and the reason when a rename failed', async () => {
    vi.mocked(renameNote).mockRejectedValueOnce({
      code: 'database',
      message: 'disk I/O error'
    });
    render(MobileNoteList, { onOpenNote: () => {} });
    await fireEvent.click(
      screen.getAllByRole('button', { name: 'More actions' })[0]
    );
    await fireEvent.click(
      await screen.findByRole('menuitem', { name: /^Rename/ })
    );
    const input = await screen.findByDisplayValue('draft');
    await fireEvent.input(input, { target: { value: 'final' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    expect((await screen.findByRole('alert')).textContent?.trim()).toBe(
      "Couldn't rename to “final”: disk I/O error"
    );
    // The reason was for that name.
    await fireEvent.input(screen.getByDisplayValue('final'), {
      target: { value: 'final 2' }
    });
    expect(screen.queryByRole('alert')).toBeNull();

    await fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await vi.waitFor(() =>
      expect(screen.queryByDisplayValue('final 2')).toBeNull()
    );
  });
});

describe('MobileNoteList after a first download that failed', () => {
  afterEach(() => {
    pullProgress.completed(false);
    authSession.current = null;
  });

  it('says so in the place of an empty list, folders included', () => {
    seed([sharedFolder('team', 'read_write')], []);
    tree.ready = true;
    authSession.current = { username: 'ann', server_url: 'https://a.test/' };
    pullProgress.running(true);
    pullProgress.running(false);
    mobileState.currentFolderId = 'team';
    const { rerender } = render(MobileNoteList, { onOpenNote: () => {} });
    expect(screen.getByRole('alert').textContent).toContain("Couldn't get");
    expect(screen.queryByText(/folder is empty/)).toBeNull();

    // The line above the list says that the next try runs.
    void rerender({ notesComing: true });
    flushSync();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByText(/folder is empty/)).toBeNull();
  });
});
