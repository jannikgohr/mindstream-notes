import { cleanup, render, waitFor } from '@testing-library/svelte';
import { readFileSync } from 'node:fs';
import { tick } from 'svelte';
import initFolio from 'folio-codemirror/wasm';
import { afterEach, beforeAll, expect, it, vi } from 'vitest';
import type { Note, SavedNote } from '$lib/api';
import { notificationState } from '$lib/notifications/store.svelte';
import { getNoteHistory } from '$lib/stores/note-history-bridge.svelte';
import { tree } from '$lib/stores/tree.svelte';

const h = vi.hoisted(() => ({
  saveNote: vi.fn(),
  createNote: vi.fn(),
  captureNoteVersion: vi.fn(async () => null)
}));

vi.mock('$lib/api', async (original) => ({
  ...(await original<typeof import('$lib/api')>()),
  loadNote: async (id: string) =>
    ({
      id,
      title: 'Trip',
      note_kind: 'markdown',
      folio: true,
      body: 'Saved.\n',
      yrs_state: [],
      revision: 1
    }) as unknown as Note,
  saveNote: h.saveNote,
  createNote: h.createNote,
  etebaseSession: async () => null,
  captureNoteVersion: h.captureNoteVersion
}));

import FolioNoteEditor from './FolioNoteEditor.svelte';

const FULL = {
  code: 'database',
  message: 'database error: database or disk is full'
};

beforeAll(async () => {
  await initFolio({
    module_or_path: readFileSync(
      'node_modules/folio-codemirror/wasm/folio_web_bg.wasm'
    )
  });
});

afterEach(() => {
  cleanup();
  notificationState.items = [];
});

it('keeps a notice for a Folio note closed while its save fails, and saves it from there', async () => {
  tree.notesById = {
    n1: { id: 'n1', title: 'Trip', note_kind: 'markdown', folio: true }
  } as unknown as typeof tree.notesById;
  h.saveNote.mockRejectedValue(FULL);
  const view = render(FolioNoteEditor, { noteId: 'n1' });
  await waitFor(() => expect(getNoteHistory('n1')).toBeTruthy());
  getNoteHistory('n1')!.restoreSnapshot('Typed before closing.\n');

  view.unmount();
  await waitFor(() =>
    expect(notificationState.items.map((n) => n.kind)).toEqual(['save-failed'])
  );

  h.saveNote.mockReset().mockResolvedValue({
    id: 'n1',
    revision: 2
  } as unknown as SavedNote);
  notificationState.items[0].onOpen?.();
  await waitFor(() => expect(notificationState.items).toEqual([]));
  expect(h.saveNote).toHaveBeenCalledOnce();
  expect(h.saveNote.mock.calls[0][0]).toMatchObject({
    id: 'n1',
    body: 'Typed before closing.\n'
  });
});

it('saves what was typed into a Folio note before it went to the trash, and nothing after', async () => {
  const at = (trashed: boolean) =>
    ({
      n1: {
        id: 'n1',
        title: 'Trip',
        note_kind: 'markdown',
        folio: true,
        trashed
      }
    }) as unknown as typeof tree.notesById;
  tree.ready = true;
  tree.notesById = at(false);
  h.saveNote.mockReset().mockResolvedValue({ id: 'n1', revision: 2 });
  const view = render(FolioNoteEditor, { noteId: 'n1' });
  await waitFor(() => expect(getNoteHistory('n1')).toBeTruthy());
  getNoteHistory('n1')!.restoreSnapshot('Typed in time.\n');

  tree.notesById = at(true);
  await tick();
  view.unmount();
  await waitFor(() => expect(h.saveNote).toHaveBeenCalledOnce());
  expect(h.saveNote.mock.calls[0][0]).toMatchObject({
    id: 'n1',
    body: 'Typed in time.\n'
  });
});

it('keeps a refused edit as one copy, however often it is tried', async () => {
  tree.notesById = {
    n2: { id: 'n2', title: 'Trip', note_kind: 'markdown', folio: true }
  } as unknown as typeof tree.notesById;
  h.saveNote.mockReset().mockRejectedValue({ reason: 'note_schema_unknown' });
  h.createNote.mockReset().mockRejectedValueOnce(FULL);
  const view = render(FolioNoteEditor, { noteId: 'n2' });
  await waitFor(() => expect(getNoteHistory('n2')).toBeTruthy());
  getNoteHistory('n2')!.restoreSnapshot('Typed after a conversion.\n');

  view.unmount();
  await waitFor(() => expect(notificationState.items).toHaveLength(1));
  h.createNote.mockImplementation(async (input: { title?: string }) => ({
    id: 'copy',
    title: input.title,
    note_kind: 'markdown'
  }));
  notificationState.items[0].onOpen?.();
  await waitFor(() => expect(notificationState.items).toEqual([]));

  expect(h.createNote).toHaveBeenCalledTimes(2);
  expect(h.createNote.mock.calls[1][0]).toMatchObject({
    body: 'Typed after a conversion.\n'
  });
  expect(h.saveNote).toHaveBeenCalledTimes(2);
});

it('refuses a restore into a Folio note in the trash, so History does not say it was restored', async () => {
  tree.notesById = {
    n3: {
      id: 'n3',
      title: 'Trip',
      note_kind: 'markdown',
      folio: true,
      trashed: true
    }
  } as unknown as typeof tree.notesById;
  tree.ready = true;
  try {
    render(FolioNoteEditor, { noteId: 'n3' });
    await waitFor(() => expect(getNoteHistory('n3')).toBeTruthy());
    expect(() => getNoteHistory('n3')!.restoreSnapshot('Older.\n')).toThrow(
      'this note is read-only'
    );
    expect(getNoteHistory('n3')!.currentSnapshot()).toBe('Saved.\n');
  } finally {
    tree.ready = false;
  }
});

it('refuses a restore whose checkpoint was not kept, so the edits are not lost', async () => {
  tree.notesById = {
    n4: { id: 'n4', title: 'Trip', note_kind: 'markdown', folio: true }
  } as unknown as typeof tree.notesById;
  h.captureNoteVersion.mockClear();
  render(FolioNoteEditor, { noteId: 'n4' });
  // The version kept on opening, so the refusal meets the checkpoint.
  await waitFor(() => expect(h.captureNoteVersion).toHaveBeenCalledOnce());
  h.captureNoteVersion.mockRejectedValueOnce(FULL);
  await expect(
    getNoteHistory('n4')!.captureRestoreCheckpoint!()
  ).rejects.toEqual(FULL);
});

it('refuses a restore that reaches a closed Folio note', async () => {
  tree.notesById = {
    n5: { id: 'n5', title: 'Trip', note_kind: 'markdown', folio: true }
  } as unknown as typeof tree.notesById;
  const view = render(FolioNoteEditor, { noteId: 'n5' });
  await waitFor(() => expect(getNoteHistory('n5')).toBeTruthy());
  const bridge = getNoteHistory('n5')!;
  view.unmount();
  expect(() => bridge.restoreSnapshot('Older.\n')).toThrow(
    'this note is read-only'
  );
});
