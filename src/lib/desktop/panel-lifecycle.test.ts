import { describe, expect, it, vi } from 'vitest';
import { createPanelLifecyclePool } from './panel-lifecycle';

function fakePanelApi(initialVisible = true) {
  const listeners = new Set<(event: { isVisible: boolean }) => void>();
  return {
    isVisible: initialVisible,
    onDidVisibilityChange(listener: (event: { isVisible: boolean }) => void) {
      listeners.add(listener);
      return { dispose: () => listeners.delete(listener) };
    },
    setVisible(isVisible: boolean) {
      this.isVisible = isVisible;
      for (const listener of listeners) listener({ isVisible });
    },
    listenerCount: () => listeners.size
  };
}

const settle = () => new Promise<void>((resolve) => queueMicrotask(resolve));

describe('createPanelLifecyclePool', () => {
  it('waits until a panel settles as visible before mounting', async () => {
    const pool = createPanelLifecyclePool(2);
    const api = fakePanelApi(true);
    const mount = vi.fn();
    const unmount = vi.fn();

    pool.register(api, { mount, unmount });
    api.setVisible(false);
    await settle();
    expect(mount).not.toHaveBeenCalled();

    api.setVisible(true);
    await settle();
    expect(mount).toHaveBeenCalledTimes(1);
    expect(unmount).not.toHaveBeenCalled();
  });

  it('hibernates the oldest hidden panel beyond the LRU cap and remounts it on revisit', async () => {
    const pool = createPanelLifecyclePool(2);
    const panels = Array.from({ length: 4 }, () => ({
      api: fakePanelApi(false),
      mount: vi.fn(),
      unmount: vi.fn()
    }));
    for (const p of panels) {
      pool.register(p.api, { mount: p.mount, unmount: p.unmount });
    }
    await settle();

    // Visit tabs 0, 1, 2, 3 in order.
    for (let i = 0; i < 4; i++) {
      if (i > 0) panels[i - 1].api.setVisible(false);
      panels[i].api.setVisible(true);
      await settle();
    }

    // Tab 3 is visible; tabs 1 and 2 are the 2 MRU hidden tabs; tab 0 was hibernated.
    expect(panels[0].mount).toHaveBeenCalledTimes(1);
    expect(panels[0].unmount).toHaveBeenCalledTimes(1);
    expect(panels[1].unmount).not.toHaveBeenCalled();
    expect(panels[2].unmount).not.toHaveBeenCalled();
    expect(panels[3].unmount).not.toHaveBeenCalled();
    expect(pool.hiddenCount()).toBe(2);

    // Revisit tab 0: remounts tab 0 and hibernates tab 1 (now the LRU hidden tab).
    panels[3].api.setVisible(false);
    panels[0].api.setVisible(true);
    await settle();

    expect(panels[0].mount).toHaveBeenCalledTimes(2);
    expect(panels[1].unmount).toHaveBeenCalledTimes(1);
    expect(panels[2].unmount).not.toHaveBeenCalled();
    expect(panels[3].unmount).not.toHaveBeenCalled();
  });

  it('skips hibernating hidden panels when canHibernate returns false', async () => {
    const pool = createPanelLifecyclePool(1);
    const p0 = {
      api: fakePanelApi(false),
      mount: vi.fn(),
      unmount: vi.fn(),
      canHibernate: vi.fn(() => false)
    };
    const p1 = {
      api: fakePanelApi(false),
      mount: vi.fn(),
      unmount: vi.fn(),
      canHibernate: vi.fn(() => true)
    };
    const p2 = {
      api: fakePanelApi(false),
      mount: vi.fn(),
      unmount: vi.fn(),
      canHibernate: vi.fn(() => true)
    };
    for (const p of [p0, p1, p2]) {
      pool.register(p.api, p);
    }
    await settle();

    p0.api.setVisible(true);
    await settle();
    p0.api.setVisible(false);
    p1.api.setVisible(true);
    await settle();
    p1.api.setVisible(false);
    p2.api.setVisible(true);
    await settle();

    // p0 refuses hibernation, so p1 is hibernated instead when cap is 1.
    expect(p0.unmount).not.toHaveBeenCalled();
    expect(p1.unmount).toHaveBeenCalledTimes(1);
    expect(p2.unmount).not.toHaveBeenCalled();
  });

  it('unsubscribes and removes panel from the hidden pool on dispose', async () => {
    const pool = createPanelLifecyclePool(2);
    const api = fakePanelApi(true);
    const dispose = pool.register(api, { mount: vi.fn(), unmount: vi.fn() });
    await settle();
    api.setVisible(false);
    await settle();
    expect(pool.hiddenCount()).toBe(1);

    dispose();
    expect(pool.hiddenCount()).toBe(0);
    expect(api.listenerCount()).toBe(0);
  });
});
