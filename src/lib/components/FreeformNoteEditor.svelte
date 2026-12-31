<script lang="ts">
  import { captureBrowserAcknowledgement } from '$lib/browser/recovery';
  import { checkpointBrowserDocument } from '$lib/browser/document-recovery';

  import { createSaveScheduler } from '$lib/editor/save-scheduler';
  import { flushIncludes, onAppClose } from '$lib/editor/suspend-flush';
  import { lateWritesSettled } from '$lib/notes/pending-saves';
  /**
   * Freeform / drawing editor for `note_kind === 'freeform'` notes.
   *
   * Architecture: this Svelte component is just the shell — it owns the
   * local Y.Doc (for at-rest persistence), the ExcalidrawRoomClient
   * (live sync over the note's room on the sync server), debounced
   * save, and trashed-state detection. The actual drawing surface is
   * Excalidraw, mounted as a React island inside this shell. React +
   * Excalidraw + the bridge are dynamically imported so they only pay
   * their bundle cost when a drawing note is opened.
   *
   * Doc shape: Excalidraw elements/files are still keyed by id in
   * Y.Maps via `$lib/freeform/excalidraw-yjs.ts` — the etebase
   * `yrs_state` field on each note round-trips that doc unchanged. The
   * Y.Doc is purely local persistence now; the wire carries whole
   * scenes, not Yjs updates, and the server sees only AES-GCM ciphertext
   * (see excalidraw-room-client.ts).
   *
   * Mobile: Excalidraw has touch handling built in (pan, pinch, draw). The
   * existing mobile formatting toolbar only mounts inside markdown notes,
   * so there's no conflict here.
   *
   * Deferred follow-ups (intentional):
   *   - Image insertion is disabled until Excalidraw files are backed by the
   *     shared asset table instead of inline data URLs.
   *   - Presence (remote cursors). The room has a presence class and
   *     tells the client who is there; the client doesn't use either yet.
   */

  import { onDestroy, onMount, untrack } from 'svelte';
  import { createHistoryCapture } from '$lib/history/capture-scheduler';
  import * as Y from 'yjs';
  import TrashBanner from './note-editor/TrashBanner.svelte';
  import { userPrefersMode } from 'mode-watcher';
  import {
    getRoomSocketUrl,
    loadNote,
    saveNote as apiSaveNote,
    onSessionChange
  } from '$lib/api';
  import { markNoteSaved, tree } from '$lib/stores/tree.svelte';
  import {
    setNoteStatus,
    clearNoteStatus
  } from '$lib/stores/note-status.svelte';
  import { getSettingValue } from '$lib/settings/store.svelte';
  import { prefersReducedMotion } from '$lib/reduce-motion.svelte';
  import { ExcalidrawRoomClient } from '$lib/freeform/excalidraw-room-client';
  import { createCollabSession } from '$lib/editor/collab-session';
  import type { ExcalidrawImperativeAPI } from '@excalidraw/excalidraw/types';
  import { isMobile } from '$lib/platform';
  import {
    onRemoteNoteChange,
    takeInSaved,
    type StoredRevision
  } from '$lib/notes/remote-change';
  import { acquireFullscreen, releaseFullscreen } from '$lib/window/fullscreen';
  import { isTauri } from '$lib/api';
  import {
    APP_REDO_COMMAND,
    APP_UNDO_COMMAND,
    registerEditor,
    unregisterEditor,
    type EditorListener
  } from '$lib/hotkeys/bus.svelte';
  import { registerNoteHistory } from '$lib/stores/note-history-bridge.svelte';
  import {
    parseHistorySnapshot,
    serializeYjsSnapshot
  } from '$lib/history/snapshot';
  import {
    readSceneFromYDoc,
    replaceSceneInYDoc,
    writeShownElements,
    type BindHandle
  } from '$lib/freeform/excalidraw-yjs';
  import { EXCALIDRAW_IMAGE_ACCEPT } from '$lib/file-drop';
  import { toErrorMessage } from '$lib/api/errors';
  import {
    allowEmbedHost,
    allowedEmbedHosts
  } from '$lib/freeform/embed-allowed-hosts';
  import { i18n, tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import LoadingCover from './LoadingCover.svelte';
  import { waitSign } from '$lib/wait-sign.svelte';
  import { trackDrawingSelection } from '$lib/freeform/drawing-selection';

  interface Props {
    noteId: string;
  }
  let { noteId }: Props = $props();

  const historyCapture = createHistoryCapture({
    noteId: () => noteId,
    label: 'FreeformNoteEditor',
    isTrashed: () => isTrashed,
    isReady: () => yDoc !== null,
    mode: 'debounce',
    snapshotNowRequiresDirty: true,
    save: () => saveScheduler.flushOnce()
  });

  /** Mount point for the React island. dockview gives us the full panel;
   *  the island fills it via `position: absolute; inset: 0`. */
  let mountEl: HTMLDivElement | null = $state(null);
  // isMobile() reads navigator.userAgent — unavailable during SSR, so
  // resolve in onMount. Same dance as NoteEditor.svelte.
  let mobile = $state(false);

  let yDoc: Y.Doc | null = null;
  let excalidrawApi: ExcalidrawImperativeAPI | null = null;
  let bridge: BindHandle | undefined;
  let untrackSelection: (() => void) | null = null;

  let collabOnline = $state(false);
  let collabConfigured = $state(false);

  // A first open can still write once without an edit: a new canvas stores
  // Excalidraw's default appState, and older scenes are migrated or get
  // fractional indices. That write must not become a "no-edit" version. A real
  // edit is always preceded by a pointer or key interaction on the canvas, so
  // only arm history capture once that happens.
  let canvasInteracted = false;
  let capturingHistorySnapshot = false;
  let unregisterHistory: (() => void) | null = null;
  let savingState = $state<'idle' | 'pending' | 'saving' | 'saved' | 'error'>(
    'idle'
  );
  let loading = $state(true);
  /** The drawing is on screen. Its live room can still be on the way. */
  let mounted = $state(false);
  const loadingSign = waitSign(() => loading && !mounted);

  // Mobile auto-fullscreen tracking. `fullscreenAcquired` records
  // whether *this* component pushed the window into fullscreen so
  // onDestroy knows whether it needs to release the ref count. Desktop
  // has no fullscreen UI for freeform notes; the OS chrome stays.
  let fullscreenAcquired = false;
  let loadError = $state<string | null>(null);

  /**
   * Command-bus listener for this freeform canvas. It handles the app's
   * undo and redo and declines everything else, but registering it also
   * displaces any markdown listener above it on the stack. A Mod+B fired
   * here is therefore routed to the freeform listener (which declines),
   * the bus reports the command as unhandled, and the manager lets the
   * keystroke fall through to Excalidraw rather than secretly editing a
   * markdown note the user can't see.
   *
   * `$state` so the focusin $effect picks up the null → object
   * transition — same rationale as NoteEditor's listener.
   */
  let editorListener: EditorListener | null = $state(null);

  let yDocUpdateHandler:
    | ((
        update: Uint8Array,
        origin: unknown,
        doc: Y.Doc,
        transaction: Y.Transaction
      ) => void)
    | null = null;
  /** Origin of a pulled state merged into the open doc. */
  const PULLED_ORIGIN = Symbol('mindstream:freeform-pulled');
  /** Gate yDoc updates from triggering saves until hydration is done. */
  let saveReady = false;

  // React island handles — typed as `unknown` because react-dom and the
  // island module are dynamic imports; the precise types aren't loaded
  // into the markdown / app-shell bundle.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let reactRoot: any = null;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let ExcalidrawIslandComponent: any = null;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let reactCreateElement: any = null;

  // ---- Trash detection (mirrors NoteEditor) ----

  const isTrashed = $derived.by(() => {
    if (!tree.ready) return false;
    return !tree.isLive(noteId);
  });

  /** Stylus / pen-mode preference, sourced from settings and re-evaluated
   *  reactively so toggling the setting from the dialog flows into the
   *  open canvas without a remount. Narrowed to the union the island
   *  expects; falls back to 'auto' if the cache hasn't hydrated yet. */
  const penMode = $derived.by<'auto' | 'always' | 'off'>(() => {
    const v = getSettingValue('editor.freeform.penMode');
    if (v === 'always' || v === 'off') return v;
    return 'auto';
  });

  /** Whether to cut editor animation cost. We honour the app-wide
   *  resolved reduce-motion preference AND default to true on
   *  mobile, where the Android WebView's compositor is the bottleneck
   *  during stroke rendering and incidental motion costs frame budget.
   *  `mobile` is set in onMount, so this reads false on initial render
   *  even on Android — that's fine, the [reduceMotion] effect re-runs
   *  once `mobile` flips. */
  const reduceMotion = $derived(prefersReducedMotion() || mobile);

  const embedHosts = $derived(allowedEmbedHosts());

  function handleAllowEmbedHost(host: string): void {
    void allowEmbedHost(host).catch((err) => {
      console.warn('[FreeformNoteEditor] failed to allow embed host', err);
    });
  }

  // ---- Mount ----

  let lastSeenPushed = false;
  let collabReady = false;
  let unsubSession: (() => void) | null = null;
  /** Tauri sync-completed subscription. Same idea as in NoteEditor:
   *  when sync pulls a fresh yrs_state for THIS note, we merge it into
   *  the open Y.Doc via Y.applyUpdate (Yjs CRDT-safe). Asset
   *  invalidation for Excalidraw scene files lives inside the React island. */
  let unsubSync: (() => void) | null = null;

  onMount(async () => {
    if (!mountEl) return;
    try {
      mobile = isMobile();
      // Mobile-only auto-fullscreen. Tauri-only because the API is a
      // no-op in a plain dev browser; we don't gate desktop here at all
      // since there's no UI for it. Fire-and-forget — the system-bar
      // hide isn't on the critical path for the first stroke.
      if (isTauri() && mobile) {
        void acquireFullscreen();
        fullscreenAcquired = true;
      }
      await lateWritesSettled(noteId);
      const note = await loadNote(noteId);
      if (!mountEl) return; // unmounted while awaiting

      // Local consts alongside the top-level `let`s so TypeScript's
      // narrowing survives the `await` boundaries that follow — the
      // fields could theoretically be reassigned by an interleaving
      // effect, which is why TS (and WebStorm's stricter analyzer)
      // refuse to assume they stay non-null after an await. Locals
      // can't be reassigned, so call sites stay type-safe without
      // `!` assertions. Same dance as NoteEditor.svelte.
      const localYDoc = new Y.Doc();
      yDoc = localYDoc;
      storedRevision = { id: note.id, revision: note.revision };
      if (note.yrs_state.length > 0) {
        try {
          Y.applyUpdate(localYDoc, new Uint8Array(note.yrs_state));
        } catch (err) {
          console.warn('[FreeformNoteEditor] yrs_state hydration failed', err);
        }
      }

      // Dynamically import React + Excalidraw + the island. Three separate
      // chunks fall out of this: react-dom/client, the island module
      // (which statically imports Excalidraw + the bridge), and react itself
      // is pulled in transitively by the island. The markdown editor's
      // bundle stays untouched — drawing notes pay this cost only when
      // opened.
      //
      // We deliberately don't use `Promise.all([...])` here: the IDE's
      // TypeScript inference (and svelte-check in some configs) widens
      // heterogeneous import() tuples into a union-of-modules array,
      // which makes `[a, b, c]` destructuring lose its per-element
      // types. Issuing the imports as bare expressions starts all three
      // in parallel; awaiting each ref preserves the specific module
      // type for narrowing.
      const reactDomPromise = import('react-dom/client');
      const islandPromise = import('$lib/freeform/ExcalidrawIsland');
      const reactPromise = import('react');
      const { createRoot } = await reactDomPromise;
      const islandModule = await islandPromise;
      const reactModule = await reactPromise;
      if (!mountEl) return;
      ExcalidrawIslandComponent = islandModule.default;
      reactCreateElement = reactModule.createElement;
      reactRoot = createRoot(mountEl);
      // First render: pass yDoc + current readonly + the
      // current colour-scheme preference. Re-render happens reactively
      // via the $effect below whenever isTrashed or the app theme flips.
      // Both reads use untrack() because this initial render runs inside
      // onMount, not inside a tracking scope — the $effect below is
      // what wires the reactivity for subsequent updates.
      reactRoot.render(
        reactCreateElement(ExcalidrawIslandComponent, {
          yDoc,
          readOnly: untrack(() => isTrashed),
          noteId,
          colorScheme: untrack(() => $userPrefersMode) ?? 'system',
          language: untrack(() => i18n.language),
          penMode: untrack(() => penMode),
          reduceMotion: untrack(() => reduceMotion),
          allowedEmbedHosts: untrack(() => embedHosts),
          onAllowEmbedHost: handleAllowEmbedHost,
          keepThenClear,
          onUpload: waitForImage,
          onImageFailed: scheduleSave,
          onApiReady: handleExcalidrawApi
        })
      );

      // Same save trigger as NoteEditor: yDoc 'update' fires for every
      // mutation (local + remote-applied via Y.applyUpdate after sync
      // pulls a fresh yrs_state), giving us one hook to debounce against.
      // The local-write bridge in excalidraw-yjs.ts translates Excalidraw
      // onChange callbacks into the Y.Doc, so editor-driven changes flow
      // through the same path.
      yDocUpdateHandler = (_update, origin) => {
        if (!saveReady) return;
        scheduleSave();
        // Skip mount-time normalization churn — only genuine edits (preceded
        // by a canvas interaction) belong in history.
        if (!capturingHistorySnapshot && canvasInteracted)
          historyCapture.schedule(
            origin === PULLED_ORIGIN ? 'remote' : 'local'
          );
      };
      localYDoc.on('update', yDocUpdateHandler);
      saveReady = true;
      mounted = true;

      lastSeenPushed = tree.notesById[noteId]?.pushed ?? false;
      await collabSession.setup();
      // Closed meanwhile. `noteId` can be the next note's by now.
      if (!mountEl) return;
      collabReady = true;

      unsubSession = onSessionChange(() => {
        void collabSession.setup();
      });

      // Merge fresh yrs_state into the live Y.Doc whenever sync pulls
      // this note. Same Yjs CRDT-merge story as NoteEditor — local
      // edits stay, pulled state converges, re-applying an already-
      // known update is a no-op. The Excalidraw island observes the
      // resulting Y.Doc changes via the bridge in excalidraw-yjs.
      unsubSync = onRemoteNoteChange(
        () => noteId,
        (fresh) => {
          if (yDoc && fresh.yrs_state.length > 0) {
            Y.applyUpdate(yDoc, new Uint8Array(fresh.yrs_state), PULLED_ORIGIN);
            storedRevision = { id: fresh.id, revision: fresh.revision };
          }
        }
      );

      loading = false;

      if (mountEl) {
        editorListener = {
          kind: 'freeform',
          host: mountEl,
          noteId,
          onCommand: (id: string) => {
            if (id === APP_UNDO_COMMAND) return pressHistoryButton('undo');
            if (id === APP_REDO_COMMAND) return pressHistoryButton('redo');
            return false;
          }
        };
        registerEditor(editorListener);
      }

      unregisterHistory = registerNoteHistory(noteId, {
        currentSnapshot: () => currentFreeformSnapshot(),
        restoreSnapshot: (snapshot) => restoreFreeformSnapshot(snapshot),
        snapshotNow: () => historyCapture.snapshotNow()
      });
    } catch (err) {
      loadError = toErrorMessage(err);
      loading = false;
      console.error('[FreeformNoteEditor] load failed', err);
    }
  });

  /**
   * Excalidraw has no undo or redo API, and its own keys redo with Ctrl+Y
   * only on Windows, so the app's chords press its toolbar buttons. A text
   * field in the canvas (a text element being edited) undoes its own typing.
   */
  function pressHistoryButton(action: 'undo' | 'redo'): boolean {
    const focused = document.activeElement;
    if (
      focused instanceof HTMLElement &&
      mountEl?.contains(focused) &&
      (focused.tagName === 'INPUT' ||
        focused.tagName === 'TEXTAREA' ||
        focused.isContentEditable)
    )
      return false;
    const button = mountEl?.querySelector<HTMLButtonElement>(
      `[data-testid="button-${action}"]`
    );
    if (!button) return false;
    button.click();
    return true;
  }

  /**
   * Re-promote on focusin — same rationale as NoteEditor: two open
   * notes need the most recently focused one to win.
   */
  $effect(() => {
    if (!mountEl || !editorListener) return;
    const listener = editorListener;
    const onFocusIn = () => registerEditor(listener);
    mountEl.addEventListener('focusin', onFocusIn);
    return () => mountEl?.removeEventListener('focusin', onFocusIn);
  });

  // Arm history capture on the first real interaction with the canvas, so the
  // mount-time scene-normalization write never snapshots a no-edit version.
  // Capture phase so we see the event before Excalidraw can stop it.
  $effect(() => {
    if (!mountEl) return;
    const el = mountEl;
    const onInteract = () => {
      canvasInteracted = true;
    };
    el.addEventListener('pointerdown', onInteract, true);
    el.addEventListener('keydown', onInteract, true);
    return () => {
      el.removeEventListener('pointerdown', onInteract, true);
      el.removeEventListener('keydown', onInteract, true);
    };
  });

  // Re-render the island whenever any prop Excalidraw cares about flips —
  // currently trashed state (toggles the canvas to read-only mid-session),
  // the app-wide colour scheme and language, and the hosts allowed in embeds. The
  // island maps each prop into the matching Excalidraw API
  // inside its own useEffect; React reconciliation between renders keeps
  // Excalidraw's internal state intact.
  $effect(() => {
    const readOnly = isTrashed;
    const colorScheme = $userPrefersMode ?? 'system';
    const language = i18n.language;
    const currentPenMode = penMode;
    const currentReduceMotion = reduceMotion;
    const currentEmbedHosts = embedHosts;
    if (!reactRoot || !ExcalidrawIslandComponent || !reactCreateElement) return;
    if (!yDoc) return;
    reactRoot.render(
      reactCreateElement(ExcalidrawIslandComponent, {
        yDoc,
        readOnly,
        noteId,
        colorScheme,
        language,
        penMode: currentPenMode,
        reduceMotion: currentReduceMotion,
        allowedEmbedHosts: currentEmbedHosts,
        onAllowEmbedHost: handleAllowEmbedHost,
        keepThenClear,
        onUpload: waitForImage,
        onImageFailed: scheduleSave,
        onApiReady: handleExcalidrawApi
      })
    );
  });

  $effect(() => {
    const pushed = tree.notesById[noteId]?.pushed ?? false;
    if (!collabReady) return;
    if (pushed === lastSeenPushed) return;
    lastSeenPushed = pushed;
    void collabSession.setup();
  });

  function handleExcalidrawApi(
    api: ExcalidrawImperativeAPI | null,
    bound?: BindHandle
  ): void {
    excalidrawApi = api;
    bridge = bound;
    untrackSelection?.();
    untrackSelection = api
      ? trackDrawingSelection(noteId, () =>
          Object.keys(api.getAppState().selectedElementIds)
        )
      : null;
    if (api) {
      // The room client needs the live API to push remote scenes into
      // updateScene and to read local elements off getSceneElements.
      // The island fires this callback right after mount, before any
      // user edit; setup is idempotent (destroys the prior client) so
      // calling it from both here and the load/session/pushed paths is
      // safe.
      void collabSession.setup();
    } else {
      collabSession.disconnect();
    }
  }

  const collabSession = createCollabSession({
    getContext: () => {
      const url = getRoomSocketUrl(
        (getSettingValue('account.serverUrl') as string | undefined) ?? ''
      );
      return url && excalidrawApi
        ? { noteId, url, value: excalidrawApi }
        : null;
    },
    create: (api, connection) =>
      new ExcalidrawRoomClient({ ...connection, api }),
    onConfigured: (configured) => {
      collabConfigured = configured;
    },
    onStatusChange: (online) => {
      collabOnline = online;
    }
  });

  onDestroy(() => {
    // Flush before anything else in here: `flushSave` reads the Y.Doc
    // synchronously (encodeStateAsUpdate) and this teardown destroys it
    // further down. Only when a save is actually pending, so closing an
    // untouched canvas doesn't write.
    historyCapture.close(saveScheduler.destroy());
    unregisterHistory?.();
    unregisterHistory = null;
    if (editorListener) {
      unregisterEditor(editorListener);
      editorListener = null;
    }
    unsubSession?.();
    unsubSync?.();
    unsubSync = null;
    unsubSession = null;
    // Release our fullscreen ref if mobile auto-mode acquired one.
    // Ref-counted in the helper, so multiple freeform notes only flip
    // back out of fullscreen once the last one closes.
    if (fullscreenAcquired) {
      void releaseFullscreen();
      fullscreenAcquired = false;
    }
    // Drop our row from the global status store so the dockview
    // header doesn't keep showing stale icons after the panel closes.
    clearNoteStatus(noteId);
    saveReady = false;

    // Zero canvas dimensions before unmounting React so Chromium/WebKit
    // release Excalidraw's HiDPI backing bitmaps immediately instead of
    // waiting for GC.
    if (mountEl) {
      for (const canvas of mountEl.querySelectorAll('canvas')) {
        canvas.width = 0;
        canvas.height = 0;
      }
    }

    // React first — its cleanup runs synchronously and lets the bridge
    // tear down its store listeners before we kill the Y.Doc out from
    // under it.
    if (reactRoot) {
      try {
        reactRoot.unmount();
      } catch (err) {
        console.debug('[FreeformNoteEditor] react root unmount failed', err);
      }
      reactRoot = null;
    }
    if (
      typeof document !== 'undefined' &&
      !document.querySelector('.excalidraw')
    ) {
      for (const tooltip of document.querySelectorAll('.excalidraw-tooltip')) {
        tooltip.remove();
      }
    }
    ExcalidrawIslandComponent = null;
    reactCreateElement = null;

    if (yDoc && yDocUpdateHandler) yDoc.off('update', yDocUpdateHandler);
    yDocUpdateHandler = null;
    collabSession.destroy();
    untrackSelection?.();
    untrackSelection = null;
    excalidrawApi = null;
    yDoc?.destroy();
    yDoc = null;
  });

  /** Clear the drawing with `clear`, once the history has it. */
  function keepThenClear(clear: () => boolean): Promise<void> {
    return historyCapture.captureThenClear(
      {
        noteKind: 'freeform',
        snapshot: currentFreeformSnapshot,
        save: saveScheduler.flushOnce
      },
      clear
    );
  }

  // ---- Save (debounced) ----

  /** Closing the app or handing the drawing to another window waits until an
   *  image is stored and the drawing names it. */
  function waitForImage(landed: Promise<void>): void {
    flushIncludes(
      landed.then(() => (yDoc ? saveScheduler.flushOnce() : undefined))
    );
  }

  /** Closing the app gives up after 15 s and has to save after this. */
  const PICTURE_WAIT_MS = 8_000;

  $effect(() =>
    onAppClose(async () => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const tooLong = new Promise<void>((resolve) => {
        timer = setTimeout(resolve, PICTURE_WAIT_MS);
      });
      await bridge?.picturesStored(tooLong);
      clearTimeout(timer);
      if (yDoc) await saveScheduler.flushOnce();
    })
  );

  function currentFreeformSnapshot(): string {
    if (!yDoc) return serializeYjsSnapshot('freeform', new Uint8Array());
    bridge?.flush();
    if (excalidrawApi) writeShownElements(yDoc, excalidrawApi);
    return serializeYjsSnapshot('freeform', Y.encodeStateAsUpdate(yDoc));
  }

  function restoreFreeformSnapshot(body: string): void {
    if (isTrashed) throw new Error(tUi('history.restoreReadOnly'));
    if (!yDoc) return;
    const parsed = parseHistorySnapshot(body, 'freeform');
    if (parsed.noteKind !== 'freeform') return;

    const snapshotDoc = new Y.Doc();
    if (parsed.bytes.byteLength > 0) {
      Y.applyUpdate(snapshotDoc, parsed.bytes);
    }
    try {
      const snapshot = readSceneFromYDoc(snapshotDoc);
      capturingHistorySnapshot = true;
      replaceSceneInYDoc(
        yDoc,
        snapshot,
        excalidrawApi?.getSceneElementsIncludingDeleted()
      );
    } finally {
      capturingHistorySnapshot = false;
      snapshotDoc.destroy();
    }
  }

  /** The revision of the note as last loaded, saved or merged in here. */
  let storedRevision: StoredRevision = { id: '' };

  function captureSave(): (() => Promise<void>) | null {
    if (!yDoc) return null;
    const capturedNoteId = noteId;
    const yrsState = Y.encodeStateAsUpdate(yDoc);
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
            id: capturedNoteId,
            body: '',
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
        // A closed drawing has seen to its images itself.
        if (yDoc) await bridge?.storeFailedImages();
        savingState = saveScheduler.pending ? 'pending' : 'saved';
      } catch (err) {
        savingState = 'error';
        throw err;
      }
    };
  }

  $effect(() => saveScheduler.subscribeSuspend());

  const saveScheduler = createSaveScheduler({
    noteId: () => noteId,
    canSave: () => !isTrashed && !!yDoc,
    beforeFlush: () => bridge?.flush(),
    checkpoint: () => {
      if (yDoc && !isTrashed) checkpointBrowserDocument(noteId, yDoc);
    },
    capture: captureSave,
    onError: (error) => {
      console.error('[FreeformNoteEditor] save failed', error);
    }
  });
  function scheduleSave() {
    saveScheduler.schedule();
    savingState = saveScheduler.pending ? 'pending' : 'idle';
  }

  // Mirror our reactive status into the global per-note store so the
  // dockview right-header (NoteStatusIcons.svelte) renders the icons
  // next to the popout button. Same plumbing NoteEditor uses; the
  // store is note_kind-agnostic.
  $effect(() => {
    setNoteStatus(noteId, {
      collabConfigured,
      collabOnline,
      savingState,
      isTrashed,
      // View-only share scope isn't enforced in the freeform editor yet.
      readOnly: false
    });
  });
