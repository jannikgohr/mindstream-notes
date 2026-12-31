import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor
} from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';
import { setMode } from 'mode-watcher';
import { tick } from 'svelte';
import { EditorView } from '@codemirror/view';
import * as Y from 'yjs';
import { KanbanStore } from '@svar-ui/kanban-store';
import { Awareness } from 'y-protocols/awareness';
import type { Note, UpdateNoteInput } from '$lib/api';
import { emit, TauriEventName, type TauriEvents } from '$lib/api/events';
import {
  parseHistorySnapshot,
  serializeYjsSnapshot
} from '$lib/history/snapshot';
import {
  defaultColumns,
  readBoardFromYDoc,
  removeCardFromYDoc,
  updateCardInYDoc,
  upsertBoardIntoYDoc,
  type KanbanCardData
} from '$lib/kanban/kanban-yjs';
import { getNoteHistory } from '$lib/stores/note-history-bridge.svelte';
import { toasts } from './toast.svelte';

const stored = vi.hoisted(() => ({
  state: [] as number[],
  log: [] as string[],
  saves: [] as UpdateNoteInput[],
  copies: 0,
  /** A newer app has converted the note. */
  newer: false
}));
vi.mock('$lib/api', async (original) => ({
  ...(await original<typeof import('$lib/api')>()),
  loadNote: async (id: string) =>
    ({
      id,
      note_kind: 'kanban',
      body: '',
      yrs_state: stored.state,
      newer_version: stored.newer
    }) as unknown as Note,
  saveNote: async (input: UpdateNoteInput) => {
    if (stored.newer && input.id !== 'copy')
      throw { reason: 'note_schema_unknown' };
    stored.log.push(`save of ${input.id}`);
    stored.saves.push(input);
    return { id: input.id };
  }
}));

vi.mock('$lib/stores/tree.svelte', async (original) => ({
  ...(await original<typeof import('$lib/stores/tree.svelte')>()),
  createNoteIn: async () => {
    stored.copies += 1;
    return 'copy';
  }
}));

vi.mock('$lib/api/history', async (original) => ({
  ...(await original<typeof import('$lib/api/history')>()),
  captureCurrentNoteVersion: async (id: string) => {
    stored.log.push(`version of ${id}`);
    return null;
  }
}));

import KanbanNoteEditor from './KanbanNoteEditor.svelte';

// See KanbanCardContent.svelte.test.ts.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

afterEach(() => {
  cleanup();
  stored.state = [];
  stored.saves = [];
  stored.newer = false;
  toasts.items = [];
  setMode('light');
  vi.restoreAllMocks();
});

/** plugins-2#1: History asks before a restore only when it knows of others. */
it('tells History how many others are on the board', async () => {
  const rooms = vi.spyOn(Awareness.prototype, 'setLocalState').mock.contexts;
  render(KanbanNoteEditor, { noteId: 'board' });
  await waitFor(() => expect(getNoteHistory('board')).toBeTruthy());
  const others = () => getNoteHistory('board')?.peerCount?.();
  expect(others()).toBe(0);
  const room = rooms[0] as Awareness;
  room.states.set(room.clientID + 1, { user: { name: 'ada' } });
  expect(others()).toBe(1);
});

/** Opens a board and its card 'milk'. `remote` changes it from elsewhere, and
 *  wins where both changed the same field. */
async function openCard(
  milk: Partial<KanbanCardData> = {},
  others: KanbanCardData[] = [],
  noteId = 'board'
) {
  const doc = new Y.Doc();
  doc.clientID = 2 ** 32 - 1;
  const store = () => {
    stored.state = Array.from(Y.encodeStateAsUpdate(doc));
  };
  upsertBoardIntoYDoc(doc, {
    columns: defaultColumns(),
    cards: [
      { id: 'milk', label: 'Buy milk', column: 'todo', order: 0, ...milk },
      ...others
    ]
  });
  store();
  const { container } = render(KanbanNoteEditor, { noteId });
  await fireEvent.click(await screen.findByText('Buy milk'));
  const title = await waitFor(() => {
    const input = container.querySelector<HTMLInputElement>(
      '.kanban-card-editor input'
    );
    expect(input).toBeTruthy();
    return input!;
  });
  return {
    container,
    title,
    description: () =>
      container.querySelector('.kanban-card-editor .cm-content')?.textContent,
    card: () => {
      const snapshot = parseHistorySnapshot(
        getNoteHistory(noteId)!.currentSnapshot() as string,
        'kanban'
      );
      const now = new Y.Doc();
      if ('bytes' in snapshot) Y.applyUpdate(now, snapshot.bytes);
      return readBoardFromYDoc(now).cards[0];
    },
    remote: async (change: (card: Y.Map<unknown>, doc: Y.Doc) => void) => {
      change(doc.getArray<Y.Map<unknown>>('kanban:cards').get(0), doc);
      store();
      await emit(TauriEventName.SyncCompleted, {
        assets_pulled_ids: [],
        notes_pulled_ids: [noteId]
      } as unknown as TauriEvents['sync-completed']);
    }
  };
}

