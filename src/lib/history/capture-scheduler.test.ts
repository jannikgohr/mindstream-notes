import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const captureCurrentNoteVersion =
  vi.fn<(noteId: string, action: string) => Promise<boolean>>();
const captureNoteVersion =
  vi.fn<
    (
      noteId: string,
      noteKind: string,
      action: string,
      snapshot: string
    ) => Promise<boolean>
  >();
/** The origin each capture was made with, in order. */
const origins: string[] = [];
const bumpNoteHistory = vi.fn<(noteId: string) => void>();
const getSettingValue = vi.fn<(key: string) => unknown>();
const pushToast = vi.fn<(message: string) => void>();

vi.mock('$lib/api/history', () => ({
  captureCurrentNoteVersion: (
    noteId: string,
    action: string,
    _ref: string | null,
    origin: string
  ) => {
    origins.push(origin);
    return captureCurrentNoteVersion(noteId, action);
  },
  captureNoteVersion: (
    noteId: string,
    noteKind: string,
    action: string,
    snapshot: string,
    _ref: string | null,
    origin: string
  ) => {
    origins.push(origin);
    return captureNoteVersion(noteId, noteKind, action, snapshot);
  }
}));
vi.mock('$lib/stores/note-history-bridge.svelte', () => ({
  bumpNoteHistory: (noteId: string) => bumpNoteHistory(noteId)
}));
vi.mock('$lib/settings/store.svelte', () => ({
  getSettingValue: (key: string) => getSettingValue(key)
}));

vi.mock('$lib/components/toast.svelte', async (importOriginal) => ({
  ...(await importOriginal<typeof import('$lib/components/toast.svelte')>()),
  pushToast: (message: string) => pushToast(message)
}));
vi.mock('$lib/settings/i18n.svelte', () => ({ tUi: (key: string) => key }));

const { HISTORY_IDLE_DEFAULT_S, createHistoryCapture, historyIdleMs } =
  await import('./capture-scheduler');
const { toasts } = await import('$lib/components/toast.svelte');

