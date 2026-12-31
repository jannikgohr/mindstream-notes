import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// Mock the api module BEFORE importing the store so the import binding picks
// up the mocked version. Vitest's vi.mock is hoisted automatically.
const saveNoteMock = vi.fn();
const updateCollectionMock = vi.fn();
const createNoteMock = vi.fn();
const createCollectionMock = vi.fn();
const importPdfNoteMock = vi.fn();
const moveManyMock = vi.fn();
const trashManyMock = vi.fn();
const restoreManyMock = vi.fn();
const purgeManyMock = vi.fn();
const emptyTrashCmdMock = vi.fn();
const loadTreeMock = vi.fn();
const leaveSharedCollectionMock = vi.fn();
const stopSharingCollectionMock = vi.fn();
const runSyncMock = vi.fn();
const setPdfTextMock = vi.fn();
const extractPdfTextMock = vi.fn();
const saveEditorsMock = vi.fn();
const setNoteFavouriteMock = vi.fn();

vi.mock('$lib/api', () => ({
  saveNote: (...args: unknown[]) => saveNoteMock(...args),
  setNoteFavourite: (...args: unknown[]) => setNoteFavouriteMock(...args),
  updateCollection: (...args: unknown[]) => updateCollectionMock(...args),
  createNote: (...args: unknown[]) => createNoteMock(...args),
  createCollection: (...args: unknown[]) => createCollectionMock(...args),
  importPdfNote: (...args: unknown[]) => importPdfNoteMock(...args),
  moveMany: (...args: unknown[]) => moveManyMock(...args),
  trashMany: (...args: unknown[]) => trashManyMock(...args),
  restoreMany: (...args: unknown[]) => restoreManyMock(...args),
  purgeMany: (...args: unknown[]) => purgeManyMock(...args),
  setPdfText: (...args: unknown[]) => setPdfTextMock(...args),
  emptyTrashCmd: (...args: unknown[]) => emptyTrashCmdMock(...args),
  loadTree: (...args: unknown[]) => loadTreeMock(...args),
  leaveSharedCollection: (...args: unknown[]) =>
    leaveSharedCollectionMock(...args),
  stopSharingCollection: (...args: unknown[]) =>
    stopSharingCollectionMock(...args)
}));

vi.mock('$lib/editor/suspend-flush', () => ({
  flushPendingEditorSaves: (...args: unknown[]) => saveEditorsMock(...args),
  flushEditorSavesOnce: (...args: unknown[]) => saveEditorsMock(...args),
  takeInHeldEdits: () => {}
}));

vi.mock('$lib/sync/runner', () => ({
  runSync: (...args: unknown[]) => runSyncMock(...args)
}));

// pdf.js text extraction pulls in the worker bundle — stub it.
vi.mock('$lib/pdf/extract-text', () => ({
  extractPdfText: (...args: unknown[]) => extractPdfTextMock(...args)
}));

// Avoid pulling state.svelte (which depends on browser localStorage etc.)
vi.mock('$lib/state.svelte', () => ({
  ui: { activeNoteId: null }
}));

const settingMock = vi.fn((_id: string): unknown => undefined);
vi.mock('$lib/settings/store.svelte', () => ({
  getSettingValue: (id: string) => settingMock(id)
}));

import {
  addNoteTag,
  allTagsInUse,
  applyNoteChange,
  applyTreeChange,
  createCollectionIn,
  createNoteIn,
  emptyTrash,
  ensureNoteLoaded,
  ensureTreeLoaded,
  importPdfIn,
  leaveSharedCollection,
  loadTree,
  moveManyTo,
  moveCollectionTo,
  moveNoteTo,
  normalizeTagPath,
  purgeMany,
  removeNoteTag,
  renameCollection,
  renameNote,
  restoreMany,
  restoreCollection,
  restoreNote,
  setNoteBody,
  setNoteFavourite,
  setNoteTags,
  stopSharingCollection,
  tree,
  trashMany,
  trashCollection,
  trashNote
} from './tree.svelte';
import { showTagFilterControl, tagFilter } from './tag-filter.svelte';

