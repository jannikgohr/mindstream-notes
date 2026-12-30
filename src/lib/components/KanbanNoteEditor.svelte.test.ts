import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor
} from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';
import * as Y from 'yjs';
import { Awareness } from 'y-protocols/awareness';
import type { Note } from '$lib/api';
import { emit, TauriEventName, type TauriEvents } from '$lib/api/events';
import {
  defaultColumns,
  removeCardFromYDoc,
  upsertBoardIntoYDoc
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
    }) as unknown as Note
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
