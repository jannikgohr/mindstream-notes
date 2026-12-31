<script lang="ts">
  import { toErrorMessage } from '$lib/api/errors';
  import { captureBrowserAcknowledgement } from '$lib/browser/recovery';
  import { checkpointBrowserDocument } from '$lib/browser/document-recovery';
  import InkPageManager from '$lib/ink/InkPageManager.svelte';
  import { useNavOverlay } from '$lib/mobile/state.svelte';
  import RecognizedTextSheet from '$lib/ink/RecognizedTextSheet.svelte';
  import { migratePdfInk, upgradePdfBackgrounds } from '$lib/ink/pdf-import';
  import type { PageImageProgress } from '$lib/ink/page-images';
  import {
    createPdfBackgroundCache,
    indexInkNote,
    type PreparedPdfImport
  } from '$lib/ink/pdf-backgrounds';
  import { INK_PAGES, INK_META, INK_SCHEMA } from '$lib/ink/page-document';
  import { DEFAULT_PAGE, layoutForPages, type InkPage } from '$lib/ink/page';
  import { createCanvasResizeLifecycle } from '$lib/ink/canvas-resize-lifecycle';
  import {
    createSettledLayer,
    type SettledFrame,
    type SettledStroke
  } from '$lib/ink/settled-layer';
  import { liveInkStyle } from '$lib/ink/live-ink';
  import {
    NO_SMOOTHING,
    smoothStroke,
    strokeSmoothing,
    type StrokeSmoothing
  } from '$lib/ink/stroke-smoothing';
  import { createInkSaveController } from '$lib/ink/save-controller';
  import { decodeUpdate } from 'yjs';
  import { createCollabSession } from '$lib/editor/collab-session';
  import {
    drawPages as paintPages,
    drawStroke as paintStroke,
    visiblePageBounds as paintVisiblePageBounds,
    type InkScene
  } from '$lib/ink/canvas-painter';
  import {
    clampView as viewClamp,
    defaultView,
    displayInkZoom,
    fitWidthScale,
    fitWidthView,
    pageToScreen as viewPageToScreen,
    placeOfView,
    resizeView,
    scaleFromDisplayInkZoom,
    screenToPage as viewScreenToPage,
    viewAtPlace,
    zoomAroundPoint,
    zoomToScale
  } from '$lib/ink/view-transform';
  import { onRemoteNoteChange } from '$lib/notes/remote-change';
  import { tabMemory } from '$lib/layout/tab-memory';
  import { createHistoryCapture } from '$lib/history/capture-scheduler';
  import { onDestroy, onMount, tick, untrack } from 'svelte';
  import {
    AlignJustify,
    ArrowLeft,
    CircleDashed,
    ClipboardPaste,
    Copy,
    Eraser,
    Grid3x3,
    Grip,
    LassoSelect,
    Monitor,
    MoonStar,
    Palette,
    PenLine,
    Pointer,
    PointerOff,
    PocketKnife,
    PanelsTopLeft,
    Redo2,
    Scissors,
    Settings2,
    Square,
    Sun,
    ScanText,
    Shredder,
    Trash2,
    Undo2
  } from '@lucide/svelte';
  import { mode } from 'mode-watcher';
  import { tooltip } from '$lib/actions/tooltip';
  import {
    Toolbar,
    ToolbarButton,
    ToolbarCollapseWhenOverflow,
    ToolbarSeparator,
    ToolbarZoomControls
  } from '$lib/components/ui/toolbar';
  import { confirm } from '$lib/components/confirm-dialog.svelte';
  import {
    drawingCancelLiveInk,
    drawingEnterImmersiveInkMode,
    drawingExitImmersiveInkMode,
    drawingHideLiveInkOverlay,
    drawingSaveInkState,
    drawingSetControlBounds,
    drawingSetDocumentBounds,
    drawingSetLiveInkFingerDrawing,
    drawingSetLiveInkStyle,
    drawingShowLiveInkOverlay,
    getRoomSocketUrl,
    loadNote,
    onSessionChange,
    isTauri,
    type DrawingToolbarSettings,
    type DrawingToolbarSettingsPayload
  } from '$lib/api';
  import { isAndroid, isMobile } from '$lib/platform';
  import {} from '$lib/layout/page-layout';
  import { tUi, tUiFormat, tValue } from '$lib/settings/i18n.svelte';
  import {
    getSettingValue,
    hasSettingValue,
    setSettingValue
  } from '$lib/settings/store.svelte';
  import { resolvedPreset, themeColorCss } from '$lib/settings/theme-presets';
  import { themeCatalog } from '$lib/settings/theme.svelte';
  import {
    clearNoteStatus,
    setNoteStatus,
    type SavingState
  } from '$lib/stores/note-status.svelte';
  import {
    registerEditor,
    unregisterEditor,
    APP_REDO_COMMAND,
    APP_UNDO_COMMAND,
    type EditorListener
  } from '$lib/hotkeys/bus.svelte';
  import { tree } from '$lib/stores/tree.svelte';
  import { InkWebCollabProvider } from '$lib/sync/ink-web-collab-provider';
  import { registerNoteHistory } from '$lib/stores/note-history-bridge.svelte';
  import {
    parseHistorySnapshot,
    serializeYjsSnapshot
  } from '$lib/history/snapshot';
  import {
    DEFAULT_COLOR,
    DEFAULT_WIDTH,
    InkDocument,
    type InkUndoHistory,
    type StrokeBounds,
    type StrokeStylePatch
  } from '$lib/ink/document';
  import {
    retainUndoOnUnload,
    takeRetainedUndo
  } from '$lib/editor/retained-undo';
  import {
    argbToColorHex,
    colorHexToArgb,
    cssColor,
    displayColor,
    eraserRadiusForWidth,
    frameFromBounds,
    identityTransform,
    INK_COLOR_SETTING,
    INK_COLOR_SWATCHES,
    INK_ERASER_MODE_SETTING,
    INK_FINGER_SETTING,
    INK_PAGE_BACKGROUND_COLOR_SETTING,
    INK_PAGE_BACKGROUND_OPACITY_SETTING,
    INK_PAGE_BACKGROUND_SETTING,
    INK_PAGE_THEME_SETTING,
    INK_QUICK_ZOOMS,
    INK_TOOL_SETTING,
    INK_WIDTH_SETTING,
    INK_ZOOM_STEP,
    normalizeColorHex,
    normalizeInkEraserMode,
    normalizeInkPageBackground,
    normalizeInkPageBackgroundOpacity,
    normalizeInkPageTheme,
    normalizeInkTool,
    normalizeInkWidth,
    POINTER_BUTTON_SECONDARY,
    POINTER_BUTTON_STYLUS_PRIMARY,
    POINTER_BUTTON_STYLUS_SECONDARY,
    resizeTransform,
    rotationTransform,
    SELECTION_HANDLE_HIT_RADIUS_PX,
    SELECTION_HANDLE_RADIUS_PX,
    SELECTION_PASTE_OFFSET_PX,
    SELECTION_ROTATE_GAP_PX,
    selectionCenter,
    TOOL_PREVIEW_DASH,
    transformedPoints,
    transformSelectionFrame,
    translationTransform,
    type AndroidStylusEraserPayload,
    type EraserMode,
    type InkClipboardStroke,
    type PageBackgroundMode,
    type PageThemeMode,
    type PointerMode,
    type QueuedEraserSample,
    type SelectionFrame,
    type SelectionHandle,
    type SelectionInteraction,
    type StrokeTransform,
    type ToolMode,
    type ToolPreview,
    type TouchGestureState,
    type TouchPointer,
    type WebInkHandleInstance
  } from '$lib/ink/editor-helpers';
  import { pointInPolygon } from '$lib/ink/stroke-geometry';
  import { sanitizePressure } from '$lib/ink/stroke-codec';
  import { transformIsIdentity } from '$lib/ink/stroke-transform';
  import {
    containsPagePoint,
    pageIndexAt,
    defaultLayout,
    forEachPageRect,
    pageRect,
    type InkPoint
  } from '$lib/ink/page';
  import { acquireFullscreen, releaseFullscreen } from '$lib/window/fullscreen';

  interface Props {
    noteId: string;
    ariaLabel: string;
    seedPages?: InkPage[];
    allowPageEditing?: boolean;
    onBack?: () => void;
  }

  let {
    noteId,
    ariaLabel,
    seedPages,
    allowPageEditing = true,
    onBack
  }: Props = $props();
  let pageManagerOpen = $state(false);
  let recognizedTextOpen = $state(false);
  let pageSorterButton = $state<HTMLButtonElement | null>(null);
  let sorterPageId = $state<string | null>(null);
  let documentPages = $state<InkPage[]>([]);
  let backgroundError = $state('');
  let backgroundProgress = $state('');
  const backgroundUpgrade = new AbortController();
  let upgradingBackgrounds = false;
  const backgrounds = createPdfBackgroundCache(
    () => noteId,
    scheduleDraw,
    (error) => {
      backgroundError = toErrorMessage(error);
    }
  );

  const historyCapture = createHistoryCapture({
    noteId: () => noteId,
    label: 'InkWebNoteEditor',
    isTrashed: () => isTrashed,
    isReady: () => doc !== null,
    mode: 'debounce',
    snapshotNowRequiresDirty: true,
    save: () => inkSave.flushOnce()
  });

  let hostEl = $state<HTMLDivElement | null>(null);
  let canvasHostEl = $state<HTMLDivElement | null>(null);
  let canvasEl = $state<HTMLCanvasElement | null>(null);
  // Pen and touch focus the canvas from script after preventDefault() has
  // dropped the compatibility mouse events, so Chromium treats it as
  // keyboard focus and rings the whole page. Only Tab focus shows a ring.
  let canvasKeyboardFocus = $state(false);
  let focusingCanvasFromPointer = false;
  let resizeSnapshotCanvasEl = $state<HTMLCanvasElement | null>(null);
  let toolbarEl = $state<HTMLDivElement | null>(null);
  let boundsFrame: number | null = null;
  let doc = $state<InkDocument | null>(null);
  let releaseUndo: (() => void) | null = null;
  let handle: WebInkHandleInstance | null = null;
  let provider: InkWebCollabProvider | null = null;
  let disposed = false;
  let fullscreenAcquired = false;
  let immersiveInkModeActive = false;
  let restoringHistorySnapshot = false;
  let unregisterHistory: (() => void) | null = null;
  let toolbarSettingsReady = false;
  let savingState = $state<SavingState>('idle');
  let collabConfigured = $state(false);
  let collabOnline = $state(false);
  let collabReady = false;
  let lastSeenPushed = false;
  let unsubSession: (() => void) | null = null;
  let unsubSync: (() => void) | null = null;
  let editorListener: EditorListener | null = null;
  let mobileToolbar = $state(false);
  /** Where a toolbar over the canvas ends, which takes two rows on a phone. */
  let toolbarBottom = 0;
  let zoomMenuOpen = $state(false);
  let toolbarMenuOpen = $state<'style' | 'selection' | 'settings' | null>(null);
  useNavOverlay(
    () => toolbarMenuOpen !== null,
    () => (toolbarMenuOpen = null)
  );
  useNavOverlay(() => pageManagerOpen, closePageManager);
  let styleMenuButton = $state<HTMLButtonElement | null>(null);
  let styleMenuEl = $state<HTMLDivElement | null>(null);
  let selectionMenuButton = $state<HTMLButtonElement | null>(null);
  let selectionMenuEl = $state<HTMLDivElement | null>(null);
  let settingsMenuButton = $state<HTMLButtonElement | null>(null);
  let settingsMenuEl = $state<HTMLDivElement | null>(null);
  let zoomUiVersion = $state(0);

  let tool = $state<ToolMode>('pen');
  let eraserMode = $state<EraserMode>('stroke');
  let colorArgb = $state(DEFAULT_COLOR);
  let colorInputText = $state('#000000');
  // While the OS colour picker streams `input` events (dragging the
  // wheel), recolour the selection on-canvas only — committed once on
  // release. Non-null = a live preview colour for the selected strokes.
  let selectionColorPreview = $state<number | null>(null);
  // Committed colour captured at the first `input` of a drag so a
  // cancelled pick (Escape / dismiss, which skips `change`) can revert.
  let colorDragSnapshot: { argb: number; text: string } | null = null;
  let width = $state(DEFAULT_WIDTH);
  let fingerDrawingAllowed = $state(true);
  let pageThemeMode = $state<PageThemeMode>('light');
  let pageBackground = $state<PageBackgroundMode>('clear');
  // The pattern's RGB only (0xRRGGBB); alpha is applied per pattern kind.
  let pageBackgroundColorRgb = $state(0x334155);
  let pageBackgroundOpacity = $state(1);
  let strokeCount = $state(0);
  // Bumped on every document change so page thumbnails repaint. Counted
  // outside $state so writing it never reads (and subscribes to) it.
  let contentChanges = 0;
  let contentRevision = $state(0);
  let selectedStrokeIds = $state<string[]>([]);
  let selectionClipboard = $state<InkClipboardStroke[]>([]);
  let selectionFrame = $state<SelectionFrame | null>(null);
  let inFlight = $state<InkPoint[]>([]);
  let inFlightSmoothing: StrokeSmoothing = NO_SMOOTHING;
  let inFlightMinSpacing = 1.5;
  let lassoPoints = $state<InkPoint[]>([]);
  let selectionDragOffset = $state({ x: 0, y: 0 });
  let selectionInteraction: SelectionInteraction | null = null;
  let selectionTransformPreview = $state(identityTransform());
  let undoDepth = $state(0);
  let redoDepth = $state(0);
  let eraserHits = new Set<string>();
  // Partial-eraser drag session: every fragment created and every stroke
  // tombstoned, so the whole swipe commits as one undo step (see
  // flushQueuedEraserSamples / finishEraseDrag).
  const sliceAddedIds = new Set<string>();
  const sliceRemovedIds = new Set<string>();
  let androidStylusEraserHits = new Set<string>();
  let androidStylusEraserActive = false;
  let pointerMode: PointerMode | null = null;
  let activePointerId: number | null = null;
  let toolPreview = $state<ToolPreview | null>(null);
  let lastPointer: { x: number; y: number } | null = null;
  const touchPointers = new Map<number, TouchPointer>();
  let touchGesture: TouchGestureState | null = null;
  let drawingStrokeActive = false;
  let queuedEraserSamples: QueuedEraserSample[] = [];
  let eraserFrame: number | null = null;
  let drawFrame: number | null = null;
  let resizeSnapshotVisible = $state(false);
  let hasDrawnFrame = false;
  let canvasShown = false;
  let viewInitialized = false;
  const memory = tabMemory();
  const cssColorCache = new Map<number, string>();
  let layout = defaultLayout();
  /** What the canvas shows of the page list, to tell when it changed. */
  let pagesKey = '';
  // Deliberately not $state: the canvas repaints through scheduleDraw(),
  // and making the viewport reactive would re-run derived state on every
  // pan frame. Mutated in place for the same reason.
  const view = defaultView();
  const canvasResize = createCanvasResizeLifecycle({
    sourceCanvas: () => canvasEl,
    snapshotCanvas: () => resizeSnapshotCanvasEl,
    hasDrawnFrame: () => hasDrawnFrame,
    resizeCanvas,
    pushBounds: scheduleBoundsPush,
    setSnapshotVisible: (visible) => {
      resizeSnapshotVisible = visible;
    }
  });

  const settledLayer = createSettledLayer({ onLost: scheduleDraw });

  const pageDark = $derived(
    pageThemeMode === 'dark' || (pageThemeMode === 'system' && $mode === 'dark')
  );
  // Selection and lasso marks use the theme accent for the page's own mode,
  // not the app's, so they stay readable when the two differ.
  const pageAccent = $derived(
    resolvedPreset(themeCatalog.presets, getSettingValue('appearance.preset'))[
      pageDark ? 'dark' : 'light'
    ]['accent-brand']
  );
  const colorHex = $derived(argbToColorHex(colorArgb));
  const inkZoomLabel = $derived.by(() => {
    void zoomUiVersion;
    return `${Math.round(displayInkZoom(view.scale) * 100)}%`;
  });
  const inkFitActive = $derived.by(() => {
    void zoomUiVersion;
    return Math.abs(view.scale - fitWidthScale(view, layout)) < 0.01;
  });
  const brushLineHeight = $derived(Math.max(2, Math.min(12, width)));
  const brushSizeText = $derived(
    Number.isInteger(width) ? String(width) : width.toFixed(1)
  );
  const selectedStrokeSet = $derived(new Set(selectedStrokeIds));
  const hasSelection = $derived(selectedStrokeIds.length > 0);
  const hasSelectionClipboard = $derived(selectionClipboard.length > 0);
  const selectionMoveActive = $derived(
    Math.abs(selectionDragOffset.x) > 0.001 ||
      Math.abs(selectionDragOffset.y) > 0.001 ||
      !transformIsIdentity(selectionTransformPreview)
  );
  const clearButtonLabel = $derived(tUi('ink.toolbar.clear'));

  const isTrashed = $derived.by(() => {
    if (!tree.ready) return false;
    return !tree.isLive(noteId);
  });

  $effect(() => {
    setNoteStatus(noteId, {
      collabConfigured,
      collabOnline,
      savingState,
      isTrashed,
      // View-only share scope isn't enforced in the ink editor yet.
      readOnly: false
    });
  });

  $effect(() => {
    const pushed = tree.notesById[noteId]?.pushed ?? false;
    if (!collabReady) return;
    if (pushed === lastSeenPushed) return;
    lastSeenPushed = pushed;
    void setupCollabProvider();
  });

  $effect(() => {
    tool = normalizeInkTool(getSettingValue(INK_TOOL_SETTING));
    eraserMode = normalizeInkEraserMode(
      getSettingValue(INK_ERASER_MODE_SETTING)
    );
    colorArgb = colorHexToArgb(getSettingValue(INK_COLOR_SETTING));
    width = normalizeInkWidth(getSettingValue(INK_WIDTH_SETTING));
    fingerDrawingAllowed = hasSettingValue(INK_FINGER_SETTING)
      ? Boolean(getSettingValue(INK_FINGER_SETTING))
      : true;
    pageThemeMode = normalizeInkPageTheme(
      getSettingValue(INK_PAGE_THEME_SETTING)
    );
    pageBackground = normalizeInkPageBackground(
      getSettingValue(INK_PAGE_BACKGROUND_SETTING)
    );
    pageBackgroundColorRgb =
      colorHexToArgb(getSettingValue(INK_PAGE_BACKGROUND_COLOR_SETTING)) &
      0x00ffffff;
    pageBackgroundOpacity = normalizeInkPageBackgroundOpacity(
      getSettingValue(INK_PAGE_BACKGROUND_OPACITY_SETTING)
    );
  });

  $effect(() => {
    colorInputText = colorHex;
  });

  $effect(() => {
    strokeCount;
    inFlight;
    tool;
    colorArgb;
    width;
    // Read the resolved value (not just the mode) so a live app-theme
    // flip repaints the page while "follow app theme" is selected.
    pageDark;
    pageBackground;
    pageBackgroundColorRgb;
    pageBackgroundOpacity;
    selectionColorPreview;
    scheduleDraw();
  });

  // The page theme and the page list change the overlay's colour too.
  $effect(() => {
    void pageDark;
    void documentPages;
    untrack(updateLiveInkOverlayStyle);
  });

  function updateLiveInkOverlayStyle() {
    if (!isAndroid()) return;
    if (tool !== 'pen') {
      void drawingCancelLiveInk();
    }
    // The overlay cannot tell pages apart, so it takes the colour of the
    // page in the middle of the view.
    const centre = screenToPage(view.width / 2, view.height / 2);
    const centrePage = pageIndexAt(layout, centre.x, centre.y);
    const style = liveInkStyle({
      colorArgb,
      width,
      scale: view.scale,
      devicePixelRatio: window.devicePixelRatio || 1,
      pageDark,
      onBackgroundPage:
        centrePage !== null && !!documentPages[centrePage]?.background
    });
    const liveColorArgb = tool === 'pen' ? style.colorArgb : 0x00000000;
    const liveFingerDrawingAllowed =
      pointerMode === 'touchGesture' ? false : fingerDrawingAllowed;
    void drawingSetLiveInkStyle(
      liveColorArgb,
      style.minWidthPx,
      style.maxWidthPx
    );
    void drawingSetLiveInkFingerDrawing(liveFingerDrawingAllowed);
  }

  /**
   * Collect the bounds of any UI element that should be excluded from
   * live-ink rendering — the toolbar at minimum. Returned as a flat
   * float list of [x0, y0, x1, y1] quads in webview-local surface
   * pixels, the format Kotlin's `setControlBoundsFromNative` expects.
   */
  function collectControlBounds(): number[] {
    const dpr = window.devicePixelRatio || 1;
    return [toolbarEl, pageSorterButton].flatMap((element) => {
      if (!element) return [];
      const rect = element.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return [];
      return [
        rect.left * dpr,
        rect.top * dpr,
        rect.right * dpr,
        rect.bottom * dpr
      ];
    });
  }

  /**
   * Collect the visible page rects in webview-local surface pixels so
   * the Android overlay can refuse to paint outside the document area
   * — same allow-region the JS canvas enforces with `containsPagePoint`.
   * Returns an empty list when the layout isn't ready yet or the note
   * is trashed; Kotlin treats empty as "block all painting".
   */
  function collectDocumentBounds(): number[] {
    if (!canvasEl || isTrashed || pageManagerOpen) return [];
    const canvasRect = canvasEl.getBoundingClientRect();
    if (canvasRect.width <= 0 || canvasRect.height <= 0) return [];
    const dpr = window.devicePixelRatio || 1;
    const bounds: number[] = [];
    forEachPageRect(layout, (rect) => {
      const [x0p, y0p, x1p, y1p] = rect;
      const tl = pageToScreen({ x: x0p, y: y0p });
      const br = pageToScreen({ x: x1p, y: y1p });
      // Clip to the visible canvas area; off-canvas portions are
      // already invisible and would just waste Kotlin's rect test.
      const left = Math.max(tl.x, 0);
      const top = Math.max(tl.y, 0);
      const right = Math.min(br.x, view.width);
      const bottom = Math.min(br.y, view.height);
      if (right <= left || bottom <= top) return;
      bounds.push(
        (canvasRect.left + left) * dpr,
        (canvasRect.top + top) * dpr,
        (canvasRect.left + right) * dpr,
        (canvasRect.top + bottom) * dpr
      );
    });
    return bounds;
  }

  /**
   * Push the current UI control + document bounds to the Android live
   * overlay. Coalesced via requestAnimationFrame so a burst of
   * scheduleDraw / ResizeObserver / visualViewport events only produces
   * one IPC pair per frame.
   */
  function scheduleBoundsPush() {
    if (!isAndroid() || disposed) return;
    if (boundsFrame !== null) return;
    boundsFrame = requestAnimationFrame(() => {
      boundsFrame = null;
      void drawingSetDocumentBounds(collectDocumentBounds()).catch((err) => {
        console.warn('[ink-canvas] failed to push document bounds', err);
      });
      void drawingSetControlBounds(collectControlBounds()).catch((err) => {
        console.warn('[ink-canvas] failed to push control bounds', err);
      });
    });
  }

  function currentToolbarSettings(): DrawingToolbarSettings {
    return {
      tool,
      colorArgb,
      width,
      fingerDrawingAllowed,
      pageThemeMode,
      pageBackground
    };
  }

  async function saveToolbarSettings(
    payload: DrawingToolbarSettingsPayload
  ): Promise<void> {
    await Promise.all([
      setSettingValue(INK_TOOL_SETTING, normalizeInkTool(payload.tool)),
      setSettingValue(INK_COLOR_SETTING, argbToColorHex(payload.colorArgb)),
      setSettingValue(INK_WIDTH_SETTING, normalizeInkWidth(payload.width)),
      setSettingValue(INK_FINGER_SETTING, payload.fingerDrawingAllowed),
      setSettingValue(
        INK_PAGE_THEME_SETTING,
        normalizeInkPageTheme(payload.pageThemeMode)
      ),
      setSettingValue(
        INK_PAGE_BACKGROUND_SETTING,
        normalizeInkPageBackground(payload.pageBackground)
      )
    ]);
  }

  function emitToolbarSettings() {
    if (!toolbarSettingsReady) return;
    void saveToolbarSettings({
      tool,
      colorArgb,
      width,
      fingerDrawingAllowed,
      pageThemeMode,
      pageBackground
    }).catch((err) => {
      console.warn('[ink-canvas-toolbar] failed to save settings', err);
    });
  }

  const inkSave = createInkSaveController({
    noteId: () => noteId,
    checkpoint: () => {
      if (doc && !isTrashed) checkpointBrowserDocument(noteId, doc.doc);
    },
    captureAcknowledgement: () => captureBrowserAcknowledgement(noteId),
    canSave: () => !isTrashed,
    encode: () => doc?.encode() ?? null,
    persist: async (noteId, state, recoveryToken) => {
      await drawingSaveInkState(noteId, state, recoveryToken);
      if (allowPageEditing && !upgradingBackgrounds)
        void indexInkNote(noteId).catch((error) =>
          console.warn('[ink] indexing failed', error)
        );
    },
    onStatus: (status) => {
      savingState = status;
    }
  });
  $effect(() => inkSave.subscribeSuspend());
  const queueSaveUpdates = inkSave.queue;
  export async function flush(): Promise<void> {
    await inkSave.flush();
  }

  function currentInkSnapshot(): string {
    return serializeYjsSnapshot(
      allowPageEditing ? 'ink' : 'pdf',
      doc?.encode() ?? new Uint8Array()
    );
  }

  function restoreInkSnapshot(body: string): void {
    if (isTrashed) throw new Error(tUi('history.restoreReadOnly'));
    const kind = allowPageEditing ? 'ink' : 'pdf';
    const parsed = parseHistorySnapshot(body, kind);
    if (parsed.noteKind !== kind || !doc) return;

    const snapshotDoc = InkDocument.fromBytes(parsed.bytes);
    const { update } = doc.restoreSnapshot(snapshotDoc);
    const updates = update ? [update] : [];
    snapshotDoc.doc.destroy();

    // A restore is reversed through history (the Undo affordance), not the
    // per-stroke undo stack — so drop the ops the clear/add just recorded.
    doc.resetUndoHistory();

    restoringHistorySnapshot = true;
    try {
      applyDocumentMutations(updates);
    } finally {
      restoringHistorySnapshot = false;
    }
  }

  function applyDocumentMutation(update: Uint8Array | null) {
    applyDocumentMutations(update ? [update] : []);
  }

  function applyDocumentMutations(updates: Uint8Array[]) {
    refreshFromDoc();
    if (updates.length > 0) {
      if (!restoringHistorySnapshot) historyCapture.schedule();
      queueSaveUpdates(updates);
    }
    for (const update of updates) {
      provider?.sendLocalUpdate(update);
    }
  }

  function refreshFromDoc() {
    if (!doc) return;
    strokeCount = doc.visibleStrokeCount();
    contentRevision = ++contentChanges;
    pruneSelection();
    syncHistoryState();
    const places = () =>
      hasSelection
        ? documentPages.map(({ id }, i) => `${id} ${pageRect(layout, i)}`)
        : [];
    const before = places();
    layout = doc.layout();
    const pages = doc.pages();
    documentPages = pages;
    const now = places();
    if (now.some((place, i) => place !== (before[i] ?? place))) {
      // The frame and a drag of it were measured on the pages as they were.
      const bounds = selectionBounds();
      selectionFrame = bounds ? frameFromBounds(bounds) : null;
      cancelSelectionMove();
    }
    pagesKey = JSON.stringify(
      pages.map(({ width, height, background }) => [
        width,
        height,
        background?.kind,
        background?.assetId,
        background?.pageIndex,
        background?.thumbnailAssetId
      ])
    );
    clampView();
    scheduleDraw();
  }

  function pruneSelection() {
    if (!doc || selectedStrokeIds.length === 0) return;
    const visible = new Set(doc.strokeIds(false).map((entry) => entry.id));
    const next = selectedStrokeIds.filter((id) => visible.has(id));
    if (next.length !== selectedStrokeIds.length) {
      selectedStrokeIds = next;
      selectionFrame = null;
      if (next.length > 0) {
        const bounds = selectionBounds();
        selectionFrame = bounds ? frameFromBounds(bounds) : null;
      }
    }
  }

  function syncHistoryState() {
    undoDepth = doc?.undo.length ?? 0;
    redoDepth = doc?.redo.length ?? 0;
  }

  const collabSession = createCollabSession({
    getContext: () => {
      const url = getRoomSocketUrl(
        (getSettingValue('account.serverUrl') as string | undefined) ?? ''
      );
      if (!url || !handle) return null;
      return { noteId, url, value: { handle, noteId } };
    },
    create: (context, connection) =>
      new InkWebCollabProvider({ ...connection, ...context }),
    onProvider: (next) => {
      provider = next;
    },
    onConfigured: (configured) => {
      collabConfigured = configured;
    },
    onStatusChange: (online) => {
      collabOnline = online;
    }
  });
  const setupCollabProvider = collabSession.setup;

  function measureToolbar() {
    toolbarBottom =
      mobileToolbar && toolbarEl
        ? toolbarEl.offsetTop + toolbarEl.offsetHeight
        : 0;
  }

  function resizeCanvas() {
    if (!canvasHostEl || !canvasEl) return;
    const rect = canvasHostEl.getBoundingClientRect();
    const usableSize = rect.width > 2 && rect.height > 2;
    // Hidden dock panels must not clear the canvas or replace its viewport.
    canvasShown = usableSize;
    if (!usableSize) {
      settledLayer.release();
      return;
    }
    measureToolbar();
    // Also runs when the window comes back, and a browser may have dropped
    // canvas contents while it was away.
    settledLayer.invalidate();
    const dpr = window.devicePixelRatio || 1;
    const widthPx = Math.max(1, Math.floor(rect.width * dpr));
    const heightPx = Math.max(1, Math.floor(rect.height * dpr));
    const backingStoreChanged =
      canvasEl.width !== widthPx || canvasEl.height !== heightPx;
    if (backingStoreChanged) {
      canvasResize.captureSnapshot();
      if (canvasEl.width !== widthPx) canvasEl.width = widthPx;
      if (canvasEl.height !== heightPx) canvasEl.height = heightPx;
    }
    if (!viewInitialized) {
      view.width = rect.width;
      view.height = rect.height;
      fitWidth();
      viewInitialized = true;
    } else {
      Object.assign(
        view,
        resizeView(view, { width: rect.width, height: rect.height }, layout, {
          toolbarBottom
        })
      );
    }
    if (backingStoreChanged) {
      if (drawFrame !== null) {
        cancelAnimationFrame(drawFrame);
        drawFrame = null;
      }
      draw();
      scheduleBoundsPush();
    } else {
      scheduleDraw();
    }
    updateLiveInkOverlayStyle();
    zoomUiVersion += 1;
  }

  // Default view: fill the column width with the A4 page, exactly like
  // the PDF viewer's fit-width. The page overflows vertically and is
  // scrolled/panned; zooming out below this reaches the whole-page floor
  // (minScale). Mirrors PdfNoteViewer's fit-width zoom + PAGE_FIT_MARGIN
  // gutters so both renderers frame an A4 sheet identically.
  // Viewport maths lives in ink/view-transform.ts; these bind the pure
  // helpers to this editor's live view + layout.
  function screenToPage(x: number, y: number): InkPoint {
    return viewScreenToPage(view, x, y);
  }

  function pageToScreen(p: { x: number; y: number }): { x: number; y: number } {
    return viewPageToScreen(view, p);
  }

  function clampView() {
    Object.assign(view, viewClamp(view, layout, { toolbarBottom }));
  }

  function fitWidth() {
    Object.assign(view, fitWidthView(view, layout, { toolbarBottom }));
  }

  function canvasBackdropColor(): string {
    const color = hostEl ? getComputedStyle(hostEl).backgroundColor : '';
    if (color && color !== 'transparent' && color !== 'rgba(0, 0, 0, 0)') {
      return color;
    }
    return pageDark ? '#020617' : '#ffffff';
  }

  function scheduleDraw() {
    if (drawFrame === null) {
      drawFrame = requestAnimationFrame(() => {
        drawFrame = null;
        draw();
      });
    }
    // Pan / zoom / page-count changes go through scheduleDraw, so
    // piggy-back the bounds push here. The bounds push has its own rAF
    // guard, so the over-eager calls from strokeCount / tool / colour
    // change effects coalesce to at most one IPC pair per frame.
    scheduleBoundsPush();
  }

  function draw() {
    if (!canvasEl) return;
    const ctx = canvasEl.getContext('2d');
    if (!ctx) return;
    const dpr = window.devicePixelRatio || 1;
    const frame: SettledFrame = {
      width: canvasEl.width,
      height: canvasEl.height,
      // The painter widens thin strokes to 1 CSS pixel, and anti-aliasing
      // reaches into the next device pixel.
      spill: (1 + 1 / dpr) / view.scale,
      ...settledInputs(dpr),
      strokes: settledStrokes,
      paintScene: (target) => paintScene(target, dpr),
      paintStroke: (target, stroke) =>
        drawStroke(target, stroke.points, stroke.color, stroke.width)
    };
    const settled = canvasShown ? settledLayer.update(frame) : null;
    if (settled) {
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.clearRect(0, 0, canvasEl.width, canvasEl.height);
      ctx.drawImage(settled, 0, 0);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      // Strokes leave round line ends on, which the dashed overlays below show.
      if (settled.getContext('2d')?.lineCap === 'round') {
        ctx.lineCap = 'round';
        ctx.lineJoin = 'round';
      }
    } else {
      frame.paintScene(ctx);
      for (const stroke of frame.strokes()) frame.paintStroke(ctx, stroke);
    }
    if (selectionMoveActive) drawMovingStrokes(ctx);
    // Smoothed exactly as endStroke will store it, so committing the
    // stroke does not move it.
    drawStroke(
      ctx,
      smoothStroke(inFlight, inFlightSmoothing),
      strokeCssColor(colorArgb, inFlight),
      width
    );
    drawSelectionOverlay(ctx);
    drawLassoOverlay(ctx);
    drawToolPreview(ctx);
    hasDrawnFrame = true;
    canvasResize.scheduleSnapshotHide();
  }

  /** What paintScene and settledStrokes read, for the layer to compare. */
  function settledInputs(dpr: number) {
    return {
      scene: [
        dpr,
        view.width,
        view.height,
        view.scale,
        view.panX,
        view.panY,
        canvasBackdropColor(),
        pagesKey,
        backgrounds.revision(),
        pageDark,
        pageBackground,
        pageBackgroundColorRgb,
        pageBackgroundOpacity
      ],
      content: [
        contentChanges,
        selectionMoveActive,
        selectionColorPreview,
        selectionMoveActive || selectionColorPreview !== null
          ? selectedStrokeSet
          : null
      ]
    };
  }

  function paintScene(ctx: CanvasRenderingContext2D, dpr: number) {
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, view.width, view.height);
    ctx.fillStyle = canvasBackdropColor();
    ctx.fillRect(0, 0, view.width, view.height);
    drawPages(ctx, visiblePageBounds());
  }

  /** The finished strokes in view, without those a selection drag moves. */
  function settledStrokes(): SettledStroke[] {
    if (!doc) return [];
    return doc
      .visibleStrokesInBounds(visiblePageBounds(), 2)
      .filter(
        (stroke) => !(selectionMoveActive && selectedStrokeSet.has(stroke.id))
      )
      .map((stroke) => ({
        points: stroke.points,
        bounds: stroke.bounds,
        color: strokeCssColor(
          selectionColorPreview !== null && selectedStrokeSet.has(stroke.id)
            ? selectionColorPreview
            : stroke.color,
          stroke.points
        ),
        width: stroke.width
      }));
  }

  function drawMovingStrokes(ctx: CanvasRenderingContext2D) {
    const transform = currentSelectionTransform();
    for (const stroke of doc?.visibleStrokesInBounds(visiblePageBounds(), 2) ??
      []) {
      if (!selectedStrokeSet.has(stroke.id)) continue;
      const points = transformedPoints(stroke.points, transform);
      drawStroke(
        ctx,
        points,
        strokeCssColor(selectionColorPreview ?? stroke.color, points),
        stroke.width * transform.widthScale
      );
    }
  }

  /** The scene the canvas painters (ink/canvas-painter.ts) draw into. */
  function inkScene(): InkScene {
    return {
      view,
      layout,
      pageDark,
      pageBackground,
      pageBackgroundColorRgb,
      pageBackgroundOpacity,
      displayCssColor
    };
  }

  function visiblePageBounds(): StrokeBounds {
    return paintVisiblePageBounds(view);
  }

  function drawPages(ctx: CanvasRenderingContext2D, visible: StrokeBounds) {
    backgrounds.beginFrame();
    paintPages(ctx, visible, inkScene());
    for (let i = 0; i < documentPages.length; i++) {
      const page = documentPages[i];
      if (!page.background) continue;
      const rect = pageRect(layout, i);
      if (!rect || rect[3] < visible.minY || rect[1] > visible.maxY) continue;
      const top = pageToScreen({ x: rect[0], y: rect[1] });
      const image = backgrounds.get(
        page,
        view.scale * (window.devicePixelRatio || 1)
      );
      // PDF page colors stay faithful to the source, independently of ink paper theme.
      ctx.fillStyle = '#ffffff';
      ctx.fillRect(
        top.x,
        top.y,
        page.width * view.scale,
        page.height * view.scale
      );
      if (image)
        ctx.drawImage(
          image,
          top.x,
          top.y,
          page.width * view.scale,
          page.height * view.scale
        );
    }
    backgrounds.endFrame();
  }

  function strokeCssColor(argb: number, points: InkPoint[]): string {
    const point = points[0];
    const index = point ? pageIndexAt(layout, point.x, point.y) : null;
    return index !== null && documentPages[index]?.background
      ? cssColor(argb)
      : displayCssColor(argb);
  }

  function drawStroke(
    ctx: CanvasRenderingContext2D,
    points: InkPoint[],
    color: string,
    baseWidth: number
  ) {
    paintStroke(ctx, points, color, baseWidth, view);
  }

  function drawToolPreview(ctx: CanvasRenderingContext2D) {
    if (
      !toolPreview ||
      pointerMode === 'pan' ||
      pointerMode === 'touchGesture'
    ) {
      return;
    }
    const onPage = containsPagePoint(
      layout,
      toolPreview.point.x,
      toolPreview.point.y
    );
    if (!toolPreview.erasing && !toolPreview.lassoing && !onPage) {
      return;
    }
    const center = pageToScreen(toolPreview.point);
    ctx.save();
    ctx.lineWidth = 1;
    if (toolPreview.erasing) {
      const radius = Math.max(4, eraserRadiusForWidth(width) * view.scale);
      ctx.setLineDash(TOOL_PREVIEW_DASH);
      ctx.beginPath();
      ctx.arc(center.x, center.y, radius, 0, Math.PI * 2);
      ctx.fillStyle = onPage
        ? pageDark
          ? 'rgba(248, 250, 252, 0.08)'
          : 'rgba(15, 23, 42, 0.06)'
        : 'rgba(248, 250, 252, 0.08)';
      ctx.fill();
      ctx.lineWidth = 3;
      ctx.strokeStyle = 'rgba(248, 250, 252, 0.78)';
      ctx.stroke();
      ctx.lineWidth = 1;
      ctx.strokeStyle = 'rgba(15, 23, 42, 0.78)';
      ctx.stroke();
    } else if (toolPreview.lassoing && lassoPoints.length === 0) {
      const radiusX = 15;
      const radiusY = 11;
      ctx.setLineDash(TOOL_PREVIEW_DASH);
      ctx.lineWidth = 1.5;
      ctx.strokeStyle = themeColorCss(pageAccent, 0.85);
      ctx.fillStyle = themeColorCss(pageAccent, 0.08);
      ctx.beginPath();
      ctx.ellipse(center.x, center.y, radiusX, radiusY, -0.24, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
    } else if (shouldDrawPenToolPreview()) {
      const radius = Math.max(2, (width * view.scale) / 2);
      const previewColor = displayColor(colorArgb, pageDark);
      ctx.strokeStyle = cssColor(previewColor, cssColorCache);
      ctx.fillStyle = cssColor(
        (0x33000000 | (previewColor & 0x00ffffff)) >>> 0,
        cssColorCache
      );
      ctx.beginPath();
      ctx.arc(center.x, center.y, radius, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
    }
    ctx.restore();
  }

  function shouldDrawPenToolPreview(): boolean {
    if (toolPreview?.pointerType !== 'pen') return false;
    return !(isAndroid() && pointerMode === 'draw');
  }

  function currentSelectionTransform(): StrokeTransform {
    if (!transformIsIdentity(selectionTransformPreview)) {
      return selectionTransformPreview;
    }
    return translationTransform(selectionDragOffset.x, selectionDragOffset.y);
  }

  function selectionBounds(): StrokeBounds | null {
    if (!doc || selectedStrokeIds.length === 0) return null;
    const selected = selectedStrokeSet;
    let out: StrokeBounds | null = null;
    for (const stroke of doc.visibleStrokes()) {
      if (!selected.has(stroke.id) || !stroke.bounds) continue;
      out = out
        ? {
            minX: Math.min(out.minX, stroke.bounds.minX),
            minY: Math.min(out.minY, stroke.bounds.minY),
            maxX: Math.max(out.maxX, stroke.bounds.maxX),
            maxY: Math.max(out.maxY, stroke.bounds.maxY)
          }
        : { ...stroke.bounds };
    }
    return out;
  }

  function baseSelectionFrame(): SelectionFrame | null {
    if (selectionFrame) return selectionFrame;
    const bounds = selectionBounds();
    return bounds ? frameFromBounds(bounds) : null;
  }

  function currentSelectionFrame(): SelectionFrame | null {
    const frame = baseSelectionFrame();
    if (!frame) return null;
    return transformSelectionFrame(frame, currentSelectionTransform());
  }

  function selectionContainsPoint(point: { x: number; y: number }): boolean {
    const corners = currentSelectionFrame();
    if (!corners) return false;
    return pointInPolygon(point, [
      corners.nw,
      corners.ne,
      corners.se,
      corners.sw
    ]);
  }

  function selectionScreenGeometry(): {
    corners: Record<
      Exclude<SelectionHandle, 'rotate'>,
      { x: number; y: number }
    >;
    rotate: { x: number; y: number };
  } | null {
    const corners = currentSelectionFrame();
    if (!corners) return null;
    const screenCorners = {
      nw: pageToScreen(corners.nw),
      ne: pageToScreen(corners.ne),
      se: pageToScreen(corners.se),
      sw: pageToScreen(corners.sw)
    };
    const topMid = {
      x: (screenCorners.nw.x + screenCorners.ne.x) * 0.5,
      y: (screenCorners.nw.y + screenCorners.ne.y) * 0.5
    };
    const center = pageToScreen(selectionCenter(corners));
    const normal = {
      x: topMid.x - center.x,
      y: topMid.y - center.y
    };
    const len = Math.max(1, Math.hypot(normal.x, normal.y));
    return {
      corners: screenCorners,
      rotate: {
        x: topMid.x + (normal.x / len) * SELECTION_ROTATE_GAP_PX,
        y: topMid.y + (normal.y / len) * SELECTION_ROTATE_GAP_PX
      }
    };
  }

  function selectionHandleAtCanvasPoint(point: {
    x: number;
    y: number;
  }): SelectionHandle | null {
    const geometry = selectionScreenGeometry();
    if (!geometry) return null;
    const handles: Array<[SelectionHandle, { x: number; y: number }]> = [
      ['rotate', geometry.rotate],
      ['nw', geometry.corners.nw],
      ['ne', geometry.corners.ne],
      ['se', geometry.corners.se],
      ['sw', geometry.corners.sw]
    ];
    for (const [handle, handlePoint] of handles) {
      if (
        Math.hypot(point.x - handlePoint.x, point.y - handlePoint.y) <=
        SELECTION_HANDLE_HIT_RADIUS_PX
      ) {
        return handle;
      }
    }
    return null;
  }

  function drawSelectionOverlay(ctx: CanvasRenderingContext2D) {
    const geometry = selectionScreenGeometry();
    if (!geometry) return;
    const { corners, rotate } = geometry;
    const topMid = {
      x: (corners.nw.x + corners.ne.x) * 0.5,
      y: (corners.nw.y + corners.ne.y) * 0.5
    };
    const accent = themeColorCss(pageAccent);
    ctx.save();
    ctx.strokeStyle = accent;
    ctx.fillStyle = themeColorCss(pageAccent, 0.08);
    ctx.lineWidth = 1.5;
    ctx.setLineDash([6, 4]);
    ctx.beginPath();
    ctx.moveTo(corners.nw.x, corners.nw.y);
    ctx.lineTo(corners.ne.x, corners.ne.y);
    ctx.lineTo(corners.se.x, corners.se.y);
    ctx.lineTo(corners.sw.x, corners.sw.y);
    ctx.closePath();
    ctx.fill();
    ctx.stroke();
    ctx.setLineDash([]);
    ctx.beginPath();
    ctx.moveTo(topMid.x, topMid.y);
    ctx.lineTo(rotate.x, rotate.y);
    ctx.stroke();
    for (const point of [
      corners.nw,
      corners.ne,
      corners.se,
      corners.sw,
      rotate
    ]) {
      ctx.fillStyle = '#ffffff';
      ctx.strokeStyle = accent;
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.arc(point.x, point.y, SELECTION_HANDLE_RADIUS_PX, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
    }
    ctx.restore();
  }

  function drawLassoOverlay(ctx: CanvasRenderingContext2D) {
    if (lassoPoints.length < 2) return;
    ctx.save();
    ctx.strokeStyle = themeColorCss(pageAccent);
    ctx.fillStyle = themeColorCss(pageAccent, 0.06);
    ctx.lineWidth = 1.5;
    ctx.setLineDash([5, 4]);
    ctx.beginPath();
    const start = pageToScreen(lassoPoints[0]);
    ctx.moveTo(start.x, start.y);
    for (const point of lassoPoints.slice(1)) {
      const screen = pageToScreen(point);
      ctx.lineTo(screen.x, screen.y);
    }
    if (lassoPoints.length > 2) {
      ctx.closePath();
      ctx.fill();
    }
    ctx.stroke();
    ctx.restore();
  }

  function pointerSamples(event: PointerEvent): PointerEvent[] {
    const samples = event.getCoalescedEvents?.() ?? [];
    return samples.length > 0 ? samples : [event];
  }

  function canvasPoint(
    clientX: number,
    clientY: number
  ): { x: number; y: number } {
    const rect = canvasEl?.getBoundingClientRect();
    return {
      x: clientX - (rect?.left ?? 0),
      y: clientY - (rect?.top ?? 0)
    };
  }

  function touchPointer(event: PointerEvent): TouchPointer {
    const point = canvasPoint(event.clientX, event.clientY);
    return {
      clientX: event.clientX,
      clientY: event.clientY,
      x: point.x,
      y: point.y
    };
  }

  function clientPoint(
    clientX: number,
    clientY: number,
    pressure: number
  ): InkPoint {
    const point = canvasPoint(clientX, clientY);
    const p = screenToPage(point.x, point.y);
    p.pressure = sanitizePressure(pressure);
    return p;
  }

  function eventPoint(event: PointerEvent): InkPoint {
    return clientPoint(event.clientX, event.clientY, event.pressure);
  }

  function updateToolPreview(event: PointerEvent) {
    if (event.pointerType === 'touch' || !canvasEl) return;
    const point = eventPoint(event);
    const erasing = tool === 'eraser' || isStylusButtonErasing(event);
    const lassoing = tool === 'lasso';
    const penHover = tool === 'pen' && event.pointerType === 'pen';
    const onPage = containsPagePoint(layout, point.x, point.y);
    if (
      (!erasing && !lassoing && !penHover) ||
      (!erasing && !lassoing && !onPage)
    ) {
      clearToolPreview();
      return;
    }
    toolPreview = { point, erasing, lassoing, pointerType: event.pointerType };
    scheduleDraw();
  }

  function clearToolPreview() {
    if (!toolPreview) return;
    toolPreview = null;
    scheduleDraw();
  }

  function isStylusButtonErasing(event: PointerEvent): boolean {
    if (event.pointerType !== 'pen') return false;
    const eraserButtons =
      POINTER_BUTTON_SECONDARY |
      POINTER_BUTTON_STYLUS_PRIMARY |
      POINTER_BUTTON_STYLUS_SECONDARY;
    return (
      event.button === 2 ||
      event.button === 5 ||
      (event.buttons & eraserButtons) !== 0
    );
  }

  function currentTouchGesture(): TouchGestureState | null {
    const pointers = [...touchPointers.values()];
    if (pointers.length < 2) return null;
    const a = pointers[0];
    const b = pointers[1];
    return {
      centerX: (a.x + b.x) * 0.5,
      centerY: (a.y + b.y) * 0.5,
      distance: Math.hypot(a.x - b.x, a.y - b.y)
    };
  }

  function dropPointerWork() {
    if (pointerMode === 'draw') {
      cancelActiveStroke();
      inFlight = [];
    } else if (pointerMode === 'erase' && doc) {
      finishEraseDrag(eraserHits);
    } else if (pointerMode === 'lasso') {
      lassoPoints = [];
      selectedStrokeIds = [];
      selectionFrame = null;
    } else if (pointerMode === 'moveSelection') {
      cancelSelectionMove();
    }
  }

  function beginTouchGesture() {
    dropPointerWork();
    pointerMode = 'touchGesture';
    activePointerId = null;
    lastPointer = null;
    touchGesture = currentTouchGesture();
    if (isAndroid()) {
      void drawingCancelLiveInk();
      void drawingSetLiveInkFingerDrawing(false);
    }
    takeInHeldChanges();
  }

  function updateTouchGesture() {
    const next = currentTouchGesture();
    if (!next) return;
    if (!touchGesture || touchGesture.distance <= 0 || next.distance <= 0) {
      touchGesture = next;
      return;
    }
    const factor = next.distance / touchGesture.distance;
    Object.assign(
      view,
      zoomAroundPoint(
        view,
        layout,
        next.centerX,
        next.centerY,
        view.scale * factor
      )
    );
    touchGesture = next;
    clampView();
    scheduleDraw();
    updateLiveInkOverlayStyle();
  }

  function continueAfterTouchGesture() {
    touchGesture = null;
    if (touchPointers.size >= 2) {
      touchGesture = currentTouchGesture();
      return;
    }
    if (touchPointers.size === 1) {
      const entry = touchPointers.entries().next().value;
      if (!entry) {
        resetPointer();
        updateLiveInkOverlayStyle();
        return;
      }
      const [id, pointer] = entry;
      pointerMode = 'pan';
      activePointerId = id;
      lastPointer = { x: pointer.clientX, y: pointer.clientY };
      updateLiveInkOverlayStyle();
      return;
    }
    resetPointer();
    updateLiveInkOverlayStyle();
  }

  function focusCanvasFromPointer(canvas: HTMLCanvasElement) {
    canvasKeyboardFocus = false;
    focusingCanvasFromPointer = true;
    try {
      canvas.focus({ preventScroll: true });
    } finally {
      focusingCanvasFromPointer = false;
    }
  }

  /** A pen or mouse is down on the canvas. */
  function penHasCanvas() {
    return activePointerId !== null && !touchPointers.has(activePointerId);
  }

  function handleTouchPointerDown(event: PointerEvent) {
    if (!doc || !canvasEl) return;
    event.preventDefault();
    // A touch now is the palm, and stays ignored until it lifts.
    if (penHasCanvas()) return;
    focusCanvasFromPointer(canvasEl);
    canvasEl.setPointerCapture(event.pointerId);
    touchPointers.set(event.pointerId, touchPointer(event));
    if (touchPointers.size >= 2) {
      beginTouchGesture();
      return;
    }
    activePointerId = event.pointerId;
    if (!fingerDrawingAllowed) {
      pointerMode = 'pan';
      lastPointer = { x: event.clientX, y: event.clientY };
      return;
    }
    beginToolPointer(event);
  }

  function handleTouchPointerMove(event: PointerEvent) {
    if (!touchPointers.has(event.pointerId)) return;
    event.preventDefault();
    touchPointers.set(event.pointerId, touchPointer(event));
    if (pointerMode === 'touchGesture' || touchPointers.size >= 2) {
      if (pointerMode !== 'touchGesture') {
        beginTouchGesture();
      }
      updateTouchGesture();
      return;
    }
    handleActivePointerMove(event);
  }

  function handleTouchPointerEnd(event: PointerEvent, cancelled = false) {
    const hadPointer = touchPointers.delete(event.pointerId);
    if (!hadPointer) return;
    event.preventDefault();
    if (pointerMode === 'touchGesture') {
      continueAfterTouchGesture();
      return;
    }
    handleActivePointerEnd(event, cancelled);
  }

  function handlePointerEnter(event: PointerEvent) {
    updateToolPreview(event);
  }

  function handlePointerLeave(event: PointerEvent) {
    if (activePointerId === null || activePointerId === event.pointerId) {
      clearToolPreview();
    }
  }

  function handlePointerDown(event: PointerEvent) {
    if (!doc || !canvasEl) return;
    if (event.pointerType === 'touch') {
      handleTouchPointerDown(event);
      return;
    }
    event.preventDefault();
    if (touchPointers.size > 0) {
      // The palm came down before the pen. Drop what it began.
      dropPointerWork();
      touchPointers.clear();
      resetPointer();
      updateLiveInkOverlayStyle();
    }
    focusCanvasFromPointer(canvasEl);
    canvasEl.setPointerCapture(event.pointerId);
    activePointerId = event.pointerId;
    if (event.button === 1 || event.buttons === 4) {
      pointerMode = 'pan';
      lastPointer = { x: event.clientX, y: event.clientY };
      return;
    }
    beginToolPointer(event);
  }

  // Starts the active tool for a pointer that is not panning. Touch and
  // mouse/pen share this; eraser-button detection is a no-op for touch.
  function beginToolPointer(event: PointerEvent) {
    if (isTrashed) return;
    const handle = selectionHandleAtCanvasPoint(
      canvasPoint(event.clientX, event.clientY)
    );
    if (tool === 'lasso' && hasSelection && handle) {
      beginSelectionTransform(handle, event);
      return;
    }
    if (
      tool === 'lasso' &&
      hasSelection &&
      selectionContainsPoint(eventPoint(event))
    ) {
      beginSelectionMove(event);
      return;
    }
    if (tool === 'lasso') {
      beginLasso(event);
      return;
    }
    if (tool === 'eraser' || isStylusButtonErasing(event)) {
      pointerMode = 'erase';
      selectedStrokeIds = [];
      selectionFrame = null;
      beginEraseSession(eraserHits);
      updateToolPreview(event);
      eraseFromEvent(event);
      return;
    }
    pointerMode = 'draw';
    inFlight = [];
    drawingStrokeActive = false;
    pushPointerSamples(event);
  }

  function handlePointerMove(event: PointerEvent) {
    if (event.pointerType === 'touch') {
      handleTouchPointerMove(event);
      return;
    }
    updateToolPreview(event);
    handleActivePointerMove(event);
  }

  function handleActivePointerMove(event: PointerEvent) {
    if (activePointerId !== event.pointerId) return;
    if (pointerMode === 'pan') {
      event.preventDefault();
      const current = { x: event.clientX, y: event.clientY };
      if (lastPointer) {
        view.panX += current.x - lastPointer.x;
        view.panY += current.y - lastPointer.y;
        clampView();
        scheduleDraw();
      }
      lastPointer = current;
      return;
    }
    if (pointerMode === 'erase') {
      event.preventDefault();
      updateToolPreview(event);
      eraseFromEvent(event);
      return;
    }
    if (pointerMode === 'lasso') {
      event.preventDefault();
      pushLassoSamples(event);
      return;
    }
    if (pointerMode === 'moveSelection') {
      event.preventDefault();
      updateSelectionMove(event);
      return;
    }
    if (pointerMode === 'draw') {
      event.preventDefault();
      if (isStylusButtonErasing(event)) {
        finishActiveStroke();
        pointerMode = 'erase';
        selectedStrokeIds = [];
        selectionFrame = null;
        eraserHits.clear();
        updateToolPreview(event);
        eraseFromEvent(event);
        return;
      }
      pushPointerSamples(event);
    }
  }

  function handlePointerUp(event: PointerEvent) {
    if (event.pointerType === 'touch') {
      handleTouchPointerEnd(event);
      return;
    }
    handleActivePointerEnd(event);
  }

  function handleActivePointerEnd(event: PointerEvent, cancelled = false) {
    if (activePointerId !== event.pointerId) return;
    event.preventDefault();
    if (cancelled) {
      if (pointerMode === 'erase' && doc) {
        finishEraseDrag(eraserHits);
      } else if (pointerMode === 'lasso') {
        lassoPoints = [];
        selectedStrokeIds = [];
        selectionFrame = null;
      } else if (pointerMode === 'moveSelection') {
        cancelSelectionMove();
      } else {
        clearQueuedEraserSamples();
      }
      cancelActiveStroke();
      inFlight = [];
      resetPointer();
      scheduleDraw();
      return;
    }
    if (pointerMode === 'draw' && doc) {
      if (!isStylusButtonErasing(event)) {
        pushPointerSamples(event);
      }
      finishActiveStroke();
    } else if (pointerMode === 'erase' && doc) {
      finishEraseDrag(eraserHits);
    } else if (pointerMode === 'lasso') {
      finishLasso();
    } else if (pointerMode === 'moveSelection') {
      finishSelectionMove();
    }
    resetPointer();
  }

  function handlePointerCancel(event: PointerEvent) {
    if (event.pointerType === 'touch') {
      handleTouchPointerEnd(event, true);
      return;
    }
    handleActivePointerEnd(event, true);
  }

  function pushPointerSamples(event: PointerEvent) {
    if (!doc) return;
    if (isStylusButtonErasing(event)) return;
    selectedStrokeIds = [];
    selectionFrame = null;
    const next = [...inFlight];
    for (const sample of pointerSamples(event)) {
      const point = eventPoint(sample);
      if (!containsPagePoint(layout, point.x, point.y)) {
        if (drawingStrokeActive) {
          inFlight = next;
          finishActiveStroke();
          next.length = 0;
        }
        continue;
      }
      if (!drawingStrokeActive) {
        beginInkStroke(event);
      }
      const previous = next[next.length - 1];
      if (
        previous &&
        pageIndexAt(layout, previous.x, previous.y) !==
          pageIndexAt(layout, point.x, point.y)
      ) {
        inFlight = next;
        finishActiveStroke();
        next.length = 0;
        beginInkStroke(event);
      }
      const last = next[next.length - 1];
      if (
        last &&
        Math.hypot(point.x - last.x, point.y - last.y) < inFlightMinSpacing
      ) {
        continue;
      }
      doc.pushPoint(point.x, point.y, point.pressure);
      next.push(point);
    }
    inFlight = next;
  }

  /**
   * Start a document stroke, fixing its smoothing and sample spacing to
   * the input type and the zoom it begins at. Input error is a matter of
   * screen pixels, so a stroke drawn zoomed out needs more correction in
   * page units than one drawn zoomed in.
   */
  function beginInkStroke(event: PointerEvent) {
    if (!doc) return;
    const devicePixelRatio = window.devicePixelRatio || 1;
    inFlightSmoothing = strokeSmoothing(
      event.pointerType,
      view.scale,
      devicePixelRatio
    );
    // One CSS pixel apart, as drawn: finer samples carry no detail.
    inFlightMinSpacing = 1 / view.scale;
    doc.beginStroke(colorArgb, width, inFlightSmoothing);
    drawingStrokeActive = true;
  }

  function beginLasso(event: PointerEvent) {
    pointerMode = 'lasso';
    selectedStrokeIds = [];
    selectionFrame = null;
    lassoPoints = [];
    pushLassoSamples(event);
  }

  function pushLassoSamples(event: PointerEvent) {
    const next = [...lassoPoints];
    for (const sample of pointerSamples(event)) {
      const point = eventPoint(sample);
      const last = next[next.length - 1];
      if (last && Math.hypot(point.x - last.x, point.y - last.y) < 6) {
        continue;
      }
      next.push(point);
    }
    lassoPoints = next;
    scheduleDraw();
  }

  function finishLasso() {
    if (!doc || lassoPoints.length < 3) {
      lassoPoints = [];
      scheduleDraw();
      return;
    }
    selectedStrokeIds = doc.strokeIdsInLasso(lassoPoints);
    selectionFrame =
      selectedStrokeIds.length > 0
        ? (() => {
            const bounds = selectionBounds();
            return bounds ? frameFromBounds(bounds) : null;
          })()
        : null;
    lassoPoints = [];
    scheduleDraw();
  }

  function beginSelectionMove(event: PointerEvent) {
    pointerMode = 'moveSelection';
    selectionInteraction = { kind: 'move', start: eventPoint(event) };
    selectionDragOffset = { x: 0, y: 0 };
    selectionTransformPreview = identityTransform();
    lassoPoints = [];
  }

  function beginSelectionTransform(
    handle: SelectionHandle,
    event: PointerEvent
  ) {
    const frame = baseSelectionFrame();
    if (!frame) return;
    pointerMode = 'moveSelection';
    selectionDragOffset = { x: 0, y: 0 };
    selectionTransformPreview = identityTransform();
    lassoPoints = [];
    if (handle === 'rotate') {
      const center = selectionCenter(frame);
      const point = eventPoint(event);
      selectionInteraction = {
        kind: 'rotate',
        center,
        startAngle: Math.atan2(point.y - center.y, point.x - center.x)
      };
      return;
    }
    const opposite: Record<
      Exclude<SelectionHandle, 'rotate'>,
      Exclude<SelectionHandle, 'rotate'>
    > = {
      nw: 'se',
      ne: 'sw',
      se: 'nw',
      sw: 'ne'
    };
    selectionInteraction = {
      kind: 'resize',
      handle,
      anchor: frame[opposite[handle]],
      startCorner: frame[handle]
    };
  }

  function updateSelectionMove(event: PointerEvent) {
    if (!selectionInteraction) return;
    const point = eventPoint(event);
    if (selectionInteraction.kind === 'move') {
      selectionDragOffset = {
        x: point.x - selectionInteraction.start.x,
        y: point.y - selectionInteraction.start.y
      };
      selectionTransformPreview = identityTransform();
    } else if (selectionInteraction.kind === 'resize') {
      selectionDragOffset = { x: 0, y: 0 };
      selectionTransformPreview = resizeTransform(
        selectionInteraction.anchor,
        selectionInteraction.startCorner,
        point
      );
    } else {
      selectionDragOffset = { x: 0, y: 0 };
      const delta =
        Math.atan2(
          point.y - selectionInteraction.center.y,
          point.x - selectionInteraction.center.x
        ) - selectionInteraction.startAngle;
      selectionTransformPreview = rotationTransform(
        selectionInteraction.center,
        delta
      );
    }
    scheduleDraw();
  }

  function resetSelectionInteraction() {
    selectionInteraction = null;
    selectionDragOffset = { x: 0, y: 0 };
    selectionTransformPreview = identityTransform();
  }

  function cancelSelectionMove() {
    resetSelectionInteraction();
    scheduleDraw();
  }

  function finishSelectionMove() {
    if (!doc || !selectionInteraction) {
      cancelSelectionMove();
      return;
    }
    const interaction = selectionInteraction;
    const frame = baseSelectionFrame();
    const move = selectionDragOffset;
    const transform = currentSelectionTransform();
    resetSelectionInteraction();
    if (interaction.kind === 'move') {
      if (Math.abs(move.x) < 0.001 && Math.abs(move.y) < 0.001) {
        scheduleDraw();
        return;
      }
      const { value, update } = doc.translateStrokes(
        selectedStrokeIds,
        move.x,
        move.y
      );
      if (value.length > 0) {
        selectedStrokeIds = value;
        if (frame) {
          selectionFrame = transformSelectionFrame(
            frame,
            translationTransform(move.x, move.y)
          );
        }
        applyDocumentMutation(update);
      } else {
        scheduleDraw();
      }
      return;
    }
    if (transformIsIdentity(transform)) {
      scheduleDraw();
      return;
    }
    const { value, update } = doc.transformStrokes(
      selectedStrokeIds,
      transform
    );
    if (value.length > 0) {
      selectedStrokeIds = value;
      if (frame) {
        selectionFrame = transformSelectionFrame(frame, transform);
      }
      applyDocumentMutation(update);
    } else {
      scheduleDraw();
    }
  }

  function eraseAtPoint(point: InkPoint, hits: Set<string>) {
    if (!containsPagePoint(layout, point.x, point.y)) return;
    queuedEraserSamples.push({ point, hits });
    if (eraserFrame !== null) return;
    eraserFrame = requestAnimationFrame(() => flushQueuedEraserSamples());
  }

  function eraseFromEvent(event: PointerEvent) {
    for (const sample of pointerSamples(event)) {
      const point = eventPoint(sample);
      eraseAtPoint(point, eraserHits);
    }
  }

  function handleAndroidStylusEraser(event: Event) {
    if (!doc || !canvasEl) return;
    const detail = (event as CustomEvent<AndroidStylusEraserPayload>).detail;
    if (!detail || !Array.isArray(detail.points)) return;

    if (pointerMode === 'draw' || penHasCanvas()) {
      // The page hears nothing more of the pen now, its lifting included.
      if (pointerMode === 'draw') finishActiveStroke();
      else dropPointerWork();
      releaseActivePointerCapture();
      resetPointer();
    }
    if (isTrashed) return;
    if (detail.action === 'down' || !androidStylusEraserActive) {
      beginEraseSession(androidStylusEraserHits);
      androidStylusEraserActive = true;
    }

    for (const sample of detail.points) {
      if (!Number.isFinite(sample.x) || !Number.isFinite(sample.y)) continue;
      const point = clientPoint(sample.x, sample.y, sample.pressure ?? 1);
      eraseAtPoint(point, androidStylusEraserHits);
    }

    if (detail.action === 'up' || detail.action === 'cancel') {
      finishEraseDrag(androidStylusEraserHits);
      androidStylusEraserHits.clear();
      androidStylusEraserActive = false;
      if (pointerMode === 'erase') {
        releaseActivePointerCapture();
        resetPointer();
      }
    }
  }

  function flushQueuedEraserSamples() {
    if (eraserFrame !== null) {
      cancelAnimationFrame(eraserFrame);
      eraserFrame = null;
    }
    if (!doc || queuedEraserSamples.length === 0) {
      queuedEraserSamples = [];
      return;
    }

    const samples = queuedEraserSamples;
    queuedEraserSamples = [];
    const radius = eraserRadiusForWidth(width);

    if (eraserMode === 'pixel') {
      // Pixel eraser: cut the strokes the swipe crosses into surviving pieces.
      const { value, update } = doc.sliceAtMany(
        samples.map((sample) => sample.point),
        radius
      );
      if (value.removed.length === 0 && value.added.length === 0) return;
      for (const id of value.added) sliceAddedIds.add(id);
      for (const id of value.removed) sliceRemovedIds.add(id);
      if (update) applyDocumentMutations([update]);
      return;
    }

    // Stroke eraser: tombstone whole strokes, grouped by their per-drag
    // hit set so a stroke is only removed once.
    const grouped = new Map<Set<string>, InkPoint[]>();
    for (const sample of samples) {
      const group = grouped.get(sample.hits);
      if (group) {
        group.push(sample.point);
      } else {
        grouped.set(sample.hits, [sample.point]);
      }
    }

    const updates: Uint8Array[] = [];
    let erasedAny = false;
    for (const [hits, points] of grouped) {
      const { value: erased, update } = doc.eraseAtMany(points, radius, hits);
      if (erased.length === 0) continue;
      erasedAny = true;
      for (const id of erased) {
        hits.add(id);
      }
      if (update) {
        updates.push(update);
      }
    }

    if (erasedAny) {
      applyDocumentMutations(updates);
    }
  }

  function clearQueuedEraserSamples() {
    if (eraserFrame !== null) {
      cancelAnimationFrame(eraserFrame);
      eraserFrame = null;
    }
    queuedEraserSamples = [];
  }

  // Reset the per-drag erase accumulators (both eraser modes) so the next
  // swipe starts clean.
  function beginEraseSession(hits: Set<string>) {
    hits.clear();
    sliceAddedIds.clear();
    sliceRemovedIds.clear();
  }

  // Commit an erase drag as one undo step, dispatching on the active mode.
  function finishEraseDrag(hits: Set<string>) {
    if (!doc) return;
    flushQueuedEraserSamples();
    if (eraserMode === 'pixel') {
      doc.finishSliceErase(sliceAddedIds, sliceRemovedIds);
      sliceAddedIds.clear();
      sliceRemovedIds.clear();
    } else {
      doc.finishEraserDrag(hits);
      hits.clear();
    }
    syncHistoryState();
  }

  function resetPointer() {
    pointerMode = null;
    activePointerId = null;
    lastPointer = null;
    touchGesture = null;
    drawingStrokeActive = false;
    takeInHeldChanges();
  }

  /**
   * Edits from elsewhere that wait for the pen. A stroke belongs to the page
   * it was begun on, and that one may move.
   */
  let heldChanges: (() => void)[] = [];

  function takeInBetweenStrokes(change: () => void) {
    heldChanges.push(change);
    if (pointerMode !== 'draw') takeInHeldChanges();
  }

  function takeInHeldChanges() {
    if (heldChanges.length === 0) return;
    // An erase so far becomes a step, which ends with the others.
    for (const hits of [eraserHits, androidStylusEraserHits])
      finishEraseDrag(hits);
    const changes = heldChanges;
    heldChanges = [];
    for (const change of changes) change();
  }

  function releaseActivePointerCapture() {
    if (!canvasEl || activePointerId === null) return;
    try {
      if (canvasEl.hasPointerCapture(activePointerId)) {
        canvasEl.releasePointerCapture(activePointerId);
      }
    } catch {
      // Pointer capture may already have been released by the browser.
    }
  }

  function finishActiveStroke() {
    if (!doc || !drawingStrokeActive) {
      inFlight = [];
      return;
    }
    const { value, update } = doc.endStroke();
    drawingStrokeActive = false;
    inFlight = [];
    if (value) {
      applyDocumentMutation(update);
      if (isAndroid()) {
        void drawingCancelLiveInk();
      }
    } else {
      syncHistoryState();
      scheduleDraw();
    }
  }

  function cancelActiveStroke() {
    doc?.cancelStroke();
    drawingStrokeActive = false;
    if (isAndroid()) {
      void drawingCancelLiveInk();
    }
  }

  function handleWheel(event: WheelEvent) {
    event.preventDefault();
    if (event.ctrlKey || event.metaKey) {
      const factor = Math.exp(-event.deltaY * 0.001);
      zoomAround(event.offsetX, event.offsetY, factor);
      zoomUiVersion += 1;
    } else if (event.shiftKey) {
      view.panX -= event.deltaY + event.deltaX;
    } else {
      view.panX -= event.deltaX;
      view.panY -= event.deltaY;
    }
    clampView();
    scheduleDraw();
    updateLiveInkOverlayStyle();
  }

  function zoomAround(screenX: number, screenY: number, factor: number) {
    Object.assign(
      view,
      zoomAroundPoint(view, layout, screenX, screenY, view.scale * factor)
    );
  }

  function setInkZoom(value: number) {
    Object.assign(view, zoomToScale(view, layout, value, { toolbarBottom }));
    scheduleDraw();
    updateLiveInkOverlayStyle();
    zoomMenuOpen = false;
    zoomUiVersion += 1;
  }

  function setInkDisplayZoom(value: number) {
    setInkZoom(scaleFromDisplayInkZoom(value));
  }

  function setFitWidthZoom() {
    fitWidth();
    scheduleDraw();
    updateLiveInkOverlayStyle();
    zoomMenuOpen = false;
    zoomUiVersion += 1;
  }

  function zoomInkBy(factor: number) {
    setInkZoom(view.scale * factor);
  }

  function selectedClipboardStrokes(): InkClipboardStroke[] {
    if (!doc || selectedStrokeIds.length === 0) return [];
    const selected = new Set(selectedStrokeIds);
    return doc
      .visibleStrokes()
      .filter((stroke) => selected.has(stroke.id))
      .map((stroke) => ({
        color: stroke.color,
        width: stroke.width,
        points: stroke.points.map((point) => ({ ...point }))
      }));
  }

  function copySelection(): boolean {
    const strokes = selectedClipboardStrokes();
    if (strokes.length === 0) return false;
    selectionClipboard = strokes;
    return true;
  }

  function cutSelection(): boolean {
    if (!copySelection()) return false;
    return deleteSelection();
  }

  function pasteSelection(): boolean {
    if (!doc || isTrashed || selectionClipboard.length === 0) return false;
    flushQueuedEraserSamples();
    const offset = SELECTION_PASTE_OFFSET_PX / Math.max(0.001, view.scale);
    const pasted = selectionClipboard.map((stroke) => ({
      color: stroke.color,
      width: stroke.width,
      points: stroke.points.map((point) => ({
        x: point.x + offset,
        y: point.y + offset,
        pressure: point.pressure
      }))
    }));
    const { value, update } = doc.addStrokes(pasted);
    if (value.length === 0) return false;
    selectionClipboard = pasted.map((stroke) => ({
      color: stroke.color,
      width: stroke.width,
      points: stroke.points.map((point) => ({ ...point }))
    }));
    tool = 'lasso';
    selectedStrokeIds = value;
    selectionFrame = (() => {
      const bounds = selectionBounds();
      return bounds ? frameFromBounds(bounds) : null;
    })();
    lassoPoints = [];
    resetSelectionInteraction();
    applyDocumentMutation(update);
    emitToolbarSettings();
    return true;
  }

  function applySelectionStyle(patch: StrokeStylePatch): boolean {
    if (!doc || isTrashed || selectedStrokeIds.length === 0) return false;
    flushQueuedEraserSamples();
    const { value, update } = doc.styleStrokes(selectedStrokeIds, patch);
    if (value.length === 0) {
      scheduleDraw();
      return false;
    }
    selectedStrokeIds = value;
    applyDocumentMutation(update);
    return true;
  }

  function setTool(next: ToolMode) {
    tool = next;
    lassoPoints = [];
    resetSelectionInteraction();
    clearToolPreview();
    emitToolbarSettings();
    updateLiveInkOverlayStyle();
  }

  function setColor(value: string) {
    const normalized = normalizeColorHex(value);
    if (!normalized) return;
    colorInputText = normalized;
    const next = colorHexToArgb(normalized);
    colorArgb = next;
    if (hasSelection) applySelectionStyle({ color: next });
    scheduleDraw();
    emitToolbarSettings();
    updateLiveInkOverlayStyle();
  }

  function setColorInputText(value: string) {
    colorInputText = value;
    const normalized = normalizeColorHex(value);
    if (normalized) setColor(normalized);
  }

  // Preview a colour-picker drag without mutating the document: update
  // the swatch and recolour the selected strokes on-canvas only. The
  // real (undoable) update lands once in `commitColor` on release.
  function previewColor(value: string) {
    const normalized = normalizeColorHex(value);
    if (!normalized) return;
    if (!colorDragSnapshot) {
      colorDragSnapshot = { argb: colorArgb, text: colorInputText };
    }
    colorInputText = normalized;
    colorArgb = colorHexToArgb(normalized);
    selectionColorPreview = hasSelection ? colorArgb : null;
    scheduleDraw();
  }

  // Commit the final picked colour as a single document update.
  function commitColor(value: string) {
    colorDragSnapshot = null;
    selectionColorPreview = null;
    setColor(value);
  }

  // Picker dismissed without committing (no `change` fired): roll the
  // swatch back to the pre-drag colour and drop the on-canvas preview.
  function cancelColorPreview() {
    if (!colorDragSnapshot) return;
    colorArgb = colorDragSnapshot.argb;
    colorInputText = colorDragSnapshot.text;
    colorDragSnapshot = null;
    selectionColorPreview = null;
    scheduleDraw();
  }

  function selectPresetColor(value: string) {
    setColor(value);
    toolbarMenuOpen = null;
  }

  function toggleToolbarMenu(menu: 'style' | 'selection' | 'settings') {
    toolbarMenuOpen = toolbarMenuOpen === menu ? null : menu;
  }

  function setWidth(value: string) {
    const next = normalizeInkWidth(Number(value));
    width = next;
    if (hasSelection) applySelectionStyle({ width: next });
    scheduleDraw();
    emitToolbarSettings();
    updateLiveInkOverlayStyle();
  }

  function toggleFingerDrawing() {
    fingerDrawingAllowed = !fingerDrawingAllowed;
    emitToolbarSettings();
    updateLiveInkOverlayStyle();
  }

  // Toggle the eraser between whole-stroke and pixel (erase-parts) erasing.
  // Persisted directly (it is not part of the mobile toolbar payload).
  function cycleEraserMode() {
    eraserMode = eraserMode === 'stroke' ? 'pixel' : 'stroke';
    void setSettingValue(INK_ERASER_MODE_SETTING, eraserMode).catch((err) => {
      console.warn('[ink-canvas-toolbar] failed to save eraser mode', err);
    });
  }

  // Cycle Light → Dark → Follow app theme → Light, matching the
  // three-way choice offered by the settings dialog's select.
  function cyclePageTheme() {
    pageThemeMode =
      pageThemeMode === 'light'
        ? 'dark'
        : pageThemeMode === 'dark'
          ? 'system'
          : 'light';
    emitToolbarSettings();
  }

  // Cycle Clear → Points → Lines → Grid → Clear, matching the order of
  // the settings dialog's select.
  function cyclePageBackground() {
    pageBackground =
      pageBackground === 'clear'
        ? 'points'
        : pageBackground === 'points'
          ? 'lines'
          : pageBackground === 'lines'
            ? 'grid'
            : 'clear';
    emitToolbarSettings();
  }

  function undo() {
    // A change that waits for the pen ends the history once it is in.
    if (!doc || heldChanges.length > 0) return;
    flushQueuedEraserSamples();
    selectedStrokeIds = [];
    selectionFrame = null;
    lassoPoints = [];
    resetSelectionInteraction();
    const { value, update } = doc.undoLast();
    if (value) applyDocumentMutation(update);
  }

  function redo() {
    // A change that waits for the pen ends the history once it is in.
    if (!doc || heldChanges.length > 0) return;
    flushQueuedEraserSamples();
    selectedStrokeIds = [];
    selectionFrame = null;
    lassoPoints = [];
    resetSelectionInteraction();
    const { value, update } = doc.redoLast();
    if (value) applyDocumentMutation(update);
  }

  function deleteSelection(): boolean {
    if (!doc || isTrashed || selectedStrokeIds.length === 0) return false;
    flushQueuedEraserSamples();
    const { value, update } = doc.deleteStrokes(selectedStrokeIds);
    selectedStrokeIds = [];
    selectionFrame = null;
    lassoPoints = [];
    resetSelectionInteraction();
    if (value.length > 0) {
      applyDocumentMutation(update);
      return true;
    }
    scheduleDraw();
    return false;
  }

  function clearCanvas() {
    if (!doc) return;
    flushQueuedEraserSamples();
    selectedStrokeIds = [];
    selectionFrame = null;
    lassoPoints = [];
    resetSelectionInteraction();
    const { value, update } = doc.clearAll();
    if (value.length > 0) applyDocumentMutation(update);
  }

  let askingToClear = false;
  async function confirmClearCanvas() {
    if (askingToClear || !doc || isTrashed || strokeCount === 0) return;
    askingToClear = true;
    try {
      const ok = await confirm({
        title: tUi('ink.toolbar.clearConfirm.title'),
        message: tUi('ink.toolbar.clearConfirm.message'),
        confirmLabel: tUi('ink.toolbar.clearConfirm.button'),
        destructive: true
      });
      // The note may have been closed, trashed or emptied meanwhile.
      if (!ok || !doc || isTrashed || strokeCount === 0) return;
      flushQueuedEraserSamples();
      await historyCapture.captureThenClear(
        {
          noteKind: allowPageEditing ? 'ink' : 'pdf',
          snapshot: currentInkSnapshot,
          save: inkSave.flushOnce
        },
        () => {
          if (!doc) return false;
          clearCanvas();
          return true;
        }
      );
    } finally {
      askingToClear = false;
    }
  }

  function isEditableShortcutTarget(target: EventTarget | null): boolean {
    return (
      target instanceof HTMLInputElement ||
      target instanceof HTMLTextAreaElement ||
      target instanceof HTMLSelectElement ||
      (target instanceof HTMLElement && target.isContentEditable)
    );
  }

  function handleKeyDown(event: KeyboardEvent) {
    if (isEditableShortcutTarget(event.target)) return;
    const modifier = event.ctrlKey || event.metaKey;
    if (modifier && !event.shiftKey && !event.altKey) {
      const key = event.key.toLowerCase();
      if (key === 'c' && hasSelection && copySelection()) {
        event.preventDefault();
        return;
      }
      if (key === 'x' && hasSelection && cutSelection()) {
        event.preventDefault();
        return;
      }
      if (key === 'v' && hasSelectionClipboard && pasteSelection()) {
        event.preventDefault();
        return;
      }
    }
    if (event.key === 'Delete' || event.key === 'Backspace') {
      if (hasSelection && deleteSelection()) {
        event.preventDefault();
      }
    }
  }

  $effect(() => {
    if (!toolbarMenuOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (styleMenuEl?.contains(target)) return;
      if (styleMenuButton?.contains(target)) return;
      if (selectionMenuEl?.contains(target)) return;
      if (selectionMenuButton?.contains(target)) return;
      if (settingsMenuEl?.contains(target)) return;
      if (settingsMenuButton?.contains(target)) return;
      toolbarMenuOpen = null;
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') toolbarMenuOpen = null;
    };
    queueMicrotask(() => window.addEventListener('pointerdown', onPointerDown));
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('pointerdown', onPointerDown);
      window.removeEventListener('keydown', onKey);
    };
  });

  function handleInkCommand(id: string): boolean {
    switch (id) {
      case 'editor.ink.pen':
        setTool('pen');
        return true;
      case 'editor.ink.eraser':
        setTool('eraser');
        return true;
      case 'editor.ink.lasso':
        setTool('lasso');
        return true;
      case 'editor.ink.undo':
      case APP_UNDO_COMMAND:
        undo();
        return true;
      case 'editor.ink.redo':
      case APP_REDO_COMMAND:
        redo();
        return true;
      case 'editor.ink.toggleFingerDrawing':
        toggleFingerDrawing();
        return true;
      case 'editor.ink.togglePageTheme':
        cyclePageTheme();
        return true;
      case 'editor.ink.togglePageBackground':
        cyclePageBackground();
        return true;
      case 'editor.ink.clear':
        if (!isTrashed) void confirmClearCanvas();
        return true;
      default:
        console.warn('[InkWebNoteEditor] unknown ink command', id);
        return false;
    }
  }

  function displayCssColor(argb: number): string {
    return cssColor(displayColor(argb, pageDark), cssColorCache);
  }

  async function importBackgrounds(
    source: PreparedPdfImport,
    indices: number[],
    at: number,
    progress?: PageImageProgress
  ) {
    if (!doc || isTrashed) return;
    const pages = await source.images(
      indices,
      noteId,
      progress,
      backgroundUpgrade.signal
    );
    if (disposed || !doc) return;
    applyDocumentMutation(doc.insertPages(pages, at).update);
    await inkSave.flush();
  }

  function insertBlankPage(at: number) {
    if (!doc || isTrashed) return;
    applyDocumentMutation(
      doc.insertPages(
        [{ id: `page_${crypto.randomUUID()}`, ...DEFAULT_PAGE }],
        at
      ).update
    );
  }

  function togglePageManager() {
    if (pageManagerOpen) {
      closePageManager();
      return;
    }
    toolbarMenuOpen = null;
    zoomMenuOpen = false;
    const center = screenToPage(view.width / 2, view.height / 2);
    const index = pageIndexAt(layout, center.x, center.y) ?? 0;
    sorterPageId = documentPages[index]?.id ?? null;
    pageManagerOpen = true;
  }

  function closePageManager() {
    pageManagerOpen = false;
    pageSorterButton?.focus();
  }

  function goToPage(id: string) {
    const index = documentPages.findIndex((p) => p.id === id);
    const rect = pageRect(layout, index);
    if (!rect) return;
    view.panY = 24 - rect[1] * view.scale;
    clampView();
    scheduleDraw();
  }

  $effect(() => {
    void pageManagerOpen;
    scheduleBoundsPush();
  });

  onMount(async () => {
    const mountStartedAt = performance.now();
    const mobile = isMobile();
    mobileToolbar = mobile;
    if (isTauri() && mobile) {
      void acquireFullscreen();
      fullscreenAcquired = true;
    }
    if (isAndroid()) {
      void drawingEnterImmersiveInkMode();
      immersiveInkModeActive = true;
    }
    window.addEventListener(
      'mindstream:android-stylus-eraser',
      handleAndroidStylusEraser
    );
    await tick();
    if (hostEl) {
      editorListener = {
        kind: 'ink',
        host: hostEl,
        noteId,
        onCommand: handleInkCommand
      };
      registerEditor(editorListener);
    }
    unregisterHistory = registerNoteHistory(noteId, {
      currentSnapshot: () => currentInkSnapshot(),
      restoreSnapshot: (snapshot) => restoreInkSnapshot(snapshot),
      snapshotNow: () => historyCapture.snapshotNow()
    });
    const afterTickAt = performance.now();
    if (isAndroid()) {
      // Push the initial bounds BEFORE showing the overlay so Kotlin
      // already knows the document + control regions the moment the
      // SurfaceView starts receiving MotionEvents. Document bounds
      // start empty (Kotlin treats empty as "block all"), keeping the
      // overlay inert until the post-loadNote re-push lands the real
      // page rects below.
      await drawingSetDocumentBounds(collectDocumentBounds());
      await drawingSetControlBounds(collectControlBounds());
      await drawingShowLiveInkOverlay();
    }
    const liveOverlayReadyAt = performance.now();
    const note = await loadNote(noteId);
    if (disposed) return;
    const noteLoadedAt = performance.now();
    doc = InkDocument.fromBytes(new Uint8Array(note.yrs_state));
    if (seedPages) {
      const mutation = doc.transactLocalUpdate(() => {
        doc!.doc.getMap<number>(INK_META).set('schema', INK_SCHEMA);
        if (!doc!.hasPages()) doc!.restorePages(seedPages!);
        else
          for (const page of seedPages!)
            doc!.doc.getMap<InkPage>(INK_PAGES).set(page.id, page);
        migratePdfInk(doc!);
      });
      if (mutation.update) queueSaveUpdates([mutation.update]);
    }
    const undoKey = `ink:${noteId}`;
    const savedUndo = await takeRetainedUndo<InkUndoHistory>(
      undoKey,
      note,
      () => !disposed
    );
    if (disposed) return;
    if (savedUndo) doc.restoreUndoHistory(savedUndo);
    releaseUndo = retainUndoOnUnload(
      undoKey,
      () => doc?.captureUndoHistory() ?? null
    );
    const decodedAt = performance.now();
    handle = {
      encode_state_vector: () => doc?.encodeStateVector() ?? new Uint8Array(),
      encode_diff_for_state_vector: (stateVector) =>
        doc?.encodeDiffForStateVector(stateVector) ?? new Uint8Array(),
      apply_remote_update: (update) => {
        try {
          decodeUpdate(update);
        } catch {
          return false;
        }
        // Saved now, as the app may close before the pen is up.
        queueSaveUpdates([update]);
        takeInBetweenStrokes(() => {
          if (!doc?.applyRemoteUpdate(update)) return;
          refreshFromDoc();
          if (!restoringHistorySnapshot) historyCapture.schedule('remote');
        });
        return true;
      }
    };
    // What a sync stored needs no save and has its version in the history.
    unsubSync = onRemoteNoteChange(
      () => noteId,
      ({ yrs_state }) => {
        if (yrs_state.length === 0) return;
        takeInBetweenStrokes(() => {
          if (doc?.applyRemoteUpdate(new Uint8Array(yrs_state)))
            refreshFromDoc();
        });
      }
    );
    const settings = currentToolbarSettings();
    tool = normalizeInkTool(settings.tool);
    colorArgb = settings.colorArgb ?? DEFAULT_COLOR;
    width = settings.width ?? DEFAULT_WIDTH;
    fingerDrawingAllowed = settings.fingerDrawingAllowed ?? true;
    pageThemeMode = settings.pageThemeMode ?? 'light';
    pageBackground = settings.pageBackground ?? 'clear';
    refreshFromDoc();
    if (allowPageEditing && memory?.inkPlace) {
      measureToolbar();
      Object.assign(
        view,
        viewAtPlace(memory.inkPlace, layoutForPages(documentPages), {
          toolbarBottom
        })
      );
      viewInitialized = true;
    }
    resizeCanvas();
    updateLiveInkOverlayStyle();
    if (
      allowPageEditing &&
      !isTrashed &&
      doc.pages().some((p) => p.background && p.background.kind !== 'image')
    ) {
      const ink = doc;
      upgradingBackgrounds = true;
      void upgradePdfBackgrounds(
        noteId,
        ink,
        async (update) => {
          if (disposed) return;
          applyDocumentMutation(update);
          await inkSave.flush();
        },
        (page, total) => {
          backgroundProgress = tUiFormat('ink.pages.rasterizing', {
            page,
            total
          });
        },
        backgroundUpgrade.signal
      )
        .catch((error) => {
          if (!disposed) backgroundError = toErrorMessage(error);
        })
        .finally(() => {
          backgroundProgress = '';
          upgradingBackgrounds = false;
          if (!disposed) void indexInkNote(noteId).catch(console.warn);
        });
    }
    await new Promise<void>((resolve) =>
      requestAnimationFrame(() => resolve())
    );
    if (disposed) return;
    console.info(
      '[ink.perf] web_open note=%s tick_ms=%d live_overlay_ms=%d load_note_ms=%d decode_ms=%d first_draw_ms=%d state_bytes=%d strokes=%d pages=%d android=%s',
      noteId,
      Math.round(afterTickAt - mountStartedAt),
      Math.round(liveOverlayReadyAt - afterTickAt),
      Math.round(noteLoadedAt - liveOverlayReadyAt),
      Math.round(decodedAt - noteLoadedAt),
      Math.round(performance.now() - mountStartedAt),
      note.yrs_state.length,
      strokeCount,
      layout.pageCount,
      isAndroid()
    );
    canvasResize.start(canvasHostEl, toolbarEl);
    toolbarSettingsReady = true;
    lastSeenPushed = tree.notesById[noteId]?.pushed ?? false;
    await setupCollabProvider();
    if (!hostEl) return;
    collabReady = true;
    unsubSession = onSessionChange(() => {
      void setupCollabProvider();
    });
  });

  $effect(() => {
    if (!hostEl || !editorListener) return;
    const host = hostEl;
    const listener = editorListener;
    const promote = () => registerEditor(listener);
    host.addEventListener('focusin', promote);
    host.addEventListener('pointerdown', promote);
    return () => {
      host.removeEventListener('focusin', promote);
      host.removeEventListener('pointerdown', promote);
    };
  });

  $effect(() => {
    if (!hostEl) return;
    const host = hostEl;
    const onKeyDown = (event: KeyboardEvent) => {
      const active = document.activeElement;
      if (!active || !host.contains(active)) return;
      handleKeyDown(event);
    };
    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
    };
  });

  onDestroy(() => {
    finishActiveStroke();
    takeInHeldChanges();
    if (memory && allowPageEditing && viewInitialized)
      memory.inkPlace = placeOfView(view, layoutForPages(documentPages));
    releaseUndo?.();
    backgroundUpgrade.abort();
    window.removeEventListener(
      'mindstream:android-stylus-eraser',
      handleAndroidStylusEraser
    );
    backgrounds.destroy();
    canvasResize.destroy();
    settledLayer.release();
    if (boundsFrame !== null) {
      cancelAnimationFrame(boundsFrame);
      boundsFrame = null;
    }
    flushQueuedEraserSamples();
    historyCapture.close(inkSave.destroy());
    unregisterHistory?.();
    unregisterHistory = null;
    if (editorListener) {
      unregisterEditor(editorListener);
      editorListener = null;
    }
    if (drawFrame !== null) {
      cancelAnimationFrame(drawFrame);
      drawFrame = null;
    }
    if (isAndroid()) {
      // hideLiveInkOverlay resets bounds + offset on the Kotlin side,
      // but push an explicit clear too in case the overlay was already
      // hidden — keeps the next show from inheriting stale bounds.
      void drawingSetDocumentBounds([]);
      void drawingSetControlBounds([]);
      void drawingHideLiveInkOverlay();
    }
    if (immersiveInkModeActive) {
      void drawingExitImmersiveInkMode();
      immersiveInkModeActive = false;
    }
    if (fullscreenAcquired) {
      void releaseFullscreen();
      fullscreenAcquired = false;
    }
    disposed = true;
    collabReady = false;
    unsubSession?.();
    unsubSession = null;
    unsubSync?.();
    unsubSync = null;
    collabSession.destroy();
    collabConfigured = false;
    collabOnline = false;
    clearNoteStatus(noteId);
    if (canvasEl) {
      canvasEl.width = 0;
      canvasEl.height = 0;
    }
    if (resizeSnapshotCanvasEl) {
      resizeSnapshotCanvasEl.width = 0;
      resizeSnapshotCanvasEl.height = 0;
    }
    doc?.doc.destroy();
    doc = null;
    handle = null;
  });
</script>

{#snippet selectionActionsExpanded()}
  <ToolbarButton
    aria-label={tUi('ink.toolbar.cutSelected')}
    title={tUi('ink.toolbar.cutSelected')}
    disabled={isTrashed || !hasSelection}
    onclick={cutSelection}
  >
    <Scissors aria-hidden="true" />
  </ToolbarButton>
  <ToolbarButton
    aria-label={tUi('ink.toolbar.copySelected')}
    title={tUi('ink.toolbar.copySelected')}
    disabled={!hasSelection}
    onclick={copySelection}
  >
    <Copy aria-hidden="true" />
  </ToolbarButton>
  <ToolbarButton
    aria-label={tUi('ink.toolbar.pasteInk')}
    title={tUi('ink.toolbar.pasteInk')}
    disabled={isTrashed || !hasSelectionClipboard}
    onclick={pasteSelection}
  >
    <ClipboardPaste aria-hidden="true" />
  </ToolbarButton>
  <ToolbarButton
    aria-label={tUi('ink.toolbar.deleteSelected')}
    title={tUi('ink.toolbar.deleteSelected')}
    disabled={isTrashed || !hasSelection}
    onclick={deleteSelection}
  >
    <Trash2 aria-hidden="true" />
  </ToolbarButton>
{/snippet}

{#snippet selectionActionsCollapsed()}
  <div class="relative shrink-0">
    <ToolbarButton
      bind:ref={selectionMenuButton}
      active={toolbarMenuOpen === 'selection'}
      aria-label={tUi('ink.toolbar.selectionActions')}
      title={tUi('ink.toolbar.selectionActions')}
      aria-haspopup="menu"
      aria-expanded={toolbarMenuOpen === 'selection'}
      onclick={() => toggleToolbarMenu('selection')}
    >
      <PocketKnife aria-hidden="true" />
    </ToolbarButton>

    {#if toolbarMenuOpen === 'selection'}
      <div
        bind:this={selectionMenuEl}
        role="menu"
        class="absolute left-0 top-full z-50 mt-1 min-w-44 rounded-md border border-border bg-popover p-1 text-popover-foreground shadow-lg"
        aria-label={tUi('ink.toolbar.selectionActions')}
      >
        <button
          type="button"
          role="menuitem"
          class="flex h-8 w-full items-center gap-2 rounded-sm px-2 text-left text-sm hover:bg-accent hover:text-accent-foreground disabled:pointer-events-none disabled:opacity-50"
          disabled={isTrashed || !hasSelection}
          onclick={() => {
            if (cutSelection()) toolbarMenuOpen = null;
          }}
        >
          <Scissors class="size-4" aria-hidden="true" />
          <span>{tUi('ink.toolbar.cutSelected')}</span>
        </button>
        <button
          type="button"
          role="menuitem"
          class="flex h-8 w-full items-center gap-2 rounded-sm px-2 text-left text-sm hover:bg-accent hover:text-accent-foreground disabled:pointer-events-none disabled:opacity-50"
          disabled={!hasSelection}
          onclick={() => {
            if (copySelection()) toolbarMenuOpen = null;
          }}
        >
          <Copy class="size-4" aria-hidden="true" />
          <span>{tUi('ink.toolbar.copySelected')}</span>
        </button>
        <button
          type="button"
          role="menuitem"
          class="flex h-8 w-full items-center gap-2 rounded-sm px-2 text-left text-sm hover:bg-accent hover:text-accent-foreground disabled:pointer-events-none disabled:opacity-50"
          disabled={isTrashed || !hasSelectionClipboard}
          onclick={() => {
            if (pasteSelection()) toolbarMenuOpen = null;
          }}
        >
          <ClipboardPaste class="size-4" aria-hidden="true" />
          <span>{tUi('ink.toolbar.pasteInk')}</span>
        </button>
        <button
          type="button"
          role="menuitem"
          class="flex h-8 w-full items-center gap-2 rounded-sm px-2 text-left text-sm text-destructive hover:bg-destructive/10 disabled:pointer-events-none disabled:opacity-50"
          disabled={isTrashed || !hasSelection}
          onclick={() => {
            if (deleteSelection()) toolbarMenuOpen = null;
          }}
        >
          <Trash2 class="size-4" aria-hidden="true" />
          <span>{tUi('ink.toolbar.deleteSelected')}</span>
        </button>
      </div>
    {/if}
  </div>
{/snippet}

{#snippet inkToolbar(dense: boolean, className: string)}
  <Toolbar {dense} aria-label={tUi('ink.toolbar.label')} class={className}>
    <div
      class="flex min-w-0 flex-1 items-center gap-0.5 {dense
        ? ''
        : 'flex-wrap'}"
    >
      {#if onBack}<ToolbarButton
          aria-label={tUi('ink.pdf.read')}
          title={tUi('ink.pdf.read')}
          onclick={onBack}><ArrowLeft aria-hidden="true" /></ToolbarButton
        >{/if}
      <div class="flex shrink-0 items-center gap-0.5">
        <ToolbarButton
          active={tool === 'pen'}
          aria-label={tUi('ink.toolbar.pen')}
          title={tUi('ink.toolbar.pen')}
          aria-pressed={tool === 'pen'}
          onclick={() => setTool('pen')}
        >
          <PenLine aria-hidden="true" />
        </ToolbarButton>

        <ToolbarButton
          active={tool === 'eraser'}
          aria-label={tUi('ink.toolbar.eraser')}
          title={tUi('ink.toolbar.eraser')}
          aria-pressed={tool === 'eraser'}
          onclick={() => setTool('eraser')}
        >
          <Eraser aria-hidden="true" />
        </ToolbarButton>

        <ToolbarButton
          active={tool === 'lasso'}
          aria-label={tUi('ink.toolbar.lasso')}
          title={tUi('ink.toolbar.lasso')}
          aria-pressed={tool === 'lasso'}
          onclick={() => setTool('lasso')}
        >
          <LassoSelect aria-hidden="true" />
        </ToolbarButton>
      </div>

      <ToolbarSeparator />

      <!-- On a phone the menu hangs from the whole toolbar: from this button it
           would run past the window's edge. -->
      <div class="shrink-0 {dense ? 'relative' : ''}">
        <ToolbarButton
          bind:ref={styleMenuButton}
          wide
          active={toolbarMenuOpen === 'style'}
          aria-label={tUi('ink.toolbar.style')}
          title={tUi('ink.toolbar.style')}
          aria-haspopup="menu"
          aria-expanded={toolbarMenuOpen === 'style'}
          onclick={() => toggleToolbarMenu('style')}
        >
          <Palette aria-hidden="true" />
          <span class="grid h-5 w-8 place-items-center" aria-hidden="true">
            <span
              class="block w-7 rounded-full"
              style="height: {brushLineHeight}px; background-color: {colorHex};"
            ></span>
          </span>
          <span class="w-6 text-center text-xs tabular-nums">
            {brushSizeText}
          </span>
        </ToolbarButton>

        {#if toolbarMenuOpen === 'style'}
          <div
            bind:this={styleMenuEl}
            role="menu"
            class="absolute left-0 top-full z-50 mt-1 w-56 rounded-md border border-border bg-popover p-2 text-popover-foreground shadow-lg"
            aria-label={tUi('ink.toolbar.style')}
          >
            <div
              class="grid grid-cols-6 gap-1"
              role="group"
              aria-label={tUi('ink.toolbar.colorPresets')}
            >
              {#each INK_COLOR_SWATCHES as swatch, index (swatch)}
                {@const activeSwatch = colorArgb === colorHexToArgb(swatch)}
                <button
                  type="button"
                  role="menuitemradio"
                  class={`grid size-8 place-items-center rounded-md border border-border transition-colors hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring ${activeSwatch ? 'ring-2 ring-ring' : ''}`}
                  aria-label={`${tUi('ink.toolbar.colorPreset')} ${index + 1}`}
                  aria-checked={activeSwatch}
                  use:tooltip={`${tUi('ink.toolbar.colorPreset')} ${index + 1}`}
                  onclick={() => selectPresetColor(swatch)}
                >
                  <span
                    class="size-5 rounded-full border border-border-strong shadow-sm"
                    style="background-color: {swatch};"
                    aria-hidden="true"
                  ></span>
                </button>
              {/each}
            </div>

            <div
              class="mt-2 flex h-10 items-center gap-2 rounded-md px-2"
              aria-label={tUi('ink.toolbar.color')}
            >
              <label
                class="relative grid size-7 shrink-0 cursor-pointer place-items-center rounded-md border border-border bg-background shadow-sm focus-within:ring-2 focus-within:ring-ring"
                use:tooltip={tUi('ink.toolbar.color')}
              >
                <span
                  class="size-5 rounded-sm border border-black/15"
                  style="background-color: {colorHex};"
                  aria-hidden="true"
                ></span>
                <input
                  class="absolute inset-0 cursor-pointer opacity-0"
                  type="color"
                  aria-label={tUi('ink.toolbar.color')}
                  value={colorHex}
                  oninput={(e) => previewColor(e.currentTarget.value)}
                  onchange={(e) => commitColor(e.currentTarget.value)}
                  onblur={cancelColorPreview}
                />
              </label>
              <label class="min-w-0 flex-1">
                <span class="sr-only">{tUi('ink.toolbar.colorHex')}</span>
                <input
                  class="h-8 w-full rounded-md border border-input bg-background px-2 font-mono text-xs uppercase text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                  aria-label={tUi('ink.toolbar.colorHex')}
                  spellcheck="false"
                  maxlength="7"
                  value={colorInputText}
                  oninput={(e) => setColorInputText(e.currentTarget.value)}
                />
              </label>
            </div>

            <div
              class="mt-2 rounded-md px-2 py-1.5"
              aria-label={`${tUi('ink.toolbar.brushSize')}: ${brushSizeText}`}
              use:tooltip={`${tUi('ink.toolbar.brushSize')}: ${brushSizeText}`}
            >
              <div class="mb-1 flex items-center justify-between gap-3">
                <span class="text-xs text-muted-foreground">
                  {tUi('ink.toolbar.brushSize')}
                </span>
                <span class="text-xs font-medium tabular-nums">
                  {brushSizeText}
                </span>
              </div>
              <div class="flex items-center gap-2">
                <span
                  class="grid h-6 w-10 place-items-center"
                  aria-hidden="true"
                >
                  <span
                    class="block w-9 rounded-full"
                    style="height: {brushLineHeight}px; background-color: {colorHex};"
                  ></span>
                </span>
                <input
                  class="h-2 min-w-0 flex-1 accent-primary"
                  aria-label={tUi('ink.toolbar.brushSize')}
                  use:tooltip={tUi('ink.toolbar.brushSize')}
                  type="range"
                  min="0.5"
                  max="12"
                  step="0.5"
                  value={width}
                  oninput={(e) => setWidth(e.currentTarget.value)}
                />
              </div>
            </div>
          </div>
        {/if}
      </div>

      {#snippet laterTools()}
        <div class="flex shrink-0 items-center gap-0.5">
          <ToolbarButton
            aria-label={tUi('ink.toolbar.undo')}
            title={tUi('ink.toolbar.undo')}
            disabled={isTrashed || !doc || undoDepth === 0}
            onclick={undo}
          >
            <Undo2 aria-hidden="true" />
          </ToolbarButton>
          <ToolbarButton
            aria-label={tUi('ink.toolbar.redo')}
            title={tUi('ink.toolbar.redo')}
            disabled={isTrashed || !doc || redoDepth === 0}
            onclick={redo}
          >
            <Redo2 aria-hidden="true" />
          </ToolbarButton>
        </div>

        {#if hasSelection || hasSelectionClipboard}
          <ToolbarSeparator />
          <ToolbarCollapseWhenOverflow
            class="items-center gap-0.5"
            margin={6}
            expanded={selectionActionsExpanded}
            collapsed={selectionActionsCollapsed}
          />
        {/if}

        <div class="ml-auto flex shrink-0 items-center gap-0.5 pl-2">
          <ToolbarSeparator />
          <div class="relative shrink-0">
            <ToolbarButton
              bind:ref={settingsMenuButton}
              active={toolbarMenuOpen === 'settings'}
              aria-label={tUi('ink.toolbar.settings')}
              title={tUi('ink.toolbar.settings')}
              aria-haspopup="menu"
              aria-expanded={toolbarMenuOpen === 'settings'}
              onclick={() => toggleToolbarMenu('settings')}
            >
              <Settings2 aria-hidden="true" />
            </ToolbarButton>

            {#if toolbarMenuOpen === 'settings'}
              <div
                bind:this={settingsMenuEl}
                role="menu"
                class="absolute right-0 top-full z-50 mt-1 w-max min-w-52 rounded-md border border-border bg-popover p-1 text-popover-foreground shadow-lg"
                aria-label={tUi('ink.toolbar.settings')}
              >
                <button
                  type="button"
                  role="menuitem"
                  class="flex h-8 w-full items-center justify-between gap-3 rounded-sm px-2 text-left text-sm hover:bg-accent hover:text-accent-foreground"
                  use:tooltip={`${tUi('ink.toolbar.eraserMode')}: ${tValue('editor.ink.eraserMode', eraserMode)}`}
                  aria-label={`${tUi('ink.toolbar.eraserMode')}: ${tValue('editor.ink.eraserMode', eraserMode)}`}
                  onclick={cycleEraserMode}
                >
                  <span>{tUi('ink.toolbar.eraserMode')}</span>
                  <span
                    class="flex items-center gap-1.5 text-xs text-muted-foreground"
                  >
                    <span>{tValue('editor.ink.eraserMode', eraserMode)}</span>
                    {#if eraserMode === 'pixel'}
                      <CircleDashed class="size-4" aria-hidden="true" />
                    {:else}
                      <Eraser class="size-4" aria-hidden="true" />
                    {/if}
                  </span>
                </button>
                <button
                  type="button"
                  role="menuitemcheckbox"
                  class="flex h-8 w-full items-center justify-between gap-3 rounded-sm px-2 text-left text-sm hover:bg-accent hover:text-accent-foreground"
                  aria-checked={fingerDrawingAllowed}
                  use:tooltip={tUi('ink.toolbar.fingerDrawing')}
                  aria-label={tUi('ink.toolbar.fingerDrawing')}
                  onclick={toggleFingerDrawing}
                >
                  <span>{tUi('ink.toolbar.fingerDrawing')}</span>
                  <span class="flex items-center text-muted-foreground">
                    {#if fingerDrawingAllowed}
                      <Pointer class="size-4" aria-hidden="true" />
                    {:else}
                      <PointerOff class="size-4" aria-hidden="true" />
                    {/if}
                  </span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  class="flex h-8 w-full items-center justify-between gap-3 rounded-sm px-2 text-left text-sm hover:bg-accent hover:text-accent-foreground"
                  use:tooltip={`${tUi('ink.toolbar.pageTheme')}: ${tValue('editor.ink.pageTheme', pageThemeMode)}`}
                  aria-label={`${tUi('ink.toolbar.pageTheme')}: ${tValue('editor.ink.pageTheme', pageThemeMode)}`}
                  onclick={cyclePageTheme}
                >
                  <span>{tUi('ink.toolbar.pageTheme')}</span>
                  <span class="flex items-center text-muted-foreground">
                    {#if pageThemeMode === 'dark'}
                      <MoonStar class="size-4" aria-hidden="true" />
                    {:else if pageThemeMode === 'system'}
                      <Monitor class="size-4" aria-hidden="true" />
                    {:else}
                      <Sun class="size-4" aria-hidden="true" />
                    {/if}
                  </span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  class="flex h-8 w-full items-center justify-between gap-3 rounded-sm px-2 text-left text-sm hover:bg-accent hover:text-accent-foreground"
                  use:tooltip={`${tUi('ink.toolbar.pageBackground')}: ${tValue('editor.ink.pageBackground', pageBackground)}`}
                  aria-label={`${tUi('ink.toolbar.pageBackground')}: ${tValue('editor.ink.pageBackground', pageBackground)}`}
                  onclick={cyclePageBackground}
                >
                  <span>{tUi('ink.toolbar.pageBackground')}</span>
                  <span class="flex items-center text-muted-foreground">
                    {#if pageBackground === 'points'}
                      <Grip class="size-4" aria-hidden="true" />
                    {:else if pageBackground === 'lines'}
                      <AlignJustify class="size-4" aria-hidden="true" />
                    {:else if pageBackground === 'grid'}
                      <Grid3x3 class="size-4" aria-hidden="true" />
                    {:else}
                      <Square class="size-4" aria-hidden="true" />
                    {/if}
                  </span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  class="flex h-8 w-full items-center gap-2 rounded-sm px-2 text-left text-sm hover:bg-accent hover:text-accent-foreground"
                  onclick={() => {
                    toolbarMenuOpen = null;
                    recognizedTextOpen = true;
                  }}
                >
                  <ScanText class="size-4" aria-hidden="true" />
                  <span>{tUi('ink.recognizedText.title')}</span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  class="flex h-8 w-full items-center gap-2 rounded-sm px-2 text-left text-sm text-destructive hover:bg-destructive/10 disabled:pointer-events-none disabled:opacity-50"
                  disabled={isTrashed || strokeCount === 0}
                  onclick={() => {
                    toolbarMenuOpen = null;
                    void confirmClearCanvas();
                  }}
                >
                  <Shredder class="size-4" aria-hidden="true" />
                  <span>{clearButtonLabel}</span>
                </button>
              </div>
            {/if}
          </div>
        </div>
      {/snippet}
      {#if dense}
        <ToolbarSeparator />
        {@render laterTools()}
      {:else}
        <!-- Goes to a second row as a whole where the toolbar has no room. -->
        <div class="flex min-w-0 grow items-center gap-0.5">
          {@render laterTools()}
        </div>
      {/if}
    </div>
  </Toolbar>
{/snippet}

{#snippet pageSorterControl()}
  <ToolbarButton
    bind:ref={pageSorterButton}
    active={pageManagerOpen}
    aria-label={tUi('ink.pages.title')}
    title={tUi('ink.pages.title')}
    aria-expanded={pageManagerOpen}
    onclick={togglePageManager}
  >
    <PanelsTopLeft aria-hidden="true" />
  </ToolbarButton>
{/snippet}

<RecognizedTextSheet bind:open={recognizedTextOpen} {noteId} />

<div
  bind:this={hostEl}
  class="relative flex h-full w-full flex-col overflow-hidden bg-background"
>
  {#if mobileToolbar}
    <div
      bind:this={toolbarEl}
      class="pointer-events-auto absolute left-3 top-3 z-30 max-w-[calc(100%-4.5rem)]"
    >
      {@render inkToolbar(
        false,
        'rounded-md border border-border bg-background/95 shadow-sm backdrop-blur'
      )}
    </div>
    {#if allowPageEditing}
      <div
        class="absolute right-3 top-3 z-30 rounded-md border border-border bg-background/95 p-1 shadow-sm backdrop-blur"
      >
        {@render pageSorterControl()}
      </div>
    {/if}
  {:else}
    <div bind:this={toolbarEl} class="flex shrink-0 border-b border-border">
      <div class="min-w-0 flex-1">
        {@render inkToolbar(true, 'bg-background')}
      </div>
      {#if allowPageEditing}
        <div class="flex shrink-0 items-center border-l border-border px-1">
          {@render pageSorterControl()}
        </div>
      {/if}
    </div>
  {/if}

  {#if backgroundError}<p class="p-2 text-sm text-destructive" role="alert">
      {backgroundError}
    </p>{/if}
  {#if backgroundProgress}<p
      class="p-2 text-xs text-muted-foreground"
      role="status"
    >
      {backgroundProgress}
    </p>{/if}
  <div bind:this={canvasHostEl} class="relative min-h-0 flex-1">
    {#if pageManagerOpen && allowPageEditing}
      <InkPageManager
        {noteId}
        pages={documentPages}
        disabled={isTrashed || !doc}
        initialPageId={sorterPageId}
        {contentRevision}
        strokesForPage={(id) => doc?.pageStrokes(id) ?? []}
        onSelect={goToPage}
        onBlank={insertBlankPage}
        onMove={(id, to) => {
          if (doc && !isTrashed)
            applyDocumentMutation(doc.movePage(id, to).update);
        }}
        onDelete={(id) => {
          if (doc && !isTrashed)
            applyDocumentMutation(doc.deletePage(id).update);
        }}
        onImport={importBackgrounds}
        onClose={closePageManager}
      />
    {/if}
    <canvas
      bind:this={resizeSnapshotCanvasEl}
      aria-hidden="true"
      class="pointer-events-none absolute inset-0 z-0 block h-full w-full opacity-0 transition-opacity duration-75 {resizeSnapshotVisible
        ? 'opacity-100'
        : 'opacity-0'}"
    ></canvas>
    <canvas
      bind:this={canvasEl}
      class="relative z-10 block h-full w-full touch-none {canvasKeyboardFocus
        ? 'outline-2 -outline-offset-2 outline-ring'
        : 'outline-none'} {tool === 'eraser'
        ? 'cursor-none'
        : tool === 'pen'
          ? 'cursor-crosshair'
          : 'cursor-default'}"
      tabindex="0"
      aria-label={ariaLabel}
      onfocus={() => (canvasKeyboardFocus = !focusingCanvasFromPointer)}
      onblur={() => (canvasKeyboardFocus = false)}
      onpointerenter={handlePointerEnter}
      onpointerleave={handlePointerLeave}
      onpointerdown={handlePointerDown}
      onpointermove={handlePointerMove}
      onpointerup={handlePointerUp}
      onpointercancel={handlePointerCancel}
      onwheel={handleWheel}
    ></canvas>
  </div>

  {#if !mobileToolbar}
    <div
      class="absolute bottom-3 left-3 z-20"
      role="toolbar"
      aria-label={tUi('ink.toolbar.zoom')}
    >
      <ToolbarZoomControls
        bind:open={zoomMenuOpen}
        class="rounded-md border border-border bg-background/95 p-1 shadow-sm backdrop-blur"
        menuPlacement="above"
        label={inkZoomLabel}
        zoomOutLabel={tUi('ink.toolbar.zoomOut')}
        zoomInLabel={tUi('ink.toolbar.zoomIn')}
        zoomMenuLabel={tUi('ink.toolbar.zoom')}
        fitLabel={tUi('ink.toolbar.fitWidth')}
        fitActive={inkFitActive}
        zoomOptions={INK_QUICK_ZOOMS}
        selectedZoom={inkFitActive ? null : displayInkZoom(view.scale)}
        onZoomOut={() => zoomInkBy(1 / INK_ZOOM_STEP)}
        onZoomIn={() => zoomInkBy(INK_ZOOM_STEP)}
        onFit={setFitWidthZoom}
        onSelectZoom={setInkDisplayZoom}
      />
    </div>
  {/if}
</div>
