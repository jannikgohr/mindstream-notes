<script lang="ts">
  import {
    ChevronLeft,
    FilePlus2,
    Pencil,
    RefreshCw,
    RotateCcw,
    Undo2,
    X
  } from '@lucide/svelte';
  import {
    captureNoteVersion,
    listNoteVersions,
    loadNote,
    loadNoteVersion,
    type NoteKind,
    type VersionSummary
  } from '$lib/api';
  import { toErrorMessage } from '$lib/api/errors';
  import LoadFailed from '$lib/components/LoadFailed.svelte';
  import MarkdownDiff from '$lib/components/MarkdownDiff.svelte';
  import NoteHistoryModal from '$lib/components/NoteHistoryModal.svelte';
  import { confirm } from '$lib/components/confirm-dialog.svelte';
  import { pushToast } from '$lib/components/toast.svelte';
  import { formatNoteDateTime } from '$lib/date-time';
  import { isMobile } from '$lib/platform';
  import { SectionHeader } from '$lib/components/ui/section-header';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import {
    clearRestoreUndo,
    getNoteHistory,
    noteHistoryEpoch,
    noteRestoreUndo,
    registeredNotes,
    setRestoreUndo,
    type NoteHistoryApi,
    type RestoreUndo
  } from '$lib/stores/note-history-bridge.svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import { listen, TauriEventName } from '$lib/api/events';

  interface Props {
    noteId: string;
    noteKind: NoteKind;
    folio?: boolean;
  }
  let { noteId, noteKind, folio = false }: Props = $props();

  let versions = $state<VersionSummary[]>([]);
  // The note `versions` belongs to.
  let listedNoteId: string | null = null;
  let loading = $state(false);
  let loadFailure = $state<string | null>(null);
  let restoring = $state(false);
  // Drives the refresh-button spin. Kept on for at least one full rotation
  // (Tailwind animate-spin is a 1s period) even when data returns sooner.
  let spinning = $state(false);
  const MIN_SPIN_MS = 1000;
  let refreshSeq = 0;
  // Collapse long histories to the most recent few; reveal the rest on demand.
  // The full list is already loaded (one listNoteVersions call), so this is
  // purely presentational.
  const COLLAPSED_COUNT = 5;
  let showAllVersions = $state(false);
  const visibleVersions = $derived(
    showAllVersions ? versions : versions.slice(0, COLLAPSED_COUNT)
  );
  /** An older version next to the note as it was when it was compared. */
  interface Comparison {
    summary: VersionSummary;
    body: string;
    current: string;
    /** The note changed meanwhile, and `current` was taken anew. */
    renewed?: boolean;
  }
  // Mobile inspects a version in an inline detail view; desktop opens a modal
  // (markdown only).
  let detail = $state<Comparison | null>(null);
  let modal = $state<Comparison | null>(null);

  // A live editor must be open to apply a restore (it flows through the Yjs
  // doc as collaborative ops). Reactive so the button enables/disables as the
  // editor mounts/unmounts.
  const canRestore = $derived(registeredNotes.has(noteId));

  async function refresh() {
    const seq = ++refreshSeq;
    const id = noteId;
    loading = true;
    try {
      const next = await listNoteVersions(id);
      if (seq !== refreshSeq) return;
      versions = next;
      listedNoteId = id;
      loadFailure = null;
    } catch (err) {
      console.warn('[history] list failed', err);
      if (seq !== refreshSeq) return;
      if (listedNoteId !== id) versions = [];
      loadFailure = toErrorMessage(err);
    } finally {
      if (seq === refreshSeq) loading = false;
    }
  }

  /**
   * Refresh button: snapshot the live editor (the user likely wants the current
   * state captured too), then re-list. Spins for at least one full rotation.
   */
  function refreshClicked() {
    if (spinning) return;
    spinning = true;
    const start = Date.now();
    void (async () => {
      try {
        await getNoteHistory(noteId)?.snapshotNow();
        await refresh();
      } finally {
        const remaining = MIN_SPIN_MS - (Date.now() - start);
        if (remaining > 0) {
          await new Promise((resolve) => setTimeout(resolve, remaining));
        }
        spinning = false;
      }
    })();
  }

  // Reset the inspection views when the active note actually changes — but not
  // on a mere reactive re-run. A background loadTree (autosave/sync) replaces
  // tree.notesById wholesale, which re-fires this effect even though noteId is
  // unchanged; without the guard that would wipe an open compare modal / detail
  // view mid-inspection (the very thing the "not on a capture" note intends to
  // avoid). Mirrors the lastUndoNoteId guard below.
  let lastResetNoteId: string | null = null;
  $effect(() => {
    const id = noteId;
    if (lastResetNoteId === id) return;
    lastResetNoteId = id;
    detail = null;
    modal = null;
    showAllVersions = false;
    loadFailure = null;
  });

  // (Re)load the list when the note changes or a version is captured for it.
  // The epoch dependency is what makes baseline-on-open and idle/close captures
  // appear in an already-open panel without a reopen.
  $effect(() => {
    void noteId;
    void noteKind;
    void noteHistoryEpoch(noteId);
    void refresh();
  });

  // A pull records what it changed as a version of its own, and the local
  // API what it writes over.
  $effect(() => {
    const changed = (ids: string[]) => {
      if (ids.includes(noteId)) void refresh();
    };
    const listening = [
      listen(TauriEventName.SyncCompleted, (sync) =>
        changed(sync.notes_pulled_ids)
      ),
      listen(TauriEventName.ApiChanged, changed)
    ];
    return () => {
      for (const one of listening) void one.then((stop) => stop());
    };
  });

  async function currentSnapshot(): Promise<string> {
    const bridge = getNoteHistory(noteId);
    if (bridge) return await bridge.currentSnapshot();
    // Note isn't open in an editor here — fall back to the saved body/state.
    const note = await loadNote(noteId);
    return noteKind === 'markdown' ? (note.body ?? '') : '';
  }

  let openSeq = 0;
  async function open(summary: VersionSummary) {
    const id = noteId;
    // The rows of the note before stay until the list of this one is there.
    if (listedNoteId !== id) return;
    const seq = ++openSeq;
    try {
      const { body } = await loadNoteVersion(summary.id);
      const current = noteKind === 'markdown' ? await currentSnapshot() : '';
      // The panel shows another note by now, which this must not restore into,
      // or another version was clicked after this one.
      if (noteId !== id || seq !== openSeq) return;
      // Desktop markdown: rich modal (current / diff / old tabs). Mobile and
      // non-markdown kinds: inline detail.
      if (noteKind === 'markdown' && !isMobile()) {
        modal = { summary, body, current };
      } else {
        detail = { summary, body, current };
      }
    } catch (err) {
      console.warn('[history] open version failed', err);
      if (noteId === id && seq === openSeq)
        toastFailure('history.openFailed', err);
    }
  }

  function toastFailure(
    key: 'history.openFailed' | 'history.restoreFailed' | 'history.undoFailed',
    err: unknown
  ) {
    pushToast(tUiFormat(key, { error: toErrorMessage(err) }), {
      variant: 'error'
    });
  }

  /** The note a restore works on. The panel can show another one meanwhile. */
  interface EditedNote {
    id: string;
    kind: NoteKind;
    bridge: NoteHistoryApi;
  }
  /** A closed editor has no document, and its snapshot is empty. */
  const stillOpen = ({ id, bridge }: EditedNote) =>
    getNoteHistory(id) === bridge;
  function editedNote(): EditedNote | null {
    const bridge = getNoteHistory(noteId);
    return bridge ? { id: noteId, kind: noteKind, bridge } : null;
  }

  /**
   * Keep the note as it is now as a version, before a restore or its Undo
   * replaces it. `null` when that failed: the note must stay as it is then,
   * and the user has been told.
   */
  async function captureCheckpoint({
    id,
    kind,
    bridge
  }: EditedNote): Promise<RestoreUndo | null> {
    try {
      // The editor's snapshot is symmetrical with restoreSnapshot for every
      // kind (markdown text, or the base64 Yjs envelope), so it doubles as the
      // checkpoint body and the Undo payload. Markdown owns extra auto-history
      // bookkeeping and captures this checkpoint itself; other editors keep the
      // generic fallback.
      if (bridge.captureRestoreCheckpoint)
        return await bridge.captureRestoreCheckpoint();
      const body = await bridge.currentSnapshot();
      const version = await captureNoteVersion(id, kind, 'edited', body);
      return { body, checkpointId: version?.id ?? null };
    } catch (err) {
      console.error('[history] checkpoint failed', err);
      pushToast(tUi('history.checkpointFailed'), { variant: 'error' });
      return null;
    }
  }

  /**
   * Put `body` in place of the note and return what it held until then, which
   * the history has. `null` when the note stays as it is: that could not be
   * kept, see `captureCheckpoint`, or `shown` had to be renewed. `kept` is
   * false when the history lacks what came in at the last moment: only an
   * Undo offer can bring that back then.
   */
  async function replaceNote(
    note: EditedNote,
    body: string,
    shown?: Comparison
  ) {
    const { id, kind, bridge } = note;
    const checkpoint = await captureCheckpoint(note);
    if (!checkpoint) return null;
    // A sync or a peer can add to the note while the checkpoint is stored.
    const last = await bridge.currentSnapshot();
    if (!stillOpen(note)) return null;
    if (shown && renewComparison(shown, note, last)) return null;
    await bridge.restoreSnapshot(body);
    if (last === checkpoint.body) return { ...checkpoint, kept: true };
    try {
      const version = await captureNoteVersion(id, kind, 'edited', last);
      return { body: last, checkpointId: version?.id ?? null, kept: true };
    } catch (err) {
      console.error('[history] late checkpoint failed', err);
      pushToast(tUi('history.lateCheckpointFailed'), { variant: 'error' });
      return { body: last, checkpointId: null, kept: false };
    }
  }

  /**
   * Record what a restore made of the note. The editor can write the restored
   * text out differently, with one more empty line for example, and a version
   * of the other form would make the next checkpoint look like an edit. The
   * restore is done by now, so a failure here does not undo or fail it.
   */
  async function captureReverted(note: EditedNote, ref: string | null) {
    if (!stillOpen(note)) return;
    const { id, kind, bridge } = note;
    try {
      const body = await bridge.currentSnapshot();
      await captureNoteVersion(id, kind, 'reverted', body, ref);
    } catch (err) {
      console.error('[history] recording the restore failed', err);
    }
  }

  /**
   * Show the comparison anew if the note, now `current`, changed since it was
   * made, instead of restoring over text it never showed. While others type,
   * that happens once: the prompt about them comes next, and waiting for a
   * pause in their typing would keep the restore out of reach.
   */
  function renewComparison(
    shown: Comparison,
    { kind, bridge }: EditedNote,
    current: string
  ): boolean {
    // The other kinds show no comparison.
    if (kind !== 'markdown') return false;
    if (shown.renewed && (bridge.peerCount?.() ?? 0) > 0) return false;
    if (current === shown.current) return false;
    shown.current = current;
    shown.renewed = true;
    return true;
  }

  /**
   * Apply a restore, identically for every note kind. The body is the version
   * as it was shown: a sync may have added to it since.
   *   1. capture the live pre-restore state as a version (so it's never lost),
   *   2. replace the live doc with the target version via the editor bridge,
   *   3. offer a one-click Undo back to the pre-restore state,
   *   4. record a 'reverted' version pointing at the target.
   * Returns whether it ran.
   */
  async function applyRestore(shown: Comparison): Promise<boolean> {
    const { summary: target, body } = shown;
    const note = editedNote();
    if (!note || restoring) return false;
    const { id, bridge } = note;
    try {
      if (renewComparison(shown, note, await bridge.currentSnapshot()))
        return false;
      // A restore propagates live to everyone in the room. If others are
      // editing right now, make overwriting their view a deliberate,
      // acknowledged choice.
      if ((bridge.peerCount?.() ?? 0) > 0) {
        const ok = await confirm({
          title: tUi('history.collabRestoreTitle'),
          message: tUi('history.collabRestoreBody'),
          confirmLabel: tUi('history.restoreConfirmAction'),
          cancelLabel: tUi('history.restoreConfirmCancel'),
          destructive: true
        });
        if (!ok || !stillOpen(note)) return false;
      }
      restoring = true;
      const replaced = await replaceNote(note, body, shown);
      if (!replaced) return false;
      setRestoreUndo(id, replaced);
      await captureReverted(note, target.id);
      await refresh();
      return true;
    } catch (err) {
      console.error('[history] restore failed', err);
      toastFailure('history.restoreFailed', err);
      return false;
    } finally {
      restoring = false;
    }
  }

  // "Undo the restore" affordance. Kept in the per-note bridge store (not local
  // state) so it survives the panel remounting — a tree/sync refresh rebuilds
  // notesById a few seconds after a restore's save, which would otherwise wipe
  // a component-local banner mid-view. No timer: it persists until the user
  // undoes it, closes it, starts another restore, or the app reloads.
  const pendingUndo = $derived(noteRestoreUndo(noteId));

  async function undoRestore() {
    const target = pendingUndo;
    const note = editedNote();
    if (!target || !note || restoring) return;
    restoring = true;
    try {
      // The note may hold changes made or synced since the restore, so this
      // keeps a version too.
      const replaced = await replaceNote(note, target.body);
      if (!replaced) return;
      if (replaced.kept) clearRestoreUndo(note.id);
      else setRestoreUndo(note.id, replaced);
      await captureReverted(note, target.checkpointId);
      await refresh();
    } catch (err) {
      console.error('[history] undo restore failed', err);
      toastFailure('history.undoFailed', err);
    } finally {
      restoring = false;
    }
  }

  // Free the previous note's pending-undo body when the user actually switches
  // notes. A spurious remount (tree/sync refresh) is a fresh component instance
  // where lastUndoNoteId starts null, so it never clears — the affordance still
  // survives that. This bounds restoreUndos to roughly the note in view, since
  // a held body can be a multi-MB base64 envelope.
  let lastUndoNoteId: string | null = null;
  $effect(() => {
    const id = noteId;
    if (lastUndoNoteId !== null && lastUndoNoteId !== id) {
      clearRestoreUndo(lastUndoNoteId);
    }
    lastUndoNoteId = id;
  });

  // Inline (mobile) restore — confirm first, since there are no modal buttons.
  async function restore() {
    const target = detail;
    if (!target) return;
    const ok = await confirm({
      title: tUi('history.restoreConfirmTitle'),
      message: tUi('history.restoreConfirmBody'),
      confirmLabel: tUi('history.restoreConfirmAction'),
      cancelLabel: tUi('history.restoreConfirmCancel')
    });
    // Another note may be open by now, and the version is not one of its own.
    if (!ok || detail !== target) return;
    if (await applyRestore(target)) detail = null;
  }

  // Modal (desktop) restore — the modal's Restore button is the confirmation.
  async function modalRestore() {
    const target = modal;
    if (!target) return;
    if (await applyRestore(target)) modal = null;
  }

  function actionIcon(action: string) {
    if (action === 'created') return FilePlus2;
    if (action === 'reverted') return Undo2;
    return Pencil;
  }

  function actionLabel(v: VersionSummary): string {
    if (v.action === 'created') return tUi('history.action.created');
    if (v.action === 'reverted') {
      return v.ref_created
        ? tUi('history.action.reverted').replace(
            '{date}',
            formatNoteDateTime(v.ref_created)
          )
        : tUi('history.action.revertedGeneric');
    }
    return tUi('history.action.edited');
  }

  function originLabel(v: VersionSummary): string {
    return tUi(
      v.origin === 'remote' ? 'history.origin.remote' : 'history.origin.local'
    );
  }

  // Tiered magnitude: real words → visible non-whitespace "tokens" (formatting,
  // punctuation, …) → a label for word-neutral, whitespace-only edits. A fresh
  // empty note ('created' with nothing) just shows its action, no magnitude.
  function magnitude(v: VersionSummary): string {
    if (v.note_kind !== 'markdown') {
      return v.action === 'created' ? '' : tUi('history.magnitudeChanged');
    }
    if (v.words_added !== 0 || v.words_removed !== 0) {
      return tUiFormat('history.magnitude', {
        added: v.words_added,
        removed: v.words_removed
      });
    }
    if (v.tokens_added !== 0 || v.tokens_removed !== 0) {
      return tUiFormat('history.magnitudeTokens', {
        added: v.tokens_added,
        removed: v.tokens_removed
      });
    }
    return v.action === 'created' ? '' : tUi('history.magnitudeMinor');
  }
