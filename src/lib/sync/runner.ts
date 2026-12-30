/**
 * Single entry point for "run a sync" — wraps the raw `syncNow` Tauri
 * call so callers also get an automatic tree refresh, and so the manual
 * "Sync now" button and the periodic timer in +layout.svelte don't
 * step on each other.
 *
 * Every caller has just changed something a sync has to bring or send, and
 * the sync that runs may be past it. So all who ask while one runs get the
 * next, which starts when that one has ended.
 *
 * One sync, one reload: `sync-completed` arrives while `syncNow` still runs,
 * and `tree-refresh-bridge` leaves its reload to the one that follows here
 * (`reloadFollows`).
 */

import { syncNow, type SyncReport } from '$lib/api/sync';
import { loadTree } from '$lib/stores/tree.svelte';

/** Resolves when the last sync that was started has ended. */
let ended: Promise<unknown> = Promise.resolve();
/** The sync that has yet to start. */
let next: Promise<SyncReport> | null = null;
let syncing = false;
let reloadLeft = () => {};

/** Whether a sync that runs now reloads the tree when it ends, so that a
 *  reload asked for now can be left to it. It calls `orElse` if it fails. */
export function reloadFollows(orElse: () => void): boolean {
  if (syncing) reloadLeft = orElse;
  return syncing;
}

/** One sync that starts after this call. */
export function runSync(): Promise<SyncReport> {
  next ??= ended.then(() => {
    const started = syncAndReload();
    ended = started.catch(() => {});
    next = null;
    return started;
  });
  return next;
}

async function syncAndReload(): Promise<SyncReport> {
  const report = await sync();
  // Always refresh — even with zero pulls, a push could have changed
  // a `modified` timestamp that the file tree's sort depends on.
  await loadTree();
  return report;
}

async function sync(): Promise<SyncReport> {
  syncing = true;
  reloadLeft = () => {};
  try {
    return await syncNow();
  } catch (err) {
    // Another sync's reload was left to this one, which has none now.
    reloadLeft();
    throw err;
  } finally {
    syncing = false;
  }
}
