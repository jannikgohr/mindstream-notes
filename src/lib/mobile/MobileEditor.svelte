<script lang="ts">
  /**
   * Full-screen editor view. Owns its own header (back arrow + note
   * title); the home shell's top bar and bottom nav are hidden while
   * this is foreground. NoteEditor is shared with desktop — only the
   * surrounding chrome changes per platform.
   */
  import type { Snippet } from 'svelte';
  import { ArrowLeft, Info, X } from '@lucide/svelte';
  import FavouriteStar from '$lib/components/FavouriteStar.svelte';
  import { Button } from '$lib/components/ui/button';
  import NoteStatusIcons from '$lib/desktop/NoteStatusIcons.svelte';
  import LazyNoteSidebar from '$lib/components/LazyNoteSidebar.svelte';
  import NoteKindRenderer from '$lib/components/NoteKindRenderer.svelte';
  import EditorModeToggle from '$lib/editor/source/EditorModeToggle.svelte';
  import { getNoteViewMode } from '$lib/stores/note-view-mode.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { tree } from '$lib/stores/tree.svelte';
  import { ui } from '$lib/state.svelte';
  import {
    isFavourite,
    navigateBack,
    toggleFavourite,
    useNavOverlay
  } from './state.svelte';

  /** Shown beside the visible note list on a tablet, which stays usable. */
  let {
    inPane = false,
    paneToggle
  }: { inPane?: boolean; paneToggle?: Snippet } = $props();

  const noteId = $derived(ui.activeNoteId);
  const note = $derived(noteId ? tree.notesById[noteId] : null);
  const fav = $derived(noteId ? isFavourite(noteId) : false);
  // Published by the note's editor once it is ready; null for note kinds
  // without view modes, which then render no toggle.
  const viewModeControl = $derived(getNoteViewMode(noteId));
  // Markdown notes show their title as the heading above the body. Other
  // kinds have no such heading, and Source mode hides it, so the header
  // carries the title for those.
  const headerShowsTitle = $derived(
    !!note &&
      (note.note_kind !== 'markdown' || viewModeControl?.value === 'source')
  );
  let metadataOpen = $state(false);
  useNavOverlay(
    () => metadataOpen,
    () => (metadataOpen = false)
  );

  function back() {
    // navigateBack pops the browser history entry pushed by openNote,
    // which fires popstate → setMobileScreen('home'). Going through
    // history (rather than calling setMobileScreen directly) keeps the
    // browser-history stack in sync with the UI screen stack so the
    // next Android back press also Just Works.
    navigateBack();
  }

  $effect(() => {
    void noteId;
    metadataOpen = false;
  });
</script>

<div class="flex h-full w-full flex-col">
  <header
    class="touch-targets flex h-14 shrink-0 select-none items-center gap-1 border-b border-border bg-surface-0 px-1.5"
  >
    {@render paneToggle?.()}
    <Button
      variant="ghost"
      size="icon"
      onclick={back}
      title={tUi('mobile.back')}
      aria-label={tUi('mobile.backToNotes')}
    >
      <ArrowLeft class="size-5" />
    </Button>
    <!-- A Markdown note's title is the big heading at the top of the body,
         so the bar then holds only actions, each a full touch target. -->
    {#if headerShowsTitle}
      <span class="min-w-0 flex-1 truncate px-1 text-sm font-medium">
        {note?.title || tUi('mobile.editor.fallbackTitle')}
      </span>
    {:else}
      <span class="min-w-0 flex-1" aria-hidden="true"></span>
    {/if}
    {#if noteId}
      <!-- Snapshot the (non-null inside this block) noteId so the click
           closure captures a plain `string` instead of the reactive
           `string | null` $derived. Two benefits: TypeScript's null-
           flow analyzer is satisfied without an `!` assertion, and the
           handler can't accidentally fire against a different note if
           ui.activeNoteId changes between render and click. -->
      {@const currentNoteId = noteId}
      <NoteStatusIcons {noteId} />
      <span class="mx-1 h-5 w-px shrink-0 bg-border" aria-hidden="true"></span>
      {#if viewModeControl}
        <EditorModeToggle
          value={viewModeControl.value}
          onCycle={viewModeControl.onCycle}
        />
      {/if}
      <Button
        variant="ghost"
        size="icon"
        onclick={() => toggleFavourite(currentNoteId)}
        aria-pressed={fav}
        aria-label={tUi(fav ? 'favourite.remove' : 'favourite.add')}
        title={tUi(fav ? 'favourite.remove' : 'favourite.add')}
      >
        <FavouriteStar size={20} favourited={fav} />
      </Button>
      <Button
        variant="ghost"
        size="icon"
        onclick={() => (metadataOpen = true)}
        aria-label={tUi('noteSidebar.open')}
        title={tUi('noteSidebar.open')}
      >
        <Info class="size-5" />
      </Button>
    {/if}
  </header>

  <main class="min-h-0 flex-1 overflow-hidden fullscreen-note">
    {#if !noteId}
      <p class="p-6 text-center text-sm text-muted-foreground">
        {tUi('metadata.noNote')}
      </p>
    {:else if !note}
      <!-- Tree hasn't hydrated this note yet — show a placeholder
           instead of falling through to NoteEditor with the wrong
           kind. The mobile list calls openNote() which awaits the
           post-create loadTree, but a deep-link / restore-on-launch
           could race the initial hydration. -->
      <p class="p-6 text-center text-sm text-muted-foreground">
        {tUi('mobile.editor.loading')}
      </p>
    {:else}
      <NoteKindRenderer {noteId} noteKind={note.note_kind} />
    {/if}
  </main>
</div>

{#if metadataOpen && noteId}
  <button
    type="button"
    aria-label={tUi('close')}
    class="fixed inset-0 z-40 bg-scrim"
    style:left="var(--detail-inset-left, 0px)"
    onclick={() => (metadataOpen = false)}
  ></button>
  <div
    style:left="var(--detail-inset-left, 0px)"
    class="mobile-sheet safe-bottom safe-x fixed inset-x-0 bottom-0 z-50 flex h-[85dvh] max-h-[85vh] min-h-[45vh] flex-col overflow-hidden rounded-t-2xl border border-border bg-surface-1 shadow-overlay"
    role="dialog"
    aria-modal={!inPane}
    aria-labelledby="mobile-metadata-title"
  >
    <!-- The sheet's own header replaces the sidebar's, so it reads once. -->
    <header
      class="flex h-12 shrink-0 items-center justify-between border-b border-border bg-surface-0 pl-5 pr-2"
    >
      <h2 id="mobile-metadata-title" class="truncate text-sm font-medium">
        {tUi('sidebar.details')}
      </h2>
      <Button
        variant="ghost"
        size="icon"
        onclick={() => (metadataOpen = false)}
        title={tUi('close')}
        aria-label={tUi('close')}
      >
        <X class="size-5" />
      </Button>
    </header>
    <div class="h-full min-h-0 flex-1 overflow-hidden overscroll-contain">
      <LazyNoteSidebar header={false} />
    </div>
  </div>
{/if}