import type { NoteSummary, TreeChange, TreeNode } from '$lib/api';
import { listen, TauriEventName } from '$lib/api/events';

const seedNote = (over: Partial<NoteSummary> = {}): NoteSummary => ({
  id: 'n1',
  parent_collection_id: null,
  title: 'seed',
  position: 0,
  created: '2024-01-01',
  modified: '2024-01-01',
  tags: [],
  trashed: false,
  favourite: false,
  pushed: true,
  note_kind: 'markdown',
  ...over
});

/** A batch command's answer that names no rows. */
const change = (notes: number, folders: number): TreeChange => ({
  notes,
  folders,
  changed: { collections: [], notes: [] },
  removed: { collections: [], notes: [] }
});

beforeEach(() => {
  saveNoteMock.mockReset().mockImplementation(async (input) => ({
    ...seedNote({ id: input.id }),
    body: '',
    yrs_state: [],
    ...input
  }));
  updateCollectionMock.mockReset().mockImplementation(async (input) => ({
    id: input.id,
    name: 'Folder',
    parent_collection_id: null,
    position: 0,
    created: 'now',
    modified: 'now',
    ...input
  }));
  createNoteMock.mockReset().mockResolvedValue(undefined);
  moveManyMock.mockReset().mockResolvedValue(change(1, 1));
  saveEditorsMock.mockReset().mockResolvedValue(undefined);
  trashManyMock.mockReset().mockResolvedValue(change(2, 0));
  restoreManyMock.mockReset().mockResolvedValue(change(0, 2));
  purgeManyMock.mockReset().mockResolvedValue(change(3, 4));
  createCollectionMock.mockReset().mockResolvedValue({ id: 'coll_new' });
  importPdfNoteMock.mockReset().mockResolvedValue({ id: 'note_pdf' });
  setPdfTextMock.mockReset().mockResolvedValue(undefined);
  extractPdfTextMock.mockReset().mockResolvedValue('extracted pdf text');
  emptyTrashCmdMock.mockReset().mockResolvedValue({ notes: 2, folders: 1 });
  runSyncMock.mockReset().mockResolvedValue(undefined);
  createNoteMock.mockResolvedValue({ id: 'note_new', pushed: true });
  loadTreeMock.mockReset().mockResolvedValue({
    tree: [],
    notesById: {},
    collectionsById: {}
  });
  tree.notesById = {};
  tree.collectionsById = {};
  tree.tree = [];
  tree.ready = false;
  tree.loading = false;
  tree.error = null;
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('moveNoteTo', () => {
  it('passes parent_collection_id=null for "move to root"', async () => {
    await moveNoteTo('note_1', null);
    expect(saveNoteMock).toHaveBeenCalledTimes(1);
    expect(saveNoteMock).toHaveBeenCalledWith({
      id: 'note_1',
      parent_collection_id: null
    });
  });

  it('passes the target collection id otherwise', async () => {
    await moveNoteTo('note_1', 'coll_42');
    expect(saveNoteMock).toHaveBeenCalledWith({
      id: 'note_1',
      parent_collection_id: 'coll_42'
    });
  });
});

describe('moveCollectionTo', () => {
  it('moves the folder like a drop does', async () => {
    await moveCollectionTo('coll_1', null);
    expect(moveManyMock).toHaveBeenCalledWith(
      [{ kind: 'folder', id: 'coll_1' }],
      null
    );
  });
});

describe('batch tree mutations', () => {
  const items = [
    { kind: 'note' as const, id: 'note_1' },
    { kind: 'folder' as const, id: 'coll_1' }
  ];

  it('moveManyTo calls the API and returns counts', async () => {
    const counts = await moveManyTo(items, 'target');
    expect(moveManyMock).toHaveBeenCalledWith(items, 'target');
    expect(counts).toMatchObject({ notes: 1, folders: 1 });
  });

  it('trashMany calls the API and returns counts', async () => {
    const counts = await trashMany(items);
    expect(trashManyMock).toHaveBeenCalledWith(items);
    expect(counts).toMatchObject({ notes: 2, folders: 0 });
  });

  it('restoreMany calls the API and returns counts', async () => {
    const counts = await restoreMany(items);
    expect(restoreManyMock).toHaveBeenCalledWith(items);
    expect(counts).toMatchObject({ notes: 0, folders: 2 });
  });

  it('purgeMany calls the API and returns counts', async () => {
    const counts = await purgeMany(items);
    expect(purgeManyMock).toHaveBeenCalledWith(items);
    expect(counts).toMatchObject({ notes: 3, folders: 4 });
  });
});

describe('trashNote', () => {
  it('trashes the note where it is', async () => {
    await trashNote('note_x');
    expect(trashManyMock).toHaveBeenCalledWith([
      { kind: 'note', id: 'note_x' }
    ]);
    expect(saveNoteMock).not.toHaveBeenCalled();
  });
});

describe('saving open editors before the trash', () => {
  // Every mutation reloads the tree, so each call sets the folders again.
  function folders() {
    tree.collectionsById = {
      binned: {
        id: 'binned',
        name: 'Binned',
        parent_collection_id: null,
        trashed: true
      } as never,
      live: { id: 'live', name: 'Live', parent_collection_id: null } as never
    };
  }
  beforeEach(folders);

  it('saves before a note, a folder or a batch goes into the trash', async () => {
    const order: string[] = [];
    saveEditorsMock.mockImplementation(async () => order.push('save'));
    trashManyMock.mockImplementationOnce(async () => {
      order.push('move');
      return change(1, 0);
    });
    await trashNote('note_x');
    expect(order).toEqual(['save', 'move', 'save']);
    folders();
    await moveNoteTo('note_x', 'binned');
    folders();
    await trashCollection('live');
    folders();
    await trashMany([{ kind: 'note', id: 'note_x' }]);
    folders();
    await moveManyTo([{ kind: 'note', id: 'note_x' }], 'binned');
    expect(saveEditorsMock).toHaveBeenCalledTimes(10);
  });

  it('saves what is typed while the note goes into the trash, before the editor turns read-only', async () => {
    tree.notesById = { note_x: { id: 'note_x', trashed: false } as never };
    tree.ready = true;
    const saved: boolean[] = [];
    saveEditorsMock.mockImplementation(async () => {
      saved.push(tree.isLive('note_x'));
    });
    trashManyMock.mockResolvedValueOnce({
      changed: {
        collections: [],
        notes: [{ id: 'note_x', trashed: true, parent_collection_id: null }]
      },
      removed: { collections: [], notes: [] }
    });
    await trashNote('note_x');
    expect(saved).toEqual([true, true]);
    expect(tree.isLive('note_x')).toBe(false);
  });

  it('shows the note in the trash even when that second save fails', async () => {
    saveEditorsMock
      .mockResolvedValueOnce(undefined)
      .mockRejectedValueOnce(new Error('disk full'));
    await trashNote('note_x');
    expect(loadTreeMock).toHaveBeenCalledOnce();
  });

  it('does not save for a move between ordinary folders', async () => {
    await moveNoteTo('note_x', 'live');
    folders();
    await moveNoteTo('note_x', null);
    folders();
    await moveCollectionTo('binned', 'live');
    expect(saveEditorsMock).not.toHaveBeenCalled();
  });
});

describe('ensureNoteLoaded', () => {
  it('reloads the tree for a note it does not have yet', async () => {
    tree.ready = true;
    loadTreeMock.mockResolvedValueOnce({
      tree: [],
      notesById: { pulled: { id: 'pulled' } },
      collectionsById: {}
    });
    expect(await ensureNoteLoaded('pulled')).toBe(true);
    expect(loadTreeMock).toHaveBeenCalledTimes(1);
    expect(await ensureNoteLoaded('pulled')).toBe(true);
    expect(await ensureNoteLoaded('missing')).toBe(false);
    expect(loadTreeMock).toHaveBeenCalledTimes(2);
  });
});

describe('tree.isLive', () => {
  it('is false for what is in the trash, itself or through a folder above', () => {
    const folder = (id: string, parent: string | null, trashed = false) => ({
      id,
      parent_collection_id: parent,
      name: id,
      position: 0,
      created: 'now',
      modified: 'now',
      trashed
    });
    tree.collectionsById = {
      binned: folder('binned', null, true),
      inner: folder('inner', 'binned'),
      live: folder('live', null)
    };
    tree.notesById = {
      deep: seedNote({ id: 'deep', parent_collection_id: 'inner' }),
      own: seedNote({ id: 'own', parent_collection_id: 'live', trashed: true }),
      kept: seedNote({ id: 'kept', parent_collection_id: 'live' })
    };
    const live = [
      'binned',
      'inner',
      'live',
      'deep',
      'own',
      'kept',
      'gone'
    ].filter((id) => tree.isLive(id));
    expect(live).toEqual(['live', 'kept']);
  });
});

describe('trash actions', () => {
  it('restoreNote restores the note where it was deleted from', async () => {
    await restoreNote('note_1');
    expect(restoreManyMock).toHaveBeenCalledWith([
      { kind: 'note', id: 'note_1' }
    ]);
    expect(saveNoteMock).not.toHaveBeenCalled();
  });
});

describe('normalizeTagPath', () => {
  it('trims segments and drops empty ones', () => {
    expect(normalizeTagPath(' work / urgent ')).toBe('work/urgent');
    expect(normalizeTagPath('work//foo')).toBe('work/foo');
    expect(normalizeTagPath('   ')).toBe('');
  });
});

describe('allTagsInUse', () => {
  it('aggregates non-trashed tags, sorted case-insensitively', () => {
    tree.notesById = {
      a: seedNote({ id: 'a', tags: ['Zebra', 'apple'] }),
      b: seedNote({ id: 'b', tags: ['apple', 'mango'] }),
      c: seedNote({ id: 'c', tags: ['hidden'], trashed: true })
    };
    expect(allTagsInUse()).toEqual(['apple', 'mango', 'Zebra']);
  });
});

describe('createNoteIn / importPdfIn', () => {
  it('creates a note and returns its id', async () => {
    const id = await createNoteIn('coll_1', 'Hello', 'markdown');
    expect(createNoteMock).toHaveBeenCalledWith(
      {
        parent_collection_id: 'coll_1',
        title: 'Hello',
        note_kind: 'markdown',
        tags: []
      },
      undefined
    );
    expect(id).toBe('note_new');
  });

  it('makes a Markdown note a Folio note while the vault turns Folio on', async () => {
    settingMock.mockImplementation((id) => id === 'editor.folio');
    try {
      await createNoteIn(null, 'Text', 'markdown');
      expect(createNoteMock).toHaveBeenLastCalledWith(
        expect.objectContaining({ folio: true }),
        undefined
      );
      await createNoteIn(null, 'Drawing', 'freeform');
      expect(createNoteMock).toHaveBeenLastCalledWith(
        expect.not.objectContaining({ folio: true }),
        undefined
      );
    } finally {
      settingMock.mockReset();
    }
  });

  describe('while a tag filter is on', () => {
    let hideControl = () => {};
    beforeEach(() => {
      tree.ready = true;
      tagFilter.tags = ['work', 'home'];
      hideControl = showTagFilterControl();
    });
    afterEach(() => {
      hideControl();
      tagFilter.tags = [];
    });

    it('creates a new note with its tags so it stays in the filtered view', async () => {
      await createNoteIn(null, 'Hello', 'markdown');
      expect(createNoteMock).toHaveBeenCalledWith(
        expect.objectContaining({ tags: ['work', 'home'] }),
        undefined
      );
      expect(saveNoteMock).not.toHaveBeenCalled();
    });

    it('imports a PDF with the filter it was dropped under', async () => {
      const file = new File([new Uint8Array([1])], 'Paper.pdf');
      const importing = importPdfIn(null, file);
      tagFilter.tags = ['elsewhere'];
      await importing;
      expect(importPdfNoteMock).toHaveBeenCalledWith(
        expect.objectContaining({ tags: ['work', 'home'] })
      );
      expect(saveNoteMock).not.toHaveBeenCalled();
    });

    it('leaves a note untagged while no filter control is on screen', async () => {
      hideControl();
      await createNoteIn(null, 'In the journal view', 'markdown');
      await importPdfIn(null, new File([new Uint8Array([1])], 'Paper.pdf'));
      expect(createNoteMock).toHaveBeenCalledWith(
        expect.objectContaining({ tags: [] }),
        undefined
      );
      expect(importPdfNoteMock).toHaveBeenCalledWith(
        expect.objectContaining({ tags: [] })
      );
    });

    it('leaves a note untagged when the caller passes no tags', async () => {
      await createNoteIn(null, 'Today', 'markdown', undefined, []);
      expect(createNoteMock).toHaveBeenCalledWith(
        expect.objectContaining({ tags: [] }),
        undefined
      );
    });
  });

  it('imports a PDF, deriving the title from the filename', async () => {
    const file = new File([new Uint8Array([1, 2, 3])], 'My Doc.pdf', {
      type: 'application/pdf'
    });
    const id = await importPdfIn(null, file);
    expect(importPdfNoteMock).toHaveBeenCalledWith(
      expect.objectContaining({ title: 'My Doc' })
    );
    expect(id).toBe('note_pdf');
  });

  it('indexes the imported PDF text for search', async () => {
    const file = new File([new Uint8Array([1, 2, 3])], 'Paper.pdf', {
      type: 'application/pdf'
    });
    await importPdfIn(null, file);
    // Extraction + persistence run off the import path (fire-and-forget), so
    // let the microtask queue drain before asserting.
    await vi.waitFor(() => {
      expect(extractPdfTextMock).toHaveBeenCalled();
      expect(setPdfTextMock).toHaveBeenCalledWith(
        'note_pdf',
        'extracted pdf text'
      );
    });
  });
});

describe('optimistic note patches', () => {
  beforeEach(() => {
    tree.notesById = { n1: seedNote({ tags: ['keep'] }) };
  });

  it('renameNote patches the in-memory title', async () => {
    await renameNote('n1', 'renamed');
    expect(saveNoteMock).toHaveBeenCalledWith({ id: 'n1', title: 'renamed' });
    expect(tree.notesById.n1.title).toBe('renamed');
  });

  it('setNoteBody bumps the modified timestamp', async () => {
    await setNoteBody('n1', 'body');
    expect(saveNoteMock).toHaveBeenCalledWith({ id: 'n1', body: 'body' });
    expect(tree.notesById.n1.modified).not.toBe('2024-01-01');
  });

  it('tells the other windows about a rename and a save', async () => {
    const changes: unknown[] = [];
    const off = await listen(TauriEventName.NoteSummaryChanged, (change) =>
      changes.push(change)
    );
    try {
      await renameNote('n1', 'renamed');
      await setNoteBody('n1', 'body');
    } finally {
      off();
    }
    expect(changes).toEqual([
      { id: 'n1', title: 'renamed', modified: expect.any(String) },
      { id: 'n1', modified: expect.any(String) }
    ]);
  });

  it('applies a change another window made', () => {
    tree.tree = [{ kind: 'note', id: 'n1', name: 'seed' } as TreeNode];
    applyNoteChange({
      id: 'n1',
      title: 'elsewhere',
      modified: '2026-11-05T10:00:00.000Z'
    });
    expect(tree.notesById.n1.title).toBe('elsewhere');
    expect(tree.notesById.n1.modified).toBe('2026-11-05T10:00:00.000Z');
    expect(tree.tree[0]).toMatchObject({ name: 'elsewhere' });
    // A note this window does not know stays unknown.
    applyNoteChange({ id: 'other', modified: '2026-11-05T10:00:00.000Z' });
    expect(tree.notesById.other).toBeUndefined();
  });

  it('setNoteFavourite patches the flag', async () => {
    await setNoteFavourite('n1', true);
    expect(setNoteFavouriteMock).toHaveBeenCalledWith('n1', true);
    expect(saveNoteMock).not.toHaveBeenCalled();
    expect(tree.notesById.n1.favourite).toBe(true);
  });

  it('setNoteTags normalises and de-dupes', async () => {
    await setNoteTags('n1', [' a ', 'a', 'b']);
    expect(tree.notesById.n1.tags).toEqual(['a', 'b']);
  });

  it('addNoteTag appends, removeNoteTag drops', async () => {
    await addNoteTag('n1', 'extra');
    expect(tree.notesById.n1.tags).toContain('extra');
    await removeNoteTag('n1', 'keep');
    expect(tree.notesById.n1.tags).not.toContain('keep');
  });
});

describe('collection mutations', () => {
  it('createCollectionIn returns the new id', async () => {
    const id = await createCollectionIn(null, 'New folder');
    expect(createCollectionMock).toHaveBeenCalledWith({
      name: 'New folder',
      parent_collection_id: null
    });
    expect(id).toBe('coll_new');
  });

  it('createCollectionIn keeps the folder in a filtered view', async () => {
    tagFilter.tags = ['work'];
    tagFilter.created = [];
    try {
      const id = await createCollectionIn(null, 'New folder');
      expect(tagFilter.created).toEqual([id]);
    } finally {
      tagFilter.tags = [];
      tagFilter.created = [];
    }
  });

  it('trashCollection trashes the folder where it is', async () => {
    await trashCollection('coll_1');
    expect(trashManyMock).toHaveBeenCalledWith([
      { kind: 'folder', id: 'coll_1' }
    ]);
    expect(updateCollectionMock).not.toHaveBeenCalled();
  });

  it('leaveSharedCollection leaves the share and reloads the tree', async () => {
    // Both share-exit paths reload rather than patch local state: the backend
    // purges a whole subtree, so the store can't reconstruct the result itself.
    loadTreeMock.mockClear();
    leaveSharedCollectionMock
      .mockResolvedValueOnce(['n1'])
      .mockResolvedValueOnce([]);
    const leave = () => leaveSharedCollection('coll_shared', ['n2'], ['n3']);

    // Nothing was done yet.
    await expect(leave()).resolves.toEqual(['n1']);
    expect(loadTreeMock).not.toHaveBeenCalled();

    await expect(leave()).resolves.toEqual([]);
    expect(leaveSharedCollectionMock).toHaveBeenLastCalledWith(
      'coll_shared',
      ['n2'],
      ['n3']
    );
    expect(loadTreeMock).toHaveBeenCalled();
  });

  it('stopSharingCollection revokes the share and reloads the tree', async () => {
    loadTreeMock.mockClear();

    await stopSharingCollection('coll_1');

    expect(stopSharingCollectionMock).toHaveBeenCalledWith('coll_1');
    expect(loadTreeMock).toHaveBeenCalled();
  });

  it('restoreCollection restores it where it was deleted from', async () => {
    await restoreCollection('coll_1');
    expect(restoreManyMock).toHaveBeenCalledWith([
      { kind: 'folder', id: 'coll_1' }
    ]);
    expect(updateCollectionMock).not.toHaveBeenCalled();
  });
});

describe('emptyTrash', () => {
  it('returns the deletion counts from Rust', async () => {
    const counts = await emptyTrash();
    expect(emptyTrashCmdMock).toHaveBeenCalled();
    expect(counts).toMatchObject({ notes: 2, folders: 1 });
  });
});

describe('loadTree error surfacing', () => {
  it('shows the message from a Tauri CommandError rejection', async () => {
    // Tauri rejects commands with a serialized CommandError — a plain
    // { code, message } object, not an Error. The old
    // `err instanceof Error ? err.message : String(err)` fell through to
    // String(err) and put "[object Object]" on screen; toErrorMessage is
    // what stops that.
    loadTreeMock.mockRejectedValueOnce({
      code: 'invalidArgument',
      message: 'sync session could not be renewed automatically'
    });

    await loadTree();

    expect(tree.error).toBe('sync session could not be renewed automatically');
    expect(tree.error).not.toBe('[object Object]');
  });

  it('still reads plain Errors and clears on the next success', async () => {
    loadTreeMock.mockRejectedValueOnce(new Error('offline'));
    await loadTree();
    expect(tree.error).toBe('offline');

    await loadTree();
    expect(tree.error).toBeNull();
    expect(tree.ready).toBe(true);
  });

  it('keeps the tree and the error of a failed reload until one succeeds', async () => {
    tree.notesById = { n1: seedNote() };
    loadTreeMock.mockRejectedValueOnce(new Error('database is locked'));
    await loadTree();
    expect(tree.notesById.n1.title).toBe('seed');

    let answer!: (value: unknown) => void;
    loadTreeMock.mockReturnValueOnce(new Promise((r) => (answer = r)));
    const retry = loadTree();
    expect(tree.error).toBe('database is locked');
    answer({ tree: [], notesById: {}, collectionsById: {} });
    await retry;
    expect(tree.error).toBeNull();
  });
});

describe('reloads after an in-flight snapshot', () => {
  it('waits for a fresh snapshot after a mutation and coalesces its callers', async () => {
    let resolveFirst!: (value: unknown) => void;
    let resolveSecond!: (value: unknown) => void;
    loadTreeMock
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveFirst = resolve;
          })
      )
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveSecond = resolve;
          })
      );
    const first = loadTree();
    const mutation = moveNoteTo('n1', 'new-folder');
    await Promise.resolve();
    const joined = loadTree();
    let done = false;
    void joined.then(() => {
      done = true;
    });
    resolveFirst({ tree: [], notesById: {}, collectionsById: {} });
    await vi.waitFor(() => expect(loadTreeMock).toHaveBeenCalledTimes(2));
    expect(done).toBe(false);
    expect(tree.loading).toBe(true);
    const current = seedNote({ parent_collection_id: 'new-folder' });
    resolveSecond({
      tree: [],
      notesById: { n1: current },
      collectionsById: {}
    });
    await Promise.all([first, mutation, joined]);
    expect(tree.notesById.n1.parent_collection_id).toBe('new-folder');
    expect(loadTreeMock).toHaveBeenCalledTimes(2);
  });

  it('joins a running load instead of reading the vault again', async () => {
    let resolve!: (value: unknown) => void;
    loadTreeMock.mockImplementationOnce(
      () =>
        new Promise((done) => {
          resolve = done;
        })
    );
    const first = loadTree();
    const joined = ensureTreeLoaded();
    resolve({ tree: [], notesById: {}, collectionsById: {} });
    await Promise.all([first, joined]);
    expect(loadTreeMock).toHaveBeenCalledTimes(1);
  });

  it('retries a failed older snapshot when a reload was requested', async () => {
    let reject!: (reason: Error) => void;
    loadTreeMock.mockImplementationOnce(
      () =>
        new Promise((_resolve, fail) => {
          reject = fail;
        })
    );
    const first = loadTree();
    const next = loadTree();
    reject(new Error('old read failed'));
    await Promise.all([first, next]);
    expect(loadTreeMock).toHaveBeenCalledTimes(2);
    expect(tree.error).toBeNull();
  });
});

