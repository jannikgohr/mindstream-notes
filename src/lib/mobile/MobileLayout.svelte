<script lang="ts">
  /**
   * Mobile shell.
   *
   *   Home screen      → top bar (vault tile, search, notifications,
   *                      settings)
   *                    → one row: folder breadcrumb, sort, list/grid
   *                    → note list / grid for the active bucket
   *                    → create bar (default kind, pinned kinds, menu)
   *                    → bottom nav (Home / Shared / Favourites / Trash)
   *
   *   Side screen      → a plugin sidebar view such as the Journal
   *   Editor screen    → MobileEditor (its own header, no FAB/nav)
   *
   * Screen switching is driven by `mobileState.screen`; tapping a note
   * flips it to 'editor', the editor's back arrow flips it back. The
   * shared `ui.activeNoteId` carries which note is open.
   *
   * From 720px wide (tablets, in either orientation) the list, or the
   * sidebar view in its place, and the open note sit side by side. The nav
   * state is the same; only the rendering differs, so rotating keeps it.
   * A note opened from the list pane replaces the open one rather than
   * stacking up Back levels; a link followed in the note still stacks.
   * The note's header can hide the list. Portrait hides it whenever a note
   * is open, like a drawer; landscape shows it until the user hides it.
   *
   * The shell wraps everything in safe-area padding so it doesn't paint
   * under the Android status bar or gesture bar with edge-to-edge on.
   */
  import { onMount, untrack } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';
  import { isTauri } from '$lib/api/core';
  import { nativeDeviceUi } from '$lib/native-device-ui.svelte';
  import {
    Feather,
    FilePlus2,
    FileText,
    FileUp,
    FolderPlus,
    PanelLeftClose,
    PanelLeftOpen,
    PencilRuler,
    SquareKanban
  } from '@lucide/svelte';
  import { Button } from '$lib/components/ui/button';
  import { noteTypeEnabled } from '$lib/notes/note-types';
  import type { DraftKind } from '$lib/components/file-explorer-helpers';
  import {
    CORE_FILE_TREE_ACTION_IDS,
    loadFileTreeToolbarPreferences,
    moveFileTreeToolbarAction,
    normalizeFileTreeToolbarPreferences,
    saveFileTreeToolbarPreferences,
    type CoreFileTreeActionId
  } from '$lib/components/file-tree-toolbar-preferences';
  import { templateMenuEntries, runTemplateEntry } from '$lib/plugins/menu';
  import { visiblePluginToolbarButtons } from '$lib/plugins/toolbar-visibility.svelte';
  import { pluginToolbarButtons } from '$lib/plugins/registry.svelte';
  import { resolvePluginString } from '$lib/plugins/plugin-i18n';
  import { runPluginButton } from '$lib/plugins/effects';
  import type { IconComponent } from '$lib/settings/icons';
  import MobileTopBar from './MobileTopBar.svelte';
  import MobileBreadcrumb from './MobileBreadcrumb.svelte';
  import MobileToolbar from './MobileToolbar.svelte';
  import MobileNoteList from './MobileNoteList.svelte';
  import { collapseFab, mobileBatchSelection } from './state.svelte';
  import MobileFab from './MobileFab.svelte';
  import type { FabAction, FabSection } from './MobileFab.svelte';
  import MobileBottomNav from './MobileBottomNav.svelte';
  import MobileEditor from './MobileEditor.svelte';
  import MobileTabView from './MobileTabView.svelte';
  import MobileSideView from './MobileSideView.svelte';
  import LazyMobileSettingsDialog from './LazyMobileSettingsDialog.svelte';
  import NameInputSheet from './NameInputSheet.svelte';
  import MobileSharedActions from './MobileSharedActions.svelte';
  import {
    ensureNoteLoaded,
    ensureTreeLoaded,
    loadTree,
    tree
  } from '$lib/stores/tree.svelte';
  import { ui } from '$lib/state.svelte';
  import {
    cancelCreate,
    commitCreate,
    createTargetFor,
    importPickedPdf,
    leaveGoneTarget,
    mobileCreate,
    promptLabels,
    promptNotice,
    registerPdfPicker,
    startCreate,
    startPdfImport
  } from './create.svelte';
  import { subscribeOpenNoteRequest } from '$lib/stores/open-note-intent.svelte';
  import { subscribeShowFolder } from '$lib/stores/show-folder-intent';
  import { whenFoldersGo } from '$lib/stores/gone-folders.svelte';
  import { nodesForDesktopSource } from '$lib/stores/note-source.svelte';
  import { foldersAbove } from '$lib/components/file-explorer-helpers';
  import { pullSign } from '$lib/sync/pull-progress.svelte';
  import PullStatus from '$lib/sync/PullStatus.svelte';
  import { takeOnboardingNote } from '$lib/onboarding/store.svelte';
  import { startPdfSearchIndexing } from '$lib/pdf/search-index-backfill';
  import { startNoteEvents } from '$lib/plugins/note-events';
  import { startPluginJobs } from '$lib/plugins/jobs';
  import { pruneHistoryOnStartup } from '$lib/history/retention';
  import { tUi } from '$lib/settings/i18n.svelte';
  import {
    carryOnInCopy,
    installMobileHistoryNav,
    leaveGoneFolders,
    mobileState,
    navigateToEditor,
    navigateToFolder,
    navigateToTabView
  } from './state.svelte';
  import { onOpenTabView } from '$lib/plugins/tab-views';
  import { startUpdateScans } from '$lib/notifications/store.svelte';
  import {
    copyNotice,
    onNotesReplaced,
    showCopyNotice
  } from '$lib/sync/replaced-notes';
  import { pushToast } from '$lib/components/toast.svelte';
  import { markStartupShellReady } from '$lib/startup-ready';

  $effect(() => {
    void nativeDeviceUi.revision;
    if (isTauri() && nativeDeviceUi.initialized)
      mobileState.displayMode = nativeDeviceUi.displayMode;
  });

  onMount(() => {
    // Touch-sized controls at any width; see the `desk` variant in app.css.
    document.documentElement.dataset.shell = 'mobile';
    const onboardingNote = takeOnboardingNote();
    if (onboardingNote) void loadTree().then(() => openNote(onboardingNote));
    if (!tree.ready) void ensureTreeLoaded();
    markStartupShellReady();
    // Backfill PDF search text for un-indexed PDFs in the background so their
    // content is searchable without opening each one (see search-index-backfill).
    startPdfSearchIndexing();
    startNoteEvents();
    startPluginJobs();
    // Sweep note history past the user's retention window.
    void pruneHistoryOnStartup();
    const stopUpdateScans = startUpdateScans();
    // Install the browser-history shim so the Android system back
    // button pops into our `setMobileScreen('home')` path instead of
    // falling through WryActivity's `super.onBackPressed()` (which
    // would finish the activity and close the app). Returns the
    // unsubscribe — combined with the intent-bus unsubscribe via the
    // wrapper below so both cleanups run on unmount.
    const unsubHistory = installMobileHistoryNav();
    // Same intent-bus subscription as DesktopLayout — a wikilink click
    // in the open editor needs a way to ask the shell to surface a
    // different note. Mobile's "open" is just a screen switch + active
    // note swap; the editor's $effect tears down and re-mounts.
    const unsubIntent = subscribeOpenNoteRequest((id) => openNote(id));
    const unsubFolders = subscribeShowFolder((id) => {
      const view = (['shared', 'home'] as const).find((source) =>
        foldersAbove(
          nodesForDesktopSource(
            source,
            tree.tree,
            tree.notesById,
            tree.collectionsById
          ),
          { kind: 'folder', id }
        )
      );
      if (view) navigateToFolder(view, id);
      else pushToast(tUi('fileTree.locate.folderMissing'));
    });
    const unsubTabViews = onOpenTabView((pluginId, viewId) => {
      // A pick of the view already open changes no detail, so hide it here.
      if (portrait.current) listCollapsed = true;
      navigateToTabView(pluginId, viewId);
    });
    // A note kept as a copy, see `sync/replaced-notes.ts`.
    const unsubCopies = onNotesReplaced(async (replaced) => {
      const open = replaced
        .filter(({ old_id, new_id }) => carryOnInCopy(old_id, new_id))
        .map(({ new_id }) => new_id);
      if (open.length > 0) showCopyNotice(await copyNotice(open));
    });
    return () => {
      delete document.documentElement.dataset.shell;
      stopUpdateScans();
      unsubCopies();
      unsubHistory();
      unsubIntent();
      unsubFolders();
      unsubTabViews();
    };
  });

  whenFoldersGo((ways) => {
    const { view } = mobileState;
    const target =
      view === 'home' || view === 'shared' ? leaveGoneTarget(view, ways) : null;
    const left = leaveGoneFolders(ways) ?? target;
    // The name sheet says it, and a toast would lie over its buttons.
    return mobileCreate.prompt?.gone === undefined ? left : null;
  });

  const twoPane = new MediaQuery('(min-width: 720px)', false);
  // The pane the user last touched. Notes opened from the list pane (its
  // rows, the Journal, search) replace the open note.
  let lastPane: 'list' | 'detail' = 'list';
  let listPaneWidth = $state(0);
  let listBarWidth = $state(0);
  const portrait = new MediaQuery('(orientation: portrait)', false);
  const detailKey = $derived(
    mobileState.screen === 'editor'
      ? `note:${ui.activeNoteId}`
      : mobileState.screen === 'view' && mobileState.tabView
        ? `view:${mobileState.tabView.pluginId}:${mobileState.tabView.viewId}`
        : null
  );
  let listCollapsed = $state(false);
  // Rotating resets the list to the orientation's default. In portrait,
  // whatever opens next in the detail pane hides it again.
  $effect(() => {
    listCollapsed = portrait.current;
  });
  $effect(() => {
    void detailKey;
    if (untrack(() => portrait.current)) listCollapsed = true;
  });
  // With nothing open beside it, the list always shows.
  const listHidden = $derived(
    twoPane.current && listCollapsed && detailKey !== null
  );
  // The list stays mounted to keep its scroll. The create menu would stay
  // open, out of sight, and take the next Back.
  $effect(() => {
    if (listHidden) collapseFab();
  });

  // Counts opens, so a pick made while an earlier one reloads the tree wins.
  let opens = 0;

  async function openNote(id: string, fromList = lastPane === 'list') {
    const open = ++opens;
    // A sync or another window may have made it since the tree last loaded.
    const loaded = await ensureNoteLoaded(id);
    if (open !== opens) return;
    if (!loaded) {
      pushToast(tUi('editor.noteLink.unknown'));
      return;
    }
    // A pick of the note already open changes no detail, so hide it here.
    if (twoPane.current && fromList && portrait.current) listCollapsed = true;
    navigateToEditor(id, { replace: twoPane.current && fromList });
  }

  const createTarget = $derived(
    createTargetFor(
      mobileState.view,
      mobileState.currentFolderId,
      tree.collectionsById
    )
  );
  // Folders can't be favourited, so Favourites offers note types only, like
  // the desktop toolbar there.
  const notesOnly = $derived(mobileState.view === 'favourite');

  function targetParent(): string | null {
    return createTarget?.parentId ?? null;
  }

  function create(kind: DraftKind) {
    startCreate(kind, targetParent(), { favourite: createTarget?.favourite });
  }

  let pdfInput = $state<HTMLInputElement | null>(null);
  $effect(() => {
    if (pdfInput) return registerPdfPicker(pdfInput);
  });

  function importPdf() {
    startPdfImport(targetParent(), { favourite: createTarget?.favourite });
  }

  async function onPdfPicked(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = '';
    if (file) await importPickedPdf(file);
  }

  // Mobile keeps its own layout, using the same action IDs as desktop.
  // The first enabled kind is the default main button, the
  // rest of the toolbar section are pinned quick buttons, and More is menu
  // only. Labels go through tUi() inside $derived so a language switch
  // refreshes them without a remount.
  const pluginCreateActions = $derived<FabAction[]>(
    (notesOnly ? [] : visiblePluginToolbarButtons('file-tree')).map(
      ({ pluginId, button }) => ({
        id: `plugin:${pluginId}:${button.id}`,
        label: resolvePluginString(pluginId, button.labelKey ?? button.id),
        icon: FileText as unknown as IconComponent,
        pluginIcon: button.icon ? { pluginId, file: button.icon } : undefined,
        onSelect: (anchor) => {
          const rect = anchor.getBoundingClientRect();
          void runPluginButton(
            pluginId,
            button,
            { x: rect.left, y: rect.top },
            {
              defaultParentId: targetParent()
            }
          );
        }
      })
    )
  );
  const availableCreateIds = $derived([
    ...CORE_FILE_TREE_ACTION_IDS,
    ...pluginToolbarButtons('file-tree').map(
      ({ pluginId, button }) => `plugin:${pluginId}:${button.id}`
    )
  ]);
  let createOrder = $state(
    loadFileTreeToolbarPreferences(CORE_FILE_TREE_ACTION_IDS, 'mobile')
  );
  $effect(() => {
    void nativeDeviceUi.revision;
    if (!isTauri() || nativeDeviceUi.initialized)
      createOrder = loadFileTreeToolbarPreferences(
        availableCreateIds,
        'mobile'
      );
  });

  const createKinds = $derived<Record<CoreFileTreeActionId, FabAction | null>>({
    note: {
      id: 'note',
      label: tUi('fab.newNote'),
      icon: FilePlus2 as unknown as IconComponent,
      onSelect: () => create('note')
    },
    folder: notesOnly
      ? null
      : {
          id: 'folder',
          label: tUi('fab.newFolder'),
          icon: FolderPlus as unknown as IconComponent,
          onSelect: () => create('folder')
        },
    drawing: noteTypeEnabled('freeform')
      ? {
          id: 'drawing',
          label: tUi('fab.newDrawing'),
          icon: PencilRuler as unknown as IconComponent,
          onSelect: () => create('drawing')
        }
      : null,
    ink: noteTypeEnabled('ink')
      ? {
          id: 'ink',
          label: tUi('fab.newInk'),
          icon: Feather as unknown as IconComponent,
          onSelect: () => create('ink')
        }
      : null,
    kanban: noteTypeEnabled('kanban')
      ? {
          id: 'kanban',
          label: tUi('fab.newKanban'),
          icon: SquareKanban as unknown as IconComponent,
          onSelect: () => create('kanban')
        }
      : null,
    pdf: noteTypeEnabled('pdf')
      ? {
          id: 'pdf',
          label: tUi('fab.importPdf'),
          icon: FileUp as unknown as IconComponent,
          onSelect: importPdf
        }
      : null
  });

  const createActionMap = $derived(
    new Map(
      [...Object.values(createKinds), ...pluginCreateActions]
        .filter((action): action is FabAction => !!action)
        .map((action) => [action.id, action])
    )
  );
  const createActions = $derived(
    [...createOrder.toolbar, ...createOrder.more]
      .map((id) => createActionMap.get(id))
      .filter((action): action is FabAction => !!action)
  );

  // Templates (premade + user) create + open directly (auto-titled), so they
  // skip the name sheet the built-in kinds use.
  const templateActions = $derived<FabAction[]>(
    (notesOnly ? [] : templateMenuEntries()).map((entry) => ({
      id:
        entry.kind === 'plugin'
          ? `plugin-template:${entry.pluginId}:${entry.templateId}`
          : `user-template:${entry.noteId}`,
      label: entry.label,
      icon: FileText as unknown as IconComponent,
      onSelect: () => void runTemplateEntry(entry, targetParent())
    }))
  );

  // The bar section leads `createActions`; it always holds the default.
  const createBarCount = $derived(
    Math.max(
      1,
      createActions.filter((action) => createOrder.toolbar.includes(action.id))
        .length
    )
  );

  function saveCreateOrder(next: typeof createOrder) {
    createOrder = normalizeFileTreeToolbarPreferences(next, availableCreateIds);
    void saveFileTreeToolbarPreferences(createOrder, 'mobile');
  }

  /** Sort a kind: the bar section's first kind is the default. */
  function moveCreate(id: string, section: FabSection, beforeId?: string) {
    saveCreateOrder(
      moveFileTreeToolbarAction(createOrder, id, section, beforeId)
    );
  }

  /** Pin or unpin a kind: it moves between the toolbar section and More. */
  function togglePinnedCreate(id: string) {
    const pinned = createOrder.toolbar.includes(id);
    saveCreateOrder(
      moveFileTreeToolbarAction(createOrder, id, pinned ? 'more' : 'toolbar')
    );
  }

  const comingSign = pullSign();
  const listVisible = $derived(
    twoPane.current
      ? !mobileState.sideView && !listHidden
      : mobileState.screen === 'home'
  );
  const createBarVisible = $derived(
    listVisible && !mobileBatchSelection.active
  );
  const fabVisible = $derived(createBarVisible && createTarget !== null);
  const sharedActionsVisible = $derived(
    createBarVisible &&
      mobileState.view === 'shared' &&
      mobileState.currentFolderId === null
  );

  const openNoteId = $derived(
    twoPane.current && mobileState.screen === 'editor' ? ui.activeNoteId : null
  );
