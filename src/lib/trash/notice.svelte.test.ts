import { beforeEach, expect, it, vi } from 'vitest';
import { resetVaultAccessForTests } from '$lib/storage/vault-access.svelte';
import { agreeToPurge, mayPurgeTrash, trashNotice } from './notice.svelte';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('$lib/browser/vault', () => ({ invokeBrowser: invoke }));
vi.mock('$lib/browser/commands', async (original) => ({
  ...(await original<typeof import('$lib/browser/commands')>()),
  browserStorageEnabled: () => true
}));

beforeEach(() => {
  localStorage.clear();
  resetVaultAccessForTests('ready');
  trashNotice.days = null;
  invoke.mockReset().mockResolvedValue({ notes: 1, folders: 0 });
});

it('purges only once the user has agreed, whatever it found before', async () => {
  const old = (notes: number) =>
    invoke.mockResolvedValueOnce({ notes, folders: 0 });
  old(0);
  expect(await mayPurgeTrash(30)).toBe(false);
  expect(trashNotice.days).toBeNull();
  // Sync brought in old trash.
  old(1);
  expect(await mayPurgeTrash(30)).toBe(false);
  expect(trashNotice.days).toBe(30);
  // The user tries other settings.
  old(0);
  expect(await mayPurgeTrash(90)).toBe(false);
  expect(trashNotice.days).toBeNull();
  old(1);
  expect(await mayPurgeTrash(30)).toBe(false);
  expect(trashNotice.days).toBe(30);
  expect(await mayPurgeTrash(0)).toBe(false);
  expect(trashNotice.days).toBeNull();

  agreeToPurge();
  expect(await mayPurgeTrash(30)).toBe(true);
});

it('ignores a count that the setting or the user has overtaken', async () => {
  let answer = (_: { notes: number; folders: number }) => {};
  const slow = () =>
    invoke.mockReturnValueOnce(new Promise((resolve) => (answer = resolve)));

  // Nothing is older than 90 days, but something is older than 7.
  slow();
  const before = mayPurgeTrash(90);
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledOnce());
  await mayPurgeTrash(7);
  answer({ notes: 0, folders: 0 });
  await before;
  expect(trashNotice.days).toBe(7);
  expect(await mayPurgeTrash(7)).toBe(false);

  slow();
  const hourly = mayPurgeTrash(7);
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(4));
  agreeToPurge();
  answer({ notes: 1, folders: 0 });
  expect(await hourly).toBe(false);
  expect(trashNotice.days).toBeNull();
});