</script>

<section>
  <div class="mb-3 flex items-center justify-between">
    <SectionHeader>
      {tUi('history.title')}
    </SectionHeader>
    {#if !detail}
      <button
        type="button"
        class="rounded p-1 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground disabled:opacity-50"
        onclick={() => void refreshClicked()}
        disabled={spinning}
        aria-label={tUi('history.refresh')}
        use:tooltip={tUi('history.refresh')}
      >
        <RefreshCw class="size-3.5 {spinning ? 'animate-spin' : ''}" />
      </button>
    {/if}
  </div>

  {#if pendingUndo}
    <div
      class="mb-2 flex items-center gap-2 rounded-md border border-border bg-muted/50 px-2.5 py-1.5 text-xs"
      role="status"
    >
      <RotateCcw class="size-3.5 shrink-0 text-muted-foreground" />
      <span class="min-w-0 flex-1 truncate text-muted-foreground">
        {tUi('history.restored')}
      </span>
      <button
        type="button"
        class="inline-flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 font-medium text-foreground transition-colors hover:bg-accent disabled:opacity-50"
        onclick={() => void undoRestore()}
        disabled={!canRestore || restoring}
      >
        <Undo2 class="size-3.5" />
        {tUi('history.undo')}
      </button>
      <button
        type="button"
        class="shrink-0 rounded p-0.5 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
        onclick={() => clearRestoreUndo(noteId)}
        aria-label={tUi('history.undoDismiss')}
        use:tooltip={tUi('history.undoDismiss')}
      >
        <X class="size-3.5" />
      </button>
    </div>
  {/if}

  {#if detail}
    {@const d = detail}
    <div class="mb-2 flex items-center gap-2">
      <button
        type="button"
        class="inline-flex items-center gap-1 rounded px-1.5 py-1 text-xs text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
        onclick={() => (detail = null)}
      >
        <ChevronLeft class="size-3.5" />
        {tUi('history.back')}
      </button>
      <span class="min-w-0 flex-1 truncate text-right text-[11px] tabular-nums">
        {formatNoteDateTime(d.summary.created)} · {originLabel(d.summary)}
      </span>
    </div>

    {#if d.renewed}
      {#key d.current}
        <p
          class="mb-2 rounded-md border border-border bg-muted/50 px-2.5 py-1.5 text-xs text-muted-foreground outline-none"
          role="status"
          tabindex="-1"
          {@attach (notice) => notice.focus()}
        >
          {tUi('history.comparisonRenewed')}
        </p>
      {/key}
    {/if}
    {#if noteKind === 'markdown'}
      <MarkdownDiff fromText={d.current} toText={d.body} />
    {:else}
      <p
        class="rounded-md border border-border bg-muted/40 p-3 text-xs text-muted-foreground"
      >
        {tUi('history.previewUnavailable')}
      </p>
    {/if}

    <button
      type="button"
      class="mt-3 inline-flex w-full items-center justify-center gap-1.5 rounded-md bg-primary px-2.5 py-1.5 text-xs font-medium text-primary-foreground transition-colors hover:bg-primary/90 disabled:opacity-50"
      onclick={() => void restore()}
      disabled={!canRestore || restoring}
      title={canRestore ? undefined : tUi('history.restoreUnavailable')}
    >
      <RotateCcw class="size-3.5" />
      {tUi('history.restore')}
    </button>
  {:else}
    {#if loadFailure !== null}
      <LoadFailed
        class="mb-2"
        message={tUiFormat('history.loadFailed', { error: loadFailure })}
        onRetry={() => void refresh()}
        busy={loading}
      />
    {:else if loading && versions.length === 0}
      <p class="py-2 text-xs text-muted-foreground">{tUi('history.loading')}</p>
    {:else if versions.length === 0}
      <p
        class="rounded-md border border-border bg-background p-3 text-xs text-muted-foreground"
      >
        {tUi('history.empty')}
      </p>
    {/if}
    {#if versions.length > 0}
      <ul class="space-y-1">
        {#each visibleVersions as v (v.id)}
          {@const Icon = actionIcon(v.action)}
          <li>
            <button
              type="button"
              class="flex w-full items-start gap-2 rounded-md border border-transparent px-2 py-1.5 text-left transition-colors hover:border-border hover:bg-accent"
              onclick={() => void open(v)}
            >
              <Icon class="mt-0.5 size-3.5 shrink-0 text-muted-foreground" />
              <span class="min-w-0 flex-1">
                <span class="block truncate text-xs font-medium">
                  {actionLabel(v)}
                </span>
                <!-- Date and change size get a line each, so the size never
                     breaks mid-phrase in a narrow panel. -->
                <span class="block truncate text-xs text-muted-foreground">
                  {formatNoteDateTime(v.created)} · {originLabel(v)}
                </span>
                {#if magnitude(v)}
                  <span
                    class="block truncate text-xs tabular-nums text-muted-foreground"
                  >
                    {magnitude(v)}
                  </span>
                {/if}
              </span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}
    {#if versions.length > COLLAPSED_COUNT}
      <button
        type="button"
        class="mt-1 w-full rounded px-2 py-1 text-[11px] font-medium text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
        onclick={() => (showAllVersions = !showAllVersions)}
      >
        {showAllVersions
          ? tUi('history.showLess')
          : tUiFormat('history.showAll', { count: versions.length })}
      </button>
    {/if}
  {/if}
</section>

{#if modal}
  <NoteHistoryModal
    created={modal.summary.created}
    oldMarkdown={modal.body}
    currentMarkdown={modal.current}
    renewed={modal.renewed}
    {folio}
    {restoring}
    onClose={() => (modal = null)}
    onRestore={() => void modalRestore()}
  />
{/if}
