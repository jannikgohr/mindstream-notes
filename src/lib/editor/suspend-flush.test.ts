import { describe, expect, it, vi, afterEach } from 'vitest';
import {
  flushBeforeAppClose,
  flushEditorSavesOnce,
  flushIncludes,
  flushPendingEditorSaves,
  onAppClose,
  onAppSuspend,
  onHeldEditsWanted
} from './suspend-flush';

function setVisibility(state: 'visible' | 'hidden') {
  Object.defineProperty(document, 'visibilityState', {
    value: state,
    configurable: true
  });
  document.dispatchEvent(new Event('visibilitychange'));
}

afterEach(() => setVisibility('visible'));

describe('onAppSuspend', () => {
  it.each([
    ['close', onAppClose, flushBeforeAppClose],
    ['reload', onAppSuspend, flushPendingEditorSaves]
  ])('awaits the remaining %s saves after one fails', async (_, on, flush) => {
    let finish!: () => void;
    const other = new Promise<void>((resolve) => {
      finish = resolve;
    });
    const stopFail = on(async () => {
      throw new Error('disk full');
    });
    const stopOther = on(() => other);
    let settled = false;
    const close = flush();
    const assertion = expect(close).rejects.toThrow('disk full');
    void close.catch(() => {
      settled = true;
    });
    try {
      for (let turn = 0; turn < 10; turn++) await Promise.resolve();
      expect(settled).toBe(false);
      finish();
      await assertion;
    } finally {
      stopFail();
      stopOther();
    }
    await flush();
  });

  it.each([
    ['close', flushBeforeAppClose],
    ['reload', flushPendingEditorSaves],
    ['move to the trash', flushEditorSavesOnce]
  ])('has a %s wait for an image in a held edit', async (_, flush) => {
    const stop = onHeldEditsWanted(() =>
      flushIncludes(Promise.reject(new Error('disk full')))
    );
    await expect(flush()).rejects.toThrow('disk full');
    stop();
  });

  it('flushes when the document becomes hidden', () => {
    const flush = vi.fn();
    const stop = onAppSuspend(flush);
    setVisibility('hidden');
    expect(flush).toHaveBeenCalledTimes(1);
    stop();
  });

  it('does not flush when the document becomes visible again', () => {
    const flush = vi.fn();
    const stop = onAppSuspend(flush);
    setVisibility('visible');
    expect(flush).not.toHaveBeenCalled();
    stop();
  });

  it('flushes on pagehide', () => {
    const flush = vi.fn();
    const stop = onAppSuspend(flush);
    window.dispatchEvent(new Event('pagehide'));
    expect(flush).toHaveBeenCalledTimes(1);
    stop();
  });

  it('stops listening once the returned disposer runs', () => {
    const flush = vi.fn();
    onAppSuspend(flush)();
    setVisibility('hidden');
    window.dispatchEvent(new Event('pagehide'));
    expect(flush).not.toHaveBeenCalled();
  });

  it('tolerates both events firing for one suspend', () => {
    const flush = vi.fn();
    const stop = onAppSuspend(flush);
    setVisibility('hidden');
    window.dispatchEvent(new Event('pagehide'));
    expect(flush).toHaveBeenCalledTimes(2);
    stop();
  });

  it('saves every mounted editor before a reload', async () => {
    const flush = vi.fn();
    const stop = onAppSuspend(flush);
    await flushPendingEditorSaves();
    expect(flush).toHaveBeenCalledTimes(1);
    stop();
    await flushPendingEditorSaves();
    expect(flush).toHaveBeenCalledTimes(1);
  });
});
