/**
 * Mobile-only UI state.
 *
 * Kept in its own module so the desktop shell's state.svelte.ts stays
 * untouched. The mobile shell is a single-screen-at-a-time UI driven
 * by `screen` (home note browser vs full editor) and `view` (which
 * bottom-nav tab is active).
 *
 * Display mode is a user-local UI choice (no need to sync across
 * devices) so it rides localStorage. Favourites are the account's and
 * sync with it; this module funnels reads and writes through the tree
 * store.
 */

import { untrack } from 'svelte';
import { pushState } from '$app/navigation';
import { setNoteFavourite } from '$lib/stores/tree.svelte';
import { tree } from '$lib/stores/tree.svelte';
import { setActiveNote, ui } from '$lib/state.svelte';
import { isTauri } from '$lib/api/core';
import { writeNativeDeviceUi } from '$lib/native-device-ui.svelte';
import type { FolderWays } from '$lib/stores/gone-folders.svelte';
import type { ListPlace } from '$lib/components/row-window.svelte';
import { readAppStorage, writeAppStorage } from '$lib/storage/app-storage';

const DISPLAY_MODE_KEY = 'notes-app:mobile:displayMode';

export type MobileScreen = 'home' | 'side' | 'editor' | 'view';

/** A plugin's tab view, which a phone shows as a screen of its own. */
export interface MobileTabView {
  pluginId: string;
  viewId: string;
}

/**
 * A plugin's sidebar view, such as the Journal calendar. It takes the note
 * list's place: a screen of its own on a phone, the list pane on a tablet.
 */
export type MobileSideView = MobileTabView;

/**
 * Bottom-nav buckets. Add a new entry here + a matching filter in
 * MobileNoteList and an icon in MobileBottomNav to extend.
 */
export type MobileView = 'home' | 'shared' | 'favourite' | 'trash';

export type DisplayMode = 'list' | 'grid';

export type MobileBatchItem =
  | { kind: 'note'; id: string }
  | { kind: 'folder'; id: string };

class MobileBatchSelection {
  active = $state(false);
  // Raw: assigned as a whole, and a view can select thousands of rows.
  items = $state.raw<MobileBatchItem[]>([]);
  #keys = $derived(new Set(this.items.map(mobileBatchKey)));

  has(item: MobileBatchItem): boolean {
    return this.#keys.has(mobileBatchKey(item));
  }
}

interface MobileState {
  screen: MobileScreen;
  view: MobileView;
  /** The plugin view on the `view` screen. */
  tabView: MobileTabView | null;
  /** The sidebar view in place of the note list. */
  sideView: MobileSideView | null;
  /**
   * Folder the home/trash view is drilled into. null = the view's root.
   * Reset to null whenever the bottom-nav view switches so the user
   * doesn't land deep in a folder they navigated through earlier.
   */
  currentFolderId: string | null;
  displayMode: DisplayMode;
  /** Whether the FAB's secondary actions are revealed. */
  fabExpanded: boolean;
}

function loadDisplayMode(): DisplayMode {
  if (isTauri()) return 'list';
  if (typeof localStorage === 'undefined') return 'list';
  const raw = readAppStorage(DISPLAY_MODE_KEY);
  return raw === 'grid' ? 'grid' : 'list';
}

export const mobileState = $state<MobileState>({
  screen: 'home',
  view: 'home',
  tabView: null,
  sideView: null,
  currentFolderId: null,
  displayMode: loadDisplayMode(),
  fabExpanded: false
});

export const mobileBatchSelection = new MobileBatchSelection();

export function mobileBatchKey(item: MobileBatchItem): string {
  return `${item.kind}:${item.id}`;
}

export function isMobileBatchSelected(item: MobileBatchItem): boolean {
  return mobileBatchSelection.has(item);
}

