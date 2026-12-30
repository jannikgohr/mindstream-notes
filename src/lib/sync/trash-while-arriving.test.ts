import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { purgeMany } from '$lib/api/tree-batch';
import { alert } from '$lib/components/confirm-dialog.svelte';
import { purgeItems } from '$lib/components/file-tree-actions';
import { DATA_ACTIONS } from '$lib/settings/actions/data';
import { emptyTrash } from '$lib/api/data';
import { pullProgress } from './pull-progress.svelte';

vi.mock('$lib/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api')>()),
  trashCounts: vi.fn(async () => ({ notes: 30, folders: 1 }))
}));
vi.mock('$lib/api/data', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api/data')>()),
  emptyTrash: vi.fn(async () => ({ notes: 0, folders: 0 }))
}));
vi.mock('$lib/api/tree-batch', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/api/tree-batch')>()),
  purgeMany: vi.fn(async () => ({
    notes: 0,
    folders: 0,
    changed: { collections: [], notes: [] },
    removed: { collections: [], notes: [] }
  }))
}));
vi.mock('$lib/components/confirm-dialog.svelte', () => ({
  alert: vi.fn(),
  confirm: vi.fn(async () => true)
}));

const folder = { kind: 'folder', id: 'half here' } as const;
const note = { kind: 'note', id: 'loose' } as const;

beforeEach(() => {
  vi.clearAllMocks();
  pullProgress.running(true);
});
afterEach(() => pullProgress.running(false));

it('deletes a folder for good only once no more notes arrive for it', async () => {
  pullProgress.brought();
  expect(await purgeItems([note, folder])).toBe(false);
  expect(purgeMany).not.toHaveBeenCalled();
  expect(alert).toHaveBeenCalledOnce();

  // Nothing can still arrive for a note.
  expect(await purgeItems([note])).toBe(true);
  expect(purgeMany).toHaveBeenLastCalledWith([note]);

  pullProgress.running(false);
  expect(await purgeItems([folder])).toBe(true);
  expect(purgeMany).toHaveBeenLastCalledWith([folder]);
});

it('refuses in a window that opened in the middle of the sync, too', async () => {
  pullProgress.running(false);
  pullProgress.brought();
  expect(await purgeItems([folder])).toBe(false);
});

it('empties the trash from the settings only once no more notes arrive', async () => {
  pullProgress.brought();
  await DATA_ACTIONS['empty-trash']();
  expect(emptyTrash).not.toHaveBeenCalled();
  expect(alert).toHaveBeenCalledOnce();

  pullProgress.running(false);
  await DATA_ACTIONS['empty-trash']();
  expect(emptyTrash).toHaveBeenCalledOnce();
});

it('does not hold back a delete while a sync only sends or gets no answer', async () => {
  expect(await purgeItems([folder])).toBe(true);
});
