import { describe, expect, it, vi } from 'vitest';

describe('startup-ready', () => {
  it('resolves waiters once marked ready and immediately thereafter', async () => {
    vi.resetModules();
    const { markStartupShellReady, startupShellReady } =
      await import('./startup-ready');
    let resolved = false;
    const waiting = startupShellReady(5_000).then(() => {
      resolved = true;
    });
    await Promise.resolve();
    expect(resolved).toBe(false);
    markStartupShellReady();
    markStartupShellReady();
    await waiting;
    expect(resolved).toBe(true);
    await expect(startupShellReady(1)).resolves.toBeUndefined();
  });

  it('resolves via fallback timeout if never marked', async () => {
    vi.useFakeTimers();
    try {
      vi.resetModules();
      const { startupShellReady } = await import('./startup-ready');
      let resolved = false;
      const waiting = startupShellReady(50).then(() => {
        resolved = true;
      });
      await vi.advanceTimersByTimeAsync(49);
      expect(resolved).toBe(false);
      await vi.advanceTimersByTimeAsync(1);
      await waiting;
      expect(resolved).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });
});
