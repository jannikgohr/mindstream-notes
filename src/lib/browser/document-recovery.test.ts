import { readFileSync } from 'node:fs';
import initFolio from 'folio-codemirror/wasm';
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi
} from 'vitest';
import * as Y from 'yjs';
import { createFolioSession } from '$lib/editor/folio/session';
import type { BrowserStorageClient } from './client';
import {
  defaultColumns,
  updateCardInYDoc,
  upsertBoardIntoYDoc
} from '$lib/kanban/kanban-yjs';
import { checkpointBrowserDocument } from './document-recovery';
import { vaultNamespace } from './namespace';
import {
  beginBrowserWrite,
  browserEditsSettled,
  captureBrowserAcknowledgement,
  journals,
  recoverBrowserNotes,
  rememberBrowserNote
} from './recovery';
import { recoveryStatus } from './recovery-status.svelte';

const names = vaultNamespace();
const draftKey = names.draft + 'note';
const stateOf = (doc: Y.Doc) => Array.from(Y.encodeStateAsUpdate(doc));
const textOf = (state: ArrayLike<number>) => {
  const doc = new Y.Doc();
  Y.applyUpdate(doc, Uint8Array.from(state));
  return doc.getText('t').toString();
};
const logKeys = () =>
  Object.keys(localStorage).filter((key) => key.startsWith(names.log));

/** The note as SQLite has it, and the requests recovery makes of it. */
function storage(doc: Y.Doc) {
  const note = {
    id: 'note',
    body: doc.getText('t').toString(),
    yrs_state: stateOf(doc),
    trashed: false
  };
  const saves: {
    body?: string;
    yrs_state: number[];
    payload_schema?: number;
  }[] = [];
  const request = vi.fn(async (method: string, args: unknown) => {
    if (method === 'receipt') return null;
    const { command, args: operation } = args as {
      command: string;
      args: { state: number[]; input: (typeof saves)[number] };
    };
    if (command === 'render_markdown_state')
      return `rendered: ${textOf(operation.state)}`;
    if (command === 'load_note') return note;
    saves.push(operation.input);
    return { id: 'note', body: operation.input.body };
  });
  return {
    note,
    saves,
    request,
    connection: { request } as unknown as Pick<BrowserStorageClient, 'request'>
  };
}

/** An editor: a document whose edits are checkpointed as they happen. */
function open(doc: Y.Doc) {
  const editor = new Y.Doc();
  const failures: unknown[] = [];
  Y.applyUpdate(editor, Y.encodeStateAsUpdate(doc));
  editor.on('update', (_update, origin) => {
    if (origin === 'sync') return;
    // The save scheduler catches these, too.
    try {
      checkpointBrowserDocument('note', editor, 'markdown');
    } catch (error) {
      failures.push(error);
    }
  });
  return {
    doc: editor,
    failures,
    type: (text: string) => {
      const target = editor.getText('t');
      target.insert(target.length, text);
    }
  };
}

/** Hear each write to localStorage first. Returns a function to stop. */
function onWrite(hear: (key: string, value: string) => void): () => void {
  const store = localStorage;
  vi.stubGlobal(
    'localStorage',
    new Proxy(store, {
      get(target, name) {
        if (name === 'setItem')
          return (key: string, value: string) => {
            hear(key, value);
            target.setItem(key, value);
          };
        const value: unknown = Reflect.get(target, name);
        return typeof value === 'function' ? value.bind(target) : value;
      }
    })
  );
  return () => vi.stubGlobal('localStorage', store);
}
const full = () => {
  throw new Error('quota');
};

let stored: Y.Doc;
beforeEach(() => {
  localStorage.clear();
  journals.clear();
  recoveryStatus.copies = [];
  recoveryStatus.unavailable = false;
  vi.stubEnv('MODE', 'development');
  vi.stubEnv('VITE_BROWSER_MOCKS', '');
  stored = new Y.Doc();
  stored.getText('t').insert(0, 'saved');
  rememberBrowserNote(storage(stored).note);
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
  localStorage.clear();
});

