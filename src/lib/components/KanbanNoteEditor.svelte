<script lang="ts">
  import { captureBrowserAcknowledgement } from '$lib/browser/recovery';
  import { checkpointBrowserDocument } from '$lib/browser/document-recovery';
  import {
    createSaveScheduler,
    SAVE_DEBOUNCE_MS
  } from '$lib/editor/save-scheduler';
  import { createCollabSession } from '$lib/editor/collab-session';
  import { otherPeerCount } from '$lib/editor/awareness-presence';
  /**
   * Editor for `note_kind === 'kanban'` notes.
   *
   * Architecture (mirrors the other collaborative editors): this component is
   * the shell. It owns the note's `Y.Doc`, hydrates it from `yrs_state`,
   * debounce-saves, and attaches the generic {@link CollabProvider} for live
   * co-editing once the note has been pushed — a Kanban board is just a plain
   * `Y.Doc`, so it rides the same room protocol as markdown notes.
   *
   * The SVAR `<Kanban>` widget is a controlled component: it renders from the
   * `board` props and re-inits when they change (see its internal `$effect`).
   * We keep the Y.Doc as the single source of truth:
   *   - widget actions (add/update/move/delete/duplicate card, update column)
   *     fire the `on*` handlers, which write what the action changed, and
   *     nothing else, into the Y.Doc (tagged `KANBAN_LOCAL_ORIGIN`);
   *   - a `Y.Doc` observer rebuilds the `board` props on *remote* changes only
   *     (local writes are skipped via the origin tag), so peer edits flow in
   *     without clobbering in-flight local UI.
   *
   * See `$lib/kanban/kanban-yjs.ts` for the doc <-> board mapping.
   */

  import { onDestroy, onMount, untrack } from 'svelte';
  import {
    setNoteStatus,
    clearNoteStatus
  } from '$lib/stores/note-status.svelte';
  import { createHistoryCapture } from '$lib/history/capture-scheduler';
  import * as Y from 'yjs';
  import { Awareness } from 'y-protocols/awareness';
  import { mode } from 'mode-watcher';
  import {
    ArrowLeft,
    ArrowRight,
    Pencil,
    Plus,
    Redo2,
    Trash2,
    Undo2
  } from '@lucide/svelte';
  import {
    Kanban,
    Editor,
    ContextMenu as KanbanCardMenu,
    KanbanLocale,
    Willow,
    WillowDark,
    getEditorItems,
    localizedPriorityOptions,
    registerEditorItem
  } from '@mindstream/svelte-kanban';
  import type {
    KanbanColumnHeaderContext,
    KanbanInstanceApi,
    CardDragEdgeDirection,
    CardShape
  } from '@mindstream/svelte-kanban';
  import {
    loadNote,
    saveNote as apiSaveNote,
    getRoomSocketUrl,
    onSessionChange,
    authSession,
    type UpdateNoteInput
  } from '$lib/api';
  import {
    isNewerVersionRefusal,
    onRemoteNoteChange,
    takeInSaved,
    type StoredRevision
  } from '$lib/notes/remote-change';
  import {
    horizontalInsertionIndex,
    moveItemToIndex
  } from '$lib/actions/horizontal-reorder';
  import {
    createEdgeAutoScroll,
    type EdgeAutoScroll
  } from '$lib/edge-auto-scroll';
  import { createNoteIn, markNoteSaved, tree } from '$lib/stores/tree.svelte';
  import { getSettingValue } from '$lib/settings/store.svelte';
  import { i18n, tUi, tUiCount, tUiFormat } from '$lib/settings/i18n.svelte';
  import LoadingCover from './LoadingCover.svelte';
  import { waitSign } from '$lib/wait-sign.svelte';
  import { confirm } from '$lib/components/confirm-dialog.svelte';
  import { pushToast } from '$lib/components/toast.svelte';
  import AppContextMenu from '$lib/components/ContextMenu.svelte';
  import type { MenuItem } from '$lib/components/context-menu-types';
  import { Toolbar, ToolbarButton } from '$lib/components/ui/toolbar';
  import { CollabProvider } from '$lib/sync/collab-provider';
  import { pickCursorColor } from '$lib/editor/cursor-color';
  import { folderPathLabel } from '$lib/notes/folder-path';
  import { resolveShareScopeUsers } from '$lib/notes/share-users';
  import {
    APP_REDO_COMMAND,
    APP_UNDO_COMMAND,
    registerEditor,
    SEARCH_ACTIVE_NOTE_COMMAND,
    unregisterEditor,
    type EditorListener
  } from '$lib/hotkeys/bus.svelte';
  import { registerNoteHistory } from '$lib/stores/note-history-bridge.svelte';
  import {
    parseHistorySnapshot,
    serializeYjsSnapshot
  } from '$lib/history/snapshot';
  import TrashBanner from './note-editor/TrashBanner.svelte';
  import KanbanCardContent from './kanban/KanbanCardContent.svelte';
  import KanbanLabelsField, {
    type KanbanLabelOption
  } from './kanban/KanbanLabelsField.svelte';
  import KanbanLinkedNoteField, {
    type KanbanNoteOption
  } from './kanban/KanbanLinkedNoteField.svelte';
  import KanbanDescriptionField, {
    type KanbanDescriptions
  } from './kanban/KanbanDescriptionField.svelte';
  import KanbanSearchPanel from './kanban/KanbanSearchPanel.svelte';
  import KanbanAddListControl from './kanban/KanbanAddListControl.svelte';
  import KanbanListHeader from './kanban/KanbanListHeader.svelte';
  import KanbanMobileListManager from './kanban/KanbanMobileListManager.svelte';
  import {
    BOARD_VERSION,
    boardToPlainText,
    KANBAN_LOCAL_ORIGIN,
    KANBAN_RESTORE_ORIGIN,
    isConverted,
    observeConversion,
    createKanbanUndoManager,
    isLocalOnly,
    moveColumnInYDoc,
    observeBoard,
    placeCardInYDoc,
    readBoardFromYDoc,
    removeCardFromYDoc,
    removeColumnFromYDoc,
    readCardDescription,
    removeLabelFromYDoc,
    seedDefaultBoard,
    updateCardInYDoc,
    updateColumnInYDoc,
    upsertBoardIntoYDoc,
    writeBoardToYDoc,
    type KanbanBoard,
    type KanbanCardData,
    type KanbanColumnData,
    type KanbanLabelData
  } from '$lib/kanban/kanban-yjs';
  import {
    EMPTY_KANBAN_SEARCH_FILTERS,
    KANBAN_SEARCH_FILTER_TAG,
    applyKanbanSearchFilter,
    matchesKanbanSearchFilters,
    type KanbanSearchFilters,
    type KanbanSearchLookups
  } from '$lib/kanban/kanban-search';
  import { isMobile } from '$lib/platform';
  import NameInputSheet from '$lib/mobile/NameInputSheet.svelte';
  import {
    closeNavOverlay,
    openNavOverlay,
    useNavOverlay
  } from '$lib/mobile/state.svelte';
  import { toErrorMessage } from '$lib/api/errors';
  import {
    retainUndoOnUnload,
    takeRetainedUndo
  } from '$lib/editor/retained-undo';
  import {
    captureYjsUndo,
    loadRetainedYjsUndo,
    type YjsUndoJSON
  } from '$lib/sync/yjs-undo-snapshot';
  import { shortName } from '$lib/utils';

  registerEditorItem('mindstream-linked-note', KanbanLinkedNoteField);
  registerEditorItem('mindstream-labels', KanbanLabelsField);
  registerEditorItem('mindstream-description', KanbanDescriptionField);

  interface Props {
    noteId: string;
  }
  interface ListPointerDrag {
    id: string;
    pointerId: number;
    grabX: number;
    sourceIndex: number;
  }
  let { noteId }: Props = $props();

  // A deadline, not a debounce: an armed timer is left running rather than
  // restarted on every update. A doc keeps receiving updates it doesn't
  // control (collab peers, a reconnecting provider), and restarting on those
  // pushed the capture past the idle delay indefinitely.
  const historyCapture = createHistoryCapture({
    noteId: () => noteId,
    label: 'KanbanNoteEditor',
    isTrashed: () => isTrashed,
    isReady: () => yDoc !== null,
    mode: 'deadline',
    snapshotNowRequiresDirty: false,
    save: () => saveScheduler.flushOnce()
  });

  const LABEL_COLORS = [
    '#3b82f6',
    '#22c55e',
    '#f59e0b',
    '#ef4444',
    '#8b5cf6',
    '#06b6d4',
    '#ec4899',
    '#64748b'
  ];
  /** Tag applied to updates merged in from a background sync — already on
   *  disk, so they must not re-trigger a save (would ping-pong with peers). */
  const REMOTE_SYNC_ORIGIN = Symbol('mindstream:kanban-sync-merge');

  let host = $state<HTMLDivElement | null>(null);
  let loading = $state(true);
  const loadingSign = waitSign(() => loading);
  let loadError = $state<string | null>(null);
  let savingState = $state<'idle' | 'pending' | 'saving' | 'saved' | 'error'>(
    'idle'
  );
  let yDoc: Y.Doc | null = null;
  let awareness: Awareness | null = null;
  let undoManager: Y.UndoManager | null = null;
  let releaseUndo: (() => void) | null = null;
  let api = $state<KanbanInstanceApi | null>(null);
  let searchPanel = $state<{ focus: () => void } | null>(null);
  /** Board props handed to the widget. Local card edits are not in it, so ask
   *  the doc what a list or label holds before deleting it. */
  let board = $state<KanbanBoard>({ columns: [], cards: [] });
  // svar reads its words once at mount, so a change of the language or theme
  // remounts the widget, which then starts from `board`. That lags local edits,
  // so read it from the doc first. The app's own words can arrive after the
  // language.
  let widgetLanguage = $state(i18n.language);
  let newCardLabel = $state(tUi('editor.kanban.newCard'));
  const modeTheme = $derived($mode === 'dark' ? WillowDark : Willow);
  let ThemeComponent = $state.raw(untrack(() => modeTheme));
  $effect(() => {
    const language = i18n.language;
    const label = tUi('editor.kanban.newCard');
    const theme = modeTheme;
    const same = untrack(
      () =>
        language === widgetLanguage &&
        label === newCardLabel &&
        theme === ThemeComponent
    );
    if (same) return;
    if (yDoc) board = readBoardFromYDoc(yDoc);
    widgetLanguage = language;
    newCardLabel = label;
    ThemeComponent = theme;
  });
  let mobile = $state(false);
  let mobileActiveColumnId = $state<string | null>(null);
  let mobileListTransitionDirection = $state<CardDragEdgeDirection | null>(
    null
  );
  let mobileBoardViewport = $state<HTMLElement | null>(null);
  let mobileListTransitionGhost: HTMLElement | null = null;
  let mobileListTransitionTimer: ReturnType<typeof setTimeout> | null = null;
  let mobileTabs = $state<HTMLElement | null>(null);
  let mobileCardEditorNavHeld = false;
  let mobileListManagerOpen = $state(false);
  let mobileListManagerNavHeld = false;
  let mobileTabHoldTimer: ReturnType<typeof setTimeout> | null = null;
  let mobileTabHoldPointerId: number | null = null;
  let mobileTabHoldStartX = 0;
  let mobileTabHoldStartY = 0;
  const MOBILE_TAB_HOLD_DELAY_MS = 450;
  const MOBILE_TAB_HOLD_MOVE_TOLERANCE_PX = 8;

  let stopObserve: (() => void) | null = null;
  let unsubSession: (() => void) | null = null;
  let unsubSync: (() => void) | null = null;
  let unregisterHistory: (() => void) | null = null;
  let editorListener: EditorListener | null = $state(null);

  let saveReady = false;
  /** Something was written at `BOARD_VERSION` since the board was opened, so
   *  the note is of that version once it is saved. */
  let converted = false;
  let collabReady = false;
  let lastSeenPushed = false;
  let capturingHistory = false;
  let undoDepth = $state(0);
  let redoDepth = $state(0);
  let searchOpen = $state(false);
  let searchFilters = $state<KanbanSearchFilters>({
    ...EMPTY_KANBAN_SEARCH_FILTERS
  });

  // ---- Trash detection (mirrors NoteEditor / FreeformNoteEditor) ----
  const isTrashed = $derived.by(() => {
    if (!tree.ready) return false;
    return !tree.isLive(noteId);
  });

  const saveDebounceMs = $derived.by(() => {
    const v = Number(getSettingValue('editor.autoSaveDebounce'));
    return Number.isFinite(v) && v > 0 ? v : SAVE_DEBOUNCE_MS;
  });

  // ---- Card configuration (assignees + linked-note candidates + labels) ----
  let userOptions = $state<{ id: string; label: string }[]>([]);
  const noteOptions = $derived.by<KanbanNoteOption[]>(() => {
    void tree.modifiedVersion;
    const all = Object.values(tree.notesById).filter(
      (n) => n.id !== noteId && tree.isLive(n.id)
    );
    const titleCounts = new Map<string, number>();
    for (const n of all) {
      const key = (n.title || tUi('editor.kanban.untitled'))
        .trim()
        .toLowerCase();
      titleCounts.set(key, (titleCounts.get(key) ?? 0) + 1);
    }
    return all
      .map((n) => {
        const label = n.title || tUi('editor.kanban.untitled');
        const key = label.trim().toLowerCase();
        return {
          id: n.id,
          label,
          note_kind: n.note_kind,
          path: folderPathLabel(n.parent_collection_id, tree.collectionsById),
          modified: n.modified,
          duplicateTitle: (titleCounts.get(key) ?? 0) > 1
        };
      })
      .sort((a, b) => a.label.localeCompare(b.label));
  });

  /** Counts the changes to the doc, which `board` does not show all of. */
  let docChanges = $state(0);
  const storedCards = $derived.by(() => {
    void docChanges;
    return yDoc ? readBoardFromYDoc(yDoc).cards : [];
  });
  /** As text, so that the form of the open card gets new label options when
   *  the labels in use change and not with every key. */
  const usedLabels = $derived(
    JSON.stringify([...new Set(storedCards.flatMap((card) => card.tags ?? []))])
  );
  const labelOptions = $derived.by<KanbanLabelOption[]>(() => {
    const labels = new Map<string, KanbanLabelOption>();
    const usedLabelIds = new Set<string>(JSON.parse(usedLabels));
    for (const label of board.labels ?? []) {
      labels.set(label.id, {
        id: label.id,
        label: label.label,
        color: label.color,
        unused: !usedLabelIds.has(label.id)
      });
    }
    for (const id of usedLabelIds) {
      if (!labels.has(id)) labels.set(id, { id, label: id });
    }
    return [...labels.values()].sort((a, b) => a.label.localeCompare(b.label));
  });

  const cardShape = $derived<CardShape>({
    description: true,
    priority: { data: localizedPriorityOptions(widgetLanguage) },
    progress: true,
    deadline: true,
    tags: labelOptions.length > 0 ? { data: labelOptions, max: 4 } : true,
    users: userOptions.length > 0 ? { data: userOptions } : false
    // No `menu` button: the Edit/Duplicate/Delete menu opens on right-click
    // (see <KanbanCardMenu> + the board's oncontextmenu below).
  });

  const openCard = $derived(api?.getReactiveState().editorData);

  // getEditorItems drives the card-detail form. Append a "linked note" field —
  // a wikilink-to-note attribute backed by the vault's note list.
  const editorItems = $derived([
    ...getEditorItems(cardShape)
      .filter((item) => item.key !== 'tags')
      // Swap SVAR's plain textarea for the spellchecked field, keeping its
      // label so the description stays worded like the fields around it.
      .map((item) =>
        item.key === 'description'
          ? {
              ...item,
              comp: 'mindstream-description',
              cardId: $openCard?.id,
              descriptions
            }
          : item
      ),
    {
      comp: 'mindstream-labels',
      key: 'tags',
      label: tUi('editor.kanban.labels'),
      options: labelOptions,
      oncreate: createLabel,
      ondelete: deleteUnusedLabel
    },
    {
      comp: 'mindstream-linked-note',
      key: 'linkedNoteId',
      label: tUi('editor.kanban.linkedNote'),
      options: noteOptions,
      clear: true
    }
  ]);

  const canUndo = $derived(undoDepth > 0);
  const canRedo = $derived(redoDepth > 0);
  const priorityOptions = $derived(
    localizedPriorityOptions(widgetLanguage).map((option) => ({
      id: Number(option.id),
      label: String(option.label)
    }))
  );
  const searchLookups = $derived<KanbanSearchLookups>({
    columns: board.columns,
    labels: board.labels ?? [],
    notes: noteOptions.map((note) => ({
      id: note.id,
      label: note.label,
      path: note.path
    })),
    priorities: priorityOptions
  });
  const searchMatchCount = $derived(
    storedCards.filter((card) =>
      matchesKanbanSearchFilters(card, searchFilters, searchLookups)
    ).length
  );

  function updateUndoState(): void {
    undoDepth = undoManager?.undoStack.length ?? 0;
    redoDepth = undoManager?.redoStack.length ?? 0;
  }

  // ---- Widget -> Y.Doc ----
  function mapCard(c: Record<string, unknown>): Omit<KanbanCardData, 'order'> {
    const rawDeadline = c.deadline;
    const deadline =
      rawDeadline instanceof Date
        ? rawDeadline
        : typeof rawDeadline === 'string'
          ? new Date(rawDeadline)
          : undefined;
    const description =
      typeof c.description === 'string' ? c.description : undefined;
    return {
      id: String(c.id),
      label: typeof c.label === 'string' ? c.label : '',
      column: String(c.column ?? ''),
      description,
      priority: typeof c.priority === 'number' ? c.priority : undefined,
      progress: typeof c.progress === 'number' ? c.progress : undefined,
      deadline:
        deadline && !Number.isNaN(deadline.getTime()) ? deadline : undefined,
      tags: Array.isArray(c.tags) ? c.tags.map(String) : undefined,
      users: Array.isArray(c.users) ? c.users.map(String) : undefined,
      linkedNoteId:
        typeof c.linkedNoteId === 'string' ? c.linkedNoteId : undefined
    };
  }

  /** Write a change the user made. For one made in the widget this runs within
   *  the action, so the doc has it before a remote change can rebuild the
   *  widget from the doc. */
  function write(change: (doc: Y.Doc) => void, typedIn?: string): void {
    if (!yDoc || isTrashed) return;
    // Every change is an undo step of its own, but typing makes one until it
    // pauses.
    if (undoManager)
      undoManager.captureTimeout =
        typedIn !== undefined && typedIn === lastTypedIn ? TYPING_PAUSE_MS : 0;
    lastTypedIn = typedIn;
    change(yDoc);
    if (undoManager) undoManager.captureTimeout = 0;
    updateUndoState();
  }
  const TYPING_PAUSE_MS = 500;
  /** The card whose description the last write typed in. */
  let lastTypedIn: string | undefined;

  /** The description field works on the doc itself: the widget hands on whole
   *  texts, some time after they were typed, which would undo what others
   *  typed there meanwhile. */
  const descriptionChanges = new Set<(transaction: Y.Transaction) => void>();
  const descriptions: KanbanDescriptions = {
    read: (card) => (yDoc ? readCardDescription(yDoc, card) : ''),
    write: (card, description) =>
      write((doc) => updateCardInYDoc(doc, card, { description }), card),
    observe: (changed) => {
      descriptionChanges.add(changed);
      return () => descriptionChanges.delete(changed);
    }
  };

  /** Store the card at `index` of the widget's cards where it is there. */
  function placeFromWidget(index: number): void {
    const cards = api?.getCards() ?? [];
    const card = cards[index];
    if (!card) return;
    const next = cards
      .slice(index + 1)
      .find((other) => other.column === card.column);
    write((doc) =>
      placeCardInYDoc(doc, mapCard(card), next ? String(next.id) : null)
    );
  }

  function handleInit(kanbanApi: KanbanInstanceApi): void {
    api = kanbanApi;
    const indexOf = (id: unknown) =>
      kanbanApi.getCards().findIndex((card) => card.id === id);
    kanbanApi.on('add-card', ({ id }) => placeFromWidget(indexOf(id)));
    kanbanApi.on('move-card', ({ id }) => placeFromWidget(indexOf(id)));
    // The widget puts the copy right behind its original.
    kanbanApi.on('duplicate-card', ({ id }) => {
      const at = indexOf(id);
      if (at >= 0) placeFromWidget(at + 1);
    });
    kanbanApi.on('update-card', ({ id, card }) => {
      const now = mapCard({ ...card, id });
      // The description is in the doc already, see `descriptions`.
      const changed = Object.entries(now).filter(
        ([key]) => key in card && key !== 'id' && key !== 'description'
      );
      if (changed.length === 0) return;
      write((doc) =>
        updateCardInYDoc(doc, now.id, Object.fromEntries(changed))
      );
    });
    kanbanApi.on('update-column', ({ id, column }) =>
      write((doc) =>
        updateColumnInYDoc(doc, String(id), {
          collapsed: column.collapsed || undefined
        })
      )
    );
    kanbanApi.on('delete-card', ({ id }) =>
      write((doc) => removeCardFromYDoc(doc, String(id)))
    );
  }

  $effect(() => {
    if (!api) return;
    applyKanbanSearchFilter(api, searchFilters, searchLookups);
  });

  // ---- Column (list) management ----
  // SVAR exposes only update-column (rename/collapse), no add/remove. These
  // write straight to the Yjs columns array and then rebuild the widget props
  // (a deliberate structural change, so re-init churn is fine). Column edits
  // upsert additively; a column leaves the doc only via removeColumnFromYDoc.
  // Right-click card menu (SVAR ContextMenu instance) + list ⋯ menu / inline
  // rename state. `listMenu` holds the open list's id and the cursor anchor for
  // the app context menu; `renamingListId` is the list currently showing an
  // inline rename input.
  let cardMenu = $state<{
    show: (ev: Event, id: string | number) => void;
  } | null>(null);
  let listMenu = $state<{ id: string; x: number; y: number } | null>(null);
  // The phone's list menu is a sheet of its own; desktop uses ContextMenu.
  useNavOverlay(
    () => mobile && listMenu !== null,
    () => (listMenu = null)
  );
  // Not reactive: read once per click to decide whether the press that produced
  // it originated inside the card editor.
  let pressStartedInsideCardEditor = false;
  let renamingListId = $state<string | null>(null);
  let creatingList = $state(false);
  let listDrag = $state<ListPointerDrag | null>(null);
  let listDragGhost: HTMLElement | null = null;
  let listDragAutoScroll: EdgeAutoScroll | null = null;
  let listDragClientX = 0;
  let listDropIndex = $state<number | null>(null);
  let listDragMoved = $state(false);
  const displayedColumns = $derived.by(() => {
    if (!listDrag) return board.columns;
    return moveItemToIndex(
      board.columns,
      listDrag.id,
      listDropIndex ?? listDrag.sourceIndex
    );
  });
  const renderedColumns = $derived(
    displayedColumns.map((column) => ({
      ...column,
      css:
        listDragMoved && listDrag?.id === column.id
          ? 'mindstream-list-placeholder'
          : undefined
    }))
  );
  const mobileActiveColumn = $derived(
    board.columns.find((column) => column.id === mobileActiveColumnId) ??
      board.columns[0] ??
      null
  );

  $effect(() => {
    if (!mobile) return;
    const activeId = mobileActiveColumn?.id ?? null;
    if (activeId !== mobileActiveColumnId) mobileActiveColumnId = activeId;
    if (!activeId) return;
    queueMicrotask(() => {
      mobileTabs
        ?.querySelector<HTMLElement>(`[data-list-id="${CSS.escape(activeId)}"]`)
        ?.scrollIntoView({
          behavior: 'smooth',
          block: 'nearest',
          inline: 'center'
        });
    });
  });

  function startAddColumn(): void {
    if (isTrashed) return;
    renamingListId = null;
    creatingList = true;
  }

  function cancelAddColumn(): void {
    creatingList = false;
  }

  function addColumn(label: string): void {
    if (!yDoc || isTrashed) return;
    const nextLabel = label.trim();
    if (!nextLabel) {
      cancelAddColumn();
      return;
    }
    const maxOrder = board.columns.reduce((m, c) => Math.max(m, c.order), -1);
    const column: KanbanColumnData = {
      id: crypto.randomUUID(),
      label: nextLabel,
      order: maxOrder + 1
    };
    upsertBoardIntoYDoc(yDoc, { columns: [column], cards: [] });
    board = readBoardFromYDoc(yDoc);
    if (mobile) activateMobileColumn(column.id, 'next');
    updateUndoState();
    creatingList = false;
  }

  function openListMenu(e: MouseEvent, id: string): void {
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    listMenu = { id, x: rect.left, y: rect.bottom + 4 };
  }

  function switchMobileListDuringCardDrag(
    direction: CardDragEdgeDirection
  ): string | null {
    if (!mobile || !mobileActiveColumn) return null;
    const currentIndex = board.columns.findIndex(
      (column) => column.id === mobileActiveColumn.id
    );
    const nextIndex = currentIndex + (direction === 'next' ? 1 : -1);
    const nextColumn = board.columns[nextIndex];
    if (!nextColumn) return null;
    activateMobileColumn(nextColumn.id, direction);
    return nextColumn.id;
  }

  function activateMobileColumn(
    id: string,
    direction?: CardDragEdgeDirection
  ): void {
    if (id === mobileActiveColumn?.id) return;
    let nextDirection = direction;
    if (!nextDirection) {
      const currentIndex = board.columns.findIndex(
        (column) => column.id === mobileActiveColumn?.id
      );
      const nextIndex = board.columns.findIndex((column) => column.id === id);
      nextDirection =
        currentIndex >= 0 && nextIndex < currentIndex ? 'previous' : 'next';
    }
    createMobileListTransitionGhost(nextDirection);
    mobileListTransitionDirection = nextDirection;
    mobileActiveColumnId = id;
  }

  function createMobileListTransitionGhost(
    direction: CardDragEdgeDirection
  ): void {
    cleanupMobileListTransitionGhost();
    if (
      !mobileBoardViewport ||
      window.matchMedia('(prefers-reduced-motion: reduce)').matches
    )
      return;
    const currentColumn = mobileBoardViewport.querySelector<HTMLElement>(
      '.wx-column:not(.mobile-list-transition-ghost)'
    );
    if (!currentColumn) return;

    const viewportRect = mobileBoardViewport.getBoundingClientRect();
    const columnRect = currentColumn.getBoundingClientRect();
    const ghost = currentColumn.cloneNode(true) as HTMLElement;
    ghost
      .querySelectorAll('[id]')
      .forEach((element) => element.removeAttribute('id'));
    ghost.classList.add(
      'mobile-list-transition-ghost',
      `mobile-list-exit-${direction}`
    );
    ghost.setAttribute('aria-hidden', 'true');
    ghost.setAttribute('inert', '');
    Object.assign(ghost.style, {
      position: 'absolute',
      left: `${columnRect.left - viewportRect.left}px`,
      top: `${columnRect.top - viewportRect.top}px`,
      width: `${columnRect.width}px`,
      height: `${columnRect.height}px`,
      maxWidth: 'none',
      margin: '0',
      zIndex: '3',
      pointerEvents: 'none'
    });
    mobileBoardViewport.append(ghost);
    mobileListTransitionGhost = ghost;
    mobileListTransitionTimer = setTimeout(
      cleanupMobileListTransitionGhost,
      300
    );
  }

  function cleanupMobileListTransitionGhost(): void {
    if (mobileListTransitionTimer) clearTimeout(mobileListTransitionTimer);
    mobileListTransitionTimer = null;
    mobileListTransitionGhost?.remove();
    mobileListTransitionGhost = null;
  }

  function openCardMenu(e: MouseEvent): void {
    const target = e.target instanceof Element ? e.target : null;
    const cardEl = target?.closest<HTMLElement>(
      '.wx-card[data-id], .wx-card-row[data-kanban-card-id]'
    );
    if (mobile && cardEl) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    if (!cardMenu || isTrashed) return;
    const id = cardEl?.dataset.id ?? cardEl?.dataset.kanbanCardId;
    if (!id) return;
    cardMenu.show(e, id);
    e.preventDefault();
    e.stopPropagation();
  }

  // The suggestion popover is mounted at the layout root, not inside the card
  // editor, so a click on it looks like a click on the board. Without it here,
  // choosing a correction would close the editor out from under the very field
  // it was correcting.
  const CARD_EDITOR_KEEP_OPEN_SELECTOR =
    '.wx-card[data-id], .wx-card-row[data-kanban-card-id], .kanban-card-editor, [data-diagnostic-popover]';

  function startsInsideCardEditor(target: EventTarget | null): boolean {
    return (
      target instanceof Element &&
      target.closest(CARD_EDITOR_KEEP_OPEN_SELECTOR) !== null
    );
  }

  // A drag that starts in the editor (selecting text) and ends on the board
  // fires a click whose target is the common ancestor — i.e. the board. Remember
  // where the press started so such a release doesn't close the editor.
  function rememberCardEditorPressOrigin(e: PointerEvent): void {
    pressStartedInsideCardEditor = startsInsideCardEditor(e.target);
  }

  function closeCardEditorOnBoardClick(e: MouseEvent): void {
    const startedInside = pressStartedInsideCardEditor;
    pressStartedInsideCardEditor = false;
    if (!api || isTrashed || e.button !== 0) return;
    if (startedInside || startsInsideCardEditor(e.target)) return;
    void api
      .exec('select-card', { id: null })
      .catch((err: unknown) => console.error('[kanban] deselect failed', err));
  }

  const MOBILE_CARD_EDITOR_NAV_ID = 'mobile-kanban-card-editor';
  const MOBILE_LIST_MANAGER_NAV_ID = 'mobile-kanban-list-manager';

  function closeCardEditor(): void {
    void api
      ?.exec('select-card', { id: null })
      .catch((err: unknown) => console.error('[kanban] deselect failed', err));
  }

  /** Closes the card editor when the board has lost its card. Returns the
   *  title of that card, or null. */
  function closeEditorOfRemovedCard(): string | null {
    const id = api?.getState().editorData?.id;
    if (!api || id == null) return null;
    if (board.cards.some((card) => card.id === String(id))) return null;
    const removed = api.getCards().find((card) => card.id === id);
    closeCardEditor();
    return String(removed?.label ?? '');
  }

  function handleCardEditorOpenChange(open: boolean): void {
    if (!mobile) return;
    if (open && !mobileCardEditorNavHeld) {
      mobileCardEditorNavHeld = true;
      openNavOverlay(MOBILE_CARD_EDITOR_NAV_ID, closeCardEditor);
    } else if (!open && mobileCardEditorNavHeld) {
      mobileCardEditorNavHeld = false;
      closeNavOverlay(MOBILE_CARD_EDITOR_NAV_ID);
    }
  }

  function handleMobileListManagerHistoryClose(): void {
    mobileListManagerOpen = false;
    mobileListManagerNavHeld = false;
  }

  function openMobileListManager(): void {
    if (!mobile || isTrashed || mobileListManagerOpen) return;
    listMenu = null;
    renamingListId = null;
    creatingList = false;
    mobileListManagerOpen = true;
    mobileListManagerNavHeld = true;
    openNavOverlay(
      MOBILE_LIST_MANAGER_NAV_ID,
      handleMobileListManagerHistoryClose
    );
  }

  function closeMobileListManager(): void {
    mobileListManagerOpen = false;
    if (!mobileListManagerNavHeld) return;
    mobileListManagerNavHeld = false;
    closeNavOverlay(MOBILE_LIST_MANAGER_NAV_ID);
  }

  function beginMobileTabHold(event: PointerEvent): void {
    if (!mobile || isTrashed) return;
    clearMobileTabHold();
    mobileTabHoldPointerId = event.pointerId;
    mobileTabHoldStartX = event.clientX;
    mobileTabHoldStartY = event.clientY;
    mobileTabHoldTimer = setTimeout(() => {
      clearMobileTabHold();
      openMobileListManager();
    }, MOBILE_TAB_HOLD_DELAY_MS);
    window.addEventListener('pointermove', moveMobileTabHold, true);
    window.addEventListener('pointerup', clearMobileTabHold, true);
    window.addEventListener('pointercancel', clearMobileTabHold, true);
  }

  function moveMobileTabHold(event: PointerEvent): void {
    if (event.pointerId !== mobileTabHoldPointerId) return;
    if (
      Math.hypot(
        event.clientX - mobileTabHoldStartX,
        event.clientY - mobileTabHoldStartY
      ) > MOBILE_TAB_HOLD_MOVE_TOLERANCE_PX
    ) {
      clearMobileTabHold();
    }
  }

  function clearMobileTabHold(): void {
    if (mobileTabHoldTimer) clearTimeout(mobileTabHoldTimer);
    mobileTabHoldTimer = null;
    mobileTabHoldPointerId = null;
    window.removeEventListener('pointermove', moveMobileTabHold, true);
    window.removeEventListener('pointerup', clearMobileTabHold, true);
    window.removeEventListener('pointercancel', clearMobileTabHold, true);
  }

  function handleMobileTabClick(id: string): void {
    activateMobileColumn(id);
  }

  function openKanbanSearch(): void {
    if (isTrashed) return;
    searchOpen = true;
    queueMicrotask(() => searchPanel?.focus());
  }

  function closeKanbanSearch(): void {
    searchOpen = false;
    searchFilters = { ...EMPTY_KANBAN_SEARCH_FILTERS };
    void api
      ?.exec('filter-cards', { tag: KANBAN_SEARCH_FILTER_TAG })
      .catch((err: unknown) =>
        console.error('[kanban] filter reset failed', err)
      );
  }

  function updateKanbanSearch(filters: KanbanSearchFilters): void {
    searchFilters = filters;
  }

  function textFieldHasFocus(): boolean {
    const focused = document.activeElement;
    if (!(focused instanceof HTMLElement) || !host?.contains(focused))
      return false;
    return (
      focused.tagName === 'INPUT' ||
      focused.tagName === 'TEXTAREA' ||
      focused.isContentEditable
    );
  }

  function undoKanbanAction(): void {
    if (!undoManager || isTrashed || !canUndo) return;
    undoManager.undo();
    if (yDoc) board = readBoardFromYDoc(yDoc);
    updateUndoState();
  }

  function redoKanbanAction(): void {
    if (!undoManager || isTrashed || !canRedo) return;
    undoManager.redo();
    if (yDoc) board = readBoardFromYDoc(yDoc);
    updateUndoState();
  }

  function createLabel(label: string): KanbanLabelOption | null {
    if (!yDoc || isTrashed) return null;
    const trimmed = label.trim();
    if (!trimmed) return null;
    const existing = (board.labels ?? []).find(
      (item) => item.label.trim().toLowerCase() === trimmed.toLowerCase()
    );
    if (existing) {
      return {
        id: existing.id,
        label: existing.label,
        color: existing.color
      };
    }
    const labels = board.labels ?? [];
    const next: KanbanLabelData = {
      id: crypto.randomUUID(),
      label: trimmed,
      color: LABEL_COLORS[labels.length % LABEL_COLORS.length],
      order: labels.reduce((max, item) => Math.max(max, item.order), -1) + 1
    };
    upsertBoardIntoYDoc(yDoc, { columns: [], cards: [], labels: [next] });
    // Only the labels: the card gets this one next, and the widget would start
    // over from cards that do not have it.
    board.labels = readBoardFromYDoc(yDoc).labels;
    updateUndoState();
    return { id: next.id, label: next.label, color: next.color };
  }

  function deleteUnusedLabel(id: string): void {
    if (!yDoc || isTrashed) return;
    const { cards } = readBoardFromYDoc(yDoc);
    const inUse = cards.some((card) => card.tags?.includes(id));
    if (!inUse) removeLabelFromYDoc(yDoc, id);
    board = readBoardFromYDoc(yDoc);
    updateUndoState();
  }

  const listMenuItems = $derived<(MenuItem | 'separator')[]>(
    listMenu
      ? [
          {
            label: tUi('editor.kanban.renameList'),
            icon: Pencil,
            onSelect: () => startRenameList(listMenu!.id)
          },
          {
            label: tUi('editor.kanban.deleteList'),
            icon: Trash2,
            destructive: true,
            disabled: board.columns.length <= 1,
            onSelect: () => void removeColumn(listMenu!.id)
          }
        ]
      : []
  );

  function startRenameList(id: string): void {
    listMenu = null;
    creatingList = false;
    renamingListId = id;
  }

  function commitRenameList(id: string, value: string): void {
    if (renamingListId === id) renamingListId = null;
    renameColumn(id, value);
  }

  function cancelRenameList(): void {
    renamingListId = null;
  }

  function renameColumn(id: string, label: string): void {
    if (!yDoc || isTrashed) return;
    const existing = board.columns.find((c) => c.id === id);
    if (!existing) return;
    const next = label.trim() || existing.label;
    if (next === existing.label) return;
    updateColumnInYDoc(yDoc, id, { label: next });
    board = readBoardFromYDoc(yDoc);
    updateUndoState();
  }

  function beginListPointerDrag(event: PointerEvent, id: string): void {
    if (event.button !== 0 || renamingListId === id || isTrashed) return;
    creatingList = false;
    const handle = event.currentTarget as HTMLElement;
    const columnElement = handle.closest<HTMLElement>('[data-column-id]');
    const sourceScope = columnElement?.closest<HTMLElement>('.kanban-scope');
    if (!columnElement || !sourceScope) return;
    const rect = columnElement.getBoundingClientRect();
    const sourceIndex = board.columns.findIndex((col) => col.id === id);
    if (sourceIndex < 0 || !yDoc) return;

    event.preventDefault();
    // The drag has the widget start over from `board`, which misses what was
    // done in the widget since it was read.
    board = readBoardFromYDoc(yDoc);
    const ghost = columnElement.cloneNode(true) as HTMLElement;
    ghost.removeAttribute('data-column-id');
    ghost.removeAttribute('data-reorder-id');
    ghost
      .querySelectorAll('[id]')
      .forEach((element) => element.removeAttribute('id'));
    Object.assign(ghost.style, {
      width: '100%',
      minWidth: '0',
      height: '100%',
      maxHeight: 'none',
      flex: 'none'
    });

    const ghostPortal = sourceScope.cloneNode(false) as HTMLElement;
    ghostPortal.classList.remove('flex', 'flex-col');
    ghostPortal.classList.add('kanban-list-drag-ghost');
    const themeClass = Array.from(
      columnElement.closest<HTMLElement>('[class*="wx-willow"]')?.classList ??
        []
    ).find((name) => name.startsWith('wx-willow'));
    if (themeClass) ghostPortal.classList.add(themeClass);
    ghostPortal.setAttribute('aria-hidden', 'true');
    ghostPortal.setAttribute('inert', '');
    Object.assign(ghostPortal.style, {
      left: `${rect.left}px`,
      top: `${rect.top}px`,
      width: `${rect.width}px`,
      height: `${rect.height}px`,
      visibility: 'hidden'
    });
    ghostPortal.append(ghost);
    host?.append(ghostPortal);
    listDragGhost = ghostPortal;
    listDrag = {
      id,
      pointerId: event.pointerId,
      grabX: event.clientX - rect.left,
      sourceIndex
    };
    listDropIndex = sourceIndex;
    listDragMoved = false;
    const boardScroll = host?.querySelector<HTMLElement>('.wx-scroll');
    listDragAutoScroll = boardScroll
      ? createEdgeAutoScroll(boardScroll, 'x', updateListDropIndex)
      : null;
    window.addEventListener('pointermove', moveListPointerDrag, true);
    window.addEventListener('pointerup', finishListPointerDrag, true);
    window.addEventListener('pointercancel', cancelListPointerDrag, true);
  }

  function listReorderElements(): HTMLElement[] {
    return Array.from(
      host?.querySelectorAll<HTMLElement>('.wx-column[data-reorder-id]') ?? []
    );
  }

  function moveListPointerDrag(event: PointerEvent): void {
    if (!listDrag || event.pointerId !== listDrag.pointerId) return;
    event.preventDefault();
    listDragClientX = event.clientX;
    listDragAutoScroll?.update(event.clientX, event.clientY);

    if (listDragGhost) {
      listDragGhost.style.left = `${event.clientX - listDrag.grabX}px`;
      listDragGhost.style.visibility = 'visible';
    }
    listDragMoved = true;
    updateListDropIndex();
  }

  function updateListDropIndex(): void {
    if (!listDrag) return;
    listDropIndex = horizontalInsertionIndex(
      board.columns,
      listDrag.id,
      listReorderElements(),
      listDragClientX
    );
  }

  function finishListPointerDrag(event: PointerEvent): void {
    if (!listDrag || event.pointerId !== listDrag.pointerId) return;
    event.preventDefault();
    const { id, sourceIndex } = listDrag;
    const dropIndex = listDropIndex ?? sourceIndex;
    cleanupListPointerDrag();
    moveColumnToIndex(id, dropIndex);
  }

  function cancelListPointerDrag(event: PointerEvent): void {
    if (!listDrag || event.pointerId !== listDrag.pointerId) return;
    cleanupListPointerDrag();
  }

  function cleanupListPointerDrag(): void {
    window.removeEventListener('pointermove', moveListPointerDrag, true);
    window.removeEventListener('pointerup', finishListPointerDrag, true);
    window.removeEventListener('pointercancel', cancelListPointerDrag, true);
    listDragAutoScroll?.stop();
    listDragAutoScroll = null;
    listDragGhost?.remove();
    listDragGhost = null;
    listDrag = null;
    listDropIndex = null;
    listDragMoved = false;
  }

  function moveColumn(id: string, before: string | null): void {
    write((doc) => {
      moveColumnInYDoc(doc, id, before);
      board = readBoardFromYDoc(doc);
    });
  }

  function moveColumnToIndex(id: string, index: number): void {
    const others = board.columns.filter((column) => column.id !== id);
    moveColumn(id, others[index]?.id ?? null);
  }

  function moveMobileColumn(id: string, offset: -1 | 1): void {
    const currentIndex = board.columns.findIndex((column) => column.id === id);
    const nextIndex = currentIndex + offset;
    if (currentIndex < 0 || nextIndex < 0 || nextIndex >= board.columns.length)
      return;
    listMenu = null;
    moveColumnToIndex(id, nextIndex);
  }

  async function removeColumn(id: string): Promise<void> {
    if (!yDoc || isTrashed) return;
    const column = board.columns.find((c) => c.id === id);
    if (!column) return;
    if (board.columns.length <= 1) return; // keep at least one list
    const { cards } = readBoardFromYDoc(yDoc);
    const cardCount = cards.filter((c) => c.column === id).length;
    if (cardCount > 0) {
      const ok = await confirm({
        title: tUi('editor.kanban.deleteListTitle'),
        message: tUiCount('editor.kanban.deleteListBody', cardCount, {
          list: shortName(column.label)
        }),
        confirmLabel: tUi('editor.kanban.deleteListConfirm'),
        cancelLabel: tUi('editor.kanban.deleteListCancel'),
        destructive: true
      });
      if (!ok || !yDoc) return;
    }
    removeColumnFromYDoc(yDoc, id, true);
    board = readBoardFromYDoc(yDoc);
    closeEditorOfRemovedCard();
    updateUndoState();
  }

  // ---- Save ----
  $effect(() => saveScheduler.subscribeSuspend());

  // Mirror save state into the global per-note store so the dockview tab
  // header renders the saving/saved/error icons. Every other editor already
  // did this; the kanban board tracked `savingState` through its whole
  // lifecycle and never published it, so a failed save showed the user
  // nothing. No collab fields: this editor has no relay wiring.
  $effect(() => {
    setNoteStatus(noteId, {
      collabConfigured: false,
      collabOnline: false,
      savingState,
      isTrashed,
      readOnly: false
    });
  });

  const saveScheduler = createSaveScheduler({
    noteId: () => noteId,
    canSave: () => !isTrashed && saveReady && !!yDoc,
    checkpoint: () => {
      if (yDoc && !isTrashed) checkpointBrowserDocument(noteId, yDoc, 'kanban');
    },
    capture: captureSave,
    delayMs: () => saveDebounceMs,
    onError: (error) => {
      console.error('[KanbanNoteEditor] save failed', error);
    }
  });
  function scheduleSave() {
    saveScheduler.schedule();
    savingState = saveScheduler.pending ? 'pending' : 'idle';
  }

  /** The revision of the note as last loaded, saved or merged in here. */
  let storedRevision: StoredRevision = { id: '' };

  function captureSave(): (() => Promise<void>) | null {
    if (!yDoc) return null;
    const capturedNoteId = noteId;
    const captured = {
      id: capturedNoteId,
      body: boardToPlainText(readBoardFromYDoc(yDoc)),
      yrs_state: Y.encodeStateAsUpdate(yDoc),
      ...(converted ? { payload_schema: BOARD_VERSION } : {})
    };
    const copied = isConverted(yDoc)
      ? { ...captured, payload_schema: BOARD_VERSION }
      : captured;
    const here = tree.notesById[noteId];
    const acknowledge = captureBrowserAcknowledgement(capturedNoteId);
    // A sync may store another state before this one lands. Naming the
    // revision it was made from has the two merged.
    const base =
      storedRevision.id === capturedNoteId
        ? storedRevision.revision
        : undefined;
    return async () => {
      savingState = 'saving';
      try {
        const saved = await apiSaveNote(
          {
            ...captured,
            ...(base !== undefined ? { base_revision: base } : {})
          },
          acknowledge.token
        ).catch(async (err) => {
          if (!isNewerVersionRefusal(err)) throw err;
          await keepAsCopy(copied, here);
          return null;
        });
        if (!saved) {
          acknowledge();
          savingState = 'saved';
          return;
        }
        if (yDoc && noteId === saved.id && storedRevision.id === saved.id) {
          storedRevision = takeInSaved(
            yDoc,
            captured.yrs_state,
            saved,
            REMOTE_SYNC_ORIGIN
          );
        }
        acknowledge();
        markNoteSaved(capturedNoteId);
        savingState = saveScheduler.pending ? 'pending' : 'saved';
      } catch (err) {
        savingState = 'error';
        throw err;
      }
    };
  }

  /** A newer app converted the board before an edit made here was stored: keep
   *  the board with that edit next to it, as a pull keeps unsent edits. */
  async function keepAsCopy(
    board: Omit<UpdateNoteInput, 'id'>,
    here: (typeof tree.notesById)[string] | undefined
  ): Promise<void> {
    copyId ??= await createNoteIn(
      here?.parent_collection_id ?? null,
      `${here?.title ?? 'Untitled'} (conflict, ${new Date().toISOString().slice(0, 10)})`,
      'kanban',
      '',
      here?.tags ?? []
    );
    await apiSaveNote({ ...board, id: copyId });
  }
  /** Made by {@link keepAsCopy}. What is typed until the tree has the board
   *  read-only goes into it as well. */
  let copyId: string | undefined;

  // ---- History ----
  function currentSnapshot(): string {
    if (!yDoc) return serializeYjsSnapshot('kanban', new Uint8Array());
    return serializeYjsSnapshot('kanban', Y.encodeStateAsUpdate(yDoc));
  }

  function restoreSnapshot(body: string): void {
    if (isTrashed) throw new Error(tUi('history.restoreReadOnly'));
    if (!yDoc) return;
    const parsed = parseHistorySnapshot(body, 'kanban');
    if (parsed.noteKind !== 'kanban') return;
    const snapshotDoc = new Y.Doc();
    if (parsed.bytes.byteLength > 0) Y.applyUpdate(snapshotDoc, parsed.bytes);
    try {
      capturingHistory = true;
      writeBoardToYDoc(
        yDoc,
        readBoardFromYDoc(snapshotDoc),
        KANBAN_RESTORE_ORIGIN
      );
      // Undo would put back once more what the restore has put back already.
      // The restore has an undo of its own, in the history.
      undoManager?.clear();
      updateUndoState();
      board = readBoardFromYDoc(yDoc);
      closeEditorOfRemovedCard();
    } finally {
      capturingHistory = false;
      snapshotDoc.destroy();
    }
  }

  /**
   * Did this doc update come from the user editing *here*? Widget reconciles
   * carry `KANBAN_LOCAL_ORIGIN`; undo/redo transactions carry the UndoManager
   * itself. Everything else (the default-board seed, a history restore, collab
   * peers, provider (re)connect state) is not a local edit and must not drive
   * the history snapshot.
   */
  function isLocalEditOrigin(origin: unknown): boolean {
    return origin === KANBAN_LOCAL_ORIGIN || origin === undoManager;
  }

  // ---- Collab provider (same as markdown notes) ----
  const collabSession = createCollabSession({
    getContext: () => {
      const url = getRoomSocketUrl(
        (getSettingValue('account.serverUrl') as string | undefined) ?? ''
      );
      if (!url || !(yDoc && awareness)) return null;
      return { noteId, url, value: { doc: yDoc, awareness } };
    },
    create: (context, connection) =>
      new CollabProvider({ ...connection, ...context })
  });
  const setupCollabProvider = collabSession.setup;

  onMount(async () => {
    if (!host) return;
    mobile = isMobile();
    try {
      const undoKey = `kanban:${noteId}`;
      const note = await loadNote(noteId);
      if (!host) return; // unmounted while awaiting
      // A newer app converted it before this window's tree heard of it. The
      // tree has it opened read-only next.
      if (note.newer_version) return;
      const savedUndo = await takeRetainedUndo<YjsUndoJSON>(
        undoKey,
        note,
        () => !!host
      );
      if (!host) return;

      const localYDoc = new Y.Doc();
      yDoc = localYDoc;
      storedRevision = { id: note.id, revision: note.revision };
      const restoreUndo =
        savedUndo && loadRetainedYjsUndo(localYDoc, savedUndo);
      if (note.yrs_state.length > 0) {
        try {
          Y.applyUpdate(localYDoc, new Uint8Array(note.yrs_state));
        } catch (err) {
          console.warn('[KanbanNoteEditor] yrs_state hydration failed', err);
        }
      }
      // A brand-new board (never edited) has no columns yet — seed the default
      // three so the user lands on a usable board. No-op for existing boards.
      observeConversion(localYDoc, () => (converted = true));
      seedDefaultBoard(localYDoc);
      board = readBoardFromYDoc(localYDoc);
      const manager = createKanbanUndoManager(localYDoc);
      undoManager = manager;
      restoreUndo?.(manager);
      releaseUndo = retainUndoOnUnload(undoKey, () => captureYjsUndo(manager));
      updateUndoState();

      const localAwareness = new Awareness(localYDoc);
      awareness = localAwareness;
      const userName = authSession.current?.username ?? null;
      if (userName) {
        localAwareness.setLocalStateField('user', {
          name: userName,
          color: pickCursorColor(userName)
        });
      }

      // Every mutation — local reconcile writes, collab-applied peer ops, or a
      // sync merge — lands as a `Y.Doc` 'update'. One hook drives the debounced
      // save; sync-merge updates skip it (already persisted, and the pull
      // recorded it in history). Peer ops count as remote history edits;
      // other provider traffic counts as none.
      localYDoc.on('update', (_update: Uint8Array, origin: unknown) => {
        if (!saveReady) return;
        if (isLocalEditOrigin(origin) || origin === KANBAN_RESTORE_ORIGIN)
          converted = true;
        if (origin === REMOTE_SYNC_ORIGIN) return;
        scheduleSave();
        if (capturingHistory) return;
        if (isLocalEditOrigin(origin)) historyCapture.schedule();
        else if (origin instanceof CollabProvider)
          historyCapture.schedule('remote');
      });
      saveReady = true;

      // Rebuild the widget props only when a remote/peer change touches the
      // doc; local reconciles carry KANBAN_LOCAL_ORIGIN and are ignored so the
      // widget keeps its own optimistic state mid-interaction.
      stopObserve = observeBoard(localYDoc, (events) => {
        docChanges += 1;
        for (const changed of descriptionChanges)
          changed(events[0].transaction);
        if (isLocalOnly(events)) return;
        board = readBoardFromYDoc(localYDoc);
        const removed = closeEditorOfRemovedCard();
        // Someone else deleted it, maybe while the user was typing there.
        if (removed !== null && events[0].transaction.origin !== undoManager)
          pushToast(
            tUiFormat('editor.kanban.openCardDeleted', {
              card: shortName(removed)
            }),
            { durationMs: 0 }
          );
      });

      lastSeenPushed = tree.notesById[noteId]?.pushed ?? false;
      await setupCollabProvider();
      // Closed meanwhile. `noteId` can be the next note's by now.
      if (!host) return;
      collabReady = true;
      unsubSession = onSessionChange(() => {
        void setupCollabProvider();
      });

      // Merge freshly-synced state into the live doc (CRDT-safe). Tagged so the
      // update handler doesn't re-save what just came off disk.
      unsubSync = onRemoteNoteChange(
        () => noteId,
        (fresh) => {
          // Converted to a version this app cannot write: nothing of it goes
          // into the document or to the room. The tree has it opened
          // read-only next; what is not saved yet is kept as a copy.
          if (fresh.newer_version) {
            void saveScheduler.flush().catch(() => {});
            collabSession.disconnect();
            return;
          }
          if (yDoc && fresh.yrs_state.length > 0) {
            Y.applyUpdate(
              yDoc,
              new Uint8Array(fresh.yrs_state),
              REMOTE_SYNC_ORIGIN
            );
            storedRevision = { id: fresh.id, revision: fresh.revision };
          }
        }
      );

      // Command-bus listener: handle app-level active-note search and displace
      // any hidden editor listener so markdown/pdf commands don't leak across
      // panes (same rationale as the other custom note editors).
      editorListener = {
        kind: 'kanban',
        host,
        noteId,
        onCommand: (id: string) => {
          if (id === SEARCH_ACTIVE_NOTE_COMMAND) {
            openKanbanSearch();
            return true;
          }
          // A text field on the board, such as its search or a card title,
          // undoes its own typing; the board's history is for board changes.
          if (id === APP_UNDO_COMMAND) {
            if (textFieldHasFocus()) return false;
            undoKanbanAction();
            return true;
          }
          if (id === APP_REDO_COMMAND) {
            if (textFieldHasFocus()) return false;
            redoKanbanAction();
            return true;
          }
          return false;
        }
      };
      registerEditor(editorListener);

      unregisterHistory = registerNoteHistory(noteId, {
        currentSnapshot: () => currentSnapshot(),
        restoreSnapshot: (snapshot) => restoreSnapshot(snapshot),
        snapshotNow: () => historyCapture.snapshotNow(),
        peerCount: () => otherPeerCount(awareness)
      });

      loading = false;
    } catch (err) {
      loadError = toErrorMessage(err);
      loading = false;
      console.error('[KanbanNoteEditor] load failed', err);
    }
  });

  // Re-promote this editor on focus so the most recently focused note wins the
  // command bus (mirrors NoteEditor / FreeformNoteEditor).
  $effect(() => {
    if (!host || !editorListener) return;
    const listener = editorListener;
    const el = host;
    const onFocusIn = () => registerEditor(listener);
    el.addEventListener('focusin', onFocusIn);
    return () => {
      el.removeEventListener('focusin', onFocusIn);
    };
  });

  // Re-attach live collab the moment a freshly-created note completes its first
  // push (room key only resolves post-push).
  $effect(() => {
    const pushed = tree.notesById[noteId]?.pushed ?? false;
    if (!collabReady) return;
    if (pushed === lastSeenPushed) return;
    lastSeenPushed = pushed;
    void setupCollabProvider();
  });

  // Resolve assignee candidates from the note's share scope.
  $effect(() => {
    const me = authSession.current?.username ?? null;
    const note = tree.notesById[noteId];
    let cancelled = false;
    void resolveShareScopeUsers(
      note?.parent_collection_id ?? null,
      tree.collectionsById,
      me
    ).then((users) => {
      if (cancelled) return;
      userOptions = users.map((u) => ({ id: u.username, label: u.username }));
    });
    return () => {
      cancelled = true;
    };
  });

  onDestroy(() => {
    releaseUndo?.();
    clearNoteStatus(noteId);
    cleanupListPointerDrag();
    cleanupMobileListTransitionGhost();
    clearMobileTabHold();
    if (mobileCardEditorNavHeld) {
      mobileCardEditorNavHeld = false;
      closeNavOverlay(MOBILE_CARD_EDITOR_NAV_ID);
    }
    if (mobileListManagerNavHeld) {
      mobileListManagerNavHeld = false;
      closeNavOverlay(MOBILE_LIST_MANAGER_NAV_ID);
    }
    historyCapture.close(saveScheduler.destroy());
    stopObserve?.();
    unsubSession?.();
    unsubSync?.();
    unregisterHistory?.();
    if (editorListener) unregisterEditor(editorListener);
    collabSession.destroy();
    awareness?.destroy();
    awareness = null;
    undoManager?.destroy();
    undoManager = null;
    yDoc?.destroy();
    yDoc = null;
  });
