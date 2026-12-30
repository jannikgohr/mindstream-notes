/**
 * Whether notes are on their way to this device, so that the file tree and
 * the phone's list can say so instead of looking empty or finished.
 *
 * The count is taken from the tree, which reloads every few seconds during a
 * long pull, see `tree-refresh-bridge`.
 */

import { isTauri } from '$lib/api/core';
import { authSession } from '$lib/api/auth.svelte';
import { listen, TauriEventName } from '$lib/api/events';
import { browserStorageEnabled } from '$lib/browser/commands';
import { tUi } from '$lib/settings/i18n.svelte';
import { tree } from '$lib/stores/tree.svelte';
import { SIGN_AFTER_MS, waitSign } from '$lib/wait-sign.svelte';

/** An ordinary sync that brings a few changes ends before this. */
const ORDINARY_SYNC_MS = 2_000;
/** Signing in reloads the window in the app, before its first sync. */
const EXPECTED_KEY = 'mindstream:notes-expected';

function wasExpected(): boolean {
  try {
    return sessionStorage.getItem(EXPECTED_KEY) !== null;
  } catch {
    return false;
  }
}

/** Also while nobody can tell yet. */
function hasNotes(): boolean {
  if (!tree.ready) return true;
  return Object.keys(tree.notesById).some((id) => tree.isLive(id));
}

function noteCount(): number {
  return Object.keys(tree.notesById).filter((id) => tree.isLive(id)).length;
}

class PullProgress {
  /** The sync schedule is on, so a sync comes without being asked for.
   *  `null` until it is known who is signed in. */
  scheduled = $state<boolean | null>(false);
  #running = $state(false);
  /** The sync that runs has brought folders or notes. */
  #brought = $state(false);
  #expected = $state(wasExpected());
  /** A sync that started before the user did what brings the notes. In the
   *  browser the next one can overlap it, without an end in between. */
  #early: 'runs' | 'completed' | null = null;
  /** The syncs this window heard start that have yet to go through. */
  #open = 0;
  #caughtUp = $state(false);
  /** How many syncs have ended. Two that overlap end as one. */
  #ended = $state(0);
  /** How the last sync since the sign-in ended. */
  #last = $state<'completed' | 'failed' | null>(null);
  /** `tree.loads` when a sync ended that the tree has yet to show. */
  #loadsAtEnd = $state<number | null>(null);
  /** How many notes were here before. `null` when the tree was not loaded. */
  #before = $state<number | null>(null);