</script>

<div
  data-app-shell
  class="safe-x flex h-full w-full {twoPane.current ? 'flex-row' : 'flex-col'}"
>
  {#if twoPane.current}
    <div
      bind:clientWidth={listPaneWidth}
      class="h-full w-80 shrink-0 flex-col border-r border-border lg:w-96 {listHidden
        ? 'hidden'
        : 'flex'}"
      onpointerdowncapture={() => (lastPane = 'list')}
      onfocusincapture={() => (lastPane = 'list')}
    >
      {#if mobileState.sideView}
        <div class="safe-top safe-bottom flex h-full flex-col">
          <MobileSideView {...mobileState.sideView} />
        </div>
      {:else}
        {@render home()}
      {/if}
    </div>
    <!-- The editor's floating toolbar and details sheet are fixed to the
         window; the inset keeps them over this pane rather than the list.
         `isolate` keeps them below the shell's own sheets and menus. -->
    <div
      class="safe-top safe-bottom isolate flex h-full min-w-0 flex-1 flex-col"
      style:--detail-inset-left="calc({listHidden ? 0 : listPaneWidth}px +
      env(safe-area-inset-left, 0px))"
      onpointerdowncapture={() => (lastPane = 'detail')}
      onfocusincapture={() => (lastPane = 'detail')}
    >
      {#if mobileState.screen === 'view' && mobileState.tabView}
        <MobileTabView {...mobileState.tabView} {paneToggle} />
      {:else if mobileState.screen === 'editor'}
        <MobileEditor inPane={!listHidden} {paneToggle} />
      {:else}
        <p
          class="m-auto max-w-xs px-6 text-center text-sm text-muted-foreground"
        >
          {tUi('mobile.noNoteOpen')}
        </p>
      {/if}
    </div>
  {:else if mobileState.screen === 'home'}
    {@render home()}
  {:else if mobileState.screen === 'side' && mobileState.sideView}
    <div class="safe-top safe-bottom flex h-full w-full flex-col">
      <MobileSideView {...mobileState.sideView} />
    </div>
  {:else if mobileState.screen === 'view' && mobileState.tabView}
    <div class="safe-top safe-bottom flex h-full w-full flex-col">
      <MobileTabView {...mobileState.tabView} />
    </div>
  {:else}
    <div class="safe-top safe-bottom flex h-full w-full flex-col">
      <MobileEditor />
    </div>
  {/if}
</div>

{#snippet paneToggle()}
  {@const label = tUi(listHidden ? 'mobile.showList' : 'mobile.hideList')}
  <Button
    variant="ghost"
    size="icon"
    onclick={() => (listCollapsed = !listHidden)}
    aria-expanded={!listHidden}
    aria-label={label}
    title={label}
  >
    {#if listHidden}
      <PanelLeftOpen class="size-5" />
    {:else}
      <PanelLeftClose class="size-5" />
    {/if}
  </Button>
{/snippet}

{#snippet home()}
  <div class="safe-top flex shrink-0 flex-col bg-surface-0">
    <MobileTopBar />
  </div>

  <div class="relative flex min-h-0 flex-1 flex-col">
    <div
      bind:clientWidth={listBarWidth}
      class="flex shrink-0 items-center gap-2 px-3 pb-1 pt-1.5"
    >
      <MobileBreadcrumb />
      <MobileToolbar hidden={listHidden} barWidth={listBarWidth} />
    </div>
    {#if comingSign.shown}
      <PullStatus class="px-4 pb-1 pt-2" />
    {/if}
    <MobileNoteList
      onOpenNote={(id) => openNote(id, true)}
      reserveFabSpace={fabVisible || sharedActionsVisible}
      {openNoteId}
      hidden={listHidden}
      notesComing={comingSign.shown}
    />
    {#if fabVisible}
      <MobileFab
        actions={createActions}
        barCount={createBarCount}
        extras={templateActions}
        onMove={moveCreate}
        onTogglePin={togglePinnedCreate}
      />
    {:else if sharedActionsVisible}
      <MobileSharedActions />
    {/if}
  </div>

  <div class="safe-bottom shrink-0 bg-surface-0">
    <MobileBottomNav />
  </div>
{/snippet}

{#if mobileCreate.prompt}
  {@const labels = promptLabels(mobileCreate.prompt)}
  <NameInputSheet
    title={labels.title}
    placeholder={labels.placeholder}
    initialValue={mobileCreate.prompt.initialValue}
    submitLabel={tUi('fab.submit.create')}
    notice={promptNotice(mobileCreate.prompt)}
    onSubmit={commitCreate}
    onClose={cancelCreate}
  />
{/if}

<LazyMobileSettingsDialog />

<input
  bind:this={pdfInput}
  class="hidden"
  type="file"
  accept="application/pdf,.pdf"
  onchange={(e) => void onPdfPicked(e)}
/>
