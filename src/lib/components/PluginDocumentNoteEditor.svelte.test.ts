import { cleanup, render } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';
import type { Note } from '$lib/api';
import { sourceProbe } from './note-editor/__tests__/source-editor-probe';

const stored = { body: '', revision: 0, kind: 'plugin.acme.board.doc' };
const note = (): Note => ({
  id: 'n',
  parent_collection_id: null,
  title: 'Plan',
  position: 0,
  created: '1',
  modified: '1',
  tags: [],
  trashed: false,
  favourite: false,
  pushed: true,
  note_kind: stored.kind as Note['note_kind'],
  body: stored.body,
  yrs_state: [],
  revision: stored.revision
});
let loaded: () => void = () => {};
let answerSave: () => void = () => {};
let savedFrom: number | undefined;
let listed: Record<string, Note> = {};

vi.mock('$lib/api', async (original) => ({
  ...(await original<typeof import('$lib/api')>()),
  loadNote: async () => {
    const fresh = note();
    queueMicrotask(loaded);
    return fresh;
  }
}));
vi.mock('$lib/api/tree', async (original) => ({
  ...(await original<typeof import('$lib/api/tree')>()),
  loadTree: async () => ({ tree: [], notesById: listed, collectionsById: {} })
}));
vi.mock('$lib/stores/tree.svelte', async (original) => ({
  ...(await original<typeof import('$lib/stores/tree.svelte')>()),
  // The save is stored at once and answered later, as when the answer waits
  // behind a tree load.
  setNoteBody: (
    _id: string,
    body: string,
    _token?: string,
    baseRevision?: number
  ) => {
    savedFrom = baseRevision;
    stored.body = body;
    stored.revision += 1;
    const saved = note();
    return new Promise<Note>((resolve) => (answerSave = () => resolve(saved)));
  }
}));
const { runPluginScript } = vi.hoisted(() => ({ runPluginScript: vi.fn() }));
vi.mock('$lib/plugins/run-script', () => ({ runPluginScript }));
vi.mock('$lib/api/plugins', async (original) => ({
  ...(await original<typeof import('$lib/api/plugins')>()),
  pluginsNativeToolStatus: async () => ({
    toolId: 'typst',
    binaryName: 'typst',
    available: true
  })
}));
const { captureNoteVersion } = vi.hoisted(() => ({
  captureNoteVersion: vi.fn(async (..._capture: unknown[]) => null)
}));
vi.mock('$lib/api/history', async (original) => ({
  ...(await original<typeof import('$lib/api/history')>()),
  captureNoteVersion
}));
vi.mock('$lib/editor/source/SourceEditor.svelte', async () => ({
  default: (await import('./note-editor/__tests__/SourceEditorProbe.svelte'))
    .default
}));

import { emit, TauriEventName, type TauriEvents } from '$lib/api/events';
import { stashRetainedUndoForNote } from '$lib/editor/retained-undo';
import { flushBeforeAppClose } from '$lib/editor/suspend-flush';
import typstManifest from '../../../plugins/typst/manifest.json';
import {
  registerPlugin,
  resetPluginRegistry
} from '$lib/plugins/registry.svelte';
import { loadTree, tree } from '$lib/stores/tree.svelte';
import PluginDocumentNoteEditor from './PluginDocumentNoteEditor.svelte';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  resetPluginRegistry();
  stored.kind = 'plugin.acme.board.doc';
});

const settle = async () => {
  for (let i = 0; i < 5; i++) await tick();
};

/** 1212-md#1: a pull that holds a save on its way arrives before the save's answer. */
it('does not put a save back on top of a pull that already holds it', async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  stored.body = 'Plan\n';
  stored.revision = 1;
  const opened = new Promise<void>((resolve) => (loaded = resolve));
  render(PluginDocumentNoteEditor, {
    noteId: 'n',
    noteKind: 'plugin.acme.board.doc'
  });
  await opened;
  await settle();

  sourceProbe.type('Plan mine\n');
  vi.advanceTimersByTime(1000);
  await settle();
  expect(stored.body).toBe('Plan mine\n');

  // Another device edits the same line after it has the save.
  stored.body = 'Plan mine theirs\n';
  stored.revision += 1;
  const pulled = new Promise<void>((resolve) => (loaded = resolve));
  await emit(TauriEventName.SyncCompleted, {
    notes_pulled_ids: ['n']
  } as TauriEvents['sync-completed']);
  await pulled;
  await settle();
  answerSave();
  await settle();
  vi.advanceTimersByTime(1000);
  await settle();

  expect(sourceProbe.text).toBe('Plan mine theirs\n');
  expect(stored.body).toBe('Plan mine theirs\n');
  // The next edit is made from the pulled revision.
  const pulledRevision = stored.revision;
  sourceProbe.type('Plan mine theirs\nmore\n');
  vi.advanceTimersByTime(1000);
  await settle();
  expect(savedFrom).toBe(pulledRevision);
  answerSave();
  await settle();
});

