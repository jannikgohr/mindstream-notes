/**
 * The worker's saved sign-in, kept in step with the session. Signing in,
 * signing out and restoring each run their server command and their saved
 * session change as one step, one after the other, so a sign-out started
 * while a sign-in is still saving removes what it saved, and neither reaches
 * the server out of order.
 */
import {
  forgetSession,
  recallSession,
  rememberSession,
  type SavedSession
} from './credentials';

export interface SessionStore {
  remember(vault: string, session: SavedSession): Promise<void>;
  recall(vault: string): Promise<SavedSession | null>;
  forget(vault: string): Promise<void>;
}

const browserStore: SessionStore = {
  remember: rememberSession,
  recall: recallSession,
  forget: forgetSession
};

export function createSavedSessions(store = browserStore) {
  let queue: Promise<unknown> = Promise.resolve();
  /** Counts sign-ins and sign-outs, so a sync can tell one came after it. */
  let changes = 0;

  function inOrder<T>(work: () => Promise<T>): Promise<T> {
    const step = queue.then(work);
    queue = step.catch(() => {});
    return step;
  }

  async function forgetNow(vault: string): Promise<boolean> {
    try {
      await store.forget(vault);
      return true;
    } catch (error) {
      console.warn('[auth] the saved sign-in could not be removed', error);
      return false;
    }
  }

  return {
    /** Sign in with `call`, then keep its session for `vault`, or with
     *  `remember` off drop any kept before. */
    signIn<T>(
      vault: string,
      call: () => Promise<T>,
      saved: (result: T) => SavedSession,
      remember: boolean
    ): Promise<{ result: T; remembered: boolean }> {
      return inOrder(async () => {
        const result = await call();
        changes++;
        try {
          if (!remember) {
            await store.forget(vault);
            return { result, remembered: false };
          }
          await store.remember(vault, saved(result));
          return { result, remembered: true };
        } catch (error) {
          // The session holds in this tab, and a new recovery key must reach
          // the user whatever happened here.
          console.warn('[auth] the sign-in could not be saved', error);
          return { result, remembered: false };
        }
      });
    },

    /** Drop the saved sign-in, then sign out with `call`. False when the
     *  saved sign-in may still be there. */
    signOut(vault: string, call: () => Promise<unknown>): Promise<boolean> {
      return inOrder(async () => {
        changes++;
        // Signing out here comes first; telling the server is best effort.
        const forgotten = await forgetNow(vault);
        await call();
        return forgotten;
      });
    },

    /** Taken before a sync starts, once the sign-ins and sign-outs asked
     *  for before it are done, so the sync runs with their session. */
    mark(): Promise<number> {
      return inOrder(async () => changes);
    },

    /** The server ended the session a sync started with. Drop the saved
     *  sign-in and say true, unless a sign-in or sign-out came after `mark`:
     *  then the session that ended is not the current one. */
    ended(vault: string, mark: number): Promise<boolean> {
      return inOrder(async () => {
        if (changes !== mark) return false;
        await forgetNow(vault);
        return true;
      });
    },

    /** Sign back in with the session `vault` kept, if it kept one that
     *  still opens. Returns `false` when it could not be read, or `open`
     *  failed with a transient error (`shouldForget(error) === false`), so the
     *  caller can retry later without forgetting the saved credentials. */
    restore(
      vault: string,
      open: (session: SavedSession) => Promise<unknown>,
      shouldForget: (error: unknown) => boolean = () => true
    ): Promise<boolean> {
      return inOrder(async () => {
        let saved;
        try {
          saved = await store.recall(vault);
        } catch (error) {
          console.warn('[auth] the saved sign-in could not be read', error);
          return false;
        }
        if (!saved) return true;
        try {
          await open(saved);
          return true;
        } catch (error) {
          if (!shouldForget(error)) {
            console.warn(
              '[auth] the saved sign-in could not be restored yet',
              error
            );
            return false;
          }
          console.warn(
            '[auth] the saved sign-in does not open any more',
            error
          );
          await forgetNow(vault);
          return true;
        }
      });
    }
  };
}
