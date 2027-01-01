<script lang="ts">
  import { onDestroy, onMount, tick } from 'svelte';
  import * as Y from 'yjs';
  import { Awareness } from 'y-protocols/awareness';
  import {
    type CommandsState,
    type CompletionActions,
    type CompletionItem,
    type CompletionState,
    type FindActions,
    type FindState,
    type FolioHost,
    type FolioSurfaces,
    type LinkKind,
    type LinkLook
  } from 'folio-codemirror';
  import {
    authSession,
    captureNoteVersion,
    etebaseSession,
    getRoomSocketUrl,
    loadNote,
    onSessionChange,
    saveNote as apiSaveNote,
    type SavedNote,
    type VersionAction,
    type VersionOrigin
  } from '$lib/api';
  import { listen, TauriEventName } from '$lib/api/events';
  import { toErrorMessage } from '$lib/api/errors';
  import { openExternalUrl } from '$lib/api/external-url';
  import { createAssetBridge, type AssetBridge } from '$lib/assets/bridge';
  import { captureBrowserAcknowledgement } from '$lib/browser/recovery';
  import { checkpointBrowserDocument } from '$lib/browser/document-recovery';
  import { createCollabSession } from '$lib/editor/collab-session';
  import { pickCursorColor } from '$lib/editor/cursor-color';
  import { otherPeerCount } from '$lib/editor/awareness-presence';
  import {
    attachFolioSession,
    createFolioSession,
    type FolioCore,
    type FolioSession
  } from '$lib/editor/folio/session';
  import { FOLIO_COMMANDS } from '$lib/editor/folio/commands';
  import { folioRoomKey } from '$lib/editor/folio/room-key';
  import {
    parkCore,
    parkScroll,
    takeParkedCore,
    takeParkedScroll
  } from '$lib/editor/folio/parked-cores';
  import {
    scrollAnchor,
    scrollToAnchor,
    type ScrollAnchor
  } from '$lib/editor/folio/scroll-anchor';
  import { onHibernate } from '$lib/editor/retained-undo';
  import {
    noteHref,
    parseNoteHref,
    parseUserHref,
    userHref
  } from '$lib/editor/plugins';
  import { isEditorEndClick } from '$lib/editor/end-click';
  import {
    followMissingNoteLink,
    noteLinkTargetIconElement,
    noteLinkTargetLabel
  } from '$lib/editor/plugins/note-link-target';
  import {
    noteLinkTarget,
    resolveNoteIdByTitle
  } from '$lib/editor/plugins/prose/wikilink/note-resolve';
  import { deletedNotes } from '$lib/stores/deleted-notes.svelte';
  import { takesNewNoteCursor } from '$lib/editor/new-note-focus';
  import { createSaveScheduler } from '$lib/editor/save-scheduler';
  import {
    IMAGE_ACCEPT,
    droppedFiles,
    fileDropZoneFor,
    filesClaimedByZone,
    isFileDrag,
    isReplayedFileDrop,
    isImageFile,
    normalizeImageFile,
    replayFileDrop
  } from '$lib/file-drop';
  import {
    SEARCH_ACTIVE_NOTE_COMMAND,
    registerEditor,
    unregisterEditor,
    type EditorListener
  } from '$lib/hotkeys/bus.svelte';
  import { isNewerVersionRefusal } from '$lib/notes/remote-change';
  import { resolveShareScopeUsers } from '$lib/notes/share-users';
  import { isMobile } from '$lib/platform';
  import { getSettingValue } from '$lib/settings/store.svelte';
  import { markdownExtensionEnabled } from '$lib/plugins/registry.svelte';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import { waitSign } from '$lib/wait-sign.svelte';
  import { collectionScopeIsReadOnly } from '$lib/stores/note-source.svelte';
  import {
    bumpNoteHistory,
    registerNoteHistory
  } from '$lib/stores/note-history-bridge.svelte';
  import {
    clearNoteStatus,
    setNoteStatus
  } from '$lib/stores/note-status.svelte';
  import { requestOpenNote } from '$lib/stores/open-note-intent.svelte';
  import { createNoteIn, markNoteSaved, tree } from '$lib/stores/tree.svelte';
  import { CollabProvider } from '$lib/sync/collab-provider';
  import { registerFolioOutline } from '$lib/stores/note-outline.svelte';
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
    openDiagnosticPopover
  } from '$lib/diagnostics/popover-bridge.svelte';
  import NoteInlineTitle from './note-editor/NoteInlineTitle.svelte';
  import EditorToolbar from './editor-toolbar/EditorToolbar.svelte';
  import FindBar from './FindBar.svelte';
  import FolioCompletionMenu from './note-editor/FolioCompletionMenu.svelte';
  import { folderPathLabel } from '$lib/notes/folder-path';
  import { rankSubstringMatches } from '$lib/search/substring-rank';
  import {
    mentionAccessLabel,
    type MentionUser
  } from '$lib/editor/plugins/user-mention-bridge.svelte';
  import MobileEditorToolbar from './editor-toolbar/MobileEditorToolbar.svelte';
  import TrashBanner from './note-editor/TrashBanner.svelte';
  import ViewOnlyBanner from './note-editor/ViewOnlyBanner.svelte';

  interface Props {
    noteId: string;
  }
  let { noteId }: Props = $props();

  const saveDebounceMs = $derived.by(() => {
    const n = Number(getSettingValue('editor.autoSaveDebounce'));
    return Number.isFinite(n) ? Math.min(5000, Math.max(100, n)) : 800;
  });
  const wikilinksEnabled = $derived(
    (getSettingValue('editor.wikilinks') as boolean | undefined) ?? true
  );
  const userMentionsEnabled = $derived(
    (getSettingValue('editor.userMentions') as boolean | undefined) ?? true
  );
  const wikilinkOpenOnClick = $derived(
    (getSettingValue('editor.wikilinkOpenOnClick') as boolean | undefined) ??
      true
  );
  const opensOnClick = (address: string, kind: LinkKind) =>
    kind === 'wikilink' || parseNoteHref(address) !== null;
  const browserSpellcheck = usesBrowserSpellcheck();
  /** Folio stops drawing what these turn off; the note's text stays. */
  const features = $derived({
    math: (getSettingValue('editor.math') as boolean | undefined) ?? true,
    mermaid: (getSettingValue('editor.mermaid') as boolean | undefined) ?? true,
    autoPair:
      (getSettingValue('editor.autoPair') as boolean | undefined) ?? true,
    callouts: markdownExtensionEnabled('callouts'),
    // The setting is about note links: web links and mentions take the caret.
    openLinksOnClick: wikilinkOpenOnClick && opensOnClick,
    // Web builds leave prose to the browser's checker, see `host.check`.
    spellcheck: browserSpellcheck && spellcheckEnabled()
  });

  let host: HTMLDivElement | null = $state(null);
  let regionEl: HTMLDivElement | null = $state(null);
  let session: FolioSession | null = $state(null);
  let assetBridge: AssetBridge | null = null;
  let loading = $state(true);
  // The note is on screen before its live room is there.
  const loadingSign = waitSign(() => loading && !session);
  let loadError = $state<string | null>(null);
  let mobile = $state(false);
  let savingState = $state<'idle' | 'pending' | 'saving' | 'saved' | 'error'>(
    'idle'
  );
  let collabOnline = $state(false);
  let collabConfigured = $state(false);
  let leadingHeading = $state('');
  /** Null until the people who can see the note are known. */
  let mentionUsers = $state<MentionUser[] | null>(null);
  let mentionUsersLoad: Promise<MentionUser[]> = Promise.resolve([]);
  /** The revision of the note as last loaded or saved here. */
  let storedRevision: { id: string; revision?: number } = { id: '' };

  const isTrashed = $derived(tree.ready && !tree.isLive(noteId));
  const isReadOnlyScope = $derived.by(() => {
    const n = tree.ready ? tree.notesById[noteId] : undefined;
    return n
      ? collectionScopeIsReadOnly(n.parent_collection_id, tree.collectionsById)
      : false;
  });
  // Converted back to classic before this window's tree heard of it: its
  // body is shown read-only until NoteKindRenderer opens the classic editor.
  let foreign = $state(false);
  const isReadOnly = $derived(isTrashed || isReadOnlyScope || foreign);
  /** The toolbar's buttons, as Folio's `commands` surface hands them out. */
  let commands = $state<CommandsState | null>(null);
  const showToolbar = $derived(commands !== null && !isReadOnly);
  const showDesktopToolbar = $derived(
    showToolbar &&
      !mobile &&
      ((getSettingValue('editor.desktopToolbar') ?? true) as boolean)
  );
  const sameTitle = (a: string, b: string) =>
    a.trim().toLocaleLowerCase() === b.trim().toLocaleLowerCase();
  const showInlineTitle = $derived(
    !sameTitle(leadingHeading, tree.notesById[noteId]?.title ?? '')
  );

  function readLeadingHeading(markdown: string) {
    leadingHeading = /^# (.+)\n/.exec(markdown)?.[1] ?? '';
  }

  // --- Live room -----------------------------------------------------------

  /** The room's provider reads and writes the Folio editor as it would a
   *  Y.Doc, and Folio shares carets through the awareness. The awareness
   *  needs a Y.Doc of its own for its client id. */
  const awareness = new Awareness(new Y.Doc());
  let provider: CollabProvider | null = null;

  /** A peer's edit, from the room: saved here too, and kept in history. */
  function takeRoomUpdate(_update: Uint8Array, origin: unknown) {
    if (!provider || origin !== provider) return;
    scheduleSave();
    scheduleHistoryCapture('remote');
  }

  const collabSession = createCollabSession({
    getContext: () => {
      const url = getRoomSocketUrl(
        (getSettingValue('account.serverUrl') as string | undefined) ?? ''
      );
      if (!url || !session || foreign) return null;
      return { noteId, url, value: session };
    },
    create: (doc, connection) =>
      new CollabProvider({ ...connection, doc, awareness }),
    roomKey: folioRoomKey,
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
  let lastSeenPushed = false;
  let collabReady = false;
  $effect(() => {
    const pushed = tree.notesById[noteId]?.pushed ?? false;
    if (!collabReady || pushed === lastSeenPushed) return;
    lastSeenPushed = pushed;
    void collabSession.setup();
  });

  // --- What Folio asks of the app -------------------------------------------

  /** As many as the classic editor's menus offer. */
  const MAX_COMPLETIONS = 8;

  /** The notes for `[[`, ranked and labelled as the classic menu does. */
  function completeNotes(query: string): CompletionItem[] {
    const needle = query.trim().toLowerCase();
    const live = Object.values(tree.notesById).filter((note) =>
      tree.isLive(note.id)
    );
    const titles: Record<string, number> = {};
    for (const note of live) {
      const key = note.title.trim().toLowerCase();
      titles[key] = (titles[key] ?? 0) + 1;
    }
    const notes = needle
      ? rankSubstringMatches(
          live,
          needle,
          (note) => note.title,
          MAX_COMPLETIONS
        )
      : live
          .sort((a, b) => (b.modified ?? '').localeCompare(a.modified ?? ''))
          .slice(0, MAX_COMPLETIONS);
    return notes.map((note) => {
      const label = note.title.trim() || tUi('fileTree.fallback.noteTitle');
      const duplicate = (titles[note.title.trim().toLowerCase()] ?? 0) > 1;
      const path = folderPathLabel(
        note.parent_collection_id,
        tree.collectionsById
      );
      return {
        label,
        detail: path || (duplicate ? tUi('metadata.folder.root') : undefined),
        icon: `note:${note.note_kind}`,
        markdown: `[${label.replace(/([[\]\\])/g, '\\$1')}](${noteHref(note.id)})`
      };
    });
  }

  /** The people for `@`: those who can see the note. */
  function completeUsers(query: string) {
    const offer = (users: MentionUser[]): CompletionItem[] =>
      rankSubstringMatches(
        users,
        query.trim().toLowerCase(),
        (user) => user.username,
        MAX_COMPLETIONS
      ).map((user) => ({
        label: user.username,
        detail: mentionAccessLabel(user) || undefined,
        icon: 'at-sign',
        markdown: `[@${user.username}](${userHref(user.username)})`
      }));
    return mentionUsers ? offer(mentionUsers) : mentionUsersLoad.then(offer);
  }

  // mindstream draws the `[[` and `@` menus and the find bar. Folio's own
  // `/` menu stays, with its own items.
  let completion = $state<{
    state: CompletionState;
    actions: CompletionActions;
  } | null>(null);
  let find = $state<{ state: FindState; actions: FindActions } | null>(null);
  let findBar = $state<{ focus: () => void } | null>(null);

  function surfaces(): Partial<FolioSurfaces> {
    return {
      commands: {
        update(state) {
          commands = state;
        }
      },
      completion: {
        kinds: ['wikilink', 'mention'],
        update(state, actions) {
          completion = state ? { state, actions } : null;
        }
      },
      find: {
        update(state, actions) {
          const opening = find === null && state !== null;
          find = state ? { state, actions } : null;
          if (opening) void tick().then(() => findBar?.focus());
        }
      }
    };
  }

  /** Looks like a classic note's link: `[[Title]]`, muted with an icon
   *  behind it when its note is not there to open. */
  function noteLinkLook(noteId: string): LinkLook {
    const target = noteLinkTarget(noteId);
    const attributes = { 'data-note-id': noteId };
    if (target === 'note')
      return { class: 'wikilink wikilink-note-link', attributes };
    return {
      class: `wikilink wikilink-note-link wikilink-target-${target}`,
      attributes,
      title: noteLinkTargetLabel(target),
      after: noteLinkTargetIconElement(noteId, target)
    };
  }

  // Folio asks for link looks on every draw and keeps none, so it must ask
  // again when a linked note comes, goes, or the signed-in user changes.
  $effect(() => {
    void tree.notesById;
    void tree.collectionsById;
    void deletedNotes.version;
    void authSession.current?.username;
    session?.redraw();
  });

  function folioHost(bridge: AssetBridge): FolioHost {
    return {
      complete(kind, query) {
        if (kind === 'wikilink')
          return wikilinksEnabled ? completeNotes(query) : [];
        if (kind === 'mention')
          return userMentionsEnabled ? completeUsers(query) : [];
        return [];
      },
      openLink(address, kind) {
        // A `[[Title]]` typed as text names its note by title only.
        const id =
          kind === 'wikilink'
            ? resolveNoteIdByTitle(address)
            : parseNoteHref(address);
        if (id) {
          if (!followMissingNoteLink(id))
            requestOpenNote(id, { preview: true });
        } else if (kind === 'link' && !parseUserHref(address))
          void openExternalUrl(address);
      },
      linkLook(link) {
        if (link.kind !== 'link') return undefined;
        const noteId = parseNoteHref(link.address);
        if (noteId) return noteLinkLook(noteId);
        const user = parseUserHref(link.address);
        if (!user) return undefined;
        return {
          class:
            user === authSession.current?.username
              ? 'user-mention user-mention-self'
              : 'user-mention'
        };
      },
      imageUrl: (src) => bridge.resolveUrl(src),
      // Pictures only, as in a classic note. Folio pastes the clipboard's
      // text in place of a file turned down.
      async storeFile(file) {
        if (isReadOnly || !isImageFile(file)) return undefined;
        try {
          return await bridge.uploadFile(normalizeImageFile(file));
        } catch (err) {
          console.error('[FolioNoteEditor] upload failed', err);
          return undefined;
        }
      },
      // Answers nothing while checking is off or the browser checks.
      check: (segments, signal, onPartial) =>
        checkSegments(segments, signal, onPartial),
      diagnosticMenu(diagnostic, event, context) {
        openDiagnosticPopover(
          { diagnostic, anchor: diagnosticAnchorFrom(event), ...context },
          suggestFor
        );
      }
    };
  }

  // --- Saving ---------------------------------------------------------------

  const saveScheduler = createSaveScheduler({
    noteId: () => noteId,
    canSave: () => !isReadOnly && session !== null,
    checkpoint: () => {
      if (session && !isReadOnly)
        checkpointBrowserDocument(noteId, session, 'markdown');
    },
    capture: captureSave,
    delayMs: () => saveDebounceMs,
    onError: (error) => {
      savingState = 'error';
      console.error('[FolioNoteEditor] save failed', error);
    }
  });
  $effect(() => saveScheduler.subscribeSuspend());

  function scheduleSave() {
    saveScheduler.schedule();
    savingState = saveScheduler.pending ? 'pending' : 'idle';
  }

  function saveInput() {
    if (isReadOnlyScope || foreign || !session) return null;
    return {
      id: noteId,
      body: session.markdown(),
      yrs_state: session.encodeUpdate(),
      ...(storedRevision.id === noteId && storedRevision.revision !== undefined
        ? { base_revision: storedRevision.revision }
        : {})
    };
  }

  function captureSave(
    opts: { updateStatus?: boolean } = {}
  ): (() => Promise<void>) | null {
    const input = saveInput();
    if (!input) return null;
    const acknowledge = captureBrowserAcknowledgement(input.id);
    const here = tree.notesById[input.id];
    readLeadingHeading(input.body);
    return async () => {
      let saved: SavedNote;
      try {
        saved = await apiSaveNote(input, acknowledge.token);
      } catch (err) {
        if (!isNewerVersionRefusal(err)) throw err;
        await createNoteIn(
          here?.parent_collection_id ?? null,
          `${here?.title ?? 'Untitled'} (conflict, ${new Date().toISOString().slice(0, 10)})`,
          'markdown',
          input.body,
          here?.tags ?? []
        );
        acknowledge();
        return;
      }
      if (noteId === saved.id && storedRevision.id === saved.id) {
        // Present only when storage merged in what the editor lacks.
        if (saved.yrs_state) applyStored(saved.yrs_state);
        storedRevision = { id: saved.id, revision: saved.revision };
      }
      acknowledge();
      markNoteSaved(input.id);
      if (opts.updateStatus ?? true)
        savingState = saveScheduler.pending ? 'pending' : 'saved';
    };
  }

  /** Take in a state read from storage. Folio reports it as not local, so
   *  it schedules no save, and the room gets what it brings. */
  function applyStored(state: number[]) {
    if (!session || state.length === 0) return;
    session.applyUpdate(new Uint8Array(state));
  }

  // --- History --------------------------------------------------------------

  let historyTimer: ReturnType<typeof setTimeout> | null = null;
  let historyDirty = false;
  let historyLocalEdit = false;
  let suppressHistory = false;

  function scheduleHistoryCapture(origin: VersionOrigin) {
    if (isReadOnly || suppressHistory) return;
    historyDirty = true;
    if (origin === 'local') historyLocalEdit = true;
    if (historyTimer) clearTimeout(historyTimer);
    const seconds = Number(getSettingValue('data.historyIdleSeconds'));
    historyTimer = setTimeout(
      () => {
        historyTimer = null;
        void captureHistory('edited');
      },
      (Number.isFinite(seconds) && seconds > 0 ? seconds : 180) * 1000
    );
  }

  async function captureHistory(action: VersionAction, markdown?: string) {
    const body = markdown ?? session?.markdown();
    if (body === undefined) return null;
    try {
      return await storeHistory(action, body);
    } catch (err) {
      console.debug('[FolioNoteEditor] history capture failed', err);
      return null;
    }
  }

  async function storeHistory(action: VersionAction, body: string) {
    const origin: VersionOrigin =
      action === 'edited' && historyDirty && !historyLocalEdit
        ? 'remote'
        : 'local';
    historyDirty = false;
    historyLocalEdit = false;
    const created = await captureNoteVersion(
      noteId,
      'markdown',
      action,
      body,
      null,
      origin
    );
    if (created) bumpNoteHistory(noteId);
    return created;
  }

  function clearPendingHistory() {
    if (historyTimer) clearTimeout(historyTimer);
    historyTimer = null;
    historyDirty = false;
    historyLocalEdit = false;
  }

  // --- Lifecycle --------------------------------------------------------------

  let editorListener: EditorListener | null = $state(null);
  let unregisterHistory: (() => void) | null = null;
  let unsubSync: (() => void) | null = null;
  let unsubApi: (() => void) | null = null;
  let unsubSession: (() => void) | null = null;
  let unsubChecks: (() => void) | null = null;

  // Headings are read once a frame, not on every keystroke.
  let outline: ReturnType<typeof registerFolioOutline> | null = null;
  let outlineFrame = 0;
  function scheduleOutline() {
    if (!outline || outlineFrame) return;
    outlineFrame = requestAnimationFrame(() => {
      outlineFrame = 0;
      outline?.update();
    });
  }

  function onChange(local: boolean) {
    scheduleOutline();
    // A finding's range describes the text it was offered for.
    closeDiagnosticPopover();
    if (local) {
      scheduleSave();
      scheduleHistoryCapture('local');
    }
  }

  onMount(async () => {
    stopHibernateHook = onHibernate(noteId, () => (hibernating = true));
    if (!host) return;
    try {
      mobile = isMobile();
      const note = await loadNote(noteId);
      if (closed || !host) return;
      storedRevision = { id: note.id, revision: note.revision };
      foreign = !note.folio || note.newer_version === true;
      readLeadingHeading(note.body);
      try {
        const me = await etebaseSession();
        const name = me?.username ?? 'You';
        awareness.setLocalStateField('user', {
          name,
          color: pickCursorColor(name)
        });
      } catch {
        // No session: no name for the peers.
      }
      if (closed) return;
      assetBridge = createAssetBridge(noteId);
      const stored = foreign
        ? new Uint8Array()
        : new Uint8Array(note.yrs_state);
      const options = {
        parent: host,
        readOnly: isReadOnly,
        host: folioHost(assetBridge),
        awareness,
        selectionToolbar: !mobile,
        surfaces: surfaces(),
        placeholder: tUi('editor.placeholder'),
        ...features,
        onChange
      };
      const parked = foreign ? null : takeParkedCore<FolioCore>(noteId, stored);
      let attached: FolioSession | null = null;
      if (parked) {
        try {
          attached = attachFolioSession(parked, stored, options);
        } catch (err) {
          console.warn('[FolioNoteEditor] parked core refused', err);
          parked.free();
        }
      }
      const active =
        attached ??
        (await createFolioSession({
          ...options,
          state: stored,
          markdown: note.body
        }));
      // Closed while Folio loaded: nothing else holds this session.
      if (closed) {
        active.destroy();
        return;
      }
      session = active;
      active.on('update', takeRoomUpdate);
      anchor = takeParkedScroll(noteId);
      if (anchor) scrollToAnchor(active.view, anchor);
      unsubChecks = subscribeDiagnosticsInvalidated(() => active.recheck());
      editorListener = {
        kind: 'markdown',
        host: regionEl ?? host,
        noteId,
        onCommand: (id) => {
          if (id === SEARCH_ACTIVE_NOTE_COMMAND) return active.run('find');
          const command = FOLIO_COMMANDS[id];
          if (!command || active.readOnly()) return false;
          try {
            active.run(command);
          } catch (err) {
            console.error('[FolioNoteEditor] command failed', id, err);
          }
          // Handled, so the key goes no further, even when nothing changed.
          return true;
        },
        canInsertMarkdown: () => !active.readOnly(),
        insertMarkdown: (markdown) => {
          if (active.readOnly()) return false;
          active.insertMarkdown(markdown);
          return true;
        }
      };
      registerEditor(editorListener);
      if (takesNewNoteCursor(noteId)) active.focus('end');
      if (!mobile) outline = registerFolioOutline(noteId, active);

      unregisterHistory = registerNoteHistory(noteId, {
        restoreSnapshot: (markdown) => {
          // Folio replaces while read-only too, as an update from a peer.
          if (closed || isReadOnly) {
            throw new Error(tUi('history.restoreReadOnly'));
          }
          suppressHistory = true;
          try {
            active.replaceMarkdown(markdown);
          } finally {
            suppressHistory = false;
          }
          clearPendingHistory();
        },
        currentSnapshot: () => active.markdown(),
        captureRestoreCheckpoint: async () => {
          const body = active.markdown();
          // Started first: it reads whether a peer made the pending edits.
          const capture = storeHistory('edited', body);
          clearPendingHistory();
          try {
            return { body, checkpointId: (await capture)?.id ?? null };
          } catch (err) {
            scheduleHistoryCapture('local');
            throw err;
          }
        },
        snapshotNow: async () => {
          clearPendingHistory();
          await captureHistory('edited');
        },
        peerCount: () => otherPeerCount(awareness)
      });

      void listen(TauriEventName.SyncCompleted, (payload) => {
        void syncCompleted(payload.notes_pulled_ids, payload.assets_pulled_ids);
      }).then((stop) => {
        if (closed) stop();
        else unsubSync = stop;
      });
      void listen(TauriEventName.ApiChanged, (ids) => {
        void syncCompleted(ids, []);
      }).then((stop) => {
        if (closed) stop();
        else unsubApi = stop;
      });

      lastSeenPushed = tree.notesById[noteId]?.pushed ?? false;
      await collabSession.setup();
      if (closed) return;
      collabReady = true;
      unsubSession = onSessionChange(() => void collabSession.setup());
      loading = false;
      void captureHistory('edited', note.body);
    } catch (err) {
      loadError = toErrorMessage(err);
      loading = false;
      console.error('[FolioNoteEditor] load failed', err);
    }
  });

  async function syncCompleted(notes: string[], assets: string[]) {
    if (notes.includes(noteId)) {
      try {
        const fresh = await loadNote(noteId);
        // Turned into another kind of note: NoteKindRenderer opens it anew.
        if (!fresh.folio || fresh.newer_version) return;
        storedRevision = { id: fresh.id, revision: fresh.revision };
        applyStored(fresh.yrs_state);
        readLeadingHeading(fresh.body);
      } catch (err) {
        console.warn('[FolioNoteEditor] sync merge failed', err);
      }
    }
    if (assets.length > 0 && assetBridge) {
      assetBridge.invalidate(assets);
      session?.redraw();
    }
  }

  $effect(() => {
    session?.setReadOnly(isReadOnly);
  });

  $effect(() => {
    session?.configure(features);
  });

  // Who `@` offers: the people who can see the note.
  $effect(() => {
    const me = authSession.current?.username ?? null;
    const note = tree.notesById[noteId];
    let cancelled = false;
    const load = resolveShareScopeUsers(
      note?.parent_collection_id ?? null,
      tree.collectionsById,
      me
    );
    mentionUsersLoad = load;
    void load.then((users) => {
      if (!cancelled) mentionUsers = users;
    });
    return () => {
      cancelled = true;
    };
  });

  $effect(() => {
    if (!regionEl || !editorListener) return;
    const listener = editorListener;
    const promote = () => registerEditor(listener);
    regionEl.addEventListener('focusin', promote);
    regionEl.addEventListener('pointerdown', promote, true);
    return () => {
      regionEl?.removeEventListener('focusin', promote);
      regionEl?.removeEventListener('pointerdown', promote, true);
    };
  });

  $effect(() => {
    setNoteStatus(noteId, {
      collabConfigured,
      collabOnline,
      savingState,
      isTrashed,
      readOnly: isReadOnlyScope
    });
  });

  // A hidden tab that unmounts keeps its core, and with it the undo
  // history, which Folio can't save (see parked-cores.ts).
  let hibernating = false;
  /** Destroyed, perhaps while the mount still awaited. */
  let closed = false;
  let stopHibernateHook: (() => void) | null = null;

  // Where a hibernated tab was scrolled to, kept as a line rather than
  // pixels (see scroll-anchor.ts). A plain tab switch keeps the view, and
  // desktop/note-scroll.ts scrolls it back.
  let pane: HTMLDivElement | null = null;
  let anchor: ScrollAnchor | null = null;
  let anchorFrame = 0;
  function keepAnchor() {
    cancelAnimationFrame(anchorFrame);
    anchorFrame = requestAnimationFrame(() => {
      if (session && pane?.isConnected)
        anchor = scrollAnchor(session.view, pane);
    });
  }

  onDestroy(() => {
    closed = true;
    cancelAnimationFrame(outlineFrame);
    outline?.unregister();
    void saveScheduler.destroy();
    if (historyTimer) clearTimeout(historyTimer);
    if (historyDirty) void captureHistory('edited');
    unregisterHistory?.();
    if (editorListener) unregisterEditor(editorListener);
    unsubSync?.();
    unsubApi?.();
    unsubSession?.();
    unsubChecks?.();
    clearNoteStatus(noteId);
    collabSession.destroy();
    stopHibernateHook?.();
    cancelAnimationFrame(anchorFrame);
    if (hibernating) parkScroll(noteId, anchor);
    if (hibernating && (session?.canUndo() || session?.canRedo())) {
      const core = session.detach();
      if (core) parkCore(noteId, core);
    } else {
      session?.destroy();
    }
    session = null;
    awareness.destroy();
    awareness.doc.destroy();
    assetBridge?.dispose();
    assetBridge = null;
  });

  /**
   * The pane claims dropped images (see $lib/file-drop), but Folio hears
   * only a drop on its own text. One beside or below it is handed on.
   */
  function forwardFileDrop(event: DragEvent) {
    const content = session?.view.contentDOM;
    if (!content || !isFileDrag(event) || isReplayedFileDrop(event)) return;
    if (event.target instanceof Node && content.contains(event.target)) return;
    const images = filesClaimedByZone(
      droppedFiles(event),
      fileDropZoneFor(event.currentTarget)
    );
    if (images.length === 0) return;
    event.preventDefault();
    event.stopPropagation();
    const box = content.getBoundingClientRect();
    replayFileDrop(content, images, {
      clientX: Math.min(Math.max(event.clientX, box.left + 1), box.right - 1),
      clientY: Math.min(Math.max(event.clientY, box.top + 1), box.bottom - 1)
    });
  }

  /** Folio draws a copy of the icon, so its click is heard here. */
  function followTargetIcon(event: MouseEvent) {
    const icon =
      event.target instanceof Element
        ? event.target.closest<HTMLElement>('.note-link-target-icon')
        : null;
    const noteId = icon?.dataset.noteId;
    if (noteId && followMissingNoteLink(noteId)) event.preventDefault();
  }

  /** A click below the text puts the caret at its end. */
  function focusEndOnEmptyClick(event: MouseEvent) {
    const content = session?.view.contentDOM;
    if (
      !session ||
      !content ||
      !isEditorEndClick(content, event.target as Node | null, event.clientY)
    )
      return;
    event.preventDefault();
    session.focus('end');
  }
</script>

<div class="note-editor flex h-full w-full flex-col" data-note-editor={noteId}>
  {#if showDesktopToolbar}
    <div
      class="desktop-editor-header flex min-h-9 items-center gap-1 border-b border-border bg-background px-2"
    >
      <div class="min-w-0 flex-1">
        <EditorToolbar
          folio={commands}
          menuPlacement="bottom"
          dense
          class="bg-background"
        />
      </div>
    </div>
  {/if}
  {#if isTrashed}
    <TrashBanner {noteId} />
  {:else if isReadOnlyScope}
    <ViewOnlyBanner />
  {/if}
  {#if find}
    {@const { state: found, actions } = find}
    {@const replace = !found.readOnly}
    <FindBar
      bind:this={findBar}
      query={found.query}
      matchCount={found.matches}
      activeIndex={found.current ?? -1}
      busy={false}
      placeholder={tUi('find.placeholder')}
      onInput={(value) => actions.search(value)}
      onNext={() => actions.step(true)}
      onPrevious={() => actions.step(false)}
      onClose={() => {
        actions.close();
        session?.view.focus();
      }}
      matchCase={found.options.caseSensitive}
      wholeWord={found.options.wholeWord}
      useRegex={found.options.regex}
      onToggleMatchCase={() =>
        actions.setOptions({ caseSensitive: !found.options.caseSensitive })}
      onToggleWholeWord={() =>
        actions.setOptions({ wholeWord: !found.options.wholeWord })}
      onToggleRegex={() => actions.setOptions({ regex: !found.options.regex })}
      replaceValue={replace ? found.replacement : undefined}
      onReplaceInput={replace
        ? (value) => actions.setReplacement(value)
        : undefined}
      onReplace={replace ? () => actions.replace() : undefined}
      onReplaceAll={replace ? () => actions.replaceAll() : undefined}
      preserveCase={found.options.preserveCase}
      onTogglePreserveCase={replace
        ? () =>
            actions.setOptions({ preserveCase: !found.options.preserveCase })
        : undefined}
    />
  {/if}
  <div
    bind:this={regionEl}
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
    <div
      bind:this={pane}
      class="themed-scrollbar h-full w-full scroll-pb-[var(--mobile-toolbar-height)] overflow-y-auto"
      role="presentation"
      onscroll={keepAnchor}
      data-note-scroll="line"
      data-note-scroll-ready={loading ? undefined : ''}
      data-file-drop-accept={isReadOnly ? undefined : IMAGE_ACCEPT}
      onmousedown={focusEndOnEmptyClick}
      ondropcapture={forwardFileDrop}
      onclick={followTargetIcon}
    >
      {#if showInlineTitle}
        <div class="mx-auto max-w-3xl" class:mobile-inline-title={mobile}>
          <NoteInlineTitle
            {noteId}
            readonly={isReadOnly}
            compact={mobile}
            onEnter={() => session?.run('open_start')}
          />
        </div>
      {/if}
      <div
        bind:this={host}
        class="folio-note mx-auto min-h-full max-w-3xl"
        class:mobile-editor={mobile}
        class:wikilink-open-on-click={wikilinkOpenOnClick}
      ></div>
    </div>
  </div>
</div>

{#if showToolbar && mobile}
  <MobileEditorToolbar folio={commands} />
{/if}

{#if completion}
  <FolioCompletionMenu
    menu={completion.state}
    actions={completion.actions}
    people={mentionUsers?.length ?? null}
  />
{/if}
