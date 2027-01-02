import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { listen, handlers, isTauri, loadTree, applyNoteChange, reloadFollows } =
  vi.hoisted(() => ({
    reloadFollows: vi.fn((_orElse: () => void) => false),
    handlers: {} as Record<string, (p: unknown) => void>,
    listen: vi.fn(
      (event: string, handler: (p: unknown) => void) =>
        new Promise<() => void>((resolve) => {
          (handlers as Record<string, (p: unknown) => void>)[event] = handler;
          resolve(() => delete handlers[event]);
        })
    ),
    isTauri: vi.fn(() => false),
    loadTree: vi.fn().mockResolvedValue(undefined),
    applyNoteChange: vi.fn()
  }));

vi.mock('$lib/api/core', async (importOriginal) => {
  const actual = await importOriginal<typeof import('$lib/api/core')>();
  return { ...actual, isTauri };
});
vi.mock('$lib/api/events', () => ({
  listen,
  TauriEventName: {
    ApiChanged: 'api-changed',
    NoteSummaryChanged: 'note-summary-changed',
    SyncCompleted: 'sync-completed',
    TreeChanged: 'tree-changed',
    TreePulled: 'tree-pulled'
  }
}));
vi.mock('$lib/stores/tree.svelte', () => ({
  applyNoteChange,
  applyTreeChange: vi.fn(),
  loadTree
}));
vi.mock('$lib/sync/runner', () => ({ reloadFollows }));

import { installSyncTreeRefreshBridge } from './tree-refresh-bridge';

let visibility: DocumentVisibilityState = 'visible';
function setVisibility(next: DocumentVisibilityState) {
  visibility = next;
  document.dispatchEvent(new Event('visibilitychange'));
}

let teardowns: (() => void)[] = [];
function install() {
  const teardown = installSyncTreeRefreshBridge();
  teardowns.push(teardown);
  return teardown;
}

afterEach(() => {
  for (const teardown of teardowns) teardown();
  teardowns = [];
  vi.useRealTimers();
  delete (document as { visibilityState?: unknown }).visibilityState;
});

beforeEach(() => {
  visibility = 'visible';
  Object.defineProperty(document, 'visibilityState', {
    configurable: true,
    get: () => visibility
  });
  for (const key of Object.keys(handlers)) delete handlers[key];
  listen.mockClear();
  loadTree.mockClear();
  applyNoteChange.mockClear();
  isTauri.mockReturnValue(true);
});

