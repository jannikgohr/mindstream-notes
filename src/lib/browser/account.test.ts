import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const invokeRemote = vi.fn();
let lostFolders: object[] = [];
let vaultChanged = () => {};
let saveEditors = async () => {};
vi.mock('./vault', () => ({
  invokeRemote: (command: string, ...args: unknown[]) =>
    command === 'take_lost_folders'
      ? Promise.resolve(lostFolders.splice(0))
      : invokeRemote(command, ...args),
  onBrowserVaultChange: (listener: () => void) => (vaultChanged = listener)
}));
vi.mock('./server', () => ({
  hostingServer: async () => ({ url: 'http://localhost/', signup: 'open' }),
  pageMayBeHosted: () => true
}));
const emit = vi.hoisted(() => vi.fn(async (..._event: unknown[]) => {}));
let pulled = (_settled: boolean) => {};
vi.mock('$lib/api/events', () => ({
  emit,
  listen: (_event: string, listener: typeof pulled) => {
    pulled = listener;
    return Promise.resolve(() => {});
  }
}));
vi.mock('$lib/editor/suspend-flush', () => ({
  onAppSuspend: () => () => {},
  flushEditorSavesOnce: () => saveEditors(),
  // As while a peer keeps drawing in an open note.
  flushPendingEditorSaves: () => new Promise(() => {})
}));

const {
  browserAccount,
  browserSyncOnLeave,
  browserSyncOnReturn,
  setBrowserSyncSchedule
} = await import('./account');
const { resetVaultAccessForTests } =
  await import('$lib/storage/vault-access.svelte');
// The page has loaded it long before a sync ends.
await import('$lib/notifications/sync-status');

const completed = {
  outcome: 'completed',
  event: {
    report: { held_back: 0 },
    notes_pulled_ids: [],
    assets_pulled_ids: []
  }
};

it('syncs although an editor could not save', async () => {
  // Only a sync names the copy an edit of a replaced note goes to.
  invokeRemote.mockResolvedValueOnce(completed);
  saveEditors = () => Promise.reject(new Error('note not found'));
  try {
    await expect(browserAccount.sync()).resolves.toEqual(
      completed.event.report
    );
  } finally {
    saveEditors = async () => {};
    invokeRemote.mockReset();
    emit.mockClear();
  }
});

it('notes a shared folder that is lost while the sync still runs, for this vault', async () => {
  const lost = () =>
    Object.entries(
      JSON.parse(
        localStorage.getItem('notes-app:settings:v1:vault:default') ?? '{}'
      )
    ).filter(([id]) => id.startsWith('sync.lostFolder.'));
  invokeRemote.mockReset().mockImplementation(async () => {
    lostFolders = [{ name: 'Team', notes: 2 }];
    pulled(false);
    await vi.waitFor(() => expect(lost()).toHaveLength(1));
    throw new Error('cut off');
  });
  await expect(browserAccount.sync()).rejects.toThrow('cut off');
  emit.mockClear();
  expect(lost()).toEqual([
    [expect.any(String), { name: 'Team', notes: 2, at: expect.any(Number) }]
  ]);
});

it('says that a sync has ended when it failed, too', async () => {
  invokeRemote.mockReset().mockRejectedValue(new Error('offline'));
  await expect(browserAccount.sync()).rejects.toThrow();
  const running = emit.mock.calls.filter(([name]) => name === 'sync-running');
  expect(running).toEqual([
    ['sync-running', true],
    ['sync-running', false]
  ]);
});

