import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, onTestFinished, vi } from 'vitest';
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

const confirm = vi.hoisted(() => vi.fn(async () => true));
vi.mock('$lib/components/confirm-dialog.svelte', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  confirm
}));

import NoteHistorySection from './NoteHistorySection.svelte';
import { toasts } from './toast.svelte';
import {
  bumpNoteHistory,
  clearRestoreUndo,
  noteRestoreUndo,
  registerNoteHistory,
  setRestoreUndo
} from '$lib/stores/note-history-bridge.svelte';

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

  it('opens the version clicked last, whichever loads first', async () => {
    const loads = new Map<string, (version: { body: string }) => void>();
    api.listNoteVersions.mockResolvedValue([
      version,
      { ...version, id: 'v2', action: 'created' }
    ]);
    api.loadNoteVersion.mockImplementation(
      (id: string) => new Promise((resolve) => loads.set(id, resolve))
    );
    api.loadNote.mockResolvedValue({ body: 'now' });
    render(NoteHistorySection, { noteId: 'n6', noteKind: 'markdown' });

    await fireEvent.click(
      await screen.findByRole('button', { name: /Edited/ })
    );
    await fireEvent.click(screen.getByRole('button', { name: /Note created/ }));
    loads.get('v2')!({ body: 'clicked last' });
    await screen.findByText('clicked last');
    loads.get('v1')!({ body: 'clicked first' });
    await new Promise((resolve) => setTimeout(resolve));

    expect(screen.queryByText('clicked last')).toBeTruthy();
    expect(screen.queryByText('clicked first')).toBeNull();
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

  /** Open note `id`, restore its version `old`, then let a sync add to it. */
  async function restoreThenSync(id: string) {
    const note = { text: 'mine', kept: [] as string[] };
    api.captureNoteVersion.mockImplementation(
      async (_id: string, _kind: string, action: string, body: string) => {
        if (action === 'edited') note.kept.push(body);
        return null;
      }
    );
    const unregister = registerNoteHistory(id, {
      restoreSnapshot: (body) => void (note.text = body),
      currentSnapshot: () => note.text,
      snapshotNow: async () => {}
    });
    onTestFinished(unregister);
    api.listNoteVersions.mockResolvedValue([version]);
    api.loadNoteVersion.mockResolvedValue({ body: 'old' });
    render(NoteHistorySection, { noteId: id, noteKind: 'markdown' });
    await fireEvent.click(
      await screen.findByRole('button', { name: /Edited/ })
    );
    await fireEvent.click(
      await screen.findByRole('button', { name: 'Restore this version' })
    );
    const undo = await screen.findByRole('button', { name: 'Undo' });
    note.text = 'old, and what a sync brought';
    return { note, undo };
  }

  it('keeps what came after a restore when the restore is undone', async () => {
    const { note, undo } = await restoreThenSync('n2');

    await fireEvent.click(undo);

    await vi.waitFor(() => expect(note.text).toBe('mine'));
    expect(note.kept).toEqual(['mine', 'old, and what a sync brought']);
  });

  it('keeps what arrives while the version before the Undo is stored', async () => {
    const { note, undo } = await restoreThenSync('n5');
    api.captureNoteVersion.mockImplementation(
      async (_id: string, _kind: string, action: string, body: string) => {
        if (action !== 'edited') return null;
        note.kept.push(body);
        if (body === note.text && !note.text.endsWith('more')) {
          note.text += ' and more';
        }
        return null;
      }
    );

    await fireEvent.click(undo);

    await vi.waitFor(() => expect(note.text).toBe('mine'));
    await vi.waitFor(() =>
      expect(note.kept).toEqual([
        'mine',
        'old, and what a sync brought',
        'old, and what a sync brought and more'
      ])
    );
  });

  it('offers an Undo for what arrived last when that cannot be kept', async () => {
    const { note, undo } = await restoreThenSync('n6');
    // The version before the Undo is stored, and nothing after it.
    api.captureNoteVersion.mockRejectedValue(new Error('disk full'));
    api.captureNoteVersion.mockImplementationOnce(async () => {
      note.text += ' and more';
      return null;
    });
    onTestFinished(() => void toasts.items.splice(0));

    await fireEvent.click(undo);

    await vi.waitFor(() => expect(note.text).toBe('mine'));
    await vi.waitFor(() =>
      expect(toasts.items.map((t) => t.variant)).toEqual(['error'])
    );
    api.captureNoteVersion.mockResolvedValue(null);
    await vi.waitFor(() =>
      expect((undo as HTMLButtonElement).disabled).toBe(false)
    );

    await fireEvent.click(await screen.findByRole('button', { name: 'Undo' }));

    await vi.waitFor(() =>
      expect(note.text).toBe('old, and what a sync brought and more')
    );
  });

  it('does not undo a restore when what came after it cannot be kept', async () => {
    const { note, undo } = await restoreThenSync('n3');
    api.captureNoteVersion.mockRejectedValue(new Error('disk full'));

    await fireEvent.click(undo);

    await vi.waitFor(() =>
      expect(toasts.items.map((t) => t.variant)).toEqual(['error'])
    );
    expect(note.text).toBe('old, and what a sync brought');
    expect(screen.getByRole('button', { name: 'Undo' })).toBeTruthy();
  });

  it('compares anew instead of restoring over text it has not shown', async () => {
    let text = 'one\ntwo';
    api.captureNoteVersion.mockResolvedValue(null);
    onTestFinished(
      registerNoteHistory('n4', {
        restoreSnapshot: (body) => void (text = body),
        currentSnapshot: () => text,
        snapshotNow: async () => {}
      })
    );
    api.listNoteVersions.mockResolvedValue([version]);
    api.loadNoteVersion.mockResolvedValue({ body: 'one' });
    render(NoteHistorySection, { noteId: 'n4', noteKind: 'markdown' });
    await fireEvent.click(
      await screen.findByRole('button', { name: /Edited/ })
    );
    const restore = await screen.findByRole('button', {
      name: 'Restore this version'
    });
    text = 'one\ntwo\nfrom a sync';

    await fireEvent.click(restore);

    expect(await screen.findByText('−2 removed')).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole('status'));
    expect(text).toBe('one\ntwo\nfrom a sync');

    // The next one arrives while the version before the restore is stored.
    api.captureNoteVersion.mockImplementationOnce(async () => {
      text += '\nand another';
      return null;
    });
    await fireEvent.click(restore);

    expect(await screen.findByText('−3 removed')).toBeTruthy();
    expect(text).toBe('one\ntwo\nfrom a sync\nand another');

    await vi.waitFor(() =>
      expect((restore as HTMLButtonElement).disabled).toBe(false)
    );
    await fireEvent.click(restore);

    await vi.waitFor(() => expect(text).toBe('one'));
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

  const failure = { code: 'database', message: 'disk I/O error' };
  const lastError = () =>
    toasts.items.filter((toast) => toast.variant === 'error').at(-1)?.message;

  it('says when the versions could not be loaded, and loads them again', async () => {
    api.listNoteVersions.mockRejectedValueOnce(failure);
    render(NoteHistorySection, { noteId: 'n1', noteKind: 'markdown' });

    expect((await screen.findByRole('alert')).textContent).toContain(
      'disk I/O error'
    );
    expect(screen.queryByText(/No earlier versions yet/)).toBeNull();

    api.listNoteVersions.mockResolvedValue([version]);
    await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('button', { name: /Edited/ })).toBeTruthy();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it("keeps the versions on screen when a reload fails, but not another note's", async () => {
    api.listNoteVersions.mockResolvedValueOnce([version]);
    const { rerender } = render(NoteHistorySection, {
      noteId: 'n1',
      noteKind: 'markdown'
    });
    await screen.findByRole('button', { name: /Edited/ });

    api.listNoteVersions.mockRejectedValue(failure);
    bumpNoteHistory('n1');
    await screen.findByRole('alert');
    expect(screen.getByRole('button', { name: /Edited/ })).toBeTruthy();

    await rerender({ noteId: 'n2', noteKind: 'markdown' });
    await vi.waitFor(() =>
      expect(screen.queryByRole('button', { name: /Edited/ })).toBeNull()
    );
    expect(await screen.findByRole('alert')).toBeTruthy();
  });

  it('says when a version cannot be opened or restored', async () => {
    const unregister = registerNoteHistory('n1', {
      restoreSnapshot: () => {
        throw new Error('the editor is gone');
      },
      currentSnapshot: () => 'now',
      snapshotNow: async () => {}
    });
    onTestFinished(unregister);
    api.captureNoteVersion.mockResolvedValue(null);
    api.listNoteVersions.mockReset().mockResolvedValue([version]);
    api.loadNoteVersion.mockReset().mockRejectedValueOnce(failure);
    render(NoteHistorySection, { noteId: 'n1', noteKind: 'markdown' });
    const row = await screen.findByRole('button', { name: /Edited/ });
    await fireEvent.click(row);
    await vi.waitFor(() =>
      expect(lastError()).toBe("Couldn't open this version: disk I/O error")
    );

    api.loadNoteVersion.mockResolvedValue({ body: 'old' });
    await fireEvent.click(row);
    await fireEvent.click(
      await screen.findByRole('button', { name: 'Restore this version' })
    );
    await vi.waitFor(() =>
      expect(lastError()).toBe(
        "Couldn't restore this version: the editor is gone"
      )
    );
  });

  it('keeps a restore with its note when another one is opened meanwhile', async () => {
    const { rerender } = render(NoteHistorySection, {
      noteId: 'n7',
      noteKind: 'markdown'
    });
    onTestFinished(
      registerNoteHistory('n7', {
        restoreSnapshot: () => {},
        currentSnapshot: () => 'now',
        snapshotNow: async () => {}
      })
    );
    api.listNoteVersions.mockReset().mockResolvedValue([version]);
    api.loadNoteVersion.mockReset().mockResolvedValue({ body: 'old' });
    let keep = (_: null) => {};
    api.captureNoteVersion
      .mockReset()
      .mockReturnValueOnce(new Promise((resolve) => (keep = resolve)))
      .mockResolvedValue(null);
    bumpNoteHistory('n7');
    await fireEvent.click(
      await screen.findByRole('button', { name: /Edited/ })
    );
    await fireEvent.click(
      await screen.findByRole('button', { name: 'Restore this version' })
    );
    await vi.waitFor(() => expect(api.captureNoteVersion).toHaveBeenCalled());

    await rerender({ noteId: 'n8', noteKind: 'markdown' });
    keep(null);

    await vi.waitFor(() =>
      expect(api.captureNoteVersion).toHaveBeenCalledTimes(2)
    );
    expect(api.captureNoteVersion.mock.calls.map(([id]) => id)).toEqual([
      'n7',
      'n7'
    ]);
    expect(noteRestoreUndo('n8')).toBeNull();
  });

  it('restores nothing into a note opened while it asks', async () => {
    const restored: string[] = [];
    for (const id of ['n9', 'n10'])
      onTestFinished(
        registerNoteHistory(id, {
          restoreSnapshot: () => void restored.push(id),
          currentSnapshot: () => 'now',
          snapshotNow: async () => {}
        })
      );
    const drawn = { ...version, note_kind: 'ink' as const };
    api.listNoteVersions.mockReset().mockResolvedValue([drawn]);
    api.loadNoteVersion.mockReset().mockResolvedValue({ body: 'old' });
    api.captureNoteVersion.mockReset().mockResolvedValue(null);
    const { rerender } = render(NoteHistorySection, {
      noteId: 'n9',
      noteKind: 'ink'
    });
    await fireEvent.click(
      await screen.findByRole('button', { name: /Edited/ })
    );
    let answer = (_: boolean) => {};
    const asked = new Promise<boolean>((resolve) => (answer = resolve));
    confirm.mockReturnValueOnce(asked);
    await fireEvent.click(
      await screen.findByRole('button', { name: 'Restore this version' })
    );
    await rerender({ noteId: 'n10', noteKind: 'ink' });
    answer(true);
    await asked;
    await new Promise((resolve) => setTimeout(resolve));

    expect(restored).toEqual([]);
    expect(api.captureNoteVersion).not.toHaveBeenCalled();
  });

  it('restores nothing once the note closed while it asks about the others in it', async () => {
    const restored: string[] = [];
    const close = registerNoteHistory('n11', {
      restoreSnapshot: () => void restored.push('n11'),
      currentSnapshot: () => 'now',
      snapshotNow: async () => {},
      peerCount: () => 1
    });
    const drawn = { ...version, note_kind: 'ink' as const };
    api.listNoteVersions.mockReset().mockResolvedValue([drawn]);
    api.loadNoteVersion.mockReset().mockResolvedValue({ body: 'old' });
    api.captureNoteVersion.mockReset().mockResolvedValue(null);
    render(NoteHistorySection, { noteId: 'n11', noteKind: 'ink' });
    await fireEvent.click(
      await screen.findByRole('button', { name: /Edited/ })
    );
    confirm.mockResolvedValueOnce(true).mockImplementationOnce(async () => {
      close();
      return true;
    });
    confirm.mockClear();
    await fireEvent.click(
      await screen.findByRole('button', { name: 'Restore this version' })
    );
    await vi.waitFor(() => expect(confirm).toHaveBeenCalledTimes(2));
    await new Promise((resolve) => setTimeout(resolve));

    expect(restored).toEqual([]);
    expect(api.captureNoteVersion).not.toHaveBeenCalled();
    expect(noteRestoreUndo('n11')).toBeNull();
  });

  it.each(['restore', 'undo'])(
    'changes nothing when the note closes while the version before the %s is stored',
    async (step) => {
      let drawing = 'now';
      const close = registerNoteHistory('n12', {
        restoreSnapshot: (body) => void (drawing = body),
        currentSnapshot: () => drawing,
        snapshotNow: async () => {}
      });
      onTestFinished(() => (close(), clearRestoreUndo('n12')));
      const drawn = { ...version, note_kind: 'ink' as const };
      api.listNoteVersions.mockReset().mockResolvedValue([drawn]);
      api.loadNoteVersion.mockReset().mockResolvedValue({ body: 'old' });
      api.captureNoteVersion.mockReset().mockImplementation(async () => {
        close();
        drawing = '';
        return null;
      });
      if (step === 'undo')
        setRestoreUndo('n12', { body: 'before', checkpointId: null });
      render(NoteHistorySection, { noteId: 'n12', noteKind: 'ink' });
      if (step === 'undo') {
        await fireEvent.click(
          await screen.findByRole('button', { name: 'Undo' })
        );
      } else {
        await fireEvent.click(
          await screen.findByRole('button', { name: /Edited/ })
        );
        await fireEvent.click(
          await screen.findByRole('button', { name: 'Restore this version' })
        );
      }
      await vi.waitFor(() => expect(api.captureNoteVersion).toHaveBeenCalled());
      await new Promise((resolve) => setTimeout(resolve));

      expect(drawing).toBe('');
      expect(api.captureNoteVersion).toHaveBeenCalledTimes(1);
      expect(noteRestoreUndo('n12')?.body).toBe(
        step === 'undo' ? 'before' : undefined
      );
    }
  );

  it("opens no version of the note before while this one's list loads", async () => {
    api.listNoteVersions.mockReset().mockResolvedValueOnce([version]);
    api.loadNoteVersion.mockReset().mockResolvedValue({ body: 'old' });
    const { rerender } = render(NoteHistorySection, {
      noteId: 'n1',
      noteKind: 'markdown'
    });
    const row = await screen.findByRole('button', { name: /Edited/ });

    api.listNoteVersions.mockReturnValue(new Promise(() => {}));
    await rerender({ noteId: 'n2', noteKind: 'markdown' });
    await fireEvent.click(row);

    expect(api.loadNoteVersion).not.toHaveBeenCalled();
  });
});
