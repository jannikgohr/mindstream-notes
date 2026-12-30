<script lang="ts">
  import { untrack } from 'svelte';
  import { dateLocale } from '$lib/date-time';
  import { tUi, tUiCount, tUiFormat } from '$lib/settings/i18n.svelte';
  /**
   * Note browser body: filters the tree by the active view + folder,
   * applies the search query, then renders as either a vertical list or
   * a 2-column grid. Folder taps drill in; note taps bubble up via
   * `onOpenNote` so the parent can route to the editor screen.
   *
   * Each row carries a "…" trigger that opens the desktop file tree's
   * context menu (file-explorer-menu.ts), minus its open entries, with a
   * folder's create entries in one "New" submenu and "Move to…" opening the
   * folder picker. Selecting one item adds the same menu to the selection bar.
   *
   * Shared folders use the same source filter as desktop so accepted
   * collection shares appear in the mobile Shared bucket too.
   */
  import {
    Circle,
    CircleCheck,
    Folder,
    FolderInput,
    Loader2,
    MoreVertical,
    Trash2,
    TriangleAlert,
    X
  } from '@lucide/svelte';
  import FavouriteStar from '$lib/components/FavouriteStar.svelte';
  import LoadFailed from '$lib/components/LoadFailed.svelte';
  import type { TreeNode } from '$lib/api';
  import {
    explainFolderProblems,
    folderProblems,
    folderProblemsLabel
  } from '$lib/notifications/problems';
  import { markersByRow, shownTree } from '$lib/sync/quarantine-markers';
  import NoteKindIcon from '$lib/components/NoteKindIcon.svelte';
  import {
    emptyTrash as emptyTrashStore,
    loadTree,
    moveCollectionTo,
    moveManyTo,
    moveNoteTo,
    renameCollection,
    renameNote,
    restoreMany as restoreManyItems,
    tree
  } from '$lib/stores/tree.svelte';
  import { trashWithUndo } from '$lib/components/trash-with-undo';
  import { ui } from '$lib/state.svelte';
  import { sortOrderKey, sortTree } from '$lib/sort';
  import {
    nodesForDesktopSource,
    purgeableNotesIn,
    stillListed,
    sharedBatchIsEditable,
    sharedFolderIsEditable,
    trashItemWritable,
    trashView,
    type DesktopNoteSource
  } from '$lib/stores/note-source.svelte';
  import { itemsMoveRefusal } from '$lib/stores/move-rules';
  import { trashPurgeCount } from '$lib/stores/trash-count.svelte';
  import TrashScopeTabs from '$lib/components/TrashScopeTabs.svelte';
  import {
    clearTagFilter,
    filterNodesByTags,
    tagFilter
  } from '$lib/stores/tag-filter.svelte';
  import ContextMenu from '$lib/components/ContextMenu.svelte';
  import {
    nodeKey,
    selectionKeyForItem
  } from '$lib/components/file-explorer-helpers';
  import {
    drawnKey,
    rowList,
    rowWindow
  } from '$lib/components/row-window.svelte';
  import type { MenuItem } from '$lib/components/context-menu-types';
  import {
    createMenuBuilder,
    tidySeparators,
    type MenuBuildContext
  } from '$lib/components/file-explorer-menu';
  import {
    convertPdfNote,
    isSharedAnchor,
    leaveShared,
    purgeItems,
    runNoteExporter,
    sharedItemEditable,
    stopSharing
  } from '$lib/components/file-tree-actions';
  import { alert, confirm } from '$lib/components/confirm-dialog.svelte';
  import { pullProgress } from '$lib/sync/pull-progress.svelte';
  import { refusedWhileArriving } from '$lib/sync/trash-while-arriving';
  import PullFailed from '$lib/sync/PullFailed.svelte';
  import { waitSign } from '$lib/wait-sign.svelte';
  import MoveToSheet, { type MoveTarget } from './MoveToSheet.svelte';
  import NameInputSheet from './NameInputSheet.svelte';
  import { toErrorMessage } from '$lib/api/errors';
  import { nameFailure, toastRefusal } from '$lib/account/refusal';
  import {
    clearMobileBatchSelection,
    isFavourite,
    isMobileBatchSelected,
    listKey,
    listPlaces,
    mobileBatchSelection,
    mobileState,
    setCurrentFolder,
    setMobileBatchSelection,
    toggleFavourite,
    toggleMobileBatchItem,
    useNavOverlay,
    type MobileBatchItem,
    type MobileView
  } from './state.svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import {
    startCreate,
    startPdfImport,
    startTemplateCreate
  } from './create.svelte';

  interface Props {
    onOpenNote: (id: string) => void;
    /**
     * Reserve scrollable space for MobileFab's collapsed two-button stack.
     * This keeps the final rows and their context-menu triggers reachable.
     */
    reserveFabSpace?: boolean;
    /** The note open beside the list, on a tablet; its row is marked. */
    openNoteId?: string | null;
    /** A tablet hides the list beside a note without unmounting it. */
    hidden?: boolean;
    /** The line above the list says that notes are on their way. */
    notesComing?: boolean;
  }
  let {
    onOpenNote,
    reserveFabSpace = false,
    openNoteId = null,
    hidden = false,
    notesComing = false
  }: Props = $props();

  /** Locate the children of a given folder id (or roots when null). */
  function childrenOf(folderId: string | null, roots: TreeNode[]): TreeNode[] {
    if (folderId === null) return roots;
    const stack: TreeNode[] = [...roots];
    while (stack.length) {
      const node = stack.pop()!;
      if (node.kind === 'folder') {
        if (node.id === folderId) return node.children;
        stack.push(...node.children);
      }
    }
    return [];
  }

  const EMPTY_SORT_CONTEXT = { notesById: {}, collectionsById: {} };
  const sortedTree = $derived.by(() => {
    const strategy = ui.sortStrategy;
    if (strategy === 'modified') void tree.modifiedVersion;
    const ctx =
      strategy === 'alphabetical'
        ? EMPTY_SORT_CONTEXT
        : {
            notesById: tree.notesById,
            collectionsById: tree.collectionsById
          };
    return sortTree(tree.tree, strategy, ctx, ui.sortDirection);
  });

  // Pick the source set based on the active bottom-nav bucket. Each
  // branch returns the nodes that should appear at the current
  // currentFolderId (or "view root" when null).
  const nodes = $derived.by<TreeNode[]>(() => {
    const view = mobileState.view;
    const folderId = mobileState.currentFolderId;

    if (view === 'trash') {
      // Roots are the trashed notes and folders; drill-down follows normal
      // folder structure.
      if (folderId !== null) return childrenOf(folderId, sortedTree);
      return nodesForDesktopSource(
        'trash',
        sortedTree,
        tree.notesById,
        tree.collectionsById,
        trashView.scope
      );
    }

    if (view === 'favourite') {
      // Flat list, no folder drill-down (favourites span folders), without
      // what is in the trash.
      return nodesForDesktopSource(
        'favourites',
        sortedTree,
        tree.notesById,
        tree.collectionsById
      );
    }

    if (view === 'shared') {
      const sharedRoots = nodesForDesktopSource(
        'shared',
        sortedTree,
        tree.notesById,
        tree.collectionsById
      );
      return folderId === null
        ? sharedRoots
        : childrenOf(folderId, sharedRoots);
    }

    // view === 'home': skip the trash and shared-with-me roots.
    const homeRoots = nodesForDesktopSource(
      'home',
      sortedTree,
      tree.notesById,
      tree.collectionsById
    );
    return folderId === null ? homeRoots : childrenOf(folderId, homeRoots);
  });

  // Nothing is open in this list, so a folder deeper down is marked on the
  // row that leads to it.
  const heldFolders = $derived(folderProblems());
  const heldMarkers = $derived(
    heldFolders.length === 0
      ? null
      : markersByRow(heldFolders, shownTree(nodes, {}))
  );

  // Free-text search lives in the global SearchDialog now (mobile and
  // desktop share the Rust-backed scorer). The list itself stays a plain
  // tree view; the top-bar's search pill opens the dialog.
  const visible = $derived<TreeNode[]>(
    filterNodesByTags(nodes, tree.notesById, tagFilter.tags, tagFilter.created)
  );
  const loadingSign = waitSign(() => !tree.ready);
  const filtering = $derived(tagFilter.tags.length > 0);
  // A selection must not carry rows the filter hides into a batch action.
  const filterKey = $derived(tagFilter.tags.join('\n'));
  let selectedFilterKey = untrack(() => filterKey);
  $effect(() => {
    if (filterKey === selectedFilterKey) return;
    selectedFilterKey = filterKey;
    clearMobileBatchSelection();
  });
  let listEl = $state<HTMLElement | null>(null);
  // No rows while a message is in their place, so that the window measures
  // them once they show.
  const rows = $derived(rowList(tree.ready ? visible : []));
  let pressed = $state<string | null>(null);
  const drawnRows = rowWindow({
    scroller: () => listEl,
    rows: () => rows,
    view: () =>
      [
        mobileState.view,
        mobileState.displayMode,
        mobileState.currentFolderId,
        trashView.scope,
        sortOrderKey(ui.sortStrategy, ui.sortDirection),
        filterKey
      ].join('\n'),
    // A fling can move on before the browser ends the press, and tells only
    // the row pressed. Without it a long press would go on and select it.
    keep: () => [pressed],
    places: {
      kept: listPlaces,
      list: () => listKey(mobileState.view, mobileState.currentFolderId),
      // Editing a note moves it to the top of a list sorted by date.
      ignore: () =>
        ui.activeNoteId &&
        selectionKeyForItem({ kind: 'note', id: ui.activeNoteId })
    }
  });
  const visibleItems = $derived<MobileBatchItem[]>(
    visible.map((node) => ({ kind: node.kind, id: node.id }))
  );
  // An item that leaves the list (deleted, moved away) leaves the selection.
  $effect(() => {
    const shown = new Set(
      visibleItems.map((item) => `${item.kind}:${item.id}`)
    );
    const kept = mobileBatchSelection.items.filter((item) =>
      shown.has(`${item.kind}:${item.id}`)
    );
    if (kept.length !== mobileBatchSelection.items.length)
      setMobileBatchSelection(kept);
  });
  const batchMode = $derived(mobileBatchSelection.active);
  useNavOverlay(() => batchMode, clearMobileBatchSelection);
  const hasBatchSelection = $derived(mobileBatchSelection.items.length > 0);
  // Read-only shared items in the trash can't be restored or deleted, and a
  // Shared batch needs one editable scope, as on desktop.
  const batchActionable = $derived.by(() => {
    if (!hasBatchSelection) return false;
    const items = mobileBatchSelection.items;
    if (mobileState.view === 'trash') {
      return items.every((item) =>
        trashItemWritable(item, tree.notesById, tree.collectionsById)
      );
    }
    if (mobileState.view === 'shared') {
      return sharedBatchIsEditable(items, tree.notesById, tree.collectionsById);
    }
    return true;
  });
  // Trash restores here instead, which the store checks.
  const batchMovable = $derived(
    batchActionable &&
      (mobileState.view === 'trash' ||
        itemsMoveRefusal(
          mobileBatchSelection.items,
          tree.notesById,
          tree.collectionsById
        ) === null)
  );
  const allVisibleSelected = $derived(
    visibleItems.length > 0 &&
      visibleItems.every((item) => isMobileBatchSelected(item))
  );
  const showTrashRootActions = $derived(
    mobileState.view === 'trash' && mobileState.currentFolderId === null
  );
  const trashPurge = trashPurgeCount(() => showTrashRootActions);
  // With a tag filter on, only the notes it shows go.
  const filteredTrash = $derived(
    showTrashRootActions && filtering
      ? purgeableNotesIn(visible, tree.notesById, tree.collectionsById)
      : null
  );
  const trashRootItemCount = $derived(
    filteredTrash?.length ?? (showTrashRootActions ? trashPurge.count : 0)
  );
  const trashRootEmpty = $derived(trashRootItemCount === 0);
  const emptyTrashLabel = $derived(
    filteredTrash
      ? tUiCount('mobile.deleteFilteredTrash', filteredTrash.length)
      : tUi('mobile.deleteAllPermanently')
  );

  // Made anew with the list, so that it follows the device's time zone.
  const dayFormat = $derived.by(() => {
    void visible;
    return new Intl.DateTimeFormat(dateLocale());
  });

  function previewFor(noteId: string): string {
    void tree.modifiedVersion;
    const n = tree.notesById[noteId];
    if (!n) return '';
    try {
      return dayFormat.format(new Date(n.modified));
    } catch {
      return n.modified ?? '';
    }
  }

  function handleNodeTap(node: TreeNode) {
    if (node.kind === 'folder') setCurrentFolder(node.id);
    else onOpenNote(node.id);
  }

  function itemForNode(node: TreeNode): MobileBatchItem {
    return { kind: node.kind, id: node.id };
  }

  function selectNode(node: TreeNode) {
    const item = itemForNode(node);
    if (batchMode) {
      if (!isMobileBatchSelected(item)) {
        setMobileBatchSelection([...mobileBatchSelection.items, item]);
      }
    } else {
      setMobileBatchSelection([item]);
    }
  }

  function toggleNodeSelection(node: TreeNode) {
    toggleMobileBatchItem(itemForNode(node));
  }

  function toggleVisibleSelection() {
    if (allVisibleSelected) setMobileBatchSelection([]);
    else setMobileBatchSelection(visibleItems);
  }

  let longPressTimer: ReturnType<typeof setTimeout> | null = null;
  let suppressNextTap = false;

  function clearLongPressTimer() {
    if (!longPressTimer) return;
    clearTimeout(longPressTimer);
    longPressTimer = null;
  }

  function beginLongPress(e: PointerEvent, node: TreeNode) {
    if (e.pointerType === 'mouse' && e.button !== 0) return;
    pressed = nodeKey(node);
    clearLongPressTimer();
    longPressTimer = setTimeout(() => {
      suppressNextTap = true;
      selectNode(node);
      longPressTimer = null;
    }, 500);
  }

  function cancelLongPress() {
    clearLongPressTimer();
  }

  function handleNodePress(node: TreeNode) {
    if (suppressNextTap) {
      suppressNextTap = false;
      return;
    }
    if (batchMode) toggleNodeSelection(node);
    else handleNodeTap(node);
  }

  function emptyStateMessage(): string {
    if (notesComing || pullProgress.unsettled) return '';
    if (filtering) return tUi('tagFilter.noMatches');
    const folder = mobileState.currentFolderId;
    if (folder && mobileState.view === 'shared') {
      return tUi(
        sharedFolderIsEditable(folder, tree.collectionsById)
          ? 'mobile.empty.folder'
          : 'mobile.empty.folderReadOnly'
      );
    }
    switch (mobileState.view) {
      case 'shared':
        return tUi('mobile.empty.shared');
      case 'favourite':
        return tUi('mobile.empty.favourite');
      case 'trash':
        if (mobileState.currentFolderId) return tUi('mobile.empty.trashFolder');
        return tUi(
          trashView.scope === 'shared'
            ? 'fileTree.empty.trashShared'
            : 'mobile.empty.trash'
        );
      default:
        return tUi(
          mobileState.currentFolderId
            ? 'mobile.empty.folder'
            : 'mobile.empty.home'
        );
    }
  }

  // ---------- Context menu + move sheet ----------

  type NodeRef = { kind: 'note' | 'folder'; id: string };

  let menuOpen = $state(false);
  let menuX = $state(0);
  let menuY = $state(0);
  let menuPlacement = $state<'below' | 'above'>('below');
  let menuItems = $state<(MenuItem | 'separator')[]>([]);
  // Building a menu is async (exporters load lazily); a newer open or a close
  // wins over a build still in flight.
  let menuToken = 0;
  // Trigger element that opened the menu — passed to ContextMenu as
  // `ignoreEl` so pointerdown on the same button doesn't close-then-
  // reopen, and consulted here to make a re-tap collapse the menu.
  let menuTriggerEl = $state<HTMLElement | null>(null);

  let moveTarget = $state<MoveTarget | null>(null);
  let renameTarget = $state<NodeRef | null>(null);
  let emptyTrashPending = $state(false);

  const MENU_SOURCE: Record<MobileView, DesktopNoteSource> = {
    home: 'home',
    shared: 'shared',
    favourite: 'favourites',
    trash: 'trash'
  };

  function menuContext(extra: Partial<MenuBuildContext>): MenuBuildContext {
    return {
      get source() {
        return MENU_SOURCE[mobileState.view];
      },
      get canCreate() {
        return mobileState.view === 'home';
      },
      get canReorganize() {
        return mobileState.view === 'home';
      },
      get emptyTrashPending() {
        return emptyTrashPending;
      },
      get trashItemCount() {
        return trashRootItemCount;
      },
      get trashScope() {
        return trashView.scope;
      },
      isSharedAnchor,
      sharedItemEditable,
      convertPdfNote: (id) => convertPdfNote(id, onOpenNote),
      startRename: (kind, id) => (renameTarget = { kind, id }),
      startMove,
      startEmptyTrash,
      leaveShared,
      stopSharing,
      runNoteExporter,
      ...extra
    };
  }

  const menuBuilder = createMenuBuilder(
    menuContext({
      groupCreateEntries: true,
      startDraft: startCreate,
      startPluginTemplateDraft: startTemplateCreate,
      startPdfImport: (parentId) => startPdfImport(parentId)
    })
  );
  // Create entries never decide whether a menu is empty, and leaving them out
  // keeps plugin scripts from running on every selection change.
  const menuCheckBuilder = createMenuBuilder(menuContext({}));

  async function itemMenu(
    t: NodeRef,
    withSelect: boolean,
    builder = menuBuilder
  ): Promise<(MenuItem | 'separator')[]> {
    // Keyboard shortcuts mean nothing on a phone.
    const items = (await builder.menuItemsForTarget(t)).map((item) =>
      item === 'separator' ? item : { ...item, shortcut: undefined }
    );
    if (!withSelect) return items;
    // The select icon mirrors the row checkbox: it shows the state the tap
    // leads to.
    const selected = isMobileBatchSelected(t);
    return tidySeparators([
      {
        label: tUi(selected ? 'mobile.menu.unselect' : 'mobile.menu.select'),
        icon: selected ? Circle : CircleCheck,
        onSelect: () => toggleMobileBatchItem(t)
      },
      'separator',
      ...items
    ]);
  }

  async function openContextMenu(
    e: MouseEvent,
    target: NodeRef,
    fromSelectionBar = false
  ) {
    e.stopPropagation();
    const trigger = e.currentTarget as HTMLElement;
    if (menuOpen && menuTriggerEl === trigger) {
      closeMenu();
      return;
    }
    const token = ++menuToken;
    const items = await itemMenu(target, !fromSelectionBar);
    // A tab or folder change while the menu was built removes its row.
    if (token !== menuToken || !trigger.isConnected || items.length === 0)
      return;
    const r = trigger.getBoundingClientRect();
    // Right-align the menu with the trigger; ContextMenu clamps it to the
    // viewport. The selection bar sits at the bottom, so its menu opens up.
    menuX = r.right - 200;
    menuY = fromSelectionBar ? r.top - 4 : r.bottom + 4;
    menuPlacement = fromSelectionBar ? 'above' : 'below';
    menuItems = items;
    menuTriggerEl = trigger;
    menuOpen = true;
  }

  function closeMenu() {
    menuToken += 1;
    menuOpen = false;
    menuItems = [];
    menuTriggerEl = null;
  }

  // Close what the hidden list shows in place, or Back would first close
  // something the user can't see.
  $effect(() => {
    if (!hidden) return;
    untrack(() => {
      clearLongPressTimer();
      suppressNextTap = false;
      closeMenu();
      moveTarget = null;
      renameTarget = null;
      clearMobileBatchSelection();
    });
  });

  // The selection bar offers the item menu for a single selection. It skips
  // the trash, where the bar's own Restore and Delete are all there is.
  const singleSelection = $derived(
    mobileBatchSelection.items.length === 1 && mobileState.view !== 'trash'
      ? mobileBatchSelection.items[0]
      : null
  );
  let singleSelectionHasMenu = $state(false);
  $effect(() => {
    const item = singleSelection;
    singleSelectionHasMenu = false;
    if (!item) return;
    let current = true;
    void itemMenu(item, false, menuCheckBuilder).then((items) => {
      if (current) singleSelectionHasMenu = items.length > 0;
    });
    return () => {
      current = false;
    };
  });

  function nameFor(t: NodeRef): string {
    return t.kind === 'note'
      ? (tree.notesById[t.id]?.title ?? tUi('mobile.fallback.note'))
      : (tree.collectionsById[t.id]?.name ?? tUi('mobile.fallback.folder'));
  }

  function currentParentOf(t: NodeRef): string | null {
    return t.kind === 'note'
      ? (tree.notesById[t.id]?.parent_collection_id ?? null)
      : (tree.collectionsById[t.id]?.parent_collection_id ?? null);
  }

  async function commitRename(name: string): Promise<string | void> {
    const t = renameTarget;
    if (!t || name === nameFor(t)) return;
    try {
      if (t.kind === 'note') await renameNote(t.id, name);
      else await renameCollection(t.id, name);
    } catch (err) {
      console.error('[mobile] rename failed', err);
      return nameFailure('fileTree.renameFailed', name, err);
    }
  }

  function startMove(t: NodeRef) {
    moveTarget = {
      kind: t.kind,
      id: t.id,
      currentParent: currentParentOf(t)
    };
  }

  function startBatchMove() {
    if (mobileBatchSelection.items.length === 0) return;
    if (mobileState.view === 'trash') {
      void restoreManyItems([...mobileBatchSelection.items]).then(() =>
        clearMobileBatchSelection()
      );
      return;
    }
    moveTarget = {
      kind: 'batch',
      items: [...mobileBatchSelection.items],
      currentParent: null
    };
  }

  async function commitMove(destination: string | null) {
    const t = moveTarget;
    moveTarget = null;
    if (!t) return;
    try {
      if (t.kind === 'batch') {
        await moveManyTo(t.items, destination);
        clearMobileBatchSelection();
      } else if (t.kind === 'note') {
        await moveNoteTo(t.id, destination);
      } else {
        await moveCollectionTo(t.id, destination);
      }
    } catch (err) {
      toastRefusal(err);
    }
  }

  async function startBatchDelete() {
    const items = [...mobileBatchSelection.items];
    const count = items.length;
    if (count === 0) return;
    if (mobileState.view !== 'trash') {
      clearMobileBatchSelection();
      await trashWithUndo(items);
      return;
    }
    if (
      !(await confirm({
        title: tUi('fileTree.confirm.purge.title'),
        message: tUiCount('fileTree.confirm.purge.batch', count),
        confirmLabel: tUi('fileTree.menu.delete'),
        destructive: true
      }))
    ) {
      return;
    }
    if (await purgeItems(items)) clearMobileBatchSelection();
  }

  async function startEmptyTrash() {
    if (emptyTrashPending || trashRootEmpty) return;
    const notes = filteredTrash;
    if (
      !(await confirm({
        title: emptyTrashLabel,
        message: notes
          ? tUiCount('fileTree.confirm.emptyFilteredTrash', notes.length)
          : tUi('mobile.confirm.emptyTrash'),
        confirmLabel: tUi(
          notes ? 'fileTree.menu.delete' : 'mobile.confirm.deleteAll'
        ),
        destructive: true
      }))
    ) {
      return;
    }
    if (await refusedWhileArriving(notes)) return;

    emptyTrashPending = true;
    try {
      await emptyTrashStore(notes && stillListed(notes, filteredTrash));
    } catch (err) {
      console.error('[mobile] empty trash failed', err);
      await alert({
        title: tUi('data.emptyTrash.failed.title'),
        message: toErrorMessage(err)
      });
    } finally {
      emptyTrashPending = false;
    }
  }