describe('changes made in another window', () => {
  it('reloads at the next change instead of keeping rows it cannot know', async () => {
    await loadTree();
    await purgeMany([{ kind: 'note', id: 'a' }]);
    expect(loadTreeMock).toHaveBeenCalledTimes(1);

    applyTreeChange({ window: -1 });
    expect(loadTreeMock).toHaveBeenCalledTimes(1);
    await purgeMany([{ kind: 'note', id: 'b' }]);
    expect(loadTreeMock).toHaveBeenCalledTimes(2);
    await purgeMany([{ kind: 'note', id: 'c' }]);
    expect(loadTreeMock).toHaveBeenCalledTimes(2);
  });

  it('does not count its own announcements', async () => {
    const off = await listen(TauriEventName.TreeChanged, applyTreeChange);
    await loadTree();
    tree.notesById = { n1: seedNote() };
    await setNoteFavourite('n1', true);
    await setNoteTags('n1', ['a']);
    await purgeMany([{ kind: 'note', id: 'a' }]);
    await purgeMany([{ kind: 'note', id: 'b' }]);
    off();
    expect(loadTreeMock).toHaveBeenCalledTimes(1);
  });

  it('announces what a note summary event does not carry', async () => {
    const announced = vi.fn();
    const off = await listen(TauriEventName.TreeChanged, announced);
    await setNoteFavourite('n1', true);
    await setNoteTags('n1', ['a']);
    await restoreNote('n1');
    await emptyTrash();
    await stopSharingCollection('f');
    leaveSharedCollectionMock.mockResolvedValueOnce([]);
    await leaveSharedCollection('f', [], []);
    off();
    expect(announced).toHaveBeenCalledTimes(6);
  });

  it('keeps a rename that arrives while an older snapshot loads', async () => {
    const snapshot = (title: string) => ({
      tree: [],
      notesById: { n1: seedNote({ title }) },
      collectionsById: {}
    });
    tree.notesById = { n1: seedNote({ title: 'Old' }) };
    let answer!: (value: unknown) => void;
    loadTreeMock.mockReturnValueOnce(new Promise((r) => (answer = r)));
    loadTreeMock.mockResolvedValueOnce(snapshot('New'));
    const loading = loadTree();
    applyNoteChange({ id: 'n1', title: 'New', modified: '2026-11-05' });
    answer(snapshot('Old'));
    await loading;
    expect(tree.notesById.n1.title).toBe('New');
  });
});

