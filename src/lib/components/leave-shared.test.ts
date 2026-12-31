import { beforeEach, expect, it, vi } from 'vitest';

const h = vi.hoisted(() => ({
  flush: vi.fn(),
  runSync: vi.fn(),
  leave: vi.fn(),
  unsaved: vi.fn(() => ['n_unsaved'])
}));
vi.mock('$lib/editor/suspend-flush', async (original) => ({
  ...(await original<object>()),
  flushEditorSavesOnce: h.flush
}));
vi.mock('$lib/sync/runner', () => ({ runSync: h.runSync }));
vi.mock('$lib/notes/save-failures.svelte', () => ({ unsavedNotes: h.unsaved }));
vi.mock('$lib/stores/tree.svelte', async (original) => ({
  ...(await original<object>()),
  leaveSharedCollection: h.leave
}));

import { tree } from '$lib/stores/tree.svelte';
import { confirmQueue } from './confirm-dialog.svelte';
import { leaveShared } from './file-tree-actions';
import { toasts } from './toast.svelte';

/** The question on screen, once nothing but it is. */
async function question() {
  await vi.waitFor(() => {
    expect(confirmQueue.items).toHaveLength(1);
    expect(confirmQueue.items[0].busy).toBeFalsy();
  });
  return confirmQueue.items[0];
}
const answer = async (yes: boolean) => {
  await question();
  confirmQueue.items.shift()!.resolve(yes);
};

beforeEach(() => {
  confirmQueue.items = [];
  toasts.items = [];
  for (const mock of [h.flush, h.runSync, h.leave]) mock.mockReset();
  h.flush.mockResolvedValue(undefined);
  h.runSync.mockResolvedValue(undefined);
  h.leave.mockResolvedValue([]);
  tree.collectionsById = {
    f: { id: 'f', name: 'Team' }
  } as unknown as typeof tree.collectionsById;
});

it('saves and sends first, then leaves without another question', async () => {
  const order: string[] = [];
  h.flush.mockImplementation(async () => void order.push('save'));
  h.runSync.mockImplementation(async () => void order.push('sync'));
  h.leave.mockImplementation(async () => {
    order.push('leave');
    // Nothing can be typed now.
    expect(confirmQueue.items[0].busy).toBe(true);
    return [];
  });
  const left = leaveShared('f');
  // A second click while the first is under way.
  await leaveShared('f');
  await answer(true);
  await left;
  expect(order).toEqual(['save', 'sync', 'save', 'leave']);
  expect(h.leave).toHaveBeenCalledWith('f', ['n_unsaved'], []);
  expect(confirmQueue.items).toEqual([]);
  expect(toasts.items).toEqual([]);
});

it('asks about what could not be sent, and again when there is more', async () => {
  h.flush.mockRejectedValue(new Error('disk full'));
  h.runSync.mockRejectedValue(new Error('too large'));
  h.leave
    .mockResolvedValueOnce(['a'])
    .mockResolvedValueOnce(['a', 'b'])
    .mockResolvedValueOnce([]);
  const left = leaveShared('f');
  await answer(true);
  expect((await question()).message).toContain('1 note in “Team” has');
  await answer(true);
  expect((await question()).message).toContain('2 notes in “Team” have');
  await answer(true);
  await left;
  expect(h.leave.mock.calls.map(([, , discard]) => discard)).toEqual([
    [],
    ['a'],
    ['a', 'b']
  ]);
});

it('does nothing more when the user keeps the changes', async () => {
  h.leave.mockResolvedValue(['a']);
  const left = leaveShared('f');
  await answer(true);
  await answer(false);
  await left;
  expect(h.leave).toHaveBeenCalledTimes(1);
  expect(toasts.items).toEqual([]);
});

it('says that it takes a connection', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  h.leave.mockRejectedValue({
    code: 'refused',
    reason: 'unreachable',
    message: 'connect'
  });
  const left = leaveShared('f');
  await answer(true);
  await left;
  expect(confirmQueue.items).toEqual([]);
  expect(toasts.items.map((toast) => toast.message)).toEqual([
    "Can't reach the server, so you're still in the shared folder. Try again once you're connected."
  ]);
});
