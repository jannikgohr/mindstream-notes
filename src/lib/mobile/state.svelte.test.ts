import { beforeEach, describe, expect, it, vi } from 'vitest';

// `$app/navigation` is a SvelteKit virtual module; the tree/app-state
// stores drag in heavy deps. Mock all three so the mobile state logic is
// exercised in isolation. vi.hoisted keeps the spies available to the
// hoisted vi.mock factories.
const { pushState, setActiveNote, setNoteFavourite, tree } = vi.hoisted(() => ({
  pushState: vi.fn(),
  setActiveNote: vi.fn(),
  setNoteFavourite: vi.fn().mockResolvedValue(undefined),
  tree: { notesById: {} as Record<string, { favourite: boolean }> }
}));
vi.mock('$lib/api/core', () => ({ isTauri: () => false }));
vi.mock('$app/navigation', () => ({ pushState }));
vi.mock('$lib/state.svelte', () => ({ setActiveNote }));
vi.mock('$lib/stores/tree.svelte', () => ({ tree, setNoteFavourite }));

import {
  collapseFab,
  clearMobileBatchSelection,
  closeNavOverlay,
  installMobileHistoryNav,
  isFavourite,
  isMobileBatchSelected,
  leaveGoneFolders,
  listKey,
  listPlaces,
  mobileBatchSelection,
  mobileBatchKey,
  mobileState,
  navigateToEditor,
  closeSideView,
  navigateToTabView,
  openNavOverlay,
  openSideView,
  setCurrentFolder,
  setMobileBatchSelection,
  setDisplayMode,
  setMobileScreen,
  setMobileView,
  toggleFabExpanded,
  toggleMobileBatchItem,
  toggleFavourite
} from './state.svelte';

beforeEach(() => {
  pushState.mockClear();
  setActiveNote.mockClear();
  setNoteFavourite.mockClear();
  tree.notesById = {};
  localStorage.clear();
  mobileState.screen = 'home';
  mobileState.view = 'home';
  mobileState.tabView = null;
  mobileState.sideView = null;
  mobileState.currentFolderId = null;
  mobileState.fabExpanded = false;
  clearMobileBatchSelection();
});

describe('screen + fab', () => {
  it('setMobileScreen switches the screen and collapses the fab on home', () => {
    mobileState.fabExpanded = true;
    setMobileScreen('editor');
    expect(mobileState.screen).toBe('editor');
    expect(mobileState.fabExpanded).toBe(true);

    setMobileScreen('home');
    expect(mobileState.fabExpanded).toBe(false);
  });

  it('toggleFabExpanded flips and collapseFab forces closed', () => {
    toggleFabExpanded();
    expect(mobileState.fabExpanded).toBe(true);
    collapseFab();
    expect(mobileState.fabExpanded).toBe(false);
  });
});

describe('view + folder', () => {
  it('setMobileView resets the drilled folder when switching buckets', () => {
    mobileState.currentFolderId = 'folder-1';
    setMobileBatchSelection([{ kind: 'note', id: 'n1' }]);
    setMobileView('favourite');
    expect(mobileState.view).toBe('favourite');
    expect(mobileState.currentFolderId).toBeNull();
    expect(mobileBatchSelection.active).toBe(false);
    expect(mobileBatchSelection.items).toEqual([]);
  });

  it('setMobileView keeps the folder when the view is unchanged', () => {
    setCurrentFolder('folder-1');
    setMobileBatchSelection([{ kind: 'note', id: 'n1' }]);
    mobileState.view = 'home';
    setMobileView('home');
    expect(mobileState.currentFolderId).toBe('folder-1');
    expect(mobileBatchSelection.active).toBe(true);
    expect(mobileBatchSelection.items).toEqual([{ kind: 'note', id: 'n1' }]);
  });

  it('setCurrentFolder updates the drill-down target', () => {
    setMobileBatchSelection([{ kind: 'folder', id: 'f1' }]);
    setCurrentFolder('abc');
    expect(mobileState.currentFolderId).toBe('abc');
    expect(mobileBatchSelection.active).toBe(false);
    expect(mobileBatchSelection.items).toEqual([]);
    setCurrentFolder(null);
    expect(mobileState.currentFolderId).toBeNull();
  });
});

