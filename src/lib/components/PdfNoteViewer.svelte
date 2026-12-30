<script lang="ts">
  import { captureBrowserAcknowledgement } from '$lib/browser/recovery';
  import { checkpointBrowserDocument } from '$lib/browser/document-recovery';
  import { sharedInkAnnotations } from '$lib/ink/pdf-annotations';
  import { useNavOverlay } from '$lib/mobile/state.svelte';
  import { InkDocument } from '$lib/ink/document';
  import { createPdfSearchController } from '$lib/pdf/search-controller';
  import { createSaveScheduler } from '$lib/editor/save-scheduler';
  import { createCollabSession } from '$lib/editor/collab-session';
  import { onDestroy, onMount, tick, untrack } from 'svelte';
  import { createHistoryCapture } from '$lib/history/capture-scheduler';
  import { loadPdfjs, loadPdfViewer } from '$lib/pdf/pdfjs';
  import {
    AlertCircle,
    ChevronLeft,
    ChevronRight,
    FileText,
    Highlighter,
    MessageSquarePlus,
    MessagesSquare,
    Palette,
    PanelLeft,
    PenLine,
    Redo2,
    Signature,
    SquareDashed,
    TextCursor,
    Trash2,
    Undo2
  } from '@lucide/svelte';
  import * as Y from 'yjs';
  import { Awareness } from 'y-protocols/awareness';
  import {
    Toolbar,
    ToolbarButton,
    ToolbarCollapseWhenOverflow,
    ToolbarScrollbar,
    ToolbarSeparator,
    ToolbarZoomControls
  } from '$lib/components/ui/toolbar';
  import {
    etebaseSession,
    fetchAssetBytes,
    getRoomSocketUrl,
    loadNote,
    onSessionChange,
    pdfNoteNeedsText,
    saveNote as apiSaveNote,
    setPdfText
  } from '$lib/api';
  import { listen, TauriEventName } from '$lib/api/events';
  import { takeInSaved, type StoredRevision } from '$lib/notes/remote-change';
  import { deferWhileHidden } from '$lib/defer-while-hidden';
  import { openExternalUrl } from '$lib/api/external-url';
  import { extractTextFromDocument } from '$lib/pdf/extract-text';
  import { otherPeerCount } from '$lib/editor/awareness-presence';
  import { pickCursorColor } from '$lib/editor/cursor-color';
  import {
    PAGE_SCROLL_PADDING_Y,
    PAGE_SCROLLER_CLASS,
    PAGE_SCROLLER_SCROLLBAR_CLASS,
    PAGE_SURFACE_CLASS
  } from '$lib/layout/page-layout';
  import { tabMemory } from '$lib/layout/tab-memory';
  import PageOverlayScrollbar from '$lib/layout/page-overlay-scrollbar.svelte';
  import { getSettingValue } from '$lib/settings/store.svelte';
  import { prefersReducedMotion } from '$lib/reduce-motion.svelte';
  import LoadingCover from './LoadingCover.svelte';
  import { waitSign } from '$lib/wait-sign.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { exportAnnotatedPdfNote } from '$lib/note-exporters/pdf';
  import FindBar from '$lib/components/FindBar.svelte';
  import CommentsSidebar from '$lib/pdf/CommentsSidebar.svelte';
  import PdfNavigatorSidebar from '$lib/pdf/PdfNavigatorSidebar.svelte';
  import PdfAnnotationMenu from '$lib/pdf/PdfAnnotationMenu.svelte';
  import PdfSelectionMenu from '$lib/pdf/PdfSelectionMenu.svelte';
  import SignaturePadDialog from '$lib/pdf/SignaturePadDialog.svelte';
  import SignatureImportDialog from '$lib/pdf/SignatureImportDialog.svelte';
  import SignaturePicker from '$lib/pdf/SignaturePicker.svelte';
  import {
    loadFlatOutline,
    resolveDestinationPageIndex,
    type FlatOutlineItem
  } from '$lib/pdf/outline';
  import { type PdfSearchMatch } from '$lib/pdf/pdf-text-index';
  import {
    signatureLibrary,
    ensureSignaturesLoaded,
    refreshSignatures,
    addSignature,
    removeSignature
  } from '$lib/stores/signatures.svelte';
  import { translateRect, translateStroke } from '$lib/pdf/stroke-utils';
  import {
    PDF_ANNOTATIONS_MAP,
    PDF_FORM_VALUES_MAP,
    type PdfAnnotation,
    type PdfFormValue,
    type PdfAnnotationType,
    type PdfRect,
    type PdfSignatureSnapshot
  } from '$lib/pdf/types';
  import { CollabProvider } from '$lib/sync/collab-provider';
  import { markNoteSaved, tree } from '$lib/stores/tree.svelte';
  import { registerNoteHistory } from '$lib/stores/note-history-bridge.svelte';
  import {
    parseHistorySnapshot,
    serializeYjsSnapshot
  } from '$lib/history/snapshot';
  import {
    clearNoteStatus,
    setNoteStatus
  } from '$lib/stores/note-status.svelte';
  import {
    registerEditor,
    unregisterEditor,
    SEARCH_ACTIVE_NOTE_COMMAND,
    APP_REDO_COMMAND,
    APP_UNDO_COMMAND,
    type EditorListener
  } from '$lib/hotkeys/bus.svelte';
  import {
    ANNOTATION_COLORS,
    buildPdfAnnotation,
    clonePdfFormValue,
    COMMENT_COLOR,
    fitWidthScale,
    HIGHLIGHT_COLOR,
    HISTORY_RESTORE_ORIGIN,
    INK_COLOR,
    isCommentLikeAnnotation,
    LOCAL_ORIGIN,
    pageFitsViewport,
    pdfAssetIdFromBody,
    PDF_PAGE_COLUMN_CLASS,
    QUICK_ZOOMS,
    SEARCH_DEBOUNCE_MS,
    SIGNATURE_COLOR,
    type PageSize,
    type PdfAnnotationStorage,
    type PdfDocument,
    type PdfJs,
    type PdfTool,
    type PdfViewport,
    type PdfViewer,
    type ZoomMode,
    ZOOM_STEP
  } from '$lib/pdf/viewer-helpers';
  import { createPageRenderer } from '$lib/pdf/page-render';
  import { createPageRenderWindow } from '$lib/pdf/page-render-window';
  import { createViewerZoom } from '$lib/pdf/viewer-zoom';
  import { isMobile } from '$lib/platform';
  import { alert } from './confirm-dialog.svelte';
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

  interface Props {
    noteId: string;
    onHandwriting?: () => void;
    /** A sync brought the PDF, which was not here when this opened. */
    onFileArrived?: () => void;
  }
  let { noteId, onHandwriting, onFileArrived }: Props = $props();
  const memory = tabMemory();

  const historyCapture = createHistoryCapture({
    noteId: () => noteId,
    label: 'PdfNoteViewer',
    isTrashed: () => isTrashed,
    isReady: () => yDoc !== null,
    mode: 'debounce',
    snapshotNowRequiresDirty: true
  });

  let hostEl = $state<HTMLDivElement | null>(null);
  let container = $state<HTMLDivElement | null>(null);
  const reduceMotion = $derived(prefersReducedMotion());
  let pdfDoc = $state<PdfDocument | null>(null);
  let loadingTask: ReturnType<PdfJs['getDocument']> | null = null;
  let destroyed = false;
  let pageNumbers = $state<number[]>([]);
  let loading = $state(true);
  const loadingSign = waitSign(() => loading);
  let error = $state<string | null>(null);
  let renderVersion = $state(0);
  let renderVersionCounter = 0;
  let zoom = $state(1);
  let zoomMode = $state<ZoomMode>('fixed');
  let firstPageWidth = $state(0);
  let zoomMenuOpen = $state(false);
  // Color palette popup, shown when the inline swatch row is collapsed
  // (toolbar too narrow) — see ToolbarCollapseWhenOverflow below.
  let colorMenuOpen = $state(false);
  let colorMenuButton = $state<HTMLButtonElement | null>(null);
  let colorMenuEl = $state<HTMLDivElement | null>(null);
  // Live width of the right-aligned page-nav group; reserved as overflow
  // margin so the swatches collapse before they crowd the page controls.
  let pageNavWidth = $state(0);
  // The scrollable toolbar row, driving the custom ToolbarScrollbar below it.
  let toolbarScrollEl = $state<HTMLDivElement | null>(null);
  let annotationVersion = $state(0);
  let annotations = $state<PdfAnnotation[]>([]);
  let activeTool = $state<PdfTool>('select');
  // When on, the highlight/comment tools draw a freeform rectangle (for
  // figures / scanned pages with no text); when off they're text-aware
  // and act on the text selection.
  let areaMode = $state(false);
  let commentsSidebarOpen = $state(false);
  let selectedAnnotationId = $state<string | null>(null);
  // Etebase username stamped on annotations this user creates; the
  // sidebar shows it as the author (and "You" when it's the local user).
  let localAuthorId = $state('local');
  // Id of a just-created comment whose editor should grab focus once the
  // sidebar renders it (replaces the old window.prompt flow).
  let commentDraftFocusId = $state<string | null>(null);
  // Per-tool colour for new annotations.
  let highlightColor = $state(HIGHLIGHT_COLOR);
  let inkColor = $state(INK_COLOR);
  let undoManager: Y.UndoManager | null = null;
  let releaseUndo: (() => void) | null = null;
  let canUndo = $state(false);
  let canRedo = $state(false);
  // Floating bubble for text-aware highlight/comment on a text selection.
  let selectionMenu = $state<{ x: number; y: number } | null>(null);
  // Action popup for the currently-selected annotation (add comment /
  // colour / delete), positioned above it in client coords.
  let annotationMenu = $state<{ x: number; y: number } | null>(null);
  // Latest rendered viewport per page, so selection client-rects can be
  // converted back into PDF user space. Updated in the render action.
  const pageViewports = new Map<number, PdfViewport>();
  // The signature library is shared across all open viewers (see
  // stores/signatures.svelte), so adding/removing one here updates a second
  // PDF open side by side. activeSignatureId stays per-viewer — each document
  // can have a different signature armed.
  const savedSignatures = $derived(signatureLibrary.signatures);
  let activeSignatureId = $state<string | null>(null);
  let signatureDialogOpen = $state(false);
  let signatureImportOpen = $state(false);
  let signaturePickerOpen = $state(false);
  useNavOverlay(
    () => zoomMenuOpen,
    () => (zoomMenuOpen = false)
  );
  useNavOverlay(
    () => signaturePickerOpen,
    () => (signaturePickerOpen = false)
  );
  let signatureButton = $state<HTMLButtonElement | null>(null);
  let savingState = $state<'idle' | 'pending' | 'saving' | 'saved' | 'error'>(
    'idle'
  );
  const isTrashed = $derived.by(() => {
    if (!tree.ready) return false;
    return !tree.isLive(noteId);
  });
  let collabConfigured = $state(false);
  let collabOnline = $state(false);
  let activePageNumber = $state(1);
  let pageInputValue = $state('1');
  let pageInputFocused = false;
  let navigatorOpen = $state(false);
  let outline = $state<FlatOutlineItem[]>([]);
  let searchOpen = $state(false);
  let searchQuery = $state('');
  let searchBusy = $state(false);
  let searchMatches = $state.raw<PdfSearchMatch[]>([]);
  let activeMatchIndex = $state(0);
  // Bumped to re-run the per-page overlay pass when search results change.
  let searchVersion = $state(0);
  let searchBar = $state<{ focus: () => void } | null>(null);
  // Plain (non-reactive) lookups read imperatively inside the render
  // action. `searchMatchesByPage` indexes matches by 0-based page;
  // `activeSearchMatchId` flags the currently-focused hit.
  const searchMatchesByPage = new Map<number, PdfSearchMatch[]>();
  let activeSearchMatchId: string | null = null;
  let pdfjsLib: PdfJs | null = null;
  let pdfViewerLib: PdfViewer | null = null;
  let yDoc: Y.Doc | null = null;
  let awareness: Awareness | null = null;
  let annotationsMap: Y.Map<PdfAnnotation> | null = null;
  let formValuesMap: Y.Map<PdfFormValue> | null = null;
  let yDocUpdateHandler:
    | ((update: Uint8Array, origin: unknown) => void)
    | null = null;
  /** Origin of a pulled state merged into the open doc. */
  const PULLED_ORIGIN = Symbol('mindstream:pdf-pulled');
  let formValuesObserver:
    | ((event: Y.YMapEvent<PdfFormValue>, transaction: Y.Transaction) => void)
    | null = null;
  let suppressFormStorageSync = false;
  let pdfFieldObjectsPromise: ReturnType<
    PdfDocument['getFieldObjects']
  > | null = null;
  let saveReady = false;
  let restoringHistorySnapshot = false;
  let unregisterHistory: (() => void) | null = null;
  let unsubSync: (() => void) | null = null;
  const signatureRefresh = deferWhileHidden(() => void refreshSignatures());
  let unsubSession: (() => void) | null = null;
  let editorListener: EditorListener | null = null;
  let resizeObserver: ResizeObserver | null = null;
  let pageSizes = $state<PageSize[]>([]);
  let renderWindowVersion = $state(0);
  const pageWindow = createPageRenderWindow({
    getActivePage: () => activePageNumber,
    setActivePage: (page) => {
      activePageNumber = page;
    },
    getJumpedToPage: () => viewerZoom.jumpedToPage(),
    ensurePageSize,
    onChange: () => {
      untrack(() => {
        renderWindowVersion += 1;
      });
    }
  });
  // Reactive container width drives the fit-width placeholder sizing. The
  // resizeObserver below pushes updates into it.
  let containerWidth = $state(0);
  // Tracks whether the post-create push has landed so we can re-init
  // the collab provider once the note becomes joinable. Mirrors the
  // pattern used in NoteEditor.svelte.
  let lastSeenPushed = false;
  let collabReady = false;

  $effect(() => {
    setNoteStatus(noteId, {
      collabConfigured,
      collabOnline,
      savingState: error || loading ? 'idle' : savingState,
      isTrashed,
      // View-only share scope isn't enforced in the PDF viewer yet.
      readOnly: false
    });
  });

  function bumpRenderVersion() {
    renderVersionCounter += 1;
    renderVersion = renderVersionCounter;
  }

  function appendSignature(signature: PdfSignatureSnapshot) {
    // Update the shared library (optimistic) + persist. Every open viewer's
    // savedSignatures reflects it via the shared store.
    void addSignature(signature);
    activeSignatureId = signature.id;
  }

  function deleteSignature(id: string) {
    void removeSignature(id);
    // activeSignatureId validity is reconciled by the effect below; here we
    // only handle the picker/tool side-effects of an empty library.
    if (savedSignatures.length === 0) {
      signaturePickerOpen = false;
      if (activeTool === 'signature') activeTool = 'select';
    }
  }

  // Keep this viewer's armed signature valid as the shared library changes —
  // another viewer (or a remote sync) may have added the first signature or
  // removed the one this viewer had selected. Converges in one extra run: the
  // writes are guarded so a valid selection is left untouched.
  $effect(() => {
    if (savedSignatures.length === 0) {
      if (activeSignatureId !== null) activeSignatureId = null;
      return;
    }
    if (
      !activeSignatureId ||
      !savedSignatures.some((sig) => sig.id === activeSignatureId)
    ) {
      activeSignatureId = savedSignatures[0].id;
    }
  });

  function selectSignature(id: string) {
    activeSignatureId = id;
    signaturePickerOpen = false;
  }

  function getActiveSignature(): PdfSignatureSnapshot | null {
    if (savedSignatures.length === 0) return null;
    return (
      savedSignatures.find((sig) => sig.id === activeSignatureId) ??
      savedSignatures[0]
    );
  }

  function openSignaturePad() {
    signaturePickerOpen = false;
    signatureImportOpen = false;
    signatureDialogOpen = true;
  }

  function openSignatureImport() {
    signaturePickerOpen = false;
    signatureDialogOpen = false;
    signatureImportOpen = true;
  }

  function handleSignatureSaved(signature: PdfSignatureSnapshot) {
    appendSignature(signature);
    signatureDialogOpen = false;
    signatureImportOpen = false;
    activeTool = 'signature';
  }

  function handleSignatureCancelled() {
    signatureDialogOpen = false;
    signatureImportOpen = false;
    if (savedSignatures.length === 0) activeTool = 'select';
  }

  // Run a local annotation mutation inside a tagged transaction so the
  // UndoManager records it (and only it). Falls back to a bare call
  // before the Y.Doc exists.
  function runLocal(fn: () => void) {
    if (yDoc) yDoc.transact(fn, LOCAL_ORIGIN);
    else fn();
  }

  function applyStoredFormValuesToPdfStorage() {
    if (!pdfDoc || !formValuesMap) return;
    const storage = pdfDoc.annotationStorage;
    suppressFormStorageSync = true;
    try {
      for (const [id, value] of formValuesMap) {
        storage.setValue(id, clonePdfFormValue(value) ?? value);
      }
    } finally {
      suppressFormStorageSync = false;
    }
  }

  function installPdfFormStorageSync(doc: PdfDocument) {
    const storage = doc.annotationStorage as PdfAnnotationStorage & {
      __mindstreamFormSyncInstalled?: boolean;
    };
    if (storage.__mindstreamFormSyncInstalled) return;
    storage.__mindstreamFormSyncInstalled = true;
    const setValue = storage.setValue.bind(storage);
    storage.setValue = (key: string, value: object) => {
      setValue(key, value);
      if (suppressFormStorageSync || !formValuesMap) return;
      const stored = clonePdfFormValue(value);
      if (!stored) return;
      runLocal(() => {
        formValuesMap?.set(key, stored);
      });
    };
  }

  function createAnnotation(
    type: PdfAnnotationType,
    pageIndex: number,
    rect: PdfRect | PdfRect[],
    body?: string,
    extras: Partial<Pick<PdfAnnotation, 'strokes' | 'signature'>> = {}
  ): string | null {
    const map = annotationsMap;
    if (!map || isTrashed) return null;
    const now = new Date().toISOString();
    const id = crypto.randomUUID();
    runLocal(() => {
      map.set(
        id,
        buildPdfAnnotation({
          id,
          type,
          pageIndex,
          color:
            type === 'highlight'
              ? highlightColor
              : type === 'comment'
                ? COMMENT_COLOR
                : type === 'ink'
                  ? inkColor
                  : SIGNATURE_COLOR,
          authorId: localAuthorId,
          now,
          rect,
          body,
          extras
        })
      );
    });
    selectedAnnotationId = id;
    if (type === 'comment') {
      commentsSidebarOpen = true;
      commentDraftFocusId = id;
    }
    return id;
  }

  function deleteAnnotation(id: string) {
    if (isTrashed) return;
    runLocal(() => annotationsMap?.delete(id));
    if (selectedAnnotationId === id) selectedAnnotationId = null;
  }

  function updateAnnotation(id: string, patch: Partial<PdfAnnotation>) {
    const map = annotationsMap;
    if (isTrashed || !map) return;
    const existing = map.get(id);
    if (!existing) return;
    runLocal(() => {
      map.set(id, {
        ...existing,
        ...patch,
        updatedAt: new Date().toISOString()
      });
    });
  }

  /** Shift an ink/signature annotation by a PDF-space delta (drag to move). */
  function moveAnnotation(id: string, dx: number, dy: number) {
    const map = annotationsMap;
    if (isTrashed || !map || (dx === 0 && dy === 0)) return;
    const existing = map.get(id);
    if (!existing) return;
    const rects = existing.rects.map((rect) => translateRect(rect, dx, dy));
    const strokes = existing.strokes?.map((stroke) =>
      translateStroke(stroke, dx, dy)
    );
    runLocal(() => {
      map.set(id, {
        ...existing,
        rects,
        ...(strokes ? { strokes } : {}),
        updatedAt: new Date().toISOString()
      });
    });
    selectedAnnotationId = id;
  }

  function undo() {
    undoManager?.undo();
  }

  function redo() {
    undoManager?.redo();
  }

  // The colour the active drawing tool paints with; the swatch row binds
  // to this and writes back through setActiveColor.
  const activeColor = $derived(
    activeTool === 'pen' ? inkColor : highlightColor
  );

  function setActiveColor(color: string) {
    if (activeTool === 'pen') inkColor = color;
    else highlightColor = color;
  }

  // Dismiss the collapsed colour-palette popup on outside click / Escape.
  $effect(() => {
    if (!colorMenuOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (colorMenuEl?.contains(target)) return;
      if (colorMenuButton?.contains(target)) return;
      colorMenuOpen = false;
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') colorMenuOpen = false;
    };
    queueMicrotask(() => window.addEventListener('pointerdown', onPointerDown));
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('pointerdown', onPointerDown);
      window.removeEventListener('keydown', onKey);
    };
  });

  // Close the palette popup whenever the active tool changes (it may no
  // longer be a colourable tool, and the swatches now target the new tool).
  $effect(() => {
    void activeTool;
    colorMenuOpen = false;
  });

  // When the toolbar overflows (controls already collapsed but still too
  // wide), it scrolls horizontally. The scrollbar is hidden, so translate a
  // vertical wheel into horizontal scroll for plain-mouse users.
  function handleToolbarWheel(event: WheelEvent) {
    const el = event.currentTarget as HTMLElement;
    if (el.scrollWidth <= el.clientWidth) return;
    const delta = event.deltaY !== 0 ? event.deltaY : event.deltaX;
    if (delta === 0) return;
    el.scrollLeft += delta;
    event.preventDefault();
  }

  // --- Text selection → text-aware highlight / comment ----------------------

  type PdfSelection = {
    range: Range;
    pageEl: HTMLElement;
    pageNumber: number;
    viewport: PdfViewport;
  };

  /** Resolve the current DOM selection to the PDF page it sits in, or
   *  null when there's no usable text selection inside a rendered page. */
  function readPdfSelection(): PdfSelection | null {
    if (!container) return null;
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || sel.rangeCount === 0) return null;
    const range = sel.getRangeAt(0);
    const node = range.commonAncestorContainer;
    const el =
      node.nodeType === Node.TEXT_NODE
        ? node.parentElement
        : (node as Element | null);
    if (!el || !container.contains(el)) return null;
    // Scope to our wrapper <figure>: pdf.js also stamps data-page-number
    // on its inner `.page` div, so a bare [data-page-number] would match
    // that instead and the `.page` lookup below would then fail.
    const figure = el.closest<HTMLElement>('figure[data-page-number]');
    const pageEl = figure?.querySelector<HTMLElement>('.page') ?? null;
    if (!figure || !pageEl) return null;
    if (!rangeIntersectsElement(range, pageEl)) return null;
    const pageNumber = Number(figure.dataset.pageNumber);
    const viewport = pageViewports.get(pageNumber);
    if (!Number.isFinite(pageNumber) || !viewport) return null;
    return { range, pageEl, pageNumber, viewport };
  }

  function rangeIntersectsElement(range: Range, element: HTMLElement): boolean {
    try {
      return range.intersectsNode(element);
    } catch {
      return false;
    }
  }

  function selectionClientRectsOnPage(selection: PdfSelection): DOMRect[] {
    const { range, pageEl } = selection;
    const pageRect = pageEl.getBoundingClientRect();
    return Array.from(range.getClientRects()).filter((cr) => {
      if (cr.width < 1 || cr.height < 1) return false;
      if (cr.right <= pageRect.left || cr.left >= pageRect.right) return false;
      if (cr.bottom <= pageRect.top || cr.top >= pageRect.bottom) return false;
      return true;
    });
  }

  /** Convert the selection's per-line client rects into PDF user-space
   *  rects, clipped to the owning page so a spill onto the next page
   *  doesn't produce mis-placed quads. */
  function selectionRectsToPdf(selection: PdfSelection): PdfRect[] {
    const { pageEl, viewport } = selection;
    const pageRect = pageEl.getBoundingClientRect();
    const rects: PdfRect[] = [];
    for (const cr of selectionClientRectsOnPage(selection)) {
      const left = Math.max(pageRect.left, cr.left);
      const top = Math.max(pageRect.top, cr.top);
      const right = Math.min(pageRect.right, cr.right);
      const bottom = Math.min(pageRect.bottom, cr.bottom);
      const [x1, y1] = viewport.convertToPdfPoint(
        left - pageRect.left,
        top - pageRect.top
      );
      const [x2, y2] = viewport.convertToPdfPoint(
        right - pageRect.left,
        bottom - pageRect.top
      );
      rects.push({
        x: Math.min(x1, x2),
        y: Math.min(y1, y2),
        width: Math.abs(x2 - x1),
        height: Math.abs(y2 - y1)
      });
    }
    return rects;
  }

  function refreshSelectionMenu() {
    if (activeTool !== 'select' || isTrashed) {
      selectionMenu = null;
      return;
    }
    const selection = readPdfSelection();
    if (!selection) {
      selectionMenu = null;
      return;
    }
    const pageRects = selectionClientRectsOnPage(selection);
    if (pageRects.length === 0) {
      selectionMenu = null;
      return;
    }
    const left = Math.min(...pageRects.map((rect) => rect.left));
    const right = Math.max(...pageRects.map((rect) => rect.right));
    const top = Math.min(...pageRects.map((rect) => rect.top));
    const centerX = Math.min(
      window.innerWidth - 60,
      Math.max(60, left + (right - left) / 2)
    );
    selectionMenu = { x: centerX, y: top };
  }

  function clearSelectionMenu() {
    selectionMenu = null;
  }

  function endSelectionAction() {
    window.getSelection()?.removeAllRanges();
    selectionMenu = null;
  }

  function highlightSelection() {
    const selection = readPdfSelection();
    if (!selection || isTrashed) {
      endSelectionAction();
      return;
    }
    const rects = selectionRectsToPdf(selection);
    if (rects.length > 0) {
      createAnnotation('highlight', selection.pageNumber - 1, rects);
    }
    endSelectionAction();
  }

  function commentSelection() {
    const selection = readPdfSelection();
    if (!selection || isTrashed) {
      endSelectionAction();
      return;
    }
    const rects = selectionRectsToPdf(selection);
    if (rects.length > 0) {
      // A highlight carrying a body reads as a comment everywhere (sidebar,
      // export), so a text comment is a highlight anchored to the selection
      // with an empty, focus-ready body.
      const id = createAnnotation(
        'highlight',
        selection.pageNumber - 1,
        rects,
        ''
      );
      if (id) {
        commentsSidebarOpen = true;
        commentDraftFocusId = id;
      }
    }
    endSelectionAction();
  }

  // Whether the active highlight/comment tool acts on the text selection
  // (Acrobat-style text-aware tool) rather than drawing an area box.
  const textToolActive = $derived(
    !areaMode && (activeTool === 'highlight' || activeTool === 'comment')
  );

  // Track the live selection. In select mode we surface the bubble above
  // it; with a text-aware tool active we instead apply that tool's
  // annotation directly when the drag/keyboard selection ends.
  // selectionchange covers mouse, touch and keyboard; scroll/resize hide
  // the bubble since its fixed position would otherwise go stale.
  $effect(() => {
    if (!container) return;
    const scrollEl = container;
    let raf = 0;
    const schedule = () => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(refreshSelectionMenu);
    };
    const onPointerUp = () => {
      if (textToolActive && !isTrashed) {
        // Defer a frame so the selection has finalised, then apply.
        requestAnimationFrame(() => {
          if (activeTool === 'highlight') highlightSelection();
          else if (activeTool === 'comment') commentSelection();
        });
        return;
      }
      schedule();
    };
    document.addEventListener('selectionchange', schedule);
    scrollEl.addEventListener('pointerup', onPointerUp);
    scrollEl.addEventListener('scroll', clearSelectionMenu, { passive: true });
    window.addEventListener('resize', clearSelectionMenu);
    return () => {
      cancelAnimationFrame(raf);
      document.removeEventListener('selectionchange', schedule);
      scrollEl.removeEventListener('pointerup', onPointerUp);
      scrollEl.removeEventListener('scroll', clearSelectionMenu);
      window.removeEventListener('resize', clearSelectionMenu);
    };
  });

  // --- Selected-annotation action popup -------------------------------------

  const selectedAnnotation = $derived(
    selectedAnnotationId
      ? (annotations.find((a) => a.id === selectedAnnotationId) ?? null)
      : null
  );

  /** Position the action popup above the selected annotation, in client
   *  coords, or hide it when the annotation is unrendered / scrolled out
   *  of the viewport. */
  function updateAnnotationMenu() {
    const ann = selectedAnnotation;
    if (!ann || isTrashed || !container) {
      annotationMenu = null;
      return;
    }
    const pageNum = ann.pageIndex + 1;
    const figure = container.querySelector<HTMLElement>(
      `figure[data-page-number="${pageNum}"]`
    );
    const pageEl = figure?.querySelector<HTMLElement>('.page') ?? null;
    const viewport = pageViewports.get(pageNum);
    if (!pageEl || !viewport) {
      annotationMenu = null;
      return;
    }
    const pageRect = pageEl.getBoundingClientRect();
    let minTop = Infinity;
    let maxBottom = -Infinity;
    let minLeft = Infinity;
    let maxRight = -Infinity;
    for (const rect of ann.rects) {
      const [x1, y1] = viewport.convertToViewportPoint(rect.x, rect.y);
      const [x2, y2] = viewport.convertToViewportPoint(
        rect.x + rect.width,
        rect.y + rect.height
      );
      minTop = Math.min(minTop, y1, y2);
      maxBottom = Math.max(maxBottom, y1, y2);
      minLeft = Math.min(minLeft, x1, x2);
      maxRight = Math.max(maxRight, x1, x2);
    }
    if (!Number.isFinite(minTop)) {
      annotationMenu = null;
      return;
    }
    const cont = container.getBoundingClientRect();
    const topClient = pageRect.top + minTop;
    const bottomClient = pageRect.top + maxBottom;
    // Hide when the annotation is fully outside the scroll viewport.
    if (bottomClient < cont.top || topClient > cont.bottom) {
      annotationMenu = null;
      return;
    }
    // Clamp so the bubble (drawn above `y`) stays inside the viewport.
    const y = Math.max(topClient, cont.top + 52);
    const centerClient = pageRect.left + (minLeft + maxRight) / 2;
    const x = Math.min(window.innerWidth - 90, Math.max(90, centerClient));
    annotationMenu = { x, y };
  }

  // Recompute when the selection, geometry (zoom), or annotation set
  // changes — deferred a frame so the page layout has settled first.
  $effect(() => {
    void selectedAnnotationId;
    void annotationVersion;
    void renderVersion;
    void zoom;
    void zoomMode;
    void containerWidth;
    const id = requestAnimationFrame(updateAnnotationMenu);
    return () => cancelAnimationFrame(id);
  });

  // Follow the annotation as the page scrolls (the popup is viewport-fixed).
  $effect(() => {
    if (!container) return;
    const scrollEl = container;
    let raf = 0;
    const onScroll = () => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(updateAnnotationMenu);
    };
    scrollEl.addEventListener('scroll', onScroll, { passive: true });
    window.addEventListener('resize', onScroll);
    return () => {
      cancelAnimationFrame(raf);
      scrollEl.removeEventListener('scroll', onScroll);
      window.removeEventListener('resize', onScroll);
    };
  });

  // Clicking anywhere that isn't an annotation, its action popup, the
  // selection bubble, or a sidebar clears the selection (hiding the
  // popup). Annotation nodes also stopPropagation on pointerdown, so
  // selecting one never trips this; the closest() check is a backstop.
  $effect(() => {
    const onPointerDown = (event: PointerEvent) => {
      if (!selectedAnnotationId) return;
      const target = event.target;
      if (
        target instanceof Element &&
        target.closest(
          '.pdf-app-annotation, .pdf-annotation-menu, .pdf-selection-menu, aside'
        )
      ) {
        return;
      }
      selectedAnnotationId = null;
    };
    document.addEventListener('pointerdown', onPointerDown);
    return () => document.removeEventListener('pointerdown', onPointerDown);
  });

  function addCommentToSelected() {
    const ann = selectedAnnotation;
    if (!ann || isTrashed) return;
    // Give the highlight an (empty) body so it reads as a comment, then
    // open the sidebar focused on it.
    updateAnnotation(ann.id, { body: ann.body ?? '' });
    commentsSidebarOpen = true;
    commentDraftFocusId = ann.id;
  }

  function recolorSelected(color: string) {
    const ann = selectedAnnotation;
    if (!ann || isTrashed) return;
    updateAnnotation(ann.id, { color });
  }

  function deleteSelectedAnnotation() {
    if (selectedAnnotationId) deleteAnnotation(selectedAnnotationId);
  }

  function selectAnnotation(id: string | null) {
    if (id?.startsWith('shared:') && onHandwriting) {
      onHandwriting();
      return;
    }
    selectedAnnotationId = id;
    const annotation = id ? annotationsMap?.get(id) : null;
    if (annotation && isCommentLikeAnnotation(annotation)) {
      commentsSidebarOpen = true;
    }
  }

  function jumpToAnnotation(id: string) {
    selectAnnotation(id);
    const annotation = annotations.find((a) => a.id === id);
    if (annotation)
      revealOnPage(
        annotation.pageIndex + 1,
        `[data-annotation-id="${CSS.escape(id)}"]`,
        'center'
      );
  }

  function syncAnnotationsFromYDoc() {
    annotations = [
      ...Array.from(annotationsMap?.values() ?? []),
      ...(yDoc ? sharedInkAnnotations(Y.encodeStateAsUpdate(yDoc)) : [])
    ].sort((a, b) => a.createdAt.localeCompare(b.createdAt));
    annotationVersion += 1;
  }

  // --- Page navigation ------------------------------------------------------

  // A smooth scroll takes over a second however far it goes, and draws pages
  // on its way. Past this distance a jump goes at once.
  const SMOOTH_SCROLL_PAGES = 3;
  // Pages measured above a jump, so that scrolling up from there moves over
  // pages that no longer change size.
  const MEASURED_PAGES_ABOVE = 15;
  let jumpToken = 0;
  let searchJump = 0;
  // What to centre once the page jumped to for it is drawn.
  let awaitedReveal: (() => void) | null = null;

  function newJump(): number {
    viewerZoom.letGo();
    return endJump();
  }

  /** Stop a jump under way, and leave the view where it is. */
  function endJump(): number {
    awaitedReveal = null;
    return ++jumpToken;
  }

  function scrollBehaviorTo(pageNumber: number): ScrollBehavior {
    const distance = Math.abs(pageNumber - activePageNumber);
    return reduceMotion || distance > SMOOTH_SCROLL_PAGES ? 'auto' : 'smooth';
  }

  async function scrollToPage(pageNumber: number) {
    const total = pageNumbers.length;
    if (total === 0) return;
    const token = newJump();
    const target = Math.min(total, Math.max(1, pageNumber));
    if (scrollBehaviorTo(target) === 'auto') {
      jumpToPage(target);
      return;
    }
    // A size that arrives above the view would move the target of a smooth
    // scroll under way.
    await measurePages(
      Math.min(target, activePageNumber),
      Math.max(target, activePageNumber)
    );
    if (token !== jumpToken) return;
    const figure = container?.querySelector<HTMLElement>(
      `figure[data-page-number="${target}"]`
    );
    if (!figure || !container) return;
    const top = Math.min(
      container.scrollTop +
        figure.getBoundingClientRect().top -
        container.getBoundingClientRect().top -
        PAGE_SCROLL_PADDING_Y,
      container.scrollHeight - container.clientHeight
    );
    if (Math.abs(top - container.scrollTop) < 1) {
      jumpToPage(target);
      return;
    }
    // Center the target page horizontally in the same animation. Doing it
    // here (rather than letting the activePageNumber effect react) keeps a
    // single uninterrupted smooth scroll — separate scrollLeft writes would
    // abort it.
    const left = targetScrollLeftForPage(target);
    container.scrollTo({
      top,
      left: left ?? container.scrollLeft,
      behavior: 'smooth'
    });
    // Don't set activePageNumber eagerly. The IntersectionObserver advances it
    // as the smooth scroll progresses; eagerly jumping it to the target made
    // the indicator flick to the destination, snap back to the current page
    // for the duration of the animation, then land on the destination again.
  }

  function jumpToPage(pageNumber: number) {
    const before = container?.scrollTop;
    viewerZoom.jumpToPage(pageNumber);
    // At the end of the document several pages share one scroll position, and
    // the IntersectionObserver has nothing to report between them.
    if (container && container.scrollTop === before)
      activePageNumber = pageNumber;
  }

  /** Centre something drawn on a page, going to the page first if need be. */
  function revealOnPage(
    pageNumber: number,
    selector: string,
    inline: ScrollLogicalPosition
  ): number {
    const token = newJump();
    const reveal = (behavior: ScrollBehavior) => {
      const target = container?.querySelector(selector);
      if (!target) return false;
      target.scrollIntoView({ block: 'center', inline, behavior });
      if (behavior === 'auto') viewerZoom.holdHere();
      return true;
    };
    // A frame later the overlays show what was just selected.
    requestAnimationFrame(async () => {
      if (token !== jumpToken) return;
      if (container?.querySelector(selector)) {
        await measurePages(pageNumber, pageNumber);
        if (token === jumpToken) reveal(scrollBehaviorTo(pageNumber));
        return;
      }
      jumpToPage(pageNumber);
      awaitedReveal = () => {
        if (viewerZoom.jumpedToPage() !== pageNumber || reveal('auto'))
          awaitedReveal = null;
      };
    });
    return token;
  }

  function goToPreviousPage() {
    void scrollToPage(activePageNumber - 1);
  }

  function goToNextPage() {
    void scrollToPage(activePageNumber + 1);
  }

  function commitPageInput() {
    const parsed = Number.parseInt(pageInputValue, 10);
    if (Number.isFinite(parsed)) {
      void scrollToPage(parsed);
    }
    pageInputValue = String(activePageNumber);
  }

  // Keep the page-number field in sync with the scroll position, but never
  // clobber what the user is actively typing.
  $effect(() => {
    if (!pageInputFocused) pageInputValue = String(activePageNumber);
  });

  function toggleNavigator() {
    navigatorOpen = !navigatorOpen;
  }

  // --- PDF links ------------------------------------------------------------

  async function followLinkDest(dest: string | unknown[] | null | undefined) {
    if (!pdfDoc || dest == null) return;
    const pageIndex = await resolveDestinationPageIndex(pdfDoc, dest);
    if (pageIndex != null) void scrollToPage(pageIndex + 1);
  }

  // --- In-document search ---------------------------------------------------

  function openSearch() {
    searchOpen = true;
    void tick().then(() => searchBar?.focus());
  }

  function closeSearch() {
    searchOpen = false;
    pdfSearch.clear();
    searchQuery = '';
    clearSearchResults();
  }

  function clearSearchResults() {
    if (jumpToken === searchJump) endJump();
    searchMatches = [];
    searchMatchesByPage.clear();
    activeMatchIndex = 0;
    activeSearchMatchId = null;
    searchBusy = false;
    searchVersion += 1;
  }

  const pdfSearch = createPdfSearchController({
    getDocument: () => pdfDoc,
    onBusy: (busy) => {
      searchBusy = busy;
    },
    onResults: (matches, first) => {
      searchMatches = matches;
      indexMatchesByPage(matches);
      if (!matches.length) clearSearchResults();
      else if (first) focusMatch(0);
      else searchVersion += 1;
    },
    delayMs: SEARCH_DEBOUNCE_MS
  });
  function handleSearchInput(value: string) {
    searchQuery = value;
    pdfSearch.search(value);
  }

  function indexMatchesByPage(matches: PdfSearchMatch[]) {
    searchMatchesByPage.clear();
    for (const match of matches) {
      const list = searchMatchesByPage.get(match.pageIndex);
      if (list) list.push(match);
      else searchMatchesByPage.set(match.pageIndex, [match]);
    }
  }

  function focusMatch(index: number) {
    if (searchMatches.length === 0) return;
    // The last hit found so far is not the last one yet, so don't wrap.
    if (searchBusy && (index < 0 || index >= searchMatches.length)) return;
    const wrapped =
      ((index % searchMatches.length) + searchMatches.length) %
      searchMatches.length;
    activeMatchIndex = wrapped;
    const match = searchMatches[wrapped];
    activeSearchMatchId = match.id;
    searchVersion += 1;
    searchJump = revealOnPage(
      match.pageIndex + 1,
      `[data-search-match-id="${CSS.escape(match.id)}"]`,
      'nearest'
    );
  }

  function nextMatch() {
    focusMatch(activeMatchIndex + 1);
  }

  function previousMatch() {
    focusMatch(activeMatchIndex - 1);
  }

  function cloneYMapValue<T>(value: T): T {
    return JSON.parse(JSON.stringify(value)) as T;
  }

  function replaceYMapValues<T>(target: Y.Map<T>, source: Y.Map<T>) {
    const sourceKeys = new Set(source.keys());
    for (const key of Array.from(target.keys())) {
      if (!sourceKeys.has(key)) target.delete(key);
    }
    for (const [key, value] of source) {
      target.set(key, cloneYMapValue(value));
    }
  }

  function currentPdfSnapshot(): string {
    return serializeYjsSnapshot(
      'pdf',
      yDoc ? Y.encodeStateAsUpdate(yDoc) : new Uint8Array()
    );
  }

  function restorePdfSnapshot(body: string): void {
    if (isTrashed) throw new Error(tUi('history.restoreReadOnly'));
    const parsed = parseHistorySnapshot(body, 'pdf');
    if (
      parsed.noteKind !== 'pdf' ||
      !yDoc ||
      !annotationsMap ||
      !formValuesMap
    ) {
      return;
    }
    const targetAnnotations = annotationsMap;
    const targetFormValues = formValuesMap;

    const snapshotDoc = new Y.Doc();
    try {
      if (parsed.bytes.length > 0) {
        Y.applyUpdate(snapshotDoc, parsed.bytes);
      }
      const snapshotAnnotations =
        snapshotDoc.getMap<PdfAnnotation>(PDF_ANNOTATIONS_MAP);
      const snapshotFormValues =
        snapshotDoc.getMap<PdfFormValue>(PDF_FORM_VALUES_MAP);

      restoringHistorySnapshot = true;
      // HISTORY_RESTORE_ORIGIN (not LOCAL_ORIGIN) keeps the restore off the
      // UndoManager — undoing a restore goes through history, not Ctrl+Z.
      yDoc.transact(() => {
        replaceYMapValues(targetAnnotations, snapshotAnnotations);
        replaceYMapValues(targetFormValues, snapshotFormValues);
        const ink = new InkDocument(yDoc!);
        ink.restoreSnapshot(new InkDocument(snapshotDoc));
      }, HISTORY_RESTORE_ORIGIN);
      if (
        selectedAnnotationId &&
        !targetAnnotations.has(selectedAnnotationId)
      ) {
        selectedAnnotationId = null;
      }
      applyStoredFormValuesToPdfStorage();
      bumpRenderVersion();
    } finally {
      restoringHistorySnapshot = false;
      snapshotDoc.destroy();
    }
  }

  $effect(() => saveScheduler.subscribeSuspend());

  const saveScheduler = createSaveScheduler({
    noteId: () => noteId,
    canSave: () => !isTrashed && saveReady && !!yDoc,
    checkpoint: () => {
      if (yDoc && !isTrashed) checkpointBrowserDocument(noteId, yDoc);
    },
    capture: captureSave,
    onError: (error) => {
      console.error('[PdfNoteViewer] save failed', error);
    }
  });
  function scheduleSave() {
    saveScheduler.schedule();
    savingState = saveScheduler.pending ? 'pending' : 'idle';
  }
  export async function flush(): Promise<void> {
    await saveScheduler.flush();
  }

  /** The revision of the note as last loaded, saved or merged in here. */
  let storedRevision: StoredRevision = { id: '' };

  function captureSave(): (() => Promise<void>) | null {
    if (!yDoc) return null;
    const capturedNoteId = noteId;
    const yrsState = Y.encodeStateAsUpdate(yDoc);
    const acknowledge = captureBrowserAcknowledgement(capturedNoteId);
    // A sync or a plugin may store another state before this one lands.
    // Naming the revision it was made from has the two merged.
    const base =
      storedRevision.id === capturedNoteId
        ? storedRevision.revision
        : undefined;
    return async () => {
      savingState = 'saving';
      try {
        const saved = await apiSaveNote(
          {
            id: capturedNoteId,
            yrs_state: yrsState,
            ...(base !== undefined ? { base_revision: base } : {})
          },
          acknowledge.token
        );
        if (yDoc && noteId === saved.id && storedRevision.id === saved.id) {
          storedRevision = takeInSaved(yDoc, yrsState, saved);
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

  function setTool(tool: PdfTool) {
    if (tool === 'pen' && onHandwriting) {
      onHandwriting();
      return;
    }
    if (tool === 'signature') {
      if (savedSignatures.length === 0) {
        openSignaturePad();
        return;
      }
      if (activeTool === 'signature') {
        signaturePickerOpen = !signaturePickerOpen;
        return;
      }
      if (!activeSignatureId) activeSignatureId = savedSignatures[0].id;
      activeTool = 'signature';
      return;
    }
    signaturePickerOpen = false;
    activeTool = activeTool === tool && tool !== 'select' ? 'select' : tool;
  }

  async function exportCurrentPdfNote() {
    try {
      await saveScheduler.saveNow();
      await exportAnnotatedPdfNote(noteId);
    } catch (err) {
      console.error('[PdfNoteViewer] export failed', err);
      await alert({
        title: tUi('pdf.export.annotatedFailed'),
        message: toErrorMessage(err)
      });
    }
  }

  function handlePdfCommand(id: string): boolean {
    switch (id) {
      case 'editor.pdf.select':
        setTool('select');
        return true;
      case 'editor.pdf.highlight':
        if (!isTrashed) setTool('highlight');
        return true;
      case 'editor.pdf.comment':
        if (!isTrashed) setTool('comment');
        return true;
      case 'editor.pdf.pen':
        if (!isTrashed) setTool('pen');
        return true;
      case 'editor.pdf.signature':
        if (!isTrashed) setTool('signature');
        return true;
      case 'editor.pdf.deleteAnnotation':
        if (!isTrashed) setTool('delete');
        return true;
      case 'editor.pdf.undo':
      case APP_UNDO_COMMAND:
        if (!isTrashed) undo();
        return true;
      case 'editor.pdf.redo':
      case APP_REDO_COMMAND:
        if (!isTrashed) redo();
        return true;
      case 'editor.pdf.toggleComments':
        commentsSidebarOpen = !commentsSidebarOpen;
        return true;
      case 'editor.pdf.toggleNavigator':
        toggleNavigator();
        return true;
      case SEARCH_ACTIVE_NOTE_COMMAND:
        openSearch();
        return true;
      case 'editor.pdf.previousPage':
        goToPreviousPage();
        return true;
      case 'editor.pdf.nextPage':
        goToNextPage();
        return true;
      case 'editor.pdf.export':
        void exportCurrentPdfNote();
        return true;
      case 'editor.pdf.zoomOut':
        zoomBy(1 / ZOOM_STEP);
        return true;
      case 'editor.pdf.toggleZoomMenu':
        toggleZoomMenu();
        return true;
      case 'editor.pdf.zoomIn':
        zoomBy(ZOOM_STEP);
        return true;
      default:
        console.warn('[PdfNoteViewer] unknown pdf command', id);
        return false;
    }
  }

  const fitWidthZoom = $derived.by(() => {
    if (containerWidth <= 0 || firstPageWidth <= 0) return 1;
    return fitWidthScale(firstPageWidth, containerWidth);
  });

  const effectiveZoom = $derived(
    zoomMode === 'fit-width' ? fitWidthZoom : zoom
  );

  // Whether each page fits the viewport ('1') or gets its own panning gutter
  // ('0'). A string, so a page size that arrives without flipping a row does
  // not re-run the centring effect mid-scroll.
  const rowFits = $derived(
    pageNumbers
      .map((pageNumber) =>
        pageFitsViewport(placeholderSize(pageNumber).width, containerWidth)
          ? '1'
          : '0'
      )
      .join('')
  );
  // The row fits the last centring pass saw. Plain state: it only compares.
  let lastRowFits = '';

  function isRendering(pageNumber: number): boolean {
    void renderWindowVersion;
    return pageWindow.isRendering(pageNumber);
  }
  function invalidationOf(pageNumber: number): number {
    void renderWindowVersion;
    return pageWindow.invalidationOf(pageNumber);
  }

  // Pages whose natural size has been fetched (or is in flight). Guards
  // ensurePageSize against issuing duplicate getPage() calls for the same page.
  const pageSizeFetches = new Map<number, Promise<void>>();
  const arrivedPageSizes = new Map<number, PageSize>();
  let pageSizesApplied: Promise<void> | null = null;

  // Seed the size array with just the first page. The rest are filled in
  // lazily by ensurePageSize as they approach the viewport; until then
  // placeholderSize takes them to be like the first page, which is exact for
  // most PDFs. This replaces an eager loop that round-tripped the
  // worker once per page on open — a 500-page PDF flooded it before the user
  // could interact.
  function seedPageSizes(
    doc: PdfDocument,
    firstPage: Awaited<ReturnType<PdfDocument['getPage']>>
  ) {
    const first = firstPage.getViewport({ scale: 1 });
    const sizes: PageSize[] = new Array(doc.numPages);
    sizes[0] = { width: first.width, height: first.height };
    pageSizes = sizes;
    pageSizeFetches.clear();
    arrivedPageSizes.clear();
  }

  // Fetch a single page's natural size on demand and patch it into pageSizes,
  // correcting the placeholder once it's known. No-op if already known/pending.
  async function ensurePageSize(pageNumber: number) {
    const doc = pdfDoc;
    if (!doc || pageNumber < 1 || pageNumber > doc.numPages) return;
    if (pageSizes[pageNumber - 1]) return;
    let fetching = pageSizeFetches.get(pageNumber);
    if (!fetching) {
      fetching = fetchPageSize(doc, pageNumber);
      pageSizeFetches.set(pageNumber, fetching);
    }
    await fetching;
  }

  async function fetchPageSize(doc: PdfDocument, pageNumber: number) {
    try {
      const page = await doc.getPage(pageNumber);
      if (doc !== pdfDoc) return; // document swapped out mid-await
      const { width, height } = page.getViewport({ scale: 1 });
      await queuePageSize(pageNumber, { width, height });
    } catch (err) {
      pageSizeFetches.delete(pageNumber); // allow a later retry
      console.warn('[PdfNoteViewer] ensurePageSize page', pageNumber, err);
    }
  }

  // Every change of sizes lays out all pages, so those that arrive within a
  // frame are applied together.
  function queuePageSize(pageNumber: number, size: PageSize) {
    arrivedPageSizes.set(pageNumber, size);
    pageSizesApplied ??= new Promise((resolve) =>
      requestAnimationFrame(resolve)
    ).then(() => {
      pageSizesApplied = null;
      return viewerZoom.applyPageSize(() => {
        for (const [page, size] of arrivedPageSizes) pageSizes[page - 1] = size;
        arrivedPageSizes.clear();
      });
    });
    return pageSizesApplied;
  }

  /** Fetch the sizes of a run of pages and of those above it. */
  async function measurePages(first: number, last: number) {
    const fetches: Promise<void>[] = [];
    for (let page = last; page >= first - MEASURED_PAGES_ABOVE; page -= 1)
      fetches.push(ensurePageSize(page));
    await Promise.all(fetches);
  }

  // Placeholder CSS dimensions for a page that isn't yet rendered. Derived
  // from the pre-fetched natural viewport so layout is correct without a
  // canvas — the rendered PDFPageView fills the same box exactly when it
  // later mounts. A page not measured yet is taken to be like the first one.
  // Fit width fits each page on its own, as the renderer draws it.
  function placeholderSize(pageNumber: number): PageSize {
    const size = pageSizes[pageNumber - 1] ??
      pageSizes[0] ?? { width: 612, height: 792 };
    const scale =
      zoomMode !== 'fit-width'
        ? zoom
        : containerWidth > 0
          ? fitWidthScale(size.width, containerWidth)
          : 1;
    return { width: size.width * scale, height: size.height * scale };
  }
  const zoomLabel = $derived(`${Math.round(effectiveZoom * 100)}%`);
  const commentAnnotations = $derived(
    annotations.filter((annotation) => isCommentLikeAnnotation(annotation))
  );
  // Zoom + horizontal panning live in their own controller (viewer-zoom.ts);
  // the component keeps only the values it renders.
  const viewerZoom = createViewerZoom({
    get container() {
      return container;
    },
    get activePageNumber() {
      return activePageNumber;
    },
    get effectiveZoom() {
      return effectiveZoom;
    },
    get zoom() {
      return zoom;
    },
    set zoom(value) {
      zoom = value;
    },
    get zoomMode() {
      return zoomMode;
    },
    set zoomMode(value) {
      zoomMode = value;
    },
    get zoomMenuOpen() {
      return zoomMenuOpen;
    },
    set zoomMenuOpen(value) {
      zoomMenuOpen = value;
    }
  });
  const {
    setFixedZoom,
    setFitWidthZoom,
    zoomBy,
    toggleZoomMenu,
    targetScrollLeftForPage,
    touchPinchZoom,
    ctrlWheelZoom
  } = viewerZoom;
  if (memory)
    memory.shown = () => {
      viewerZoom.hide();
      void viewerZoom.holdWhile(() => {});
    };
  $effect(() => {
    if (!container) return;
    const node = container;
    containerWidth = node.clientWidth;
    resizeObserver?.disconnect();
    resizeObserver = new ResizeObserver(() => {
      if (node.clientWidth === 0) {
        viewerZoom.hide();
        return;
      }
      bumpRenderVersion();
      // Drives fit-width placeholder sizing reactively. Without this,
      // placeholder dimensions go stale on window resize even though the
      // canvases redraw fine via the renderVersion bump.
      void viewerZoom.holdWhile(() => {
        containerWidth = node.clientWidth;
      });
    });
    resizeObserver.observe(node);
  });

  $effect(() => {
    void containerWidth;
    void pageNumbers.length;
    void pageSizes;
    void zoom;
    void zoomMode;
    const fits = rowFits;
    if (!container || pageNumbers.length === 0) return;
    // Reading activePageNumber via untrack keeps page changes (scroll-driven
    // or via the toolbar controls) from triggering a competing scrollLeft
    // write that would abort an in-flight smooth scroll — toolbar navigation
    // centers the page itself.
    const pageNumber = untrack(() => activePageNumber);
    // A row that fitted on the last pass and no longer does (zoom, resize, or
    // its real size arriving) has just gained its gutter.
    const gainedGutter =
      lastRowFits[pageNumber - 1] === '1' && fits[pageNumber - 1] === '0';
    lastRowFits = fits;
    viewerZoom.recentreForLayoutChange(pageNumber, gainedGutter);
  });

  $effect(() => {
    void zoom;
    void zoomMode;
    bumpRenderVersion();
  });

  // Re-init the live-collab provider once the note becomes joinable.
  // Same pattern as NoteEditor: until the first push lands the note has
  // no UID/key, so noteRoomInfo returns null. The flag-gating prevents
  // tearing down and reconnecting on every save once the note is pushed.
  $effect(() => {
    const pushed = tree.notesById[noteId]?.pushed ?? false;
    if (!collabReady) return;
    if (pushed === lastSeenPushed) return;
    lastSeenPushed = pushed;
    void setupCollabProvider();
  });

  // Publish PDF-specific awareness so peers know which page each user is
  // on, which tool they have active, and which annotation they have
  // selected. setLocalStateField is debounced internally by Awareness,
  // so three calls per change are fine.
  $effect(() => {
    if (!awareness) return;
    awareness.setLocalStateField('tool', activeTool);
  });
  $effect(() => {
    if (!awareness) return;
    awareness.setLocalStateField(
      'pageIndex',
      Math.max(0, activePageNumber - 1)
    );
  });
  $effect(() => {
    if (!awareness) return;
    awareness.setLocalStateField('selection', selectedAnnotationId);
  });

  /**
   * (Re)create the live-collab provider for this PDF note. Mirrors
   * NoteEditor.setupCollabProvider — same prerequisites (relay URL
   * configured, etebase session, note has been pushed at least once)
   * and the same per-note encryption key sourced from the Rust side
   * via noteRoomInfo.
   */
  const collabSession = createCollabSession({
    getContext: () => {
      const url = getRoomSocketUrl(
        (getSettingValue('account.serverUrl') as string | undefined) ?? ''
      );
      if (!url || !(yDoc && awareness)) return null;
      return { noteId, url, value: { doc: yDoc, awareness } };
    },
    create: (context, connection) =>
      new CollabProvider({ ...connection, ...context }),
    onConfigured: (configured) => {
      collabConfigured = configured;
    },
    onStatusChange: (online) => {
      collabOnline = online;
    }
  });
  const setupCollabProvider = collabSession.setup;

  $effect(() => {
    const root = container;
    if (!root || pageNumbers.length === 0) return;
    return untrack(() => pageWindow.observe(root, tick()));
  });

  onMount(async () => {
    // The reconciling effect arms a default selection once the shared
    // signature library populates; activeSignatureId stays per-viewer.
    void ensureSignaturesLoaded();
    await tick();
    if (hostEl) {
      editorListener = {
        kind: 'pdf',
        host: hostEl,
        noteId,
        onCommand: handlePdfCommand
      };
      registerEditor(editorListener);
    }
    let missingFile: string | null = null;
    try {
      const undoKey = `pdf:${noteId}`;
      const [note, savedUndo] = await Promise.all([
        loadNote(noteId),
        takeRetainedUndo<YjsUndoJSON>(undoKey)
      ]);
      storedRevision = { id: note.id, revision: note.revision };

      const localYDoc = new Y.Doc();
      yDoc = localYDoc;
      const restoreUndo =
        savedUndo &&
        loadRetainedYjsUndo(
          localYDoc,
          savedUndo,
          new Uint8Array(note.yrs_state)
        );
      if (note.yrs_state.length > 0) {
        try {
          Y.applyUpdate(localYDoc, new Uint8Array(note.yrs_state));
        } catch (err) {
          console.warn('[PdfNoteViewer] yrs_state hydration failed', err);
        }
      }
      annotationsMap = localYDoc.getMap<PdfAnnotation>(PDF_ANNOTATIONS_MAP);
      formValuesMap = localYDoc.getMap<PdfFormValue>(PDF_FORM_VALUES_MAP);
      syncAnnotationsFromYDoc();
      yDocUpdateHandler = (_update: Uint8Array, origin: unknown) => {
        syncAnnotationsFromYDoc();
        if (!restoringHistorySnapshot)
          historyCapture.schedule(
            origin === PULLED_ORIGIN || origin instanceof CollabProvider
              ? 'remote'
              : 'local'
          );
        scheduleSave();
      };
      localYDoc.on('update', yDocUpdateHandler);
      formValuesObserver = (_event, transaction) => {
        // Skip our own writes: LOCAL_ORIGIN edits and HISTORY_RESTORE_ORIGIN
        // restores both already push form values into PDF storage explicitly.
        if (
          transaction.origin === LOCAL_ORIGIN ||
          transaction.origin === HISTORY_RESTORE_ORIGIN
        ) {
          return;
        }
        applyStoredFormValuesToPdfStorage();
        bumpRenderVersion();
      };
      formValuesMap.observe(formValuesObserver);

      // Undo/redo scoped to this note's annotations. trackedOrigins is
      // limited to LOCAL_ORIGIN so undo never reverts a peer's edit or a
      // sync merge — only changes this client authored.
      const manager = new Y.UndoManager(annotationsMap, {
        trackedOrigins: new Set([LOCAL_ORIGIN])
      });
      undoManager = manager;
      restoreUndo?.(manager);
      releaseUndo = retainUndoOnUnload(undoKey, () => captureYjsUndo(manager));
      const refreshUndoState = () => {
        canUndo = (undoManager?.undoStack.length ?? 0) > 0;
        canRedo = (undoManager?.redoStack.length ?? 0) > 0;
      };
      refreshUndoState();
      undoManager.on('stack-item-added', refreshUndoState);
      undoManager.on('stack-item-popped', refreshUndoState);
      undoManager.on('stack-cleared', refreshUndoState);

      // Awareness goes alongside the Y.Doc — the CollabProvider takes
      // both as constructor args. Seed the local user field now so peers
      // see our name + colour as soon as we join the room.
      const localAwareness = new Awareness(localYDoc);
      awareness = localAwareness;
      try {
        const session = await etebaseSession();
        const userName = session?.username ?? 'You';
        // Stamp new annotations with the real username so authors are
        // attributable across collaborators (not all "local").
        if (session?.username) localAuthorId = session.username;
        localAwareness.setLocalStateField('user', {
          name: userName,
          color: pickCursorColor(userName)
        });
      } catch (err) {
        console.debug('[PdfNoteViewer] no session for awareness', err);
      }

      const assetId = pdfAssetIdFromBody(note.body);
      if (!assetId) throw new Error('PDF asset is missing.');

      missingFile = assetId;
      const bytes = await fetchAssetBytes(noteId, assetId, 'application/pdf');
      missingFile = null;
      if (destroyed) return;

      const pdfjs = await loadPdfjs();
      const pdfViewer = await loadPdfViewer();
      if (destroyed) return;
      pdfjsLib = pdfjs;
      pdfViewerLib = pdfViewer;
      const task = pdfjs.getDocument({ data: bytes });
      loadingTask = task;
      const loadedDoc = await task.promise;
      if (destroyed) {
        if (loadingTask === task) loadingTask = null;
        void task.destroy();
        return;
      }
      pdfDoc = loadedDoc;
      installPdfFormStorageSync(pdfDoc);
      applyStoredFormValuesToPdfStorage();
      pdfFieldObjectsPromise = pdfDoc.getFieldObjects();
      const firstPage = await pdfDoc.getPage(1);
      firstPageWidth = firstPage.getViewport({ scale: 1 }).width;
      // The page scroller mounts after loading, so measure the host.
      if (
        isMobile() &&
        hostEl &&
        !pageFitsViewport(firstPageWidth, hostEl.clientWidth)
      )
        zoomMode = 'fit-width';
      const place = memory?.pdfPlace;
      if (place && place.anchor.pageNumber <= pdfDoc.numPages) {
        viewerZoom.openAt(place);
        activePageNumber = place.anchor.pageNumber;
      }
      pageNumbers = Array.from({ length: pdfDoc.numPages }, (_, i) => i + 1);
      // Seed the first page's size; the rest are fetched lazily as they near
      // the viewport (ensurePageSize, driven by the render observer) so we
      // don't round-trip the worker once per page on open.
      seedPageSizes(pdfDoc, firstPage);
      // Document outline (bookmarks) for the navigator's Outline tab.
      // Resolved off the load path; the tab simply stays empty until ready.
      void loadFlatOutline(pdfDoc).then((items) => {
        outline = items;
      });
      // Index this PDF's text for cross-note search if it isn't already
      // (covers PDFs synced in from another device / imported before the
      // feature). Reuses the open document, runs off the render path, and is
      // best-effort — the background sweep retries on failure.
      void (async () => {
        try {
          if (pdfDoc && (await pdfNoteNeedsText(noteId))) {
            await setPdfText(noteId, await extractTextFromDocument(pdfDoc));
          }
        } catch (err) {
          console.debug('[PdfNoteViewer] text indexing failed', err);
        }
      })();
      loading = false;
      savingState = 'saved';
      saveReady = true;
      unregisterHistory = registerNoteHistory(noteId, {
        currentSnapshot: () => currentPdfSnapshot(),
        restoreSnapshot: (snapshot) => restorePdfSnapshot(snapshot),
        snapshotNow: () => historyCapture.snapshotNow(),
        peerCount: () => otherPeerCount(awareness)
      });
      await tick();
      bumpRenderVersion();

      void listen(TauriEventName.SyncCompleted, async (payload) => {
        // Refresh the shared signature library so signatures added/removed on
        // another device show up here (and in any other open viewer) without
        // reopening. The reconciling effect re-arms the selection if needed.
        signatureRefresh.request();

        if (!payload.notes_pulled_ids.includes(noteId) || !yDoc) return;
        try {
          const fresh = await loadNote(noteId);
          if (yDoc && fresh.yrs_state.length > 0) {
            Y.applyUpdate(yDoc, new Uint8Array(fresh.yrs_state), PULLED_ORIGIN);
            storedRevision = { id: fresh.id, revision: fresh.revision };
          }
        } catch (err) {
          console.warn('[PdfNoteViewer] sync-completed merge failed', err);
        }
      }).then((unlisten) => {
        unsubSync = unlisten;
      });

      // Capture the initial pushed state, set up the provider once, then
      // let the $effect react only to subsequent transitions.
      lastSeenPushed = tree.notesById[noteId]?.pushed ?? false;
      await setupCollabProvider();
      collabReady = true;

      unsubSession = onSessionChange(() => {
        void setupCollabProvider();
      });
    } catch (err) {
      error = toErrorMessage(err);
      loading = false;
      if (!missingFile || destroyed) return;
      const file = missingFile;
      const unlisten = await listen(TauriEventName.SyncCompleted, (sync) => {
        if (sync.assets_pulled_ids.includes(file)) onFileArrived?.();
      });
      if (destroyed) unlisten();
      else unsubSync = unlisten;
    }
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

  // Local keyboard handling that shouldn't go through the hotkey bus:
  //  - Escape closes the find bar from anywhere in the viewer.
  //  - Delete/Backspace removes the selected annotation, but only when
  //    focus isn't in a text field (so editing a comment still works).
  // (Opening find is the app-level "search active note" bus command.)
  $effect(() => {
    if (!hostEl) return;
    const host = hostEl;
    const onKeydown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && searchOpen) {
        closeSearch();
        return;
      }
      if (event.key === 'Delete' || event.key === 'Backspace') {
        if (isTrashed || !selectedAnnotationId) return;
        const target = event.target as HTMLElement | null;
        const tag = target?.tagName;
        if (
          tag === 'INPUT' ||
          tag === 'SELECT' ||
          tag === 'TEXTAREA' ||
          target?.isContentEditable
        ) {
          return;
        }
        event.preventDefault();
        deleteAnnotation(selectedAnnotationId);
      }
    };
    host.addEventListener('keydown', onKeydown);
    return () => host.removeEventListener('keydown', onKeydown);
  });

  onDestroy(() => {
    releaseUndo?.();
    void saveScheduler.destroy();
    historyCapture.cancel();
    void historyCapture.capture('edited');
    unregisterHistory?.();
    unregisterHistory = null;
    saveReady = false;
    pdfSearch.destroy();
    searchMatchesByPage.clear();
    pageViewports.clear();
    if (editorListener) {
      unregisterEditor(editorListener);
      editorListener = null;
    }
    unsubSync?.();
    unsubSync = null;
    signatureRefresh.dispose();
    unsubSession?.();
    unsubSession = null;
    viewerZoom.cancelPending();
    const place = viewerZoom.savedPlace();
    if (memory) {
      memory.shown = undefined;
      if (place) memory.pdfPlace = place;
    }
    destroyed = true;
    resizeObserver?.disconnect();
    pageWindow.destroy();
    const taskToDestroy = loadingTask;
    loadingTask = null;
    const docToDestroy = pdfDoc;
    pdfDoc = null;
    if (taskToDestroy) {
      void taskToDestroy.destroy();
    } else if (docToDestroy) {
      void docToDestroy.cleanup();
    }
    pdfFieldObjectsPromise = null;
    undoManager?.destroy();
    undoManager = null;
    if (yDoc && yDocUpdateHandler) {
      yDoc.off('update', yDocUpdateHandler);
    }
    if (formValuesMap && formValuesObserver) {
      formValuesMap.unobserve(formValuesObserver);
    }
    yDocUpdateHandler = null;
    formValuesObserver = null;
    // CollabProvider must be torn down before awareness/yDoc so its
    // destroy() can broadcast the null-state cleanup frame to peers.
    collabSession.destroy();
    collabOnline = false;
    collabConfigured = false;
    awareness?.destroy();
    awareness = null;
    yDoc?.destroy();
    yDoc = null;
    annotationsMap = null;
    formValuesMap = null;
    clearNoteStatus(noteId);
  });

  // The render action lives outside this component (page-render.ts); this
  // is the window it sees into the viewer's state. Plain values are
  // getters so every draw reads the current $state rather than a value
  // captured at mount.
  const renderPage = createPageRenderer({
    get pdfjsLib() {
      return pdfjsLib;
    },
    get pdfViewerLib() {
      return pdfViewerLib;
    },
    get pdfDoc() {
      return pdfDoc;
    },
    get container() {
      return container;
    },
    get annotations() {
      return annotations;
    },
    get outline() {
      return outline;
    },
    get activeTool() {
      return activeTool;
    },
    get areaMode() {
      return areaMode;
    },
    get isTrashed() {
      return isTrashed;
    },
    get inkColor() {
      return inkColor;
    },
    get zoom() {
      return zoom;
    },
    get zoomMode() {
      return zoomMode;
    },
    get selectedAnnotationId() {
      return selectedAnnotationId;
    },
    get savedSignatures() {
      return savedSignatures;
    },
    get searchMatchesByPage() {
      return searchMatchesByPage;
    },
    get searchVersion() {
      return searchVersion;
    },
    get activeSearchMatchId() {
      return activeSearchMatchId;
    },
    get pageViewports() {
      return pageViewports;
    },
    get pageCancelHooks() {
      return pageWindow.cancelHooks;
    },
    get pdfFieldObjectsPromise() {
      return pdfFieldObjectsPromise;
    },
    createAnnotation,
    deleteAnnotation,
    moveAnnotation,
    selectAnnotation,
    getActiveSignature,
    openSignaturePad,
    openExternalUrl,
    followLinkDest,
    onPageDrawn: (pageNumber) => {
      if (viewerZoom.jumpedToPage() === pageNumber)
        void measurePages(pageNumber, pageNumber);
      awaitedReveal?.();
    },
    resetToolToSelect() {
      activeTool = 'select';
    }
  });
</script>

{#snippet colorSwatch(color: string)}
  <button
    type="button"
    class="size-5 rounded-full transition hover:scale-110"
    style="background-color: {color}; box-shadow: {activeColor === color
      ? '0 0 0 2px var(--ring)'
      : '0 0 0 1px var(--border-strong)'}"
    aria-label={tUi('pdf.toolbar.colorSwatch').replace('{color}', color)}
    aria-pressed={activeColor === color}
    onclick={() => {
      setActiveColor(color);
      colorMenuOpen = false;
    }}
  ></button>
{/snippet}

{#snippet colorSwatchesExpanded()}
  <div
    class="flex items-center gap-1 px-1"
    role="group"
    aria-label={tUi('pdf.toolbar.color')}
  >
    {#each ANNOTATION_COLORS as color (color)}
      {@render colorSwatch(color)}
    {/each}
  </div>
{/snippet}

{#snippet colorSwatchesCollapsed()}
  <div class="relative shrink-0">
    <ToolbarButton
      bind:ref={colorMenuButton}
      wide
      active={colorMenuOpen}
      aria-label={tUi('pdf.toolbar.color')}
      title={tUi('pdf.toolbar.color')}
      aria-haspopup="menu"
      aria-expanded={colorMenuOpen}
      onclick={() => (colorMenuOpen = !colorMenuOpen)}
    >
      <Palette aria-hidden="true" />
      <span
        class="size-3 rounded-full"
        style="background-color: {activeColor}; box-shadow: 0 0 0 1px var(--border-strong)"
        aria-hidden="true"
      ></span>
    </ToolbarButton>

    {#if colorMenuOpen}
      <div
        bind:this={colorMenuEl}
        role="menu"
        class="absolute left-0 top-full z-50 mt-1 rounded-md border border-border bg-popover p-2 text-popover-foreground shadow-lg"
        aria-label={tUi('pdf.toolbar.color')}
      >
        <div class="flex items-center gap-1" role="group">
          {#each ANNOTATION_COLORS as color (color)}
            {@render colorSwatch(color)}
          {/each}
        </div>
      </div>
    {/if}
  </div>
{/snippet}

{#snippet loadingCover()}
  {#if loadingSign.shown}<LoadingCover label={tUi('pdf.loading')} />{/if}
{/snippet}

<div
  bind:this={hostEl}
  class="relative flex h-full w-full flex-col overflow-hidden bg-background"
>
  {#if error}
    <div
      class="flex h-full items-center justify-center gap-2 p-6 text-sm text-destructive"
    >
      <AlertCircle class="size-4 shrink-0" aria-hidden="true" />
      <span>{error}</span>
    </div>
  {:else}
    <div
      class="shrink-0 border-b border-border bg-background"
      class:opacity-50={loading && loadingSign.shown}
      inert={loading}
    >
      <Toolbar
        bind:ref={toolbarScrollEl}
        dense
        aria-label={tUi('pdf.toolbar.label')}
        class="scrollbar-none justify-between overflow-x-auto"
        onwheel={handleToolbarWheel}
      >
        <div class="flex shrink-0 items-center gap-0.5">
          <ToolbarButton
            active={navigatorOpen}
            onclick={toggleNavigator}
            aria-label={tUi('pdf.toolbar.navigator')}
            title={tUi('pdf.toolbar.navigator')}
            aria-pressed={navigatorOpen}
          >
            <PanelLeft aria-hidden="true" />
          </ToolbarButton>

          <ToolbarSeparator />

          <ToolbarButton
            active={activeTool === 'select'}
            onclick={() => setTool('select')}
            aria-label={tUi('pdf.toolbar.select')}
            title={tUi('pdf.toolbar.select')}
            aria-pressed={activeTool === 'select'}
          >
            <TextCursor aria-hidden="true" />
          </ToolbarButton>

          <ToolbarButton
            active={activeTool === 'highlight'}
            onclick={() => setTool('highlight')}
            aria-label={tUi('pdf.toolbar.highlight')}
            title={tUi('pdf.toolbar.highlight')}
            aria-pressed={activeTool === 'highlight'}
            disabled={isTrashed}
          >
            <Highlighter aria-hidden="true" />
          </ToolbarButton>

          <ToolbarButton
            active={activeTool === 'comment'}
            onclick={() => setTool('comment')}
            aria-label={tUi('pdf.toolbar.comment')}
            title={tUi('pdf.toolbar.comment')}
            aria-pressed={activeTool === 'comment'}
            disabled={isTrashed}
          >
            <MessageSquarePlus aria-hidden="true" />
          </ToolbarButton>

          <ToolbarButton
            active={activeTool === 'pen'}
            onclick={() => setTool('pen')}
            aria-label={tUi('pdf.toolbar.pen')}
            title={tUi('pdf.toolbar.pen')}
            aria-pressed={activeTool === 'pen'}
            disabled={isTrashed}
          >
            <PenLine aria-hidden="true" />
          </ToolbarButton>

          <ToolbarButton
            bind:ref={signatureButton}
            active={activeTool === 'signature'}
            onclick={() => setTool('signature')}
            aria-label={tUi('pdf.toolbar.sign')}
            title={tUi('pdf.toolbar.sign')}
            aria-pressed={activeTool === 'signature'}
            aria-haspopup="menu"
            aria-expanded={signaturePickerOpen}
            disabled={isTrashed}
          >
            <Signature aria-hidden="true" />
          </ToolbarButton>

          <ToolbarButton
            active={activeTool === 'delete'}
            onclick={() => setTool('delete')}
            aria-label={tUi('pdf.toolbar.delete')}
            title={tUi('pdf.toolbar.delete')}
            aria-pressed={activeTool === 'delete'}
            disabled={isTrashed}
          >
            <Trash2 aria-hidden="true" />
          </ToolbarButton>

          {#if activeTool === 'highlight' || activeTool === 'comment' || activeTool === 'pen'}
            <ToolbarSeparator />
          {/if}

          {#if activeTool === 'highlight' || activeTool === 'comment'}
            <ToolbarButton
              active={areaMode}
              onclick={() => (areaMode = !areaMode)}
              aria-label={tUi('pdf.toolbar.area')}
              title={tUi('pdf.toolbar.area')}
              aria-pressed={areaMode}
              disabled={isTrashed}
            >
              <SquareDashed aria-hidden="true" />
            </ToolbarButton>
          {/if}

          {#if activeTool === 'highlight' || activeTool === 'pen'}
            <ToolbarCollapseWhenOverflow
              class="items-center"
              margin={pageNavWidth + 8}
              expanded={colorSwatchesExpanded}
              collapsed={colorSwatchesCollapsed}
            />
          {/if}

          <ToolbarSeparator />

          <ToolbarButton
            onclick={undo}
            disabled={isTrashed || !canUndo}
            aria-label={tUi('pdf.toolbar.undo')}
            title={tUi('pdf.toolbar.undo')}
          >
            <Undo2 aria-hidden="true" />
          </ToolbarButton>

          <ToolbarButton
            onclick={redo}
            disabled={isTrashed || !canRedo}
            aria-label={tUi('pdf.toolbar.redo')}
            title={tUi('pdf.toolbar.redo')}
          >
            <Redo2 aria-hidden="true" />
          </ToolbarButton>

          <ToolbarSeparator />

          <ToolbarButton
            active={commentsSidebarOpen}
            onclick={() => (commentsSidebarOpen = !commentsSidebarOpen)}
            aria-label={tUi('pdf.toolbar.comments')}
            title={tUi('pdf.toolbar.comments')}
            aria-pressed={commentsSidebarOpen}
          >
            <MessagesSquare aria-hidden="true" />
          </ToolbarButton>
        </div>

        <div
          class="flex shrink-0 items-center gap-0.5"
          bind:clientWidth={pageNavWidth}
        >
          <ToolbarButton
            onclick={goToPreviousPage}
            disabled={activePageNumber <= 1}
            aria-label={tUi('pdf.toolbar.previousPage')}
            title={tUi('pdf.toolbar.previousPage')}
          >
            <ChevronLeft aria-hidden="true" />
          </ToolbarButton>

          <div
            class="flex shrink-0 items-center gap-1 whitespace-nowrap text-xs text-muted-foreground"
          >
            <input
              type="text"
              inputmode="numeric"
              value={pageInputValue}
              aria-label={tUi('pdf.page.inputLabel')}
              class="h-7 w-9 shrink-0 rounded-md border border-border bg-background text-center tabular-nums outline-none focus:ring-1 focus:ring-ring"
              oninput={(event) =>
                (pageInputValue = (event.currentTarget as HTMLInputElement)
                  .value)}
              onfocus={(event) => {
                pageInputFocused = true;
                (event.currentTarget as HTMLInputElement).select();
              }}
              onblur={() => {
                pageInputFocused = false;
                commitPageInput();
              }}
              onkeydown={(event) => {
                if (event.key === 'Enter') {
                  event.preventDefault();
                  (event.currentTarget as HTMLInputElement).blur();
                }
              }}
            />
            <span
              class="shrink-0 whitespace-nowrap tabular-nums"
              class:invisible={loading}
            >
              {tUi('pdf.page.totalLabel').replace(
                '{total}',
                String(pageNumbers.length)
              )}
            </span>
          </div>

          <ToolbarButton
            onclick={goToNextPage}
            disabled={activePageNumber >= pageNumbers.length}
            aria-label={tUi('pdf.toolbar.nextPage')}
            title={tUi('pdf.toolbar.nextPage')}
          >
            <ChevronRight aria-hidden="true" />
          </ToolbarButton>
        </div>
      </Toolbar>
      <ToolbarScrollbar target={toolbarScrollEl} />
    </div>
  {/if}

  {#if loading}
    <div class="relative flex-1">{@render loadingCover()}</div>
  {:else if !error}
    {#if searchOpen}
      <FindBar
        bind:this={searchBar}
        query={searchQuery}
        matchCount={searchMatches.length}
        activeIndex={activeMatchIndex}
        busy={searchBusy}
        onInput={handleSearchInput}
        onNext={nextMatch}
        onPrevious={previousMatch}
        onClose={closeSearch}
      />
    {/if}

    <div class="relative flex min-h-0 min-w-0 flex-1 overflow-hidden">
      {@render loadingCover()}
      {#if navigatorOpen && pdfDoc}
        <PdfNavigatorSidebar
          {pdfDoc}
          pageCount={pageNumbers.length}
          {pageSizes}
          {activePageNumber}
          {outline}
          onJump={scrollToPage}
          onClose={() => (navigatorOpen = false)}
        />
      {/if}

      <div class="relative flex min-h-0 min-w-0 flex-1">
        <div
          bind:this={container}
          use:ctrlWheelZoom
          use:touchPinchZoom
          onscroll={viewerZoom.noteScroll}
          class="pdf-page-scroller min-h-0 min-w-0 flex-1 {PAGE_SCROLLER_CLASS} {PAGE_SCROLLER_SCROLLBAR_CLASS}"
        >
          <div
            class={PDF_PAGE_COLUMN_CLASS}
            style:--pdf-viewport-width="{containerWidth}px"
          >
            {#each pageNumbers as pageNumber (pageNumber)}
              {@const size = placeholderSize(pageNumber)}
              {@const shouldRender = isRendering(pageNumber)}
              {@const invalidation = invalidationOf(pageNumber)}
              {@const pageCaption = tUi('pdf.page.caption')
                .replace('{page}', String(pageNumber))
                .replace('{total}', String(pageNumbers.length))}
              <div
                class="pdf-page-row"
                class:pdf-page-row-fits={rowFits[pageNumber - 1] === '1'}
              >
                <figure
                  class="flex w-max flex-col items-center gap-1"
                  data-page-number={pageNumber}
                >
                  <div
                    use:renderPage={{
                      pageNumber,
                      version: renderVersion,
                      zoom,
                      zoomMode,
                      width: size.width,
                      height: size.height,
                      annotationVersion,
                      activeTool,
                      areaMode,
                      selectedAnnotationId,
                      shouldRender,
                      invalidation,
                      searchVersion,
                      isTrashed
                    }}
                    style="width:{size.width}px; height:{size.height}px"
                    class="pdf-page-host pdfViewer {PAGE_SURFACE_CLASS}"
                  ></div>
                  <figcaption
                    class="flex items-center gap-1 text-[10px] text-muted-foreground"
                  >
                    <FileText class="size-3" aria-hidden="true" />
                    {pageCaption}
                  </figcaption>
                </figure>
              </div>
            {/each}
          </div>
        </div>
        <PageOverlayScrollbar target={container} />
      </div>

      {#if commentsSidebarOpen}
        <CommentsSidebar
          annotations={commentAnnotations}
          {selectedAnnotationId}
          {isTrashed}
          currentAuthorId={localAuthorId}
          autofocusId={commentDraftFocusId}
          onJump={jumpToAnnotation}
          onUpdate={updateAnnotation}
          onDelete={deleteAnnotation}
          onAutofocusHandled={() => (commentDraftFocusId = null)}
          onClose={() => (commentsSidebarOpen = false)}
        />
      {/if}
    </div>

    {#if selectionMenu && activeTool === 'select' && !isTrashed}
      <PdfSelectionMenu
        x={selectionMenu.x}
        y={selectionMenu.y}
        onHighlight={highlightSelection}
        onComment={commentSelection}
      />
    {/if}

    {#if annotationMenu && selectedAnnotation && !isTrashed}
      <PdfAnnotationMenu
        x={annotationMenu.x}
        y={annotationMenu.y}
        canAddComment={selectedAnnotation.type === 'highlight' &&
          typeof selectedAnnotation.body !== 'string'}
        colorable={selectedAnnotation.type === 'highlight' ||
          selectedAnnotation.type === 'comment'}
        colors={ANNOTATION_COLORS}
        activeColor={selectedAnnotation.color}
        onAddComment={addCommentToSelected}
        onPickColor={recolorSelected}
        onDelete={deleteSelectedAnnotation}
      />
    {/if}

    <div
      class="absolute bottom-3 left-3 z-20"
      role="toolbar"
      aria-label={tUi('pdf.toolbar.zoom')}
    >
      <ToolbarZoomControls
        bind:open={zoomMenuOpen}
        class="rounded-md border border-border bg-background/95 p-1 shadow-sm backdrop-blur"
        menuPlacement="above"
        label={zoomLabel}
        zoomOutLabel={tUi('pdf.toolbar.zoomOut')}
        zoomInLabel={tUi('pdf.toolbar.zoomIn')}
        zoomMenuLabel={tUi('pdf.toolbar.zoom')}
        fitLabel={tUi('pdf.toolbar.fitWidth')}
        fitActive={zoomMode === 'fit-width'}
        zoomOptions={QUICK_ZOOMS}
        selectedZoom={zoomMode === 'fixed' ? zoom : null}
        onZoomOut={() => zoomBy(1 / ZOOM_STEP)}
        onZoomIn={() => zoomBy(ZOOM_STEP)}
        onFit={setFitWidthZoom}
        onSelectZoom={setFixedZoom}
      />
    </div>

    <SignaturePadDialog
      open={signatureDialogOpen}
      onCancel={handleSignatureCancelled}
      onSave={handleSignatureSaved}
      onImport={openSignatureImport}
    />

    <SignatureImportDialog
      open={signatureImportOpen}
      onCancel={handleSignatureCancelled}
      onSave={handleSignatureSaved}
    />

    <SignaturePicker
      open={signaturePickerOpen}
      anchor={signatureButton}
      signatures={savedSignatures}
      {activeSignatureId}
      onSelect={selectSignature}
      onDelete={deleteSignature}
      onAddNew={openSignaturePad}
      onImport={openSignatureImport}
      onClose={() => (signaturePickerOpen = false)}
    />
  {/if}
</div>

<style>
  :global(.pdf-page-host) {
    --scale-factor: 1;
    --page-bg-color: white;
    --page-border: 0;
    --page-margin: 0;
    --pdfViewer-padding-bottom: 0;
    --hcm-highlight-filter: none;
    --hcm-highlight-selected-filter: none;
    background-color: white;
    position: relative;
  }

  :global(.pdf-page-scroller) {
    overflow-anchor: none;
    touch-action: pan-x pan-y;
  }

  /* Each page sits in its own row, so a page's place never depends on how
     wide the others are. A page that fits gets a row as wide as the viewport
     that sticks to it while a wider page is panned. A wider page gets half a
     viewport of gutter on each side, so any part of it can be panned to the
     middle, and starts where every other wide page starts. */
  :global(.pdf-page-column) {
    align-items: flex-start;
  }

  :global(.pdf-page-row) {
    display: flex;
    justify-content: center;
    box-sizing: content-box;
    padding-inline: calc(var(--pdf-viewport-width) / 2);
  }

  :global(.pdf-page-row.pdf-page-row-fits) {
    position: sticky;
    left: 0;
    width: var(--pdf-viewport-width);
    padding-inline: 0;
  }

  :global(.pdf-page-host.pdf-page-previewing) {
    overflow: hidden;
  }

  :global(.pdf-page-host .pdf-page-buffer) {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }

  :global(.pdf-page-host .pdf-page-buffer-active) {
    opacity: 1;
    pointer-events: auto;
  }

  :global(.pdf-page-host .pdf-page-buffer-pending) {
    opacity: 0;
    pointer-events: none;
  }

  :global(.pdf-page-host .page) {
    --user-unit: 1;
    --total-scale-factor: calc(var(--scale-factor) * var(--user-unit));
    --scale-round-x: 1px;
    --scale-round-y: 1px;
    direction: ltr;
    position: relative;
    overflow: visible;
    margin: 0;
    border: 0;
    background-clip: content-box;
    background-color: var(--page-bg-color);
  }

  :global(.pdf-page-host .canvasWrapper) {
    overflow: hidden;
    width: 100%;
    height: 100%;
  }

  :global(.pdf-page-host .canvasWrapper canvas) {
    position: absolute;
    top: 0;
    left: 0;
    display: block;
    width: 100%;
    height: 100%;
    margin: 0;
    contain: content;
  }

  :global(.pdf-page-host .textLayer) {
    color-scheme: only light;
    position: absolute;
    inset: 0;
    overflow: clip;
    line-height: 1;
    letter-spacing: normal;
    word-spacing: normal;
    text-align: initial;
    transform-origin: 0 0;
    -webkit-text-size-adjust: none;
    -moz-text-size-adjust: none;
    text-size-adjust: none;
    forced-color-adjust: none;
    caret-color: CanvasText;
    --min-font-size: 1;
    --text-scale-factor: calc(var(--total-scale-factor) * var(--min-font-size));
    --min-font-size-inv: calc(1 / var(--min-font-size));
  }

  :global(.pdf-page-host .textLayer :is(span, br)) {
    color: transparent;
    position: absolute;
    white-space: pre;
    cursor: text;
    transform-origin: 0% 0%;
    -webkit-user-select: text;
    -moz-user-select: text;
    user-select: text;
  }

  :global(.pdf-page-host .textLayer > :not(.markedContent)),
  :global(.pdf-page-host .textLayer .markedContent span:not(.markedContent)) {
    z-index: 1;
    --font-height: 0;
    font-size: calc(var(--text-scale-factor) * var(--font-height));
    --scale-x: 1;
    --rotate: 0deg;
    transform: rotate(var(--rotate)) scaleX(var(--scale-x))
      scale(var(--min-font-size-inv));
  }

  :global(.pdf-page-host .textLayer .markedContent) {
    display: contents;
  }

  :global(.pdf-page-host .textLayer ::selection),
  :global(.pdf-page-host .textLayer br::selection) {
    background: transparent;
  }

  :global(.pdf-page-host .textLayer .endOfContent) {
    display: block;
    position: absolute;
    inset: 100% 0 0;
    z-index: 0;
    cursor: default;
    -webkit-user-select: none;
    -moz-user-select: none;
    user-select: none;
  }

  :global(.pdf-page-host .textLayer.selecting .endOfContent) {
    top: 0;
  }

  :global(.pdf-page-host .annotationLayer) {
    color-scheme: only light;
    position: absolute;
    inset: 0;
    z-index: 2;
    pointer-events: none;
    transform-origin: 0 0;
    --annotation-unfocused-field-background: color-mix(
      in oklch,
      var(--accent-brand) 13%,
      transparent
    );
    --input-focus-border-color: Highlight;
  }

  :global(.pdf-page-host .annotationLayer section) {
    position: absolute;
    box-sizing: border-box;
    text-align: initial;
    pointer-events: auto;
    transform-origin: 0 0;
    user-select: none;
  }

  :global(.pdf-page-host .annotationLayer .textWidgetAnnotation input),
  :global(.pdf-page-host .annotationLayer .textWidgetAnnotation textarea),
  :global(.pdf-page-host .annotationLayer .choiceWidgetAnnotation select),
  :global(.pdf-page-host .annotationLayer .buttonWidgetAnnotation input) {
    width: 100%;
    height: 100%;
    margin: 0;
    box-sizing: border-box;
    border: 2px solid transparent;
    background: var(--annotation-unfocused-field-background);
    color: CanvasText;
    font: calc(9px * var(--total-scale-factor)) sans-serif;
    vertical-align: top;
  }

  :global(.pdf-page-host .annotationLayer .textWidgetAnnotation textarea) {
    resize: none;
  }

  :global(.pdf-page-host .annotationLayer .textWidgetAnnotation input:focus),
  :global(.pdf-page-host .annotationLayer .textWidgetAnnotation textarea:focus),
  :global(
    .pdf-page-host .annotationLayer .choiceWidgetAnnotation select:focus
  ) {
    border-color: var(--input-focus-border-color);
    border-radius: 2px;
    background: white;
    outline: 1px solid Canvas;
  }

  :global(.pdf-page-host .annotationLayer .buttonWidgetAnnotation input) {
    appearance: auto;
  }

  :global(
    .pdf-page-host .annotationLayer .textWidgetAnnotation input[disabled]
  ),
  :global(
    .pdf-page-host .annotationLayer .textWidgetAnnotation textarea[disabled]
  ),
  :global(
    .pdf-page-host .annotationLayer .choiceWidgetAnnotation select[disabled]
  ),
  :global(
    .pdf-page-host .annotationLayer .buttonWidgetAnnotation input[disabled]
  ) {
    background: transparent;
    cursor: not-allowed;
  }

  :global(.pdf-page-host .annotationLayer .linkAnnotation > a),
  :global(
    .pdf-page-host .annotationLayer .buttonWidgetAnnotation.pushButton > a
  ) {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }

  :global(.pdf-page-host .canvasWrapper .selection) {
    position: absolute;
    top: 0;
    left: 0;
    width: 100%;
    height: 100%;
    pointer-events: none;
    background: var(--highlight-selection);
  }

  :global(.pdf-page-host .pdf-app-annotation-layer) {
    position: absolute;
    inset: 0;
    z-index: 3;
    overflow: clip;
    touch-action: none;
  }

  :global(.pdf-page-host .pdf-app-annotation) {
    position: absolute;
    box-sizing: border-box;
    border-radius: 2px;
    cursor: pointer;
    pointer-events: auto;
  }

  :global(.pdf-page-host .pdf-app-annotation:focus-visible) {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }

  :global(.pdf-page-host .pdf-app-annotation-highlight) {
    background: var(--annotation-color);
    opacity: var(--annotation-opacity);
  }

  :global(.pdf-page-host .pdf-app-annotation-comment) {
    border: 2px solid var(--annotation-color);
    background: color-mix(
      in srgb,
      var(--annotation-color) calc(var(--annotation-opacity) * 100%),
      transparent
    );
  }

  :global(.pdf-page-host .pdf-app-annotation-signature) {
    background: transparent;
    padding: 0;
  }

  :global(.pdf-page-host .pdf-app-annotation-ink) {
    background: transparent;
  }

  :global(.pdf-page-host .pdf-app-stroke-svg) {
    display: block;
    width: 100%;
    height: 100%;
    overflow: visible;
    pointer-events: none;
  }

  :global(.pdf-page-host .pdf-app-ink-preview) {
    position: absolute;
    inset: 0;
    overflow: visible;
    pointer-events: none;
  }

  /* Ink/signature nodes are draggable in select mode. */
  :global(.pdf-page-host .pdf-app-annotation-movable) {
    cursor: grab;
  }

  :global(.pdf-page-host .pdf-app-annotation-moving) {
    cursor: grabbing;
    z-index: 4;
  }

  :global(.pdf-page-host .pdf-app-annotation-preview) {
    outline: 1px dashed color-mix(in srgb, var(--foreground) 70%, transparent);
    background: color-mix(in oklch, var(--highlight-search) 45%, transparent);
  }

  :global(.pdf-page-host .pdf-app-annotation-selected),
  :global(.pdf-page-host .pdf-app-annotation-selection) {
    outline: 2px solid color-mix(in srgb, var(--ring) 85%, transparent);
    outline-offset: 2px;
  }

  :global(.pdf-page-host .pdf-app-annotation-selection) {
    position: absolute;
    border-radius: 2px;
    pointer-events: none;
  }

  /* The frame stands in for the focus ring of the rects it surrounds. */
  :global(.pdf-page-host .pdf-app-annotation-framed:focus-visible) {
    outline: none;
  }

  :global(
    .pdf-page-host
      .pdf-app-annotation-layer:has(.pdf-app-annotation-framed:focus-visible)
      .pdf-app-annotation-selection
  ) {
    outline: 3px solid var(--ring);
  }

  :global(.pdf-page-host .pdf-app-annotation-resolved) {
    opacity: 0.36;
  }

  /* Link hover. The anchors are pdf.js's own link hotspots, inside the
     annotation layer (z-index 2), so they are only clickable in select mode
     when the app layer above passes pointer events through. */
  :global(.pdf-page-host .annotationLayer .linkAnnotation > a:hover) {
    border-radius: 2px;
    background: color-mix(in srgb, var(--ring) 18%, transparent);
    box-shadow: 0 0 0 1px color-mix(in srgb, var(--ring) 55%, transparent);
  }

  /* Search-hit overlay: non-interactive translucent boxes. */
  :global(.pdf-page-host .pdf-search-layer) {
    position: absolute;
    inset: 0;
    z-index: 2;
    overflow: clip;
    pointer-events: none;
  }

  :global(.pdf-page-host .pdf-search-hit) {
    position: absolute;
    border-radius: 1px;
    background: var(--highlight-search);
    mix-blend-mode: multiply;
  }

  :global(.pdf-page-host .pdf-search-hit-active) {
    background: var(--highlight-search-active);
    box-shadow: 0 0 0 1px var(--highlight-search-active-outline);
  }
</style>
