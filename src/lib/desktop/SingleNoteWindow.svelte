<script lang="ts">
  /**
   * Standalone Tauri window that renders one note. In custom-titlebar mode
   * this component owns the draggable title bar; in native-decoration mode
   * the OS owns window controls and this renders only the pop-in affordance.
   *
   * Dispatch mirrors DesktopLayout.openNote: load the note, then route
   * to the editor matching its `note_kind`. Unknown kinds (e.g. from a
   * newer-app-version peer) render `UnknownNoteKindError` instead of
   * silently mounting `NoteEditor` and corrupting the body on save.
   */
  import { onMount } from 'svelte';
  import { markStartupShellReady } from '$lib/startup-ready';
  import { ArrowLeftToLine } from '@lucide/svelte';
  import { PanelRight } from '@jis3r/icons';
  import CuedIcon from '$lib/components/icons/CuedIcon.svelte';
  import { Button } from '$lib/components/ui/button';
  import LazyNoteSidebar from '$lib/components/LazyNoteSidebar.svelte';
  import NoteKindRenderer from '$lib/components/NoteKindRenderer.svelte';
  import ResizeHandle from '$lib/components/ResizeHandle.svelte';
  import NoteStatusIcons from './NoteStatusIcons.svelte';
  import WindowControls from '$lib/components/WindowControls.svelte';
  import { loadNote, requestNoteWindow, type NoteKind } from '$lib/api';
  import { pushToast } from '$lib/components/toast.svelte';
  import { installFileDropRouter } from '$lib/file-drop';
  import {
    ensureNoteLoaded,
    ensureTreeLoaded,
    tree
  } from '$lib/stores/tree.svelte';
  import { subscribeOpenNoteRequest } from '$lib/stores/open-note-intent.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import {
    copyNotice,
    onNotesReplaced,
    showCopyNotice
  } from '$lib/sync/replaced-notes';
  import {
    previewRightSidebarWidth,
    setActiveNote,
    setRightSidebarWidth,
    toggleRightSidebar,
    ui
  } from '$lib/state.svelte';
  import { ariaKeyShortcut, displayBinding } from '$lib/hotkeys/format';
  import { getBinding } from '$lib/hotkeys/store.svelte';
  import {
    initWindowChrome,
    windowChrome
  } from '$lib/window/decorations.svelte';

  interface Props {
    noteId: string;
  }
  let { noteId }: Props = $props();

  let loadedTitle = $state('Note');
  // The tree follows renames, here and in the other windows.
  const title = $derived(tree.notesById[noteId]?.title ?? loadedTitle);
  let exists = $state<boolean | null>(null);
  // Captured at load time so we don't re-derive on every paint and so
  // a later sync-pulled mutation can't swap the editor out from under
  // the user (the editor itself merges incoming yrs_state — its kind
  // is immutable for the panel's lifetime).
  let noteKind = $state<NoteKind | string | null>(null);
  let newerVersion = $state(false);
  let folio = $state(false);
  const metadataToggleBinding = $derived(
    getBinding('global.toggleNoteMetadata')
  );
  const metadataToggleShortcut = $derived(
    displayBinding(metadataToggleBinding)
  );
  const metadataToggleAriaShortcut = $derived(
    ariaKeyShortcut(metadataToggleBinding)
  );
  const metadataToggleLabel = $derived(
    ui.rightSidebarOpen ? tUi('sidebar.hide') : tUi('sidebar.show')
  );
  const metadataToggleTitle = $derived(
    metadataToggleShortcut
      ? `${metadataToggleLabel} (${metadataToggleShortcut})`
      : metadataToggleLabel
  );

  onMount(() => {
    initWindowChrome();
    // Opened for a note a sync kept as a copy, see below.
    const notice = new URLSearchParams(window.location.search).get('notice');
    if (notice === 'note-copied' || notice === 'note-in-trash')
      showCopyNotice(notice);
    setActiveNote(noteId);
    void ensureTreeLoaded();
    markStartupShellReady();
    let cancelled = false;
    void (async () => {
      try {
        const note = await loadNote(noteId);
        if (cancelled) return;
        loadedTitle = note.title;
        noteKind = note.note_kind;
        newerVersion = note.newer_version ?? false;
        folio = note.folio ?? false;
        exists = true;
      } catch (err) {
        if (cancelled) return;
        console.warn('[popout] note not found', noteId, err);
        exists = false;
      }
    })();
    return () => {
      cancelled = true;
      setActiveNote(null);
    };
  });

  // A wikilink click inside this popout dispatches through the
  // open-note bus. This window only renders one note, so we can't
  // "switch" — same-note requests are a no-op, other-note requests
  // go to the main window, which decides where the note opens: it is
  // the only window that can see the note's tab, if it has one.
  onMount(() => {
    return subscribeOpenNoteRequest(async (id) => {
      if (id === noteId) return;
      // A sync or another window may have made it since this tree loaded.
      if (!(await ensureNoteLoaded(id))) {
        pushToast(tUi('editor.noteLink.unknown'));
        return;
      }
      void requestNoteWindow(id, tree.notesById[id].title);
    });
  });

  // A note kept as a copy, see `sync/replaced-notes.ts`. Windows are found
  // by the note they were opened for, so the copy opens in a window of its
  // own, from the main window, and this one closes.
  onMount(() =>
    onNotesReplaced(async (replaced) => {
      const copy = replaced.find((r) => r.old_id === noteId);
      if (!copy) return;
      const notice = await copyNotice([copy.new_id]);
      await requestNoteWindow(
        copy.new_id,
        tree.notesById[copy.new_id]?.title ?? title,
        notice
      );
      await closeCurrentWindow();
    })
  );

  // Files dragged in from the OS reach the editor when it declares it can
  // use them (see $lib/file-drop). PDFs aren't imported from here: the new
  // note would land in the vault without the main window's tree seeing it.
  onMount(() =>
    installFileDropRouter(window, {
      importPdfs: () => pushToast(tUi('fileDrop.importInMainWindow')),
      onUnusable: () =>
        pushToast(tUi('fileDrop.unsupported'), { variant: 'error' })
    })
  );

  // The OS title bar and the task switcher show the window's own title,
  // set when the window opened. Keep it on the note's current name.
  $effect(() => {
    const current = title;
    // Until the note has loaded, `title` is a placeholder.
    if (exists !== true) return;
    if (typeof window === 'undefined' || !('__TAURI_INTERNALS__' in window))
      return;
    void import('@tauri-apps/api/window')
      .then((mod) => mod.getCurrentWindow().setTitle(current))
      .catch((err) => console.warn('[popout] set title failed', err));
  });

  async function closeCurrentWindow() {
    if (typeof window === 'undefined') return;
    if (!('__TAURI_INTERNALS__' in window)) {
      window.close();
      return;
    }
    try {
      const mod = await import('@tauri-apps/api/window');
      await mod.getCurrentWindow().close();
    } catch (err) {
      console.warn('[popout] close failed', err);
    }
  }
