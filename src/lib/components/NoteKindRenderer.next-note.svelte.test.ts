import { cleanup, render, waitFor } from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';
import type { Note, RoomInfo } from '$lib/api';

const api = vi.hoisted(() => ({
  noteRoomInfo: vi.fn(),
  captureNoteVersion: vi.fn()
}));
vi.mock('$lib/api', async (original) => ({
  ...(await original<typeof import('$lib/api')>()),
  loadNote: async (id: string) =>
    ({ id, body: `Text of ${id}`, yrs_state: [] }) as unknown as Note,
  saveNote: async ({ id }: { id: string }) => ({ id }),
  ...api
}));

import { setSettingValue } from '$lib/settings/store.svelte';
import { getNoteHistory } from '$lib/stores/note-history-bridge.svelte';
import NoteKindRenderer from './NoteKindRenderer.svelte';

afterEach(cleanup);

it.each(['markdown', 'kanban'])(
  'leaves the next note alone when a %s note closes before its room is known',
  async (noteKind) => {
    void setSettingValue('account.serverUrl', 'https://sync.example');
    let answer = (_: RoomInfo | null) => {};
    const asked = new Promise<RoomInfo | null>((resolve) => (answer = resolve));
    api.noteRoomInfo
      .mockReset()
      .mockImplementation(async (id: string) => (id === 'a' ? asked : null));
    api.captureNoteVersion.mockReset().mockResolvedValue(null);

    const { rerender } = render(NoteKindRenderer, { noteId: 'a', noteKind });
    await waitFor(() => expect(api.noteRoomInfo).toHaveBeenCalledWith('a'), {
      timeout: 10_000
    });
    await rerender({ noteId: 'b', noteKind });
    await waitFor(() => expect(getNoteHistory('b')).toBeTruthy(), {
      timeout: 10_000
    });
    const bridge = getNoteHistory('b');
    answer(null);
    await new Promise((resolve) => setTimeout(resolve));

    expect(getNoteHistory('b')).toBe(bridge);
    for (const [id, , , body] of api.captureNoteVersion.mock.calls)
      expect([id, body]).toEqual(['b', 'Text of b']);
  },
  30_000
);
