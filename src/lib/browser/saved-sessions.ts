/**
 * The worker's saved sign-in, written in the order the commands that change
 * it were issued. A sign-in saves its session only once the server answered,
 * so a sign-out issued meanwhile would otherwise remove nothing and leave the
 * session for the next visit to restore.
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
    /** Once `opened` answers, keep its session for `vault`, or with
     *  `remember` off drop any kept before. True when it was kept. */
    keep(
      vault: string,
      opened: Promise<SavedSession>,
      remember: boolean
    ): Promise<boolean> {
      return inOrder(async () => {
        let session: SavedSession;
        try {
          session = await opened;
        } catch {
          return false;
        }
        try {
          if (!remember) {
            await store.forget(vault);
            return false;
          }
          await store.remember(vault, session);
          return true;
        } catch (error) {
          // The session holds in this tab, and a new recovery key must reach
          // the user whatever happened here.
          console.warn('[auth] the sign-in could not be saved', error);
          return false;
        }
      });
    },

    /** Drop the saved sign-in. False when it may still be there. */
    forget(vault: string): Promise<boolean> {
      return inOrder(() => forgetNow(vault));
    },

    /** Sign back in with the session `vault` kept, if it kept one that
     *  still opens. */
    restore(
      vault: string,
      open: (session: SavedSession) => Promise<unknown>
    ): Promise<void> {
      return inOrder(async () => {
        let saved;
        try {
          saved = await store.recall(vault);
        } catch (error) {
          console.warn('[auth] the saved sign-in could not be read', error);
          return;
        }
        if (!saved) return;
        try {
          await open(saved);
        } catch (error) {
          console.warn(
            '[auth] the saved sign-in does not open any more',
            error
          );
          await forgetNow(vault);
        }
      });
    }
  };
}