it('keeps what others change on the open card while its title is typed', async () => {
  const { title, description, card, remote } = await openCard({
    description: 'one litre'
  });
  title.focus();
  await fireEvent.input(title, { target: { value: 'Buy oat milk' } });
  title.setSelectionRange(3, 3);
  await remote((milk) => {
    milk.set('description', 'two litres');
    milk.set('priority', 3);
  });
  await waitFor(() => expect(description()).toBe('two litres'));
  expect(title.value).toBe('Buy oat milk');
  expect(title.selectionStart).toBe(3);
  await remote((milk) => milk.set('description', 'three litres'));
  await waitFor(() => expect(description()).toBe('three litres'));

  await fireEvent.input(title, { target: { value: 'Buy soy milk' } });
  expect(card()).toMatchObject({
    label: 'Buy soy milk',
    description: 'three litres',
    priority: 3
  });

  await remote((milk) => {
    milk.delete('description');
    milk.set('label', 'Buy cake');
  });
  await waitFor(() => expect(description()).not.toContain('litres'));
  await remote((milk) => milk.set('description', 'four litres'));
  await waitFor(() => expect(description()).toBe('four litres'));
  expect(title.value).toBe('Buy soy milk');
});

/** The description field as CodeMirror has it, with the text cut to `to`. */
function cutDescription(container: HTMLElement, to: number) {
  const field = container.querySelector<HTMLElement>(
    '.kanban-card-editor .cm-content'
  )!;
  const view = EditorView.findFromDOM(field)!;
  view.focus();
  const { length } = view.state.doc;
  view.dispatch({ changes: { from: to, to: length }, userEvent: 'delete' });
  return {
    view,
    undo: () => fireEvent.keyDown(field, { key: 'z', ctrlKey: true })
  };
}

it.each(['other', 'hello'])(
  'undo in the description of a card %j brings nothing of another card back',
  async (text) => {
    const { container, title, description, card } = await openCard(
      { description: 'hello world' },
      [
        {
          id: 'bread',
          label: 'Bake bread',
          column: 'todo',
          order: 1,
          description: text
        }
      ]
    );
    const { view, undo } = cutDescription(container, 5);
    view.dispatch({ selection: { anchor: 4 } });
    view.contentDOM.blur();
    expect(card().description).toBe('hello');
    await fireEvent.click(screen.getByText('Bake bread'));
    await waitFor(() => expect(title.value).toBe('Bake bread'));
    await waitFor(() => expect(description()).toBe(text));
    expect(view.state.selection.main.head).toBe(0);
    view.focus();
    await undo();
    expect(description()).toBe(text);

    cutDescription(container, 2);
    expect(description()).toBe(text.slice(0, 2));
    await undo();
    expect(description()).toBe(text);
  }
);

it('merges typing by two in one description, and undo keeps to the own', async () => {
  const { container, description, card, remote } = await openCard({
    description: 'hello world'
  });
  const { view, undo } = cutDescription(container, 5);
  view.dispatch({ selection: { anchor: 4 } });
  await remote((_, doc) =>
    updateCardInYDoc(doc, 'milk', { description: 'oh, hello world' })
  );
  await waitFor(() => expect(description()).toBe('oh, hello'));
  expect(card().description).toBe('oh, hello');
  expect(view.state.selection.main.head).toBe(8);
  view.dispatch({ changes: { from: 9, insert: '!' }, userEvent: 'input.type' });
  await undo();
  await undo();
  expect(description()).toBe('oh, hello world');
  expect(card().description).toBe('oh, hello world');

  // Changes on both sides of what was typed here come at once.
  view.dispatch({ changes: { from: 4, to: 9, insert: 'HELLO' } });
  view.dispatch({ selection: { anchor: 9 } });
  await remote((_, doc) => {
    updateCardInYDoc(doc, 'milk', { description: 'ah, hello world' });
    updateCardInYDoc(doc, 'milk', { description: 'ah, hello world?' });
  });
  await waitFor(() => expect(description()).toBe('ah, HELLO world?'));
  expect(view.state.selection.main.head).toBe(9);
  await undo();
  expect(card().description).toBe('ah, hello world?');

  // An older app replaces the text.
  view.dispatch({ selection: { anchor: 9 } });
  await remote((milk) => milk.set('description', 'ah, hello all'));
  await waitFor(() => expect(description()).toBe('ah, hello all'));
  expect(view.state.selection.main.head).toBe(9);
});