</script>

<div
  bind:this={listEl}
  class:fab-space={reserveFabSpace}
  class="mobile-note-list flex-1 overflow-y-auto px-3 pt-3"
>
  {#if tree.error}
    <LoadFailed
      class="px-1 pb-3 pt-2 text-sm"
      message={`${tUi('fileTree.error')}: ${tree.error}`}
      onRetry={() => void loadTree()}
      busy={tree.loading}
    />
  {/if}
  {#if !tree.ready || loadingSign.shown}
    {#if loadingSign.shown && !tree.error}
      <p class="px-1 py-2 text-sm text-muted-foreground">
        {tUi('fileTree.loading')}
      </p>
    {/if}
  {:else}
    {#if batchMode}
      <div
        class="sticky top-0 z-20 mb-3 flex items-center gap-2 rounded-md border border-border bg-card/95 px-3 py-2 shadow-sm backdrop-blur"
      >
        <span class="min-w-0 flex-1 truncate text-sm font-semibold">
          {tUiFormat('mobile.batch.selected', {
            count: mobileBatchSelection.items.length
          })}
        </span>
        <button
          type="button"
          class="shrink-0 rounded-md px-2 py-1 text-xs font-medium text-primary hover:bg-accent"
          onclick={toggleVisibleSelection}
        >
          {tUi(
            allVisibleSelected
              ? 'mobile.batch.unselectAll'
              : 'mobile.batch.selectAll'
          )}
        </button>
        <button
          type="button"
          class="shrink-0 rounded-md p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
          onclick={clearMobileBatchSelection}
          aria-label={tUi('mobile.cancelSelection')}
          use:tooltip={tUi('mobile.cancel')}
        >
          <X class="size-4" />
        </button>
      </div>
    {/if}

    {#if !batchMode && showTrashRootActions}
      <TrashScopeTabs
        class="mb-3 text-sm [&>button]:min-h-11 [&>button]:px-3"
      />
    {/if}

    {#if !batchMode && showTrashRootActions && trashView.scope === 'vault' && !trashRootEmpty}
      <div class="mb-3 flex justify-start">
        <button
          type="button"
          class="inline-flex h-9 max-w-full shrink-0 items-center justify-center gap-1.5 rounded-md bg-destructive px-3 text-xs font-semibold text-destructive-foreground shadow-sm transition-colors hover:bg-destructive/90 disabled:cursor-not-allowed disabled:opacity-50"
          onclick={() => void startEmptyTrash()}
          disabled={trashRootEmpty || emptyTrashPending}
          aria-label={filteredTrash
            ? emptyTrashLabel
            : tUi('mobile.deleteAllTrash')}
          use:tooltip={emptyTrashLabel}
        >
          {#if emptyTrashPending}
            <Loader2 class="size-3.5 animate-spin" />
          {:else}
            <Trash2 class="size-3.5" />
          {/if}
          <span class="truncate">{emptyTrashLabel}</span>
        </button>
      </div>
    {/if}

    {#if visible.length === 0}
      {#if pullProgress.failed && !notesComing && !tree.error}
        <PullFailed class="items-center px-1 py-6 text-center text-sm" />
      {:else if !tree.error}
        <p class="px-1 py-6 text-center text-sm text-muted-foreground">
          {emptyStateMessage()}
        </p>
      {/if}
      {#if filtering}
        <div class="flex justify-center">
          <button
            type="button"
            class="h-11 rounded-md px-4 text-sm text-accent-brand transition-colors hover:bg-accent"
            onclick={clearTagFilter}>{tUi('tagFilter.clear')}</button
          >
        </div>
      {/if}
    {:else if mobileState.displayMode === 'grid'}
      <div class="grid grid-cols-[repeat(auto-fill,minmax(8.5rem,1fr))] gap-2">
        {#each drawnRows.drawn(visible) as node (drawnKey(node))}
          {#if node.kind === 'gap'}
            <div class="col-span-full" style:height="{node.height}px"></div>
          {:else}
            {@const fav = node.kind === 'note' && isFavourite(node.id)}
            {@const selected = isMobileBatchSelected(itemForNode(node))}
            {@const noteKind =
              node.kind === 'note' ? tree.notesById[node.id]?.note_kind : null}
            <!-- Wrapper is a div so the favourite-toggle button can sit inside
             alongside the primary tap target without nesting <button>s. -->
            {@const isOpen = node.kind === 'note' && node.id === openNoteId}
            <div
              data-row={nodeKey(node)}
              class="relative h-32 rounded-lg border bg-card shadow-sm {isOpen
                ? 'border-accent-brand'
                : 'border-border'}"
              class:ring-2={selected}
              class:ring-ring={selected}
            >
              <button
                type="button"
                class="flex h-full w-full flex-col items-start gap-1.5 rounded-lg p-3 pr-11 text-left hover:bg-accent/50"
                onclick={() => handleNodePress(node)}
                onpointerdown={(e) => beginLongPress(e, node)}
                onpointerup={cancelLongPress}
                onpointerleave={cancelLongPress}
                onpointercancel={cancelLongPress}
                oncontextmenu={(e) => e.preventDefault()}
              >
                <span class="flex items-center gap-1.5">
                  {#if batchMode}
                    {@render selectionToggle(node, selected)}
                  {/if}
                  {#if node.kind === 'folder'}
                    <Folder class="size-5 text-folder-icon" />
                  {:else}
                    <NoteKindIcon
                      kind={noteKind}
                      class="size-5 text-muted-foreground"
                    />
                  {/if}
                </span>
                <span
                  class="line-clamp-2 max-w-full text-sm font-medium wrap-anywhere"
                  >{node.name}</span
                >
                {#if node.kind === 'note'}
                  <span class="mt-auto text-xs text-muted-foreground">
                    {previewFor(node.id)}
                  </span>
                {/if}
              </button>
              {#if !batchMode}
                <div
                  class="absolute right-1 top-1 flex flex-col items-center gap-0.5"
                >
                  {#if node.kind === 'folder'}
                    {@render heldMarker(node.id, 'size-10')}
                  {/if}
                  {#if node.kind === 'note'}
                    <button
                      type="button"
                      class="grid size-10 place-items-center rounded-full text-muted-foreground hover:text-foreground"
                      onclick={() => toggleFavourite(node.id)}
                      aria-pressed={fav}
                      aria-label={tUi(
                        fav ? 'favourite.remove' : 'favourite.add'
                      )}
                      use:tooltip={tUi(
                        fav ? 'favourite.remove' : 'favourite.add'
                      )}
                    >
                      <FavouriteStar size={16} favourited={fav} />
                    </button>
                  {/if}
                  <button
                    type="button"
                    class="grid size-10 place-items-center rounded-full text-muted-foreground hover:text-foreground"
                    onclick={(e) =>
                      void openContextMenu(e, { kind: node.kind, id: node.id })}
                    aria-label={tUi('fileTree.toolbar.more')}
                    use:tooltip={tUi('fileTree.toolbar.more')}
                  >
                    <MoreVertical class="size-4" />
                  </button>
                </div>
              {/if}
            </div>
          {/if}
        {/each}
      </div>
    {:else}
      <ul class="flex flex-col">
        {#each drawnRows.drawn(visible) as node (drawnKey(node))}
          {#if node.kind === 'gap'}
            <li role="presentation" style:height="{node.height}px"></li>
          {:else}
            {@const fav = node.kind === 'note' && isFavourite(node.id)}
            {@const selected = isMobileBatchSelected(itemForNode(node))}
            {@const noteKind =
              node.kind === 'note' ? tree.notesById[node.id]?.note_kind : null}
            {@const isOpen = node.kind === 'note' && node.id === openNoteId}
            <li
              data-row={nodeKey(node)}
              aria-setsize={visible.length}
              aria-posinset={(rows.indexOf.get(nodeKey(node)) ?? 0) + 1}
              class="flex w-full items-center gap-1 rounded-md {isOpen &&
              !selected
                ? 'bg-accent-brand/10'
                : ''}"
              class:bg-accent={selected}
            >
              {#if batchMode}
                {@render selectionToggle(node, selected, 'ml-1 shrink-0')}
              {/if}
              <button
                type="button"
                class="flex min-h-13 min-w-0 flex-1 items-center gap-3 rounded-md px-2 py-2 text-left hover:bg-accent"
                aria-current={isOpen ? 'true' : undefined}
                onclick={() => handleNodePress(node)}
                onpointerdown={(e) => beginLongPress(e, node)}
                onpointerup={cancelLongPress}
                onpointerleave={cancelLongPress}
                onpointercancel={cancelLongPress}
                oncontextmenu={(e) => e.preventDefault()}
              >
                {#if node.kind === 'folder'}
                  <Folder class="size-5 shrink-0 text-folder-icon" />
                  <!-- As tall as a note's two lines of text at any system font
                       size: rowWindow needs rows of one height. -->
                  <span class="invisible -ml-3 flex w-0 flex-col">
                    <span class="text-sm">&nbsp;</span>
                    <span class="text-xs">&nbsp;</span>
                  </span>
                {:else}
                  <NoteKindIcon
                    kind={noteKind}
                    class="size-5 shrink-0 text-muted-foreground"
                  />
                {/if}
                <span class="flex min-w-0 flex-1 flex-col">
                  <span class="truncate text-sm font-medium">{node.name}</span>
                  {#if node.kind === 'note'}
                    <span class="truncate text-xs text-muted-foreground">
                      {previewFor(node.id)}
                    </span>
                  {/if}
                </span>
              </button>
              {#if !batchMode && node.kind === 'folder'}
                {@render heldMarker(node.id, 'size-11')}
              {/if}
              {#if !batchMode && node.kind === 'note'}
                <button
                  type="button"
                  class="grid size-11 shrink-0 place-items-center rounded-full text-muted-foreground hover:text-foreground"
                  onclick={() => toggleFavourite(node.id)}
                  aria-pressed={fav}
                  aria-label={tUi(fav ? 'favourite.remove' : 'favourite.add')}
                  use:tooltip={tUi(fav ? 'favourite.remove' : 'favourite.add')}
                >
                  <FavouriteStar size={16} favourited={fav} />
                </button>
              {/if}
              {#if !batchMode}
                <button
                  type="button"
                  class="grid size-11 shrink-0 place-items-center rounded-full text-muted-foreground hover:text-foreground"
                  onclick={(e) =>
                    void openContextMenu(e, { kind: node.kind, id: node.id })}
                  aria-label={tUi('fileTree.toolbar.more')}
                  use:tooltip={tUi('fileTree.toolbar.more')}
                >
                  <MoreVertical class="size-4" />
                </button>
              {/if}
            </li>
          {/if}
        {/each}
      </ul>
    {/if}
  {/if}
</div>

{#if batchMode}
  <div
    class="flex shrink-0 items-center gap-2 border-t border-border bg-card p-3"
  >
    <!-- Shared: the sheet's targets lie outside the share, so a move there pulls items out of it. -->
    {#if mobileState.view !== 'shared'}
      <button
        type="button"
        class="inline-flex h-11 flex-1 items-center justify-center gap-2 rounded-md border border-border bg-background px-3 text-sm font-semibold hover:bg-accent disabled:cursor-not-allowed disabled:opacity-50"
        onclick={startBatchMove}
        disabled={!batchMovable}
      >
        <FolderInput class="size-4" />
        {tUi(
          mobileState.view === 'trash'
            ? 'mobile.menu.restore'
            : 'mobile.menu.moveTo'
        )}
      </button>
    {/if}
    <button
      type="button"
      class="inline-flex h-11 flex-1 items-center justify-center gap-2 rounded-md bg-destructive px-3 text-sm font-semibold text-destructive-foreground hover:bg-destructive/90 disabled:cursor-not-allowed disabled:opacity-50"
      onclick={() => void startBatchDelete()}
      disabled={!batchActionable}
    >
      <Trash2 class="size-4" />
      {tUi('mobile.menu.delete')}
    </button>
    {#if singleSelection && singleSelectionHasMenu}
      {@const item = singleSelection}
      <button
        type="button"
        class="grid size-11 shrink-0 place-items-center rounded-md border border-border bg-background hover:bg-accent"
        onclick={(e) => void openContextMenu(e, item, true)}
        aria-label={tUi('fileTree.toolbar.more')}
        use:tooltip={tUi('fileTree.toolbar.more')}
      >
        <MoreVertical class="size-4" />
      </button>
    {/if}
  </div>
{/if}

{#snippet heldMarker(folderId: string, size: string)}
  {@const held = heldMarkers?.get(`folder:${folderId}`)}
  {#if held}
    <button
      type="button"
      class="grid {size} shrink-0 place-items-center rounded-full text-warning"
      data-held-marker="folder:{folderId}"
      use:tooltip={folderProblemsLabel(held)}
      aria-label={folderProblemsLabel(held)}
      onclick={() => explainFolderProblems(held)}
    >
      <TriangleAlert class="size-4" />
    </button>
  {/if}
{/snippet}

{#snippet selectionToggle(node: TreeNode, selected: boolean, extraClass = '')}
  <button
    type="button"
    class="mobile-select-checkbox text-muted-foreground {extraClass}"
    class:selected
    role="checkbox"
    aria-checked={selected}
    aria-label={tUiFormat(
      selected ? 'mobile.batch.unselectItem' : 'mobile.batch.selectItem',
      { name: node.name }
    )}
    onclick={(e) => {
      e.stopPropagation();
      toggleNodeSelection(node);
    }}
  >
    {#if selected}
      <CircleCheck class="size-5" strokeWidth={2.4} />
    {:else}
      <Circle class="size-5" strokeWidth={2.4} />
    {/if}
  </button>
{/snippet}

{#if menuOpen}
  <ContextMenu
    x={menuX}
    y={menuY}
    items={menuItems}
    placement={menuPlacement}
    ignoreEl={menuTriggerEl}
    onClose={closeMenu}
  />
{/if}

{#if moveTarget}
  <MoveToSheet
    target={moveTarget}
    onPick={(d) => void commitMove(d)}
    onClose={() => (moveTarget = null)}
  />
{/if}

{#if renameTarget}
  <NameInputSheet
    title={tUi(
      renameTarget.kind === 'note'
        ? 'mobile.rename.note'
        : 'mobile.rename.folder'
    )}
    placeholder={tUi(
      renameTarget.kind === 'note'
        ? 'fab.placeholder.noteTitle'
        : 'fab.placeholder.folderName'
    )}
    initialValue={nameFor(renameTarget)}
    onSubmit={commitRename}
    onClose={() => (renameTarget = null)}
  />
{/if}

<style>
  .mobile-note-list {
    padding-bottom: 0.75rem;
  }

  .mobile-note-list.fab-space {
    /*
     * MobileFab is one 2.75rem row anchored 1rem from the bottom. Keeping
     * this as scrollable padding, plus a little air, lets the last row
     * clear the buttons at max scroll.
     */
    padding-bottom: 4.75rem;
    scroll-padding-bottom: 4.75rem;
  }

  .mobile-select-checkbox {
    display: inline-flex;
    width: 1.5rem;
    height: 1.5rem;
    align-items: center;
    justify-content: center;
    border-radius: 9999px;
    background: var(--card);
    transition:
      color 120ms ease,
      box-shadow 120ms ease;
  }

  .mobile-select-checkbox:focus-visible {
    outline: none;
    box-shadow:
      0 0 0 2px hsl(var(--background)),
      0 0 0 4px hsl(var(--ring));
  }
</style>
