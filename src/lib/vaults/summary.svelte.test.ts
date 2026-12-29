import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { flushSync } from 'svelte';

const { tree, authSession, saveVaultSummary } = vi.hoisted(() => ({
  tree: {
    ready: true,
    error: null as string | null,
    notesById: { a: {}, b: {}, trashed: {} } as Record<string, object>,
    isLive: (id: string) => id !== 'trashed'
  },
  authSession: {
    initialised: true,
    current: null as { username: string; server_url: string } | null
  },
  saveVaultSummary: vi.fn(() => Promise.resolve())
}));

vi.mock('$lib/stores/tree.svelte', () => ({ tree }));
vi.mock('$lib/api/auth.svelte', () => ({ authSession }));
vi.mock('$lib/api/vault-summary', () => ({ saveVaultSummary }));
vi.mock('$lib/api/core', () => ({ isTauri: () => true }));

import { keepVaultSummary } from './summary.svelte';

beforeEach(() => {
  vi.useFakeTimers();
  saveVaultSummary.mockClear();
});
afterEach(() => vi.useRealTimers());

it('counts notes out of the trash and names the account', async () => {
  authSession.current = {
    username: 'ann',
    server_url: 'https://sync.example.com/'
  };
  const stop = keepVaultSummary();
  flushSync();
  await vi.runAllTimersAsync();
  stop();
  expect(saveVaultSummary).toHaveBeenCalledWith({
    notes: 2,
    sync: { server_url: 'https://sync.example.com/', username: 'ann' }
  });
});

it('writes nothing until the tree has loaded', async () => {
  tree.ready = false;
  const stop = keepVaultSummary();
  flushSync();
  await vi.runAllTimersAsync();
  stop();
  tree.ready = true;
  expect(saveVaultSummary).not.toHaveBeenCalled();
});
