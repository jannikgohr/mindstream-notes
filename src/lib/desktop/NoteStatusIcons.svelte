<script lang="ts">
  /**
   * Icon-only status chips rendered in editor chrome. Desktop dockview
   * passes the active note id for each tab group; mobile passes the
   * single open note id. Tooltips are translated via `tUi()`. Only a save
   * that failed says so in words, as a button that tells why.
   *
   * Mounted into dockview's plain-DOM `PopoutHeaderAction` element via
   * Svelte 5's `mount()` — see dockview-popout-action.svelte.ts.
   *
   * Read-only priority: when the note is trashed, the save/collab
   * stack collapses to a single Trash2 chip so we don't claim a
   * "Saving…" indicator for a note the user can't actually edit.
   */
  import {
    AlertCircle,
    Check,
    Eye,
    Loader2,
    Pencil,
    Trash2,
    Wifi,
    WifiOff
  } from '@lucide/svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { explainSaveFailure } from '$lib/notes/save-failures.svelte';
  import { getNoteStatus, saveFailures } from '$lib/stores/note-status.svelte';
  import { waitSign } from '$lib/wait-sign.svelte';

  interface Props {
    noteId?: string | null;
  }

  let { noteId = null }: Props = $props();

  // Reading via the getter inside a $derived lets each field still
  // track reactively — getNoteStatus returns either the live entry or
  // the EMPTY constant, both of which are plain objects whose field
  // reads Svelte 5 tracks under the runes.
  const status = $derived(getNoteStatus(noteId));
  const failed = $derived(noteId && saveFailures[noteId] ? noteId : null);
  const savingSign = waitSign(() => status.savingState === 'saving');
</script>

<div class="flex items-center gap-1.5 px-1 text-muted-foreground">
  {#if status.collabConfigured}
    {#if status.collabOnline}
      <span
        class="inline-flex"
        use:tooltip={tUi('editor.status.live')}
        aria-label={tUi('editor.status.live')}
      >
        <Wifi class="size-3.5" aria-hidden="true" />
      </span>
    {:else}
      <span
        class="inline-flex"
        use:tooltip={tUi('editor.status.offline')}
        aria-label={tUi('editor.status.offline')}
      >
        <WifiOff class="size-3.5" aria-hidden="true" />
      </span>
    {/if}
  {/if}

  {#if status.isTrashed}
    <!-- Trashed wins over saving — a read-only note shouldn't
         flicker through Saving / Saved while a sync writes its
         metadata. -->
    <span
      class="inline-flex text-destructive"
      use:tooltip={tUi('editor.status.readonly')}
      aria-label={tUi('editor.status.readonly')}
    >
      <Trash2 class="size-3.5" aria-hidden="true" />
    </span>
  {:else if status.readOnly}
    <!-- View-only shared scope: same "don't flicker through Saving"
         reasoning as trash, but the affordance is an eye, not a bin. -->
    <span
      class="inline-flex"
      use:tooltip={tUi('editor.status.viewonly')}
      aria-label={tUi('editor.status.viewonly')}
    >
      <Eye class="size-3.5" aria-hidden="true" />
    </span>
  {:else if failed}
    <!-- Up through the next tries, until one of them is saved. -->
    <button
      type="button"
      class="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-xs font-medium whitespace-nowrap text-destructive hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      use:tooltip={tUi('editor.saveFailed.why')}
      onclick={() => void explainSaveFailure(failed)}
    >
      {#if savingSign.shown}
        <Loader2 class="size-3.5 animate-spin" aria-hidden="true" />
      {:else}
        <AlertCircle class="size-3.5" aria-hidden="true" />
      {/if}
      {tUi('editor.status.error')}
    </button>
  {:else if savingSign.shown && status.savingState !== 'error'}
    <span
      class="inline-flex"
      use:tooltip={tUi('editor.status.saving')}
      aria-label={tUi('editor.status.saving')}
    >
      <Loader2 class="size-3.5 animate-spin" aria-hidden="true" />
    </span>
  {:else if status.savingState === 'pending' || status.savingState === 'saving'}
    <span
      class="inline-flex"
      use:tooltip={tUi('editor.status.editing')}
      aria-label={tUi('editor.status.editing')}
    >
      <Pencil class="size-3.5" aria-hidden="true" />
    </span>
  {:else if status.savingState === 'saved'}
    <span
      class="inline-flex"
      use:tooltip={tUi('editor.status.saved')}
      aria-label={tUi('editor.status.saved')}
    >
      <Check class="size-3.5" aria-hidden="true" />
    </span>
  {:else if status.savingState === 'error'}
    <span
      class="inline-flex text-destructive"
      use:tooltip={tUi('editor.status.error')}
      aria-label={tUi('editor.status.error')}
    >
      <AlertCircle class="size-3.5" aria-hidden="true" />
    </span>
  {/if}
</div>