describe('installSyncTreeRefreshBridge', () => {
  it('reloads the tree when a scheduled sync completes', () => {
    install();
    expect(loadTree).not.toHaveBeenCalled();

    handlers['sync-completed']?.({
      report: {},
      notes_pulled_ids: ['note_1'],
      assets_pulled_ids: [],
      tree_changed: true
    });

    expect(loadTree).toHaveBeenCalledTimes(1);
  });

  it('reloads once for what a program changes in a row, whatever a sync says', async () => {
    vi.useFakeTimers();
    install();
    handlers['api-changed']?.(['note_1']);
    handlers['api-changed']?.([]);
    handlers['sync-completed']?.({ tree_changed: false });
    await vi.runAllTimersAsync();
    expect(loadTree).toHaveBeenCalledTimes(1);
  });

  it('leaves the tree alone when the sync changed nothing it shows', () => {
    install();
    handlers['sync-completed']?.({
      report: {},
      notes_pulled_ids: ['note_1'],
      assets_pulled_ids: [],
      tree_changed: false
    });
    expect(loadTree).not.toHaveBeenCalled();
  });

  it('leaves the reload to a sync that reloads when it ends', () => {
    install();
    let orElse!: () => void;
    reloadFollows.mockImplementationOnce((reload) => {
      orElse = reload;
      return true;
    });
    handlers['sync-completed']?.({
      report: {},
      notes_pulled_ids: ['note_1'],
      assets_pulled_ids: [],
      tree_changed: true
    });
    expect(loadTree).not.toHaveBeenCalled();

    // That sync failed, in a window hidden by now.
    setVisibility('hidden');
    orElse();
    expect(loadTree).not.toHaveBeenCalled();
    setVisibility('visible');
    expect(loadTree).toHaveBeenCalledTimes(1);
  });

  it('waits until the window is seen again, then reloads once', () => {
    install();
    setVisibility('hidden');
    const sync = {
      report: {},
      notes_pulled_ids: [],
      assets_pulled_ids: [],
      tree_changed: true
    };
    handlers['sync-completed']?.(sync);
    handlers['sync-completed']?.(sync);
    expect(loadTree).not.toHaveBeenCalled();

    setVisibility('visible');
    expect(loadTree).toHaveBeenCalledTimes(1);

    setVisibility('hidden');
    setVisibility('visible');
    expect(loadTree).toHaveBeenCalledTimes(1);
  });

  it('is a no-op outside Tauri', () => {
    isTauri.mockReturnValue(false);
    const teardown = install();
    expect(listen).not.toHaveBeenCalled();
    teardown();
  });

  it('applies a rename or save another window announced', () => {
    install();
    const change = { id: 'note_1', title: 'New', modified: '2026-11-05' };
    handlers['note-summary-changed']?.(change);
    expect(applyNoteChange).toHaveBeenCalledWith(change);
    expect(loadTree).not.toHaveBeenCalled();
  });

  it('stops refreshing after teardown', async () => {
    const teardown = install();
    teardown();
    await Promise.resolve();
    expect(handlers['sync-completed']).toBeUndefined();
    expect(handlers['note-summary-changed']).toBeUndefined();
  });

  describe('while a sync still brings notes', () => {
    const pulled = () => handlers['tree-pulled']?.(true);
    const completed = () =>
      handlers['sync-completed']?.({
        report: {},
        notes_pulled_ids: [],
        assets_pulled_ids: [],
        tree_changed: true
      });
    beforeEach(() => {
      vi.useFakeTimers({
        toFake: ['setTimeout', 'clearTimeout', 'performance']
      });
    });

    it('reloads now and then, not for every batch', async () => {
      install();
      for (let i = 0; i < 50; i += 1) pulled();
      expect(loadTree).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1_000);
      expect(loadTree).toHaveBeenCalledTimes(1);

      for (let i = 0; i < 50; i += 1) pulled();
      await vi.advanceTimersByTimeAsync(1_999);
      expect(loadTree).toHaveBeenCalledTimes(1);
      await vi.advanceTimersByTimeAsync(1);
      expect(loadTree).toHaveBeenCalledTimes(2);

      // Nothing more came.
      await vi.advanceTimersByTimeAsync(60_000);
      expect(loadTree).toHaveBeenCalledTimes(2);
      completed();
      expect(loadTree).toHaveBeenCalledTimes(3);
    });

    it.each([
      [200, 4_000],
      [5_000, 10_000]
    ])('after a load of %i ms waits %i ms', async (load, gap) => {
      install();
      loadTree.mockImplementationOnce(
        () => new Promise((resolve) => setTimeout(resolve, load))
      );
      pulled();
      await vi.advanceTimersByTimeAsync(1_000);
      pulled();
      await vi.advanceTimersByTimeAsync(load + gap - 1);
      expect(loadTree).toHaveBeenCalledTimes(1);
      await vi.advanceTimersByTimeAsync(1);
      expect(loadTree).toHaveBeenCalledTimes(2);
    });

    it('reloads a short sync once, at its end', async () => {
      install();
      pulled();
      await vi.advanceTimersByTimeAsync(999);
      completed();
      await vi.advanceTimersByTimeAsync(60_000);
      expect(loadTree).toHaveBeenCalledTimes(1);
    });

    it('waits for the end once rows are out of their place', async () => {
      install();
      pulled();
      handlers['tree-pulled'](false);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(loadTree).not.toHaveBeenCalled();
      completed();
      expect(loadTree).toHaveBeenCalledTimes(1);
    });

    it('shows what came when the sync fails', async () => {
      install();
      pulled();
      await vi.advanceTimersByTimeAsync(60_000);
      expect(loadTree).toHaveBeenCalledTimes(1);
    });

    it('stays out of the way while the user types or drags', async () => {
      install();
      pulled();
      for (const type of ['keydown', 'dragover', 'wheel', 'keydown']) {
        await vi.advanceTimersByTimeAsync(900);
        document.body.dispatchEvent(new Event(type, { bubbles: true }));
      }
      await vi.advanceTimersByTimeAsync(999);
      expect(loadTree).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1);
      expect(loadTree).toHaveBeenCalledTimes(1);
    });

    it('leaves a hidden window alone until it is shown', async () => {
      install();
      setVisibility('hidden');
      for (let i = 0; i < 5; i += 1) {
        pulled();
        await vi.advanceTimersByTimeAsync(5_000);
      }
      completed();
      expect(loadTree).not.toHaveBeenCalled();
      setVisibility('visible');
      expect(loadTree).toHaveBeenCalledTimes(1);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(loadTree).toHaveBeenCalledTimes(1);
    });

    it('leaves a window alone that is shown while rows are out of their place', async () => {
      install();
      setVisibility('hidden');
      pulled();
      await vi.advanceTimersByTimeAsync(5_000);
      handlers['tree-pulled'](false);
      setVisibility('visible');
      await vi.advanceTimersByTimeAsync(60_000);
      expect(loadTree).not.toHaveBeenCalled();
      pulled();
      await vi.advanceTimersByTimeAsync(1_000);
      expect(loadTree).toHaveBeenCalledTimes(1);
    });

    it('serves a window that opens in the middle', async () => {
      pulled();
      install();
      await vi.advanceTimersByTimeAsync(5_000);
      expect(loadTree).not.toHaveBeenCalled();
      pulled();
      await vi.advanceTimersByTimeAsync(1_000);
      expect(loadTree).toHaveBeenCalledTimes(1);
      completed();
      expect(loadTree).toHaveBeenCalledTimes(2);
    });
  });
});