describe('bounded mutation refreshes', () => {
  it('recovers the full tree when a folder is created after a failed load', async () => {
    const existingNote = seedNote();
    const folder = {
      id: 'coll_new',
      name: 'New folder',
      parent_collection_id: null,
      position: 0,
      created: 'now',
      modified: 'now'
    };
    loadTreeMock.mockRejectedValueOnce(new Error('database is locked'));
    await loadTree();
    expect(tree.ready).toBe(true);
    expect(tree.error).toBe('database is locked');

    createCollectionMock.mockResolvedValueOnce(folder);
    loadTreeMock.mockResolvedValueOnce({
      tree: [],
      notesById: { n1: existingNote },
      collectionsById: { coll_new: folder }
    });
    expect(await createCollectionIn(null, folder.name)).toBe(folder.id);

    expect(loadTreeMock).toHaveBeenCalledTimes(2);
    expect(tree.error).toBeNull();
    expect(tree.notesById.n1).toEqual(existingNote);
    expect(tree.collectionsById.coll_new).toEqual(folder);
  });

  it('applies a returned note without loading the vault again', async () => {
    tree.ready = true;
    await moveNoteTo('n1', null);
    expect(loadTreeMock).not.toHaveBeenCalled();
    expect(tree.notesById.n1.title).toBe('seed');
    expect(tree.notesById.n1).not.toHaveProperty('body');
    expect(tree.notesById.n1).not.toHaveProperty('yrs_state');
  });
  it('renames a folder without re-reading every tag', async () => {
    tree.ready = true;
    await renameCollection('f1', 'New name');
    expect(loadTreeMock).not.toHaveBeenCalled();
    expect(tree.collectionsById.f1.name).toBe('New name');
    expect(tree.tree.find((node) => node.id === 'f1')?.name).toBe('New name');
  });
});