it('makes one undo step of typing, and one of each other change', async () => {
  const { container, title, description, card } = await openCard({
    description: 'one cut'
  });
  const { view, undo: undoTyping } = cutDescription(container, 3);
  for (const typed of [' ', 't', 'w', 'o'])
    view.dispatch({
      changes: { from: view.state.doc.length, insert: typed },
      userEvent: 'input.type'
    });
  await fireEvent.input(title, { target: { value: 'Buy oat milk' } });
  title.blur();
  expect(card()).toMatchObject({
    label: 'Buy oat milk',
    description: 'one two'
  });
  const undo = () =>
    fireEvent.click(screen.getByRole('button', { name: 'Undo' }));
  await undo();
  expect(card()).toMatchObject({ label: 'Buy milk', description: 'one two' });
  await undo();
  expect(card()).toMatchObject({ label: 'Buy milk', description: 'one cut' });
  expect(description()).toBe('one cut');
  expect(
    screen.getByRole('button', { name: 'Undo' }).hasAttribute('disabled')
  ).toBe(true);
  // The field's own undo does not bring the cut back a second time.
  await undoTyping();
  expect(card().description).toBe('one cut');
});

/** A board as an app before version 3 stores it, with `version` 3's marker
 *  where another device's change came in without the version. */
function oldBoard(description: string, marked = false): Y.Doc {
  const doc = new Y.Doc();
  const add = (list: string, entry: Record<string, unknown>) =>
    doc
      .getArray(list)
      .push([new Y.Map(Object.entries({ ...entry, order: 0 }))]);
  add('kanban:columns', { id: 'todo', label: 'To do' });
  add('kanban:cards', {
    id: 'milk',
    label: 'Buy milk',
    column: 'todo',
    description
  });
  if (marked) doc.getMap('kanban:meta').set('v3', true);
  return doc;
}
/** The card as the only save of `noteId` stored it. */
async function savedCard(noteId: string) {
  const saves = () => stored.saves.filter((save) => save.id === noteId);
  await waitFor(() => expect(saves()).toHaveLength(1));
  const [{ payload_schema, yrs_state }] = saves();
  const doc = new Y.Doc();
  Y.applyUpdate(doc, new Uint8Array(yrs_state!));
  return { payload_schema, ...readBoardFromYDoc(doc).cards[0] };
}

it.each(['old', 'marked'])(
  'saves an %s board at its version once it is changed',
  async (noteId) => {
    stored.state = Array.from(
      Y.encodeStateAsUpdate(oldBoard('one litre', noteId === 'marked'))
    );
    const { container } = render(KanbanNoteEditor, { noteId });
    await fireEvent.click(await screen.findByText('Buy milk'));
    const title = await waitFor(() => {
      const input = container.querySelector<HTMLInputElement>(
        '.kanban-card-editor input'
      );
      expect(input).toBeTruthy();
      return input!;
    });
    await fireEvent.input(title, { target: { value: 'Buy oat milk' } });
    title.blur();
    cleanup();
    expect(await savedCard(noteId)).toMatchObject({
      payload_schema: 3,
      label: 'Buy oat milk',
      description: 'one litre'
    });
  }
);

