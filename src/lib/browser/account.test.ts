import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const invokeRemote = vi.fn();
vi.mock('./vault', () => ({ invokeRemote }));
vi.mock('./server', () => ({
  hostingServer: async () => ({ url: 'http://localhost/', signup: 'open' }),
  pageMayBeHosted: () => true
}));
vi.mock('$lib/api/events', () => ({ emit: vi.fn(async () => {}) }));
vi.mock('$lib/editor/suspend-flush', () => ({
  flushPendingEditorSaves: async () => {}
}));

const { browserAccount, setBrowserSyncSchedule } = await import('./account');
const { resetVaultAccessForTests } =
  await import('$lib/storage/vault-access.svelte');

const completed = {
  outcome: 'completed',
  event: { report: {}, notes_pulled_ids: [], assets_pulled_ids: [] }
};

describe('the browser sync schedule', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    invokeRemote.mockReset();
  });
  afterEach(() => {
    setBrowserSyncSchedule({ enabled: false, intervalSecs: 0 });
    vi.useRealTimers();
  });

  it('syncs at once, then once per interval', async () => {
    invokeRemote.mockResolvedValue(completed);
    setBrowserSyncSchedule({ enabled: true, intervalSecs: 60 });
    await vi.advanceTimersByTimeAsync(0);
    expect(invokeRemote).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(invokeRemote).toHaveBeenCalledTimes(2);
  });

  it('keeps one loop when it is changed while a sync runs', async () => {
    let finish = () => {};
    invokeRemote.mockImplementationOnce(
      () => new Promise((resolve) => (finish = () => resolve(completed)))
    );
    invokeRemote.mockResolvedValue(completed);
    setBrowserSyncSchedule({ enabled: true, intervalSecs: 60 });
    await vi.advanceTimersByTimeAsync(0);
    setBrowserSyncSchedule({ enabled: true, intervalSecs: 30 });
    await vi.advanceTimersByTimeAsync(0);
    expect(invokeRemote).toHaveBeenCalledTimes(2);
    // The sync from before the change ends. Its loop does not go on.
    finish();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(invokeRemote).toHaveBeenCalledTimes(3);
  });
});

it('asks again before purging trash that another account brings', async () => {
  const agreed = 'notes-app:trash-notice:v1:vault:default';
  resetVaultAccessForTests('ready');
  invokeRemote.mockResolvedValue({ remembered: true, session: {} });
  const username = 'ann';
  for (const signIn of [
    () => browserAccount.login({ username, password: 'p' }),
    () =>
      browserAccount.recover({ username, recoveryKey: 'k', newPassword: 'p' })
  ]) {
    localStorage.setItem(agreed, '1');
    await signIn();
    expect(localStorage.getItem(agreed)).toBeNull();
  }
});
