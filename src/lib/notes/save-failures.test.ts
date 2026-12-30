import { beforeEach, expect, it, vi } from 'vitest';
import { confirmQueue } from '$lib/components/confirm-dialog.svelte';
import { createSaveScheduler } from '$lib/editor/save-scheduler';
import { flushPendingEditorSaves } from '$lib/editor/suspend-flush';
import {
  dismissNotification,
  notificationState,
  shownNotifications
} from '$lib/notifications/store.svelte';
import { tree } from '$lib/stores/tree.svelte';
import { saveFailures } from '$lib/stores/note-status.svelte';
import { explainSaveFailure, reportClosedUnsaved } from './save-failures';

vi.mock('$lib/stores/tree.svelte', () => ({
  tree: {
    notesById: { note_1: { title: 'Trip' }, note_2: { title: 'Gone soon' } }
  }
}));

const FULL = {
  code: 'database',
  message: 'database error: database or disk is full'
};
const persist = vi.fn();
const answer = (again: boolean) => confirmQueue.items.shift()!.resolve(again);

function editor(noteId = 'note_1') {
  return createSaveScheduler({
    noteId: () => noteId,
    canSave: () => true,
    capture: () => () => persist()
  });
}

beforeEach(() => {
  persist.mockReset().mockResolvedValue(undefined);
  notificationState.items = [];
  confirmQueue.items = [];
});

it('says why a save failed and tries again until it is made', async () => {
  const scheduler = editor();
  persist.mockRejectedValueOnce(FULL);
  await expect(scheduler.saveNow()).rejects.toBe(FULL);

  persist.mockRejectedValueOnce({ code: 'unknown', message: 'odd' });
  const explained = explainSaveFailure('note_1');
  expect(confirmQueue.items[0].title).toBe("This note isn't saved");
  expect(confirmQueue.items[0].message).toContain('no room left');
  answer(true);
  await vi.waitFor(() => expect(confirmQueue.items).toHaveLength(1));
  expect(confirmQueue.items[0].title).toBe("This note still isn't saved");
  expect(confirmQueue.items[0].message).toContain('Something went wrong');
  answer(true);
  await explained;
  expect(persist).toHaveBeenCalledTimes(3);
  expect(saveFailures).toEqual({});
  await scheduler.destroy();
});

it('keeps what a note held when it closed before it was saved', async () => {
  const scheduler = editor();
  persist.mockRejectedValue(FULL);
  scheduler.schedule();
  await scheduler.destroy();
  await vi.waitFor(() => expect(notificationState.items).toHaveLength(1));
  const [notice] = notificationState.items;
  expect(notice.data).toMatchObject({
    title: '“Trip” closed before it was saved'
  });

  await notice.onOpen?.();
  expect(notificationState.items).toHaveLength(1);
  // Closing the window or signing in would lose it, so they wait for it.
  await expect(flushPendingEditorSaves()).rejects.toBe(FULL);
  persist.mockResolvedValue(undefined);
  await flushPendingEditorSaves();
  expect(notificationState.items).toEqual([]);
});

it('gives up unsaved changes only when told to', async () => {
  const scheduler = editor();
  persist.mockRejectedValue(FULL);
  scheduler.schedule();
  await scheduler.destroy();
  await vi.waitFor(() => expect(notificationState.items).toHaveLength(1));
  const [notice] = notificationState.items;

  dismissNotification(notice.id);
  answer(false);
  await Promise.resolve();
  expect(shownNotifications()).toHaveLength(1);

  dismissNotification(notice.id);
  answer(true);
  await vi.waitFor(() => expect(notificationState.items).toEqual([]));
  await flushPendingEditorSaves();
});

it('stays away once discarded, even if a try still running then fails', async () => {
  let fail = () => {};
  const save = () =>
    new Promise<void>((_, reject) => {
      fail = () => {
        void reportClosedUnsaved('note_1', FULL, save);
        reject(FULL);
      };
    });
  await reportClosedUnsaved('note_1', FULL, save);
  const [notice] = notificationState.items;
  const trying = notice.onOpen?.();
  dismissNotification(notice.id);
  answer(true);
  await vi.waitFor(() => expect(notificationState.items).toEqual([]));
  fail();
  await trying;
  await vi.dynamicImportSettled();
  expect(notificationState.items).toEqual([]);
});

it('shows one notice for a save that reports its own failed retry', async () => {
  const save = async () => {
    void reportClosedUnsaved('note_1', FULL, save);
    throw FULL;
  };
  await reportClosedUnsaved('note_1', FULL, save);
  await notificationState.items[0].onOpen?.();
  await vi.dynamicImportSettled();
  expect(notificationState.items).toHaveLength(1);
  dismissNotification(notificationState.items[0].id);
  answer(true);
  await vi.waitFor(() => expect(notificationState.items).toEqual([]));
});

it('names the note as it is called now', async () => {
  persist.mockRejectedValue(FULL);
  await reportClosedUnsaved('note_1', FULL, () => persist());
  tree.notesById.note_1.title = 'Paris';
  await notificationState.items[0].onOpen?.();
  expect(notificationState.items[0].data).toMatchObject({
    title: '“Paris” closed before it was saved'
  });
  dismissNotification(notificationState.items[0].id);
  expect(confirmQueue.items[0].message).toContain('“Paris”');
  answer(true);
  await vi.waitFor(() => expect(notificationState.items).toEqual([]));
  tree.notesById.note_1.title = 'Trip';
});

it('gives up a note that was deleted since', async () => {
  const scheduler = editor('note_2');
  persist.mockRejectedValue(FULL);
  scheduler.schedule();
  await scheduler.destroy();
  await vi.waitFor(() => expect(notificationState.items).toHaveLength(1));
  delete tree.notesById.note_2;
  persist.mockClear();
  await notificationState.items[0].onOpen?.();
  expect(persist).not.toHaveBeenCalled();
  expect(notificationState.items).toEqual([]);
});

it('says nothing of a note that closed because it was deleted', async () => {
  const scheduler = editor('gone');
  persist.mockRejectedValue({ code: 'notFound', message: 'not found: gone' });
  scheduler.schedule();
  await scheduler.destroy();
  await vi.dynamicImportSettled();
  expect(notificationState.items).toEqual([]);
});
