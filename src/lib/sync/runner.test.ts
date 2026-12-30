import { beforeEach, describe, expect, it, vi } from 'vitest';

const { syncNow, loadTree } = vi.hoisted(() => ({
  syncNow: vi.fn(),
  loadTree: vi.fn()
}));

vi.mock('$lib/api/sync', () => ({ syncNow }));
vi.mock('$lib/stores/tree.svelte', () => ({ loadTree }));

import { reloadFollows, runSync } from './runner';

const report = { pushed: 0, pulled: 0 } as unknown as Awaited<
  ReturnType<typeof runSync>
>;

beforeEach(() => {
  syncNow.mockReset().mockResolvedValue(report);
  loadTree.mockReset().mockResolvedValue(undefined);
});

describe('runSync', () => {
  it('syncs then refreshes the tree and returns the report', async () => {
    const result = await runSync();
    expect(syncNow).toHaveBeenCalledOnce();
    expect(loadTree).toHaveBeenCalledOnce();
    expect(result).toBe(report);
  });

  /** Syncs that end when `ends` says so. */
  function heldSyncs() {
    const ends: ((outcome?: Error) => void)[] = [];
    syncNow.mockImplementation(
      () =>
        new Promise((resolve, reject) => {
          ends.push((err) => (err ? reject(err) : resolve(report)));
        })
    );
    return ends;
  }

  it('runs one more sync for all who ask while one runs', async () => {
    const ends = heldSyncs();
    const first = runSync();
    await vi.waitFor(() => expect(ends).toHaveLength(1));
    let arrived = 0;
    const later = [runSync(), runSync()].map((sync) =>
      sync.then(() => arrived++)
    );
    ends[0]();
    await first;
    await vi.waitFor(() => expect(syncNow).toHaveBeenCalledTimes(2));
    expect(arrived).toBe(0);

    ends[1]();
    await Promise.all(later);
    expect(syncNow).toHaveBeenCalledTimes(2);
    expect(loadTree).toHaveBeenCalledTimes(2);
  });

  it('syncs for who asked while a sync ran that failed', async () => {
    const ends = heldSyncs();
    const first = expect(runSync()).rejects.toThrow('offline');
    await vi.waitFor(() => expect(ends).toHaveLength(1));
    const second = runSync();
    ends[0](new Error('offline'));
    await first;
    await vi.waitFor(() => expect(ends).toHaveLength(2));
    ends[1]();
    expect(await second).toBe(report);
  });

  it('runs another for who asks once the next one has started', async () => {
    const ends = heldSyncs();
    void runSync();
    await vi.waitFor(() => expect(ends).toHaveLength(1));
    const second = runSync();
    ends[0]();
    await vi.waitFor(() => expect(ends).toHaveLength(2));
    const third = runSync();
    ends[1]();
    await second;
    await vi.waitFor(() => expect(ends).toHaveLength(3));
    ends[2]();
    await third;
    expect(syncNow).toHaveBeenCalledTimes(3);
  });

  it('runs again for a later call', async () => {
    await runSync();
    await runSync();
    expect(syncNow).toHaveBeenCalledTimes(2);
  });

  it('runs again after a sync that failed', async () => {
    syncNow.mockRejectedValueOnce(new Error('offline'));
    await expect(runSync()).rejects.toThrow('offline');
    await runSync();
    expect(syncNow).toHaveBeenCalledTimes(2);
  });

  it('takes over a reload asked for while it syncs', async () => {
    expect(reloadFollows(() => {})).toBe(false);
    syncNow.mockImplementationOnce(async () => {
      expect(reloadFollows(() => {})).toBe(true);
      expect(loadTree).not.toHaveBeenCalled();
      return report;
    });
    await runSync();
    expect(loadTree).toHaveBeenCalledOnce();
    expect(reloadFollows(() => {})).toBe(false);
  });

  it('leaves a reload asked for after the sync ended to its caller', async () => {
    loadTree.mockImplementationOnce(async () => {
      expect(reloadFollows(() => {})).toBe(false);
    });
    await runSync();
    expect(loadTree).toHaveBeenCalledOnce();
  });

  it('hands a reload left to it back when the sync fails', async () => {
    const reload = vi.fn();
    syncNow.mockImplementationOnce(async () => {
      reloadFollows(reload);
      throw new Error('offline');
    });
    await expect(runSync()).rejects.toThrow('offline');
    expect(reload).toHaveBeenCalledOnce();

    syncNow.mockRejectedValueOnce(new Error('offline'));
    await expect(runSync()).rejects.toThrow('offline');
    expect(reload).toHaveBeenCalledOnce();
    expect(loadTree).not.toHaveBeenCalled();
  });
});