</script>

{#snippet renderColumnHeader(context: KanbanColumnHeaderContext)}
  {@const columnId = String(context.column.id)}
  <KanbanListHeader
    {context}
    renaming={renamingListId === columnId}
    onStartRename={() => startRenameList(columnId)}
    onCommitRename={(value) => commitRenameList(columnId, value)}
    onCancelRename={cancelRenameList}
    onOpenMenu={(event) => openListMenu(event, columnId)}
    onDragStart={(event) => beginListPointerDrag(event, columnId)}
    {mobile}
  />
{/snippet}

{#snippet renderBoardEnd()}
  {#if !isTrashed}
    <KanbanAddListControl
      creating={creatingList}
      onStart={startAddColumn}
      onCommit={addColumn}
      onCancel={cancelAddColumn}
    />
  {/if}
{/snippet}

<div class="relative flex h-full flex-col" bind:this={host}>
  {#if loadingSign.shown}
    <LoadingCover label={tUi('editor.kanban.loading')} />
  {/if}
  {#if loadError}
    <div
      class="flex h-full items-center justify-center p-6 text-sm text-destructive"
    >
      {loadError}
    </div>
  {:else if !loading}
    {#if isTrashed}
      <TrashBanner {noteId} />
    {/if}
    <div class="relative min-h-0 flex-1">
      {#key [widgetLanguage, newCardLabel].join()}
        <KanbanLocale language={widgetLanguage} {newCardLabel}>
          <ThemeComponent>
            <div class="kanban-scope flex flex-col" class:mobile>
              {#if !isTrashed && !mobile}
                <div class="kanban-toolbar-shell">
                  <Toolbar dense aria-label={tUi('editor.kanban.toolbar')}>
                    <ToolbarButton
                      onclick={undoKanbanAction}
                      disabled={!canUndo}
                      aria-label={tUi('editor.toolbar.undo')}
                      title={tUi('editor.toolbar.undo')}
                    >
                      <Undo2 aria-hidden="true" />
                    </ToolbarButton>

                    <ToolbarButton
                      onclick={redoKanbanAction}
                      disabled={!canRedo}
                      aria-label={tUi('editor.toolbar.redo')}
                      title={tUi('editor.toolbar.redo')}
                    >
                      <Redo2 aria-hidden="true" />
                    </ToolbarButton>
                  </Toolbar>
                </div>
                {#if searchOpen}
                  <KanbanSearchPanel
                    bind:this={searchPanel}
                    filters={searchFilters}
                    columns={board.columns}
                    priorities={priorityOptions}
                    labels={board.labels ?? []}
                    users={userOptions}
                    matchCount={searchMatchCount}
                    totalCount={storedCards.length}
                    onChange={updateKanbanSearch}
                    onClose={closeKanbanSearch}
                  />
                {/if}
              {/if}
              {#if mobile}
                <nav
                  class="mobile-list-tabs"
                  aria-label={tUi('editor.kanban.lists')}
                  bind:this={mobileTabs}
                >
                  {#each board.columns as column (column.id)}
                    <button
                      type="button"
                      class:active={column.id === mobileActiveColumn?.id}
                      data-list-id={column.id}
                      aria-current={column.id === mobileActiveColumn?.id
                        ? 'page'
                        : undefined}
                      onpointerdown={beginMobileTabHold}
                      onclick={() => handleMobileTabClick(column.id)}
                      oncontextmenu={(event) => event.preventDefault()}
                    >
                      {column.label}
                    </button>
                  {/each}
                  {#if !isTrashed}
                    <button
                      type="button"
                      class="mobile-add-list"
                      aria-label={tUi('editor.kanban.addList')}
                      onclick={startAddColumn}
                    >
                      <Plus aria-hidden="true" />
                    </button>
                  {/if}
                </nav>
              {/if}
              <!-- Right-click a card to open the Edit/Duplicate/Delete menu. -->
              <div
                class="mobile-board-viewport relative min-h-0 flex-1"
                class:mobile-list-enter-previous={mobileListTransitionDirection ===
                  'previous'}
                class:mobile-list-enter-next={mobileListTransitionDirection ===
                  'next'}
                bind:this={mobileBoardViewport}
                role="presentation"
                oncontextmenucapture={openCardMenu}
                onpointerdowncapture={rememberCardEditorPressOrigin}
                onclickcapture={closeCardEditorOnBoardClick}
              >
                <Kanban
                  cards={board.cards}
                  columns={renderedColumns}
                  card={cardShape}
                  cardContent={KanbanCardContent}
                  columnHeader={renderColumnHeader}
                  boardEnd={mobile ? undefined : renderBoardEnd}
                  visibleColumn={mobile ? mobileActiveColumn?.id : undefined}
                  onCardDragEdge={mobile
                    ? switchMobileListDuringCardDrag
                    : undefined}
                  readonly={isTrashed}
                  init={handleInit}
                />
                {#if api && !isTrashed}
                  <Editor
                    {api}
                    items={editorItems}
                    css="kanban-card-editor"
                    {mobile}
                    onOpenChange={handleCardEditorOpenChange}
                  />
                {/if}
              </div>
              <KanbanCardMenu
                {api}
                css="kanban-card-menu"
                bind:this={cardMenu}
              />
            </div>
          </ThemeComponent>
        </KanbanLocale>
      {/key}
    </div>
    {#if listMenu && mobile}
      {@const mobileListIndex = board.columns.findIndex(
        (column) => column.id === listMenu?.id
      )}
      {@const mobileList = board.columns[mobileListIndex]}
      <button
        type="button"
        class="mobile-list-menu-backdrop"
        aria-label={tUi('close')}
        onclick={() => (listMenu = null)}
      ></button>
      <div
        class="mobile-list-menu"
        role="dialog"
        aria-modal="true"
        aria-label={tUi('editor.kanban.listMenu')}
      >
        <h2>{mobileList?.label}</h2>
        <button
          type="button"
          onclick={() => listMenu && startRenameList(listMenu.id)}
        >
          <Pencil aria-hidden="true" />
          {tUi('editor.kanban.renameList')}
        </button>
        <button
          type="button"
          disabled={mobileListIndex <= 0}
          onclick={() => listMenu && moveMobileColumn(listMenu.id, -1)}
        >
          <ArrowLeft aria-hidden="true" />
          {tUi('editor.kanban.moveListLeft')}
        </button>
        <button
          type="button"
          disabled={mobileListIndex >= board.columns.length - 1}
          onclick={() => listMenu && moveMobileColumn(listMenu.id, 1)}
        >
          <ArrowRight aria-hidden="true" />
          {tUi('editor.kanban.moveListRight')}
        </button>
        <button
          type="button"
          class="destructive"
          disabled={board.columns.length <= 1}
          onclick={() => {
            if (!listMenu) return;
            const id = listMenu.id;
            listMenu = null;
            void removeColumn(id);
          }}
        >
          <Trash2 aria-hidden="true" />
          {tUi('editor.kanban.deleteList')}
        </button>
      </div>
    {:else if listMenu}
      <AppContextMenu
        x={listMenu.x}
        y={listMenu.y}
        items={listMenuItems}
        layer="editor"
        onClose={() => (listMenu = null)}
      />
    {/if}
    {#if mobile && creatingList}
      <NameInputSheet
        title={tUi('editor.kanban.addList')}
        placeholder={tUi('editor.kanban.newList')}
        submitLabel={tUi('editor.kanban.addList')}
        onSubmit={addColumn}
        onClose={cancelAddColumn}
      />
    {/if}
    {#if mobile && mobileListManagerOpen}
      <KanbanMobileListManager
        columns={board.columns}
        activeId={mobileActiveColumn?.id ?? null}
        onMove={moveColumn}
        onRename={renameColumn}
        onClose={closeMobileListManager}
      />
    {/if}
  {/if}
</div>

<style>
  /* Re-skin the SVAR widget with the app's design tokens so the board matches
     the rest of the UI in both light and dark. Set on an inner wrapper (a
     closer ancestor than SVAR's .wx-*-theme div) so these win regardless of
     stylesheet order. Several kanban vars are hardcoded hex in the SVAR theme,
     so they're listed explicitly rather than relying on the base-var
     derivations.

     Surfaces map onto the app's elevation scale (see docs/internal/theming.md): the
     board is a panel, a column is a container on that panel, and a card is an
     item on the column — surface-1 → 2 → 3. Previously the column was --muted
     and the card --card, which in dark mode put the column a full 0.10
     lightness ABOVE the board while the cards sat below it, so the columns
     read as pale slabs with darker cards floating on them. */
  .kanban-scope {
    height: 100%;
    width: 100%;

    /* base palette */
    --wx-background: var(--surface-3);
    --wx-background-alt: var(--surface-2);
    --wx-background-hover: var(--accent);
    --wx-border-color: var(--border);
    --wx-color-font: var(--foreground);
    --wx-color-font-alt: var(--muted-foreground);
    --wx-color-font-disabled: var(--muted-foreground);
    --wx-color-primary: var(--accent-brand);
    --wx-color-primary-font: var(--accent-brand-foreground);
    --wx-color-link: var(--accent-brand);
    --wx-color-danger: var(--destructive);
    --wx-color-disabled: var(--muted);
    --wx-color-disabled-alt: var(--muted);
    --wx-icon-color: var(--muted-foreground);
    --wx-border: 1px solid var(--border);
    --wx-border-light: 1px solid var(--border);
    --wx-border-medium: 1px solid var(--border);
    --wx-border-radius: var(--radius-md);
    --wx-radius-major: var(--radius-md);
    --wx-font-family: inherit;
    --wx-font-size: 0.875rem;
    --wx-line-height: 1.25rem;
    --wx-font-size-md: 0.875rem;
    --wx-line-height-md: 1.5rem;
    --wx-font-size-hd: 1rem;
    --wx-line-height-hd: 1.5rem;
    --wx-font-weight: 400;
    --wx-font-weight-md: 600;
    --wx-font-weight-b: 700;
    /* Theme-aware: the light-mode values were near-invisible on a dark board. */
    --wx-shadow-light: var(--elevation-overlay);
    --wx-shadow-medium: none;
    --wx-box-shadow: var(--elevation-overlay);

    /* editor / form surfaces */
    --wx-field-gutter: 1rem;
    --wx-input-background: transparent;
    --wx-input-background-disabled: var(--muted);
    --wx-input-border: 1px solid var(--input);
    --wx-input-border-disabled: 1px solid var(--border);
    --wx-input-border-focus: 1px solid var(--ring);
    --wx-input-border-radius: var(--radius-sm);
    --wx-input-font-color: var(--foreground);
    --wx-input-icon-color: var(--muted-foreground);
    --wx-input-placeholder-color: var(--muted-foreground);
    --wx-label-font-color: var(--foreground);
    --wx-popup-background: var(--popover);
    --wx-popup-border: 1px solid var(--border);
    --wx-popup-border-radius: var(--radius-md);
    --wx-popup-shadow: var(--wx-shadow-light);
    --wx-modal-background: var(--surface-3);
    --wx-modal-border: 1px solid var(--border);
    --wx-modal-border-radius: 0;
    --wx-modal-shadow: none;
    --wx-modal-width: 28rem;
    --wx-button-background: var(--secondary);
    --wx-button-border: 1px solid transparent;
    --wx-button-border-radius: var(--radius-sm);
    --wx-button-danger-font-color: var(--destructive-foreground);
    --wx-button-font-color: var(--secondary-foreground);
    --wx-button-pressed: var(--accent);
    --wx-button-primary-pressed: var(--accent-brand);
    --wx-button-danger-pressed: var(--destructive);
    --wx-button-box-shadow: none;
    --wx-button-primary-box-shadow: none;
    --wx-slider-background: var(--muted);
    --wx-slider-primary: var(--accent-brand);

    /* kanban surfaces (hardcoded in the SVAR theme — override directly) */
    --wx-kanban-bg: var(--surface-1);
    --wx-kanban-column-bg: var(--surface-2);
    --wx-kanban-card-bg: var(--surface-3);
    --wx-kanban-tag-bg: var(--accent);
    --wx-kanban-avatar-bg: var(--surface-2);
    --wx-kanban-border-color: var(--border);
    --wx-kanban-progress-bg: var(--surface-2);
    --wx-kanban-progress-fill: var(--accent-brand);
    --wx-kanban-card-shadow: var(--elevation-raised);
  }

  /* Board actions stay in the compact toolbar; list actions live on the lists. */
  .kanban-toolbar-shell {
    flex-shrink: 0;
    border-bottom: 1px solid var(--border);
    background: var(--background);
  }
  .mobile-list-tabs {
    display: flex;
    min-height: 3rem;
    flex: 0 0 auto;
    align-items: stretch;
    gap: 0.25rem;
    overflow-x: auto;
    border-bottom: 1px solid var(--border);
    background: var(--background);
    padding: 0 0.5rem;
    scrollbar-width: none;
  }
  .mobile-list-tabs::-webkit-scrollbar {
    display: none;
  }
  .mobile-list-tabs button {
    position: relative;
    display: inline-flex;
    min-width: max-content;
    min-height: 3rem;
    align-items: center;
    justify-content: center;
    border: 0;
    background: transparent;
    color: var(--muted-foreground);
    font-size: 0.875rem;
    font-weight: 600;
    padding: 0 0.75rem;
  }
  .mobile-list-tabs button.active {
    color: var(--foreground);
  }
  .mobile-list-tabs button.active::after {
    position: absolute;
    right: 0.5rem;
    bottom: 0;
    left: 0.5rem;
    height: 2px;
    border-radius: 999px 999px 0 0;
    background: var(--primary);
    content: '';
  }
  .mobile-list-tabs .mobile-add-list {
    width: 3rem;
    min-width: 3rem;
    padding: 0;
  }
  .mobile-list-menu-backdrop {
    position: fixed;
    z-index: 260;
    inset: 0;
    border: 0;
    background: var(--scrim);
  }
  .mobile-list-menu {
    position: fixed;
    z-index: 270;
    right: 0;
    bottom: 0;
    left: 0;
    display: flex;
    max-height: 80vh;
    flex-direction: column;
    border: 1px solid var(--border);
    border-radius: 0.75rem 0.75rem 0 0;
    background: var(--card);
    box-shadow: 0 -12px 32px rgb(0 0 0 / 0.18);
    padding: 0.5rem max(0.75rem, env(safe-area-inset-right))
      max(0.75rem, env(safe-area-inset-bottom))
      max(0.75rem, env(safe-area-inset-left));
  }
  .mobile-list-menu h2 {
    overflow: hidden;
    margin: 0;
    padding: 0.75rem;
    font-size: 0.875rem;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .mobile-list-menu button {
    display: flex;
    min-height: 3rem;
    align-items: center;
    gap: 0.75rem;
    border: 0;
    border-radius: var(--radius-md);
    background: transparent;
    color: var(--foreground);
    font-size: 0.9375rem;
    padding: 0 0.75rem;
    text-align: left;
  }
  .mobile-list-menu button:active:not(:disabled) {
    background: var(--accent);
  }
  .mobile-list-menu button:disabled {
    opacity: 0.4;
  }
  .mobile-list-menu button.destructive {
    color: var(--destructive);
  }
  .mobile-list-menu button :global(svg) {
    width: 1.125rem;
    height: 1.125rem;
    flex: 0 0 auto;
  }
  .mobile-add-list :global(svg) {
    width: 1.125rem;
    height: 1.125rem;
  }
  :global(.kanban-scope.mobile .wx-scroll),
  :global(.kanban-scope.mobile .wx-content),
  :global(.kanban-scope.mobile .wx-column) {
    width: 100%;
    min-width: 0;
  }
  :global(.kanban-scope.mobile .wx-board) {
    padding: 0;
  }
  :global(.kanban-scope.mobile .wx-content) {
    height: 100%;
    padding: 0;
  }
  /* Mobile pages through one list at a time, so the column IS the screen.
     Give it the board's own surface rather than the container step: a
     full-bleed surface-2 slab edge to edge reads as a giant grey panel with
     nothing to contain, which is what made the mobile board look so unlike
     the rest of the app. On the board surface the cards (surface-3) simply
     float on the page, and the list identity is carried by the tab strip
     above instead of by a background colour. */
  :global(.kanban-scope.mobile .wx-column) {
    max-width: 100%;
    flex: 1 1 100%;
    height: 100%;
    border-radius: 0;
    background: var(--surface-1);
  }
  /* Expanded past the plain 0.75rem so cards clear a notch or rounded corner
     in landscape, matching the mobile editor's reading gutter. */
  :global(.kanban-scope.mobile .wx-column-cards) {
    padding: 0.75rem;
    padding-left: max(0.75rem, env(safe-area-inset-left));
    padding-right: max(0.75rem, env(safe-area-inset-right));
  }
  :global(.kanban-scope.mobile .wx-card) {
    min-height: 3.5rem;
    padding-right: 2.75rem;
  }
  .mobile-board-viewport {
    overflow: hidden;
  }
  .mobile-list-enter-previous
    :global(.wx-column:not(.mobile-list-transition-ghost)) {
    animation: mobile-list-enter-previous 260ms cubic-bezier(0.32, 0.72, 0, 1);
  }
  .mobile-list-enter-next
    :global(.wx-column:not(.mobile-list-transition-ghost)) {
    animation: mobile-list-enter-next 260ms cubic-bezier(0.32, 0.72, 0, 1);
  }
  :global(.mobile-list-transition-ghost.mobile-list-exit-previous) {
    animation: mobile-list-exit-previous 260ms cubic-bezier(0.32, 0.72, 0, 1)
      forwards;
  }
  :global(.mobile-list-transition-ghost.mobile-list-exit-next) {
    animation: mobile-list-exit-next 260ms cubic-bezier(0.32, 0.72, 0, 1)
      forwards;
  }
  @keyframes mobile-list-enter-previous {
    from {
      transform: translateX(-100%);
    }
    to {
      transform: translateX(0);
    }
  }
  @keyframes mobile-list-enter-next {
    from {
      transform: translateX(100%);
    }
    to {
      transform: translateX(0);
    }
  }
  @keyframes mobile-list-exit-previous {
    from {
      transform: translateX(0);
    }
    to {
      transform: translateX(100%);
    }
  }
  @keyframes mobile-list-exit-next {
    from {
      transform: translateX(0);
    }
    to {
      transform: translateX(-100%);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .mobile-list-enter-previous :global(.wx-column),
    .mobile-list-enter-next :global(.wx-column),
    :global(.mobile-list-transition-ghost) {
      animation: none;
    }
  }
  :global(.kanban-scope .mindstream-list-placeholder) {
    opacity: 0.18;
  }
  @media (hover: hover) and (pointer: fine) {
    :global(.kanban-scope .wx-content) {
      width: max-content;
      min-width: 100%;
    }
    /* Centre a board narrower than the pane with auto margins, not
       justify-content: a centred row wider than its box overflows on the
       left too, where it cannot be scrolled to, and the first list loses
       its title and cards there. Auto margins shrink to nothing instead. */
    :global(.kanban-scope .wx-content > :first-child) {
      margin-inline-start: auto;
    }
    :global(.kanban-scope .wx-content > :last-child) {
      margin-inline-end: auto;
    }
  }
  :global(.kanban-list-drag-ghost) {
    position: fixed !important;
    z-index: 250;
    border: 1px solid var(--ring);
    border-radius: var(--wx-radius-major, var(--radius-md));
    margin: 0 !important;
    opacity: 0.96;
    overflow: hidden;
    box-shadow:
      0 0 0 1px var(--ring),
      0 8px 20px rgb(0 0 0 / 0.18);
    pointer-events: none;
    will-change: left;
  }
  :global(.kanban-list-drag-ghost .wx-column) {
    border-radius: inherit;
    background: transparent;
  }
  :global(.kanban-list-drag-ghost .wx-column-header) {
    background: var(--muted);
  }
  :global(.kanban-list-drag-ghost .wx-column-cards) {
    gap: 8px;
    padding: 8px;
  }
  :global(.kanban-list-drag-ghost .wx-card) {
    border-radius: var(--radius-md);
    background: var(--surface-3) !important;
    box-shadow: var(--elevation-raised);
  }
  :global(.kanban-list-drag-ghost .wx-body) {
    -webkit-backdrop-filter: blur(10px) saturate(1.1);
    backdrop-filter: blur(10px) saturate(1.1);
  }
  :global(.kanban-list-drag-ghost .wx-body) {
    background: color-mix(in oklch, var(--surface-2) 78%, transparent);
  }
  :global(.kanban-scope .wx-sidearea:has(.kanban-card-editor)) {
    z-index: 240;
    max-width: 100%;
    background: var(--surface-3);
    color: var(--foreground);
  }
  :global(.kanban-scope.mobile .wx-sidearea:has(.kanban-card-editor)) {
    position: fixed;
    width: 100vw;
    min-width: 0;
    height: 100dvh;
    max-height: none;
    box-sizing: border-box;
    inset: 0;
    border: 0;
    border-radius: 0;
    padding-top: env(safe-area-inset-top);
    padding-right: env(safe-area-inset-right);
    padding-bottom: env(safe-area-inset-bottom);
    padding-left: env(safe-area-inset-left);
  }
  :global(.kanban-scope .wx-sidearea:has(.kanban-card-editor) + .wx-overlay) {
    z-index: 230;
  }
  :global(.wx-popup),
  :global(.wx-menu.kanban-card-menu) {
    z-index: 250;
  }
  /*
   * The upstream panel is a grid whose single auto track is sized by its
   * widest child. SVAR hard-codes `--wx-field-width: 600px` on `.wx-sections`,
   * so the track grew to 640px inside a 448px side area and the right ~30% of
   * every row (the Delete button included) was clipped by the board viewport.
   * Cap the track and let the fields take the width they are given instead.
   */
  :global(.kanban-scope .kanban-card-editor) {
    grid-template-columns: minmax(0, 1fr);
    background: var(--background);
    color: var(--foreground);
  }
  :global(.kanban-scope.mobile .kanban-card-editor) {
    width: 100% !important;
    height: 100%;
    padding: 0;
    --wx-button-height: 2.75rem;
    --wx-button-padding: 0.625rem 0.875rem;
  }
  :global(.kanban-scope.mobile .kanban-card-editor .wx-editor-toolbar) {
    min-height: 3.5rem;
    margin: 0;
    border-bottom: 1px solid var(--border);
    padding: 0.375rem 0.5rem;
  }
  :global(.kanban-scope.mobile .kanban-card-editor .wx-toolbar) {
    min-height: 2.75rem;
    padding: 0;
  }
  :global(.kanban-scope.mobile .kanban-card-editor .wx-tb-element) {
    min-height: 2.75rem;
  }
  :global(.kanban-scope .kanban-card-editor .wx-content) {
    width: 100%;
    min-width: 0;
    background: var(--background);
  }
  :global(.kanban-scope .kanban-card-editor .wx-sections) {
    --wx-field-width: 100%;
    margin-inline: 1.25rem;
  }
  :global(.kanban-scope .kanban-card-editor .wx-field) {
    margin-bottom: 1rem;
  }
  :global(.kanban-scope .kanban-card-editor .wx-label) {
    color: var(--foreground);
  }
  :global(.kanban-scope .kanban-card-editor input),
  :global(.kanban-scope .kanban-card-editor textarea),
  :global(.kanban-scope .kanban-card-editor .wx-richselect) {
    box-shadow: none;
    transition:
      border-color 120ms,
      box-shadow 120ms;
  }
  :global(.kanban-scope .kanban-card-editor input:focus),
  :global(.kanban-scope .kanban-card-editor textarea:focus),
  :global(.kanban-scope .kanban-card-editor .wx-richselect:focus) {
    box-shadow: 0 0 0 1px var(--ring);
  }
  :global(.kanban-scope .kanban-card-editor .wx-text.wx-error input:focus) {
    border-color: var(--destructive);
    box-shadow: 0 0 0 1px var(--destructive);
  }
  :global(.kanban-scope .kanban-card-editor .wx-editor-toolbar) {
    padding-inline: 1.25rem;
  }
  :global(.kanban-scope .kanban-card-editor .wx-button.wx-icon) {
    background: var(--accent);
    color: var(--accent-foreground);
  }
  :global(.kanban-scope .kanban-card-editor .wx-button.wx-danger) {
    background: var(--destructive);
    color: var(--destructive-foreground);
  }
  :global(.wx-popup) {
    --wx-background-hover: var(--accent);
    --wx-input-font-family: inherit;
    --wx-input-font-size: 0.875rem;
    --wx-input-font-color: var(--popover-foreground);
    --wx-input-font-weight: 400;
    --wx-input-line-height: 1.25rem;
    --wx-input-padding: 0.375rem 0.5rem;
    --wx-popup-background: var(--popover);
    --wx-popup-border: 1px solid var(--border);
    --wx-popup-border-radius: var(--radius-md);
    --wx-popup-shadow: var(--elevation-overlay);
  }
  :global(.wx-popup .wx-list) {
    scrollbar-width: thin;
    scrollbar-color: oklch(from var(--foreground) l c h / 0.3) transparent;
  }
  :global(.wx-menu.kanban-card-menu) {
    --wx-background: var(--popover);
    --wx-background-alt: var(--accent);
    --wx-border-medium: 1px solid var(--border);
    --wx-border-radius: var(--radius-md);
    --wx-color-font: var(--popover-foreground);
    --wx-color-font-disabled: var(--muted-foreground);
    --wx-font-family: inherit;
    --wx-font-size: 0.875rem;
    --wx-font-weight: 400;
    --wx-icon-color: var(--muted-foreground);
    --wx-icon-size: 1rem;
    --wx-shadow-light: var(--elevation-overlay);

    border: 1px solid var(--border);
    color: var(--popover-foreground);
    overflow: hidden;
  }
  :global(.wx-menu.kanban-card-menu .wx-option) {
    gap: 0.5rem;
    height: auto;
    min-height: 2rem;
    padding: 0.375rem 0.75rem;
    line-height: 1.25rem;
  }
  :global(.wx-menu.kanban-card-menu .wx-option:hover) {
    color: var(--accent-foreground);
  }
  :global(.wx-menu.kanban-card-menu .wx-value) {
    padding: 0;
  }
  :global(.wx-menu.kanban-card-menu .wx-icon) {
    margin-right: 0;
  }
  :global(.wx-menu.kanban-card-menu .wx-separator) {
    border-top-color: var(--border);
  }
  /* Match the app's thin themed scrollbars on the SVAR scroll containers
     (see .themed-scrollbar in app.css) instead of the thick OS default. */
  :global(.kanban-scope .wx-board),
  :global(.kanban-scope .wx-scroll-board),
  :global(.kanban-scope .wx-column-cards),
  :global(.kanban-scope .wx-scroll) {
    scrollbar-width: thin;
    scrollbar-color: oklch(from var(--foreground) l c h / 0.3) transparent;
  }
  :global(.kanban-scope .wx-board)::-webkit-scrollbar,
  :global(.kanban-scope .wx-scroll-board)::-webkit-scrollbar,
  :global(.kanban-scope .wx-column-cards)::-webkit-scrollbar,
  :global(.kanban-scope .wx-scroll)::-webkit-scrollbar {
    width: 12px;
    height: 12px;
  }
  :global(.kanban-scope .wx-board)::-webkit-scrollbar-track,
  :global(.kanban-scope .wx-scroll-board)::-webkit-scrollbar-track,
  :global(.kanban-scope .wx-column-cards)::-webkit-scrollbar-track,
  :global(.kanban-scope .wx-scroll)::-webkit-scrollbar-track {
    background: transparent;
  }
  :global(.kanban-scope .wx-board)::-webkit-scrollbar-thumb,
  :global(.kanban-scope .wx-scroll-board)::-webkit-scrollbar-thumb,
  :global(.kanban-scope .wx-column-cards)::-webkit-scrollbar-thumb,
  :global(.kanban-scope .wx-scroll)::-webkit-scrollbar-thumb {
    background: oklch(from var(--foreground) l c h / 0.22);
    background-clip: content-box;
    border: 3px solid transparent;
    border-radius: 8px;
    transition: background-color 120ms;
  }
  :global(.kanban-scope .wx-board)::-webkit-scrollbar-thumb:hover,
  :global(.kanban-scope .wx-scroll-board)::-webkit-scrollbar-thumb:hover,
  :global(.kanban-scope .wx-column-cards)::-webkit-scrollbar-thumb:hover,
  :global(.kanban-scope .wx-scroll)::-webkit-scrollbar-thumb:hover {
    background: oklch(from var(--foreground) l c h / 0.45);
    background-clip: content-box;
  }
</style>
