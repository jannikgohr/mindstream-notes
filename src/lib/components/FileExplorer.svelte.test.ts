import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor
} from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { trashCounts } from '$lib/api';
import { authSession } from '$lib/api/auth.svelte';
import { syncNow } from '$lib/api/sync';
import { pullProgress } from '$lib/sync/pull-progress.svelte';
import { emptyTrash } from '$lib/api/data';
import { purgeMany } from '$lib/api/tree-batch';
import type { Collection, NoteSummary, TreeItemRef } from '$lib/api';
import { composeTree } from '$lib/api/tree';
import { moveRefusalMessage } from '$lib/stores/move-rules';
import {
  createNoteIn,
  loadTree,
  moveManyTo,
  renameNote,
  tree
} from '$lib/stores/tree.svelte';
import typstManifest from '../../../plugins/typst/manifest.json';
import {
  registerPlugin,
  resetPluginRegistry
} from '$lib/plugins/registry.svelte';
import { takesNewNoteCursor } from '$lib/editor/new-note-focus';
import { clearTagFilter, toggleTagFilter } from '$lib/stores/tag-filter.svelte';
import { alert, confirm } from './confirm-dialog.svelte';
import { toasts } from './toast.svelte';
import { FILE_TREE_TOOLBAR_STORAGE_KEY } from './file-tree-toolbar-preferences';
import FileExplorer from './FileExplorer.svelte';

vi.mock('$lib/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api')>()),
  trashCounts: vi.fn(async () => ({ notes: 0, folders: 0 }))
}));
vi.mock('$lib/api/sync', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api/sync')>()),
  syncNow: vi.fn(async () => {
    throw new Error('offline');
  })
}));
vi.mock('$lib/api/data', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api/data')>()),
  emptyTrash: vi.fn(async () => ({ notes: 0, folders: 0 }))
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
vi.mock('./confirm-dialog.svelte', () => ({
  alert: vi.fn(),
  confirm: vi.fn()
}));
vi.mock('$lib/stores/tree.svelte', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/stores/tree.svelte')>()),
  createNoteIn: vi.fn(),
  loadTree: vi.fn(async () => {}),
  moveManyTo: vi.fn(async () => ({ moved: 0, skipped: 0 })),
  renameNote: vi.fn()
}));
// happy-dom's parsed comments fail `instanceof Comment`, so Svelte does not
// skip the anchor that opens a fragment and renders the wrong nodes.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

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

const note = (
  id: string,
  parent: string | null,
  meta: Partial<NoteSummary> = {}
): NoteSummary =>
  ({
    id,
    title: id,
    parent_collection_id: parent,
    position: 0,
    ...meta
  }) as NoteSummary;

function seed(collections: Collection[], notes: NoteSummary[]) {
  tree.collectionsById = Object.fromEntries(collections.map((c) => [c.id, c]));
  tree.notesById = Object.fromEntries(notes.map((n) => [n.id, n]));
  tree.tree = composeTree(collections, notes).tree;
  tree.ready = true;
}

const row = (name: string) => screen.getByRole('button', { name });

/** A drop whose drag started in another window: no dragstart here. */
async function foreignDrop(target: HTMLElement, items: TreeItemRef[]) {
  const dataTransfer = new DataTransfer();
  dataTransfer.setData('application/x-tree-items', JSON.stringify(items));
  const over = await fireEvent.dragOver(target, { dataTransfer });
  await fireEvent.drop(target, { dataTransfer });
  return { accepted: !over };
}

const errors = () =>
  toasts.items.filter((t) => t.variant === 'error').map((t) => t.message);

beforeEach(() => {
  toasts.items.length = 0;
  vi.mocked(moveManyTo).mockClear();
});

afterEach(cleanup);

describe('FileExplorer Shared view, drag from another window', () => {
  beforeEach(() => {
    seed(
      [
        folder('Read only', null, { share_id: 'ro', shared_role: 'read_only' }),
        folder('Writable', null, { share_id: 'rw', shared_role: 'admin' }),
        folder('Drafts', 'Writable')
      ],
      [note('Kept', 'Read only'), note('Idea', 'Drafts')]
    );
    render(FileExplorer, {
      props: { source: 'shared', onOpenNote: () => {} }
    });
  });

  it('refuses a drop into a read-only share and says why', async () => {
    const { accepted } = await foreignDrop(row('Read only'), [
      { kind: 'note', id: 'Idea' }
    ]);
    expect(accepted).toBe(true);
    expect(errors()).toEqual([moveRefusalMessage('move_read_only')]);
    expect(moveManyTo).not.toHaveBeenCalled();
  });

  it('refuses a folder dropped onto itself and says why', async () => {
    await fireEvent.click(row('Writable'));
    await foreignDrop(row('Drafts'), [{ kind: 'folder', id: 'Drafts' }]);
    expect(errors()).toEqual([moveRefusalMessage('move_into_itself')]);
    expect(moveManyTo).not.toHaveBeenCalled();
  });

  it('moves an item within a read-write share', async () => {
    await foreignDrop(row('Writable'), [{ kind: 'note', id: 'Idea' }]);
    expect(errors()).toEqual([]);
    expect(moveManyTo).toHaveBeenCalledWith(
      [{ kind: 'note', id: 'Idea' }],
      'Writable'
    );
  });
});

