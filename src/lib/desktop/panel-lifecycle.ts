interface PanelVisibility {
  readonly isVisible: boolean;
  onDidVisibilityChange(listener: (event: { isVisible: boolean }) => void): {
    dispose(): void;
  };
}

export interface ManagedPanelCallbacks {
  mount(): void;
  unmount(): void;
  /** Return false to keep a hidden panel mounted (e.g. active save or collab). */
  canHibernate?: () => boolean;
}

interface PanelEntry {
  api: PanelVisibility;
  callbacks: ManagedPanelCallbacks;
  mounted: boolean;
  disposed: boolean;
  checkQueued: boolean;
  subscription: { dispose(): void };
}

/**
 * Manages Dockview panel mounting and LRU background hibernation.
 *
 * - Panels are not mounted until they first settle as visible (preventing
 *   restored background tabs from allocating editors at startup).
 * - All currently visible panels (including split panes) stay mounted.
 * - Up to `maxHiddenMounted` most-recently-hidden panels remain mounted for
 *   instant back-and-forth switching; older hidden panels are unmounted when
 *   eligible (`canHibernate`) and remounted transparently when shown again.
 */
export function createPanelLifecyclePool(maxHiddenMounted = 2) {
  // Ordered oldest-hidden -> most-recently-hidden.
  const hiddenLru = new Set<PanelEntry>();

  function evictExcess(): void {
    if (hiddenLru.size <= maxHiddenMounted) return;
    for (const entry of [...hiddenLru]) {
      if (hiddenLru.size <= maxHiddenMounted) break;
      if (entry.disposed || !entry.mounted || entry.api.isVisible) {
        hiddenLru.delete(entry);
        continue;
      }
      if (entry.callbacks.canHibernate && !entry.callbacks.canHibernate()) {
        continue;
      }
      hiddenLru.delete(entry);
      entry.mounted = false;
      entry.callbacks.unmount();
    }
  }

  function register(
    api: PanelVisibility,
    callbacks: ManagedPanelCallbacks
  ): () => void {
    const entry: PanelEntry = {
      api,
      callbacks,
      mounted: false,
      disposed: false,
      checkQueued: false,
      subscription: { dispose() {} }
    };

    const sync = () => {
      if (entry.disposed) return;
      if (entry.api.isVisible) {
        hiddenLru.delete(entry);
        if (!entry.mounted) {
          entry.mounted = true;
          entry.callbacks.mount();
        }
      } else if (entry.mounted) {
        // Refresh MRU position in the hidden pool.
        hiddenLru.delete(entry);
        hiddenLru.add(entry);
        evictExcess();
      }
    };

    const scheduleCheck = () => {
      if (entry.disposed || entry.checkQueued) return;
      entry.checkQueued = true;
      queueMicrotask(() => {
        entry.checkQueued = false;
        sync();
      });
    };

    entry.subscription = api.onDidVisibilityChange(scheduleCheck);
    scheduleCheck();

    return () => {
      entry.disposed = true;
      entry.subscription.dispose();
      hiddenLru.delete(entry);
    };
  }

  return {
    register,
    /** Exposed for tests to inspect how many hidden panels are retained. */
    hiddenCount: () => hiddenLru.size
  };
}
