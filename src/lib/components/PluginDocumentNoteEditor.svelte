<script lang="ts">
  import {
    checkpointBrowserNote,
    captureBrowserAcknowledgement
  } from '$lib/browser/recovery';
  import { createSaveScheduler } from '$lib/editor/save-scheduler';
  import { onDestroy, untrack } from 'svelte';
  import type { EditorView } from '@codemirror/view';
  import { AlertTriangle, Loader2, RefreshCw } from '@lucide/svelte';
  import { loadNote, type Note } from '$lib/api';
  import {
    isStaleNote,
    onRemoteNoteChange,
    rebaseText
  } from '$lib/notes/remote-change';
  import type { NoteKind } from '$lib/api';
  import { createHistoryCapture } from '$lib/history/capture-scheduler';
  import { noteHistoryEnabled } from '$lib/history/enabled';
  import { registerNoteHistory } from '$lib/stores/note-history-bridge.svelte';
  import {
    pluginsArtifactsStatus,
    pluginsDownloadArtifact,
    pluginsNativeServiceStatus,
    pluginsNativeToolStatus,
    pluginsReadArtifact
  } from '$lib/api/plugins';
  import { isTauri } from '$lib/api/core';
  import { runPluginScript } from '$lib/plugins/run-script';
  import { isMobile } from '$lib/platform';
  import { base64ToBytes } from '$lib/editor/base64';
  import { tUi } from '$lib/settings/i18n.svelte';
  import {
    PreviewServiceController,
    previewProxyUrl,
    PREVIEW_PROXY_READY
  } from '$lib/plugins/preview-service';
  import PluginPdfPreview from './PluginPdfPreview.svelte';
  import TrashBanner from './note-editor/TrashBanner.svelte';
  import ViewOnlyBanner from './note-editor/ViewOnlyBanner.svelte';
  import { setNoteBody, tree } from '$lib/stores/tree.svelte';
  import {
    clearNoteStatus,
    setNoteStatus,
    type SavingState
  } from '$lib/stores/note-status.svelte';
  import { collectionScopeIsReadOnly } from '$lib/stores/note-source.svelte';
  import { pluginById, pluginNoteKind } from '$lib/plugins/registry.svelte';
  import { resolvePluginStringOptional } from '$lib/plugins/plugin-i18n';
  import { readPluginFile } from '$lib/plugins/plugin-files';
  import { getSettingValue } from '$lib/settings/store.svelte';
  import SourceEditor from '$lib/editor/source/SourceEditor.svelte';
  import {
    checkSegments,
    spellcheckEnabled,
    subscribeDiagnosticsInvalidated,
    suggestFor,
    usesBrowserSpellcheck
  } from '$lib/diagnostics/editor-diagnostics.svelte';
  import {
    closeDiagnosticPopover,
    diagnosticAnchorFrom,
    openDiagnosticPopover,
    type DiagnosticMenuContext
  } from '$lib/diagnostics/popover-bridge.svelte';
  // Aliased: this component already has a `Diagnostic` — the render errors a
  // plugin's compiler reports, which are a different thing entirely.
  import type { Diagnostic as TextDiagnostic } from '$lib/diagnostics/types';
  import EditorModeToggle from '$lib/editor/source/EditorModeToggle.svelte';
  import {
    coerceViewMode,
    nextViewMode,
    type EditorViewMode
  } from '$lib/editor/source/view-mode';
  import { splitAvailable } from '$lib/editor/source/split-available.svelte';
  import {
    redoSource,
    undoSource
  } from '$lib/editor/source/plugin-source-actions';
  import {
    APP_REDO_COMMAND,
    APP_UNDO_COMMAND,
    registerEditor,
    unregisterEditor,
    type EditorListener
  } from '$lib/hotkeys/bus.svelte';
  import PluginSourceToolbar from './PluginSourceToolbar.svelte';
  import { toErrorMessage } from '$lib/api/errors';

  interface Props {
    noteId: string;
    noteKind?: string | null;
  }

  type DiagnosticSeverity = 'info' | 'warning' | 'error';

  interface Diagnostic {
    message: string;
    severity?: DiagnosticSeverity;
  }

  interface WebviewArtifactPayload {
    id: string;
    kind: string;
    fileName: string;
    bytes: Uint8Array;
  }

  let { noteId, noteKind }: Props = $props();

  let source = $state('');
  let loading = $state(true);
  let rendering = $state(false);
  let loadError = $state<string | null>(null);
  let renderError = $state<string | null>(null);
  let previewText = $state('');
  let previewMime = $state('text/plain');
  // Decoded binary preview (e.g. a PDF from typst), rendered by PluginPdfPreview
  // instead of the srcdoc iframe. Null for text/svg/html previews.
  let previewData = $state<Uint8Array | null>(null);
  let diagnostics = $state<Diagnostic[]>([]);
  let renderTimer: ReturnType<typeof setTimeout> | null = null;
  let loadToken = 0;
  let renderToken = 0;
  let destroyed = false;
  let viewMode = $state<EditorViewMode>('split');
  let viewModeSeed = '';
  let editorRegionEl: HTMLDivElement | null = $state(null);
  let previewIframe: HTMLIFrameElement | null = $state(null);
  let sourceEditor = $state<{
    setText: (text: string) => void;
    flush: () => void;
    focus: () => void;
    getView: () => EditorView | null;
  } | null>(null);
  let editorListener: EditorListener | null = null;
  let webviewLoadToken = 0;
  let webviewInitSent = false;
  let webviewInitialized = false;
  let webviewEntry = '';
  let webviewArtifacts: WebviewArtifactPayload[] = [];

  // Native-tool render gating: when a note kind declares `requiresNativeTool`
  // the host checks the binary is available before ever rendering. If it isn't
  // (not installed, or mobile or a browser) the editor drops to source-only.
  type ToolState = 'unknown' | 'checking' | 'available' | 'unavailable';
  let toolState = $state<ToolState>('unknown');
  let toolBinaryName = $state('');
  let toolCheckToken = 0;
  // Nowhere to install a native tool, so no point asking the user to.
  const noNativeTools = isMobile() || !isTauri();

  // Live preview service (e.g. tinymist): when its binary is available the
  // editor loads the service's own frontend in an iframe with click-to-source,
  // instead of the `export` (PDF) renderer.
  let serviceState = $state<ToolState>('unknown');
  let serviceDataUrl = $state<string | null>(null);
  let serviceProxyUrl = $state<string | null>(null);
  let serviceController: PreviewServiceController | null = null;
  let serviceCheckToken = 0;
  // The iframe loads directly by default. Opt-in themed services use our
  // reverse proxy; if its readiness beacon doesn't arrive, we fall back to the
  // service URL directly so the preview still works.
  let proxyState = $state<'off' | 'trying' | 'ok' | 'fallback'>('off');
  /* Mirrors --surface-1 in dark mode (what --background resolves to). Only
     used if the live token read below fails; see docs/internal/theming.md. */
  const PREVIEW_BG_FALLBACK = 'oklch(0.185 0.003 286.2)';
  let previewBg = $state(PREVIEW_BG_FALLBACK);
  let previewFg = $state('rgb(255,255,255)');
  let previewGutter = $state('12px');
  let previewScrollbar = $state('rgba(255,255,255,0.3)');
  let proxyFallbackTimer: ReturnType<typeof setTimeout> | null = null;

  const contributionRef = $derived(pluginNoteKind(noteKind));
  const viewModeLabels = $derived.by(() => {
    const ref = contributionRef;
    const keys = ref?.contribution.viewModeLabelKeys;
    const labels: Partial<Record<EditorViewMode, string>> = {};
    if (!ref || !keys) return labels;
    for (const mode of ['wysiwyg', 'source', 'split'] as const) {
      const label = resolvePluginStringOptional(ref.pluginId, keys[mode]);
      if (label) labels[mode] = label;
    }
    return labels;
  });
  const storedNoteKind = $derived(contributionRef?.noteKind ?? noteKind ?? '');
  const sourceLanguage = $derived(
    contributionRef?.contribution.sourceLanguage ?? 'text'
  );
  const debounceMs = $derived(
    contributionRef?.contribution.render.debounceMs ?? 250
  );
  const autoPairEnabled = $derived(
    (getSettingValue('editor.autoPair') as boolean | undefined) ?? true
  );

  // Changing the language set or installing a dictionary changes the answer
  // for text nobody has touched. `startSpellcheckSettingsWatcher` sees that
  // for the whole app and invalidates; this surface just listens, the same
  // way the Markdown editor does.

  /**
   * Open the shared suggestion popover on a right-clicked squiggle.
   *
   * Identical to the Markdown editor's handler because it has to be: a
   * plugin-owned document is a different note kind, not a different feature,
   * and the user gets the same menu, the same suggestions and the same
   * personal dictionary here as anywhere else.
   */
  function handleDiagnosticMenu(
    diagnostic: TextDiagnostic,
    event: MouseEvent,
    context: DiagnosticMenuContext
  ) {
    openDiagnosticPopover(
      { diagnostic, anchor: diagnosticAnchorFrom(event), ...context },
      suggestFor
    );
  }
  const sourceTabSize = $derived.by(() => {
    const v = Number(getSettingValue('editor.tabSize'));
    return Number.isFinite(v) && v > 0 ? Math.min(8, v) : 2;
  });
  const iframeSrcdoc = $derived(buildPreviewDocument(previewMime, previewText));
  const webviewPreview = $derived(contributionRef?.contribution.render.webview);
  const previewSrcdoc = $derived(
    webviewPreview ? buildWebviewPreviewDocument() : iframeSrcdoc
  );
  const requiredToolId = $derived(
    contributionRef?.contribution.render.requiresNativeTool
  );
  const previewServiceId = $derived(
    contributionRef?.contribution.render.previewService
  );
  // A live preview service (e.g. tinymist) takes over when its binary is present.
  const serviceUsable = $derived(
    !!previewServiceId && serviceState === 'available'
  );
  // What the live-preview iframe loads: direct by default; a service can opt
  // into the host theme-injecting proxy and still fall back to direct if needed.
  const serviceIframeSrc = $derived.by(() => {
    if (!serviceDataUrl) return null;
    if (serviceProxyUrl && proxyState !== 'off' && proxyState !== 'fallback') {
      return previewProxyUrl(
        serviceProxyUrl,
        previewBg,
        previewFg,
        previewGutter,
        previewScrollbar
      );
    }
    return serviceDataUrl;
  });
  // Preview is blocked (source-only) only when neither the live service nor the
  // declared PDF tool is available.
  const previewBlocked = $derived(
    !serviceUsable && !!requiredToolId && toolState !== 'available'
  );
  const showSource = $derived(previewBlocked || viewMode !== 'wysiwyg');
  const showPreview = $derived(!previewBlocked && viewMode !== 'source');
  const splitMode = $derived(showSource && showPreview);

  // A trashed note (or one inside a trashed folder) is read-only: the source
  // editor + its formatting toolbar lock and a banner explains why. A note in a
  // view-only shared scope locks the same way with a neutral banner. Both gate
  // on `tree.ready` so the banner doesn't flash before the tree hydrates. When
  // the note has vanished from the tree (purged remotely mid-session) we treat
  // it as trashed rather than let edits race a save that will fail.
  const isTrashed = $derived.by(() => {
    if (!tree.ready) return false;
    return !tree.isLive(noteId);
  });
  const isReadOnlyScope = $derived.by(() => {
    if (!tree.ready) return false;
    const note = tree.notesById[noteId];
    if (!note) return false;
    return collectionScopeIsReadOnly(
      note.parent_collection_id,
      tree.collectionsById
    );
  });
  const isReadOnly = $derived(isTrashed || isReadOnlyScope);
  let savingState = $state<SavingState>('idle');

  $effect(() => {
    setNoteStatus(noteId, {
      collabConfigured: false,
      collabOnline: false,
      savingState,
      isTrashed,
      readOnly: isReadOnlyScope
    });
  });

  // ---- History ----
  // A plugin document note is edited as plain source text in `body`; this editor
  // has no Yjs doc of its own. (The backend still mirrors each body save into a
  // v1 Y.Text `yrs_state`, but nothing here reads it.) So capture the source
  // text directly rather than the backend's body-derived Yjs envelope, which we
  // couldn't decode on restore without pulling Yjs into this editor. Gated by
  // the in-code `noteHistoryEnabled` switch like every other kind.
  const historyOn = $derived(noteHistoryEnabled(storedNoteKind));
  const historyCapture = createHistoryCapture({
    noteId: () => noteId,
    label: 'plugin-note',
    isTrashed: () => isReadOnly,
    isReady: () => !loading && !loadError && !!contributionRef && historyOn,
    mode: 'debounce',
    snapshotNowRequiresDirty: true,
    snapshot: () => source,
    noteKind: () => storedNoteKind as NoteKind
  });

  /** Apply a history version back into the live source editor and persist it. */
  function restoreHistorySnapshot(snapshot: string): void {
    source = snapshot;
    // `setText` is tagged External, so it doesn't echo back as a user edit.
    sourceEditor?.setText(snapshot);
    void saveScheduler.saveNow().catch((error) => {
      console.error('[plugin-note] save failed', error);
    });
    if (serviceController) serviceController.updateBody(snapshot);
    else scheduleRender(0);
  }

  // Register the live editor with the History sidebar while the note is open and
  // history is enabled for its kind. Re-runs on note change (registerNoteHistory
  // returns the unregister, used as the effect cleanup).
  $effect(() => {
    if (!historyOn) return;
    return registerNoteHistory(noteId, {
      currentSnapshot: () => source,
      restoreSnapshot: (snapshot) => restoreHistorySnapshot(snapshot),
      snapshotNow: () => historyCapture.snapshotNow()
    });
  });

  $effect(() => {
    const ref = contributionRef;
    if (!ref) return;
    const key = `${noteId}:${ref.pluginId}`;
    if (viewModeSeed === key) return;
    viewMode = coerceViewMode(
      getSettingValue(`plugins.${ref.pluginId}.default-view-mode`) ?? 'split',
      splitAvailable()
    );
    viewModeSeed = key;
  });

  // Check the declared native tool's availability whenever the owning plugin /
  // required tool changes. Result gates the preview (see `previewBlocked`).
  $effect(() => {
    const ref = contributionRef;
    const toolId = requiredToolId;
    if (!ref || !toolId) {
      toolState = 'unknown';
      return;
    }
    void checkTool(ref.pluginId, toolId);
  });

  async function checkTool(pluginId: string, toolId: string) {
    const token = ++toolCheckToken;
    toolState = 'checking';
    try {
      const status = await pluginsNativeToolStatus(pluginId, toolId);
      if (destroyed || token !== toolCheckToken) return;
      toolBinaryName = status.binaryName;
      toolState = status.available ? 'available' : 'unavailable';
      if (status.available) scheduleRender(0);
    } catch {
      if (destroyed || token !== toolCheckToken) return;
      toolState = 'unavailable';
    }
  }

  function recheckTool() {
    const ref = contributionRef;
    if (ref && requiredToolId) void checkTool(ref.pluginId, requiredToolId);
  }

  // Check whether the declared live-preview service's binary is available.
  $effect(() => {
    const ref = contributionRef;
    const serviceId = previewServiceId;
    if (!ref || !serviceId || noNativeTools) {
      serviceState = noNativeTools && serviceId ? 'unavailable' : 'unknown';
      return;
    }
    const token = ++serviceCheckToken;
    serviceState = 'checking';
    void (async () => {
      try {
        const status = await pluginsNativeServiceStatus(
          ref.pluginId,
          serviceId
        );
        if (destroyed || token !== serviceCheckToken) return;
        serviceState = status.available ? 'available' : 'unavailable';
      } catch {
        if (destroyed || token !== serviceCheckToken) return;
        serviceState = 'unavailable';
      }
    })();
  });

  // Start / stop the live preview server for this note. Runs once the service
  // is confirmed available and the note body has loaded; torn down on note
  // change or teardown. `source` is read untracked so edits don't restart it.
  $effect(() => {
    const ref = contributionRef;
    const serviceId = previewServiceId;
    if (!ref || !serviceId || serviceState !== 'available' || loading) return;
    const controller = new PreviewServiceController({
      pluginId: ref.pluginId,
      serviceId,
      sessionKey: `${ref.pluginId}:${noteId}`,
      jumpEvent: previewServiceJumpEvent(ref.pluginId, serviceId),
      onJump: (jump) => jumpToSource(jump.line, jump.column),
      onReady: (url, proxyUrl) => {
        if (destroyed) return;
        serviceDataUrl = url;
        serviceProxyUrl = proxyUrl;
        if (proxyUrl) {
          startProxyAttempt();
        } else {
          proxyState = 'off';
          if (proxyFallbackTimer) clearTimeout(proxyFallbackTimer);
        }
      },
      onError: (message) => {
        if (!destroyed) renderError = message;
      },
      settings: pluginSettingsSnapshot(ref.pluginId)
    });
    serviceController = controller;
    void controller.start(untrack(() => source));
    return () => {
      controller.dispose();
      if (serviceController === controller) serviceController = null;
      serviceDataUrl = null;
      serviceProxyUrl = null;
      proxyState = 'off';
      if (proxyFallbackTimer) clearTimeout(proxyFallbackTimer);
    };
  });

  /** Read app theme values to mirror inside the proxied preview iframe. */
  function readPreviewTheme(): {
    bg: string;
    fg: string;
    gutter: string;
    scrollbar: string;
  } {
    try {
      const probe = document.createElement('div');
      probe.className = 'p-3 text-foreground';
      probe.style.cssText =
        'position:absolute;left:-9999px;top:-9999px;width:1px;height:1px';
      document.body.appendChild(probe);
      const style = getComputedStyle(probe);
      const rootStyle = getComputedStyle(document.documentElement);
      const bodyStyle = getComputedStyle(document.body);
      const bg =
        rootStyle.getPropertyValue('--background').trim() ||
        bodyStyle.getPropertyValue('--background').trim() ||
        PREVIEW_BG_FALLBACK;
      const gutter = style.paddingTop || '12px';
      const fg = style.color || 'rgb(255,255,255)';
      probe.remove();
      return {
        bg,
        fg,
        gutter,
        scrollbar: colorWithAlpha(fg, 0.3)
      };
    } catch {
      return {
        bg: PREVIEW_BG_FALLBACK,
        fg: 'rgb(255,255,255)',
        gutter: '12px',
        scrollbar: 'rgba(255,255,255,0.3)'
      };
    }
  }

  function colorWithAlpha(color: string, alpha: number): string {
    if (color.startsWith('rgb(')) {
      return color.replace(/^rgb\((.*)\)$/i, `rgba($1,${alpha})`);
    }
    if (color.startsWith('rgba(')) {
      return color.replace(/^rgba\((.*),\s*[\d.]+\)$/i, `rgba($1,${alpha})`);
    }
    return color;
  }

  // Optimistically load through the theme-injecting proxy; if its readiness
  // beacon (an injected inline script) hasn't fired shortly, a webview has
  // rejected our CSP — fall back to loading the server directly.
  function refreshPreviewTheme() {
    const theme = readPreviewTheme();
    previewBg = theme.bg;
    previewFg = theme.fg;
    previewGutter = theme.gutter;
    previewScrollbar = theme.scrollbar;
  }

  function startProxyAttempt() {
    proxyState = 'trying';
    refreshPreviewTheme();
    if (proxyFallbackTimer) clearTimeout(proxyFallbackTimer);
    proxyFallbackTimer = setTimeout(() => {
      if (!destroyed && proxyState === 'trying') proxyState = 'fallback';
    }, 4000);
  }

  $effect(() => {
    if (!serviceProxyUrl || proxyState === 'off' || proxyState === 'fallback') {
      return;
    }
    refreshPreviewTheme();

    const refresh = () => refreshPreviewTheme();
    const observer = new MutationObserver(refresh);
    const options: MutationObserverInit = {
      attributes: true,
      attributeFilter: ['class', 'style', 'data-theme']
    };
    observer.observe(document.documentElement, options);
    if (document.body) observer.observe(document.body, options);

    const media = window.matchMedia?.('(prefers-color-scheme: dark)');
    media?.addEventListener('change', refresh);

    return () => {
      observer.disconnect();
      media?.removeEventListener('change', refresh);
    };
  });

  $effect(() => {
    function onProxyMessage(event: MessageEvent) {
      const data = event.data as Record<string, unknown> | null;
      if (data && data.type === PREVIEW_PROXY_READY) {
        if (proxyFallbackTimer) clearTimeout(proxyFallbackTimer);
        if (!destroyed) proxyState = 'ok';
      }
    }
    window.addEventListener('message', onProxyMessage);
    return () => window.removeEventListener('message', onProxyMessage);
  });

  /**
   * Snapshot the plugin's own settings as `id → stringified value` (stored value
   * or manifest default), fed into `{setting:<id>}` placeholders in a preview
   * service's launch args — e.g. tinymist `--partial-rendering {setting:partial-rendering}`.
   * Read once when the server starts; a changed setting applies on the next start.
   */
  function pluginSettingsSnapshot(pluginId: string): Record<string, string> {
    const manifest = pluginById(pluginId)?.manifest;
    const snapshot: Record<string, string> = {};
    for (const section of manifest?.contributes.settings ?? []) {
      for (const setting of section.settings) {
        const value =
          getSettingValue(`plugins.${pluginId}.${setting.id}`) ??
          setting.default;
        if (value !== undefined && value !== null) {
          snapshot[setting.id] = String(value);
        }
      }
    }
    return snapshot;
  }

  /** Resolve the manifest-declared control-plane jump event name for a service. */
  function previewServiceJumpEvent(
    pluginId: string,
    serviceId: string
  ): string {
    const service = pluginById(
      pluginId
    )?.manifest.contributes.nativeServices?.find((s) => s.id === serviceId);
    return service?.protocol?.jumpEvent ?? 'editorScrollTo';
  }

  /** Move the source-editor caret to a 0-indexed (line, column). */
  function jumpToSource(line: number, column: number) {
    const view = sourceEditor?.getView();
    if (!view) return;
    const lineNo = Math.min(view.state.doc.lines, Math.max(1, line + 1));
    const lineObj = view.state.doc.line(lineNo);
    const pos = Math.min(lineObj.to, lineObj.from + Math.max(0, column));
    view.dispatch({ selection: { anchor: pos }, scrollIntoView: true });
    view.focus();
  }

  $effect(() => {
    const id = noteId;
    const kind = noteKind;
    const token = ++loadToken;
    loading = true;
    loadError = null;
    renderError = null;
    diagnostics = [];
    void (async () => {
      try {
        const note = await loadNote(id);
        if (destroyed || token !== loadToken) return;
        source = note.body ?? '';
        stored = { id, body: source, revision: note.revision };
        if (kind && note.note_kind !== kind) {
          loadError = `Expected ${kind}, found ${note.note_kind}.`;
          return;
        }
        scheduleRender(0);
      } catch (err) {
        if (destroyed || token !== loadToken) return;
        loadError = toErrorMessage(err);
      } finally {
        if (!destroyed && token === loadToken) loading = false;
      }
      // Baseline-on-open, once `loading` is false so the capture's readiness
      // check passes: an opened-but-unedited note still starts its timeline
      // (deduped on reopen), and it doesn't mark the note dirty.
      if (!destroyed && token === loadToken && !loadError) {
        void historyCapture.baseline();
      }
    })();
  });

  $effect(() => {
    const region = editorRegionEl;
    if (!region) return;
    const listener: EditorListener = {
      kind: 'plugin',
      host: region,
      noteId,
      onCommand: (id) => {
        if (id !== APP_UNDO_COMMAND && id !== APP_REDO_COMMAND) return false;
        const view = sourceEditor?.getView() ?? null;
        if (!view) return false;
        (id === APP_UNDO_COMMAND ? undoSource : redoSource)(view);
        return true;
      }
    };
    editorListener = listener;
    const promote = () => untrack(() => registerEditor(listener));
    untrack(() => registerEditor(listener));
    region.addEventListener('focusin', promote);
    return () => {
      region.removeEventListener('focusin', promote);
      untrack(() => unregisterEditor(listener));
      if (editorListener === listener) editorListener = null;
    };
  });

  $effect(() => {
    const ref = contributionRef;
    const webview = ref?.contribution.render.webview;
    const token = ++webviewLoadToken;
    webviewInitSent = false;
    webviewInitialized = false;
    webviewEntry = '';
    webviewArtifacts = [];
    if (!ref || !webview) return;
    void (async () => {
      try {
        const entry = await readPluginFile(ref.pluginId, webview.entry);
        if (destroyed || token !== webviewLoadToken) return;
        if (entry === null) {
          throw new Error(
            `Plugin preview entry '${webview.entry}' was not found.`
          );
        }
        const artifacts = await loadWebviewArtifacts(
          ref.pluginId,
          webview.artifacts ?? []
        );
        if (destroyed || token !== webviewLoadToken) return;
        webviewEntry = entry;
        webviewArtifacts = artifacts;
        sendWebviewInit();
        scheduleRender(0);
      } catch (err) {
        if (destroyed || token !== webviewLoadToken) return;
        renderError = toErrorMessage(err);
      }
    })();
  });

  $effect(() => {
    if (!webviewPreview) return;
    const iframe = previewIframe;
    if (!iframe) return;
    webviewInitSent = false;
    webviewInitialized = false;
    const onLoad = () => {
      sendWebviewInit();
      scheduleRender(0);
    };
    iframe.addEventListener('load', onLoad);
    return () => iframe.removeEventListener('load', onLoad);
  });

  function onSourceInput(value: string) {
    // A read-only (trashed / view-only) editor never emits input, but guard
    // anyway so no stray edit can schedule a save the note can't accept.
    if (isReadOnly) return;
    source = value;
    scheduleSave();
    historyCapture.schedule();
    // A live preview service recompiles from the pushed body; the `export`
    // renderer only runs when no service is driving the preview.
    if (serviceController) serviceController.updateBody(value);
    else scheduleRender(debounceMs);
  }

  function cycleViewMode() {
    viewMode = nextViewMode(viewMode, splitAvailable());
  }

  $effect(() => saveScheduler.subscribeSuspend());

  const saveScheduler = createSaveScheduler({
    canSave: () => !isReadOnly,
    checkpoint: () =>
      checkpointBrowserNote(() =>
        !isReadOnly
          ? {
              id: noteId,
              body: source
            }
          : null
      ),
    capture: captureSave,
    onError: (error) => {
      savingState = 'error';
      console.error('[PluginDocumentNoteEditor] save failed', error);
    }
  });
  function scheduleSave() {
    saveScheduler.schedule();
    savingState = saveScheduler.pending ? 'pending' : 'idle';
  }

  function captureSave(): (() => Promise<void>) | null {
    if (isReadOnly) return null;
    const capturedNoteId = noteId;
    const capturedSource = source;
    const acknowledge = captureBrowserAcknowledgement(capturedNoteId);
    // What this text was made from goes with it. By the time the save runs,
    // a sync may have moved `stored` on, or another note may be open.
    let base =
      stored.id === capturedNoteId
        ? { body: stored.body, revision: stored.revision }
        : undefined;
    const capturedFrom = base?.revision;
    let text = capturedSource;
    async function persist() {
      // A save captured while an earlier one was on its way was typed on
      // top of that one's text. Its own edits are what it added since, and
      // they go on top of what the earlier save stored.
      const earlier = lastSave;
      if (
        base &&
        earlier?.noteId === capturedNoteId &&
        earlier.from === base.revision &&
        earlier.revision !== earlier.from
      ) {
        text = rebaseText(earlier.draft, text, earlier.body);
        base = { body: earlier.body, revision: earlier.revision };
      }
      for (;;) {
        try {
          const saved = await setNoteBody(
            capturedNoteId,
            text,
            acknowledge.token,
            base?.revision
          );
          if (capturedFrom !== undefined && saved.revision !== undefined) {
            lastSave = {
              noteId: capturedNoteId,
              from: capturedFrom,
              draft: capturedSource,
              body: text,
              revision: saved.revision
            };
          }
          if (stored.id === capturedNoteId) {
            stored = {
              id: capturedNoteId,
              body: text,
              revision: saved.revision
            };
          }
          break;
        } catch (error) {
          if (!base || !isStaleNote(error)) throw error;
          // A sync changed the note since. Put this edit on top of what is
          // there now and save that. It finishes here: the editor may be
          // closing, with nothing left to schedule another save.
          const fresh = await loadNote(capturedNoteId);
          showFresh(fresh);
          const theirs = fresh.body ?? '';
          text = rebaseText(base.body, text, theirs);
          base = { body: theirs, revision: fresh.revision };
        }
      }
    }
    return async () => {
      savingState = 'saving';
      saving += 1;
      try {
        await persist();
      } finally {
        saving -= 1;
        const held = heldBack;
        heldBack = undefined;
        if (held && !saving) takeIn(held);
      }
      acknowledge();
      savingState = 'saved';
    };
  }

  /**
   * Saves of this editor on their way. A pull can hold one before its answer
   * comes, so what a pull brings meanwhile waits for that answer, which says
   * what was stored.
   */
  let saving = 0;
  let heldBack: Note | undefined;

  /**
   * This editor's latest save: the revision its text was captured at, that
   * text (`draft`), and what was stored for it, which differs when a sync
   * had changed the note.
   */
  let lastSave:
    | {
        noteId: string;
        from: number;
        draft: string;
        body: string;
        revision: number;
      }
    | undefined;

  /** The note as last loaded or saved here: what the next save is made from. */
  let stored: { id: string; body: string; revision?: number } = {
    id: '',
    body: ''
  };

  /**
   * The note changed in the database, by a sync. Show the new text, with the
   * edits made here since the last save put back on top of it.
   */
  function takeIn(fresh: Note): void {
    if (!saving) showFresh(fresh);
    // Loads can finish out of order.
    else if ((fresh.revision ?? 0) >= (heldBack?.revision ?? 0))
      heldBack = fresh;
  }

  function showFresh(fresh: Note): void {
    if (fresh.id !== noteId || stored.id !== noteId) return;
    if (
      fresh.revision !== undefined &&
      stored.revision !== undefined &&
      fresh.revision <= stored.revision
    )
      return;
    sourceEditor?.flush();
    const theirs = fresh.body ?? '';
    const merged = rebaseText(stored.body, source, theirs);
    stored = { id: fresh.id, body: theirs, revision: fresh.revision };
    if (merged !== source) {
      source = merged;
      sourceEditor?.setText(merged);
      if (serviceController) serviceController.updateBody(merged);
      else scheduleRender(0);
    }
    if (merged !== theirs) scheduleSave();
  }

  $effect(() => onRemoteNoteChange(() => noteId, takeIn));

  function scheduleRender(delay: number) {
    if (renderTimer) clearTimeout(renderTimer);
    renderTimer = setTimeout(() => {
      renderTimer = null;
      void renderNow();
    }, delay);
  }

  async function renderNow() {
    const ref = contributionRef;
    if (!ref) {
      renderError = tUi('editor.plugin.noOwner');
      previewText = '';
      diagnostics = [];
      return;
    }
    // The live preview service owns the preview when available — skip the
    // `export` (PDF) render entirely.
    if (serviceUsable) {
      rendering = false;
      return;
    }
    // A note kind that needs a native tool never renders until it's confirmed
    // present — the editor stays source-only instead.
    if (requiredToolId && toolState !== 'available') {
      rendering = false;
      return;
    }
    if (ref.contribution.render.webview) {
      renderWebviewNow(ref);
      return;
    }
    const token = ++renderToken;
    rendering = true;
    renderError = null;
    try {
      const raw = await runPluginScript(
        ref.pluginId,
        ref.contribution.render.export,
        {
          noteId,
          noteKind: ref.noteKind,
          body: source,
          sourceLanguage
        }
      );
      if (destroyed || token !== renderToken) return;
      // The renderer can report it can't run (e.g. the tool vanished mid-session);
      // treat that as unavailable so the editor falls back to source-only.
      if (
        raw &&
        typeof raw === 'object' &&
        (raw as Record<string, unknown>).sourceOnly
      ) {
        toolState = 'unavailable';
        previewText = '';
        previewData = null;
        diagnostics = [];
        return;
      }
      const parsed = parseRenderResult(
        raw,
        ref.contribution.render.previewMime ?? 'text/plain'
      );
      previewMime = parsed.mime;
      if (parsed.mime === 'application/pdf') {
        previewData = parsed.dataBase64
          ? base64ToBytes(parsed.dataBase64)
          : null;
        previewText = '';
      } else {
        previewData = null;
        previewText = parsed.text;
      }
      diagnostics = parsed.diagnostics;
    } catch (err) {
      if (destroyed || token !== renderToken) return;
      renderError = toErrorMessage(err);
      diagnostics = [];
    } finally {
      if (!destroyed && token === renderToken) rendering = false;
    }
  }

  async function loadWebviewArtifacts(
    pluginId: string,
    artifactIds: string[]
  ): Promise<WebviewArtifactPayload[]> {
    if (artifactIds.length === 0) return [];
    const statuses = await pluginsArtifactsStatus(pluginId);
    const byId = new Map(statuses.map((status) => [status.artifactId, status]));
    const out: WebviewArtifactPayload[] = [];
    for (const artifactId of artifactIds) {
      let status = byId.get(artifactId);
      if (!status)
        throw new Error(`Plugin artifact '${artifactId}' is not declared.`);
      if (!status.installed) {
        status = await pluginsDownloadArtifact(pluginId, artifactId);
      }
      const bytes = await pluginsReadArtifact(pluginId, artifactId);
      out.push({
        id: artifactId,
        kind: status.kind,
        fileName: status.fileName,
        bytes
      });
    }
    return out;
  }

  function sendWebviewInit() {
    if (!webviewPreview || !previewIframe?.contentWindow || !webviewEntry) {
      return;
    }
    if (webviewInitSent || webviewInitialized) return;
    webviewInitSent = true;
    previewIframe.contentWindow.postMessage(
      {
        type: 'mindstream-plugin-preview-init',
        entry: webviewEntry,
        artifacts: webviewArtifacts
      },
      '*'
    );
  }

  function renderWebviewNow(ref: NonNullable<typeof contributionRef>) {
    const token = ++renderToken;
    rendering = true;
    renderError = null;
    if (!previewIframe?.contentWindow || !webviewEntry) {
      rendering = false;
      return;
    }
    if (!webviewInitialized) sendWebviewInit();
    previewIframe.contentWindow.postMessage(
      {
        type: 'mindstream-plugin-preview-render',
        token,
        input: {
          noteId,
          noteKind: ref.noteKind,
          body: source,
          sourceLanguage
        }
      },
      '*'
    );
  }

  function onWebviewMessage(event: MessageEvent) {
    if (!previewIframe || event.source !== previewIframe.contentWindow) return;
    const raw = event.data;
    if (!raw || typeof raw !== 'object') return;
    const message = raw as Record<string, unknown>;
    if (message.type === 'mindstream-plugin-preview-ready') {
      sendWebviewInit();
      return;
    }
    if (message.type === 'mindstream-plugin-preview-initialized') {
      webviewInitialized = true;
      scheduleRender(0);
      return;
    }
    if (message.type !== 'mindstream-plugin-preview-result') return;
    if (typeof message.token !== 'number' || message.token !== renderToken) {
      return;
    }
    rendering = false;
    if (typeof message.error === 'string') {
      renderError = message.error;
      diagnostics = [];
      return;
    }
    renderError = null;
    diagnostics = Array.isArray(message.diagnostics)
      ? message.diagnostics
          .map(parseDiagnostic)
          .filter((d): d is Diagnostic => d !== null)
      : [];
  }

  function parseRenderResult(
    value: unknown,
    fallbackMime: string
  ): {
    mime: string;
    text: string;
    dataBase64?: string;
    diagnostics: Diagnostic[];
  } {
    if (typeof value === 'string') {
      return { mime: fallbackMime, text: value, diagnostics: [] };
    }
    if (!value || typeof value !== 'object') {
      return { mime: fallbackMime, text: '', diagnostics: [] };
    }
    const raw = value as Record<string, unknown>;
    const preview =
      raw.preview && typeof raw.preview === 'object'
        ? (raw.preview as Record<string, unknown>)
        : raw;
    const text =
      typeof preview.text === 'string'
        ? preview.text
        : typeof raw.html === 'string'
          ? raw.html
          : typeof raw.svg === 'string'
            ? raw.svg
            : typeof raw.markdown === 'string'
              ? raw.markdown
              : '';
    const mime =
      typeof preview.mime === 'string'
        ? preview.mime
        : typeof raw.previewMime === 'string'
          ? raw.previewMime
          : fallbackMime;
    const dataBase64 =
      typeof preview.dataBase64 === 'string'
        ? preview.dataBase64
        : typeof raw.dataBase64 === 'string'
          ? raw.dataBase64
          : undefined;
    const parsedDiagnostics = Array.isArray(raw.diagnostics)
      ? raw.diagnostics
          .map(parseDiagnostic)
          .filter((d): d is Diagnostic => d !== null)
      : [];
    return { mime, text, dataBase64, diagnostics: parsedDiagnostics };
  }

  function parseDiagnostic(value: unknown): Diagnostic | null {
    if (!value || typeof value !== 'object') return null;
    const raw = value as Record<string, unknown>;
    if (typeof raw.message !== 'string') return null;
    const severity =
      raw.severity === 'error' ||
      raw.severity === 'warning' ||
      raw.severity === 'info'
        ? raw.severity
        : 'info';
    return { message: raw.message, severity };
  }

  function buildPreviewDocument(mime: string, text: string): string {
    if (mime === 'text/html') {
      return text.trim() ? text : '<!doctype html><html><body></body></html>';
    }
    if (mime === 'image/svg+xml') {
      return `<!doctype html><html><body>${text}</body></html>`;
    }
    return `<!doctype html><html><body><pre>${escapeHtml(text)}</pre></body></html>`;
  }

  function buildWebviewPreviewDocument(): string {
    const previewDocumentTheme = readPreviewTheme();
    const scriptSources = [
      "'unsafe-inline'",
      'blob:',
      "'wasm-unsafe-eval'",
      ...(webviewPreview?.allowEval ? ["'unsafe-eval'"] : [])
    ].join(' ');
    return [
      '<!doctype html><html><head><meta charset="utf-8">',
      '<meta name="viewport" content="width=device-width,initial-scale=1">',
      `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src ${scriptSources}; style-src 'unsafe-inline'; img-src blob: data:; font-src blob: data:; worker-src blob:; connect-src 'none'">`,
      /* The iframe is a separate document, so app.css tokens do not reach it —
         the resolved values are read from the host and inlined instead. This
         used to hardcode a light page (#fff on #111827), which left every
         plugin webview preview stuck in light mode inside a dark app. */
      `<style>html,body,#plugin-preview-root{height:100%;margin:0}body{background:${previewDocumentTheme.bg};color:${previewDocumentTheme.fg};font:15px/1.55 system-ui,sans-serif}</style>`,
      '</head><body><div id="plugin-preview-root"></div>',
      '<scr',
      `ipt>${webviewBootstrapScript()}</scr`,
      'ipt></body></html>'
    ].join('');
  }

  function webviewBootstrapScript(): string {
    return `
const parentWindow = window.parent;
let modulePromise = null;
let pendingRender = null;
let artifactUrls = new Map();
function mimeForArtifact(artifact) {
  if (artifact.kind === 'wasm') return 'application/wasm';
  if (artifact.kind === 'webScript' || /\\.m?js$/i.test(artifact.fileName || '')) return 'text/javascript';
  return 'application/octet-stream';
}
function renderPreview(preview) {
  const root = document.getElementById('plugin-preview-root');
  if (!root) return;
  if (!preview) {
    root.textContent = '';
    return;
  }
  const mime = preview.mime || 'text/plain';
  const text = typeof preview.text === 'string' ? preview.text : '';
  if (mime === 'text/html' || mime === 'image/svg+xml') {
    root.innerHTML = text;
  } else {
    root.textContent = text;
  }
}
async function init(message) {
  for (const url of artifactUrls.values()) URL.revokeObjectURL(url);
  artifactUrls = new Map();
  const artifacts = {};
  for (const artifact of message.artifacts || []) {
    const blob = new Blob([artifact.bytes], { type: mimeForArtifact(artifact) });
    const url = URL.createObjectURL(blob);
    artifactUrls.set(artifact.id, url);
    artifacts[artifact.id] = {
      id: artifact.id,
      kind: artifact.kind,
      fileName: artifact.fileName,
      bytes: artifact.bytes,
      url
    };
  }
  const entryUrl = URL.createObjectURL(new Blob([message.entry], { type: 'text/javascript' }));
  modulePromise = import(entryUrl).then((mod) => {
    URL.revokeObjectURL(entryUrl);
    return { mod, artifacts };
  });
  await modulePromise;
  parentWindow.postMessage({ type: 'mindstream-plugin-preview-initialized' }, '*');
  if (pendingRender) {
    const next = pendingRender;
    pendingRender = null;
    void render(next);
  }
}
async function render(message) {
  if (!modulePromise) {
    pendingRender = message;
    return;
  }
  try {
    const { mod, artifacts } = await modulePromise;
    if (typeof mod.render !== 'function') throw new Error('Preview module must export render(input, ctx)');
    const result = await mod.render(message.input, {
      artifacts,
      root: document.getElementById('plugin-preview-root')
    });
    renderPreview(result && result.preview ? result.preview : result);
    parentWindow.postMessage({
      type: 'mindstream-plugin-preview-result',
      token: message.token,
      diagnostics: result && Array.isArray(result.diagnostics) ? result.diagnostics : []
    }, '*');
  } catch (err) {
    parentWindow.postMessage({
      type: 'mindstream-plugin-preview-result',
      token: message.token,
      error: err instanceof Error ? err.message : String(err)
    }, '*');
  }
}
window.addEventListener('message', (event) => {
  const message = event.data || {};
  if (message.type === 'mindstream-plugin-preview-init') void init(message);
  if (message.type === 'mindstream-plugin-preview-render') void render(message);
});
parentWindow.postMessage({ type: 'mindstream-plugin-preview-ready' }, '*');
`;
  }

  function escapeHtml(value: string): string {
    return value
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
  }

  onDestroy(() => {
    destroyed = true;
    loadToken += 1;
    renderToken += 1;
    sourceEditor?.flush();
    historyCapture.cancel();
    void saveScheduler.destroy();
    clearNoteStatus(noteId);
    if (renderTimer) clearTimeout(renderTimer);
    if (editorListener) {
      unregisterEditor(editorListener);
      editorListener = null;
    }
    window.removeEventListener('message', onWebviewMessage);
  });

  $effect(() => {
    window.addEventListener('message', onWebviewMessage);
    return () => window.removeEventListener('message', onWebviewMessage);
  });