function make(overrides: Partial<Parameters<typeof createHistoryCapture>[0]>) {
  return createHistoryCapture({
    noteId: () => 'note-1',
    label: 'Test',
    isTrashed: () => false,
    isReady: () => true,
    mode: 'debounce',
    snapshotNowRequiresDirty: true,
    ...overrides
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  captureCurrentNoteVersion.mockReset().mockResolvedValue(true);
  captureNoteVersion.mockReset().mockResolvedValue(true);
  bumpNoteHistory.mockReset();
  pushToast.mockReset();
  origins.length = 0;
  getSettingValue.mockReset().mockReturnValue(undefined);
});

afterEach(() => {
  vi.useRealTimers();
});

describe('historyIdleMs', () => {
  it('falls back to the default when the setting is absent or invalid', () => {
    for (const value of [undefined, 'abc', 0, -5]) {
      getSettingValue.mockReturnValue(value);
      expect(historyIdleMs()).toBe(HISTORY_IDLE_DEFAULT_S * 1000);
    }
  });

  it('uses the configured number of seconds', () => {
    getSettingValue.mockReturnValue(30);
    expect(historyIdleMs()).toBe(30_000);
  });
});

describe('scheduling', () => {
  it('captures once the idle delay elapses', async () => {
    const history = make({});
    history.schedule();

    expect(captureCurrentNoteVersion).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(HISTORY_IDLE_DEFAULT_S * 1000);

    expect(captureCurrentNoteVersion).toHaveBeenCalledWith('note-1', 'edited');
    expect(bumpNoteHistory).toHaveBeenCalledWith('note-1');
  });

  it('does not bump history when no version was created', async () => {
    captureCurrentNoteVersion.mockResolvedValue(false);
    const history = make({});
    history.schedule();
    await vi.advanceTimersByTimeAsync(HISTORY_IDLE_DEFAULT_S * 1000);

    expect(bumpNoteHistory).not.toHaveBeenCalled();
  });

  it('never captures for a trashed note', async () => {
    const history = make({ isTrashed: () => true });
    history.schedule();
    await vi.advanceTimersByTimeAsync(HISTORY_IDLE_DEFAULT_S * 1000);

    expect(captureCurrentNoteVersion).not.toHaveBeenCalled();
  });

  it('waits until the doc is ready', async () => {
    const history = make({ isReady: () => false });
    history.schedule();
    await vi.advanceTimersByTimeAsync(HISTORY_IDLE_DEFAULT_S * 1000);

    expect(captureCurrentNoteVersion).not.toHaveBeenCalled();
  });

  it('reads the note id when the capture fires, not when it was armed', async () => {
    let noteId = 'first';
    const history = make({ noteId: () => noteId });
    history.schedule();
    noteId = 'second';
    await vi.advanceTimersByTimeAsync(HISTORY_IDLE_DEFAULT_S * 1000);

    expect(captureCurrentNoteVersion).toHaveBeenCalledWith('second', 'edited');
  });

  it('survives a failing capture', async () => {
    captureCurrentNoteVersion.mockRejectedValue(new Error('offline'));
    const history = make({});
    history.schedule();

    await expect(
      vi.advanceTimersByTimeAsync(HISTORY_IDLE_DEFAULT_S * 1000)
    ).resolves.not.toThrow();
    expect(bumpNoteHistory).not.toHaveBeenCalled();
  });
});

describe('what a version holds', () => {
  it('saves what is still waiting before it stores the version', async () => {
    const log: string[] = [];
    captureCurrentNoteVersion.mockImplementation(async () => {
      log.push('version');
      return true;
    });
    const history = make({ save: async () => void log.push('save') });
    history.schedule();
    await history.snapshotNow();
    history.schedule();
    await vi.advanceTimersByTimeAsync(HISTORY_IDLE_DEFAULT_S * 1000);
    expect(log).toEqual(['save', 'version', 'save', 'version']);
  });

  it('leaves an edit made during that save to the next version', async () => {
    let saved = () => {};
    const history = make({
      save: () => new Promise<void>((resolve) => (saved = resolve))
    });
    history.schedule('remote');
    const captured = history.snapshotNow();
    history.schedule();
    saved();
    await captured;
    expect(history.dirty).toBe(true);
    history.close(Promise.resolve());
    await vi.advanceTimersByTimeAsync(0);
    expect(origins).toEqual(['remote', 'local']);
  });

  it('stores what is saved when a save fails, and the rest on closing', async () => {
    const history = make({ save: () => Promise.reject(new Error('picture')) });
    history.schedule('remote');
    await history.snapshotNow();
    expect(captureCurrentNoteVersion).toHaveBeenCalledTimes(1);
    history.close(Promise.resolve());
    await vi.advanceTimersByTimeAsync(0);
    expect(origins).toEqual(['remote', 'remote']);
  });

  it('stores on closing what an earlier capture could not', async () => {
    captureCurrentNoteVersion.mockRejectedValueOnce(new Error('disk full'));
    const history = make({});
    history.schedule('remote');
    await vi.advanceTimersByTimeAsync(HISTORY_IDLE_DEFAULT_S * 1000);
    history.close(Promise.resolve());
    await vi.advanceTimersByTimeAsync(0);
    expect(origins).toEqual(['remote', 'remote']);
    expect(captureCurrentNoteVersion).toHaveBeenCalledTimes(2);
  });
});

describe('debounce mode', () => {
  it('restarts the timer on every edit', async () => {
    getSettingValue.mockReturnValue(10);
    const history = make({ mode: 'debounce' });

    history.schedule();
    await vi.advanceTimersByTimeAsync(6000);
    history.schedule();
    await vi.advanceTimersByTimeAsync(6000);

    // The second edit pushed the deadline out, so 12s in nothing has fired.
    expect(captureCurrentNoteVersion).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(4000);
    expect(captureCurrentNoteVersion).toHaveBeenCalledTimes(1);
  });
});

describe('deadline mode', () => {
  it('keeps the original deadline when further edits arrive', async () => {
    getSettingValue.mockReturnValue(10);
    const history = make({ mode: 'deadline' });

    history.schedule();
    await vi.advanceTimersByTimeAsync(6000);
    history.schedule();
    await vi.advanceTimersByTimeAsync(4000);

    // Fires 10s after the *first* edit, regardless of the second.
    expect(captureCurrentNoteVersion).toHaveBeenCalledTimes(1);
  });
});

describe('capture', () => {
  it('skips an edited capture when nothing changed', async () => {
    const history = make({});
    await history.capture('edited');
    expect(captureCurrentNoteVersion).not.toHaveBeenCalled();
  });

  it('always runs an explicit action', async () => {
    const history = make({});
    await history.capture('created');
    expect(captureCurrentNoteVersion).toHaveBeenCalledWith('note-1', 'created');
  });

  it('clears the dirty flag so a second edited capture no-ops', async () => {
    const history = make({});
    history.schedule();
    expect(history.dirty).toBe(true);

    await history.capture('edited');
    expect(history.dirty).toBe(false);

    await history.capture('edited');
    expect(captureCurrentNoteVersion).toHaveBeenCalledTimes(1);
  });
});

describe('origin', () => {
  it('marks a capture of peer or sync changes alone as remote', async () => {
    const history = make({});
    history.schedule('remote');
    await history.capture('edited');
    expect(origins).toEqual(['remote']);
  });

  it('counts a capture as local once an edit here is among its changes', async () => {
    const history = make({});
    history.schedule('remote');
    history.schedule();
    history.schedule('remote');
    await history.capture('edited');
    history.schedule('remote');
    await history.capture('edited');
    expect(origins).toEqual(['local', 'remote']);
  });

  it('keeps explicit actions and baselines local', async () => {
    const history = make({});
    history.schedule('remote');
    await history.capture('reverted');
    await history.baseline();
    expect(origins).toEqual(['local', 'local']);
  });
});

describe('explicit body snapshot', () => {
  it('captures the provided text via captureNoteVersion when snapshot+noteKind are set', async () => {
    let text = 'first';
    const history = make({
      snapshot: () => text,
      noteKind: () => 'plugin.com.mindstream.typst.document' as never
    });
    history.schedule();
    text = 'second';
    await vi.advanceTimersByTimeAsync(HISTORY_IDLE_DEFAULT_S * 1000);

    // The snapshot text is read when the capture fires, not when it was armed.
    expect(captureNoteVersion).toHaveBeenCalledWith(
      'note-1',
      'plugin.com.mindstream.typst.document',
      'edited',
      'second'
    );
    expect(captureCurrentNoteVersion).not.toHaveBeenCalled();
    expect(bumpNoteHistory).toHaveBeenCalledWith('note-1');
  });

  it('stores the text a closed editor had', async () => {
    let text = 'typed last';
    const history = make({
      snapshot: () => text,
      noteKind: () => 'plugin.com.mindstream.typst.document' as never
    });
    history.schedule();
    history.close(Promise.resolve());
    text = '';
    await vi.advanceTimersByTimeAsync(0);
    expect(captureNoteVersion.mock.calls).toEqual([
      ['note-1', 'plugin.com.mindstream.typst.document', 'edited', 'typed last']
    ]);
    expect(captureCurrentNoteVersion).not.toHaveBeenCalled();
  });

  it('falls back to captureCurrentNoteVersion when no snapshot is provided', async () => {
    const history = make({});
    await history.capture('created');
    expect(captureCurrentNoteVersion).toHaveBeenCalledWith('note-1', 'created');
    expect(captureNoteVersion).not.toHaveBeenCalled();
  });
});

describe('baseline', () => {
  it('captures on a clean note, unlike a plain edited capture', async () => {
    const history = make({});
    await history.capture('edited');
    expect(captureCurrentNoteVersion).not.toHaveBeenCalled();

    await history.baseline();
    expect(captureCurrentNoteVersion).toHaveBeenCalledWith('note-1', 'edited');
  });

  it('still respects readiness', async () => {
    const history = make({ isReady: () => false });
    await history.baseline();
    expect(captureCurrentNoteVersion).not.toHaveBeenCalled();
  });

  it('uses the explicit body snapshot when provided', async () => {
    const history = make({
      snapshot: () => 'hello',
      noteKind: () => 'plugin.com.mindstream.typst.document' as never
    });
    await history.baseline();
    expect(captureNoteVersion).toHaveBeenCalledWith(
      'note-1',
      'plugin.com.mindstream.typst.document',
      'edited',
      'hello'
    );
  });
});

describe('snapshotNow', () => {
  it('captures immediately and disarms the pending timer', async () => {
    const history = make({});
    history.schedule();

    await history.snapshotNow();
    expect(captureCurrentNoteVersion).toHaveBeenCalledTimes(1);

    await vi.advanceTimersByTimeAsync(HISTORY_IDLE_DEFAULT_S * 1000);
    expect(captureCurrentNoteVersion).toHaveBeenCalledTimes(1);
  });

  it('no-ops on a clean note when the caller asks it to', async () => {
    const history = make({ snapshotNowRequiresDirty: true });
    await history.snapshotNow();
    expect(captureCurrentNoteVersion).not.toHaveBeenCalled();
  });

  it('still no-ops on a clean note via the dirty guard in capture', async () => {
    const history = make({ snapshotNowRequiresDirty: false });
    await history.snapshotNow();
    expect(captureCurrentNoteVersion).not.toHaveBeenCalled();
  });
});

describe('captureThenClear', () => {
  /** An editor whose note is a string, and what happened to it in order. */
  function editor(overrides: Parameters<typeof make>[0] = {}) {
    const log: string[] = [];
    const state = { note: 'strokes', closed: false };
    captureCurrentNoteVersion.mockImplementation(async () => {
      log.push('version');
      return true;
    });
    captureNoteVersion.mockImplementation(async (_id, _kind, _action, body) => {
      log.push(`version of ${body}`);
      return true;
    });
    const note = {
      noteKind: 'ink' as const,
      snapshot: () => state.note,
      save: vi.fn(async () => void log.push('save'))
    };
    const clear = () => {
      if (state.closed) return false;
      log.push(`clear ${state.note}`);
      state.note = '';
      return true;
    };
    const history = make(overrides);
    return {
      log,
      state,
      note,
      history,
      run: () => history.captureThenClear(note, clear)
    };
  }

  beforeEach(() => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
  });

  it('saves and keeps a version before it clears', async () => {
    const { log, history, run } = editor();
    history.schedule();
    await run();
    expect(log).toEqual(['save', 'version', 'clear strokes']);
    expect(bumpNoteHistory).toHaveBeenCalledWith('note-1');

    // The idle timer of the kept edits is gone.
    await vi.advanceTimersByTimeAsync(HISTORY_IDLE_DEFAULT_S * 1000);
    expect(captureCurrentNoteVersion).toHaveBeenCalledTimes(1);
  });

  it.each(['save', 'version'])(
    'clears nothing and says so when the %s fails',
    async (step) => {
      const { state, note, history, run } = editor();
      if (step === 'save') note.save.mockRejectedValue(new Error('disk full'));
      else captureCurrentNoteVersion.mockRejectedValue(new Error('disk full'));
      await run();
      expect(state.note).toBe('strokes');
      expect(pushToast.mock.calls).toEqual([['history.checkpointFailed']]);
      // The edits are still in no version.
      expect(history.dirty).toBe(true);
    }
  );

  it('says that it is still saving the version of a large note', async () => {
    const { log, run } = editor();
    let stored = (_kept: boolean) => {};
    captureCurrentNoteVersion.mockReturnValue(
      new Promise((resolve) => (stored = resolve))
    );
    const cleared = run();
    await vi.advanceTimersByTimeAsync(400);
    expect(toasts.items).toEqual([]);
    await vi.advanceTimersByTimeAsync(200);
    expect(toasts.items.map((toast) => toast.message)).toEqual([
      'history.clear.running'
    ]);
    expect(log).toEqual(['save']);

    stored(true);
    await cleared;
    await vi.advanceTimersByTimeAsync(200);
    expect(toasts.items).toEqual([]);
    expect(log).toEqual(['save', 'clear strokes']);
  });

  it('keeps what came in while the version was stored', async () => {
    const { log, state, run } = editor();
    captureCurrentNoteVersion.mockImplementation(async () => {
      state.note = 'strokes and one more';
      return true;
    });
    await run();
    expect(log).toEqual([
      'save',
      'clear strokes and one more',
      'version of strokes and one more'
    ]);

    captureNoteVersion.mockRejectedValue(new Error('disk full'));
    state.note = 'strokes';
    await run();
    expect(pushToast.mock.calls).toEqual([['history.lateCheckpointFailed']]);
  });

  it('keeps a stroke that was undone while the note was saved', async () => {
    const { log, state, note, run } = editor();
    note.save.mockImplementation(async () => {
      state.note = 'fewer strokes';
    });
    await run();
    expect(log).toEqual([
      'version of strokes',
      'clear fewer strokes',
      'version of fewer strokes'
    ]);
  });

  it('leaves a note alone that was closed or trashed meanwhile', async () => {
    let trashed = false;
    const { log, state, run } = editor({ isTrashed: () => trashed });
    captureCurrentNoteVersion.mockImplementation(async () => {
      trashed = true;
      return true;
    });
    await run();
    trashed = false;
    captureCurrentNoteVersion.mockImplementation(async () => {
      state.closed = true;
      state.note = '';
      return true;
    });
    await run();
    expect(log).toEqual(['save', 'save']);
    expect(pushToast).not.toHaveBeenCalled();
  });
});

