import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor
} from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';
import { tick } from 'svelte';
import * as Y from 'yjs';
import { Awareness } from 'y-protocols/awareness';
import type { Note } from '$lib/api';
import { emit, TauriEventName, type TauriEvents } from '$lib/api/events';
import { parseHistorySnapshot } from '$lib/history/snapshot';
import {
  defaultColumns,
  readBoardFromYDoc,
  removeCardFromYDoc,
  upsertBoardIntoYDoc,
  type KanbanCardData
} from '$lib/kanban/kanban-yjs';
import { getNoteHistory } from '$lib/stores/note-history-bridge.svelte';
import { toasts } from './toast.svelte';

const stored = vi.hoisted(() => ({ state: [] as number[] }));
vi.mock('$lib/api', async (original) => ({
  ...(await original<typeof import('$lib/api')>()),
  loadNote: async (id: string) =>
    ({
      id,
      note_kind: 'kanban',
      body: '',
      yrs_state: stored.state
    }) as unknown as Note,
  saveNote: async ({ id }: { id: string }) => ({ id })
}));

import KanbanNoteEditor from './KanbanNoteEditor.svelte';

// See KanbanCardContent.svelte.test.ts.
Object.defineProperty(Comment, Symbol.hasInstance, {
  value: (node: unknown) => (node as Node | null)?.nodeType === 8
});

afterEach(() => {
  cleanup();
  stored.state = [];
  toasts.items = [];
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
async function openCard(milk: Partial<KanbanCardData> = {}) {
  const doc = new Y.Doc();
  doc.clientID = 2 ** 32 - 1;
  const store = () => {
    stored.state = Array.from(Y.encodeStateAsUpdate(doc));
  };
  upsertBoardIntoYDoc(doc, {
    columns: defaultColumns(),
    cards: [
      { id: 'milk', label: 'Buy milk', column: 'todo', order: 0, ...milk }
    ]
  });
  store();
  const { container } = render(KanbanNoteEditor, { noteId: 'board' });
  await fireEvent.click(await screen.findByText('Buy milk'));
  const title = await waitFor(() => {
    const input = container.querySelector<HTMLInputElement>(
      '.kanban-card-editor input'
    );
    expect(input).toBeTruthy();
    return input!;
  });
  return {
    title,
    description: () =>
      container.querySelector('.kanban-card-editor .cm-content')?.textContent,
    card: () => {
      const snapshot = parseHistorySnapshot(
        getNoteHistory('board')!.currentSnapshot() as string,
        'kanban'
      );
      const now = new Y.Doc();
      if ('bytes' in snapshot) Y.applyUpdate(now, snapshot.bytes);
      return readBoardFromYDoc(now).cards[0];
    },
    remote: async (change: (card: Y.Map<unknown>) => void) => {
      change(doc.getArray<Y.Map<unknown>>('kanban:cards').get(0));
      store();
      await emit(TauriEventName.SyncCompleted, {
        assets_pulled_ids: [],
        notes_pulled_ids: ['board']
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
