<script lang="ts">
  import { onDestroy, onMount, tick } from 'svelte';
  import * as Y from 'yjs';
  import { Awareness } from 'y-protocols/awareness';
  import {
    defaultSurfaces,
    redraw,
    type CommandsActions,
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
    type Note,
    type VersionAction,
    type VersionOrigin
  } from '$lib/api';
  import { listen, TauriEventName } from '$lib/api/events';
  import { toErrorMessage } from '$lib/api/errors';
  import { openExternalUrl } from '$lib/api/external-url';
  import { createAssetBridge, type AssetBridge } from '$lib/assets/bridge';
  import {
    captureBrowserAcknowledgement,
    checkpointBrowserNote
  } from '$lib/browser/recovery';
  import { base64ToBytes, bytesToBase64 } from '$lib/editor/base64';
  import { createCollabSession } from '$lib/editor/collab-session';
  import { pickCursorColor } from '$lib/editor/cursor-color';
  import { otherPeerCount } from '$lib/editor/awareness-presence';
  import {
    createFolioSession,
    FOLIO_COMMANDS,
    type FolioSession
  } from '$lib/editor/folio/session';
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
  import { createSaveScheduler } from '$lib/editor/save-scheduler';
  import {
    IMAGE_ACCEPT,
    droppedFiles,
    fileDropZoneFor,
    filesClaimedByZone,
    isFileDrag,
    isReplayedFileDrop,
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
  import { CollabProvider, type CollabDoc } from '$lib/sync/collab-provider';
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
  let loadError = $state<string | null>(null);
  let mobile = $state(false);
  let savingState = $state<'idle' | 'pending' | 'saving' | 'saved' | 'error'>(
    'idle'
  );
  let collabOnline = $state(false);
  let collabConfigured = $state(false);
  let leadingHeading = $state('');
  let mentionUsers: MentionUser[] = [];
  /** The revision of the note as last loaded or saved here. */
  let storedRevision: { id: string; revision?: number } = { id: '' };
  /** Set while the editor takes in a state read from storage, which needs no
   *  save. */
  let applyingStored = false;

  const isTrashed = $derived(tree.ready && !tree.isLive(noteId));
  const isReadOnlyScope = $derived.by(() => {
    const n = tree.ready ? tree.notesById[noteId] : undefined;
    return n
      ? collectionScopeIsReadOnly(n.parent_collection_id, tree.collectionsById)
      : false;
  });
  const isReadOnly = $derived(isTrashed || isReadOnlyScope);
  /** The toolbar's buttons, as Folio's `commands` surface hands them out. */
  let commands = $state<CommandsState | null>(null);
  let commandActions: CommandsActions | null = null;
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

  /** Folio keeps the note, so the room's provider reads and writes it here.
   *  Awareness needs a Y.Doc of its own for its client id. */
  const awarenessDoc = new Y.Doc();
  const awareness = new Awareness(awarenessDoc);
  let updateHandlers: ((update: Uint8Array, origin: unknown) => void)[] = [];
  let sentVector: Uint8Array | null = null;
  let provider: CollabProvider | null = null;

  /** Hands the room what changed here since the last time. */
  function emitLocalUpdate() {
    if (!session || updateHandlers.length === 0) return;
    const update = session.encodeUpdate(sentVector ?? undefined);
    sentVector = session.stateVector();
    for (const handler of updateHandlers) handler(update, null);
  }

  const collabDoc: CollabDoc = {
    on: (_, handler) => {
      updateHandlers = [...updateHandlers, handler];
      sentVector ??= session?.stateVector() ?? null;
    },
    off: (_, handler) => {
      updateHandlers = updateHandlers.filter((h) => h !== handler);
    },
    stateVector: () => session!.stateVector(),
    encodeUpdate: (vector) => session!.encodeUpdate(vector),
    applyUpdate(update, origin) {
      session?.applyUpdate(update);
      if (origin === provider) {
        sentVector = session?.stateVector() ?? sentVector;
        scheduleSave();
        scheduleHistoryCapture('remote');
      }
    }
  };

  function showPeers() {
    const peers = [];
    for (const [id, state] of awareness.getStates()) {
      if (id === awareness.clientID || !state.user) continue;
      peers.push({
        id,
        name: String(state.user.name ?? ''),
        color: String(state.user.color ?? '#888'),
        selection:
          typeof state.folio === 'string'
            ? base64ToBytes(state.folio)
            : undefined
      });
    }
    session?.setPeers(peers);
  }
  awareness.on('change', showPeers);

  const collabSession = createCollabSession({
    getContext: () => {
      const url = getRoomSocketUrl(
        (getSettingValue('account.serverUrl') as string | undefined) ?? ''
      );
      if (!url || !session) return null;
      return { noteId, url, value: collabDoc };
    },
    create: (doc, connection) =>
      new CollabProvider({ ...connection, doc, awareness }),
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
  function completeUsers(query: string): CompletionItem[] {
    return rankSubstringMatches(
      mentionUsers,
      query.trim().toLowerCase(),
      (user) => user.username,
      MAX_COMPLETIONS
    ).map((user) => ({
      label: user.username,
      detail: mentionAccessLabel(user) || undefined,
      icon: 'at-sign',
      markdown: `[@${user.username}](${userHref(user.username)})`
    }));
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
    const plain = defaultSurfaces().completion;
    return {
      commands: {
        update(state, actions) {
          commands = state;
          commandActions = actions;
        }
      },
      completion: {
        update(state, actions, view) {
          const slash = state?.kind === 'slash';
          plain.update(slash ? state : null, actions, view);
          completion = state && !slash ? { state, actions } : null;
        },
        destroy: () => plain.destroy?.()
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
    session?.view.dispatch({ effects: redraw.of(null) });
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
      imageUrl(src) {
        const url = bridge.resolveUrl(src);
        if (typeof url === 'string') return url;
        // Browser builds load the picture first; Folio draws it once it is in.
        void url.then(() => session?.redraw());
        return undefined;
      },
      async storeFile(file) {
        if (isReadOnly) return undefined;
        try {
          return await bridge.uploadFile(file);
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
      },
      presence(selection) {
        awareness.setLocalStateField(
          'folio',
          selection ? bytesToBase64(selection) : null
        );
      }
    };
  }

  // --- Saving ---------------------------------------------------------------

  const saveScheduler = createSaveScheduler({
    canSave: () => !isReadOnly && session !== null,
    checkpoint: () => checkpointBrowserNote(saveInput),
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
    if (isReadOnly || !session) return null;
    return {
      id: noteId,
      body: session.markdown(),
      yrs_state: Array.from(session.encodeUpdate()),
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
      let saved: Note;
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
        const sent = input.yrs_state;
        if (
          saved.yrs_state.length !== sent.length ||
          saved.yrs_state.some((byte, i) => byte !== sent[i])
        )
          applyStored(saved.yrs_state);
        storedRevision = { id: saved.id, revision: saved.revision };
      }
      acknowledge();
      markNoteSaved(input.id);
      if (opts.updateStatus ?? true) savingState = 'saved';
    };
  }

  /** Take in a state read from storage: no save, and nothing for the room,
   *  which hears of it from the device that made it. */
  function applyStored(state: number[]) {
    if (!session || state.length === 0) return;
    applyingStored = true;
    try {
      session.applyUpdate(new Uint8Array(state));
    } finally {
      applyingStored = false;
    }
    if (updateHandlers.length > 0) emitLocalUpdate();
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
    const origin: VersionOrigin =
      action === 'edited' && historyDirty && !historyLocalEdit
        ? 'remote'
        : 'local';
    historyDirty = false;
    historyLocalEdit = false;
    try {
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
    } catch (err) {
      console.debug('[FolioNoteEditor] history capture failed', err);
      return null;
    }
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
    if (applyingStored) return;
    if (local) {
      emitLocalUpdate();
      scheduleSave();
      scheduleHistoryCapture('local');
    }
  }

  onMount(async () => {
    if (!host) return;
    try {
      mobile = isMobile();
      const note = await loadNote(noteId);
      if (!host) return;
      storedRevision = { id: note.id, revision: note.revision };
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
      assetBridge = createAssetBridge(noteId);
      session = await createFolioSession({
        parent: host,
        state: new Uint8Array(note.yrs_state),
        markdown: note.body,
        readOnly: isReadOnly,
        host: folioHost(assetBridge),
        selectionToolbar: !mobile,
        surfaces: surfaces(),
        placeholder: tUi('editor.placeholder'),
        ...features,
        onChange
      });
      const active = session;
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
            // A picture asks for a file, which only the toolbar's action does.
            if (command === 'image') commandActions?.run('image');
            else active.run(command);
          } catch (err) {
            console.error('[FolioNoteEditor] command failed', id, err);
          }
          // Handled, so the key goes no further, even when nothing changed.
          return true;
        },
        insertMarkdown: (markdown) => {
          if (active.readOnly()) return false;
          active.insertMarkdown(markdown);
          return true;
        }
      };
      registerEditor(editorListener);
      if (!mobile) outline = registerFolioOutline(noteId, session);

      unregisterHistory = registerNoteHistory(noteId, {
        restoreSnapshot: (markdown) => {
          // Folio replaces while read-only too, as an update from a peer.
          if (isReadOnly) return;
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
          const checkpoint = await captureHistory('edited', body);
          clearPendingHistory();
          return { body, checkpointId: checkpoint?.id ?? null };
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
        unsubSync = stop;
      });

      lastSeenPushed = tree.notesById[noteId]?.pushed ?? false;
      await collabSession.setup();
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
    void resolveShareScopeUsers(
      note?.parent_collection_id ?? null,
      tree.collectionsById,
      me
    ).then((users) => {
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

  onDestroy(() => {
    cancelAnimationFrame(outlineFrame);
    outline?.unregister();
    void saveScheduler.destroy();
    if (historyTimer) clearTimeout(historyTimer);
    if (historyDirty) void captureHistory('edited');
    unregisterHistory?.();
    if (editorListener) unregisterEditor(editorListener);
    unsubSync?.();
    unsubSession?.();
    unsubChecks?.();
    clearNoteStatus(noteId);
    collabSession.destroy();
    awareness.off('change', showPeers);
    awareness.destroy();
    awarenessDoc.destroy();
    session?.destroy();
    session = null;
    assetBridge?.dispose();
    assetBridge = null;
  });

  /**
   * The pane claims dropped images (see $lib/file-drop), but Folio takes a
   * dropped file only when it lands on the text and is typed `image/*`,
   * which native drags can leave blank. So every drop is handed to the text
   * again, typed and moved onto it.
   */
  function forwardFileDrop(event: DragEvent) {
    const content = session?.view.contentDOM;
    if (!content || !isFileDrag(event) || isReplayedFileDrop(event)) return;
    const images = filesClaimedByZone(
      droppedFiles(event),
      fileDropZoneFor(event.currentTarget)
    ).map(normalizeImageFile);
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
    {#if loading}
      <p
        class="absolute left-0 top-0 z-10 px-6 py-4 text-sm text-muted-foreground"
      >
        {tUi('editor.markdown.loading')}
      </p>
    {:else if loadError}
      <p class="absolute left-0 top-0 z-10 px-6 py-4 text-sm text-destructive">
        {tUiFormat('editor.markdown.loadFailed', { error: loadError })}
      </p>
    {/if}
    <div
      class="themed-scrollbar h-full w-full overflow-y-auto"
      role="presentation"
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
            onEnter={() => session?.focus('start')}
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
  <FolioCompletionMenu menu={completion.state} actions={completion.actions} />
{/if}