describe('cancel', () => {
  it('stores a last version once the last save of a closed note is made', async () => {
    let open: string | null = 'note-1';
    const history = make({
      noteId: () => open ?? 'note-2',
      isReady: () => open !== null
    });
    history.close(Promise.resolve());
    await vi.advanceTimersByTimeAsync(0);
    expect(captureCurrentNoteVersion).not.toHaveBeenCalled();

    history.schedule('remote');
    let saved = () => {};
    history.close(new Promise<void>((resolve) => (saved = resolve)));
    open = null;
    await vi.advanceTimersByTimeAsync(historyIdleMs());
    expect(captureCurrentNoteVersion).not.toHaveBeenCalled();
    saved();
    await vi.advanceTimersByTimeAsync(0);
    expect(captureCurrentNoteVersion.mock.calls).toEqual([
      ['note-1', 'edited']
    ]);
    expect(origins.at(-1)).toBe('remote');
    expect(bumpNoteHistory).toHaveBeenCalledWith('note-1');
  });

  it('drops a pending capture', async () => {
    const history = make({});
    history.schedule();
    history.cancel();

    await vi.advanceTimersByTimeAsync(HISTORY_IDLE_DEFAULT_S * 1000);
    expect(captureCurrentNoteVersion).not.toHaveBeenCalled();
    // The note is still dirty, so a teardown flush can pick it up.
    expect(history.dirty).toBe(true);
  });
});