describe('FileExplorer Trash view', () => {
  it('counts Empty trash as the purge does', async () => {
    // A trashed folder holding a received share stays, but the note trashed
    // inside it on its own goes.
    vi.mocked(trashCounts).mockResolvedValue({ notes: 1, folders: 0 });
    seed(
      [
        folder('Holder', null, { trashed: true, space_id: 'vault' }),
        folder('Theirs', 'Holder', {
          share_id: 'rw',
          shared_role: 'read_write',
          space_id: 'rw'
        })
      ],
      [note('Loose', 'Holder', { trashed: true, space_id: 'vault' })]
    );
    render(FileExplorer, { props: { source: 'trash', onOpenNote: () => {} } });
    await vi.mocked(trashCounts).mock.results[0]?.value;
    await tick();
    const button = screen.getByRole('button', { name: 'Empty trash' });
    expect((button as HTMLButtonElement).disabled).toBe(false);
  });

  it('is not emptied while notes arrive', async () => {
    vi.mocked(trashCounts).mockResolvedValue({ notes: 1, folders: 1 });
    vi.mocked(confirm).mockResolvedValue(true);
    seed(
      [folder('Half here', null, { trashed: true, space_id: 'vault' })],
      [note('First', 'Half here', { space_id: 'vault' })]
    );
    render(FileExplorer, { props: { source: 'trash', onOpenNote: () => {} } });
    await vi.mocked(trashCounts).mock.results[0]?.value;
    await tick();
    pullProgress.running(true);
    pullProgress.brought();
    try {
      await fireEvent.click(
        screen.getByRole('button', { name: 'Empty trash' })
      );
      await vi.waitFor(() => expect(alert).toHaveBeenCalledOnce());
      expect(emptyTrash).not.toHaveBeenCalled();
    } finally {
      pullProgress.running(false);
    }
  });

  it('empties only the notes a tag filter shows', async () => {
    vi.mocked(trashCounts).mockResolvedValue({ notes: 5, folders: 1 });
    const inVault = (tags: string[], trashed = true) => ({
      tags,
      trashed,
      space_id: 'vault'
    });
    seed(
      [
        folder('Mixed', null, { trashed: true, space_id: 'vault' }),
        folder('Theirs', null, {
          share_id: 'rw',
          shared_role: 'read_write',
          space_id: 'rw'
        })
      ],
      [
        note('Shown inside', 'Mixed', inVault(['work'], false)),
        note('Hidden inside', 'Mixed', inVault([], false)),
        note('Shown loose', null, inVault(['work/urgent'])),
        note('Retagged loose', null, inVault(['work'])),
        note('Hidden loose', null, inVault(['home'])),
        note('Not mine', 'Theirs', {
          tags: ['work'],
          trashed: true,
          space_id: 'rw'
        })
      ]
    );
    toggleTagFilter('work');
    try {
      render(FileExplorer, {
        props: { source: 'trash', onOpenNote: () => {} }
      });
      // While the question is open, a sync restores one note and takes the
      // tag off another.
      vi.mocked(confirm).mockImplementation(async () => {
        tree.notesById = {
          ...tree.notesById,
          'Shown loose': { ...tree.notesById['Shown loose'], trashed: false },
          'Retagged loose': { ...tree.notesById['Retagged loose'], tags: [] }
        };
        return true;
      });
      await fireEvent.click(
        screen.getByRole('button', { name: 'Empty trash' })
      );

      expect(vi.mocked(confirm).mock.lastCall?.[0].message).toContain(
        '3 notes shown by the tag filter'
      );
      await vi.waitFor(() =>
        expect(purgeMany).toHaveBeenCalledWith([
          { kind: 'note', id: 'Shown inside' }
        ])
      );
      expect(emptyTrash).not.toHaveBeenCalled();
    } finally {
      clearTagFilter();
    }
  });
});

