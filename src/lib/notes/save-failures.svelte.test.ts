import { tick } from 'svelte';
import { beforeEach, expect, it, vi } from 'vitest';
import { confirmQueue } from '$lib/components/confirm-dialog.svelte';
import { createSaveScheduler } from '$lib/editor/save-scheduler';
import { flushPendingEditorSaves } from '$lib/editor/suspend-flush';
import {
  dismissNotification,
  notificationState,
  shownNotifications
} from '$lib/notifications/store.svelte';
import { deletedNotesAnswered } from '$lib/stores/deleted-notes.svelte';
import { tree } from '$lib/stores/tree.svelte';
import { pullProgress } from '$lib/sync/pull-progress.svelte';
import { saveFailures } from '$lib/stores/note-status.svelte';
import { forgetReplacedNote, rememberReplacedNote } from './replaced-ids';
import {
  explainSaveFailure,
  reportClosedUnsaved,
  unsavedNotes
} from './save-failures.svelte';

const { deleted } = vi.hoisted(() => ({ deleted: new Set<string>() }));
vi.mock('$lib/api', async (original) => ({
  ...(await original<typeof import('$lib/api')>()),
  deletedNotesAmong: async (ids: string[]) =>
    ids.filter((id) => deleted.has(id))
}));

const GONE = { code: 'notFound', message: 'not found: note' };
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
  deleted.clear();
  pullProgress.running(false);
  pullProgress.running(true);
  tree.ready = true;
  tree.notesById = {
    note_1: { id: 'note_1', title: 'Trip' },
    note_2: { id: 'note_2', title: 'Gone soon' }
  } as unknown as typeof tree.notesById;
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

it('names the notes that hold unsaved changes, open or closed', async () => {
  persist.mockRejectedValue(FULL);
  const [open, closed] = [editor(), editor('note_2')];
  await expect(open.saveNow()).rejects.toBe(FULL);
  closed.schedule();
  await closed.destroy();
  await vi.waitFor(() => expect(shownNotifications()).toHaveLength(1));
  expect(unsavedNotes().sort()).toEqual(['note_1', 'note_2']);

  persist.mockResolvedValue(undefined);
  await open.saveNow();
  await flushPendingEditorSaves();
  expect(unsavedNotes()).toEqual([]);
  await open.destroy();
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
});

it('takes its notice back once the note is deleted for good', async () => {
  const scheduler = editor('note_2');
  persist.mockRejectedValue(FULL);
  scheduler.schedule();
  await scheduler.destroy();
  await vi.waitFor(() => expect(notificationState.items).toHaveLength(1));
  const retry = notificationState.items[0].onOpen!;
  persist.mockClear();
  // While a sync runs, too.
  deleted.add('note_2');
  tree.notesById = {};
  await vi.waitFor(() => expect(notificationState.items).toEqual([]));
  await retry();
  await flushPendingEditorSaves();
  expect(persist).not.toHaveBeenCalled();
});

it('keeps its notice while a sync puts a copy in the place of the note', async () => {
  await reportClosedUnsaved('note_2', FULL, () => persist());
  // A long pull reloads the tree before the sync ends and names the copy.
  tree.notesById = {};
  await tick();
  await deletedNotesAnswered();
  await tick();
  expect(notificationState.items).toHaveLength(1);
  rememberReplacedNote('note_2', 'copy');
  tree.notesById = { ...tree.notesById };
  await tick();
  tree.notesById = { copy: { id: 'copy', title: 'Copy' } as never };
  await tick();
  expect(notificationState.items).toHaveLength(1);
  await notificationState.items[0].onOpen?.();
  expect(persist).toHaveBeenCalledOnce();
  expect(notificationState.items).toEqual([]);
  forgetReplacedNote('note_2');
});

it('takes its notice back once the copy is deleted for good', async () => {
  rememberReplacedNote('note_2', 'copy');
  tree.notesById = { copy: { id: 'copy', title: 'Copy' } as never };
  await reportClosedUnsaved('note_2', FULL, () => persist());
  deleted.add('copy');
  tree.notesById = {};
  await vi.waitFor(() => expect(notificationState.items).toEqual([]));
  forgetReplacedNote('note_2');
});

it('keeps an edit of an open note until the sync names the copy', async () => {
  const scheduler = editor('note_2');
  scheduler.schedule();
  tree.notesById = {};
  persist.mockRejectedValueOnce(GONE);
  await expect(scheduler.flush()).rejects.toBe(GONE);
  await deletedNotesAnswered();
  await expect(
    scheduler.flush().then(() => persist.mock.calls.length)
  ).resolves.toBe(2);
  await scheduler.destroy();
});

it('gives up a note that a sync took away without a copy', async () => {
  await reportClosedUnsaved('note_2', FULL, () => persist());
  tree.notesById = {};
  await tick();
  pullProgress.completed(true);
  await tick();
  expect(notificationState.items).toHaveLength(1);
  pullProgress.running(false);
  await vi.waitFor(() => expect(notificationState.items).toEqual([]));
});

it('can be discarded in a window that hears of no sync', async () => {
  pullProgress.running(false);
  await reportClosedUnsaved('note_2', FULL, () => persist());
  tree.notesById = {};
  await tick();
  await deletedNotesAnswered();
  await tick();
  dismissNotification(notificationState.items[0].id);
  answer(true);
  await vi.waitFor(() => expect(notificationState.items).toEqual([]));
});

it('says nothing of a note that closed because it was deleted', async () => {
  const scheduler = editor('gone');
  deleted.add('gone');
  persist.mockRejectedValue(GONE);
  scheduler.schedule();
  await scheduler.destroy();
  await vi.dynamicImportSettled();
  expect(notificationState.items).toEqual([]);
});