it('restores a version of an older format into a changed board', async () => {
  const { container, card } = await openCard(
    { description: 'one litre', tags: ['a'] },
    [],
    'restored'
  );
  const { undo } = cutDescription(container, 3);
  expect(card().description).toBe('one');
  await getNoteHistory('restored')!.restoreSnapshot(
    serializeYjsSnapshot(
      'kanban',
      Y.encodeStateAsUpdate(oldBoard('two litres'))
    )
  );
  expect(card()).toMatchObject({ description: 'two litres', tags: [] });
  // What the restore put back must not come back once more.
  await undo();
  expect(card().description).toBe('two litres');
  expect(
    screen.getByRole('button', { name: 'Undo' }).hasAttribute('disabled')
  ).toBe(true);
  cleanup();
  expect(await savedCard('restored')).toMatchObject({
    payload_schema: 3,
    description: 'two litres'
  });
});

it('does not open a board that a newer app has converted', async () => {
  stored.newer = true;
  render(KanbanNoteEditor, { noteId: 'board' });
  await new Promise((done) => setTimeout(done));
  expect(getNoteHistory('board')).toBeFalsy();
});

it('keeps an edit as a copy when a newer app converts the board', async () => {
  const { title, card, remote } = await openCard({}, [], 'converted');
  await fireEvent.input(title, { target: { value: 'Buy oat milk' } });
  title.blur();
  stored.newer = true;
  await remote((milk) => milk.set('priority', 3));
  expect(await savedCard('copy')).toMatchObject({
    payload_schema: 3,
    label: 'Buy oat milk'
  });
  expect(card().priority).toBeUndefined();

  // What is typed before the tree has the board read-only.
  await fireEvent.input(title, { target: { value: 'Buy soy milk' } });
  title.blur();
  stored.saves = [];
  cleanup();
  expect((await savedCard('copy')).label).toBe('Buy soy milk');
  expect(stored.copies).toBe(1);
});

it('shows a title others changed, but not while it is being typed', async () => {
  const { title, description, card, remote } = await openCard();
  await remote((milk) => milk.set('label', 'Buy bread'));
  await waitFor(() => expect(title.value).toBe('Buy bread'));

  title.focus();
  await fireEvent.input(title, { target: { value: 'Buy bread rolls' } });
  await remote((milk) => milk.set('description', 'with seeds'));
  await waitFor(() => expect(description()).toBe('with seeds'));
  await remote((milk) => milk.set('label', 'Buy cake'));
  await waitFor(() => expect(card().label).toBe('Buy cake'));
  await tick();
  expect(title.value).toBe('Buy bread rolls');
  title.blur();
  await waitFor(() => expect(title.value).toBe('Buy cake'));
});

it('shows the text an undo brings back in the open card', async () => {
  const { title, card } = await openCard();
  title.focus();
  await fireEvent.input(title, { target: { value: 'Buy milk!' } });
  title.blur();
  await fireEvent.click(screen.getByRole('button', { name: 'Undo' }));
  expect(card().label).toBe('Buy milk');
  await waitFor(() => expect(title.value).toBe('Buy milk'));
});

it('keeps a new label on the open card, and an undo takes it off', async () => {
  const { title, card } = await openCard();
  const labels = screen.getByPlaceholderText('Add labels');
  await fireEvent.input(labels, { target: { value: 'Groceries' } });
  await fireEvent.keyDown(labels, { key: 'Enter' });
  await fireEvent.focusOut(labels);
  const remove = () =>
    screen.queryByRole('button', { name: 'Remove Groceries' });
  await waitFor(() => expect(remove()).toBeTruthy());
  expect(card().tags).toHaveLength(1);
  await fireEvent.input(title, { target: { value: 'Buy milk!' } });
  title.blur();
  await tick();
  expect(remove()).toBeTruthy();

  (document.activeElement as HTMLElement).blur();
  await fireEvent.click(remove()!);
  expect(remove()).toBeNull();
  await fireEvent.click(screen.getByRole('button', { name: 'Undo' }));
  await waitFor(() => expect(remove()).toBeTruthy());

  await fireEvent.click(remove()!);
  await fireEvent.focus(labels);
  expect(
    screen.getByRole('button', { name: 'Delete unused label Groceries' })
  ).toBeTruthy();
});

it('keeps a version of a changed board when it closes, after its last save', async () => {
  const { title } = await openCard({}, [], 'closing');
  await fireEvent.input(title, { target: { value: 'Buy oat milk' } });
  await fireEvent.keyDown(title, { key: 'Enter' });
  cleanup();
  const log = () => stored.log.filter((entry) => entry.endsWith('closing'));
  await waitFor(() => expect(log()).toHaveLength(2));
  expect(log()).toEqual(['save of closing', 'version of closing']);
});