describe('drafts of an open document', () => {
  it('saves a board it brings back at the version that wrote it', async () => {
    const editor = new Y.Doc();
    upsertBoardIntoYDoc(editor, {
      columns: defaultColumns(),
      cards: [{ id: 'c1', label: 'First', column: 'todo', order: 0 }]
    });
    const { note, saves, connection } = storage(editor);
    rememberBrowserNote(note);
    editor.on('update', () =>
      checkpointBrowserDocument('note', editor, 'kanban')
    );
    updateCardInYDoc(editor, 'c1', { description: 'typed' });
    await recoverBrowserNotes(connection);
    expect(saves).toHaveLength(1);
    expect(saves[0].payload_schema).toBe(3);
    expect(saves[0].body).toContain('typed');
  });

  it('has every edit in storage as soon as it is made', async () => {
    const editor = open(stored);
    for (const [i, key] of [...' typed'].entries()) {
      editor.type(key);
      // As a reload right after this key finds it.
      const { saves, connection } = storage(stored);
      const kept = { ...localStorage };
      const journal = journals.get('note')!;
      await recoverBrowserNotes(connection);
      const typed = 'saved' + ' typed'.slice(0, i + 1);
      expect(textOf(saves[0].yrs_state)).toBe(typed);
      expect(saves[0].body).toBe(`rendered: ${typed}`);
      expect(browserEditsSettled()).toBe(true);
      expect(logKeys()).toEqual([]);
      for (const [name, value] of Object.entries(kept))
        localStorage.setItem(name, value);
      journals.set('note', journal);
      rememberBrowserNote(storage(stored).note);
    }
  });

  it('copies the document once and then adds only the updates', () => {
    stored.getText('t').insert(0, 'long '.repeat(20_000));
    const editor = open(stored);
    editor.type('a');
    const written: number[] = [];
    onWrite((_key, value) => written.push(value.length));
    for (const key of 'bcdefgh') editor.type(key);
    expect(written).toHaveLength(7);
    expect(Math.max(...written)).toBeLessThan(1000);
  });

  it('keeps what an update between two edits brought, which the next may build on', async () => {
    const editor = open(stored);
    editor.type('!');
    const other = new Y.Doc();
    Y.applyUpdate(other, Y.encodeStateAsUpdate(editor.doc));
    other.getText('t').insert(0, 'pulled ');
    Y.applyUpdate(editor.doc, Y.encodeStateAsUpdate(other), 'sync');
    editor.doc.getText('t').insert(7, 'and typed ');
    const { saves, connection } = storage(stored);
    await recoverBrowserNotes(connection);
    expect(textOf(saves[0].yrs_state)).toBe('pulled and typed saved!');
  });

  it('is removed by the save that holds its last edit, whatever the save brought', () => {
    const editor = open(stored);
    editor.type('!');
    const acknowledge = captureBrowserAcknowledgement('note');
    // A merged save hands the editor a state before it acknowledges.
    const other = new Y.Doc();
    other.getText('t').insert(0, 'theirs ');
    Y.applyUpdate(editor.doc, Y.encodeStateAsUpdate(other), 'sync');
    acknowledge();
    expect(browserEditsSettled()).toBe(true);
    expect(logKeys()).toEqual([]);
  });

  it('stays, on the new revision, when an edit came during the save', async () => {
    const editor = open(stored);
    editor.type(' one');
    const acknowledge = captureBrowserAcknowledgement('note');
    const saved = storage(editor.doc);
    editor.type(' two');
    rememberBrowserNote(saved.note);
    acknowledge();
    editor.type(' three');
    await recoverBrowserNotes(saved.connection);
    expect(textOf(saved.saves[0].yrs_state)).toBe('saved one two three');
    expect(recoveryStatus.copies).toEqual([]);
  });

  it('never replaces what a merged save stored and the log did not get', async () => {
    const editor = open(stored);
    editor.type(' one');
    const acknowledge = captureBrowserAcknowledgement('note');
    const merged = new Y.Doc();
    Y.applyUpdate(merged, Y.encodeStateAsUpdate(editor.doc));
    merged.getText('t').insert(0, 'theirs ');
    // The note closes during the save, so nothing takes the merge in.
    editor.type(' two');
    const saved = storage(merged);
    rememberBrowserNote(saved.note);
    acknowledge();
    await recoverBrowserNotes(saved.connection);
    expect(textOf(saved.saves[0].yrs_state)).toBe('theirs saved one two');
    expect(saved.saves[0].body).toBe('rendered: theirs saved one two');
  });

  it('is dropped without a save when the note has its edits', async () => {
    const editor = open(stored);
    editor.type(' typed');
    const write = beginBrowserWrite(
      'note',
      captureBrowserAcknowledgement('note').token
    );
    // The page goes after the commit and before the answer.
    write.finish();
    const { saves, connection } = storage(editor.doc);
    await recoverBrowserNotes(connection);
    expect(saves).toEqual([]);
    expect(recoveryStatus.copies).toEqual([]);
    expect(browserEditsSettled()).toBe(true);
  });

  it('becomes a copy that can be read when another edit was saved since', async () => {
    const editor = open(stored);
    editor.type(' typed');
    stored.getText('t').insert(0, 'restored ');
    const { saves, connection } = storage(stored);
    await recoverBrowserNotes(connection);
    expect(saves).toEqual([]);
    const [copy] = recoveryStatus.copies;
    expect(copy.reason).toBe('conflict');
    const { body, state } = JSON.parse(copy.raw);
    expect(body).toBe('rendered: saved typed');
    expect(textOf(Uint8Array.from(atob(state), (c) => c.charCodeAt(0)))).toBe(
      'saved typed'
    );
    expect(localStorage.getItem(draftKey)).toBeNull();
    expect(logKeys()).toEqual([]);
  });

  it('stays as it is once it is the only copy of a conflict', async () => {
    const editor = open(stored);
    editor.type(' typed');
    stored.getText('t').insert(0, 'restored ');
    // The draft cannot move to the copies.
    const stop = onWrite((key) => {
      if (key.startsWith(names.archive)) full();
    });
    await recoverBrowserNotes(storage(stored).connection);
    stop();
    const kept = { ...localStorage };
    editor.doc.getText('t').delete(5, 6);
    expect({ ...localStorage }).toEqual(kept);
    expect(textOf(Y.encodeStateAsUpdate(editor.doc))).toBe('saved');
  });

  it('keeps what was typed while recovery ran', async () => {
    const editor = open(stored);
    editor.type(' one');
    const { note, connection, request } = storage(stored);
    const answer = request.getMockImplementation()!;
    request.mockImplementation(async (method, args) => {
      if ((args as { command?: string }).command === 'load_note') {
        editor.type(' two');
        return note;
      }
      return answer(method, args);
    });
    await recoverBrowserNotes(connection);
    request.mockImplementation(answer);
    const next = storage(stored);
    await recoverBrowserNotes(next.connection);
    expect(textOf(next.saves[0].yrs_state)).toBe('saved one two');
  });

  it('starts over with a full copy once its updates add up', async () => {
    const editor = open(stored);
    editor.type('a');
    const [first] = logKeys();
    for (let i = 0; i < 30; i++) editor.type('0123456789'.repeat(1000));
    expect(logKeys()).not.toContain(first);
    const { saves, connection } = storage(stored);
    await recoverBrowserNotes(connection);
    expect(textOf(saves[0].yrs_state)).toBe(editor.doc.getText('t').toString());
  });

  it('stays with its log when the draft of a new one does not fit', async () => {
    const editor = open(stored);
    editor.type('a');
    const before = logKeys();
    const acknowledge = captureBrowserAcknowledgement('note');
    const stop = onWrite((key) => {
      if (key === draftKey) full();
    });
    for (let i = 0; i < 30; i++) editor.type('0123456789'.repeat(1000));
    stop();
    expect(editor.failures).toHaveLength(1);
    expect(logKeys()).toEqual(expect.arrayContaining(before));
    expect(new Set(logKeys().map((key) => key.split(':').at(-2))).size).toBe(1);
    acknowledge();
    const { saves, connection } = storage(stored);
    await recoverBrowserNotes(connection);
    expect(textOf(saves[0].yrs_state)).toBe(editor.doc.getText('t').toString());
  });

  it('holds the edits of two editors of one note', async () => {
    const [a, b] = [open(stored), open(stored)];
    a.type(' first');
    b.type(' second');
    a.type(' again');
    const { saves, connection } = storage(stored);
    await recoverBrowserNotes(connection);
    const text = textOf(saves[0].yrs_state);
    expect(text).toContain(' first again');
    expect(text).toContain(' second');
  });

  it('takes a full copy again after an update did not fit', async () => {
    const editor = open(stored);
    editor.type(' one');
    const stop = onWrite(full);
    editor.type(' two');
    expect(recoveryStatus.unavailable).toBe(true);
    stop();
    editor.type(' three');
    const { saves, connection } = storage(stored);
    await recoverBrowserNotes(connection);
    expect(textOf(saves[0].yrs_state)).toBe('saved one two three');
  });

  it('leaves nothing behind when the first copy does not fit', () => {
    const editor = open(stored);
    // The full copy fits, the draft that names it does not.
    const stop = onWrite((key) => {
      if (key === draftKey) full();
    });
    editor.type('x');
    stop();
    expect(editor.failures).toHaveLength(1);
    expect(localStorage.length).toBe(0);
    expect(journals.size).toBe(0);
  });

  it('sweeps a log no draft names', async () => {
    localStorage.setItem(names.log + 'stray:0', 'AA==');
    await recoverBrowserNotes(storage(stored).connection);
    expect(logKeys()).toEqual([]);
  });
});