  /** The user did something that brings notes with the next sync, or has an
   *  account now that has none yet. */
  expect(notes = true): void {
    this.#last = null;
    this.#early = notes && this.#running ? 'runs' : null;
    this.#setExpected(notes);
  }
  #setExpected(expected: boolean) {
    this.#expected = expected;
    try {
      if (expected) sessionStorage.setItem(EXPECTED_KEY, '1');
      else sessionStorage.removeItem(EXPECTED_KEY);
    } catch {
      // Full or blocked. It only has to outlast a reload.
    }
  }

  /** Notes are coming, or a sync has to say first whether there are any. */
  get coming(): boolean {
    return this.#brought || this.#loadsAtEnd === tree.loads || this.awaited;
  }

  /** There is more to it than a sync that brings a few changes. */
  get awaited(): boolean {
    if (authSession.current === null) return false;
    // After a failure, only while the next try runs.
    if (!this.#running && !(this.scheduled && this.#last === null))
      return false;
    return this.#wanted;
  }

  /** No sync has brought yet what this device waits for. */
  get #wanted(): boolean {
    return this.#expected || (this.#last !== 'completed' && !hasNotes());
  }

  get syncing(): boolean {
    return this.#running;
  }

  /**
   * For what takes turns with a sync, called as it starts: whether it still
   * waits for the sync that ran then. One that starts later waits its turn.
   */
  behindSync(): () => boolean {
    const ended = this.#ended;
    const behind = this.#running;
    return () => behind && this.#ended === ended;
  }

  /** The sync that runs brings folders or notes, and more may follow. A
   *  window that opened in the middle of it knows only this much. */
  get arriving(): boolean {
    return this.#brought;
  }

  /** The last sync went through, and this window has heard all it says. False
   *  when it was already running as this window opened. */
  get caughtUp(): boolean {
    return this.#caughtUp;
  }

  /** The last sync could not get what this device waits for. Holds while the
   *  next one tries. */
  get failed(): boolean {
    return (
      authSession.current !== null && this.#last === 'failed' && this.#wanted
    );
  }

  /** Whether an empty list may still fill, so that nobody calls it empty. */
  get unsettled(): boolean {
    return (
      this.scheduled === null ||
      this.failed ||
      this.awaited ||
      (this.#brought && !hasNotes()) ||
      this.#loadsAtEnd === tree.loads
    );
  }

  /** How many notes came with this pull so far. Zero when that is unknown. */
  get soFar(): number {
    return this.#before === null ? 0 : Math.max(0, noteCount() - this.#before);
  }

  running(running: boolean): void {
    if (running) {
      this.#open++;
      this.#caughtUp = false;
      if (!this.#running) this.#before = tree.ready ? noteCount() : null;
    } else {
      this.#caughtUp = this.#running && this.#open === 0;
      this.#ended++;
      this.#open = 0;
      // A sync that went through has said so before. One that started before
      // this window listened counts, too.
      if (this.#last !== 'completed' && !this.#early) this.#last = 'failed';
      this.#early = null;
      this.#brought = false;
    }
    this.#running = running;
  }

  brought(): void {
    this.#brought = true;
  }

  completed(treeChanged: boolean): void {
    if (this.#open > 0) this.#open--;
    if (treeChanged && (this.#brought || this.#wanted))
      this.#loadsAtEnd = tree.loads;
    if (this.#early === 'runs') {
      this.#early = 'completed';
      return;
    }
    this.#last = 'completed';
    this.#setExpected(false);
  }
}

export const pullProgress = new PullProgress();

/** When `PullStatus` shows. Call it while a component is set up. A tree that
 *  is still read, or could not be, has its own sign. */
export function pullSign(): { readonly shown: boolean } {
  const sign = waitSign(
    () => tree.ready && pullProgress.coming,
    () => (pullProgress.awaited ? SIGN_AFTER_MS : ORDINARY_SYNC_MS)
  );
  return {
    get shown() {
      return sign.shown && !tree.error;
    }
  };
}

/**
 * What a list without entries says while the notes behind it are unknown: the
 * vault is still being read, or could not be, or its notes have yet to come
 * from the server. Null once a list without entries is an empty one.
 */
export function notesUnread(): string | null {
  if (tree.error) return `${tUi('fileTree.error')}: ${tree.error}`;
  if (!tree.ready || pullProgress.scheduled === null)
    return tUi('fileTree.loading');
  if (!pullProgress.unsettled) return null;
  const failed = pullProgress.failed && !pullProgress.syncing;
  return tUi(failed ? 'sync.pull.failed' : 'sync.pull.running');
}

export function installPullProgressBridge(): () => void {
  if (!isTauri() && !browserStorageEnabled()) return () => {};
  pullProgress.scheduled = null;
  const stops = [
    listen(TauriEventName.SyncCompleted, (sync) =>
      pullProgress.completed(sync.tree_changed)
    ),
    // In this order: an end whose `sync-completed` went unheard reads as a
    // failure, and a `tree-pulled` whose end went unheard would last.
    listen(TauriEventName.SyncRunning, (running) =>
      pullProgress.running(running)
    ),
    listen(TauriEventName.TreePulled, () => pullProgress.brought())
  ];
  return () => {
    for (const stop of stops) void stop.then((off) => off());
  };
}