it('shows the board as it is while a list is dragged', async () => {
  const { container } = await openCard();
  const collapsed = () =>
    container.querySelectorAll('.wx-column.wx-collapsed').length;
  await fireEvent.click(
    screen.getAllByRole('button', { name: 'Collapse list' })[0]
  );
  await waitFor(() => expect(collapsed()).toBe(1));
  const handle = screen.getAllByRole('button', { name: 'Reorder list' })[0];
  await fireEvent.pointerDown(handle, { button: 0, pointerId: 1 });
  await fireEvent.pointerMove(window, { pointerId: 1, clientX: 5 });
  expect(collapsed()).toBe(1);
  await fireEvent.pointerCancel(window, { pointerId: 1 });
  expect(collapsed()).toBe(1);
});

it('keeps a deleted card away when the theme changes', async () => {
  const { container } = await openCard();
  await fireEvent.click(screen.getByRole('button', { name: 'Delete' }));
  await waitFor(() => expect(screen.queryByText('Buy milk')).toBeNull());
  const themed = container.querySelector('.kanban-scope');
  setMode('dark');
  await waitFor(() =>
    expect(container.querySelector('.kanban-scope')).not.toBe(themed)
  );
  expect(screen.queryByText('Buy milk')).toBeNull();
});

it('writes a place only for the card that is moved or added', async () => {
  const stores = vi.spyOn(KanbanStore.prototype, 'init').mock.contexts;
  // The changes made here win where both wrote the same number.
  const doc = new Y.Doc();
  doc.clientID = 1;
  const store = () => {
    stored.state = Array.from(Y.encodeStateAsUpdate(doc));
  };
  upsertBoardIntoYDoc(doc, {
    columns: defaultColumns(),
    cards: ['a', 'b', 'c', 'd'].map((id, order) => ({
      id,
      label: `Card ${id}`,
      column: 'todo',
      order
    }))
  });
  store();
  const { container } = render(KanbanNoteEditor, { noteId: 'board' });
  await screen.findByText('Card a');
  const titles = () =>
    [...container.querySelectorAll('.wx-card')].map((card) =>
      card.textContent?.trim()
    );

  const widget = stores[0] as KanbanStore;
  await widget.in.exec('move-card', { id: 'd', column: 'todo', before: 'a' });
  await widget.in.exec('add-card', {
    card: { id: 'e', label: 'Card e', column: 'todo' }
  });
  doc.getArray<Y.Map<unknown>>('kanban:cards').get(0).set('order', 9);
  store();
  await emit(TauriEventName.SyncCompleted, {
    assets_pulled_ids: [],
    notes_pulled_ids: ['board']
  } as unknown as TauriEvents['sync-completed']);
  await waitFor(() =>
    expect(titles()).toEqual(['Card d', 'Card b', 'Card c', 'Card e', 'Card a'])
  );
});

it('closes the editor of a card deleted elsewhere and says so', async () => {
  const board = new Y.Doc();
  const store = () => {
    stored.state = Array.from(Y.encodeStateAsUpdate(board));
  };
  const card = (id: string, label: string) => ({
    id,
    label,
    column: defaultColumns()[0].id,
    order: 0
  });
  upsertBoardIntoYDoc(board, {
    columns: defaultColumns(),
    cards: [card('milk', 'Buy milk'), card('bread', 'Bake bread')]
  });
  store();
  const { container } = render(KanbanNoteEditor, { noteId: 'board' });
  await fireEvent.click(await screen.findByText('Buy milk'));
  const editor = () => container.querySelector('.kanban-card-editor');
  await waitFor(() => expect(editor()).toBeTruthy());

  const synced = () => {
    store();
    return emit(TauriEventName.SyncCompleted, {
      assets_pulled_ids: [],
      notes_pulled_ids: ['board']
    } as unknown as TauriEvents['sync-completed']);
  };
  removeCardFromYDoc(board, 'bread');
  await synced();
  await waitFor(() => expect(screen.queryByText('Bake bread')).toBeNull());
  expect(editor()).toBeTruthy();
  expect(toasts.items).toEqual([]);

  removeCardFromYDoc(board, 'milk');
  await synced();
  await waitFor(() => expect(editor()).toBeNull());
  expect(toasts.items.map((toast) => toast.message)).toEqual([
    '“Buy milk” was deleted while you had it open, so its editor closed.'
  ]);
});
