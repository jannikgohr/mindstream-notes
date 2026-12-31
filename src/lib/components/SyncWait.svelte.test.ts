import { cleanup, render, screen } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const h = vi.hoisted(() => ({ runSync: vi.fn() }));
vi.mock('./confirm-dialog.svelte', () => ({
  confirm: async () => true,
  showBusy: () => () => {}
}));
vi.mock('$lib/sync/runner', () => ({ runSync: h.runSync }));
vi.mock('$lib/stores/tree.svelte', async (original) => ({
  ...(await original<object>()),
  leaveSharedCollection: async () => []
}));

import { pullProgress } from '$lib/sync/pull-progress.svelte';
import { leaveShared } from './file-tree-actions';
import SyncWait from './SyncWait.svelte';
import ToastHost from './ToastHost.svelte';

const waits = () =>
  screen.queryByText('Waiting for the current sync to finish.') !== null;

/** Past the time a wait has to last before it is shown, or a sign stays. */
function later() {
  flushSync();
  vi.advanceTimersByTime(1_000);
  flushSync();
}
function sync(running: boolean) {
  pullProgress.running(running);
  later();
}

beforeEach(() => void vi.useFakeTimers());
afterEach(() => {
  cleanup();
  pullProgress.running(false);
  vi.useRealTimers();
});

it('is shown until the sync that ran before ends', async () => {
  sync(true);
  const { rerender } = render(SyncWait, { pending: false });
  later();
  expect(waits()).toBe(false);

  await rerender({ pending: true });
  later();
  expect(waits()).toBe(true);

  sync(false);
  expect(waits()).toBe(false);
  // This one waits for what is pending, not the other way round.
  sync(true);
  expect(waits()).toBe(false);
});

it('is not shown for a sync that starts later', () => {
  render(SyncWait, { pending: true });
  sync(true);
  expect(waits()).toBe(false);
});

it('is part of the toast while a shared folder is left', async () => {
  let sent = () => {};
  h.runSync.mockReturnValue(new Promise<void>((resolve) => (sent = resolve)));
  render(ToastHost);
  sync(true);
  const leaving = leaveShared('f1');
  await vi.waitFor(() => expect(h.runSync).toHaveBeenCalled());
  later();
  expect(screen.queryByText(/Sending your changes…/)).not.toBeNull();
  expect(waits()).toBe(true);

  sync(false);
  expect(screen.queryByText(/Sending your changes…/)).not.toBeNull();
  expect(waits()).toBe(false);
  sent();
  await leaving;
});