describe('batch selection', () => {
  it('keys, de-dupes, toggles and clears selected items', () => {
    expect(mobileBatchKey({ kind: 'note', id: 'n1' })).toBe('note:n1');
    setMobileBatchSelection([
      { kind: 'note', id: 'n1' },
      { kind: 'note', id: 'n1' },
      { kind: 'folder', id: 'f1' }
    ]);
    expect(mobileBatchSelection.active).toBe(true);
    expect(mobileBatchSelection.items).toEqual([
      { kind: 'note', id: 'n1' },
      { kind: 'folder', id: 'f1' }
    ]);
    expect(isMobileBatchSelected({ kind: 'note', id: 'n1' })).toBe(true);

    toggleMobileBatchItem({ kind: 'note', id: 'n1' });
    expect(mobileBatchSelection.items).toEqual([{ kind: 'folder', id: 'f1' }]);

    toggleMobileBatchItem({ kind: 'note', id: 'n2' });
    expect(mobileBatchSelection.items).toEqual([
      { kind: 'folder', id: 'f1' },
      { kind: 'note', id: 'n2' }
    ]);

    clearMobileBatchSelection();
    expect(mobileBatchSelection.active).toBe(false);
    expect(mobileBatchSelection.items).toEqual([]);
  });

  it('stays active when the last selected item is toggled off', () => {
    setMobileBatchSelection([{ kind: 'note', id: 'n1' }]);
    toggleMobileBatchItem({ kind: 'note', id: 'n1' });
    expect(mobileBatchSelection.active).toBe(true);
    expect(mobileBatchSelection.items).toEqual([]);
  });

  it('opening the editor clears batch selection', () => {
    setMobileBatchSelection([{ kind: 'note', id: 'n1' }]);
    navigateToEditor('n1');
    expect(mobileBatchSelection.active).toBe(false);
    expect(mobileBatchSelection.items).toEqual([]);
  });
});

describe('display mode', () => {
  it('persists the chosen mode to localStorage', () => {
    setDisplayMode('grid');
    expect(mobileState.displayMode).toBe('grid');
    expect(localStorage.getItem('notes-app:mobile:displayMode')).toBe('grid');
  });
});

describe('favourites', () => {
  it('isFavourite reads from the tree store', () => {
    tree.notesById = { n1: { favourite: true }, n2: { favourite: false } };
    expect(isFavourite('n1')).toBe(true);
    expect(isFavourite('n2')).toBe(false);
    expect(isFavourite('missing')).toBe(false);
  });

  it('toggleFavourite flips the current value through the tree store', () => {
    tree.notesById = { n1: { favourite: false } };
    toggleFavourite('n1');
    expect(setNoteFavourite).toHaveBeenCalledWith('n1', true);
  });
});

