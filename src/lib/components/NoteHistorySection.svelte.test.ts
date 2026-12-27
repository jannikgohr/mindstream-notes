import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { VersionSummary } from '$lib/api';

const api = vi.hoisted(() => ({
  captureNoteVersion: vi.fn(),
  listNoteVersions: vi.fn(),
  loadNote: vi.fn(),
  loadNoteVersion: vi.fn()
}));
vi.mock('$lib/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api')>()),
  ...api
}));
vi.mock('$lib/platform', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/platform')>()),
  isMobile: () => true
}));
// Desktop only; its editor stack is heavy to load in tests.
vi.mock('$lib/components/NoteHistoryModal.svelte', () => ({
  default: () => {}
}));

vi.mock('$lib/components/confirm-dialog.svelte', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  confirm: async () => true
}));

import NoteHistorySection from './NoteHistorySection.svelte';
import { registerNoteHistory } from '$lib/stores/note-history-bridge.svelte';

const version: VersionSummary = {
  id: 'v1',
  note_id: 'n1',
  created: '2026-11-20T10:00:00Z',
  note_kind: 'markdown',
  action: 'edited',
  label: null,
  ref_version_id: null,
  ref_created: null,
  words_added: 0,
  words_removed: 0,
  tokens_added: 0,
  tokens_removed: 0,
  size: 0,
  origin: 'local'
};

afterEach(cleanup);

describe('NoteHistorySection on mobile', () => {
  it('diffs an older version against the note as it is now', async () => {
    api.listNoteVersions.mockResolvedValue([version]);
    api.loadNoteVersion.mockResolvedValue({ body: 'one\ntwo\nthree' });
    api.loadNote.mockResolvedValue({ body: 'one\n2\nthree' });
    render(NoteHistorySection, { noteId: 'n1', noteKind: 'markdown' });

    await fireEvent.click(
      await screen.findByRole('button', { name: /Edited/ })
    );

    expect(await screen.findByText('+1 added')).toBeTruthy();
    expect(screen.getByText('−1 removed')).toBeTruthy();
  });

  it('restores the version as shown, not what a sync has added since', async () => {
    const restoreSnapshot = vi.fn();
    const unregister = registerNoteHistory('n1', {
      restoreSnapshot,
      currentSnapshot: () => 'now',
      snapshotNow: async () => {}
    });
    api.listNoteVersions.mockResolvedValue([{ ...version, origin: 'remote' }]);
    api.loadNoteVersion.mockResolvedValueOnce({ body: 'shown' });
    render(NoteHistorySection, { noteId: 'n1', noteKind: 'markdown' });
    await fireEvent.click(
      await screen.findByRole('button', { name: /Edited/ })
    );
    api.loadNoteVersion.mockResolvedValue({ body: 'shown and more' });

    await fireEvent.click(
      await screen.findByRole('button', { name: 'Restore this version' })
    );

    await vi.waitFor(() =>
      expect(restoreSnapshot).toHaveBeenCalledWith('shown')
    );
    unregister();
  });

  it('says which versions arrived through sync', async () => {
    api.listNoteVersions.mockResolvedValue([
      { ...version, id: 'v2', origin: 'remote' },
      version
    ]);
    render(NoteHistorySection, { noteId: 'n1', noteKind: 'markdown' });

    expect(await screen.findByText(/· From sync$/)).toBeTruthy();
    expect(screen.getByText(/· This device$/)).toBeTruthy();
  });
});