</script>

<div class="flex h-full min-h-0 flex-col bg-background">
  {#if loading}
    <div
      class="flex h-full items-center justify-center text-sm text-muted-foreground"
    >
      <Loader2 class="mr-2 size-4 animate-spin" />
      {tUi('editor.kind.loading')}
    </div>
  {:else if loadError}
    <div
      class="flex h-full items-center justify-center p-6 text-sm text-destructive"
    >
      <AlertTriangle class="mr-2 size-4" />
      {loadError}
    </div>
  {:else}
    <div
      class="flex shrink-0 items-center gap-1 border-b border-border bg-background pr-1"
    >
      <div class="min-w-0 flex-1">
        {#if !isReadOnly}
          <PluginSourceToolbar
            noteKind={storedNoteKind}
            getView={() => sourceEditor?.getView() ?? null}
            class="bg-background"
          />
        {/if}
      </div>
      {#if rendering}
        <Loader2 class="size-3.5 shrink-0 animate-spin text-muted-foreground" />
      {/if}
      {#if !previewBlocked}
        <EditorModeToggle
          value={viewMode}
          previewIcon={contributionRef?.contribution.viewModePreviewIcon}
          modeLabels={viewModeLabels}
          onCycle={cycleViewMode}
        />
      {/if}
    </div>
    {#if isTrashed}
      <TrashBanner {noteId} />
    {:else if isReadOnlyScope}
      <ViewOnlyBanner />
    {/if}
    {#if previewBlocked && !noNativeTools}
      <div
        class="flex shrink-0 items-center gap-2 border-b border-border bg-muted/30 px-3 py-2 text-xs text-muted-foreground"
      >
        <AlertTriangle class="size-3.5 shrink-0" />
        <span class="min-w-0 flex-1">
          {tUi('plugins.nativeTool.missing').replace(
            '{tool}',
            toolBinaryName || (requiredToolId ?? '')
          )}
        </span>
        <button
          type="button"
          class="inline-flex shrink-0 items-center gap-1 rounded-md border border-border px-2 py-1 font-medium text-foreground transition-colors hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-60"
          disabled={toolState === 'checking'}
          onclick={recheckTool}
        >
          <RefreshCw
            class="size-3 {toolState === 'checking' ? 'animate-spin' : ''}"
          />
          {tUi('plugins.nativeTool.recheck')}
        </button>
      </div>
    {/if}
    <div
      bind:this={editorRegionEl}
      class="grid min-h-0 flex-1 grid-cols-1 {splitMode
        ? 'md:grid-cols-2'
        : ''}"
    >
      {#if showSource}
        <section
          class="flex min-h-0 flex-col border-b border-border md:border-b-0"
          class:md:border-r={splitMode}
        >
          <SourceEditor
            bind:this={sourceEditor}
            getInitialText={() => source}
            language={sourceLanguage}
            tabSize={sourceTabSize}
            onInput={onSourceInput}
            onCheckpoint={(getBody) => {
              if (!isReadOnly) {
                try {
                  checkpointBrowserNote(() => ({
                    id: noteId,
                    body: getBody()
                  }));
                } catch (error) {
                  console.error(
                    '[PluginDocumentNoteEditor] recovery checkpoint failed',
                    error
                  );
                }
              }
            }}
            readonly={isReadOnly}
            {autoPairEnabled}
            diagnosticsCheck={checkSegments}
            diagnosticsEnabled={spellcheckEnabled}
            browserSpellcheck={usesBrowserSpellcheck()}
            {subscribeDiagnosticsInvalidated}
            onDiagnosticMenu={handleDiagnosticMenu}
            onDiagnosticMenuDismiss={closeDiagnosticPopover}
          />
        </section>
      {/if}
      {#if showPreview}
        <section class="relative flex min-h-0 flex-col">
          {#if renderError}
            <div
              class="absolute left-3 right-3 top-3 z-10 rounded-md border border-destructive/30 bg-destructive/5 p-3 text-xs text-destructive"
            >
              {renderError}
            </div>
          {/if}
          {#if serviceUsable}
            {#if serviceIframeSrc}
              <!-- The live preview server (e.g. tinymist) serves its own
                   click-to-source frontend. Services load directly by default;
                   opt-in themed services use our reverse proxy unless it
                   falls back to the server's origin. -->
              <div class="min-h-0 flex-1 bg-muted/40">
                <div
                  class="h-full w-full overflow-hidden border border-border bg-white shadow-sm"
                >
                  <!-- aria-hidden: the preview is a visual mirror of the (accessible)
                       source editor. Exposing its huge canvas a11y tree lets the
                       Windows UIA client walk it on every scroll, which blocks the
                       WebView2 browser-process UI thread and freezes all input. -->
                  <iframe
                    class="h-full w-full"
                    title={tUi('plugins.preview.live')}
                    aria-hidden="true"
                    tabindex="-1"
                    src={serviceIframeSrc}
                  ></iframe>
                </div>
              </div>
            {:else}
              <div
                class="flex min-h-0 flex-1 items-center justify-center bg-muted/40 text-sm text-muted-foreground"
              >
                <Loader2 class="mr-2 size-4 animate-spin" />
                {tUi('plugins.preview.starting')}
              </div>
            {/if}
          {:else if previewMime === 'application/pdf'}
            {#if previewData}
              <PluginPdfPreview bytes={previewData} />
            {:else}
              <div class="min-h-0 flex-1 bg-muted/40"></div>
            {/if}
          {:else}
            <iframe
              bind:this={previewIframe}
              class="min-h-0 flex-1 bg-white"
              title={tUi('plugins.preview.note')}
              sandbox={webviewPreview ? 'allow-scripts' : ''}
              srcdoc={previewSrcdoc}
            ></iframe>
          {/if}
        </section>
      {/if}
    </div>
    {#if diagnostics.length > 0}
      <ul class="border-t border-border bg-muted/30 px-3 py-2 text-xs">
        {#each diagnostics as diagnostic}
          <li class:font-medium={diagnostic.severity === 'error'}>
            {diagnostic.message}
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
</div>
