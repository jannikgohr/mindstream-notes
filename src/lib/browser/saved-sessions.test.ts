import { describe, expect, it, vi } from 'vitest';
import type { SavedSession } from './credentials';
import { createSavedSessions, type SessionStore } from './saved-sessions';

const session: SavedSession = {
  username: 'ana',
  serverUrl: 'https://notes.example',
  blob: 'b',
  secret: 's'
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

/** A session store whose first write waits until the test lets it through,
 *  and a log of what reached the store and the server. */
function fakeStore() {
  const kept = new Map<string, SavedSession>();
  const log: string[] = [];
  const writing = deferred<() => void>();
  const store: SessionStore = {
    async remember(vault, value) {
      const gate = deferred<void>();
      writing.resolve(() => gate.resolve());
      await gate.promise;
      kept.set(vault, value);
      log.push('remember');
    },
    async recall(vault) {
      return kept.get(vault) ?? null;
    },
    async forget(vault) {
      kept.delete(vault);
      log.push('forget');
    }
  };
  const server = (command: string) => async () => {
    log.push(command);
    return session;
  };
  return { store, kept, log, server, writing: writing.promise };
}

describe('saved sign-in', () => {
  it('keeps no session when sign-out starts while sign-in is still saving it', async () => {
    const { store, kept, log, server, writing } = fakeStore();
    const saved = createSavedSessions(store);
    const signedIn = saved.signIn('v', server('login'), (s) => s, true);
    const finishWrite = await writing;
    const forgotten = saved.signOut('v', server('logout'));
    finishWrite();
    expect((await signedIn).remembered).toBe(true);
    expect(await forgotten).toBe(true);
    expect(kept.has('v')).toBe(false);
    expect(log).toEqual(['login', 'remember', 'forget', 'logout']);
  });

  it('reaches the server in the order the commands were issued', async () => {
    const { store, log, server } = fakeStore();
    store.forget = async () => {
      log.push('forget');
    };
    store.remember = async () => {
      log.push('remember');
    };
    const saved = createSavedSessions(store);
    const out = saved.signOut('v', server('logout'));
    const back = saved.signIn('v', server('login'), (s) => s, true);
    await Promise.all([out, back]);
    expect(log).toEqual(['forget', 'logout', 'login', 'remember']);
  });

  it('says so when the saved sign-in could not be removed', async () => {
    const { store, server } = fakeStore();
    store.forget = async () => {
      throw new DOMException('quota', 'UnknownError');
    };
    expect(
      await createSavedSessions(store).signOut('v', server('logout'))
    ).toBe(false);
  });

  it('saves nothing for a sign-in that failed, and goes on with the next', async () => {
    const { store, kept } = fakeStore();
    store.remember = async (vault, value) => {
      kept.set(vault, value);
    };
    const saved = createSavedSessions(store);
    await expect(
      saved.signIn(
        'v',
        async () => {
          throw new Error('no');
        },
        () => session,
        true
      )
    ).rejects.toThrow('no');
    expect(kept.has('v')).toBe(false);
    await saved.signIn(
      'v',
      async () => session,
      (s) => s,
      true
    );
    expect(kept.get('v')).toEqual(session);
  });

  it('keeps a newer sign-in when an older sync finds its session ended', async () => {
    const { store, kept } = fakeStore();
    store.remember = async (vault, value) => {
      kept.set(vault, value);
    };
    const saved = createSavedSessions(store);
    const mark = await saved.mark();
    await saved.signIn(
      'v',
      async () => session,
      (s) => s,
      true
    );
    expect(await saved.ended('v', mark)).toBe(false);
    expect(kept.get('v')).toEqual(session);
    expect(await saved.ended('v', await saved.mark())).toBe(true);
    expect(kept.has('v')).toBe(false);
  });

  it('starts a sync with the session of a sign-in asked for before it', async () => {
    const { store, kept, writing } = fakeStore();
    const saved = createSavedSessions(store);
    const signedIn = saved.signIn(
      'v',
      async () => session,
      (s) => s,
      true
    );
    const mark = saved.mark();
    (await writing)();
    await signedIn;
    // The sync ran with that sign-in's session, which the server then ended.
    expect(await saved.ended('v', await mark)).toBe(true);
    expect(kept.has('v')).toBe(false);
  });
});

describe('restoring and tab-only sign-ins', () => {
  function memoryStore() {
    const kept = new Map<string, SavedSession>();
    const store: SessionStore = {
      remember: async (vault, value) => void kept.set(vault, value),
      recall: async (vault) => kept.get(vault) ?? null,
      forget: async (vault) => void kept.delete(vault)
    };
    return { store, kept };
  }

  it('drops a kept session when signing in for this tab only', async () => {
    const { store, kept } = memoryStore();
    kept.set('v', session);
    const saved = createSavedSessions(store);
    const { remembered } = await saved.signIn(
      'v',
      async () => session,
      (s) => s,
      false
    );
    expect(remembered).toBe(false);
    expect(kept.has('v')).toBe(false);
  });

  it('tries a kept session again that could not be read', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    const { store } = memoryStore();
    store.recall = async () => {
      throw new Error('busy');
    };
    const saved = createSavedSessions(store);
    expect(await saved.restore('v', async () => {})).toBe(false);
  });

  it('restores a kept session, and forgets one that no longer opens', async () => {
    const { store, kept } = memoryStore();
    kept.set('v', session);
    const saved = createSavedSessions(store);
    const opened: SavedSession[] = [];
    expect(await saved.restore('v', async (s) => opened.push(s))).toBe(true);
    expect(opened).toEqual([session]);
    expect(kept.has('v')).toBe(true);

    await saved.restore('v', async () => {
      throw new Error('expired');
    });
    expect(kept.has('v')).toBe(false);
  });
});
