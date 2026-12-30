import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createSaveScheduler, SAVE_DEBOUNCE_MS } from './save-scheduler';
import {
  flushBeforeAppClose,
  flushEditorSavesOnce,
  flushPendingEditorSaves
} from './suspend-flush';

describe('save scheduler', () => {
  it('checkpoints every accepted edit synchronously before debounced persistence', async () => {
    const persist = vi.fn(async () => {});
    const checkpoint = vi.fn();
    let writable = true;
    const scheduler = createSaveScheduler({
      canSave: () => writable,
      checkpoint,
      capture: () => persist
    });
    scheduler.schedule();
    scheduler.schedule();
    expect(checkpoint).toHaveBeenCalledTimes(2);
    expect(persist).not.toHaveBeenCalled();
    writable = false;
    scheduler.schedule();
    expect(checkpoint).toHaveBeenCalledTimes(2);
    await scheduler.destroy();
  });

  it('still persists to SQLite when recovery storage is full', async () => {
    const error = new Error('quota');
    const persist = vi.fn(async () => {});
    const onError = vi.fn();
    const scheduler = createSaveScheduler({
      canSave: () => true,
      checkpoint: () => {
        throw error;
      },
      capture: () => persist,
      onError
    });
    scheduler.schedule();
    expect(onError).toHaveBeenCalledWith(error);
    await scheduler.flush();
    expect(persist).toHaveBeenCalledOnce();
    await scheduler.destroy();
  });

  it('saves a pending edit when the app closes before the debounce ends', async () => {
    const save = vi.fn(async () => {});
    const scheduler = createSaveScheduler({
      canSave: () => true,
      capture: () => save
    });
    const stop = scheduler.subscribeSuspend();
    try {
      scheduler.schedule();
      expect(save).not.toHaveBeenCalled();
      await flushBeforeAppClose();
      expect(save).toHaveBeenCalledTimes(1);
      expect(scheduler.pending).toBe(false);
    } finally {
      stop();
    }
  });

  it('flushes source input before testing whether an editor save is pending', async () => {
    const save = vi.fn(async () => {});
    let sourcePending = true;
    const scheduler = createSaveScheduler({
      canSave: () => true,
      capture: () => save,
      beforeFlush: () => {
        if (sourcePending) {
          sourcePending = false;
          scheduler.schedule();
        }
      }
    });
    const stop = scheduler.subscribeSuspend();
    try {
      await flushBeforeAppClose();
      expect(save).toHaveBeenCalledTimes(1);
    } finally {
      stop();
    }
  });
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());
  it('debounces edits and clears pending after saving', async () => {
    const save = vi.fn(async () => {});
    const scheduler = createSaveScheduler({
      canSave: () => true,
      capture: () => save
    });
    scheduler.schedule();
    await vi.advanceTimersByTimeAsync(500);
    scheduler.schedule();
    await vi.advanceTimersByTimeAsync(SAVE_DEBOUNCE_MS - 1);
    expect(save).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(save).toHaveBeenCalledTimes(1);
    expect(scheduler.pending).toBe(false);
  });
  it('saves an edit made before the note went to the trash, and none after', async () => {
    let writable = true;
    const save = vi.fn(async () => {});
    const scheduler = createSaveScheduler({
      canSave: () => writable,
      capture: () => save
    });
    scheduler.schedule();
    writable = false;
    // A peer's change, which must not cancel the save either.
    scheduler.schedule();
    await vi.advanceTimersByTimeAsync(SAVE_DEBOUNCE_MS);
    expect(save).toHaveBeenCalledTimes(1);
    scheduler.schedule();
    await scheduler.saveNow();
    await scheduler.destroy();
    expect(save).toHaveBeenCalledTimes(1);
  });
  it('repeats a failed save after the note went to the trash', async () => {
    let writable = true;
    const save = vi.fn(async () => {});
    save.mockRejectedValueOnce(new Error('disk full'));
    const scheduler = createSaveScheduler({
      canSave: () => writable,
      capture: () => save
    });
    scheduler.schedule();
    await expect(scheduler.flush()).rejects.toThrow('disk full');
    writable = false;
    await scheduler.saveNow();
    expect(save).toHaveBeenCalledTimes(2);
    await scheduler.destroy();
    expect(save).toHaveBeenCalledTimes(2);
  });
  it('flushes once for duplicate suspend events and removes subscriptions', async () => {
    const save = vi.fn(async () => {});
    const scheduler = createSaveScheduler({
      canSave: () => true,
      capture: () => save
    });
    const stop = scheduler.subscribeSuspend();
    scheduler.schedule();
    window.dispatchEvent(new Event('pagehide'));
    window.dispatchEvent(new Event('pagehide'));
    await vi.advanceTimersByTimeAsync(SAVE_DEBOUNCE_MS);
    expect(save).toHaveBeenCalledTimes(1);
    stop();
    scheduler.schedule();
    await flushPendingEditorSaves();
    expect(save).toHaveBeenCalledTimes(1);
    scheduler.cancel();
  });
  it('captures before destroy returns and never schedules after teardown', async () => {
    const save = vi.fn(async () => {});
    const capture = vi.fn(() => save);
    const scheduler = createSaveScheduler({ canSave: () => true, capture });
    scheduler.schedule();
    const closing = scheduler.destroy();
    expect(capture).toHaveBeenCalledTimes(1);
    await closing;
    expect(save).toHaveBeenCalledTimes(1);
    scheduler.schedule();
    await vi.advanceTimersByTimeAsync(5000);
    expect(save).toHaveBeenCalledTimes(1);
  });
  it('awaits an already-running save before intentional reload', async () => {
    let complete!: () => void;
    const save = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          complete = resolve;
        })
    );
    const scheduler = createSaveScheduler({
      canSave: () => true,
      capture: () => save
    });
    const stop = scheduler.subscribeSuspend();
    scheduler.schedule();
    const first = scheduler.flush();
    let finished = false;
    const reload = flushPendingEditorSaves().then(() => {
      finished = true;
    });
    await Promise.resolve();
    await Promise.resolve();
    expect(finished).toBe(false);
    complete();
    await Promise.all([first, reload]);
    expect(finished).toBe(true);
    stop();
  });

  it('saves what is there without waiting for edits a peer keeps making', async () => {
    let content = 1;
    const saved: number[] = [];
    const scheduler = createSaveScheduler({
      canSave: () => true,
      capture: () => {
        const captured = content;
        return async () => {
          saved.push(captured);
          // The peer's next stroke lands before this save is made.
          if (content < 20) {
            content += 1;
            scheduler.schedule();
          }
        };
      }
    });
    scheduler.schedule();
    await scheduler.flushOnce();
    expect(saved).toEqual([1]);
    // The stroke that came in is still to be saved.
    expect(scheduler.pending).toBe(true);
    await scheduler.flush();
    expect(saved.at(-1)).toBe(20);
    await scheduler.destroy();
  });

  it('gets past an editor in which a peer keeps drawing', async () => {
    let strokes = 0;
    const scheduler = createSaveScheduler({
      canSave: () => true,
      capture: () => async () => {
        if (++strokes < 1000) scheduler.schedule();
      }
    });
    const stop = scheduler.subscribeSuspend();
    scheduler.schedule();
    await flushEditorSavesOnce();
    expect(strokes).toBe(1);
    // The next save has what came in meanwhile.
    expect(scheduler.pending).toBe(true);
    strokes = 999;
    await vi.advanceTimersByTimeAsync(SAVE_DEBOUNCE_MS);
    expect(strokes).toBe(1000);
    stop();
    await scheduler.destroy();
  });

  it('retains a failed save for retry and reports it', async () => {
    const error = new Error('disk full');
    const save = vi
      .fn()
      .mockRejectedValueOnce(error)
      .mockResolvedValue(undefined);
    const onError = vi.fn();
    const scheduler = createSaveScheduler({
      canSave: () => true,
      capture: () => save,
      onError
    });
    scheduler.schedule();
    await expect(scheduler.flush()).rejects.toThrow('disk full');
    expect(scheduler.pending).toBe(true);
    await scheduler.flush();
    expect(onError).toHaveBeenCalledWith(error);
    expect(save).toHaveBeenCalledTimes(2);
  });
  it('uses the configured delay and drops an edit that can no longer be stored', async () => {
    let storable = true;
    const save = vi.fn(async () => {});
    const scheduler = createSaveScheduler({
      canSave: () => true,
      capture: () => (storable ? save : null),
      delayMs: () => 120
    });
    scheduler.schedule();
    await vi.advanceTimersByTimeAsync(120);
    expect(save).toHaveBeenCalledTimes(1);
    scheduler.schedule();
    storable = false;
    await vi.advanceTimersByTimeAsync(120);
    expect(save).toHaveBeenCalledTimes(1);
    expect(scheduler.pending).toBe(false);
  });

  it('captures immediately and persists overlapping saves in capture order', async () => {
    const firstWrite = deferred<void>();
    const persisted: string[] = [];
    let value = 'first';
    const scheduler = createSaveScheduler({
      canSave: () => true,
      capture: () => {
        const captured = value;
        return async () => {
          if (captured === 'first') await firstWrite.promise;
          persisted.push(captured);
        };
      }
    });

    scheduler.schedule();
    const first = scheduler.flush();
    value = 'second';
    scheduler.schedule();
    const second = scheduler.flush();

    expect(persisted).toEqual([]);
    firstWrite.resolve();
    await Promise.all([first, second]);
    expect(persisted).toEqual(['first', 'second']);
  });

  it('takes the edits made while a save waits in one save after it', async () => {
    const writes = [deferred<void>(), deferred<void>()];
    let value = '';
    const saved: string[] = [];
    const scheduler = createSaveScheduler({
      canSave: () => true,
      capture: () => {
        const captured = value;
        return () => {
          saved.push(captured);
          return writes[saved.length - 1].promise;
        };
      }
    });
    for (value of ['a', 'ab', 'abc', 'abcd']) {
      scheduler.schedule();
      await vi.advanceTimersByTimeAsync(SAVE_DEBOUNCE_MS);
    }
    expect(saved).toEqual(['a']);
    expect(scheduler.pending).toBe(true);
    writes[0].resolve();
    await vi.advanceTimersByTimeAsync(0);
    expect(saved).toEqual(['a', 'abcd']);
    expect(scheduler.pending).toBe(false);
    writes[1].resolve();
    await scheduler.flush();
    expect(saved).toHaveLength(2);
  });

  it('still saves the edits made during a save that fails', async () => {
    const first = deferred<void>();
    const save = vi
      .fn()
      .mockImplementationOnce(() => first.promise)
      .mockResolvedValue(undefined);
    const onError = vi.fn();
    const scheduler = createSaveScheduler({
      canSave: () => true,
      capture: () => save,
      onError
    });
    scheduler.schedule();
    await vi.advanceTimersByTimeAsync(SAVE_DEBOUNCE_MS);
    scheduler.schedule();
    await vi.advanceTimersByTimeAsync(SAVE_DEBOUNCE_MS);
    first.resolve(Promise.reject(new Error('disk full')));
    await vi.advanceTimersByTimeAsync(0);
    expect(onError).toHaveBeenCalledOnce();
    expect(save).toHaveBeenCalledTimes(2);
    expect(scheduler.pending).toBe(false);
  });

  it('keeps the app open and a reload waiting for an editor that closed', async () => {
    const write = deferred<void>();
    const scheduler = createSaveScheduler({
      canSave: () => true,
      capture: () => () => write.promise
    });
    scheduler.schedule();
    void scheduler.destroy();
    const done = vi.fn();
    const flushes = [flushBeforeAppClose(), flushPendingEditorSaves()].map(
      (flush) => flush.then(done)
    );
    await vi.advanceTimersByTimeAsync(0);
    expect(done).not.toHaveBeenCalled();
    write.resolve();
    await Promise.all(flushes);
    expect(done).toHaveBeenCalledTimes(2);
  });

  it('saves an explicit history restore without a pending debounce', async () => {
    const save = vi.fn(async () => {});
    const scheduler = createSaveScheduler({
      canSave: () => true,
      capture: () => save
    });

    await scheduler.saveNow();

    expect(save).toHaveBeenCalledTimes(1);
  });

  describe('while someone types without a pause', () => {
    /** Types a key every 100 ms and returns when each save was captured. */
    async function typeFor(
      ms: number,
      options: {
        captureTime?: number;
        persist?: () => Promise<void>;
        delayMs?: () => number;
      } = {}
    ) {
      const start = Date.now();
      const captured: number[] = [];
      let blocked = 0;
      vi.spyOn(performance, 'now').mockImplementation(
        () => Date.now() + blocked
      );
      const onError = vi.fn();
      const scheduler = createSaveScheduler({
        canSave: () => true,
        delayMs: options.delayMs,
        onError,
        capture: () => {
          captured.push(Date.now() - start);
          blocked += options.captureTime ?? 0;
          return options.persist ?? (async () => {});
        }
      });
      for (let typed = 0; typed < ms; typed += 100) {
        scheduler.schedule();
        await vi.advanceTimersByTimeAsync(100);
      }
      return { captured, scheduler, onError };
    }
    afterEach(() => vi.restoreAllMocks());

    it('saves at the longest wait after the first unsaved edit', async () => {
      const { captured, scheduler } = await typeFor(10_000);
      expect(captured).toEqual([3000, 6000, 9000]);
      await vi.advanceTimersByTimeAsync(SAVE_DEBOUNCE_MS);
      expect(captured).toHaveLength(4);
      expect(scheduler.pending).toBe(false);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(captured).toHaveLength(4);
    });

    it('waits as long again for the edits made during a save', async () => {
      const { captured } = await typeFor(10_000, {
        persist: () => new Promise((resolve) => setTimeout(resolve, 250))
      });
      expect(captured).toEqual([3000, 6000, 9000]);
    });

    it('keeps one save waiting when saving takes longer than the wait', async () => {
      const { captured } = await typeFor(16_000, {
        persist: () => new Promise((resolve) => setTimeout(resolve, 7000))
      });
      expect(captured).toEqual([3000, 10_000]);
    });

    it.each([
      ['captured', { captureTime: 700 }],
      [
        'stored',
        { persist: () => new Promise<void>((done) => setTimeout(done, 700)) }
      ]
    ])('saves a note that is slow to be %s less often', async (_, slow) => {
      const { captured } = await typeFor(20_000, slow);
      expect(captured[0]).toBe(3000);
      expect(captured[2] - captured[1]).toBe(7000);
    });

    it('waits no longer than the limit, however slow a save was', async () => {
      const { captured } = await typeFor(40_000, { captureTime: 60_000 });
      expect(captured).toEqual([3000, 13_000, 23_000, 33_000]);
    });

    it('does not repeat a failing save faster than it saves', async () => {
      const { captured, scheduler, onError } = await typeFor(7000, {
        persist: () => Promise.reject(new Error('disk full'))
      });
      expect(captured).toEqual([3000, 6000]);
      await vi.advanceTimersByTimeAsync(SAVE_DEBOUNCE_MS);
      expect(captured).toHaveLength(3);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(captured).toHaveLength(3);
      expect(onError).toHaveBeenCalledTimes(3);
      expect(scheduler.pending).toBe(true);
    });

    it('never waits shorter than the chosen delay', async () => {
      const { captured } = await typeFor(11_000, { delayMs: () => 5000 });
      expect(captured).toEqual([5000, 10_000]);
    });
  });
});

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}