describe('FileExplorer Home view', () => {
  afterEach(resetPluginRegistry);

  describe('a folder a drag waits on', () => {
    beforeEach(() => {
      vi.useFakeTimers();
      seed([folder('Closed', null)], [note('Inside', 'Closed')]);
      render(FileExplorer, { props: { source: 'home', onOpenNote: () => {} } });
    });
    afterEach(() => vi.useRealTimers());

    /** The pointer enters `to` and leaves `from`, in the order the browsers
     *  report it. WebKit names no `relatedTarget`. */
    async function cross(from: Element | null, to: Element | null) {
      const dataTransfer = new DataTransfer();
      if (to) await fireEvent.dragEnter(to, { dataTransfer });
      if (from) await fireEvent.dragLeave(from, { dataTransfer });
      if (to) await fireEvent.dragOver(to, { dataTransfer });
    }

    it('opens while the pointer moves within its row', async () => {
      await cross(null, row('Closed'));
      vi.advanceTimersByTime(300);
      await cross(row('Closed'), row('Closed').firstElementChild);
      vi.advanceTimersByTime(300);
      await tick();
      expect(row('Inside')).toBeTruthy();
    });

    it('stays closed after a dropped file nothing can use', async () => {
      const dataTransfer = new DataTransfer();
      dataTransfer.items.add(new File([''], 'notes.txt'));
      const swallow = (event: Event) => event.stopPropagation();
      await fireEvent.dragOver(row('Closed'), { dataTransfer });
      // The file-drop router stops such a drop before it reaches the row.
      window.addEventListener('drop', swallow, true);
      await fireEvent.drop(row('Closed'), { dataTransfer });
      window.removeEventListener('drop', swallow, true);
      vi.advanceTimersByTime(1000);
      await tick();
      expect(screen.queryByRole('button', { name: 'Inside' })).toBeNull();
    });

    it('stays closed once the drag has left the window', async () => {
      await cross(null, row('Closed'));
      await cross(row('Closed'), null);
      vi.advanceTimersByTime(1000);
      await tick();
      expect(screen.queryByRole('button', { name: 'Inside' })).toBeNull();
    });
  });

  it('offers a plugin note kind in the toolbar menu, named before it exists', async () => {
    registerPlugin(typstManifest);
    seed([], []);
    render(FileExplorer, { props: { source: 'home', onOpenNote: () => {} } });
    await fireEvent.click(row('More actions'));
    await fireEvent.click(
      await screen.findByRole('menuitem', { name: 'Typst document' })
    );
    expect(
      await screen.findByDisplayValue('Untitled Typst document')
    ).toBeTruthy();
  });

  it('keeps the saved place of a plugin note kind loaded after the toolbar', async () => {
    localStorage.setItem(
      FILE_TREE_TOOLBAR_STORAGE_KEY,
      JSON.stringify({
        toolbar: ['plugin-template:com.mindstream.typst:document', 'note'],
        more: ['folder', 'drawing', 'ink', 'pdf', 'kanban']
      })
    );
    seed([], []);
    render(FileExplorer, { props: { source: 'home', onOpenNote: () => {} } });
    await tick();
    registerPlugin(typstManifest);
    expect(await screen.findByText('Typst document')).toBeTruthy();
    localStorage.removeItem(FILE_TREE_TOOLBAR_STORAGE_KEY);
  });
});