const folio = (state: Uint8Array) =>
  createFolioSession({
    parent: document.body.appendChild(document.createElement('div')),
    state,
    markdown: 'Saved.\n'
  });

describe('drafts of an open Folio note', () => {
  beforeAll(async () => {
    await initFolio({
      module_or_path: readFileSync(
        'node_modules/folio-codemirror/wasm/folio_web_bg.wasm'
      )
    });
  });

  it('starts a log of its own after a classic editor of the note', async () => {
    const classic = open(stored);
    classic.type(' classic');
    const editor = await folio(new Uint8Array());
    editor.view.dispatch({
      changes: { from: 0, insert: 'Folio. ' },
      userEvent: 'input'
    });
    checkpointBrowserDocument('note', editor, 'markdown');
    expect([...journals.get('note')!.docs]).toEqual([editor]);
    editor.destroy();
  });

  it('has every edit in storage, replayed as Folio reads it', async () => {
    const editor = await folio(new Uint8Array());
    const note = {
      id: 'note',
      body: 'Saved.\n',
      yrs_state: Array.from(editor.encodeUpdate()),
      trashed: false
    };
    rememberBrowserNote(note);
    editor.view.dispatch({
      changes: { from: 0, insert: 'Typed. ' },
      userEvent: 'input'
    });
    checkpointBrowserDocument('note', editor, 'markdown');
    editor.view.dispatch({
      changes: { from: 0, insert: 'More. ' },
      userEvent: 'input'
    });
    editor.destroy();

    const saves: { yrs_state: number[] }[] = [];
    const request = vi.fn(async (method: string, args: unknown) => {
      if (method === 'receipt') return null;
      const { command, args: operation } = args as {
        command: string;
        args: { input: (typeof saves)[number] };
      };
      if (command === 'render_markdown_state') return 'rendered';
      if (command === 'load_note') return note;
      saves.push(operation.input);
      return { id: 'note', body: 'rendered' };
    });
    await recoverBrowserNotes({ request } as unknown as Pick<
      BrowserStorageClient,
      'request'
    >);
    const recovered = await folio(Uint8Array.from(saves[0].yrs_state));
    expect(recovered.markdown()).toBe('More. Typed. Saved.\n');
    recovered.destroy();
  });
});