it('says the start of each sync that overlaps, and one end for all', async () => {
  emit.mockClear();
  const ends: (() => void)[] = [];
  invokeRemote
    .mockReset()
    .mockImplementation(
      () => new Promise((resolve) => ends.push(() => resolve(completed)))
    );
  const syncs = [browserAccount.sync(), browserAccount.sync()];
  await vi.waitFor(() => expect(ends).toHaveLength(2));
  for (const end of ends) end();
  await Promise.all(syncs);
  const running = emit.mock.calls.filter(([name]) => name === 'sync-running');
  expect(running.map(([, on]) => on)).toEqual([true, true, false]);
});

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

  it('announces a failed sync once, by the event that fits', async () => {
    invokeRemote.mockRejectedValueOnce({
      code: 'refused',
      reason: 'server_failed',
      message: '500'
    });
    invokeRemote.mockResolvedValueOnce({ outcome: 'unreachable', event: {} });
    invokeRemote.mockRejectedValueOnce(new Error('worker gone'));
    emit.mockClear();
    setBrowserSyncSchedule({ enabled: true, intervalSecs: 60, live: false });
    await vi.advanceTimersByTimeAsync(120_000);
    const reasons = emit.mock.calls.filter(([name]) => name !== 'sync-running');
    expect(reasons).toEqual([
      ['sync-failed', expect.objectContaining({ reason: 'server_failed' })],
      ['sync-unreachable', {}],
      ['sync-failed', { code: 'unknown', message: 'worker gone' }]
    ]);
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

  it('sends a change at once when the tab is hidden', async () => {
    invokeRemote.mockResolvedValue(completed);
    await idle(true);
    browserSyncOnLeave();
    browserSyncOnReturn();
    await vi.advanceTimersByTimeAsync(5_000);
    expect(invokeRemote).not.toHaveBeenCalled();

    vaultChanged();
    browserSyncOnLeave();
    await vi.advanceTimersByTimeAsync(0);
    expect(invokeRemote).toHaveBeenCalledTimes(1);
    // The changes after that keep their distance, whoever makes them.
    await changes(9);
    expect(invokeRemote).toHaveBeenCalledTimes(1);
    await changes(1);
    expect(invokeRemote).toHaveBeenCalledTimes(2);
  });

  it('answers a return a third of the interval after the last sync', async () => {
    invokeRemote.mockResolvedValue(completed);
    setBrowserSyncSchedule({ enabled: true, intervalSecs: 900, live: false });
    await vi.advanceTimersByTimeAsync(0);
    invokeRemote.mockClear();
    // Back for a moment, then the tab is hidden for good.
    await vi.advanceTimersByTimeAsync(20_000);
    browserSyncOnReturn();
    await vi.advanceTimersByTimeAsync(279_000);
    expect(invokeRemote).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1_000);
    expect(invokeRemote).toHaveBeenCalledTimes(1);
    // The schedule goes on from that sync.
    await vi.advanceTimersByTimeAsync(899_000);
    expect(invokeRemote).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(invokeRemote).toHaveBeenCalledTimes(2);
    // Late enough to be answered at once. Then a quarter of an hour of returns.
    await vi.advanceTimersByTimeAsync(400_000);
    for (let i = 0; i < 89; i++) {
      browserSyncOnReturn();
      browserSyncOnReturn();
      await vi.advanceTimersByTimeAsync(10_000);
      if (i === 0) expect(invokeRemote).toHaveBeenCalledTimes(3);
    }
    expect(invokeRemote).toHaveBeenCalledTimes(5);
  });

  it('answers a return during "Sync now" once', async () => {
    invokeRemote.mockResolvedValue(completed);
    await idle(false);
    await vi.advanceTimersByTimeAsync(1_800_000);
    let finish = () => {};
    invokeRemote.mockImplementationOnce(
      () => new Promise((resolve) => (finish = () => resolve(completed)))
    );
    const syncNow = browserAccount.sync();
    await vi.advanceTimersByTimeAsync(1_000);
    browserSyncOnReturn();
    finish();
    await syncNow;
    await vi.advanceTimersByTimeAsync(1_198_000);
    expect(invokeRemote).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(invokeRemote).toHaveBeenCalledTimes(2);
    await vi.advanceTimersByTimeAsync(3_599_000);
    expect(invokeRemote).toHaveBeenCalledTimes(2);
  });

  it('waits for the next tick when a save fails on return', async () => {
    invokeRemote.mockResolvedValue(completed);
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    await idle(false);
    await vi.advanceTimersByTimeAsync(1_800_000);
    const save = vi.fn(() => Promise.reject(new Error('disk full')));
    saveEditors = save;
    browserSyncOnReturn();
    await vi.advanceTimersByTimeAsync(600_000);
    saveEditors = async () => {};
    expect(save).toHaveBeenCalledTimes(1);
  });

  it('syncs once more when the user comes back during a long sync', async () => {
    invokeRemote.mockResolvedValue(completed);
    await idle(false);
    await vi.advanceTimersByTimeAsync(1_800_000);
    let finish = () => {};
    invokeRemote.mockImplementationOnce(
      () => new Promise((resolve) => (finish = () => resolve(completed)))
    );
    browserSyncOnReturn();
    await vi.advanceTimersByTimeAsync(1_300_000);
    browserSyncOnReturn();
    await vi.advanceTimersByTimeAsync(0);
    expect(invokeRemote).toHaveBeenCalledTimes(1);
    finish();
    await vi.advanceTimersByTimeAsync(0);
    expect(invokeRemote).toHaveBeenCalledTimes(2);
  });

  it('tries every 10 s at most when the server is away', async () => {
    invokeRemote.mockRejectedValue(new Error('offline'));
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    await idle(false);
    for (let i = 0; i < 60; i++) {
      browserSyncOnReturn();
      await vi.advanceTimersByTimeAsync(1_000);
    }
    expect(invokeRemote).toHaveBeenCalledTimes(6);
  });

  it.each([-1, 1])('syncs on return after the clock moved', async (way) => {
    invokeRemote.mockResolvedValue(completed);
    await idle(true);
    vi.setSystemTime(Date.now() + way * 86_400_000);
    for (let i = 0; i < 9; i++) {
      browserSyncOnReturn();
      await vi.advanceTimersByTimeAsync(1_000);
    }
    expect(invokeRemote).toHaveBeenCalledTimes(1);
  });

  it('leaves a schedule that is off alone when the user comes back', async () => {
    // What "Manual only", sync turned off and a sign-out come down to.
    setBrowserSyncSchedule({ enabled: false, intervalSecs: 30, live: true });
    browserSyncOnReturn();
    await vi.advanceTimersByTimeAsync(600_000);
    expect(invokeRemote).not.toHaveBeenCalled();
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