describe('vault access', () => {
  it('opens writes after a load and closes them after a failed one', async () => {
    const access = await import('$lib/storage/vault-access.svelte');
    access.resetVaultAccessForTests('pending');
    await loadTree();
    expect(access.vaultAccess.status).toBe('ready');
    loadTreeMock.mockRejectedValueOnce(
      new Error('The database is open in another tab.')
    );
    await loadTree();
    expect(access.vaultAccess.status).toBe('unavailable');
    expect(tree.error).toContain('another tab');
  });

  it('marks a browser without the storage it needs, and only that', async () => {
    loadTreeMock.mockRejectedValueOnce({
      code: 'unsupported',
      message: 'This browser needs a secure context, OPFS, and Web Locks.'
    });
    await loadTree();
    expect(tree.unsupported).toBe(true);
    await loadTree();
    expect(tree.unsupported).toBe(false);
    loadTreeMock.mockRejectedValueOnce({
      code: 'databaseBusy',
      message: 'The database is open in another tab.'
    });
    await loadTree();
    expect(tree.unsupported).toBe(false);
  });

  it('loads the tree for a write that arrives before anything else has', async () => {
    const access = await import('$lib/storage/vault-access.svelte');
    access.resetVaultAccessForTests('pending');
    await access.requireVaultAccess('saving a setting');
    expect(loadTreeMock).toHaveBeenCalledTimes(1);
    expect(tree.ready).toBe(true);
  });
});
