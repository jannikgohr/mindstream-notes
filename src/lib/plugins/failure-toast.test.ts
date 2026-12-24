// @vitest-environment node
import { afterEach, expect, it, vi } from 'vitest';
import type { JobFailure } from '$lib/api/plugin-jobs';
import type { pushToast } from '$lib/components/toast.svelte';

const mocks = vi.hoisted(() => ({
  failures: vi.fn<(pluginId: string) => Promise<JobFailure[]>>(),
  counts: vi.fn(async () => ({ queued: 0, running: 0, failed: 1 })),
  toast: vi.fn<typeof pushToast>(() => 7),
  dismissToast: vi.fn(),
  openSettings: vi.fn()
}));

vi.mock('$lib/api/plugin-jobs', () => ({
  pluginJobsCounts: mocks.counts,
  pluginJobsFailures: mocks.failures
}));
vi.mock('$lib/components/toast.svelte', () => ({
  pushToast: mocks.toast,
  dismissToast: mocks.dismissToast
}));
vi.mock('$lib/settings/store.svelte', () => ({
  openSettings: mocks.openSettings
}));
vi.mock('$lib/settings/i18n.svelte', () => ({
  tUi: (key: string) =>
    key === 'plugins.jobs.failedToast' ? '{plugin}: {error}' : key
}));
vi.mock('./registry.svelte', () => ({
  pluginById: () => ({ manifest: { name: 'Reader' } })
}));

import { armFailureToast, showNewFailure } from './failure-toast';

const failure = (id: number, failedAt: number, error = 'boom') => ({
  id,
  error,
  noteId: null,
  pageId: null,
  failedAt
});

afterEach(() => vi.clearAllMocks());

it('shows the first failure after a setting changed, once', async () => {
  mocks.failures.mockResolvedValue([failure(1, 10)]);
  armFailureToast('p');

  await showNewFailure('p');
  expect(mocks.toast).not.toHaveBeenCalled();

  mocks.failures.mockResolvedValue([
    failure(2, 20, 'server URL changed'),
    failure(1, 10)
  ]);
  await showNewFailure('p');
  mocks.failures.mockResolvedValue([failure(3, 30), failure(2, 20)]);
  await showNewFailure('p');

  expect(mocks.toast).toHaveBeenCalledTimes(1);
  const [message, options] = mocks.toast.mock.calls[0];
  expect(message).toContain('Reader');
  expect(message).toContain('server URL changed');
  options?.action?.run();
  expect(mocks.openSettings).toHaveBeenCalledWith('plugins', 'p');
});

it('counts a retried job that fails again as new', async () => {
  mocks.failures.mockResolvedValue([failure(1, 10)]);
  armFailureToast('p');
  mocks.failures.mockResolvedValue([failure(1, 40)]);
  await showNewFailure('p');
  expect(mocks.toast).toHaveBeenCalledTimes(1);
});

it('stays quiet for a plugin whose settings did not change', async () => {
  mocks.failures.mockResolvedValue([failure(1, 10)]);
  await showNewFailure('other');
  expect(mocks.toast).not.toHaveBeenCalled();
});

it('stays quiet after the save that armed it failed', async () => {
  mocks.failures.mockResolvedValue([failure(1, 10)]);
  const undo = armFailureToast('p');
  undo();
  mocks.failures.mockResolvedValue([failure(2, 20)]);
  await showNewFailure('p');
  expect(mocks.toast).not.toHaveBeenCalled();
});

it('takes its message down when a setting changes again', async () => {
  mocks.failures.mockResolvedValue([]);
  armFailureToast('p');
  mocks.failures.mockResolvedValue([failure(1, 10)]);
  await showNewFailure('p');

  armFailureToast('other');
  expect(mocks.dismissToast).not.toHaveBeenCalled();
  armFailureToast('p');
  expect(mocks.dismissToast.mock.calls).toEqual([[7]]);
});

it('takes its message down once every job went through', async () => {
  mocks.failures.mockResolvedValue([]);
  armFailureToast('p');
  mocks.failures.mockResolvedValue([failure(1, 10)]);
  await showNewFailure('p');

  mocks.failures.mockResolvedValue([]);
  mocks.counts.mockResolvedValue({ queued: 0, running: 1, failed: 0 });
  await showNewFailure('p');
  expect(mocks.dismissToast).not.toHaveBeenCalled();
  mocks.counts.mockResolvedValue({ queued: 0, running: 0, failed: 0 });
  await showNewFailure('p');
  expect(mocks.dismissToast.mock.calls).toEqual([[7]]);
});
