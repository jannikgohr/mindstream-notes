<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { createMenuBuilder } from './file-explorer-menu';
  import {
    convertPdfNote,
    isSharedAnchor,
    leaveShared,
    runNoteExporter,
    sharedItemEditable,
    stopSharing
  } from './file-tree-actions';
  import {
    ChevronRight,
    ChevronsDownUp,
    ChevronsUpDown,
    Feather,
    FileText,
    Folder,
    FolderOpen,
    LocateFixed,
    PencilRuler,
    Share2,
    Trash2,
    TriangleAlert
  } from '@lucide/svelte';
  import { authSession } from '$lib/api/auth.svelte';
  import FileTreeSharedActions from './FileTreeSharedActions.svelte';
  import { shareNewFolder } from './new-shared-folder';
  import LoadFailed from './LoadFailed.svelte';
  import NoteRowActions from './NoteRowActions.svelte';
  import NoteKindIcon from './NoteKindIcon.svelte';
  import { pluginToolbarButtons } from '$lib/plugins/registry.svelte';
  import {
    pluginTemplateDefaultTitle,
    pluginTemplateNoteKind
  } from '$lib/plugins/menu';
  import { cursorToNewNote } from '$lib/editor/new-note-focus';
  import { createNoteFromPluginTemplate } from '$lib/plugins/templates';
  import { tooltip } from '$lib/actions/tooltip';
  import { Button } from '$lib/components/ui/button';
  import { Input } from '$lib/components/ui/input';
  import { Separator } from '$lib/components/ui/separator';
  import { Surface } from '$lib/components/ui/surface';
  import ContextMenu from './ContextMenu.svelte';
  import type { MenuItem } from './context-menu-types';
  import { menuItemForShortcut } from './context-menu-shortcuts';
  import { alert, confirm } from './confirm-dialog.svelte';
  import SortControl from './SortControl.svelte';
  import TagFilterControl from './TagFilterControl.svelte';
  import VaultSwitcher from './VaultSwitcher.svelte';
  import PluginIcon from '$lib/plugins/PluginIcon.svelte';
  import PluginSidebarView from '$lib/plugins/PluginSidebarView.svelte';
  import { resolvePluginString } from '$lib/plugins/plugin-i18n';
  import { pluginSidebarViews } from '$lib/plugins/registry.svelte';
  import type { PluginSidebarViewRef } from '$lib/plugins/registry.svelte';
  import {
    sendSidebarViewAction,
    sidebarViewForSource,
    sidebarViewSource,
    type SidebarNoteRows
  } from '$lib/plugins/sidebar-views';
  import FileTreeCreateToolbar from './FileTreeCreateToolbar.svelte';
  import {
    FILE_TREE_MAIN_ACTION_CLASS,
    type CoreFileTreeActionId
  } from './file-tree-toolbar-preferences';
  import {
    expandedFoldersToSave,
    loadExpandedFolders,
    saveExpandedFolders
  } from './file-tree-expansion';
  import { profilesState } from '$lib/stores/profiles.svelte';
  import { sortOrderKey, sortTree } from '$lib/sort';
  import {
    clearTagFilter,
    filterNodesByTags,
    tagFilter
  } from '$lib/stores/tag-filter.svelte';
  import {
    tree,
    createCollectionIn,
    createNoteIn,
    emptyTrash,
    loadTree,
    moveManyTo,
    renameCollection,
    renameNote,
    setNoteFavourite
  } from '$lib/stores/tree.svelte';
  import { setSortDirection, setSortStrategy, ui } from '$lib/state.svelte';
  import { tUi, tUiCount } from '$lib/settings/i18n.svelte';
  import type { TreeNode } from '$lib/api';
  import {
    collectionIsSharedByMe,
    nodesForDesktopSource,
    purgeableNotesIn,
    stillListed,
    sharedFolderIsEditable,
    trashView,
    type DesktopNoteSource
  } from '$lib/stores/note-source.svelte';
  import {
    movePickTarget,
    pickedInto,
    reachesTop,
    whenFoldersGo,
    type PickTarget
  } from '$lib/stores/gone-folders.svelte';
  import { trashPurgeCount } from '$lib/stores/trash-count.svelte';
  import TrashScopeTabs from './TrashScopeTabs.svelte';
  import { isBrowserDemo } from '$lib/browser/demo';
  import { pushToast, withProgressToast } from './toast.svelte';
  import { toastNameFailure, toastRefusal } from '$lib/account/refusal';
  import { toErrorMessage } from '$lib/api/errors';
  import { moveRefusal, moveRefusalMessage } from '$lib/stores/move-rules';
  import {
    FILE_EXPLORER_SOURCES,
    defaultDraftText,
    dragPayloadFromTransfer,
    draftKindToNoteKind,
    draftHasName,
    emptyStateMessageForSource,
    dragItemsForStart,
    folderIds,
    foldersAbove,
    itemFromSelectionKey,
    nodeKey,
    selectedItemsFromKeys,
    selectionKeyForItem,
    treeDropEffect,
    updateSelectionForClick,
    type Draft,
    type DraftKind,
    type Drag,
    type MenuTarget,
    type Rename,
    type SelectionKey,
    type TreeItemRef
  } from './file-explorer-helpers';
  import { droppedPdfFiles, isFileDrag, PDF_ACCEPT } from '$lib/file-drop';
  import { importPdfs } from '$lib/import-pdfs';
  import {
    openQuarantineDialog,
    quarantine
  } from '$lib/sync/quarantine.svelte';
  import {
    markerRow,
    markersByRow,
    shownTree,
    type RowKey
  } from '$lib/sync/quarantine-markers';
  import {
    explainFolderProblems,
    folderProblems,
    folderProblemsLabel
  } from '$lib/notifications/problems';
  import { pullProgress, pullSign } from '$lib/sync/pull-progress.svelte';
  import { refusedWhileArriving } from '$lib/sync/trash-while-arriving';
  import PullFailed from '$lib/sync/PullFailed.svelte';
  import PullStatus from '$lib/sync/PullStatus.svelte';
  import { waitSign } from '$lib/wait-sign.svelte';
  import { markStartupShellReady } from '$lib/startup-ready';
  import {
    drawnKey,
    rowList,
    rowWindow,
    type RowGap
  } from './row-window.svelte';

  interface Props {
    source?: DesktopNoteSource;
    onSourceChange?: (source: DesktopNoteSource) => void;
    onOpenNote: (id: string) => void;
    /** A plain click on a note row. Falls back to `onOpenNote`. */
    onPreviewNote?: (id: string) => void;
    onOpenNoteRight?: (id: string) => void;
    onOpenNoteBelow?: (id: string) => void;
    onOpenInNewWindow?: (id: string) => void;
  }
  let {
    source = 'home',
    onSourceChange,
    onOpenNote,
    onPreviewNote,
    onOpenNoteRight,
    onOpenNoteBelow,
    onOpenInNewWindow
  }: Props = $props();

  let expanded = $state<Record<string, boolean>>({});

  // Open folders survive a restart. The saved list is read once the vault's
  // settings have loaded, and merged so that a folder opened before then
  // stays open. Saving waits for that read, or it would write over the list.
  let expansionRestored = $state(false);
  let lastSavedExpansion: string | null = null;
  $effect(() => {
    if (expansionRestored || !profilesState.loaded) return;
    const saved = loadExpandedFolders();
    for (const id of saved) expanded[id] = true;
    lastSavedExpansion = JSON.stringify(saved);
    expansionRestored = true;
  });
  // The first frame that shows the vault's notes. `pnpm bench:startup` times
  // app starts by it.
  let treeShownMarked = false;
  $effect(() => {
    if (!tree.ready || treeShownMarked) return;
    treeShownMarked = true;
    requestAnimationFrame(() => {
      performance.mark('mindstream:tree-shown');
      markStartupShellReady();
    });
  });
  $effect(() => {
    if (!expansionRestored || !tree.ready) return;
    const folders = new Set(Object.keys(tree.collectionsById));
    const ids = expandedFoldersToSave(expanded, (id) => folders.has(id));
    const value = JSON.stringify(ids);
    if (value === lastSavedExpansion) return;
    const timer = setTimeout(() => {
      lastSavedExpansion = value;
      saveExpandedFolders(ids).catch((err) =>
        console.warn('[file-tree] saving open folders failed', err)
      );
    }, 300);
    return () => clearTimeout(timer);
  });

  // The demo can't sign in, so nothing is ever shared there.
  const navSources = isBrowserDemo()
    ? FILE_EXPLORER_SOURCES.filter((item) => item.id !== 'shared')
    : FILE_EXPLORER_SOURCES;

  // Folders open while a tag filter is on, so its matches show. A folder
  // closed meanwhile stays closed until the filter changes; the saved open
  // folders are left alone.
  const filtering = $derived(tagFilter.tags.length > 0);
  const filterKey = $derived(tagFilter.tags.join('\n'));
  let closedWhileFiltering = $state<{
    key: string;
    ids: Record<string, true>;
  }>({ key: '', ids: {} });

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
    return sortTree(
      tree.tree,
      strategy,
      ctx,
      ui.sortDirection,
      filtering || source !== 'home' ? undefined : (id) => expanded[id] === true
    );
  });

  const pluginView = $derived(sidebarViewForSource(source));
  // A disabled plugin takes its view with it; fall back to Home.
  $effect(() => {
    if (source.startsWith('plugin:') && !pluginView) onSourceChange?.('home');
  });

  const allSourceNodes = $derived(
    nodesForDesktopSource(
      source,
      sortedTree,
      tree.notesById,
      tree.collectionsById,
      trashView.scope
    )
  );
  const sourceNodes = $derived(
    filterNodesByTags(
      allSourceNodes,
      tree.notesById,
      tagFilter.tags,
      tagFilter.created
    )
  );

  const openFolders = $derived.by(() => {
    if (!filtering) return expanded;
    const closed =
      closedWhileFiltering.key === filterKey ? closedWhileFiltering.ids : {};
    const open: Record<string, boolean> = {};
    const walk = (nodes: TreeNode[]) => {
      for (const node of nodes) {
        if (node.kind !== 'folder') continue;
        if (!closed[node.id]) open[node.id] = true;
        walk(node.children);
      }
    };
    walk(sourceNodes);
    return open;
  });
  // Items a sync could not read, marked on the row the user can see.
  const quarantineTree = $derived(
    quarantine.items.length === 0 ? null : shownTree(sourceNodes, openFolders)
  );
  const quarantineMarkers = $derived(
    quarantineTree === null
      ? null
      : markersByRow(quarantine.items, quarantineTree)
  );
  // Shared folders that do not sync for now, marked the same way.
  const heldFolders = $derived(folderProblems());
  const heldTree = $derived(
    heldFolders.length === 0 ? null : shownTree(sourceNodes, openFolders)
  );
  const heldMarkers = $derived(
    heldTree === null ? null : markersByRow(heldFolders, heldTree)
  );
  const unplacedHeld = $derived(
    heldTree === null
      ? []
      : heldFolders.filter((held) => markerRow(held, heldTree) === null)
  );
  // Items of shared folders this view has no row for, as Home has none for
  // a folder someone else shares.
  const unplacedShared = $derived(
    quarantineTree === null
      ? []
      : quarantine.items.filter(
          (item) =>
            item.space !== null && markerRow(item, quarantineTree) === null
        )
  );
  // Home-only gates: the top toolbar create buttons, the root-level draft, and
  // the drop-to-root target. None of these apply in the Shared view (you can't
  // create a new shared root, and a root drop = pulling an item out of its share
  // into your vault, which is out of scope here).
  const canCreate = $derived(source === 'home');
  // Favourites can create notes too, at the vault root, favourited on
  // creation so they land in the list being looked at. Folders can't be
  // favourited, so that view offers note types only.
  const canCreateNotes = $derived(source === 'home' || source === 'favourites');
  const canReorganize = $derived(source === 'home');
  // Dropped PDFs import into the folder under the pointer, in Home only: the
  // other views fall through to the window-level import at the vault root.
  const fileDropAccept = $derived(canCreate ? PDF_ACCEPT : undefined);
  // Emptying the trash removes everything in it this account may purge, or
  // with a tag filter on only the notes it shows.
  const trashPurge = trashPurgeCount(() => source === 'trash');
  const filteredTrash = $derived(
    source === 'trash' && filtering
      ? purgeableNotesIn(sourceNodes, tree.notesById, tree.collectionsById)
      : null
  );
  const trashItemCount = $derived(
    filteredTrash?.length ?? (source === 'trash' ? trashPurge.count : 0)
  );

  // ---------- Per-scope edit capabilities (Shared view) ----------
  // In Home everything is editable. The Shared view's rules live in
  // sharedItemEditable and isSharedAnchor.
  /** Can this note/folder be renamed / deleted in the current source? */
  function itemEditable(item: TreeItemRef): boolean {
    if (source === 'home') return true;
    if (source !== 'shared') return false;
    return sharedItemEditable(item);
  }
  /** Can this note/folder be dragged in the current source? */
  function canDragItem(item: TreeItemRef): boolean {
    if (source === 'home') return canReorganize;
    if (source !== 'shared') return false;
    if (item.kind === 'folder' && isSharedAnchor(item.id)) return false;
    return sharedItemEditable(item);
  }
  /** Can a new note/folder be created inside `parentId`? */
  function canStartDraft(parentId: string | null): boolean {
    if (source === 'home') return true;
    if (source === 'favourites') return parentId === null;
    if (source !== 'shared') return false;
    // The root of Shared takes one thing: a new folder to share.
    if (parentId === null) return !!authSession.current;
    return (
      parentId !== null &&
      sharedFolderIsEditable(parentId, tree.collectionsById)
    );
  }

  // ---------- Inline draft entry (replaces window.prompt) ----------
  // 'note' = markdown note, 'drawing' = freeform note, 'ink' =
  // native ink note. They share the draft / commit code path because
  // the only difference at the data layer is the note_kind we pass to
  // createNoteIn; the UX (inline input for the title) is identical.
  let draft = $state<Draft | null>(null);
  let rename = $state<Rename | null>(null);
  let nameInput = $state<HTMLInputElement | null>(null);
  let pdfInput = $state<HTMLInputElement | null>(null);
  let emptyTrashPending = $state(false);
  let emptyTrashAnimation = $state(0);
  let emptyTrashParticleCount = $state(0);
  let explorerRoot = $state<HTMLElement | null>(null);
  let treeEl = $state<HTMLElement | null>(null);
  let selectedKeys = $state<SelectionKey[]>([]);
  let selectionAnchor = $state<SelectionKey | null>(null);
  let activeKey = $state<SelectionKey | null>(null);

  const selectedKeySet = $derived(new Set(selectedKeys));
  const selectedCount = $derived(selectedKeys.length);
  let selectedSource = $state<DesktopNoteSource | null>(null);

  function clearFileTreeInteractionState(blurFocusedControl = false) {
    selectedKeys = [];
    selectionAnchor = null;
    activeKey = null;
    if (!blurFocusedControl || !explorerRoot) return;
    const active = document.activeElement;
    if (active instanceof HTMLElement && explorerRoot.contains(active)) {
      active.blur();
    }
  }

  $effect(() => {
    // The next field can take over the input of the one before.
    const named = draft ?? rename;
    if (!nameInput || !named || named.unfocused) return;
    queueMicrotask(() => {
      nameInput?.focus();
      if (!draft?.moved) nameInput?.select();
    });
  });

  $effect(() => {
    if (selectedSource === null) {
      selectedSource = source;
      return;
    }
    if (selectedSource === source) return;
    selectedSource = source;
    clearFileTreeInteractionState();
  });

  // A selection must not carry rows the filter hides into a batch action.
  let selectedFilterKey = untrack(() => filterKey);
  $effect(() => {
    if (filterKey === selectedFilterKey) return;
    selectedFilterKey = filterKey;
    clearFileTreeInteractionState();
  });
  let selectedTrashScope = untrack(() => trashView.scope);
  $effect(() => {
    if (trashView.scope === selectedTrashScope) return;
    selectedTrashScope = trashView.scope;
    clearFileTreeInteractionState();
  });

  function startDraft(kind: DraftKind, parentId: string | null) {
    if (!canStartDraft(parentId)) return;
    if (parentId) openFolder(parentId);
    const text = defaultDraftText(kind);
    if (rename?.unfocused) rename = null;
    draft = {
      kind,
      parentId,
      text,
      initialText: text,
      favourite: source === 'favourites' || undefined,
      share: (source === 'shared' && parentId === null) || undefined
    };
  }
  // Name-first creation of a plugin-template note (e.g. a Typst document): seed
  // the inline draft with the template's default title, then render + create on
  // commit with the typed name (see commitDraft).
  function startPluginTemplateDraft(
    pluginId: string,
    templateId: string,
    parentId: string | null
  ) {
    if (!canStartDraft(parentId)) return;
    if (parentId) openFolder(parentId);
    const text = pluginTemplateDefaultTitle(pluginId, templateId);
    if (rename?.unfocused) rename = null;
    draft = {
      kind: 'note',
      parentId,
      text,
      initialText: text,
      template: {
        pluginId,
        templateId,
        noteKind: pluginTemplateNoteKind(pluginId, templateId) ?? 'markdown'
      }
    };
  }
  let pdfImport: (PickTarget & { favourite: boolean }) | null = null;
  function startPdfImport(parentId: string | null) {
    if (!canStartDraft(parentId)) return;
    pdfImport = {
      view: source === 'shared' ? 'shared' : 'home',
      parentId,
      favourite: source === 'favourites'
    };
    if (pdfInput) pdfInput.value = '';
    pdfInput?.click();
  }
  async function onPdfPicked(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = '';
    const target = pdfImport ?? {
      view: 'home' as const,
      parentId: null,
      favourite: false
    };
    pdfImport = null;
    if (!file) return;
    const parentId = pickedInto(target);
    if (parentId === undefined) return;
    await importPdfs([file], parentId, async (id) => {
      if (target.favourite)
        await setNoteFavourite(id, true).catch((err) =>
          toastNameFailure(
            'fileTree.favouriteFailed',
            tree.notesById[id]?.title ?? file.name,
            err
          )
        );
      onOpenNote(id);
    });
  }
  function cancelDraft() {
    draft = null;
  }
  /** The user went on to something else while a name was being saved. */
  function focusIsElsewhere(): boolean {
    return document.activeElement !== document.body;
  }
  /** `left`: the user has clicked elsewhere, and stays there. */
  async function commitDraft(left = false) {
    if (!draft) return;
    const text = draft.text.trim();
    if (!text) {
      draft = null;
      return;
    }
    const committed = draft;
    const { kind, parentId, template, favourite, share } = committed;
    draft = null;
    const noteKind = draftKindToNoteKind(kind);
    const cursorTo = noteKind && !left ? cursorToNewNote() : undefined;
    let id: string;
    try {
      if (template) {
        // The template renderer creates the note (of its plugin note kind)
        // with the typed title and opens it per the plugin's open-on-create
        // setting.
        cursorTo?.(
          await createNoteFromPluginTemplate(
            template.pluginId,
            template.templateId,
            parentId,
            {},
            text
          )
        );
        return;
      }
      id = noteKind
        ? await createNoteIn(parentId, text, noteKind)
        : await createCollectionIn(parentId, text);
    } catch (err) {
      console.error('[file-tree] create failed', err);
      toastNameFailure('fileTree.createFailed', text, err);
      if (!draft && !rename)
        draft = { ...committed, unfocused: left || focusIsElsewhere() };
      return;
    }
    if (noteKind) {
      cursorTo?.(id);
      if (favourite) {
        await setNoteFavourite(id, true).catch((err) =>
          toastNameFailure('fileTree.favouriteFailed', text, err)
        );
      }
      onOpenNote(id);
    } else if (share) shareNewFolder(id, text);
  }
  function onDraftKey(e: KeyboardEvent) {
    if (e.key === 'Enter') {
      e.preventDefault();
      void commitDraft();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      cancelDraft();
    }
  }
  function onDraftBlur() {
    const left = draft;
    setTimeout(() => {
      if (!draft || draft !== left) return;
      // A sync took its folder out, and it comes back or moves up.
      const { parentId } = draft;
      if (parentId && !reachesTop(parentId, tree.collectionsById)) return;
      if (!draftHasName(draft)) cancelDraft();
      else void commitDraft(true);
    }, 0);
  }

  whenFoldersGo((ways) => {
    movePickTarget(pdfImport, ways);
    const from = draft?.parentId;
    if (!draft || !from || (source !== 'home' && source !== 'shared'))
      return null;
    const parentId = ways.nearest(source, from);
    if (parentId === from) return null;
    if (parentId) openFolder(parentId);
    draft =
      parentId || source === 'home'
        ? { ...draft, parentId, moved: true }
        : null;
    return from;
  });

  function startRename(kind: 'note' | 'folder', id: string, current: string) {
    if (draft?.unfocused) draft = null;
    rename = { kind, id, new_name: current };
  }
  function cancelRename() {
    rename = null;
  }
  async function commitRename(left = false) {
    if (!rename) return;
    const next = rename.new_name.trim();
    if (!next) {
      rename = null;
      return;
    }
    const committed = rename;
    const { kind, id } = committed;
    rename = null;
    try {
      if (kind === 'note') await renameNote(id, next);
      else await renameCollection(id, next);
    } catch (err) {
      console.error('[file-tree] rename failed', err);
      toastNameFailure('fileTree.renameFailed', next, err);
      if (!draft && !rename)
        rename = { ...committed, unfocused: left || focusIsElsewhere() };
    }
  }
  function onRenameKey(e: KeyboardEvent) {
    if (e.key === 'Enter') {
      e.preventDefault();
      void commitRename();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      cancelRename();
    }
  }
  function onRenameBlur() {
    const left = rename;
    setTimeout(() => {
      if (!rename || rename !== left) return;
      if (!rename.new_name.trim()) cancelRename();
      else void commitRename(true);
    }, 0);
  }

  // ---------- Context menu ----------
  let menuOpen = $state(false);
  let menuX = $state(0);
  let menuY = $state(0);
  let currentMenuItems = $state<(MenuItem | 'separator')[]>([]);
  let menuToken = 0;

  async function openMenu(e: MouseEvent, target: MenuTarget) {
    e.preventDefault();
    e.stopPropagation();
    selectTargetForContextMenu(target);
    const token = ++menuToken;
    const batchItems = selectedItemsForTarget(target);
    // What the root offers where nothing can be created is the builder's
    // call: nothing in most views, joining by a link in the shared one.
    const items =
      batchItems.length > 1
        ? await menuItemsForBatch(batchItems)
        : await menuItemsForTarget(target);
    if (token !== menuToken) return;
    if (items.length === 0) return;
    menuX = e.clientX;
    menuY = e.clientY;
    currentMenuItems = items;
    menuOpen = true;
  }
  function closeMenu() {
    menuToken += 1;
    menuOpen = false;
    currentMenuItems = [];
  }

  function runCreateToolbarAction(action: CoreFileTreeActionId) {
    if (action === 'pdf') startPdfImport(null);
    else startDraft(action, null);
  }

  async function startEmptyTrash() {
    if (emptyTrashPending || trashItemCount === 0) return;
    const notes = filteredTrash;
    if (
      await confirm({
        title: tUi('fileTree.emptyTrash'),
        message: notes
          ? tUiCount('fileTree.confirm.emptyFilteredTrash', notes.length)
          : tUiCount('fileTree.confirm.emptyTrash', trashItemCount),
        confirmLabel: tUi('fileTree.emptyTrash'),
        destructive: true
      })
    ) {
      if (await refusedWhileArriving(notes)) return;
      emptyTrashPending = true;
      try {
        const removed = await withProgressToast(
          tUi('fileTree.purge.running'),
          () => emptyTrash(notes && stillListed(notes, filteredTrash))
        );
        const removedCount = removed.notes + removed.folders;
        if (removedCount > 0) {
          emptyTrashParticleCount = Math.min(removedCount, 6);
          emptyTrashAnimation += 1;
        }
      } catch (err) {
        await alert({
          title: tUi('data.emptyTrash.failed.title'),
          message: toErrorMessage(err)
        });
      } finally {
        emptyTrashPending = false;
      }
    }
  }

  const menuBuilder = createMenuBuilder({
    get source() {
      return source;
    },
    get canCreate() {
      return canCreate;
    },
    get canReorganize() {
      return canReorganize;
    },
    get emptyTrashPending() {
      return emptyTrashPending;
    },
    get trashItemCount() {
      return trashItemCount;
    },
    get trashScope() {
      return trashView.scope;
    },
    isSharedAnchor,
    sharedItemEditable,
    startDraft,
    startPluginTemplateDraft,
    startPdfImport,
    convertPdfNote: (id) => convertPdfNote(id, onOpenNote),
    startRename,
    startEmptyTrash,
    leaveShared,
    stopSharing,
    runNoteExporter,
    // Getters: these are props, so the menu must read whatever the
    // explorer was handed most recently, not what it had at mount.
    get onOpenNote() {
      return onOpenNote;
    },
    get onOpenNoteRight() {
      return onOpenNoteRight;
    },
    get onOpenNoteBelow() {
      return onOpenNoteBelow;
    },
    get onOpenInNewWindow() {
      return onOpenInNewWindow;
    }
  });
  const { menuItemsForTarget, menuItemsForBatch } = menuBuilder;

  const pluginNoteRows: SidebarNoteRows = {
    select(id) {
      const key = selectionKeyForItem({ kind: 'note', id });
      selectedKeys = [key];
      selectionAnchor = key;
      activeKey = key;
    },
    selected: (id) =>
      selectedKeySet.has(selectionKeyForItem({ kind: 'note', id })),
    openMenu: (e, id) => void openMenu(e, { kind: 'note', id }),
    get renaming() {
      return rename?.kind === 'note' ? rename.id : null;
    },
    renameInput
  };

  function selectNodeFromClick(e: MouseEvent, node: TreeNode): boolean {
    const key = nodeKey(node) as SelectionKey;
    const result = updateSelectionForClick(
      selectedKeys,
      key,
      rows.keys,
      selectionAnchor,
      activeKey,
      {
        toggle: e.ctrlKey || e.metaKey,
        range: e.shiftKey
      }
    );
    selectedKeys = result.selected;
    selectionAnchor = result.anchor;
    activeKey = result.active;
    return e.ctrlKey || e.metaKey || e.shiftKey;
  }

  function selectTargetForContextMenu(target: MenuTarget) {
    if (target.kind === 'root') return;
    const key = selectionKeyForItem(target);
    if (selectedKeySet.has(key)) return;
    selectedKeys = [key];
    selectionAnchor = key;
    activeKey = key;
  }

  function selectedItemsForTarget(target: MenuTarget): TreeItemRef[] {
    if (target.kind === 'root') return [];
    const key = selectionKeyForItem(target);
    if (selectedKeySet.has(key) && selectedCount > 1) {
      return selectedItemsFromKeys(selectedKeys);
    }
    return [target];
  }

  async function onTreeKeydown(e: KeyboardEvent) {
    if (menuOpen || !explorerRoot?.contains(document.activeElement)) return;
    if (e.repeat || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return;
    if (e.key !== 'F2' && e.key !== 'Delete') return;
    const eventTarget = e.target;
    if (
      eventTarget instanceof HTMLElement &&
      (eventTarget.matches('input, textarea, select') ||
        eventTarget.isContentEditable)
    ) {
      return;
    }
    // A plugin view's keys act on the note row holding focus: a selected
    // note can leave the view, as when the Journal moves to another day.
    if (pluginView) {
      const row =
        eventTarget instanceof Element
          ? eventTarget.closest<HTMLElement>('[data-note-id]')
          : null;
      const id = row?.dataset.noteId;
      if (!id) return;
      e.preventDefault();
      e.stopPropagation();
      const items = await menuItemsForTarget({ kind: 'note', id });
      menuItemForShortcut(items, e.key)?.onSelect?.();
      return;
    }
    const targetKey =
      activeKey && (selectedKeys.length === 0 || selectedKeySet.has(activeKey))
        ? activeKey
        : (selectedKeys.at(-1) ?? null);
    if (!targetKey) return;

    e.preventDefault();
    e.stopPropagation();
    const target = itemFromSelectionKey(targetKey);
    const selected = selectedItemsFromKeys(selectedKeys);
    const items =
      selected.length > 1
        ? await menuItemsForBatch(selected)
        : await menuItemsForTarget(target);
    menuItemForShortcut(items, e.key)?.onSelect?.();
  }

  // ---------- Drag and drop ----------
  let drag = $state<Drag>(null);
  let dragOver = $state<string | null>(null);

  function setDragPayload(e: DragEvent, item: TreeItemRef): Drag {
    if (!e.dataTransfer) return null;
    const items = dragItemsForStart(item, selectedKeys);
    const key = selectionKeyForItem(item);
    if (!selectedKeySet.has(key)) {
      selectedKeys = [key];
      selectionAnchor = key;
      activeKey = key;
    }
    e.dataTransfer.effectAllowed = 'move';
    e.dataTransfer.setData('application/x-tree-items', JSON.stringify(items));
    if (item.kind === 'note') {
      e.dataTransfer.setData('application/x-note-id', item.id);
    } else {
      e.dataTransfer.setData('application/x-folder-id', item.id);
    }
    e.dataTransfer.setData('text/plain', item.id);
    return { ...item, items };
  }

  function onNoteDragStart(e: DragEvent, noteId: string) {
    if (!canDragItem({ kind: 'note', id: noteId })) return;
    if (!e.dataTransfer) return;
    drag = setDragPayload(e, { kind: 'note', id: noteId });
  }
  function onFolderDragStart(e: DragEvent, folderId: string) {
    if (!canDragItem({ kind: 'folder', id: folderId })) return;
    if (!e.dataTransfer) return;
    e.stopPropagation();
    drag = setDragPayload(e, { kind: 'folder', id: folderId });
  }
  function onDragEnd() {
    drag = null;
    dragOver = null;
    springOpen(null);
  }
  function draggedItems(): TreeItemRef[] {
    if (!drag) return [];
    return drag.items ?? [{ kind: drag.kind, id: drag.id }];
  }

  // A collapsed folder hovered mid-drag opens, so the drop can reach the
  // folders inside it.
  const SPRING_OPEN_MS = 500;
  let springFolderId: string | null = null;
  let springTimer: ReturnType<typeof setTimeout> | undefined;
  function springOpen(folderId: string | null) {
    if (folderId === springFolderId) return;
    clearTimeout(springTimer);
    springFolderId = folderId;
    if (folderId) {
      springTimer = setTimeout(() => openFolder(folderId), SPRING_OPEN_MS);
    }
  }

  const rows = $derived(rowList(sourceNodes, openFolders));
  // The folder a new name is typed in, and the rows Tab leads to from there.
  const rowsAroundDraft = $derived.by(() => {
    const at = draft?.parentId
      ? rows.indexOf.get(`f:${draft.parentId}`)
      : undefined;
    if (at === undefined) return [];
    const end = rows.ends[at];
    return [rows.keys[at], rows.keys[end - 1], rows.keys[end]];
  });
  const drawnRows = rowWindow({
    scroller: () => treeEl,
    rows: () => rows,
    view: () =>
      [
        source,
        trashView.scope,
        sortOrderKey(ui.sortStrategy, ui.sortDirection),
        filterKey
      ].join('\n'),
    keep: () => [
      activeKey,
      rename && selectionKeyForItem(rename),
      drag && selectionKeyForItem(drag),
      ...rowsAroundDraft
    ]
  });

  /** Home and Shared take any tree drag; the move rules decide the drop. */
  function acceptsTreeDrag(): boolean {
    return source === 'home' || source === 'shared';
  }
  function canDropOn(targetFolderId: string | null): boolean {
    // A drag from another window carries no readable payload until the drop.
    if (!drag) return true;
    const items = draggedItems();
    const effect = treeDropEffect(
      items,
      targetFolderId,
      tree.notesById,
      tree.collectionsById
    );
    if (effect !== 'move') return false;
    return (
      moveRefusal(
        items,
        targetFolderId,
        tree.notesById,
        tree.collectionsById
      ) === null
    );
  }
  // Files dragged in from the OS. The tree only declares itself a drop zone
  // (see `fileDropAccept`) where a note can be created, and the window-level
  // router in $lib/file-drop only lets a drop through when it holds a PDF.
  function onFileDragOver(e: DragEvent, parentId: string | null) {
    e.preventDefault();
    e.stopPropagation();
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy';
    dragOver = !canStartDraft(parentId)
      ? null
      : parentId
        ? `f:${parentId}`
        : 'root';
  }
  function onFileDrop(e: DragEvent, parentId: string | null) {
    e.preventDefault();
    e.stopPropagation();
    dragOver = null;
    springOpen(null);
    const pdfs = droppedPdfFiles(e);
    if (pdfs.length === 0 || !canStartDraft(parentId)) return;
    if (parentId) openFolder(parentId);
    void importPdfs(pdfs, parentId, onOpenNote);
  }
  /** A drop on a note lands next to it. */
  function noteParentId(noteId: string): string | null {
    return tree.notesById[noteId]?.parent_collection_id ?? null;
  }

  /**
   * Every row resolves its drag to a folder (null: the root) and stops it
   * there, so the root never lights up for a drag over a row. Only a drop
   * that would move something highlights its target.
   */
  function onTreeDragOver(
    e: DragEvent,
    targetFolderId: string | null,
    springFolder: string | null = null
  ) {
    if (!e.dataTransfer) return;
    if (isFileDrag(e)) {
      springOpen(springFolder);
      return onFileDragOver(e, targetFolderId);
    }
    if (!acceptsTreeDrag()) return;
    e.preventDefault();
    e.stopPropagation();
    springOpen(springFolder);
    const legal = canDropOn(targetFolderId);
    e.dataTransfer.dropEffect = legal ? 'move' : 'none';
    dragOver = !legal ? null : targetFolderId ? `f:${targetFolderId}` : 'root';
  }
  function onDragOverFolder(e: DragEvent, node: TreeNode) {
    const into =
      drag &&
      treeDropEffect(
        draggedItems(),
        node.id,
        tree.notesById,
        tree.collectionsById
      );
    const springs =
      node.kind === 'folder' &&
      node.children.length > 0 &&
      into !== 'into-itself';
    onTreeDragOver(e, node.id, springs ? node.id : null);
  }
  function onDragLeave() {
    dragOver = null;
  }
  // The box in place of rows that are not drawn shows only when scrolling
  // outruns the drawing. A drop there could mean any of them, so it does
  // nothing.
  function onGapDrag(e: DragEvent) {
    e.stopPropagation();
    dragOver = null;
    springOpen(null);
    if (e.type === 'drop') e.preventDefault();
  }
  async function onTreeDrop(e: DragEvent, targetFolderId: string | null) {
    if (isFileDrag(e)) return onFileDrop(e, targetFolderId);
    if (!acceptsTreeDrag()) return;
    e.preventDefault();
    e.stopPropagation();
    const payload = dragPayloadFromTransfer(e.dataTransfer);
    onDragEnd();
    if (!payload) return;
    const items = payload.items ?? [{ kind: payload.kind, id: payload.id }];
    const effect = treeDropEffect(
      items,
      targetFolderId,
      tree.notesById,
      tree.collectionsById
    );
    if (effect === 'unchanged') return;
    // Drag over already refuses these. A drag from another window has no
    // payload until the drop, so it is checked here.
    const refusal = moveRefusal(
      items,
      targetFolderId,
      tree.notesById,
      tree.collectionsById
    );
    if (refusal) {
      pushToast(moveRefusalMessage(refusal), { variant: 'error' });
      return;
    }
    await moveManyTo(items, targetFolderId).catch(toastRefusal);
  }

  function setFoldersOpen(ids: string[], open: boolean) {
    if (!filtering) {
      for (const id of ids) expanded[id] = open;
      return;
    }
    const closed =
      closedWhileFiltering.key === filterKey
        ? { ...closedWhileFiltering.ids }
        : {};
    for (const id of ids) {
      if (open) delete closed[id];
      else closed[id] = true;
    }
    closedWhileFiltering = { key: filterKey, ids: closed };
  }
  function setFolderOpen(id: string, open: boolean) {
    setFoldersOpen([id], open);
  }
  function openFolder(id: string) {
    setFolderOpen(id, true);
  }
  function toggleFolder(id: string) {
    setFolderOpen(id, !openFolders[id]);
  }

  // A folder inside a closed one is out of sight, so only the top level
  // decides whether the next press collapses or expands.
  const hasFolders = $derived(sourceNodes.some((n) => n.kind === 'folder'));
  const anyFolderOpen = $derived(
    sourceNodes.some((n) => n.kind === 'folder' && openFolders[n.id])
  );
  function toggleAllFolders() {
    // Delete would otherwise act on selected rows the collapse hid.
    if (anyFolderOpen) clearFileTreeInteractionState();
    setFoldersOpen(folderIds(sourceNodes), !anyFolderOpen);
  }

  export function showFolder(id: string) {
    // The filter hides a folder without the tag.
    clearTagFilter();
    void reveal({ kind: 'folder', id });
  }

  const HEADER_BUTTON_CLASS =
    'inline-flex size-7 shrink-0 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-50';

  function locateActiveNote() {
    const id = ui.activeNoteId;
    if (id) void reveal({ kind: 'note', id });
  }

  async function reveal(item: TreeItemRef) {
    const viewNodes = (view: DesktopNoteSource) =>
      view === source
        ? sourceNodes
        : filterNodesByTags(
            nodesForDesktopSource(
              view,
              sortedTree,
              tree.notesById,
              tree.collectionsById,
              trashView.scope
            ),
            tree.notesById,
            tagFilter.tags
          );
    const views: DesktopNoteSource[] = [source, 'home', 'shared'];
    const view = views.find((v) => foldersAbove(viewNodes(v), item));
    if (!view) {
      pushToast(
        tUi(
          item.kind === 'note'
            ? 'fileTree.locate.missing'
            : 'fileTree.locate.folderMissing'
        )
      );
      return;
    }
    if (view !== source) {
      if (!onSourceChange) return;
      onSourceChange(view);
      await tick();
    }
    setFoldersOpen(foldersAbove(sourceNodes, item) ?? [], true);
    const key = selectionKeyForItem(item);
    selectedKeys = [key];
    selectionAnchor = key;
    activeKey = key;
    await tick();
    const row = treeEl?.querySelector(`[data-row="${CSS.escape(key)}"]`);
    row?.scrollIntoView({ block: 'nearest' });
    row?.animate(
      [
        { boxShadow: '0 0 0 2px var(--accent-brand)' },
        { boxShadow: '0 0 0 2px transparent' }
      ],
      { duration: 1200, easing: 'ease-out' }
    );
  }
  const loadingSign = waitSign(() => !tree.ready);
  const comingSign = pullSign();
  const showsEmptyText = $derived(sourceNodes.length === 0 && !draft);
  function emptyStateMessage(): string {
    if (pullProgress.unsettled) return '';
    if (filtering) return tUi('tagFilter.noMatches');
    return emptyStateMessageForSource(
      source,
      tUi('fileTree.emptyRoot'),
      trashView.scope
    );
  }

  function onTreePointerDown(e: PointerEvent) {
    const target = e.target;
    if (!(target instanceof Element)) return;
    if (target.closest('[data-file-tree-node], button, input')) return;
    clearFileTreeInteractionState(true);
  }

  onMount(() => {
    const onDocumentPointerDown = (event: PointerEvent) => {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (explorerRoot?.contains(target)) return;
      clearFileTreeInteractionState(true);
    };
    const onDocumentKeyDown = (event: KeyboardEvent) => {
      void onTreeKeydown(event);
    };
    // The file-drop router swallows a drop the tree can't use (no PDF in
    // it) before any row handler runs, which would leave the hover
    // highlight stuck and the spring timer running. An OS drag fires no
    // `dragend` here either.
    const onWindowFileDrop = (event: DragEvent) => {
      if (!isFileDrag(event)) return;
      dragOver = null;
      springOpen(null);
    };
    // Rows hand the spring timer between them, but nothing in the tree sees
    // the pointer leave it.
    const onWindowDragOver = (event: DragEvent) => {
      if (event.target instanceof Node && treeEl?.contains(event.target))
        return;
      springOpen(null);
    };
    // A drag that goes straight from a row out of the window has no such
    // dragover. An element is entered before the last one is left, so
    // leaving the one entered last means nothing here took over. WebKit
    // leaves `relatedTarget` empty for every move.
    let dragEntered: EventTarget | null = null;
    const onWindowDragEnter = (event: DragEvent) => {
      dragEntered = event.target;
    };
    const onWindowDragLeave = (event: DragEvent) => {
      if (event.target === dragEntered) springOpen(null);
    };
    document.addEventListener('pointerdown', onDocumentPointerDown, {
      capture: true
    });
    document.addEventListener('keydown', onDocumentKeyDown);
    window.addEventListener('drop', onWindowFileDrop, true);
    window.addEventListener('dragover', onWindowDragOver, true);
    window.addEventListener('dragenter', onWindowDragEnter, true);
    window.addEventListener('dragleave', onWindowDragLeave, true);
    return () => {
      document.removeEventListener('pointerdown', onDocumentPointerDown, {
        capture: true
      });
      document.removeEventListener('keydown', onDocumentKeyDown);
      window.removeEventListener('drop', onWindowFileDrop, true);
      window.removeEventListener('dragover', onWindowDragOver, true);
      window.removeEventListener('dragenter', onWindowDragEnter, true);
      window.removeEventListener('dragleave', onWindowDragLeave, true);
      clearTimeout(springTimer);
    };
  });
</script>

<Surface
  as="aside"
  variant="panel"
  bind:ref={explorerRoot}
  class="file-explorer flex h-full w-full flex-col bg-surface-0 text-xs"
  oncontextmenu={(e) => openMenu(e, { kind: 'root' })}
>
  <div
    class="px-3 pb-1 pt-2"
    role="presentation"
    oncontextmenu={(e) => {
      e.preventDefault();
      e.stopPropagation();
    }}
  >
    <VaultSwitcher />
  </div>
  <!-- Fixed height: each view puts a different action here, or none, and
       the navigation below must not move when the view changes. -->
  <div class="flex h-12 shrink-0 items-center gap-1 px-3 pb-3 pt-1">
    {#if canCreateNotes}
      <FileTreeCreateToolbar
        pluginButtons={pluginToolbarButtons('file-tree')}
        onCreate={runCreateToolbarAction}
        onCreateFromTemplate={(pluginId, templateId) =>
          startPluginTemplateDraft(pluginId, templateId, null)}
        notesOnly={source === 'favourites'}
      />
    {:else if source === 'trash' && trashView.scope === 'vault'}
      <Button
        variant="ghost"
        size="sm"
        onclick={() => void startEmptyTrash()}
        disabled={trashItemCount === 0 || emptyTrashPending}
        title={tUi('fileTree.emptyTrash')}
        class="{FILE_TREE_MAIN_ACTION_CLASS} relative overflow-hidden text-destructive hover:text-destructive"
      >
        {#if emptyTrashAnimation > 0}
          {#key emptyTrashAnimation}
            <span class="trash-suck-particles" aria-hidden="true">
              {#each Array.from( { length: emptyTrashParticleCount } ) as _, i (i)}
                <span
                  class="trash-suck-particle"
                  style="--i: {i}; --x: {(i -
                    (emptyTrashParticleCount - 1) / 2) *
                    5}px;"
                ></span>
              {/each}
            </span>
          {/key}
        {/if}
        <Trash2 class="size-3.5" />
        <span class="min-w-0 truncate">{tUi('fileTree.emptyTrash')}</span>
      </Button>
    {:else if source === 'shared'}
      <FileTreeSharedActions
        onNewSharedFolder={() => startDraft('folder', null)}
      />
    {:else if pluginView}
      {#each (pluginView.view.actions ?? []).filter((action) => !action.inline) as action, i (action.id)}
        {@const label = resolvePluginString(
          pluginView.pluginId,
          action.labelKey
        )}
        <Button
          variant="ghost"
          size={i === 0 ? 'sm' : 'icon'}
          onclick={() => sendSidebarViewAction(source, action.id)}
          title={label}
          aria-label={label}
          class={i === 0
            ? FILE_TREE_MAIN_ACTION_CLASS
            : 'size-7 shrink-0 text-muted-foreground'}
        >
          <PluginIcon
            pluginId={pluginView.pluginId}
            file={action.icon}
            class="size-3.5 shrink-0"
          />
          {#if i === 0}<span class="min-w-0 truncate">{label}</span>{/if}
        </Button>
      {/each}
    {/if}
  </div>

  <nav
    class="flex shrink-0 flex-col gap-0.5 px-3 pb-3"
    aria-label={tUi('nav.primary')}
    oncontextmenu={(e) => {
      e.preventDefault();
      e.stopPropagation();
    }}
  >
    {#each navSources as item, i (item.id)}
      {@const Icon = item.icon}
      {#snippet coreIcon()}<Icon class="size-3.5 shrink-0" />{/snippet}
      {@render navButton(item.id, tUi(item.labelKey), coreIcon)}
      <!-- Plugin views sit right after Home. -->
      {#if i === 0}
        {#each pluginSidebarViews() as ref (sidebarViewSource(ref.pluginId, ref.view.id))}
          {#snippet viewIcon()}<PluginIcon
              pluginId={ref.pluginId}
              file={ref.view.icon}
              class="size-3.5 shrink-0"
            />{/snippet}
          {@render navButton(
            sidebarViewSource(ref.pluginId, ref.view.id),
            resolvePluginString(ref.pluginId, ref.view.labelKey),
            viewIcon,
            ref
          )}
        {/each}
      {/if}
    {/each}
  </nav>

  <Separator />
  {#if pluginView}
    <PluginSidebarView ref={pluginView} {source} notes={pluginNoteRows} />
  {:else}
    {#if source === 'trash'}
      <TrashScopeTabs class="shrink-0 px-2 pt-2 text-xs" />
    {/if}
    <div class="flex h-11 shrink-0 items-center justify-between gap-2 px-4">
      {#if source !== 'trash'}
        <span
          class="min-w-0 truncate text-[10px] font-medium uppercase tracking-wider text-muted-foreground"
          >{source === 'home'
            ? tUi('fileTree.notes')
            : tUi(
                // A plugin view whose plugin was just disabled has no entry;
                // the effect above is about to switch to Home.
                FILE_EXPLORER_SOURCES.find((item) => item.id === source)
                  ?.labelKey ?? 'fileTree.notes'
              )}</span
        >
      {/if}
      <div class="ml-auto flex shrink-0 items-center gap-0.5">
        <button
          type="button"
          class={HEADER_BUTTON_CLASS}
          disabled={!ui.activeNoteId}
          onclick={locateActiveNote}
          use:tooltip={tUi('fileTree.locate')}
          aria-label={tUi('fileTree.locate')}
        >
          <LocateFixed class="size-3.5" />
        </button>
        <button
          type="button"
          class={HEADER_BUTTON_CLASS}
          disabled={!hasFolders}
          onclick={toggleAllFolders}
          use:tooltip={tUi(
            anyFolderOpen ? 'fileTree.collapseAll' : 'fileTree.expandAll'
          )}
          aria-label={tUi(
            anyFolderOpen ? 'fileTree.collapseAll' : 'fileTree.expandAll'
          )}
        >
          {#if anyFolderOpen}
            <ChevronsDownUp class="size-3.5" />
          {:else}
            <ChevronsUpDown class="size-3.5" />
          {/if}
        </button>
        <TagFilterControl />
        <SortControl
          strategy={ui.sortStrategy}
          direction={ui.sortDirection}
          onStrategyChange={setSortStrategy}
          onDirectionChange={setSortDirection}
          variant="ghost"
          compact
          collapsed
        />
      </div>
    </div>
    <div
      bind:this={treeEl}
      role="group"
      aria-label={tUi('fileTree.tree')}
      class="themed-scrollbar min-h-0 flex-1 overflow-y-auto px-2 pb-3 text-[13px]"
      class:ring-1={dragOver === 'root'}
      class:ring-inset={dragOver === 'root'}
      class:ring-ring={dragOver === 'root'}
      data-file-drop-accept={fileDropAccept}
      ondragover={(e) => onTreeDragOver(e, null)}
      ondragleave={onDragLeave}
      ondrop={(e) => onTreeDrop(e, null)}
      onpointerdown={onTreePointerDown}
    >
      {#if tree.error}
        <LoadFailed
          class="px-2 py-3"
          message={`${tUi('fileTree.error')}: ${tree.error}`}
          onRetry={() => void loadTree()}
          busy={tree.loading}
        />
      {:else if !tree.ready || loadingSign.shown}
        {#if loadingSign.shown}
          <p class="px-2 py-3 text-xs text-muted-foreground">
            {tUi('fileTree.loading')}
          </p>
        {/if}
      {:else if showsEmptyText}
        {#if comingSign.shown}
          <PullStatus class="px-2 py-3" />
        {:else if pullProgress.failed}
          <PullFailed class="px-2 py-3" />
        {:else}
          <p class="px-2 py-3 text-xs text-muted-foreground">
            {emptyStateMessage()}
          </p>
        {/if}
        {#if filtering}
          <Button
            variant="ghost"
            size="sm"
            class="mx-1 h-7 px-2 text-xs"
            onclick={clearTagFilter}>{tUi('tagFilter.clear')}</Button
          >
        {/if}
      {/if}

      {#each drawnRows.drawn(sourceNodes) as item (drawnKey(item))}
        {@render renderRow(item)}
      {/each}

      {#if (canCreateNotes || source === 'shared') && draft && draft.parentId === null}
        {@render renderDraft()}
      {/if}
    </div>
    {#if comingSign.shown && !showsEmptyText}
      <PullStatus class="border-t border-border px-4 py-2" />
    {/if}
  {/if}
</Surface>

{#snippet navButton(
  id: DesktopNoteSource,
  label: string,
  icon: import('svelte').Snippet,
  view?: PluginSidebarViewRef
)}
  {@const active = source === id}
  <!-- A selected plugin view's inline actions sit at the end of its entry. -->
  {@const inline = active
    ? (view?.view.actions ?? []).filter((action) => action.inline)
    : []}
  <!-- What of a shared folder has no row here is marked on the entry that
       leads to it. -->
  {@const hiddenShared = id === 'shared' && !active ? unplacedShared : []}
  {@const hiddenHeld = id === 'shared' && !active ? unplacedHeld : []}
  <div class="relative flex min-w-0 shrink-0">
    <button
      type="button"
      class="inline-flex h-8 min-w-0 flex-1 items-center gap-2.5 rounded-md px-2.5 text-left text-xs transition-colors {active
        ? 'bg-accent-brand/10 font-medium text-accent-brand'
        : 'text-muted-foreground hover:bg-accent hover:text-foreground'}"
      style:padding-right={inline.length
        ? `${inline.length * 1.75 + 0.25}rem`
        : undefined}
      use:tooltip={active ? undefined : label}
      aria-current={active ? 'page' : undefined}
      aria-label={label}
      onclick={() => onSourceChange?.(id)}
    >
      {@render icon()}
      <span class="truncate">{label}</span>
    </button>
    {#if hiddenShared.length || hiddenHeld.length}
      <div class="absolute inset-y-0 right-1 flex items-center">
        {#if hiddenHeld.length}
          <button
            type="button"
            class="grid size-6 place-items-center rounded-md text-warning hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            data-held-marker="nav:shared"
            use:tooltip={folderProblemsLabel(hiddenHeld)}
            aria-label={folderProblemsLabel(hiddenHeld)}
            onclick={() => explainFolderProblems(hiddenHeld)}
          >
            <TriangleAlert class="size-3.5 shrink-0" />
          </button>
        {/if}
        {#if hiddenShared.length}
          <button
            type="button"
            class="grid size-6 place-items-center rounded-md text-destructive hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            data-quarantine-marker="nav:shared"
            use:tooltip={tUi('quarantine.marker')}
            aria-label={tUi('quarantine.marker')}
            onclick={() => openQuarantineDialog(hiddenShared)}
          >
            <TriangleAlert class="size-3.5 shrink-0" />
          </button>
        {/if}
      </div>
    {/if}
    {#if view && inline.length}
      <div class="absolute inset-y-0 right-1 flex items-center">
        {#each inline as action (action.id)}
          {@const actionLabel = resolvePluginString(
            view.pluginId,
            action.labelKey
          )}
          <button
            type="button"
            class="grid size-6 place-items-center rounded-md text-accent-brand transition-colors hover:bg-accent-brand/15 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            use:tooltip={actionLabel}
            aria-label={actionLabel}
            onclick={() => sendSidebarViewAction(id, action.id)}
          >
            <PluginIcon
              pluginId={view.pluginId}
              file={action.icon}
              class="size-3.5 shrink-0"
            />
          </button>
        {/each}
      </div>
    {/if}
  </div>
{/snippet}

<input
  bind:this={pdfInput}
  class="hidden"
  type="file"
  accept="application/pdf,.pdf"
  onchange={(e) => void onPdfPicked(e)}
/>

{#snippet renderDraft()}
  {@const kind = draft?.kind ?? 'note'}
  {@const placeholder = draft?.share
    ? tUi('sharing.newFolder.action')
    : kind === 'folder'
      ? tUi('fileTree.newFolder')
      : kind === 'drawing'
        ? tUi('fileTree.newDrawing')
        : kind === 'ink'
          ? tUi('fileTree.newInk')
          : tUi('fileTree.newNote')}
  <div class="my-0.5 flex items-center gap-1.5 rounded-md px-2 py-0.5">
    {#if draft?.template}
      <NoteKindIcon
        kind={draft.template.noteKind}
        class="size-3.5 shrink-0 text-muted-foreground"
      />
    {:else if kind === 'folder'}
      <Folder class="size-3.5 shrink-0 text-muted-foreground" />
    {:else if kind === 'drawing'}
      <PencilRuler class="size-3.5 shrink-0 text-muted-foreground" />
    {:else if kind === 'ink'}
      <Feather class="size-3.5 shrink-0 text-muted-foreground" />
    {:else}
      <FileText class="size-3.5 shrink-0 text-muted-foreground" />
    {/if}
    <Input
      bind:ref={nameInput}
      bind:value={draft!.text}
      {placeholder}
      class="h-7 px-2 text-sm"
      onkeydown={onDraftKey}
      onblur={onDraftBlur}
    />
  </div>
{/snippet}

{#snippet renameInput()}
  <Input
    bind:ref={nameInput}
    bind:value={rename!.new_name}
    class="h-6 px-1.5 text-sm"
    onkeydown={onRenameKey}
    onblur={onRenameBlur}
  />
{/snippet}

{#snippet quarantineMarker(row: RowKey)}
  {@const items = quarantineMarkers?.get(row)}
  {#if items}
    <button
      type="button"
      class="shrink-0 rounded p-1 text-destructive hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      data-quarantine-marker={row}
      onclick={() => openQuarantineDialog(items)}
      use:tooltip={tUi('quarantine.marker')}
      aria-label={tUi('quarantine.marker')}
    >
      <TriangleAlert size={14} />
    </button>
  {/if}
{/snippet}

<!-- Inside the folder's row button, which a button cannot be: the row's
     next sibling has to stay its children, and it opens on a click. -->
{#snippet folderMarker(
  label: string,
  tone: string,
  open: () => void,
  marks: Record<string, string>
)}
  <span
    role="button"
    tabindex="0"
    class="shrink-0 rounded p-0.5 {tone} hover:bg-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    {...marks}
    use:tooltip={label}
    aria-label={label}
    onclick={(e) => {
      e.stopPropagation();
      open();
    }}
    onkeydown={(e) => {
      if (e.key !== 'Enter' && e.key !== ' ') return;
      e.preventDefault();
      e.stopPropagation();
      open();
    }}
  >
    <TriangleAlert size={14} />
  </span>
{/snippet}

{#snippet folderMarkers(row: RowKey, alone: boolean)}
  {@const items = quarantineMarkers?.get(row)}
  {@const held = heldMarkers?.get(row)}
  {#if items || held}
    <span class="flex shrink-0 items-center" class:ml-auto={alone}>
      {#if held}
        {@render folderMarker(
          folderProblemsLabel(held),
          'text-warning',
          () => explainFolderProblems(held),
          { 'data-held-marker': row }
        )}
      {/if}
      {#if items}
        {@render folderMarker(
          tUi('quarantine.marker'),
          'text-destructive',
          () => openQuarantineDialog(items),
          { 'data-quarantine-marker': row }
        )}
      {/if}
    </span>
  {/if}
{/snippet}

{#snippet renderRow(item: TreeNode | RowGap)}
  {#if item.kind === 'gap'}
    <div
      role="presentation"
      style:height="{item.height}px"
      ondragover={onGapDrag}
      ondrop={onGapDrag}
    ></div>
  {:else}
    {@render renderNode(item)}
  {/if}
{/snippet}

{#snippet renderNode(node: TreeNode)}
  {#if node.kind === 'folder'}
    {@const isOver = dragOver === `f:${node.id}`}
    {@const isSelected = selectedKeySet.has(nodeKey(node) as SelectionKey)}
    {@const renaming =
      rename && rename.kind === 'folder' && rename.id === node.id}
    {@const folder = tree.collectionsById[node.id]}
    {@const sharedByMe = folder ? collectionIsSharedByMe(folder) : false}
    <button
      data-file-tree-node
      data-row={nodeKey(node)}
      type="button"
      draggable={canDragItem({ kind: 'folder', id: node.id })}
      class="flex min-h-7 w-full items-center gap-1.5 rounded-md px-2 py-0.5 text-left ring-offset-background hover:bg-accent hover:text-accent-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2"
      class:bg-accent={isOver || isSelected}
      class:opacity-60={drag?.kind === 'folder' && drag.id === node.id}
      aria-expanded={openFolders[node.id] === true}
      onclick={(e) => {
        // The rename input sits inside this button. WebKit activates the
        // button on a space typed into it, and a click there places the
        // caret; neither is a click on the row.
        if (renaming) return;
        const modified = selectNodeFromClick(e, node);
        if (!modified) toggleFolder(node.id);
      }}
      oncontextmenu={(e) => openMenu(e, { kind: 'folder', id: node.id })}
      ondragstart={(e) => onFolderDragStart(e, node.id)}
      ondragend={onDragEnd}
      ondragover={(e) => onDragOverFolder(e, node)}
      ondragleave={onDragLeave}
      ondrop={(e) => onTreeDrop(e, node.id)}
    >
      <ChevronRight
        class={`size-3.5 shrink-0 transition-transform ${openFolders[node.id] ? 'rotate-90' : ''} ${node.children.length === 0 ? 'invisible' : ''}`}
      />
      <!-- Folders are amber so the tree's structure reads at a glance without
           competing with the brand colour that marks the open note. -->
      {#if openFolders[node.id]}
        <FolderOpen class="size-3.5 shrink-0 text-folder-icon" />
      {:else}
        <Folder class="size-3.5 shrink-0 text-folder-icon" />
      {/if}
      {#if renaming}
        {@render renameInput()}
      {:else}
        <span class="truncate">{node.name}</span>
        {#if sharedByMe}
          <Share2
            class="ml-auto size-3.5 shrink-0 text-accent-brand"
            aria-label={tUi('nav.shared')}
          />
        {/if}
        {@render folderMarkers(`folder:${node.id}`, !sharedByMe)}
      {/if}
    </button>
    {#if openFolders[node.id]}
      <div class="ml-3 border-l border-border pl-1">
        {#each drawnRows.drawn(node.children, `f:${node.id}`) as item (drawnKey(item))}
          {@render renderRow(item)}
        {/each}
        {#if canStartDraft(node.id) && draft && draft.parentId === node.id}
          {@render renderDraft()}
        {/if}
      </div>
    {/if}
  {:else}
    {@const isSelected = selectedKeySet.has(nodeKey(node) as SelectionKey)}
    {@const renaming =
      rename && rename.kind === 'note' && rename.id === node.id}
    {@const note = tree.notesById[node.id]}
    {@const inTrash =
      source === 'trash' || (note ? !tree.isLive(node.id) : false)}
    {@const canDelete = !inTrash && itemEditable({ kind: 'note', id: node.id })}
    {@const kind = note?.note_kind}
    <!-- Row uses a flex container so the favourite-toggle button can
         sit alongside the primary open-note tap target without nesting
         <button>s. The drag handlers live on the wrapper so users can
         start a drag from either side; only the main button responds
         to click + contextmenu. -->
    <div
      data-file-tree-node
      data-row={nodeKey(node)}
      role="group"
      draggable={canDragItem({ kind: 'note', id: node.id })}
      class="file-tree-note-row group flex w-full items-center gap-0.5 rounded-md pr-1 hover:bg-accent hover:text-accent-foreground"
      class:bg-accent={isSelected}
      class:active-note={ui.activeNoteId === node.id}
      data-note-id={node.id}
      class:opacity-60={drag?.kind === 'note' && drag.id === node.id}
      ondragstart={(e) => onNoteDragStart(e, node.id)}
      ondragend={onDragEnd}
      ondragover={(e) => onTreeDragOver(e, noteParentId(node.id))}
      ondragleave={onDragLeave}
      ondrop={(e) => onTreeDrop(e, noteParentId(node.id))}
    >
      <button
        type="button"
        aria-current={ui.activeNoteId === node.id ? 'page' : undefined}
        class="flex min-h-7 min-w-0 flex-1 items-center gap-2 rounded-md px-2 py-0.5 text-left focus-visible:outline-none"
        onclick={(e) => {
          // See the folder row: activation from the rename input is not a
          // click on the row. Opening the note here would move focus away,
          // to its own window when it is popped out, and end the rename.
          if (renaming) return;
          const modified = selectNodeFromClick(e, node);
          if (!modified) (onPreviewNote ?? onOpenNote)(node.id);
        }}
        ondblclick={(e) => {
          if (renaming || e.ctrlKey || e.metaKey || e.shiftKey) return;
          onOpenNote(node.id);
        }}
        oncontextmenu={(e) => openMenu(e, { kind: 'note', id: node.id })}
      >
        <NoteKindIcon {kind} class="size-3.5 shrink-0 text-muted-foreground" />
        {#if renaming}
          {@render renameInput()}
        {:else}
          <span class="truncate">{node.name}</span>
        {/if}
      </button>
      {@render quarantineMarker(`note:${node.id}`)}
      <NoteRowActions id={node.id} canFavourite={!inTrash} {canDelete} />
    </div>
  {/if}
{/snippet}

{#if menuOpen}
  <ContextMenu
    x={menuX}
    y={menuY}
    items={currentMenuItems}
    onClose={closeMenu}
  />
{/if}

<style>
  .file-tree-note-row.active-note {
    background: color-mix(in oklch, var(--accent-brand) 10%, transparent);
    color: var(--accent-brand);
  }

  .file-tree-note-row:has(:focus-visible) {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }

  .trash-suck-particles {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }

  .trash-suck-particle {
    position: absolute;
    left: calc(50% + var(--x));
    top: 70%;
    width: 3px;
    height: 3px;
    border-radius: 999px;
    background: currentColor;
    opacity: 0;
    animation: trash-suck 520ms cubic-bezier(0.2, 0.85, 0.25, 1) forwards;
    animation-delay: calc(var(--i) * 35ms);
  }

  @keyframes trash-suck {
    0% {
      opacity: 0;
      transform: translate(-18px, -8px) scale(0.9);
    }
    20% {
      opacity: 0.8;
    }
    100% {
      opacity: 0;
      transform: translate(0, -1px) scale(0.15);
    }
  }

  /* `html.reduce-motion` already folds in the OS preference — see
   * src/lib/reduce-motion.svelte.ts. */
  :global(.reduce-motion) .trash-suck-particle {
    animation: none;
  }
</style>
