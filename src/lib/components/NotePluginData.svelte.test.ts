import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';

const noteDataCarried = vi.fn();
let removed: (call: [string, string]) => void = () => {};
const noteDataRemove = vi.fn(async (id: string, plugin: string) =>
  removed([id, plugin])
);
let answer: (ok: boolean) => void = () => {};

vi.mock('$lib/api/plugin-note-data', () => ({
  noteDataCarried: (id: string) => noteDataCarried(id),
  noteDataRemove: (id: string, plugin: string) => noteDataRemove(id, plugin)
}));
vi.mock('$lib/components/confirm-dialog.svelte', () => ({
  confirm: () => new Promise<boolean>((resolve) => (answer = resolve)),
  alert: async () => {}
}));

import { emit, TauriEventName, type TauriEvents } from '$lib/api/events';
import NotePluginData from './NotePluginData.svelte';

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

it('removes from the note the row was listed for, even after a switch', async () => {
  noteDataCarried.mockImplementation(async (id: string) =>
    id === 'a' ? [{ pluginId: 'com.example.p', keys: 1, bytes: 9 }] : []
  );
  const view = render(NotePluginData, {
    noteId: 'a',
    modified: '1',
    readOnly: false
  });
  await fireEvent.click(
    await screen.findByRole('button', {
      name: 'Remove data from com.example.p'
    })
  );
  await view.rerender({ noteId: 'b', modified: '1', readOnly: false });
  expect(
    screen.queryByRole('button', { name: 'Remove data from com.example.p' })
  ).toBeNull();
  const call = new Promise<[string, string]>((resolve) => (removed = resolve));
  answer(true);
  expect(await call).toEqual(['a', 'com.example.p']);
});

it.each([
  ['stored here', () => emit(TauriEventName.NoteDataChanged, ['a'])],
  [
    'pulled',
    () =>
      emit(TauriEventName.SyncCompleted, {
        notes_pulled_ids: ['a']
      } as TauriEvents['sync-completed'])
  ]
])('lists data %s while the details are open', async (_, arrive) => {
  let loaded = () => {};
  const firstLoad = new Promise<void>((resolve) => (loaded = resolve));
  noteDataCarried
    .mockResolvedValue([{ pluginId: 'com.example.p', keys: 1, bytes: 9 }])
    .mockImplementationOnce(async () => {
      loaded();
      return [];
    });
  render(NotePluginData, { noteId: 'a', modified: '1', readOnly: false });
  await firstLoad;
  await arrive();
  expect(
    await screen.findByRole('button', {
      name: 'Remove data from com.example.p'
    })
  ).toBeTruthy();
});

it('shows what was stored while the first load was under way', async () => {
  const answers: ((items: unknown[]) => void)[] = [];
  noteDataCarried.mockImplementation(
    () => new Promise((resolve) => answers.push(resolve))
  );
  render(NotePluginData, { noteId: 'a', modified: '1', readOnly: false });
  await vi.waitFor(() => expect(answers).toHaveLength(1));
  await emit(TauriEventName.NoteDataChanged, ['a']);
  await vi.waitFor(() => expect(answers).toHaveLength(2));
  answers[1]([{ pluginId: 'com.example.p', keys: 1, bytes: 9 }]);
  const remove = { name: 'Remove data from com.example.p' };
  await screen.findByRole('button', remove);
  // The first load read the note before the write, and answers last.
  answers[0]([]);
  await tick();
  await tick();
  expect(screen.queryByRole('button', remove)).not.toBeNull();
});
