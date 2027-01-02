/**
 * `sync-completed` → file tree refresh.
 *
 * `runSync` reloads the tree itself, so anything the UI kicks off (the
 * "Sync now" button, post-create pushes) already lands in the sidebar. The
 * *scheduled* sync, though, runs entirely in Rust: it pulls remote changes
 * into the DB and emits `sync-completed`, and until this bridge existed
 * nothing on the JS side reacted — so a note created on another device only
 * showed up after a manual sync (or an app restart).
 *
 * Installed once from the root layout. Rust compares the tree before and
 * after each sync, because a push-only sync still changes the `pushed` flags
 * the tree renders, so the report's pull counts can't tell. While `runSync`
 * waits for a sync the reload is left to it: two would read the vault twice.
 * A hidden window reloads once when it is shown.
 *
 * A long pull says `tree-pulled` as notes arrive, and the tree reloads every
 * few seconds until the sync ends, see `pacedRefresh`.
 */

import { isTauri } from '$lib/api/core';
import { browserStorageEnabled } from '$lib/browser/commands';
import { listen, TauriEventName } from '$lib/api/events';
import { deferWhileHidden } from '$lib/defer-while-hidden';
import { reloadFollows } from '$lib/sync/runner';
import {
  applyNoteChange,
  applyTreeChange,
  loadTree
} from '$lib/stores/tree.svelte';

/** A sync that ends sooner reloads the tree once, at its end. */
const FIRST_MS = 1_000;
const GAP_MS = 2_000;
/** A large tree takes longer to load: it loads for 1/20 of the time. In the
 *  browser a load also waits for the sync, so its time says only so much. */
const GAP_PER_LOAD = 20;
const MAX_GAP_MS = 10_000;
/** The user has let go of the keyboard, the mouse or the list for this long. */
const QUIET_MS = 1_000;
const INPUT = ['keydown', 'dragover', 'wheel', 'touchmove'] as const;

/** Reloads the tree while a sync, or a program on the local API, still
 *  changes it. */
function pacedRefresh() {
  let more = false;
  let loading = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let lastInput = -Infinity;
  const onInput = () => (lastInput = performance.now());
  const input = { capture: true, passive: true };
  for (const type of INPUT) window.addEventListener(type, onInput, input);
  const seen = deferWhileHidden(() => void next());

  function wait(ms: number) {
    timer = setTimeout(() => void next(), ms);
  }
  async function next() {
    clearTimeout(timer);
    timer = undefined;
    if (!more || loading) return;
    if (document.visibilityState !== 'visible') return seen.request();
    const quietIn = lastInput + QUIET_MS - performance.now();
    if (quietIn > 0) return wait(quietIn);
    more = false;
    loading = true;
    const start = performance.now();
    await loadTree();
    loading = false;
    const gap = (performance.now() - start) * GAP_PER_LOAD;
    wait(Math.min(MAX_GAP_MS, Math.max(GAP_MS, gap)));
  }

  return {
    request() {
      more = true;
      if (timer === undefined && !loading) wait(FIRST_MS);
    },
    /** Not before the next request. The end of the sync reloads the tree. */
    end() {
      more = false;
    },
    dispose() {
      more = false;
      clearTimeout(timer);
      seen.dispose();
      for (const type of INPUT)
        window.removeEventListener(type, onInput, input);
    }
  };
}

export function installSyncTreeRefreshBridge(): () => void {
  if (!isTauri() && !browserStorageEnabled()) return () => {};
  const refresh = deferWhileHidden(() => void loadTree());
  const pulled = pacedRefresh();
  const unlistenPulled = listen(TauriEventName.TreePulled, (settled) =>
    settled ? pulled.request() : pulled.end()
  );
  const unlisten = listen(TauriEventName.SyncCompleted, (sync) => {
    pulled.end();
    if (sync.tree_changed && !reloadFollows(refresh.request)) refresh.request();
  });
  // A rename or edit in a note window, or in the main window while a note
  // window is open. Each window holds its own tree, so the others would
  // keep the old title and `modified` stamp until a reload.
  const unlistenNotes = listen(TauriEventName.NoteSummaryChanged, (change) => {
    applyNoteChange(change);
  });
  const unlistenTree = listen(TauriEventName.TreeChanged, applyTreeChange);
  const edited = pacedRefresh();
  const unlistenApi = listen(TauriEventName.ApiChanged, edited.request);
  return () => {
    refresh.dispose();
    pulled.dispose();
    edited.dispose();
    void unlistenPulled.then((off) => off());
    void unlisten.then((off) => off());
    void unlistenNotes.then((off) => off());
    void unlistenTree.then((off) => off());
    void unlistenApi.then((off) => off());
  };
}
