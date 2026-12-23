import { cleanup, render, waitFor } from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';
import { Awareness } from 'y-protocols/awareness';
import type { Note } from '$lib/api';
import { getNoteHistory } from '$lib/stores/note-history-bridge.svelte';

vi.mock('$lib/api', async (original) => ({
  ...(await original<typeof import('$lib/api')>()),
  loadNote: async (id: string) =>
    ({ id, note_kind: 'kanban', body: '', yrs_state: [] }) as unknown as Note
}));

import KanbanNoteEditor from './KanbanNoteEditor.svelte';

afterEach(() => {
  cleanup();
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
