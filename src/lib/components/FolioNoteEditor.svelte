<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import * as Y from 'yjs';
  import { Awareness } from 'y-protocols/awareness';
  import {
    openFind,
    type CompletionItem,
    type FolioHost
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
    type FolioSession
  } from '$lib/editor/folio/session';
  import {
    noteHref,
    parseNoteHref,
    parseUserHref,
    userHref
  } from '$lib/editor/plugins';
  import { createSaveScheduler } from '$lib/editor/save-scheduler';
  import {
    APP_REDO_COMMAND,
    APP_UNDO_COMMAND,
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
  import NoteInlineTitle from './note-editor/NoteInlineTitle.svelte';
  import TrashBanner from './note-editor/TrashBanner.svelte';
  import ViewOnlyBanner from './note-editor/ViewOnlyBanner.svelte';

  interface Props {
    noteId: string;
  }
  let { noteId }: Props = $props();

  /** The hotkey bus's Markdown commands that Folio runs as its own. */
  const COMMANDS: Record<string, string> = {
    [APP_UNDO_COMMAND]: 'undo',
    [APP_REDO_COMMAND]: 'redo',
    'editor.markdown.undo': 'undo',
    'editor.markdown.redo': 'redo',
    'editor.markdown.bold': 'strong',
    'editor.markdown.italic': 'em',
    'editor.markdown.strikethrough': 'strike',
    'editor.markdown.inlineCode': 'code',
    'editor.markdown.link': 'link',
    'editor.markdown.exitBlock': 'exit',
    'editor.markdown.insertAbove': 'open_above',
    'editor.markdown.moveBlockUp': 'move_up',
    'editor.markdown.moveBlockDown': 'move_down',
    'editor.markdown.paragraph': 'paragraph',
    'editor.markdown.h1': 'heading_1',
    'editor.markdown.h2': 'heading_2',
    'editor.markdown.h3': 'heading_3',
    'editor.markdown.h4': 'heading_4',
    'editor.markdown.h5': 'heading_5',
    'editor.markdown.h6': 'heading_6',
    'editor.markdown.bulletList': 'bullet_list',
    'editor.markdown.orderedList': 'numbered_list',
    'editor.markdown.taskList': 'task_list',
    'editor.markdown.codeBlock': 'code_block',
    'editor.markdown.math': 'math_block',
    'editor.markdown.mermaidDiagram': 'diagram',
    'editor.markdown.table': 'table'
  };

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
  /** Folio stops drawing what these turn off; the note's text stays. */
  const features = $derived({
    math: (getSettingValue('editor.math') as boolean | undefined) ?? true,
    mermaid: (getSettingValue('editor.mermaid') as boolean | undefined) ?? true,
    autoPair:
      (getSettingValue('editor.autoPair') as boolean | undefined) ?? true,
    callouts: markdownExtensionEnabled('callouts')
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
  let mentionUsers: string[] = [];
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

  function completeNotes(query: string): CompletionItem[] {
    const needle = query.trim().toLocaleLowerCase();
    return Object.values(tree.notesById)
      .filter(
        (note) =>
          note.id !== noteId &&
          tree.isLive(note.id) &&
          note.title.toLocaleLowerCase().includes(needle)
      )
      .slice(0, 20)
      .map((note) => {
        const label = note.title.trim() || tUi('fileTree.fallback.noteTitle');
        return {
          label,
          icon: 'file-text',
          markdown: `[${label.replace(/([[\]\\])/g, '\\$1')}](${noteHref(note.id)})`
        };
      });
  }

  function completeUsers(query: string): CompletionItem[] {
    const needle = query.toLocaleLowerCase();
    return mentionUsers
      .filter((name) => name.toLocaleLowerCase().includes(needle))
      .map((name) => ({
        label: name,
        icon: 'at-sign',
        markdown: `[@${name}](${userHref(name)})`
      }));
  }

  function folioHost(bridge: AssetBridge): FolioHost {
    return {
      complete(kind, query) {
        if (kind === 'wikilink')
          return wikilinksEnabled ? completeNotes(query) : [];
        if (kind === 'mention')
          return userMentionsEnabled ? completeUsers(query) : [];
        return [];
      },
      openLink(href) {
        const id = parseNoteHref(href);
        if (id) requestOpenNote(id, { preview: true });
        else if (!parseUserHref(href)) void openExternalUrl(href);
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

  function onChange(local: boolean) {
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
        placeholder: tUi('editor.placeholder'),
        ...features,
        onChange
      });
      const active = session;
      editorListener = {
        kind: 'markdown',
        host: regionEl ?? host,
        noteId,
        onCommand: (id) => {
          if (id === SEARCH_ACTIVE_NOTE_COMMAND) return openFind(active.view);
          const command = COMMANDS[id];
          if (!command || active.readOnly()) return false;
          try {
            active.run(command);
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
      if (!cancelled) mentionUsers = users.map((user) => user.username);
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
    void saveScheduler.destroy();
    if (historyTimer) clearTimeout(historyTimer);
    if (historyDirty) void captureHistory('edited');
    unregisterHistory?.();
    if (editorListener) unregisterEditor(editorListener);
    unsubSync?.();
    unsubSession?.();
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

  /** A click below the text puts the caret at its end. */
  function focusEndOnEmptyClick(event: MouseEvent) {
    if (!session || event.target !== event.currentTarget) return;
    event.preventDefault();
    session.focus('end');
  }
</script>

<div class="note-editor flex h-full w-full flex-col" data-note-editor={noteId}>
  {#if isTrashed}
    <TrashBanner {noteId} />
  {:else if isReadOnlyScope}
    <ViewOnlyBanner />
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
      onmousedown={focusEndOnEmptyClick}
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
      ></div>
    </div>
  </div>
</div>