</script>

{#snippet MetadataToggleButton()}
  <Button
    variant="ghost"
    size="icon"
    onclick={toggleRightSidebar}
    title={metadataToggleTitle}
    aria-label={metadataToggleLabel}
    aria-keyshortcuts={metadataToggleAriaShortcut || undefined}
    aria-pressed={ui.rightSidebarOpen}
  >
    <CuedIcon icon={PanelRight} cue={ui.rightSidebarOpen} duration={300} />
  </Button>
{/snippet}

<!-- `desktop-shell` gives the editor the same document styling as a docked
     tab, the heading font among it. -->
<div
  class="desktop-shell flex h-full w-full flex-col bg-background text-foreground"
>
  {#if windowChrome.customDecorations}
    <!-- Frameless title bar. data-tauri-drag-region on the wrapping header
         lets the user drag the window from any non-button area. -->
    <header
      data-tauri-drag-region
      class="flex h-9 shrink-0 select-none items-center gap-1 border-b border-border bg-surface-0 px-2"
    >
      <span
        data-tauri-drag-region
        class="ml-2 truncate text-xs font-medium text-foreground"
      >
        {title}
      </span>
      <div data-tauri-drag-region class="flex-1"></div>
      <NoteStatusIcons {noteId} />
      {@render MetadataToggleButton()}
      <WindowControls mode="popout" />
    </header>
  {:else}
    <header
      class="flex h-9 shrink-0 select-none items-center gap-1 border-b border-border bg-surface-0 px-2"
    >
      <span class="ml-2 truncate text-xs font-medium text-foreground">
        {title}
      </span>
      <div class="flex-1"></div>
      <NoteStatusIcons {noteId} />
      {@render MetadataToggleButton()}
      <Button
        variant="ghost"
        size="icon"
        onclick={closeCurrentWindow}
        title={tUi('editor.popin')}
        aria-label={tUi('editor.popin')}
      >
        <ArrowLeftToLine class="size-4" />
      </Button>
    </header>
  {/if}

  <main class="min-h-0 flex-1 overflow-hidden">
    <div class="flex h-full min-h-0 w-full">
      <section class="min-w-0 flex-1 overflow-hidden fullscreen-note">
        {#if exists === null}
          <p class="p-4 text-sm text-muted-foreground">{tUi('boot.loading')}</p>
        {:else if !exists}
          <div
            class="flex h-full items-center justify-center p-6 text-sm text-muted-foreground"
          >
            {tUi('popout.notFound')}
            <code class="mx-1 rounded bg-muted px-1.5 py-0.5">{noteId}</code>
          </div>
        {:else}
          <NoteKindRenderer {noteId} {noteKind} {newerVersion} {folio} />
        {/if}
      </section>

      {#if exists && ui.rightSidebarOpen}
        <ResizeHandle
          side="right"
          value={ui.rightSidebarWidth}
          min={200}
          max={500}
          onChange={previewRightSidebarWidth}
          onCommit={setRightSidebarWidth}
        />
        <div
          class="shrink-0 border-l border-border"
          style="width: {ui.rightSidebarWidth}px;"
        >
          <LazyNoteSidebar />
        </div>
      {/if}
    </div>
  </main>
</div>
