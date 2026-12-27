/**
 * Single entry point for "run a sync" — wraps the raw `syncNow` Tauri
 * call so callers also get an automatic tree refresh, and so the manual
 * "Sync now" button and the periodic timer in +layout.svelte don't
 * step on each other.
 *
 * Coalescing: if a sync is already running and another caller fires,
 * they both await the same Promise instead of starting a second
 * server round-trip. This matters because `loadTree()` is the
 * side-effect that updates the UI; running it twice in parallel from
 * two racing pulls would hammer the Rust DB connection for no reason.
 *
 * One sync, one reload: `sync-completed` arrives while `syncNow` still runs,
 * and `tree-refresh-bridge` leaves its reload to the one that follows here
 * (`reloadFollows`).
 */

import { syncNow, type SyncReport } from '$lib/api/sync';
import { loadTree } from '$lib/stores/tree.svelte';

let inflight: Promise<SyncReport> | null = null;
let syncing = false;
let reloadLeft = () => {};

/** Whether a sync that runs now reloads the tree when it ends, so that a
 *  reload asked for now can be left to it. It calls `orElse` if it fails. */
export function reloadFollows(orElse: () => void): boolean {
  if (syncing) reloadLeft = orElse;
  return syncing;
}

export async function runSync(): Promise<SyncReport> {
  if (inflight) return await inflight;
  inflight = (async () => {
    try {
      const report = await sync();
      // Always refresh — even with zero pulls, a push could have changed
      // a `modified` timestamp that the file tree's sort depends on.
      await loadTree();
      return report;
    } finally {
      inflight = null;
    }
  })();
  return await inflight;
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
