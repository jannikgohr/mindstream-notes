<script lang="ts">
  import { captureBrowserAcknowledgement } from '$lib/browser/recovery';
  import { checkpointBrowserDocument } from '$lib/browser/document-recovery';
  import { registerNoteOutline } from '$lib/stores/note-outline.svelte';
  import { takesNewNoteCursor } from '$lib/editor/new-note-focus';
  import { watchRemovedText } from '$lib/history/removed-text';
  import { createSaveScheduler } from '$lib/editor/save-scheduler';
  import { createCollabSession } from '$lib/editor/collab-session';
  import { onDestroy, onMount, tick } from 'svelte';
  import '$lib/editor/crepe-theme.css';
  import { Crepe } from '@milkdown/crepe';
  import {
    editorViewCtx,
    serializerCtx,
    schemaCtx,
    parserCtx,
    getDoc
  } from '@milkdown/kit/core';
  import { collabServiceCtx } from '@milkdown/plugin-collab';
  import type { Node as ProseMirrorNode } from '@milkdown/kit/prose/model';
  import * as Y from 'yjs';
  import {
    isNewerVersionRefusal,
    takeInSaved,
    type StoredRevision
  } from '$lib/notes/remote-change';
  import { Awareness } from 'y-protocols/awareness';
  import {
    loadNote,
    saveNote as apiSaveNote,
    etebaseSession,
    authSession,
    getRoomSocketUrl,
    onSessionChange,
    captureNoteVersion,
    type VersionAction,
    type VersionOrigin,
    type VersionSummary
  } from '$lib/api';
  import { createNoteIn, markNoteSaved, tree } from '$lib/stores/tree.svelte';
  import { deletedNotes } from '$lib/stores/deleted-notes.svelte';
  import { collectionScopeIsReadOnly } from '$lib/stores/note-source.svelte';
  import {
    reportClosedUnsaved,
    reportSaveFailure
  } from '$lib/notes/save-failures.svelte';
  import { resolveShareScopeUsers } from '$lib/notes/share-users';
  import {
    bumpNoteHistory,
    registerNoteHistory
  } from '$lib/stores/note-history-bridge.svelte';
  import {
    setNoteStatus,
    clearNoteStatus,
    clearSaveFailure
  } from '$lib/stores/note-status.svelte';
  import { getSettingValue, settings } from '$lib/settings/store.svelte';
  import { markdownExtensionEnabled } from '$lib/plugins/registry.svelte';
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
  import type { Diagnostic } from '$lib/diagnostics/types';
  import { CollabProvider } from '$lib/sync/collab-provider';
  import { heldBy } from '$lib/sync/held-state';
  import { isMobile } from '$lib/platform';
  import {
    createAssetBridge,
    ASSET_SCHEME,
    type AssetBridge
  } from '$lib/assets/bridge';
  import { listen, TauriEventName } from '$lib/api/events';
  import {
    buildCrepe,
    MATH_NODE,
    translatePlaceholder
  } from '$lib/editor/crepe-setup';
  import {
    EDITOR_FRAGMENT,
    findUnknownContent,
    watchUnknownContent,
    type UnknownContent
  } from '$lib/editor/unknown-content';
  import { minimalDocDiff } from '$lib/editor/doc-diff';
  import {
    retainUndoOnUnload,
    takeRetainedUndo
  } from '$lib/editor/retained-undo';
  import {
    captureProseMirrorUndo,
    restoreProseMirrorUndo,
    type ProseMirrorUndoJSON
  } from '$lib/editor/prosemirror-undo-snapshot';
  import { seedDeterministicTemplate } from '$lib/editor/seed-template';
  import { insertMarkdownAtSelection } from '$lib/editor/insert-markdown';
  import { ensureDropIndicatorAlignment } from '$lib/editor/drop-indicator-align';
  import { otherPeerCount } from '$lib/editor/awareness-presence';
  import { pickCursorColor } from '$lib/editor/cursor-color';
  import {
    createWikilinkBridge,
    createMarkdownSearchBridge,
    createUserMentionBridge,
    refreshCallouts,
    refreshMentionDecorations,
    refreshWikilinkDecorations
  } from '$lib/editor/plugins';
  import {
    IMAGE_ACCEPT,
    droppedFiles,
    fileDropZoneFor,
    filesClaimedByZone,
    isFileDrag,
    isReplayedFileDrop,
    replayFileDrop
  } from '$lib/file-drop';
  import {
    FOLIO_ONLY_COMMANDS,
    MARKDOWN_ACTIONS
  } from '$lib/hotkeys/markdown-actions';
  import { Selection as ProseSelection } from '@milkdown/kit/prose/state';
  import { isEditorEndClick } from '$lib/editor/end-click';
  import { trimTrailing } from '$lib/editor/trim-trailing';
  import { visibleCharCount } from '$lib/editor/char-count';
  import {
    registerEditor,
    unregisterEditor,
    SEARCH_ACTIVE_NOTE_COMMAND,
    type EditorListener
  } from '$lib/hotkeys/bus.svelte';
  import { i18n, tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import { waitSign } from '$lib/wait-sign.svelte';
  import FindBar from './FindBar.svelte';
  import EditorToolbar from './editor-toolbar/EditorToolbar.svelte';
  import MobileEditorToolbar from './editor-toolbar/MobileEditorToolbar.svelte';
  import NoteInlineTitle from './note-editor/NoteInlineTitle.svelte';
  import TrashBanner from './note-editor/TrashBanner.svelte';
  import ViewOnlyBanner from './note-editor/ViewOnlyBanner.svelte';
  import WikilinkMenu from './note-editor/WikilinkMenu.svelte';
  import UserMentionMenu from './note-editor/UserMentionMenu.svelte';
  import { toErrorMessage } from '$lib/api/errors';

  interface Props {
    noteId: string;
  }
  let { noteId }: Props = $props();

  /**
   * Auto-save delay — reactive so a live change in the settings dialog
   * takes effect on the next keystroke without remounting the editor.
   * Saving itself is always on. The read is bounded defensively because a corrupt
   * localStorage entry could otherwise put the editor into an infinite-
   * scheduled state (0 or negative) or fire too rarely to be useful.
   */
  const saveDebounceMs = $derived.by(() => {
    const raw = getSettingValue('editor.autoSaveDebounce');
    const n = typeof raw === 'number' ? raw : Number(raw);
    if (!Number.isFinite(n)) return 800;
    return Math.min(5000, Math.max(100, n));
  });
  const trimTrailingOnSave = $derived(
    (getSettingValue('editor.trimTrailing') as boolean | undefined) ?? true
  );
  const mathEnabled = $derived(
    (getSettingValue('editor.math') as boolean | undefined) ?? true
  );
  const autoPairEnabled = $derived(
    (getSettingValue('editor.autoPair') as boolean | undefined) ?? true
  );
  const mermaidEnabled = $derived(
    (getSettingValue('editor.mermaid') as boolean | undefined) ?? true
  );
  const calloutsEnabled = $derived(markdownExtensionEnabled('callouts'));
  // Spellcheck squiggles.
  //
  // The plugin is registered unconditionally on both surfaces and asks
  // `enabled()` per check, rather than being gated at construction. Crepe
  // cannot add or remove a plugin after `create()`, so gating there meant
  // the setting only applied to notes opened afterwards — and any note
  // already on screen kept whatever it had.
  //
  // Changing the language set or installing a dictionary changes the answer
  // for text nobody has touched, which no editor can observe on its own. The
  // push comes from `startSpellcheckSettingsWatcher` — one watcher for the
  // app, not one per open note — and arrives here as an invalidation.

  // Shared by both surfaces: the plugin supplies the clicked word and a
  // writer for its own surface, so this handler stays surface-agnostic.
  function handleDiagnosticMenu(
    diagnostic: Diagnostic,
    event: MouseEvent,
    context: DiagnosticMenuContext
  ) {
    openDiagnosticPopover(
      { diagnostic, anchor: diagnosticAnchorFrom(event), ...context },
      suggestFor
    );
  }
  const wikilinksEnabled = $derived(
    (getSettingValue('editor.wikilinks') as boolean | undefined) ?? true
  );
  const wikilinkOpenOnClick = $derived(
    (getSettingValue('editor.wikilinkOpenOnClick') as boolean | undefined) ??
      true
  );
  const userMentionsEnabled = $derived(
    (getSettingValue('editor.userMentions') as boolean | undefined) ?? true
  );

  // Per-editor bridge between the wikilink trigger plugin and the
  // WikilinkMenu popup. Created up-front (cheap; just a $state object)
  // so the popup template never has to defend against `bridge == null`
  // — if wikilinks are off, the plugin simply never opens it.
  const wikilinkBridge = createWikilinkBridge();

  // Per-editor bridge for `@username` mentions. Same up-front-creation
  // rationale as the wikilink bridge. Unlike wikilinks (candidates read
  // synchronously from the tree), the mention candidate list — "who can view
  // this note" — is resolved asynchronously below and written to
  // `userMentionBridge.state.users`.
  const userMentionBridge = createUserMentionBridge();

  // Per-editor find & replace bridge. The search prose plugin (registered
  // in crepe-setup) reports match counts through `searchBridge.state`; the
  // FindBar below drives it via the handler functions. See the
  // `--- In-document find & replace ---` block lower down.
  const searchBridge = createMarkdownSearchBridge();
  let searchOpen = $state(false);
  let searchQuery = $state('');
  let replaceValue = $state('');
  // VS Code-style modifiers; persisted across open/close and re-applied to
  // the plugin on open (closing clears the plugin's copy).
  let searchOptions = $state({
    caseSensitive: false,
    wholeWord: false,
    regex: false,
    preserveCase: false
  });
  let searchBar = $state<{ focus: () => void } | null>(null);

  let host: HTMLDivElement | null = $state(null);
  // $state because we hand the instance to MobileEditorToolbar as a prop;
  // a plain `let` would make the child see a stale `null` after mount.
  let crepe: Crepe | null = $state(null);
  let releaseUndo: (() => void) | null = null;
  let crepeReady = $state(false);

  /**
   * Text of the body's opening H1, or '' when it opens with anything else.
   * A body that already starts with the note's title as an H1 (the seeded
   * Welcome note, Markdown imported with its own title) keeps that heading
   * and skips the inline title rather than showing the title twice.
   */
  let leadingHeading = $state('');
  function readLeadingHeading(doc: ProseMirrorNode) {
    const first = doc.firstChild;
    leadingHeading =
      first?.type.name === 'heading' && first.attrs.level === 1
        ? first.textContent
        : '';
  }
  /** Enter in the inline title continues typing at the start of the body. */
  function focusBodyStart() {
    crepe?.editor.action((ctx) => {
      const view = ctx.get(editorViewCtx);
      view.dispatch(
        view.state.tr
          .setSelection(ProseSelection.atStart(view.state.doc))
          .scrollIntoView()
      );
      view.focus();
    });
  }
  // Drives both the Crepe feature config (drop the block-handle + slash
  // menu) and a wrapper class app.css uses to zero out the editor's
  // horizontal padding on small screens. Resolved in onMount because
  // isMobile() reads navigator.userAgent — unavailable during SSR.
  let mobile = $state(false);
  const sameTitle = (a: string, b: string) =>
    a.trim().toLocaleLowerCase() === b.trim().toLocaleLowerCase();
  const showInlineTitle = $derived(
    !sameTitle(leadingHeading, tree.notesById[noteId]?.title ?? '')
  );
  // Registered as the command-bus listener host, so the hotkey manager treats
  // keystrokes inside it as this editor's.
  let editorRegionEl: HTMLDivElement | null = $state(null);
  let wysiwygPaneEl: HTMLDivElement | null = $state(null);
  let yDoc: Y.Doc | null = null;
  let awareness: Awareness | null = null;
  let provider: CollabProvider | null = null;
  // Asset bridge for image upload + render-time URL resolution. One per
  // open note, disposed in onDestroy so blob URLs don't leak.
  let assetBridge: AssetBridge | null = null;
  let collabOnline = $state(false);
  let collabConfigured = $state(false);
  let loading = $state(true);
  /** The note is on screen. Its live room can still be on the way. */
  let mounted = $state(false);
  const loadingSign = waitSign(() => loading && !mounted);
  let savingState = $state<'idle' | 'pending' | 'saving' | 'saved' | 'error'>(
    'idle'
  );
  let loadError = $state<string | null>(null);

  /**
   * Command-bus listener for this note.
   *
   * `$state` so the `focusin` $effect below picks up the transition
   * from `null` → the registered listener (a plain `let` wouldn't
   * trigger Svelte's reactivity — the effect would run once with
   * `null`, early-return, and never re-attach). That matters when
   * two notes are open in dockview: without it, clicking the
   * non-top note wouldn't re-promote it on the bus stack and
   * editor hotkeys would route to the wrong document.
   *
   * The listener is the editor's ONLY contact with the hotkey module:
   * it receives command ids and runs the matching action. It knows
   * nothing about keyboard shortcuts, binding strings, or settings.
   */
  let editorListener: EditorListener | null = $state(null);

  // Captured inside the editor's `action` callback so handleChange can
  // read the live markdown without going through the listener plugin —
  // see the long comment around the yDoc 'update' hook below.
  let getMarkdown: (() => string) | null = null;
  let currentDocument: (() => ProseMirrorNode) | null = null;
  let yDocUpdateHandler:
    | ((update: Uint8Array, origin: unknown) => void)
    | null = null;
  /** Transaction origin tag for a yrs_state re-applied by handleSyncCompleted.
   *  That state was just read from SQLite, so it's already persisted — the
   *  update handler uses this to skip the redundant re-save (which would only
   *  re-mark the row dirty and re-push it). */
  const REMOTE_SYNC_ORIGIN = Symbol('mindstream:sync-completed-merge');

  // --- Note history (local, automatic versioning) ---------------------------
  // A version is captured after the user pauses editing (idle debounce), once
  // enough visible characters change since the last snapshot (so long
  // uninterrupted sessions still get versions), and on teardown. Both the idle
  // delay and the character threshold are user-configurable (advanced data
  // settings); these are the fallback defaults. The backend dedups identical
  // snapshots and promotes the first to 'created'.
  const HISTORY_IDLE_DEFAULT_S = 180;
  const HISTORY_TOKENS_DEFAULT = 200;
  let historyTimer: ReturnType<typeof setTimeout> | null = null;
  /** Edits have landed since the last capture (so teardown should flush one). */
  let historyDirty = false;
  let removedText: ReturnType<typeof watchRemovedText> | null = null;
  /** One of those edits was made here, not brought by a peer or a sync. */
  let historyLocalEdit = false;
  /** `visibleCharCount` of the last captured snapshot (threshold base). */
  let lastSnapshotChars = 0;
  /** Throttle for the character-threshold check. */
  let lastCharCheck = 0;
  /** Programmatic restore/checkpoint changes write explicit history entries. */
  let suppressHistoryAutoCapture = false;
  let unregisterHistory: (() => void) | null = null;
  // Gate yDoc 'update' events from triggering saves until we've finished
  // hydrating the doc + binding the editor. Otherwise the initial template
  // population would schedule a phantom save 800ms after open.
  let saveReady = false;

  /**
   * Walks the note's ancestor folder chain to see if any of them is the
   * special trash collection. Direct-parent equality isn't enough — when
   * the user trashes a folder via "move to trash", the folder's notes
   * keep their original parent_collection_id (see the Rust test
   * `moving_a_collection_does_not_delete_its_notes`), so a note buried
   * three folders deep inside a trashed folder still needs to lock.
   * Cycle guard is defensive — the backend rejects parent cycles, but
   * a corrupt local cache shouldn't hang the editor.
   */

  // "Trashed" has four shapes the editor needs to recognise:
  //   1. The note is moved into the special 'trash' collection, but
  //      trashed_at stays NULL.
  //   2. The note's *containing folder* (or any ancestor folder) is in
  //      trash. The note's own parent_collection_id doesn't change in
  //      this case — only an ancestor walk catches it.
  //   3. The note has been purged remotely while the tab is still open —
  //      same "missing from tree" signature as (2). We treat it as
  //      trashed read-only too, which is safer than letting the user
  //      keep typing into a save that'll fail.
  // Gated on tree.ready so we don't flash the banner during the brief
  // window between editor mount and the initial tree hydration.
  const isTrashed = $derived.by(() => {
    if (!tree.ready) return false;
    return !tree.isLive(noteId);
  });

  // The note sits in a folder shared *with* this user at read-only access.
  // Like `isTrashed`, this locks the editor — but for a different reason and
  // with a different (neutral) banner. Gated on tree.ready to avoid flashing
  // the banner before the initial tree hydration resolves the share role.
  const isReadOnlyScope = $derived.by(() => {
    if (!tree.ready) return false;
    const n = tree.notesById[noteId];
    if (!n) return false;
    return collectionScopeIsReadOnly(
      n.parent_collection_id,
      tree.collectionsById
    );
  });

  /**
   * What the note holds that this editor's schema lacks. Such a note is never
   * bound to the editor, which would delete it from the shared document: it
   * shows read-only and nothing is saved for it here. See
   * $lib/editor/unknown-content.
   */
  let unknownContent = $state<UnknownContent | null>(null);
  /** The unknown content is only math, which is off on this device. */
  let unknownContentIsMath = $state(false);
  let stopUnknownWatch: (() => void) | null = null;

  // Anything that should disable editing. Trashed keeps its own banner and save
  // semantics; the read-only scope reuses the same input lock (setReadonly,
  // hidden toolbar, no replace) so a viewer can't type into content they can't
  // push.
  const isReadOnly = $derived(
    isTrashed || isReadOnlyScope || unknownContent !== null
  );

  // Resolve "who can view this note" for the mention dropdown (see
  // `$lib/notes/share-users`): yourself, plus — when the note lives in a shared
  // scope — the scope's owner and members. The share state is an async backend
  // call, so we write the result into the bridges and (once resolved) nudge the
  // decoration plugin to re-evaluate the "self" highlight on any mentions that
  // rendered before the session/list was known. Reads authSession + tree so it
  // re-runs on sign-in/out and moves.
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
      userMentionBridge.state.users = users;
      if (crepe) {
        try {
          crepe.editor.action((ctx) =>
            refreshMentionDecorations(ctx.get(editorViewCtx))
          );
        } catch {
          // Editor not fully materialised yet; the next doc change rebuilds.
        }
      }
    });
    return () => {
      cancelled = true;
    };
  });

  // Plugin discovery can finish after a restored note has opened.
  $effect(() => {
    void calloutsEnabled;
    if (!crepe) return;
    try {
      crepe.editor.action((ctx) => refreshCallouts(ctx.get(editorViewCtx)));
    } catch {
      // Editor not fully materialised yet; it asks when it is.
    }
  });

  $effect(() => {
    // The texts of a language can arrive after it was chosen.
    void i18n.bundle;
    if (crepeReady) crepe?.editor.action(translatePlaceholder);
  });

  // A linked note can go to the trash, come back, or be deleted for good
  // while this note is open. The tree is replaced whole when that happens,
  // and whether a missing note was deleted is answered after the links ask.
  $effect(() => {
    void tree.notesById;
    void tree.collectionsById;
    void deletedNotes.version;
    if (!crepe) return;
    try {
      crepe.editor.action((ctx) =>
        refreshWikilinkDecorations(ctx.get(editorViewCtx))
      );
    } catch {
      // Editor not fully materialised yet; it builds them when it is.
    }
  });

  onMount(async () => {
    if (!host) return;
    try {
      mobile = isMobile();
      const note = await loadNote(noteId);
      if (!host) return; // unmounted while awaiting
      storedRevision = { id: note.id, revision: note.revision };

      // Build the live Doc + Awareness BEFORE we ask Crepe to materialise
      // the editor — the collab plugin needs them at bind time.
      //
      // We use a local `const` alongside assigning the top-level `let`
      // so TypeScript's narrowing survives the `await` boundaries
      // below — the top-level field could theoretically be reassigned
      // by an interleaving effect, which is why TS (and WebStorm's
      // strict analyzer) refuse to assume it stays non-null after an
      // await. The local can't be reassigned, so call sites stay
      // type-safe without `!` assertions.
      const localYDoc = new Y.Doc();
      yDoc = localYDoc;
      // A Markdown note's state is always the editor's fragment. A note
      // without one (new or imported) leaves the Doc empty, and the collab
      // service's applyTemplate seeds it from `note.body`.
      //
      // We also track whether the hydration left us with a real prosemirror
      // fragment. The default applyTemplate condition is
      // `yDocNode.textContent.length === 0`, which is true for image-only
      // paragraphs, empty headings, etc. — letting it run on a populated
      // fragment with no plain text would `fragment.delete(0, length)` and
      // wipe the doc, broadcasting the wipe to peers via collab. So we
      // only fall back to applyTemplate when the fragment is truly empty.
      let hydratedFragment = false;
      // Converted to a Folio note before this window's tree heard of it:
      // shown like a newer note until NoteKindRenderer opens it in Folio.
      const foreign = note.newer_version || note.folio;
      if (note.yrs_state.length > 0 && !foreign) {
        try {
          Y.applyUpdate(localYDoc, new Uint8Array(note.yrs_state));
          hydratedFragment = localYDoc.getXmlFragment('prosemirror').length > 0;
          savedState = heldBy(localYDoc);
        } catch (err) {
          console.warn('[NoteEditor] yrs_state hydration failed', err);
        }
      }

      // Same narrowing trick as `localYDoc` above.
      const localAwareness = new Awareness(localYDoc);
      awareness = localAwareness;
      try {
        const session = await etebaseSession();
        const userName = session?.username ?? 'You';
        localAwareness.setLocalStateField('user', {
          name: userName,
          color: pickCursorColor(userName)
        });
      } catch (err) {
        console.debug('[NoteEditor] no session for awareness', err);
      }

      // Bridge is per-note so uploads carry the right owning_note_id
      // (FK + sync routing) and the blob-URL cache disposes cleanly on
      // editor unmount. Everything else about Crepe construction (feature
      // flags, plugin stack, image hooks) lives in $lib/editor/crepe-setup.
      assetBridge = createAssetBridge(noteId);
      crepe = buildCrepe({
        host,
        mobile,
        mathEnabled,
        autoPairEnabled,
        mermaidEnabled,
        calloutsEnabled: () => calloutsEnabled,
        wikilinksEnabled,
        wikilinkOpenOnClick: () => wikilinkOpenOnClick,
        wikilinkBridge,
        userMentionsEnabled,
        userMentionBridge,
        currentUsername: () => authSession.current?.username ?? null,
        searchBridge,
        assetBridge,
        diagnosticsCheck: checkSegments,
        diagnosticsEnabled: spellcheckEnabled,
        browserSpellcheck: usesBrowserSpellcheck(),
        subscribeDiagnosticsInvalidated,
        onDiagnosticMenu: handleDiagnosticMenu,
        onDiagnosticMenuDismiss: closeDiagnosticPopover
      });
      await crepe.create();
      const schema = crepe.editor.action((ctx) => ctx.get(schemaCtx));
      const openedWithMath = mathEnabled;
      const noteUnknownContent = (found: UnknownContent) => {
        unknownContent = found;
        unknownContentIsMath =
          !openedWithMath &&
          found.nodes.length > 0 &&
          found.marks.length === 0 &&
          found.attributes.length === 0 &&
          found.nodes.every((name) => name === MATH_NODE);
      };
      // A note of a newer version is not read at all, only its body shown.
      const foundOnOpen = foreign
        ? { nodes: [], marks: [], attributes: [] }
        : findUnknownContent(localYDoc.getXmlFragment(EDITOR_FRAGMENT), schema);
      if (foundOnOpen) noteUnknownContent(foundOnOpen);

      // Keep the block-drag drop indicator aligned with the cursor. The
      // indicator is `position: fixed` but lives inside Dockview's
      // transformed panel, so it'd otherwise render offset by the chrome.
      // See drop-indicator-align.ts. Idempotent + global; the block handle
      // (and thus the indicator) only exists on desktop, where BlockEdit is on.
      if (!mobile) ensureDropIndicatorAlignment();

      // Register with the command bus as soon as Crepe is interactive.
      //
      // Do this BEFORE the subsequent awaits (`setupCollabProvider`'s
      // Tauri `noteRoomInfo` IPC in particular can take hundreds of ms
      // during cold app startup, when dockview is restoring a session's
      // worth of panels). The editor is fully typable the moment
      // `crepe.create()` resolves; if we wait until the end of onMount
      // to register, anything the user types in that window — including
      // hotkey-shaped events like AltGr+0 (`Ctrl+Alt+0` on German
      // Windows) — bypasses the manager and goes straight into the
      // contenteditable as a `}`. Reopening the note happened to win the
      // race because by then the IPC layer is warm.
      //
      // `onCommand` closes over the *current* `crepe`; reassignment in
      // onDestroy can't strand a stale reference. The bus's
      // `host.contains(target)` check uses this host element to exempt
      // the contenteditable from the blocked-input rule.
      if (host && crepe) {
        const activeCrepe = crepe;
        editorListener = {
          kind: 'markdown',
          host: editorRegionEl ?? host,
          noteId,
          onCommand: (id: string) => {
            // Editor-agnostic "find in this note" broadcast — open the
            // in-document find & replace bar. Handled before the markdown
            // action lookup since it isn't an `editor.markdown.*` command.
            if (id === SEARCH_ACTIVE_NOTE_COMMAND) {
              openSearch();
              return true;
            }
            // Commands dispatch straight to the view, past setReadonly.
            if (isReadOnly) return false;
            const action = MARKDOWN_ACTIONS[id];
            // A missing markdown action for an `editor.markdown.*` id is
            // catalogue drift (a hotkey command registered without a
            // matching action) and worth a warning. App-level ids (e.g.
            // the editor-agnostic `app.searchActiveNote` broadcast) are
            // expected to land here unhandled until markdown wires them
            // up — return `false` quietly so the keystroke falls through.
            if (!action) {
              if (
                id.startsWith('editor.markdown.') &&
                !FOLIO_ONLY_COMMANDS.has(id)
              ) {
                console.warn('[NoteEditor] unknown markdown command', id);
              }
              return false;
            }
            try {
              activeCrepe.editor.action(action);
              return true;
            } catch (err) {
              console.error('[NoteEditor] command threw', id, err);
              return false;
            }
          },
          canInsertMarkdown: () => !isReadOnly,
          // Drop a markdown snippet (e.g. a template body) at the caret.
          insertMarkdown: (markdown: string) => {
            if (isReadOnly) return false;
            try {
              activeCrepe.editor.action((ctx) =>
                insertMarkdownAtSelection(ctx, markdown)
              );
              return true;
            } catch (err) {
              console.error('[NoteEditor] insert threw', err);
              return false;
            }
          }
        };
        registerEditor(editorListener);
      }

      // Bind y-doc + awareness AFTER create, then snapshot the serializer
      // + view so we can render markdown on demand from any save trigger.
      let observedDocument: ProseMirrorNode;
      crepe.editor.action((ctx) => {
        if (foundOnOpen) return;
        // Registered before the binding so it runs ahead of the binding's
        // observer for any later transaction.
        stopUnknownWatch = watchUnknownContent(
          localYDoc,
          schema,
          (found, origin) => {
            // Unbind first: y-prosemirror's observer for this same transaction
            // runs right after this callback returns.
            ctx.get(collabServiceCtx).disconnect();
            stopUnknownWatch?.();
            stopUnknownWatch = null;
            noteUnknownContent(found);
            keepTypingFromBeforeUnknownContent(origin);
          }
        );
        const cs = ctx.get(collabServiceCtx);
        cs.bindDoc(yDoc!);
        if (awareness) cs.setAwareness(awareness);
        if (!hydratedFragment) {
          // Empty doc → seed the fragment from the markdown body. Use a
          // DETERMINISTIC origin (fixed client id) instead of cs.applyTemplate,
          // whose throwaway doc gets a random client id: a note that syncs as
          // Markdown without a fragment (an import, say) is seeded on every
          // device that opens it, so a random origin makes a merge stack the
          // copies and duplicate the body. A shared origin collapses to one;
          // live edits still diverge on the live doc's own client id. See
          // $lib/editor/seed-template.
          seedDeterministicTemplate(ctx, yDoc!, note.body);
        }
        // Drawing the content, ProseMirror on WebKit follows the empty last
        // line down past a code block, which scrolls the title out of view.
        const top = wysiwygPaneEl?.scrollTop ?? 0;
        cs.connect();
        if (wysiwygPaneEl) wysiwygPaneEl.scrollTop = top;
      });
      crepe.editor.action((ctx) => {
        const serializer = ctx.get(serializerCtx);
        const view = ctx.get(editorViewCtx);
        getMarkdown = () => serializer(view.state.doc);
        currentDocument = () => view.state.doc;
        observedDocument = view.state.doc;
        readLeadingHeading(view.state.doc);
      });
      if (foundOnOpen) {
        // Read-only from the start: no document hooks, no live room, no
        // history. A sync still refreshes what is shown.
        showReadOnlyMarkdown(note.body);
        listenForSync();
        crepeReady = true;
        loading = false;
        return;
      }

      // Hook yDoc updates AFTER bind/applyTemplate/connect so the initial
      // fragment population doesn't trip a phantom save. From here on, a doc
      // mutation — a local keystroke (via y-prosemirror's ySyncPlugin) or a
      // peer edit applied by the CollabProvider — schedules a debounced save.
      // The one exception is a state re-applied by handleSyncCompleted
      // (REMOTE_SYNC_ORIGIN): it's already on disk, so it skips the save (see
      // below). We don't go through the listener plugin's `markdownUpdated`
      // because it filters out transactions with `addToHistory === false`,
      // which is exactly what y-prosemirror sets on remote-applied syncs — i.e.
      // peer edits would update the visible editor but never reach SQLite until
      // the local user typed.
      yDocUpdateHandler = (_update, origin) => {
        if (!saveReady) return;
        // handleSyncCompleted re-applies the note's freshly-pulled yrs_state to
        // keep the open editor's live doc current. That state was just read
        // from SQLite, so it's already persisted — re-saving it only re-marks
        // the row dirty and re-pushes it, ping-ponging with the peer (and
        // amplifying any transient divergence into duplicated content under a
        // slow/lagging sync). Skip the save for that origin; the doc and DB
        // already agree. Peer edits arriving over the live relay carry a
        // different origin and still save, so they persist locally as before.
        // y-prosemirror can normalize its CRDT attributes on a selection-only
        // transaction after mount. Persist actual document edits, while still
        // retaining every live peer update even when its rendered text matches.
        const document = currentDocument?.();
        if (!document) return;
        const changed = !document.eq(observedDocument);
        observedDocument = document;
        if (changed) readLeadingHeading(document);
        const peerUpdate = provider !== null && origin === provider;
        if (origin !== REMOTE_SYNC_ORIGIN && (changed || peerUpdate))
          scheduleSave();
        if (changed || peerUpdate)
          scheduleHistoryCapture(
            peerUpdate || origin === REMOTE_SYNC_ORIGIN ? 'remote' : 'local'
          );
      };
      localYDoc.on('update', yDocUpdateHandler);
      const serialize = crepe.editor.action((ctx) => ctx.get(serializerCtx));
      removedText = watchRemovedText(localYDoc, {
        isPeer: (origin) => provider !== null && origin === provider,
        document: () => currentDocument?.() ?? null,
        // Stored before the removal itself can become a version.
        onRemoved: (before) => {
          if (!isReadOnly)
            void captureHistoryMarkdown(
              'edited',
              savedMarkdown(serialize(before))
            );
        }
      });
      saveReady = true;
      mounted = true;
      if (takesNewNoteCursor(noteId)) focusEditorEnd();

      if (!host) return;
      const undoKey = `markdown:${noteId}`;
      const savedUndo = await takeRetainedUndo<ProseMirrorUndoJSON>(
        undoKey,
        note,
        () => !!host
      );
      if (!host || !crepe) return;
      crepe.editor.action((ctx) => {
        const view = ctx.get(editorViewCtx);
        const restore =
          savedUndo && restoreProseMirrorUndo(view.state, savedUndo);
        if (restore) view.dispatch(restore);
      });
      releaseUndo = retainUndoOnUnload(undoKey, () => {
        const history = crepe?.editor.action((ctx) =>
          captureProseMirrorUndo(ctx.get(editorViewCtx).state)
        );
        return history ? { history, held: savedState } : null;
      });

      // Live collab is opt-in: a relay URL must be configured AND the
      // user has to have a live etebase session AND the note has to
      // have been pushed at least once (so it has a UID + key). Created
      // AFTER the editor is fully bound so the provider's doc-update
      // handler doesn't race with applyTemplate and doesn't attempt to
      // broadcast the initial fragment seed.
      lastSeenPushed = tree.notesById[noteId]?.pushed ?? false;
      await setupCollabProvider();
      // Closed meanwhile. `noteId` can be the next note's by now.
      if (!host) return;
      // Now that the initial pushed-state is captured, let the $effect
      // react to *changes* (specifically false → true when the
      // post-create sync lands) without re-firing for the value we just
      // consumed.
      collabReady = true;

      // React to login/logout while this note is open. Logout returns
      // null from noteRoomInfo (the Rust side gates on has_session and
      // wipes the local key) so the re-init will quietly tear down;
      // login flips the gate back on and reconnects.
      unsubSession = onSessionChange(() => {
        void setupCollabProvider();
      });

      // React to background sync completing. Two jobs:
      //   1. If this note's yrs_state was updated upstream, merge the
      //      latest disk state into our live Y.Doc. Y.applyUpdate is a
      //      CRDT-safe merge — local in-flight edits remain, the
      //      pulled bytes converge with them. Idempotent if the relay
      //      already delivered the same update.
      //   2. If any image in the doc resolves to a freshly-pulled
      //      asset, evict its blob URL from the bridge cache and
      //      dispatch a no-op `setNodeMarkup` on the matching image
      //      nodes so the Crepe NodeView re-fires `proxyDomURL` and
      //      paints the now-present bytes.
      // Both are best-effort: if the editor is mid-teardown when the
      // event fires, the no-op'd refs short-circuit safely.
      listenForSync();

      crepeReady = true;
      loading = false;

      // Expose restore + current-markdown to the History sidebar section,
      // which can't reach the live editor (and its Yjs doc) by props.
      unregisterHistory = registerNoteHistory(noteId, {
        restoreSnapshot: (markdown) => restoreMarkdownSnapshot(markdown),
        currentSnapshot: () => currentMarkdownSnapshot(),
        captureRestoreCheckpoint: () => captureMarkdownRestoreCheckpoint(),
        snapshotNow: () => snapshotHistoryNow(),
        peerCount: () => otherPeerCount(awareness),
        setCollabPaused: (paused) => setE2eCollabPaused(paused)
      });

      // Snapshot a baseline on open so a note that's never edited still starts
      // its timeline (the backend promotes the first version to 'created' and
      // dedups, so reopening unchanged content is a no-op). This does NOT mark
      // the session dirty — it's the loaded state, not a user edit. The
      // stored body is taken when there is one: the editor's own rendering of
      // it can differ in whitespace, which would read as an edit made here.
      if (note.body && !unknownContent) {
        void captureHistoryMarkdown('edited', note.body);
        // It lacks what was typed while the room was being connected.
        removedText?.notKept();
      } else void captureHistoryVersion('edited');
    } catch (err) {
      loadError = toErrorMessage(err);
      loading = false;
      console.error('[NoteEditor] load failed', err);
    }
  });

  function listenForSync() {
    void listen(TauriEventName.SyncCompleted, (payload) => {
      void handleSyncCompleted(
        payload.notes_pulled_ids,
        payload.assets_pulled_ids
      ).catch((err: unknown) =>
        console.error('[editor] sync refresh failed', err)
      );
    }).then((unlisten) => {
      unsubSync = unlisten;
    });
  }

  /**
   * Show `markdown` in the unbound editor. Only for a note with unknown
   * content: nothing here reaches the Yjs document.
   */
  /** Leave the document and the room, and show `body` read-only. */
  function showNewerVersion(body: string) {
    // Captured now, refused by the storage, and kept as a copy (see
    // captureCurrentNoteSave).
    void saveScheduler.flush().catch(() => {});
    crepe?.editor.action((ctx) => ctx.get(collabServiceCtx).disconnect());
    stopUnknownWatch?.();
    stopUnknownWatch = null;
    collabSession.disconnect();
    collabOnline = false;
    collabConfigured = false;
    unknownContent = { nodes: [], marks: [], attributes: [] };
    unknownContentIsMath = false;
    showReadOnlyMarkdown(body);
  }

  function showReadOnlyMarkdown(markdown: string) {
    crepe?.editor.action((ctx) => {
      const view = ctx.get(editorViewCtx);
      const schema = ctx.get(schemaCtx);
      let next: ProseMirrorNode | null = null;
      try {
        next = getDoc(markdown, ctx.get(parserCtx), schema) ?? null;
      } catch (err) {
        console.warn('[NoteEditor] stored body did not parse', err);
      }
      // Text the parser can't take still shows, as the raw Markdown.
      next ??= schema.topNodeType.create(
        null,
        schema.nodes.code_block.create(
          null,
          markdown ? schema.text(markdown) : null
        )
      );
      const tr = view.state.tr.replaceWith(
        0,
        view.state.doc.content.size,
        next.content
      );
      tr.setMeta('addToHistory', false);
      view.dispatch(tr);
      readLeadingHeading(view.state.doc);
    });
  }

  let closed = false;
  let unsavedState: { error: unknown; save: () => Promise<void> } | null = null;

  /**
   * Unknown content arrived while the note was open, and the editor has just
   * been unbound. Typing in the rich-text pane is in the document already, so
   * the document's state is saved without a body: a body rendered here would
   * lack the new content. The same save stores content the live room brought,
   * which a sync has not stored yet.
   */
  function keepTypingFromBeforeUnknownContent(origin: unknown) {
    const writable = !isTrashed && !isReadOnlyScope;
    if (
      writable &&
      (saveScheduler.pending || origin !== REMOTE_SYNC_ORIGIN) &&
      yDoc
    ) {
      const state = Y.encodeStateAsUpdate(yDoc);
      const id = noteId;
      const base =
        storedRevision.id === id ? storedRevision.revision : undefined;
      const save = async () => {
        try {
          await apiSaveNote({
            id,
            yrs_state: state,
            ...(base !== undefined ? { base_revision: base } : {})
          });
          markNoteSaved(id);
          clearSaveFailure(id);
          savingState = 'saved';
          unsavedState = null;
        } catch (err) {
          savingState = 'error';
          unsavedState = { error: err, save };
          if (closed) void reportClosedUnsaved(id, err, save);
          else reportSaveFailure(id, err, save);
          console.error('[NoteEditor] state save failed', err);
          throw err;
        }
      };
      void save().catch(() => {});
    }
    // Out of the Yjs transaction this runs in.
    queueMicrotask(() => {
      collabSession.disconnect();
      unregisterHistory?.();
      unregisterHistory = null;
      if (historyTimer) {
        clearTimeout(historyTimer);
        historyTimer = null;
      }
      historyDirty = false;
      historyLocalEdit = false;
    });
  }

  let unsubSession: (() => void) | null = null;
  /** Tauri `sync-completed` subscription. Unwrapped from a Promise<UnlistenFn>
   *  in onMount, called on destroy. Null until the listener resolves. */
  let unsubSync: (() => void) | null = null;

  // Track whether the note has been pushed across reactive updates so
  // we only kick off a collab re-init when that transitions (false →
  // true means the post-create sync just made the room reachable; true
  // → false means a wipe / re-create elsewhere). Without this guard the
  // $effect would fire on every loadTree (which replaces tree.notesById
  // wholesale) and we'd tear down + recreate the provider on every
  // save — noteRoomInfo is an etebase HTTP round-trip we don't want to
  // repeat for no reason.
  let lastSeenPushed = false;
  let collabReady = false;
  let e2eCollabPaused = false;

  $effect(() => {
    const pushed = tree.notesById[noteId]?.pushed ?? false;
    if (!collabReady) return;
    if (pushed === lastSeenPushed) return;
    lastSeenPushed = pushed;
    void setupCollabProvider();
  });

  /**
   * (Re)create the live-collab provider for the current note. Tears down
   * any existing one first so logout + relogin doesn't leak a stale
   * socket. Returns silently when prerequisites aren't met — no relay
   * URL configured, no session, or the note hasn't been pushed yet.
   */
  const collabSession = createCollabSession({
    getContext: () => {
      const url = getRoomSocketUrl(
        (getSettingValue('account.serverUrl') as string | undefined) ?? ''
      );
      if (!url || !(yDoc && awareness) || e2eCollabPaused || unknownContent)
        return null;
      return { noteId, url, value: { doc: yDoc, awareness } };
    },
    create: (context, connection) =>
      new CollabProvider({ ...connection, ...context }),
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

  async function setE2eCollabPaused(paused: boolean): Promise<void> {
    e2eCollabPaused = paused;
    if (paused) {
      collabSession.disconnect();
      collabOnline = false;
      collabConfigured = false;
      return;
    }
    await setupCollabProvider();
  }

  /**
   * Refresh the open editor after a successful sync. Called from the
   * `sync-completed` Tauri event handler.
   *
   * Both halves are best-effort: each guard short-circuits if the
   * editor is mid-teardown or simply doesn't care about the change.
   *
   *   notes_pulled_ids: if our noteId is in here, re-read the note's
   *     yrs_state from SQLite and `Y.applyUpdate` it into the live
   *     Y.Doc. Yjs is a CRDT, so this MERGES — it never overwrites
   *     local in-flight edits. Re-applying an already-known update
   *     (e.g. the live relay also delivered it) is a no-op.
   *
   *   assets_pulled_ids: walk the doc for image nodes whose src
   *     references one of these assets, evict the bridge's blob URL
   *     cache for those URLs, then dispatch a no-op `setNodeMarkup`
   *     on each matching node. The transaction wakes the Crepe image
   *     NodeView's update, which re-invokes `proxyDomURL`, which now
   *     hits the freshly-pulled SQLite row and returns a working blob
   *     URL — the broken-image placeholder repaints as the image.
   */
  async function handleSyncCompleted(
    notesPulledIds: string[],
    assetsPulledIds: string[]
  ) {
    if (unknownContent) {
      if (notesPulledIds.includes(noteId))
        showReadOnlyMarkdown((await loadNote(noteId)).body);
      return;
    }
    if (notesPulledIds.includes(noteId) && yDoc) {
      try {
        const fresh = await loadNote(noteId);
        // Converted to a version this app cannot write: nothing of it goes
        // into the document or to the room, see showNewerVersion.
        if (fresh.newer_version) {
          showNewerVersion(fresh.body);
          return;
        }
        // Converted to a Folio note elsewhere. Its state is not this editor's
        // document; the tree's next load opens it in Folio, and an edit not
        // yet saved here is kept as a copy.
        if (fresh.folio) return;
        if (fresh.id === storedRevision.id) {
          storedRevision = { id: fresh.id, revision: fresh.revision };
        }
        if (yDoc && fresh.yrs_state.length > 0) {
          // Tag the origin so yDocUpdateHandler skips the redundant re-save:
          // these bytes came straight from SQLite, so the row is already
          // up to date and pushing it again would only ping-pong with the peer.
          Y.applyUpdate(
            yDoc,
            new Uint8Array(fresh.yrs_state),
            REMOTE_SYNC_ORIGIN
          );
          // This pull brought content the editor doesn't know.
          if (unknownContent) showReadOnlyMarkdown(fresh.body);
        }
      } catch (err) {
        console.warn('[NoteEditor] sync-completed note merge failed', err);
      }
    }

    if (assetsPulledIds.length === 0 || !assetBridge || !crepe) return;

    // Build the set of URLs we want to refresh from the pulled ids
    // directly — NOT from `invalidate`'s return value. The bridge
    // doesn't cache failed resolves (the live-collab-arrived-image
    // case where the asset wasn't yet in SQLite), so the cache could
    // be empty even though the doc still references those URLs. Then
    // evict from the bridge so the kicked NodeView's proxyDomURL
    // hits SQLite afresh instead of returning a stale entry.
    const targetUrls = new Set(
      assetsPulledIds.map((id) => `${ASSET_SCHEME}${id}`)
    );
    assetBridge.invalidate(assetsPulledIds);

    try {
      crepe.editor.action((ctx) => {
        const view = ctx.get(editorViewCtx);
        const { state } = view;
        const tr = state.tr;
        let touched = false;
        state.doc.descendants((node, pos) => {
          // The Crepe image-block schema uses `image-block`; the inline
          // variant uses `image`. Both store the URL on the `src` attr.
          // Treat any node with a src attr in the target set as a hit
          // rather than enumerating known names — keeps us correct if
          // Crepe adds new image-shaped node types later.
          const src = node.attrs?.src;
          if (typeof src === 'string' && targetUrls.has(src)) {
            // No-op setNodeMarkup (same attrs) still produces a
            // transaction step that ProseMirror replays through the
            // NodeView's update(), which re-runs proxyDomURL. Bumping
            // a sentinel attr would be cleaner but the schema doesn't
            // declare one and adding it would invalidate existing
            // markdown round-trips.
            tr.setNodeMarkup(pos, undefined, { ...node.attrs });
            touched = true;
          }
        });
        if (touched) {
          // setMeta + addToHistory(false) so the kick doesn't pollute
          // undo history and the live-collab plugin doesn't echo a
          // semantically-empty change to peers.
          tr.setMeta('addToHistory', false);
          view.dispatch(tr);
        }
      });
    } catch (err) {
      console.warn('[NoteEditor] sync-completed asset kick failed', err);
    }
  }

  /**
   * Re-promote this editor to the top of the command bus stack when
   * the user clicks back into it. Without this, two notes open in
   * dockview would always route commands to whichever was registered
   * LAST — even after the user clicked the other one. focusin bubbles,
   * so we can watch the editor host and catch any contenteditable /
   * toolbar focus.
   *
   * No focusout handler: focusout fires on every toolbar click and
   * would pop the editor mid-action. The stack ordering alone is
   * enough — the editor stays "active" until another editor focuses
   * in or it unmounts.
   */
  $effect(() => {
    if (!editorRegionEl || !editorListener) return;
    const region = editorRegionEl;
    const listener = editorListener;
    const isWysiwygEndClick = (e: PointerEvent) => {
      const dom = crepe
        ? (() => {
            try {
              let result: HTMLElement | null = null;
              crepe?.editor.action((ctx) => {
                result = ctx.get(editorViewCtx).dom;
              });
              return result;
            } catch {
              return null;
            }
          })()
        : null;
      if (!dom) return false;
      return isEditorEndClick(
        dom as HTMLElement,
        e.target as Node | null,
        e.clientY
      );
    };
    const onFocusIn = () => {
      // registerEditor is the "re-promote" path too: if the listener
      // is already registered it gets moved to the top of the stack.
      registerEditor(listener);
    };
    const onPointerDown = (e: PointerEvent) => {
      registerEditor(listener);
      if (isWysiwygEndClick(e)) {
        e.preventDefault();
        queueMicrotask(() => focusEditorEnd());
      }
    };
    region.addEventListener('focusin', onFocusIn);
    region.addEventListener('pointerdown', onPointerDown, true);
    return () => {
      region.removeEventListener('focusin', onFocusIn);
      region.removeEventListener('pointerdown', onPointerDown, true);
    };
  });

  onDestroy(() => {
    stopUnknownWatch?.();
    stopUnknownWatch = null;
    releaseUndo?.();
    void saveScheduler.destroy();
    // Flush a final history version for edits made since the last capture,
    // while the editor (and getMarkdown) is still alive. Fire-and-forget —
    // the backend dedups, so a no-op close is harmless.
    if (historyTimer) {
      clearTimeout(historyTimer);
      historyTimer = null;
    }
    if (historyDirty) void captureHistoryVersion('edited');
    unregisterHistory?.();
    unregisterHistory = null;
    if (editorListener) {
      unregisterEditor(editorListener);
      editorListener = null;
    }
    unsubSession?.();
    unsubSession = null;
    unsubSync?.();
    unsubSync = null;
    // Drop our row from the global status store so the dockview
    // header doesn't keep showing stale icons after the panel closes.
    clearNoteStatus(noteId);
    closed = true;
    if (unsavedState)
      void reportClosedUnsaved(noteId, unsavedState.error, unsavedState.save);
    saveReady = false;
    if (yDoc && yDocUpdateHandler) {
      yDoc.off('update', yDocUpdateHandler);
    }
    yDocUpdateHandler = null;
    removedText?.stop();
    removedText = null;
    getMarkdown = null;
    currentDocument = null;

    // Detach y-prosemirror's collab plugins (ySyncPlugin / yCursorPlugin)
    // *synchronously* before the provider's awareness teardown runs.
    // provider.destroy() calls awareness.setLocalState(null), which fires
    // an awareness 'update' event. If yCursorPlugin is still observing,
    // it dispatches a cursor-decoration tx via view.dispatch — but
    // crepe.destroy() is async, so by the time that tx applies the
    // milkdown internal-plugin pipeline has already torn down
    // editorStateCtx and we get "Context 'editorState' not found".
    // cs.disconnect() reconfigures the editor's plugin list immediately
    // (no async, no view.dispatch — just view.updateState), pulling
    // yCursorPlugin out cleanly.
    if (crepe) {
      try {
        crepe.editor.action((ctx) => {
          ctx.get(collabServiceCtx).disconnect();
        });
      } catch (err) {
        console.debug('[NoteEditor] collab disconnect failed', err);
      }
    }

    collabSession.destroy();
    collabOnline = false;
    collabConfigured = false;
    void crepe
      ?.destroy()
      .catch((err: unknown) => console.error('[editor] destroy failed', err));
    crepe = null;
    awareness?.destroy();
    awareness = null;
    yDoc?.destroy();
    yDoc = null;
    // Crepe destroy synchronously rips down ProseMirror; image views
    // are gone by now, so revoking the blob URLs here is safe (and
    // necessary — they'd otherwise leak for the editor's lifetime).
    assetBridge?.dispose();
    assetBridge = null;
    crepeReady = false;
  });

  // Push the read-only state into Crepe whenever either side changes.
  // Re-runs when crepeReady flips (handles the initial-state case for a
  // note that was already trashed / in a view-only share when the tab
  // opened) and when the lock changes (remote pull, local restore from
  // another window, or a share's access level changing under us).
  $effect(() => {
    if (!crepeReady || !crepe) return;
    crepe.setReadonly(isReadOnly);
  });

  /**
   * Apply `markdown` to the live document as collaborative edits, touching only
   * what actually changed.
   *
   * Deliberately NOT `collabService.applyTemplate`: that deletes the entire
   * XmlFragment and merges a freshly-built throwaway Y.Doc, so every call
   * tombstones the whole document and appends a complete new copy, which
   * would balloon the append-only `yrs_state` (and the bytes we broadcast)
   * and wipe any concurrent peer edit. `minimalDocDiff` gives
   * us one small step instead, which y-prosemirror turns into Yjs ops
   * proportional to the real edit — and an unchanged document produces NO
   * transaction at all, so a no-op sync costs nothing.
   *
   * The resulting ops still ride the normal save + broadcast path, so History's
   * Restore converges across devices like any other edit.
   */
  function applyMarkdown(markdown: string) {
    if (!crepe || isReadOnly) throw new Error(tUi('history.restoreReadOnly'));
    crepe.editor.action((ctx) => {
      const view = ctx.get(editorViewCtx);
      const next = getDoc(markdown, ctx.get(parserCtx), ctx.get(schemaCtx));
      if (!next) return;
      const diff = minimalDocDiff(view.state.doc, next);
      if (!diff) return; // identical → emit nothing
      // Keep the restore off the editor's undo stack. Ctrl+Z is for the
      // user's own typing; reverting a restore is History's job, via its own
      // "Undo restore" affordance. Without this, one keystroke silently
      // rolls back a whole restore — and, because the restore is a normal
      // CRDT edit, that rollback propagates to every connected peer.
      //
      // Crepe installs Milkdown's history plugin, which wraps
      // prosemirror-history, so `addToHistory: false` is the opt-out that
      // matters here. (plugin-collab also installs y-prosemirror's
      // yUndoPlugin, but nothing binds Ctrl+Z to it.)
      const tr = view.state.tr.replace(diff.from, diff.to, diff.slice);
      tr.setMeta('addToHistory', false);
      view.dispatch(tr);
    });
  }

  function currentMarkdownSnapshot(): string {
    return getMarkdown ? getMarkdown() : '';
  }

  async function captureMarkdownRestoreCheckpoint() {
    const body = getMarkdown ? getMarkdown() : '';
    // Started first: it reads whether a peer or a sync made the pending edits.
    const capture = storeHistoryMarkdown('edited', body);
    clearPendingHistoryCapture();
    try {
      return { body, checkpointId: (await capture)?.id ?? null };
    } catch (err) {
      // The edits are still in no version.
      scheduleHistoryCapture('local');
      throw err;
    }
  }

  function restoreMarkdownSnapshot(markdown: string) {
    withHistoryAutoCaptureSuppressed(() => applyMarkdown(markdown));
    clearPendingHistoryCapture();
  }

  /**
   * Capture the current state immediately (deduped) and reset the idle timer.
   * Invoked by the History panel's refresh button — an explicit refresh should
   * also snapshot what the user is currently looking at, and clearing the
   * pending idle timer means the next auto-capture is measured from now.
   */
  async function snapshotHistoryNow() {
    if (historyTimer) {
      clearTimeout(historyTimer);
      historyTimer = null;
    }
    await captureHistoryVersion('edited');
  }

  /** Characters in the document, not in its Markdown: writing a large note
   *  out as Markdown takes too long to do while someone types. */
  function currentCharCount(): number {
    const document = currentDocument?.();
    return document ? visibleCharCount(document) : 0;
  }

  /** Configured idle delay (ms) before an auto-snapshot; default 3 min. */
  function historyIdleMs(): number {
    const v = Number(getSettingValue('data.historyIdleSeconds'));
    return (Number.isFinite(v) && v > 0 ? v : HISTORY_IDLE_DEFAULT_S) * 1000;
  }

  /** Configured number of changed visible chars that forces a snapshot. */
  function historyTokenThreshold(): number {
    const v = Number(getSettingValue('data.historyTokenThreshold'));
    return Number.isFinite(v) && v > 0 ? v : HISTORY_TOKENS_DEFAULT;
  }

  function clearPendingHistoryCapture() {
    if (historyTimer) {
      clearTimeout(historyTimer);
      historyTimer = null;
    }
    historyDirty = false;
    historyLocalEdit = false;
    removedText?.kept();
    lastSnapshotChars = currentCharCount();
    lastCharCheck = Date.now();
  }

  function withHistoryAutoCaptureSuppressed<T>(fn: () => T): T {
    const wasSuppressed = suppressHistoryAutoCapture;
    suppressHistoryAutoCapture = true;
    try {
      return fn();
    } finally {
      suppressHistoryAutoCapture = wasSuppressed;
    }
  }

  /**
   * Called on every editor change. Arms the idle-debounce snapshot, and — so a
   * long uninterrupted session still gets versions — snapshots immediately once
   * the configured number of visible characters has changed since the last one.
   * The check is throttled, so fast typing doesn't count on every keystroke.
   */
  function scheduleHistoryCapture(origin: VersionOrigin) {
    if (isReadOnly) return;
    if (suppressHistoryAutoCapture) return;
    historyDirty = true;
    if (origin === 'local') historyLocalEdit = true;

    const now = Date.now();
    if (now - lastCharCheck >= 750) {
      lastCharCheck = now;
      const changed = Math.abs(currentCharCount() - lastSnapshotChars);
      if (changed >= historyTokenThreshold()) {
        if (historyTimer) {
          clearTimeout(historyTimer);
          historyTimer = null;
        }
        void captureHistoryVersion('edited');
        return;
      }
    }

    if (historyTimer) clearTimeout(historyTimer);
    historyTimer = setTimeout(() => {
      historyTimer = null;
      void captureHistoryVersion('edited');
    }, historyIdleMs());
  }

  async function captureHistoryVersion(
    action: VersionAction
  ): Promise<VersionSummary | null> {
    if (!getMarkdown || unknownContent) return null;
    return captureHistoryMarkdown(action, savedMarkdown(getMarkdown()));
  }

  async function captureHistoryMarkdown(
    action: VersionAction,
    markdown: string
  ): Promise<VersionSummary | null> {
    try {
      return await storeHistoryMarkdown(action, markdown);
    } catch (err) {
      console.debug('[NoteEditor] history capture failed', err);
      return null;
    }
  }

  async function storeHistoryMarkdown(
    action: VersionAction,
    markdown: string
  ): Promise<VersionSummary | null> {
    const origin: VersionOrigin =
      action === 'edited' && historyDirty && !historyLocalEdit
        ? 'remote'
        : 'local';
    historyDirty = false;
    historyLocalEdit = false;
    removedText?.kept();
    // Reset the threshold baseline to the snapshot we're taking (even on a
    // no-op dedup the content is now the baseline, so we don't re-fire).
    lastSnapshotChars = currentCharCount();
    const created = await captureNoteVersion(
      noteId,
      'markdown',
      action,
      markdown,
      null,
      origin
    ).catch((error: unknown) => {
      removedText?.notKept();
      throw error;
    });
    // Only nudge the sidebar when a version was actually written (a no-op
    // dedup returns null and shouldn't trigger a re-list).
    if (created) bumpNoteHistory(noteId);
    return created;
  }

  $effect(() => saveScheduler.subscribeSuspend());

  const saveScheduler = createSaveScheduler({
    noteId: () => noteId,
    canSave: () => !isReadOnly,
    checkpoint: () => {
      if (yDoc && getMarkdown && !isReadOnly)
        checkpointBrowserDocument(noteId, yDoc, 'markdown');
    },
    capture: captureCurrentNoteSave,
    delayMs: () => saveDebounceMs,
    onError: (error) => {
      savingState = 'error';
      console.error('[NoteEditor] save failed', error);
    }
  });
  function scheduleSave() {
    saveScheduler.schedule();
    savingState = saveScheduler.pending ? 'pending' : 'idle';
  }

  /** The text a save stores. History captures it too, so a pull can tell
   *  whether the note changed here since its last version. */
  function savedMarkdown(markdown: string) {
    return trimTrailingOnSave ? trimTrailing(markdown) : markdown;
  }

  /** What the stored note has of this document. y-prosemirror can add to it
   *  without a change to the text, which is not saved. */
  let savedState = '';

  function currentNoteSaveInput() {
    if (isReadOnlyScope || unknownContent || !getMarkdown) return null;
    const markdown = savedMarkdown(getMarkdown());
    if (yDoc) savedState = heldBy(yDoc);
    return {
      id: noteId,
      body: markdown,
      yrs_state: yDoc ? Y.encodeStateAsUpdate(yDoc) : undefined,
      // Names what this document was made from. If a sync changed the note
      // since and the editor has not taken that in yet, the save is merged
      // with it and does not replace it.
      ...(storedRevision.id === noteId && storedRevision.revision !== undefined
        ? { base_revision: storedRevision.revision }
        : {})
    };
  }

  /** The revision of the note as last loaded, saved or merged in here. */
  let storedRevision: StoredRevision = { id: '' };

  function captureCurrentNoteSave(
    opts: { updateStatus?: boolean } = {}
  ): (() => Promise<void>) | null {
    const input = currentNoteSaveInput();
    if (!input) return null;
    const updateStatus = opts.updateStatus ?? true;
    const capturedNoteId = input.id;
    const acknowledge = captureBrowserAcknowledgement(capturedNoteId);
    const here = tree.notesById[capturedNoteId];
    return async () => {
      // Captured before the note turned out to hold unknown content: its body
      // would replace the stored one, which shows that content.
      const { body: _body, ...stateOnly } = input;
      let saved;
      try {
        saved = await apiSaveNote(
          unknownContent ? stateOnly : input,
          acknowledge.token
        );
      } catch (err) {
        // A newer app converted the note before this edit was stored. The
        // edit is kept as a note of its own, as a pull keeps unsent edits.
        if (!isNewerVersionRefusal(err) || input.body === undefined) throw err;
        await createNoteIn(
          here?.parent_collection_id ?? null,
          `${here?.title ?? 'Untitled'} (conflict, ${new Date().toISOString().slice(0, 10)})`,
          'markdown',
          input.body,
          here?.tags ?? []
        );
        // The browser's draft of this edit is kept now, as after a save.
        acknowledge();
        return;
      }
      if (yDoc && noteId === saved.id && storedRevision.id === saved.id) {
        storedRevision = takeInSaved(
          yDoc,
          input.yrs_state,
          saved,
          REMOTE_SYNC_ORIGIN
        );
      }
      acknowledge();
      // Mirror the new modified timestamp in every window's cache so the
      // metadata panel reflects the save without a tree refetch.
      markNoteSaved(capturedNoteId);
      if (updateStatus)
        savingState = saveScheduler.pending ? 'pending' : 'saved';
    };
  }

  // --- In-document find & replace -------------------------------------------
  //
  // The heavy lifting (matching, decorations, navigation, replace) lives in
  // the search prose plugin; this side just owns the bar's open state + the
  // two field values and forwards user intent through `searchBridge`. Match
  // count / active index flow back via `searchBridge.state`.

  function focusEditorView() {
    if (!crepe) return;
    try {
      crepe.editor.action((ctx) => ctx.get(editorViewCtx).focus());
    } catch (err) {
      console.debug('[NoteEditor] focus editor failed', err);
    }
  }

  function focusEditorEnd() {
    if (!crepe) return;
    try {
      crepe.editor.action((ctx) => {
        const view = ctx.get(editorViewCtx);
        const tr = view.state.tr.setSelection(
          ProseSelection.atEnd(view.state.doc)
        );
        view.dispatch(tr);
        view.focus();
      });
    } catch (err) {
      console.debug('[NoteEditor] focus editor end failed', err);
    }
  }

  /**
   * The WYSIWYG pane claims dropped images for Crepe (see $lib/file-drop), but
   * ProseMirror only hears a drop that lands on its own element: the text
   * column, no taller than the note. Replay one that lands in the space around
   * it at the nearest point of the text, so the whole pane takes the image.
   */
  function forwardFileDropToEditor(event: DragEvent) {
    if (!crepe || !isFileDrag(event) || isReplayedFileDrop(event)) return;
    const images = filesClaimedByZone(
      droppedFiles(event),
      fileDropZoneFor(event.currentTarget)
    );
    if (images.length === 0) return;
    try {
      const { dom } = crepe.editor.action((ctx) => ctx.get(editorViewCtx));
      if (event.target instanceof Node && dom.contains(event.target)) return;
      event.preventDefault();
      const box = dom.getBoundingClientRect();
      replayFileDrop(dom, images, {
        clientX: Math.min(Math.max(event.clientX, box.left + 1), box.right - 1),
        clientY: Math.min(Math.max(event.clientY, box.top + 1), box.bottom - 1)
      });
    } catch (err) {
      console.debug('[NoteEditor] forward file drop failed', err);
    }
  }

  $effect(() => {
    const pane = wysiwygPaneEl;
    if (!pane) return;
    pane.addEventListener('drop', forwardFileDropToEditor);
    return () => pane.removeEventListener('drop', forwardFileDropToEditor);
  });

  function openSearch() {
    searchOpen = true;
    // Restore the modifiers (a prior close cleared the plugin's copy) and
    // re-run the current query — covers reopening with text already typed.
    searchBridge.setOptions({ ...searchOptions });
    searchBridge.setQuery(searchQuery.trim());
    void tick().then(() => searchBar?.focus());
  }

  function closeSearch() {
    searchOpen = false;
    searchBridge.clear();
    focusEditorView();
  }

  function handleSearchInput(value: string) {
    searchQuery = value;
    searchBridge.setQuery(value.trim());
  }

  function handleReplaceInput(value: string) {
    replaceValue = value;
  }

  // Toggle a single modifier and push the new set into the plugin, which
  // recomputes matches against it.
  function toggleMatchCase() {
    searchOptions.caseSensitive = !searchOptions.caseSensitive;
    searchBridge.setOptions({ ...searchOptions });
  }
  function toggleWholeWord() {
    searchOptions.wholeWord = !searchOptions.wholeWord;
    searchBridge.setOptions({ ...searchOptions });
  }
  function toggleRegex() {
    searchOptions.regex = !searchOptions.regex;
    searchBridge.setOptions({ ...searchOptions });
  }
  function togglePreserveCase() {
    // Replace-only modifier — no need to recompute matches, but keep the
    // plugin's copy current so the next replace honours it.
    searchOptions.preserveCase = !searchOptions.preserveCase;
    searchBridge.setOptions({ ...searchOptions });
  }

  function doReplaceCurrent() {
    if (isReadOnly) return;
    searchBridge.replaceCurrent(replaceValue);
  }

  function doReplaceAll() {
    if (isReadOnly) return;
    searchBridge.replaceAll(replaceValue);
  }

  // Desktop toolbar visibility is a per-device toggle (default on). The
  // settings.values read makes this $derived re-evaluate when the user flips
  // the toggle live. Read-only notes (trashed or view-only share) hide the
  // toolbar too — it'd be misleading to show formatting buttons over a
  // read-only banner.
  const desktopToolbarEnabled = $derived(
    (settings.values['editor.desktopToolbar'] ?? true) as boolean
  );
  const showDesktopToolbar = $derived(
    !mobile && crepeReady && !isReadOnly && desktopToolbarEnabled
  );
  const showMobileToolbar = $derived(mobile && crepeReady && !isReadOnly);

  // Mirror our reactive status into the global per-note store so the
  // dockview right-header (NoteStatusIcons.svelte) can render the
  // icons next to the popout button. Re-runs whenever any of the
  // four fields changes; cleared in onDestroy so closing the panel
  // also removes the row.
  $effect(() => {
    setNoteStatus(noteId, {
      collabConfigured,
      collabOnline,
      savingState,
      isTrashed,
      readOnly: isReadOnlyScope
    });
  });
  $effect(() => {
    if (mobile || !crepeReady || !host) return;
    return registerNoteOutline(noteId, host);
  });
</script>

<div class="note-editor flex h-full w-full flex-col" data-note-editor={noteId}>
  {#if showDesktopToolbar}
    <div
      class="desktop-editor-header flex min-h-9 items-center gap-1 border-b border-border bg-background px-2"
    >
      <div class="min-w-0 flex-1">
        <EditorToolbar
          {crepe}
          menuPlacement="bottom"
          dense
          class="bg-background"
        />
      </div>
    </div>
  {/if}
  {#if isTrashed}
    <TrashBanner {noteId} />
  {/if}
  {#if unknownContent}
    <ViewOnlyBanner
      message={tUi(
        unknownContentIsMath
          ? 'editor.unknownContent.mathBanner'
          : 'editor.unknownContent.banner'
      )}
    />
  {:else if isReadOnlyScope && !isTrashed}
    <ViewOnlyBanner />
  {/if}
  {#if searchOpen}
    <!--
      Replace is gated on !isReadOnly: a read-only note (trashed or a
      view-only share) can still be searched, but the bar then collapses to
      find-only because the replace callbacks are omitted.
    -->
    <FindBar
      bind:this={searchBar}
      query={searchQuery}
      matchCount={searchBridge.state.matchCount}
      activeIndex={searchBridge.state.activeIndex}
      busy={false}
      placeholder={tUi('find.placeholder')}
      onInput={handleSearchInput}
      onNext={() => searchBridge.next()}
      onPrevious={() => searchBridge.previous()}
      onClose={closeSearch}
      matchCase={searchOptions.caseSensitive}
      wholeWord={searchOptions.wholeWord}
      useRegex={searchOptions.regex}
      onToggleMatchCase={toggleMatchCase}
      onToggleWholeWord={toggleWholeWord}
      onToggleRegex={toggleRegex}
      replaceValue={isReadOnly ? undefined : replaceValue}
      onReplaceInput={isReadOnly ? undefined : handleReplaceInput}
      onReplace={isReadOnly ? undefined : doReplaceCurrent}
      onReplaceAll={isReadOnly ? undefined : doReplaceAll}
      preserveCase={searchOptions.preserveCase}
      onTogglePreserveCase={isReadOnly ? undefined : togglePreserveCase}
    />
  {/if}
  <!--
    flex-1 + min-h-0 (not h-full) so the scroll area fills the *remaining*
    height after the desktop toolbar and trash banner take theirs.
    h-full was strict-100%-of-parent and could overflow the parent chrome,
    especially on mobile where focused content can tempt the webview to
    scroll the document body to "fix" it.
  -->
  <div
    bind:this={editorRegionEl}
    class="relative min-h-0 w-full flex-1 overflow-hidden"
  >
    {#if loadingSign.shown}
      <p
        class="absolute inset-0 z-10 bg-background px-6 py-4 text-sm text-muted-foreground"
        role="status"
      >
        {tUi('editor.markdown.loading')}
      </p>
    {:else if loadError}
      <p class="absolute left-0 top-0 z-10 px-6 py-4 text-sm text-destructive">
        {tUiFormat('editor.markdown.loadFailed', { error: loadError })}
      </p>
    {/if}
    <div class="flex h-full w-full">
      <!--
        Dropped images belong to Crepe's upload plugin (see $lib/file-drop);
        a read-only editor ignores drops, so it doesn't claim them. The pane
        is wider and taller than the text, so it passes on a drop that missed.
      -->
      <div
        bind:this={wysiwygPaneEl}
        data-note-scroll
        data-note-scroll-ready={loading ? undefined : ''}
        data-file-drop-accept={isReadOnly ? undefined : IMAGE_ACCEPT}
        class="themed-scrollbar h-full w-full scroll-pb-[var(--mobile-toolbar-height)] overflow-y-auto"
      >
        {#if showInlineTitle}
          <div class="mx-auto max-w-3xl" class:mobile-inline-title={mobile}>
            <NoteInlineTitle
              {noteId}
              readonly={isTrashed || isReadOnlyScope}
              compact={mobile}
              onEnter={focusBodyStart}
            />
          </div>
        {/if}
        <div
          bind:this={host}
          class="mx-auto min-h-full max-w-3xl"
          class:mobile-editor={mobile}
          class:has-inline-title={showInlineTitle}
          class:wikilink-open-on-click={wikilinkOpenOnClick}
        ></div>
      </div>
    </div>
  </div>
</div>

{#if showMobileToolbar}
  <MobileEditorToolbar {crepe} />
{/if}

<!--
  Wikilink popup: portal'd out of the editor's overflow container via
  position:fixed (see WikilinkMenu's `style` derivation). Rendered
  here at the root of the component template so it isn't clipped by
  the scroll wrapper.  Closed and gated by `bridge.state.open`, which
  the plugin only flips when wikilinks are enabled, so leaving this
  in the tree unconditionally costs ~0 when the setting is off.
-->
<WikilinkMenu bridge={wikilinkBridge} />

<!--
  User-mention popup — same portal/position:fixed story as WikilinkMenu, and
  likewise gated by `bridge.state.open` so it costs ~0 when mentions are off.
-->
<UserMentionMenu bridge={userMentionBridge} />