it('saves what was typed right before the app closes', async () => {
  stored.body = 'Plan\n';
  stored.revision = 1;
  const opened = new Promise<void>((resolve) => (loaded = resolve));
  render(PluginDocumentNoteEditor, {
    noteId: 'n',
    noteKind: 'plugin.acme.board.doc'
  });
  await opened;
  await settle();

  sourceProbe.held = 'Plan, last words\n';
  const closing = flushBeforeAppClose();
  await settle();
  expect(stored.body).toBe('Plan, last words\n');
  answerSave();
  await closing;
});

it('saves what was typed right before another window put the note in the trash', async () => {
  stored.body = 'Plan\n';
  stored.revision = 1;
  tree.notesById = { n: note() };
  tree.ready = true;
  const opened = new Promise<void>((resolve) => (loaded = resolve));
  const view = render(PluginDocumentNoteEditor, {
    noteId: 'n',
    noteKind: 'plugin.acme.board.doc'
  });
  await opened;
  await settle();

  sourceProbe.held = 'Plan, last words\n';
  listed = { n: { ...note(), trashed: true } };
  await loadTree();
  await settle();
  view.unmount();
  await settle();
  expect(stored.body).toBe('Plan, last words\n');

  answerSave();
  tree.notesById = {};
  tree.ready = false;
});

it('keeps a version of what was typed right before the note closes', async () => {
  registerPlugin(typstManifest);
  stored.kind = 'plugin.com.mindstream.typst.document';
  stored.body = 'Plan\n';
  stored.revision = 1;
  runPluginScript.mockResolvedValue({ sourceOnly: true, diagnostics: [] });
  const opened = new Promise<void>((resolve) => (loaded = resolve));
  const view = render(PluginDocumentNoteEditor, {
    noteId: 'n',
    noteKind: stored.kind
  });
  await opened;
  await settle();
  captureNoteVersion.mockClear();

  sourceProbe.type('Plan, last words\n');
  view.unmount();
  await settle();
  expect(captureNoteVersion).not.toHaveBeenCalled();
  answerSave();
  await vi.waitFor(() => expect(captureNoteVersion).toHaveBeenCalled());
  expect(captureNoteVersion.mock.calls).toEqual([
    ['n', stored.kind, 'edited', 'Plan, last words\n', null, 'local']
  ]);
});

it('gives its undo history to the next editor of a tab that was hidden', async () => {
  stored.body = 'Plan\n';
  stored.revision = 1;
  const open = async () => {
    const opened = new Promise<void>((resolve) => (loaded = resolve));
    const view = render(PluginDocumentNoteEditor, {
      noteId: 'n',
      noteKind: 'plugin.acme.board.doc'
    });
    await opened;
    await view.findByTitle('Plugin note preview');
    return view;
  };
  const first = await open();
  const undo = { doc: 'Plan\n', history: { done: [{}], undone: [] } };
  sourceProbe.undo = undo;
  stashRetainedUndoForNote('n');
  first.unmount();

  await open();
  expect(sourceProbe.undo).toEqual(undo);
});

/** plugins-3#5: the Typst compiler could not be downloaded while offline. */
it('renders a document opened offline once the browser is back online', async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  registerPlugin(typstManifest);
  stored.kind = 'plugin.com.mindstream.typst.document';
  runPluginScript.mockResolvedValue({ sourceOnly: true, diagnostics: [] });
  const opened = new Promise<void>((resolve) => (loaded = resolve));
  const { container } = render(PluginDocumentNoteEditor, {
    noteId: 'n',
    noteKind: stored.kind
  });
  const rendered = async () => {
    await settle();
    vi.advanceTimersByTime(0);
    await settle();
    return container.querySelector('iframe')?.getAttribute('srcdoc') ?? null;
  };
  await opened;
  expect(await rendered()).toBeNull();
  expect(runPluginScript).toHaveBeenCalled();

  runPluginScript.mockResolvedValue({
    preview: { mime: 'text/html', text: '<p>compiled</p>' }
  });
  window.dispatchEvent(new Event('online'));
  expect(await rendered()).toBe('<p>compiled</p>');
});