describe('history navigation', () => {
  it('navigateToEditor activates the note, switches screen and pushes history', () => {
    navigateToEditor('n9');
    expect(setActiveNote).toHaveBeenCalledWith('n9');
    expect(mobileState.screen).toBe('editor');
    expect(pushState).toHaveBeenCalledWith('', {});
  });

  it('walks the editor note stack back through a followed-link chain', () => {
    const cleanup = installMobileHistoryNav();
    // home → n1 → n2 → n3 (each hop is a wikilink follow).
    navigateToEditor('n1');
    navigateToEditor('n2');
    navigateToEditor('n3');
    setActiveNote.mockClear();

    // Back surfaces the previous note and stays in the editor…
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(setActiveNote).toHaveBeenLastCalledWith('n2');
    expect(mobileState.screen).toBe('editor');

    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(setActiveNote).toHaveBeenLastCalledWith('n1');
    expect(mobileState.screen).toBe('editor');

    // …and only the final pop returns to the note list.
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.screen).toBe('home');
    cleanup();
  });

  it('returns from a note to the plugin view it was opened from', () => {
    const cleanup = installMobileHistoryNav();
    navigateToTabView('p', 'graph');
    expect(mobileState.screen).toBe('view');
    expect(mobileState.tabView).toEqual({ pluginId: 'p', viewId: 'graph' });
    // Asking for the view it already shows adds no step to go back through.
    pushState.mockClear();
    navigateToTabView('p', 'graph');
    expect(pushState).not.toHaveBeenCalled();

    navigateToEditor('n1');
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.screen).toBe('view');
    expect(mobileState.tabView).toEqual({ pluginId: 'p', viewId: 'graph' });

    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.screen).toBe('home');
    cleanup();
  });

  it('walks folder drill-downs back out one level at a time', () => {
    const cleanup = installMobileHistoryNav();
    // root → folderA → folderB.
    setCurrentFolder('folderA');
    setCurrentFolder('folderB');
    expect(mobileState.currentFolderId).toBe('folderB');

    // Back steps to the parent folder, staying on the home screen…
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.currentFolderId).toBe('folderA');
    expect(mobileState.screen).toBe('home');

    // …then to the view root.
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.currentFolderId).toBeNull();
    cleanup();
  });

  it('returns to the drilled folder when backing out of a note opened inside it', () => {
    const cleanup = installMobileHistoryNav();
    setCurrentFolder('folderA');
    navigateToEditor('n1');
    expect(mobileState.screen).toBe('editor');

    // Back from the note lands back in the folder it was opened from,
    // not the view root.
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.screen).toBe('home');
    expect(mobileState.currentFolderId).toBe('folderA');
    cleanup();
  });

  it('backs out of a bucket switch to the previous bucket', () => {
    const cleanup = installMobileHistoryNav();
    setMobileView('favourite');
    expect(mobileState.view).toBe('favourite');

    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.view).toBe('home');
    expect(mobileState.currentFolderId).toBeNull();
    cleanup();
  });

  it('keeps the place of a list for back, not for opening it again', () => {
    const place = { view: '', scrollTop: 900, keys: [], offset: 0 };
    const cleanup = installMobileHistoryNav();
    listPlaces.set(listKey('home', null), place);
    setCurrentFolder('f1');
    listPlaces.set(listKey('home', 'f1'), place);
    navigateToEditor('n1');
    window.dispatchEvent(new PopStateEvent('popstate'));
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(listPlaces.size).toBe(2);
    setCurrentFolder('f1');
    expect([...listPlaces.keys()]).toEqual([listKey('home', null)]);
    cleanup();
  });

  it('every level leaves a folder that is gone, and back never does nothing', async () => {
    const back = vi.spyOn(window.history, 'back').mockImplementation(() => {
      window.dispatchEvent(new PopStateEvent('popstate'));
    });
    const cleanup = installMobileHistoryNav();
    setCurrentFolder('outer');
    setCurrentFolder('gone');
    navigateToEditor('n1');
    const nearest = (_: string, id: string) => (id === 'gone' ? 'outer' : id);
    expect(leaveGoneFolders({ nearest, nameOf: String })).toBe('gone');
    expect(leaveGoneFolders({ nearest, nameOf: String })).toBeNull();
    await Promise.resolve();
    expect(back).toHaveBeenCalledTimes(1);
    expect(mobileState.screen).toBe('editor');
    expect(mobileState.currentFolderId).toBe('outer');

    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.screen).toBe('home');
    expect(mobileState.currentFolderId).toBe('outer');
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.currentFolderId).toBeNull();
    cleanup();
    back.mockRestore();
  });

  it('a sidebar view takes the place of the list, and back walks out of it', () => {
    const cleanup = installMobileHistoryNav();
    openSideView('journal', 'calendar');
    expect(mobileState.screen).toBe('side');
    navigateToEditor('n1');
    expect(mobileState.screen).toBe('editor');

    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.screen).toBe('side');
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.screen).toBe('home');
    expect(mobileState.sideView).toBeNull();
    cleanup();
  });

  it('keeps the open note beside the list while folders and views change', async () => {
    const cleanup = installMobileHistoryNav();
    const back = vi.spyOn(window.history, 'back').mockImplementation(() => {});
    navigateToEditor('n1');
    setCurrentFolder('f1');
    openSideView('journal', 'calendar');
    // A tablet's list pane swaps the open note in place.
    navigateToEditor('n2', { replace: true });
    pushState.mockClear();
    setActiveNote.mockClear();

    // Leaving the sidebar view drops its level, and n2 stays open.
    closeSideView();
    expect(mobileState.sideView).toBeNull();
    expect(mobileState.currentFolderId).toBe('f1');
    expect(setActiveNote).toHaveBeenLastCalledWith('n2');
    await Promise.resolve();
    expect(back).toHaveBeenCalledTimes(1);
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.currentFolderId).toBe('f1');

    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.currentFolderId).toBeNull();
    expect(mobileState.screen).toBe('editor');
    expect(pushState).not.toHaveBeenCalled();
    back.mockRestore();
    cleanup();
  });

  it('leaving a sidebar view keeps a note opened beside it in place', () => {
    const cleanup = installMobileHistoryNav();
    openSideView('journal', 'calendar');
    // A day's note, opened from the calendar, pushes a level.
    navigateToEditor('n1');
    pushState.mockClear();

    closeSideView();
    expect(mobileState.sideView).toBeNull();
    expect(mobileState.screen).toBe('editor');
    expect(pushState).not.toHaveBeenCalled();
    cleanup();
  });

  it('a note swapped in place stays open while back walks the list out', () => {
    const cleanup = installMobileHistoryNav();
    navigateToEditor('n1');
    setCurrentFolder('f1');
    navigateToEditor('n2', { replace: true });
    setActiveNote.mockClear();

    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.currentFolderId).toBeNull();
    expect(mobileState.screen).toBe('editor');
    expect(setActiveNote).toHaveBeenLastCalledWith('n2');
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.screen).toBe('home');
    cleanup();
  });

  it('closeSideView drops its own level under an open sheet', async () => {
    const cleanup = installMobileHistoryNav();
    const back = vi.spyOn(window.history, 'back').mockImplementation(() => {});
    navigateToEditor('n1');
    openSideView('journal', 'calendar');
    const closeSheet = vi.fn();
    openNavOverlay('details', closeSheet);

    closeSideView();
    expect(mobileState.sideView).toBeNull();
    await Promise.resolve();
    expect(back).toHaveBeenCalledTimes(1);
    window.dispatchEvent(new PopStateEvent('popstate'));
    // The sheet keeps its level: the next Back closes it, the one after
    // that the note.
    expect(closeSheet).not.toHaveBeenCalled();
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(closeSheet).toHaveBeenCalledTimes(1);
    expect(mobileState.screen).toBe('editor');
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.screen).toBe('home');
    back.mockRestore();
    cleanup();
  });

  it('a level closed before its deferred entry is written never reaches history', async () => {
    const cleanup = installMobileHistoryNav();
    const back = vi.spyOn(window.history, 'back').mockImplementation(() => {});
    openNavOverlay('menu', vi.fn());
    closeNavOverlay('menu');
    await Promise.resolve();
    expect(back).toHaveBeenCalledTimes(1);
    pushState.mockClear();

    // A sheet opens and closes while the menu's pop is still on its way.
    openNavOverlay('sheet', vi.fn());
    closeNavOverlay('sheet');
    await Promise.resolve();
    // One back() only: a second would leave the page from its first entry.
    expect(back).toHaveBeenCalledTimes(1);

    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(pushState).not.toHaveBeenCalled();
    // Nothing is left pending, so the next level pushes at once.
    setCurrentFolder('f1');
    expect(pushState).toHaveBeenCalledTimes(1);
    back.mockRestore();
    cleanup();
  });

  it('a level pushed while a reclaim is in flight waits for its pop', async () => {
    const cleanup = installMobileHistoryNav();
    const back = vi.spyOn(window.history, 'back').mockImplementation(() => {});
    // A tap closes the menu on pointerdown and opens a folder on click.
    openNavOverlay('menu', vi.fn());
    closeNavOverlay('menu');
    await Promise.resolve();
    expect(back).toHaveBeenCalledTimes(1);
    pushState.mockClear();

    setCurrentFolder('f1');
    expect(pushState).not.toHaveBeenCalled();
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(pushState).toHaveBeenCalledTimes(1);
    expect(mobileState.currentFolderId).toBe('f1');

    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.currentFolderId).toBeNull();
    back.mockRestore();
    cleanup();
  });

  it('reinstalling the history nav clears a leftover note stack', () => {
    installMobileHistoryNav()();
    // A fresh mount must not inherit the previous shell's stack: a pop
    // with an empty stack goes straight home.
    const cleanup = installMobileHistoryNav();
    mobileState.screen = 'editor';
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.screen).toBe('home');
    cleanup();
  });
});

