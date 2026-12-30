import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => mocks.invoke(...args)
}));

import * as Y from 'yjs';
import { heldBy } from '$lib/sync/held-state';
import {
  endUndoForNote,
  handOverUndoHistories,
  KEPT_UNDO_LIMIT,
  onHibernate,
  retainUndoOnUnload,
  stashRetainedUndoForNote,
  takeRetainedUndo
} from './retained-undo';

const text = new Y.Doc();
text.getText('body').insert(0, 'text');
const note = { yrs_state: [...Y.encodeStateAsUpdate(text)] };
const held = heldBy(text);
/** An editor of that note with this history. */
const had = (history: unknown) => () => ({ history, held });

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
    const release = retainUndoOnUnload('markdown:a', had({ done: 1 }));
    await handOverUndoHistories();
    release();
    // That unload was cancelled; the editor has closed since.
    await handOverUndoHistories();

    const handed = mocks.invoke.mock.calls
      .filter(([command]) => command === 'retain_undo_history')
      .map(([, args]) => (args as { history: string }).history);
    expect(handed.map((text) => JSON.parse(text))).toEqual([
      { 'markdown:a': { history: { done: 1 }, held } },
      {}
    ]);
  });

  it("keeps a browser tab's histories for the reload after a discard", async () => {
    let written!: () => void;
    const wrote = new Promise<void>((resolve) => (written = resolve));
    browserTab(() => written());
    const tab = await import('./retained-undo');
    const stop = tab.retainUndoWhileHidden();
    tab.retainUndoOnUnload('markdown:a', had({ done: 1 }));
    hideTab();
    await wrote;
    stop();

    vi.resetModules();
    const reloaded = await import('./retained-undo');
    expect(await reloaded.takeRetainedUndo('markdown:a', note)).toEqual({
      done: 1
    });
  });

  it('leaves the history to the next editor when one closes while loading', async () => {
    const items = browserTab(() => {});
    items.set(
      'mindstream:undo-history',
      JSON.stringify({ 'markdown:a': had('kept')() })
    );
    const tab = await import('./retained-undo');
    let open = true;
    const closed = tab.takeRetainedUndo('markdown:a', note, () => open);
    open = false;
    expect(await closed).toBeNull();
    expect(await tab.takeRetainedUndo('markdown:a', note)).toBe('kept');
  });

  it('drops the last handoff when the new one does not fit', async () => {
    const items = browserTab(() => {
      throw new DOMException('full', 'QuotaExceededError');
    });
    items.set('mindstream:undo-history', '{"markdown:a":{"done":1}}');
    const tab = await import('./retained-undo');
    const stop = tab.retainUndoWhileHidden();
    tab.retainUndoOnUnload('markdown:a', had({ done: 2 }));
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
      if (value.length > 400) throw new DOMException('', 'QuotaExceededError');
      written();
    });
    const tab = await import('./retained-undo');
    const stop = tab.retainUndoWhileHidden();
    tab.retainUndoOnUnload('markdown:long', had({ done: 'x'.repeat(900) }));
    tab.retainUndoOnUnload('markdown:a', had({ done: 1 }));
    tab.retainUndoOnUnload('markdown:half', had({ done: 'x'.repeat(250) }));
    tab.retainUndoOnUnload('markdown:b', had({ done: 2 }));
    hideTab();
    await wrote;
    stop();
    expect(JSON.parse(items.get('mindstream:undo-history')!)).toEqual({
      'markdown:a': { history: { done: 1 }, held },
      'markdown:b': { history: { done: 2 }, held }
    });
  });

  it('stashes and restores undo history in memory across tab hibernation', async () => {
    const release = retainUndoOnUnload('markdown:hibernated', had({ done: 3 }));
    stashRetainedUndoForNote('hibernated');
    release();

    const take = () => takeRetainedUndo('markdown:hibernated', note);
    expect(await take()).toEqual({ done: 3 });
    expect(await take()).toBeNull();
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

  it('drops the history of a note that was replaced', async () => {
    const release = retainUndoOnUnload('markdown:replaced', had({ done: 5 }));
    stashRetainedUndoForNote('replaced');
    release();
    const other = new Y.Doc();
    other.getText('body').insert(0, 'text');

    expect(
      await takeRetainedUndo('markdown:replaced', {
        yrs_state: [...Y.encodeStateAsUpdate(other)]
      })
    ).toBeNull();
  });

  it('drops the oldest histories over the limit', async () => {
    const long = 'x'.repeat(KEPT_UNDO_LIMIT * 0.4);
    for (const id of ['first', 'second', 'third']) {
      const release = retainUndoOnUnload(`markdown:${id}`, had(long));
      stashRetainedUndoForNote(id);
      release();
    }
    expect(await takeRetainedUndo('markdown:first', note)).toBeNull();
    expect(await takeRetainedUndo('markdown:second', note)).toBe(long);
    expect(await takeRetainedUndo('markdown:third', note)).toBe(long);
  });

  it('hands over no more than the limit', async () => {
    const long = 'x'.repeat(KEPT_UNDO_LIMIT * 0.6);
    const releases = ['first', 'second'].map((id) =>
      retainUndoOnUnload(`markdown:${id}`, had(long))
    );
    await handOverUndoHistories();
    for (const release of releases) release();
    const [, { history }] = mocks.invoke.mock.lastCall as [
      string,
      { history: string }
    ];
    expect(Object.keys(JSON.parse(history))).toEqual(['markdown:second']);
  });

  it('ends a history when its tab is closed', async () => {
    const release = retainUndoOnUnload('pdf:closed', had({ done: 4 }));
    stashRetainedUndoForNote('closed');
    release();
    endUndoForNote('closed');

    expect(await takeRetainedUndo('pdf:closed', note)).toBeNull();
  });

  it('ends a history from before a reload when its tab is closed unseen', async () => {
    const items = browserTab(() => {});
    items.set(
      'mindstream:undo-history',
      JSON.stringify({ 'pdf:unseen': { history: { done: 6 }, held } })
    );
    const tab = await import('./retained-undo');
    tab.endUndoForNote('unseen');

    expect(await tab.takeRetainedUndo('pdf:unseen', note)).toBeNull();
  });
});
