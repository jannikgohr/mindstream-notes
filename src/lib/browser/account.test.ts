import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const invokeRemote = vi.fn();
let vaultChanged = () => {};
vi.mock('./vault', () => ({
  invokeRemote,
  onBrowserVaultChange: (listener: () => void) => (vaultChanged = listener)
}));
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
  event: {
    report: { held_back: 0 },
    notes_pulled_ids: [],
    assets_pulled_ids: []
  }
};

describe('the browser sync schedule', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    invokeRemote.mockReset();
  });
  afterEach(() => {
    setBrowserSyncSchedule({ enabled: false, intervalSecs: 0, live: false });
    vi.useRealTimers();
  });

  it('syncs at once, then once per interval', async () => {
    invokeRemote.mockResolvedValue(completed);
    setBrowserSyncSchedule({ enabled: true, intervalSecs: 60, live: false });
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
    setBrowserSyncSchedule({ enabled: true, intervalSecs: 60, live: false });
    await vi.advanceTimersByTimeAsync(0);
    setBrowserSyncSchedule({ enabled: true, intervalSecs: 30, live: false });
    await vi.advanceTimersByTimeAsync(0);
    expect(invokeRemote).toHaveBeenCalledTimes(2);
    // The sync from before the change ends. Its loop does not go on.
    finish();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(invokeRemote).toHaveBeenCalledTimes(3);
  });

  /** A change every second for `secs` seconds. */
  async function changes(secs: number) {
    for (let i = 0; i < secs; i++) {
      vaultChanged();
      await vi.advanceTimersByTimeAsync(1_000);
    }
  }

  async function idle(live: boolean) {
    setBrowserSyncSchedule({ enabled: true, intervalSecs: 3_600, live });
    await vi.advanceTimersByTimeAsync(0);
    invokeRemote.mockClear();
  }

  it('sends changes within seconds, at most every 10 s, only when live', async () => {
    invokeRemote.mockResolvedValue(completed);
    await idle(true);
    await changes(1);
    expect(invokeRemote).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1_000);
    expect(invokeRemote).toHaveBeenCalledTimes(1);
    await changes(60);
    expect(invokeRemote).toHaveBeenCalledTimes(7);
    // That took the last changes along, so nothing more until the tick.
    await vi.advanceTimersByTimeAsync(600_000);
    expect(invokeRemote).toHaveBeenCalledTimes(7);

    await idle(false);
    await changes(60);
    expect(invokeRemote).not.toHaveBeenCalled();
  });

  it.each([
    ['fails', () => Promise.reject(new Error('offline'))],
    [
      'is held back',
      () =>
        Promise.resolve({
          ...completed,
          event: { ...completed.event, limits: [{}] }
        })
    ],
    [
      'found a newer format',
      () =>
        Promise.resolve({
          ...completed,
          event: { ...completed.event, formats: [{}] }
        })
    ]
  ])('leaves changes to the tick after a sync that %s', async (_, answer) => {
    invokeRemote.mockImplementation(answer);
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    await idle(true);
    await changes(60);
    expect(invokeRemote).not.toHaveBeenCalled();
  });

  it('does not sync again for changes that "Sync now" took along', async () => {
    invokeRemote.mockResolvedValue(completed);
    await idle(true);
    await changes(1);
    await browserAccount.sync();
    await vi.advanceTimersByTimeAsync(600_000);
    expect(invokeRemote).toHaveBeenCalledTimes(1);
    // A failed one leaves them to the tick.
    vaultChanged();
    invokeRemote.mockRejectedValueOnce(new Error('offline'));
    await expect(browserAccount.sync()).rejects.toThrow('offline');
    await changes(60);
    expect(invokeRemote).toHaveBeenCalledTimes(2);
  });

  it('sends a change made while a sync runs with the next one', async () => {
    invokeRemote.mockResolvedValue(completed);
    await idle(true);
    let finish = () => {};
    invokeRemote.mockImplementationOnce(
      () => new Promise((resolve) => (finish = () => resolve(completed)))
    );
    await changes(3);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(invokeRemote).toHaveBeenCalledTimes(1);
    await changes(20);
    expect(invokeRemote).toHaveBeenCalledTimes(1);
    finish();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(invokeRemote).toHaveBeenCalledTimes(2);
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