describe('nav overlays', () => {
  it('openNavOverlay records a history entry', () => {
    const cleanup = installMobileHistoryNav();
    openNavOverlay('settings', vi.fn());
    expect(pushState).toHaveBeenCalledWith('', {});
    cleanup();
  });

  it('the system back button dismisses the top overlay and leaves the base screen', () => {
    const cleanup = installMobileHistoryNav();
    mobileState.screen = 'editor';
    const close = vi.fn();
    openNavOverlay('settings', close);

    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(close).toHaveBeenCalledTimes(1);
    // Only the overlay was dismissed — the editor underneath stays put.
    expect(mobileState.screen).toBe('editor');
    cleanup();
  });

  it('a UI-initiated close reclaims the history entry and swallows the resulting pop', async () => {
    const cleanup = installMobileHistoryNav();
    mobileState.screen = 'editor';
    const back = vi.spyOn(window.history, 'back').mockImplementation(() => {});
    const close = vi.fn();
    openNavOverlay('vault', close);

    // The surface closed itself (X / backdrop) and reports it:
    closeNavOverlay('vault');
    await Promise.resolve();
    expect(back).toHaveBeenCalledTimes(1);

    // The bookkeeping pop must neither re-run close() nor reset the screen.
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(close).not.toHaveBeenCalled();
    expect(mobileState.screen).toBe('editor');

    back.mockRestore();
    cleanup();
  });

  it('closeNavOverlay for an already-popped overlay is a no-op', () => {
    const cleanup = installMobileHistoryNav();
    const back = vi.spyOn(window.history, 'back').mockImplementation(() => {});
    openNavOverlay('settings', vi.fn());

    // System back pops it off the stack…
    window.dispatchEvent(new PopStateEvent('popstate'));
    // …so a late UI close must not touch history again.
    closeNavOverlay('settings');
    expect(back).not.toHaveBeenCalled();

    back.mockRestore();
    cleanup();
  });

  it('back falls through to editor→home once every overlay is dismissed', () => {
    const cleanup = installMobileHistoryNav();
    mobileState.screen = 'editor';
    openNavOverlay('notifications', vi.fn());

    // First back closes the overlay (editor preserved)…
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.screen).toBe('editor');
    // …the next returns home.
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.screen).toBe('home');
    cleanup();
  });

  it('system back pops nested overlays one level at a time', () => {
    const cleanup = installMobileHistoryNav();
    mobileState.screen = 'editor';
    // e.g. settings open (outer), then drilled into a category (inner).
    const closeOuter = vi.fn();
    const closeInner = vi.fn();
    openNavOverlay('settings', closeOuter);
    openNavOverlay('settings-category', closeInner);

    // First back dismisses only the inner level (detail → overview)…
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(closeInner).toHaveBeenCalledTimes(1);
    expect(closeOuter).not.toHaveBeenCalled();
    // …the second closes the outer level, editor still underneath.
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(closeOuter).toHaveBeenCalledTimes(1);
    expect(mobileState.screen).toBe('editor');
    cleanup();
  });

  it('a forward navigation from inside an overlay takes over its history entry', () => {
    const cleanup = installMobileHistoryNav();
    const back = vi.spyOn(window.history, 'back').mockImplementation(() => {});
    const close = vi.fn();
    // A note opened from the batch selection or a sheet's link.
    openNavOverlay('sheet', close);
    pushState.mockClear();

    navigateToEditor('n1');
    expect(close).toHaveBeenCalledTimes(1);
    // The sheet's entry is reused, and its late UI close is a no-op.
    expect(pushState).not.toHaveBeenCalled();
    closeNavOverlay('sheet');
    expect(back).not.toHaveBeenCalled();

    // One back returns home, with no sheet left to close first.
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(mobileState.screen).toBe('home');
    expect(close).toHaveBeenCalledTimes(1);

    back.mockRestore();
    cleanup();
  });

  it('openNavOverlay is a no-op until the mobile history nav is installed', () => {
    openNavOverlay('dialog', vi.fn());
    expect(pushState).not.toHaveBeenCalled();
  });

  it('reclaims nested overlays UI-closed together with one pop', async () => {
    const cleanup = installMobileHistoryNav();
    mobileState.screen = 'editor';
    const go = vi.spyOn(window.history, 'go').mockImplementation(() => {});
    const closeOuter = vi.fn();
    const closeInner = vi.fn();
    openNavOverlay('settings', closeOuter);
    openNavOverlay('settings-category', closeInner);

    // Both levels dismissed by their own UI in the same tick (closing
    // settings while drilled into a category collapses both at once).
    closeNavOverlay('settings-category');
    closeNavOverlay('settings');
    await Promise.resolve();
    expect(go).toHaveBeenCalledTimes(1);
    expect(go).toHaveBeenCalledWith(-2);

    // The bookkeeping pop must neither re-run a close() nor leak into the
    // base screen underneath.
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(closeOuter).not.toHaveBeenCalled();
    expect(closeInner).not.toHaveBeenCalled();
    expect(mobileState.screen).toBe('editor');

    go.mockRestore();
    cleanup();
  });

  it('an overlay opened as another closes takes over its entry', async () => {
    const cleanup = installMobileHistoryNav();
    const back = vi.spyOn(window.history, 'back').mockImplementation(() => {});
    // A menu item that opens a sheet: the menu closes, the sheet opens.
    openNavOverlay('menu', vi.fn());
    pushState.mockClear();
    const closeSheet = vi.fn();
    closeNavOverlay('menu');
    openNavOverlay('sheet', closeSheet);
    await Promise.resolve();
    expect(pushState).not.toHaveBeenCalled();
    expect(back).not.toHaveBeenCalled();

    // The next Back closes the sheet rather than being swallowed.
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(closeSheet).toHaveBeenCalledTimes(1);

    back.mockRestore();
    cleanup();
  });
});
