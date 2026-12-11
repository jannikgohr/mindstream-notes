import { describe, expect, it } from 'vitest';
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
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

/** A session store whose first write waits until the test lets it through. */
function fakeStore() {
  const kept = new Map<string, SavedSession>();
  const writing = deferred<() => void>();
  const store: SessionStore = {
    async remember(vault, value) {
      const gate = deferred<void>();
      writing.resolve(() => gate.resolve());
      await gate.promise;
      kept.set(vault, value);
    },
    async recall(vault) {
      return kept.get(vault) ?? null;
    },
    async forget(vault) {
      kept.delete(vault);
    }
  };
  return { store, kept, writing: writing.promise };
}

describe('saved sign-in', () => {
  it('keeps no session when sign-out starts while sign-in is still saving it', async () => {
    const { store, kept, writing } = fakeStore();
    const saved = createSavedSessions(store);
    const remembered = saved.keep('v', Promise.resolve(session), true);
    const finishWrite = await writing;
    const forgotten = saved.forget('v');
    finishWrite();
    expect(await remembered).toBe(true);
    expect(await forgotten).toBe(true);
    expect(kept.has('v')).toBe(false);
  });

  it('applies a sign-out issued before the sign-in answered, then the sign-in', async () => {
    const { store, kept, writing } = fakeStore();
    const saved = createSavedSessions(store);
    const answer = deferred<SavedSession>();
    const remembered = saved.keep('v', answer.promise, true);
    const forgotten = saved.forget('v');
    answer.resolve(session);
    (await writing)();
    expect(await remembered).toBe(true);
    expect(await forgotten).toBe(true);
    expect(kept.has('v')).toBe(false);
  });

  it('says so when the saved sign-in could not be removed', async () => {
    const { store } = fakeStore();
    store.forget = async () => {
      throw new DOMException('quota', 'UnknownError');
    };
    expect(await createSavedSessions(store).forget('v')).toBe(false);
  });

  it('saves nothing for a sign-in that failed, and goes on with the next', async () => {
    const { store, kept } = fakeStore();
    store.remember = async (vault, value) => {
      kept.set(vault, value);
    };
    const saved = createSavedSessions(store);
    expect(await saved.keep('v', Promise.reject(new Error('no')), true)).toBe(
      false
    );
    expect(await saved.keep('v', Promise.resolve(session), true)).toBe(true);
    expect(kept.get('v')).toEqual(session);
  });
});