describe('FileExplorer when something fails', () => {
  const failure = { code: 'database', message: 'disk I/O error' };
  const field = (name: string) =>
    screen.findByDisplayValue<HTMLInputElement>(name);

  beforeEach(() => {
    seed([folder('Work', null)], [note('Plan', null)]);
    render(FileExplorer, { props: { source: 'home', onOpenNote: () => {} } });
  });
  afterEach(() => {
    vi.mocked(createNoteIn).mockReset();
    vi.mocked(renameNote).mockReset();
    tree.error = null;
  });

  async function typeNewNote(name: string) {
    await fireEvent.click(row('More actions'));
    await fireEvent.click(
      await screen.findByRole('menuitem', { name: 'New note' })
    );
    const input = await field('Untitled');
    await waitFor(() => expect(document.activeElement).toBe(input));
    await fireEvent.input(input, { target: { value: name } });
    return input;
  }

  it('brings the field back with the name when a note could not be created', async () => {
    vi.mocked(createNoteIn).mockRejectedValue(failure);
    await fireEvent.keyDown(await typeNewNote('Trip'), { key: 'Enter' });

    const again = await field('Trip');
    expect(errors()).toEqual(["Couldn't create “Trip”: disk I/O error"]);
    await waitFor(() => expect(document.activeElement).toBe(again));
    await fireEvent.keyDown(again, { key: 'Enter' });
    await waitFor(() => expect(createNoteIn).toHaveBeenCalledTimes(2));
  });

  it('takes a name being typed out of a folder that goes', async () => {
    vi.mocked(createNoteIn).mockResolvedValue('n9');
    seed([folder('Work', null), folder('Q1', 'Work')], []);
    await tick();
    await fireEvent.click(row('Work'));
    await fireEvent.contextMenu(row('Q1'));
    await fireEvent.click(
      await screen.findByRole('menuitem', { name: 'New note' })
    );
    const input = await field('Untitled');
    await fireEvent.input(input, { target: { value: 'Trip' } });

    // A sync takes its folders out, and the field with them.
    pullProgress.running(true);
    seed([folder('Q1', 'Work')], []);
    await fireEvent.blur(input);
    await new Promise((done) => setTimeout(done));
    expect(createNoteIn).not.toHaveBeenCalled();
    seed([folder('Work', null)], []);
    pullProgress.running(false);
    await tick();
    const moved = await field('Trip');
    expect(toasts.items.map((t) => t.message)).toEqual([
      'The folder “Q1” is no longer here.'
    ]);
    await waitFor(() => expect(document.activeElement).toBe(moved));
    expect(createNoteIn).not.toHaveBeenCalled();
    await fireEvent.keyDown(moved, { key: 'Enter' });
    expect(createNoteIn).toHaveBeenCalledWith('Work', 'Trip', 'markdown');
  });

  it('sends the cursor to the text of a note named with Enter', async () => {
    vi.mocked(createNoteIn).mockResolvedValue('n9');
    const onOpenNote = vi.fn();
    cleanup();
    render(FileExplorer, { props: { source: 'home', onOpenNote } });
    await fireEvent.keyDown(await typeNewNote('Trip'), { key: 'Enter' });
    await waitFor(() => expect(onOpenNote).toHaveBeenCalledWith('n9'));
    expect(takesNewNoteCursor('n9')).toBe(true);

    onOpenNote.mockClear();
    await fireEvent.blur(await typeNewNote('Trip'));
    await waitFor(() => expect(onOpenNote).toHaveBeenCalledWith('n9'));
    expect(takesNewNoteCursor('n9')).toBe(false);
  });

  it('leaves the focus where the user went when the field comes back', async () => {
    vi.mocked(createNoteIn).mockRejectedValue(failure);
    await typeNewNote('Trip');
    row('Work').focus();

    await waitFor(() => expect(errors()).toHaveLength(1));
    await field('Trip');
    expect(document.activeElement).toBe(row('Work'));
    expect(createNoteIn).toHaveBeenCalledTimes(1);
  });

  it('gives the focus to a rename started after a note could not be created', async () => {
    vi.mocked(createNoteIn).mockRejectedValue(failure);
    await typeNewNote('Trip');
    row('Work').focus();
    await waitFor(() => expect(errors()).toHaveLength(1));
    await field('Trip');

    await fireEvent.contextMenu(row('Plan'));
    await fireEvent.click(
      await screen.findByRole('menuitem', { name: /^Rename/ })
    );
    const input = await field('Plan');
    await waitFor(() => expect(document.activeElement).toBe(input));
    expect(screen.queryByDisplayValue('Trip')).toBeNull();
  });

  it('keeps the typed name when a rename failed', async () => {
    vi.mocked(renameNote).mockRejectedValue(failure);
    await fireEvent.contextMenu(row('Plan'));
    await fireEvent.click(
      await screen.findByRole('menuitem', { name: /^Rename/ })
    );
    const input = await field('Plan');
    await fireEvent.input(input, { target: { value: 'Plan B' } });
    await fireEvent.keyDown(input, { key: 'Enter' });

    await field('Plan B');
    expect(errors()).toEqual(["Couldn't rename to “Plan B”: disk I/O error"]);
  });

  it('keeps the tree under a failed reload and offers another', async () => {
    tree.error = 'disk I/O error';
    await tick();
    expect(screen.getByRole('alert').textContent).toContain('disk I/O error');
    expect(row('Plan')).toBeTruthy();
    vi.mocked(loadTree).mockClear();
    await fireEvent.click(row('Try again'));
    expect(loadTree).toHaveBeenCalledTimes(1);
  });
});

describe('FileExplorer after a first download that failed', () => {
  beforeEach(() => {
    seed([], []);
    authSession.current = { username: 'ann', server_url: 'https://a.test/' };
    pullProgress.running(true);
    pullProgress.running(false);
    render(FileExplorer, { props: { source: 'home', onOpenNote: () => {} } });
  });
  afterEach(() => {
    pullProgress.completed(false);
    authSession.current = null;
    tree.error = null;
  });

  it('says so in the place of an empty vault, and offers another try', async () => {
    expect(screen.getByRole('alert').textContent).toContain("Couldn't get");
    expect(screen.queryByText(/No notes yet/)).toBeNull();
    vi.mocked(syncNow).mockClear();
    await fireEvent.click(row('Try again'));
    expect(syncNow).toHaveBeenCalledTimes(1);

    pullProgress.completed(false);
    await tick();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.getByText(/No notes yet/)).toBeTruthy();
  });

  it('leaves the word to a vault that cannot be read', async () => {
    tree.error = 'disk I/O error';
    await tick();
    expect(screen.getAllByRole('alert')).toHaveLength(1);
    expect(screen.getByRole('alert').textContent).toContain('disk I/O error');
  });
});
