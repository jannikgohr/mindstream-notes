import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => mocks.invoke(...args)
}));

import {
  dropStashedUndoForNote,
  handOverUndoHistories,
  onHibernate,
  retainUndoOnUnload,
  stashRetainedUndoForNote,
  takeRetainedUndo
} from './retained-undo';

/** A browser tab with its own sessionStorage, and a fresh module graph. */
function browserTab(onSet: (key: string, value: string) => void) {
  Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
  vi.resetModules();
  const items = new Map<string, string>();
  vi.stubGlobal('sessionStorage', {
    getItem: (key: string) => items.get(key) ?? null,
    setItem: (key: string, value: string) => {
      onSet(key, value);
      items.set(key, value);
    },
    removeItem: (key: string) => items.delete(key)
  });
  return items;
}

function hideTab() {
  vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden');
  document.dispatchEvent(new Event('visibilitychange'));
}

describe('retained undo', () => {
  beforeEach(() => {
    Object.assign(window, { __TAURI_INTERNALS__: {} });
    mocks.invoke.mockImplementation(async () => null);
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('replaces the last handoff even when nothing is left to keep', async () => {
    const release = retainUndoOnUnload('markdown:a', () => ({ done: 1 }));
    await handOverUndoHistories();
    release();
    // That unload was cancelled; the editor has closed since.
    await handOverUndoHistories();

    const handed = mocks.invoke.mock.calls
      .filter(([command]) => command === 'retain_undo_history')
      .map(([, args]) => (args as { history: string }).history);
    expect(handed).toEqual(['{"markdown:a":{"done":1}}', '{}']);
  });

  it("keeps a browser tab's histories for the reload after a discard", async () => {
    let written!: () => void;
    const wrote = new Promise<void>((resolve) => (written = resolve));
    const items = browserTab(() => written());
    const tab = await import('./retained-undo');
    const stop = tab.retainUndoWhileHidden();
    tab.retainUndoOnUnload('markdown:a', () => ({ done: 1 }));
    hideTab();
    await wrote;
    stop();
    expect(items.get('mindstream:undo-history')).toBe(
      '{"markdown:a":{"done":1}}'
    );

    vi.resetModules();
    const reloaded = await import('./retained-undo');
    expect(await reloaded.takeRetainedUndo('markdown:a')).toEqual({ done: 1 });
  });

  it('drops the last handoff when the new one does not fit', async () => {
    const items = browserTab(() => {
      throw new DOMException('full', 'QuotaExceededError');
    });
    items.set('mindstream:undo-history', '{"markdown:a":{"done":1}}');
    const tab = await import('./retained-undo');
    const stop = tab.retainUndoWhileHidden();
    tab.retainUndoOnUnload('markdown:a', () => ({ done: 2 }));
    const warned = new Promise<void>((resolve) =>
      vi.spyOn(console, 'warn').mockImplementationOnce(() => resolve())
    );
    hideTab();
    await warned;
    stop();
    expect(items.has('mindstream:undo-history')).toBe(false);
  });

  it('leaves out the longest histories when they do not all fit', async () => {
    let written!: () => void;
    const wrote = new Promise<void>((resolve) => (written = resolve));
    const items = browserTab((_key, value) => {
      if (value.length > 100) throw new DOMException('', 'QuotaExceededError');
      written();
    });
    const tab = await import('./retained-undo');
    const stop = tab.retainUndoWhileHidden();
    tab.retainUndoOnUnload('markdown:long', () => ({ done: 'x'.repeat(200) }));
    tab.retainUndoOnUnload('markdown:a', () => ({ done: 1 }));
    tab.retainUndoOnUnload('markdown:half', () => ({ done: 'x'.repeat(70) }));
    tab.retainUndoOnUnload('markdown:b', () => ({ done: 2 }));
    hideTab();
    await wrote;
    stop();
    expect(JSON.parse(items.get('mindstream:undo-history')!)).toEqual({
      'markdown:a': { done: 1 },
      'markdown:b': { done: 2 }
    });
  });

  it('stashes and restores undo history in memory across tab hibernation', async () => {
    const release = retainUndoOnUnload('markdown:hibernated', () => ({
      done: 3
    }));
    stashRetainedUndoForNote('hibernated');
    release();

    expect(await takeRetainedUndo('markdown:hibernated')).toEqual({ done: 3 });
    expect(await takeRetainedUndo('markdown:hibernated')).toBeNull();
  });

  it("tells only the hibernating note's editors, while they are registered", () => {
    const calls: string[] = [];
    const release = onHibernate('h1', () => calls.push('h1'));
    onHibernate('h2', () => calls.push('h2'))();
    stashRetainedUndoForNote('h1');
    stashRetainedUndoForNote('h2');
    release();
    stashRetainedUndoForNote('h1');

    expect(calls).toEqual(['h1']);
  });

  it('drops stashed undo history when a hibernated tab is closed', async () => {
    const release = retainUndoOnUnload('pdf:closed', () => ({ done: 4 }));
    stashRetainedUndoForNote('closed');
    release();
    dropStashedUndoForNote('closed');

    expect(await takeRetainedUndo('pdf:closed')).toBeNull();
  });
});