</script>

<div class="flex h-full w-full flex-col">
  {#if isTrashed}
    <TrashBanner {noteId} />
  {/if}
  <!--
    Excalidraw sizes itself to the containing block. The
    mount div needs `position: relative` to be that absolute's containing
    block, and `flex-1 min-h-0` so it actually claims the remaining
    column height inside the surrounding flex layout.
  -->
  <div class="relative min-h-0 w-full flex-1">
    {#if loadingSign.shown}
      <LoadingCover label={tUi('editor.freeform.loading')} />
    {:else if loadError}
      <p
        class="absolute inset-0 flex items-center justify-center px-2 text-sm text-destructive"
      >
        {tUiFormat('editor.freeform.loadFailed', { error: loadError })}
      </p>
    {/if}
    <!--
      `freeform-canvas-host` gives app.css one stable, editor-agnostic
      hook for dockview drag routing and local canvas tweaks.

      Excalidraw places one file per drop, hence `single`; the island picks
      which one and readies it (see ExcalidrawIsland).
    -->
    <div
      bind:this={mountEl}
      class="freeform-canvas-host absolute inset-0"
      data-file-drop-accept={isTrashed ? undefined : EXCALIDRAW_IMAGE_ACCEPT}
      data-file-drop-single
    ></div>
  </div>
</div>
