import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';

const noteDataCarried = vi.fn();
const noteDataRemove = vi.fn(async () => undefined);
let answer: (ok: boolean) => void = () => {};

vi.mock('$lib/api/plugin-note-data', () => ({
  noteDataCarried: (id: string) => noteDataCarried(id),
  noteDataRemove: (id: string, plugin: string) => noteDataRemove(id, plugin)
}));
vi.mock('$lib/components/confirm-dialog.svelte', () => ({
  confirm: () => new Promise<boolean>((resolve) => (answer = resolve)),
  alert: async () => {}
}));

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
  answer(true);
  await vi.waitFor(() => expect(noteDataRemove).toHaveBeenCalled());
  expect(noteDataRemove).toHaveBeenCalledWith('a', 'com.example.p');
});