export function setMobileBatchSelection(items: MobileBatchItem[]) {
  const seen = new Set<string>();
  mobileBatchSelection.active = true;
  mobileBatchSelection.items = items.filter((item) => {
    const key = mobileBatchKey(item);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

export function toggleMobileBatchItem(item: MobileBatchItem) {
  const key = mobileBatchKey(item);
  if (isMobileBatchSelected(item)) {
    mobileBatchSelection.items = mobileBatchSelection.items.filter(
      (selected) => mobileBatchKey(selected) !== key
    );
  } else {
    setMobileBatchSelection([...mobileBatchSelection.items, item]);
  }
}

export function clearMobileBatchSelection() {
  mobileBatchSelection.active = false;
  mobileBatchSelection.items = [];
}

/**
 * Backend-backed read. Returns the `favourite` field from the note
 * summary in the tree store; `false` when the note isn't loaded yet.
 */
export function isFavourite(noteId: string): boolean {
  return tree.notesById[noteId]?.favourite === true;
}

/** Flip the favourite through the tree store. */
export function toggleFavourite(noteId: string) {
  const current = isFavourite(noteId);
  void setNoteFavourite(noteId, !current);
}

export function setMobileScreen(screen: MobileScreen) {
  mobileState.screen = screen;
  if (screen === 'home') mobileState.fabExpanded = false;
  if (screen === 'editor') clearMobileBatchSelection();
}

// ---------- Browser-history-backed navigation ----------
//
// The mobile shell's screen state used to live entirely in
// `mobileState.screen`, with no browser history involvement. That made
// the Android system back button useless: WryActivity falls back to
// `Activity.finish()` whenever `webView.canGoBack()` is false, and
// without history entries it always was.
//
// The nav is now a small stack: a base level (the home browser and the
// editor, whose forward navigations — opening a note, following a
// wikilink, drilling into a folder, switching bucket — each push a
// `backStack` snapshot) with zero or more dismissible **overlays** on top
// (the options menu's settings / notifications / vault surfaces).
// Every level owns one browser-history entry, so the Android system
// back button pops them one at a time — closing the top overlay first,
// then walking the base back-stack (note chain / folders / buckets), and
// only then falling through to the activity's own back handler (which
// finishes the app).
//
// Why SvelteKit's `pushState` and not `window.history.pushState`:
// SvelteKit wraps the history API to drive its own client-side
// router, and direct calls trigger an `Avoid using history.pushState`
// warning at runtime. SvelteKit's `pushState` calls into the same
// underlying history API but coordinates with the router. The url
// argument is `''` because we don't want SvelteKit to navigate to a
// new route — just record a history entry our popstate handler can
// pop.

// Reactive, so a surface already open when the shell mounts registers then.
let historyInstalled = $state(false);

/** A dismissible full-screen surface stacked above the base nav. */
interface NavOverlay {
  id: string;
  close: () => void;
}

// The live overlay stack, innermost (base) → outermost (topmost). Not
// reactive: it's control-flow bookkeeping, read only by the popstate
// handler and the open/close helpers.
let overlayStack: NavOverlay[] = [];

// A snapshot of the base-level nav state: the bucket and folder the list
// shows, the sidebar view in its place, and the note or plugin view open
// beside or over it. A phone shows the detail, else the sidebar view, else
// the list; a tablet shows the list or sidebar view and the detail side by
// side. One shape for both, so rotating keeps the place in history.
type Detail =
  | { kind: 'note'; noteId: string }
  | ({ kind: 'view' } & MobileTabView);

interface BaseSnapshot {
  view: MobileView;
  folderId: string | null;
  side: MobileSideView | null;
  detail: Detail | null;
}

const HOME_ROOT: BaseSnapshot = {
  view: 'home',
  folderId: null,
  side: null,
  detail: null
};

// The base-level back-stack, oldest → newest: the states to restore as
// the system back button walks backwards. `currentBase` is the live state
// NOT on the stack. Every forward navigation — opening a note (incl. a
// wikilink follow), drilling into a folder, switching bucket — pushes the
// state it's *leaving* here and a matching browser-history entry, so the
// two stay index-for-index aligned. A base-level back pop restores the top
// snapshot: the previous note in a followed-link chain, the parent folder,
// the previous bucket — and only falls through to the activity's own back
// handler (which finishes the app) once the stack is empty. Not reactive:
// it is mirrored into mobileState / ui by `applyBase`.
let backStack: BaseSnapshot[] = [];
let currentBase: BaseSnapshot = HOME_ROOT;

/** Where each list was scrolled to, for Back and for a list drawn anew. */
export const listPlaces = new Map<string, ListPlace>();

export const listKey = (view: MobileView, folderId: string | null) =>
  `${view}\n${folderId ?? ''}`;

/** Open a list as a new level, at its top. */
function pushList(next: BaseSnapshot): void {
  listPlaces.delete(listKey(next.view, next.folderId));
  pushBase(next);
}

function screenFor(snapshot: BaseSnapshot): MobileScreen {
  if (snapshot.detail)
    return snapshot.detail.kind === 'note' ? 'editor' : 'view';
  return snapshot.side ? 'side' : 'home';
}

/** Make `snapshot` the live state and mirror it into mobileState / ui. */
function applyBase(snapshot: BaseSnapshot): void {
  currentBase = snapshot;
  clearMobileBatchSelection();
  mobileState.view = snapshot.view;
  mobileState.currentFolderId = snapshot.folderId;
  mobileState.sideView = snapshot.side;
  const { detail } = snapshot;
  mobileState.tabView =
    detail?.kind === 'view'
      ? { pluginId: detail.pluginId, viewId: detail.viewId }
      : null;
  if (detail?.kind === 'note') setActiveNote(detail.noteId);
  setMobileScreen(screenFor(snapshot));
}

/**
 * Move to `next` as a new level: record the current state on the back-stack
 * with a matching history entry, so a popstate pops exactly one level.
 */
function pushBase(next: BaseSnapshot): void {
  backStack.push(currentBase);
  // Moving on from inside a sheet or menu closes it, and its history entry
  // becomes the new level's, so the entries stay aligned with backStack.
  const open = overlayStack.length;
  if (open > 0) dismissAllOverlays();
  for (let i = 1; i < open; i++) releaseEntry();
  if (open === 0 && !takeDanglingEntry()) pushEntry();
  applyBase(next);
}

/**
 * A sync kept the note `oldId` as its copy `newId`: the editor showing it
 * carries on in the copy, and back leads to the copy too. Returns whether
 * the note was open.
 */
export function carryOnInCopy(oldId: string, newId: string): boolean {
  for (const snapshot of [...backStack, currentBase]) {
    if (snapshot.detail?.kind === 'note' && snapshot.detail.noteId === oldId) {
      snapshot.detail = { kind: 'note', noteId: newId };
    }
  }
  if (ui.activeNoteId !== oldId) return false;
  setActiveNote(newId);
  return true;
}

/**
 * Move the list, and every level behind it, out of folders that are gone,
 * see `whenFoldersGo`. Returns the folder the list was in when it had to
 * leave it. A note open over or beside the list stays.
 */
export function leaveGoneFolders({ nearest }: FolderWays): string | null {
  const levels = [...backStack, currentBase];
  const moved = levels.map((level) => {
    const { view, folderId } = level;
    if (folderId === null || view === 'favourite') return level;
    const now = nearest(view, folderId);
    return now === folderId ? level : { ...level, folderId: now };
  });
  if (moved.every((level, i) => level === levels[i])) return null;
  // Two levels that show the same now are one, or Back would do nothing.
  const kept = moved.filter(
    (level, i) =>
      i === 0 ||
      (level === levels[i] && moved[i - 1] === levels[i - 1]) ||
      JSON.stringify(level) !== JSON.stringify(moved[i - 1])
  );
  for (let i = kept.length; i < moved.length; i++) releaseEntry();
  const left = currentBase.folderId;
  currentBase = kept.pop()!;
  backStack = kept;
  if (currentBase.folderId === left) return null;
  clearMobileBatchSelection();
  collapseFab();
  mobileState.currentFolderId = currentBase.folderId;
  return left;
}

// True while the popstate handler is invoking an overlay's `close()`.
// Its `onOpenChange`/close button then calls `closeNavOverlay`, and this
// flag tells that call the history entry is already being consumed by
// the pop — so it must NOT issue its own `history.back()`.
let poppingOverlayFromHistory = false;

// How many upcoming popstates are bookkeeping pops that `settleEntries`
// fired to drop history entries whose overlays closed. The overlays are
// already gone, so the handler swallows one pop per count instead of
// treating it as a real "back".
let pendingReclaimPops = 0;

// History entries whose overlay closed through its own UI and that no level
// owns yet. They are reclaimed a microtask later, not at once: a menu item
// that opens a sheet closes the menu and opens the sheet in one tick, and the
// sheet takes the menu's entry. A `back()` followed at once by a `pushState`
// can collapse into no popstate in Chrome, which left a pending reclaim that
// swallowed the user's next Back.
let danglingEntries = 0;
let reclaimQueued = false;

// Entries to push once the reclaim in flight has popped. A tap can close a
// menu on pointerdown and open a folder on click: pushed straight away, the
// folder's entry would be the one the reclaim's `back()` pops.
let deferredPushes = 0;

/** Add one history entry for a new level. */
function pushEntry(): void {
  if (typeof window === 'undefined') return;
  if (pendingReclaimPops > 0) {
    deferredPushes += 1;
    return;
  }
  // Empty URL = keep the current SvelteKit route (we're not route-navigating,
  // just recording a history entry the popstate handler can pop). The handler
  // reads backStack, so the state object stays empty.
  pushState('', {});
}

/** Give a closed overlay's entry to a new level; false when there is none. */
function takeDanglingEntry(): boolean {
  if (danglingEntries === 0) return false;
  danglingEntries -= 1;
  return true;
}

/** Give up the entry of a level that closed through its own UI. */
function releaseEntry(): void {
  // A level whose entry is still deferred never needs one.
  if (deferredPushes > 0) {
    deferredPushes -= 1;
    return;
  }
  danglingEntries += 1;
  if (reclaimQueued) return;
  reclaimQueued = true;
  queueMicrotask(() => {
    reclaimQueued = false;
    settleEntries();
  });
}

/**
 * Bring history to the levels' count: write deferred pushes, or reclaim
 * dangling entries. One reclaim at a time; the next waits for its pop, as
 * a second `back()` from the first entry would leave the page.
 */
function settleEntries(): void {
  if (!historyInstalled) {
    danglingEntries = 0;
    deferredPushes = 0;
    return;
  }
  if (pendingReclaimPops > 0) return;
  const cancelled = Math.min(deferredPushes, danglingEntries);
  deferredPushes -= cancelled;
  danglingEntries -= cancelled;
  for (; deferredPushes > 0; deferredPushes--) pushState('', {});
  const count = danglingEntries;
  if (count === 0) return;
  danglingEntries = 0;
  pendingReclaimPops = 1;
  if (count === 1) window.history.back();
  else window.history.go(-count);
}

/**
 * Open a dismissible overlay as a new nav level: record a history entry
 * and register `close` so the system back button (or another overlay
 * opening) can dismiss it. `close` must actually hide the surface (flip
 * its `open` flag) — it runs when the entry is popped.
 *
 * Pair every `openNavOverlay` with a `closeNavOverlay(id)` from the
 * surface's own dismissal path (X button, backdrop, Escape) so a
 * UI-driven close keeps the history in lockstep.
 */
export function openNavOverlay(id: string, close: () => void): void {
  if (typeof window === 'undefined' || !historyInstalled) return;
  overlayStack.push({ id, close });
  if (!takeDanglingEntry()) pushEntry();
}

/**
 * Remove an overlay from the stack in response to it being dismissed by
 * its own UI. When this isn't already running inside a history pop, its
 * history entry is reclaimed (see `danglingEntries`) so the browser depth
 * matches the stack. No-op if the overlay was already popped (e.g. the
 * system back button closed it), which keeps double-dismissal idempotent.
 */
export function closeNavOverlay(id: string): void {
  const idx = overlayStack.findIndex((o) => o.id === id);
  if (idx === -1) return;
  overlayStack.splice(idx, 1);
  if (!poppingOverlayFromHistory && typeof window !== 'undefined') {
    releaseEntry();
  }
}

function dismissAllOverlays(): void {
  const open = overlayStack.reverse();
  overlayStack = [];
  poppingOverlayFromHistory = true;
  try {
    for (const overlay of open) overlay.close();
  } finally {
    poppingOverlayFromHistory = false;
  }
}

let navOverlaySeq = 0;

/**
 * Give a sheet, dialog or menu its Back handling: while `isOpen()` holds it
 * owns one nav level, and system Back runs `close`. Call it while a
 * component initialises. Does nothing outside the mobile shell.
 */
export function useNavOverlay(isOpen: () => unknown, close: () => void): void {
  const id = `overlay-${++navOverlaySeq}`;
  // Derived, so the effect re-runs only when this value changes: open and
  // closed, or another item of a queue taking the dialog over.
  const open = $derived(isOpen());
  $effect(() => {
    // Tracks the install too, so a surface open before the shell mounts
    // gets its level then.
    if (!open || !historyInstalled) return;
    // Untracked: SvelteKit's pushState reads page state, which would make
    // this effect re-run, and close and reopen the level, on every push.
    untrack(() => openNavOverlay(id, close));
    return () => closeNavOverlay(id);
  });
}

/**
 * Install the popstate listener. Safe to call multiple times — only
 * installs once. Designed to run from `MobileLayout.onMount`.
 */
export function installMobileHistoryNav(): () => void {
  if (typeof window === 'undefined') return () => {};
  if (historyInstalled) return () => {};
  historyInstalled = true;
  // Fresh mount = fresh nav; drop any base stack left by a prior shell and
  // reset the live state to the home root.
  backStack = [];
  currentBase = HOME_ROOT;
  listPlaces.clear();

  const onPopState = () => {
    // A bookkeeping pop from a UI-initiated overlay close — already
    // handled, so consume it (one per pending reclaim) without touching
    // nav state.
    if (pendingReclaimPops > 0) {
      pendingReclaimPops -= 1;
      if (pendingReclaimPops === 0) settleEntries();
      return;
    }
    // Topmost overlay first: dismiss it and stop, leaving the base
    // screen (home or editor) untouched underneath.
    if (overlayStack.length > 0) {
      const top = overlayStack.pop()!;
      poppingOverlayFromHistory = true;
      try {
        top.close();
      } finally {
        poppingOverlayFromHistory = false;
      }
      return;
    }
    // No overlays: walk the base-nav stack. Restore the previous base
    // state — the earlier note in a followed-link chain, the parent
    // folder, the previous bucket. Only once the stack drains do we fall
    // back to the home root.
    if (backStack.length > 0) {
      applyBase(backStack.pop()!);
      return;
    }
    applyBase({ ...currentBase, side: null, detail: null });
  };
  window.addEventListener('popstate', onPopState);
  return () => {
    window.removeEventListener('popstate', onPopState);
    historyInstalled = false;
    overlayStack = [];
    backStack = [];
    currentBase = HOME_ROOT;
    poppingOverlayFromHistory = false;
    pendingReclaimPops = 0;
    danglingEntries = 0;
    deferredPushes = 0;
  };
}

/**
 * Open a note, as a new level that Back leaves: from the list, a wikilink,
 * the FAB after creating a note. Opening the open note again still pushes.
 * `replace` swaps the open note without a level, as a tablet's list does.
 */
export function navigateToEditor(
  noteId: string,
  { replace = false }: { replace?: boolean } = {}
) {
  const detail: Detail = { kind: 'note', noteId };
  const shown = currentBase.detail;
  if (!replace || !shown) {
    pushBase({ ...currentBase, detail });
    return;
  }
  // The levels below that showed the same note follow the swap, so Back
  // walks the list out without bringing the old note back.
  for (let i = backStack.length - 1; i >= 0; i--) {
    if (JSON.stringify(backStack[i].detail) !== JSON.stringify(shown)) break;
    backStack[i] = { ...backStack[i], detail };
  }
  applyBase({ ...currentBase, detail });
}

/** Show a plugin's tab view as a screen, with back leading out of it. */
export function navigateToTabView(pluginId: string, viewId: string) {
  const { detail } = currentBase;
  if (
    detail?.kind === 'view' &&
    detail.pluginId === pluginId &&
    detail.viewId === viewId
  )
    return;
  pushBase({ ...currentBase, detail: { kind: 'view', pluginId, viewId } });
}

/** Show a plugin's sidebar view in the note list's place. */
export function openSideView(pluginId: string, viewId: string) {
  const { side } = currentBase;
  if (side?.pluginId === pluginId && side.viewId === viewId) return;
  pushBase({ ...currentBase, side: { pluginId, viewId } });
}

/**
 * Leave the sidebar view for the note list. When the level below is just
 * that, the view's level goes, without a Back that a sheet open over the
 * note beside it would take. Else in place, so a note opened from the view
 * stays open.
 */
export function closeSideView() {
  if (!currentBase.side) return;
  const next = { ...currentBase, side: null };
  const below = backStack.at(-1);
  if (below && JSON.stringify(below) === JSON.stringify(next)) {
    backStack.pop();
    releaseEntry();
  }
  applyBase(next);
}

/**
 * Pop one entry off the browser history, letting the popstate
 * listener mirror the change into mobile state. This is the only
 * "go back" function code should call — the in-app back arrow, the
 * egui toolbar's Back button (via `drawing-back` event), and the
 * Android system back (already wired by WryActivity through
 * `webView.goBack()`) all converge here.
 *
 * If history is at its first entry (we're on home with nothing
 * pushed on top), `history.back()` falls through to the activity
 * back handler, which finishes the activity and closes the app —
 * the desired behaviour for "back from home".
 */
export function navigateBack() {
  if (typeof window === 'undefined') return;
  window.history.back();
}

export function setMobileView(view: MobileView) {
  if (mobileState.view !== view) {
    // Switching buckets is a forward nav: record the current bucket+folder
    // so back returns to it, then land at the new bucket's root (drop the
    // folder drill-down so the user doesn't stay inside a folder from the
    // previous bucket).
    pushList({ ...currentBase, view, folderId: null, side: null });
  }
  mobileState.fabExpanded = false;
}

export function setCurrentFolder(id: string | null) {
  if (id === mobileState.currentFolderId) {
    clearMobileBatchSelection();
    return;
  }
  // Drilling into a subfolder or jumping via the breadcrumb is a forward
  // nav: record the current folder so the system back button steps back
  // out one level at a time.
  pushList({
    ...currentBase,
    view: mobileState.view,
    folderId: id,
    side: null
  });
}

/** Show a folder's contents in the list, from wherever the user is. */
export function navigateToFolder(view: MobileView, folderId: string) {
  pushList({ view, folderId, side: null, detail: null });
}

export function setDisplayMode(mode: DisplayMode) {
  mobileState.displayMode = mode;
  if (isTauri()) return writeNativeDeviceUi('ui.mobileDisplayMode', mode);
  if (typeof localStorage !== 'undefined') {
    writeAppStorage(DISPLAY_MODE_KEY, mode);
  }
}

export function toggleFabExpanded() {
  mobileState.fabExpanded = !mobileState.fabExpanded;
}

export function collapseFab() {
  mobileState.fabExpanded = false;
}
