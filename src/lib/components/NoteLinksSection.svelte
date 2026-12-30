<script lang="ts">
  import { ArrowUpRight, CornerUpLeft, LoaderCircle } from '@lucide/svelte';
  import NoteKindIcon from './NoteKindIcon.svelte';
  import { Surface } from '$lib/components/ui/surface';
  import { SectionHeader } from '$lib/components/ui/section-header';
  import {
    loadNoteRelations,
    type NoteRelations
  } from '$lib/notes/note-relations';
  import { requestOpenNote } from '$lib/stores/open-note-intent.svelte';
  import { tree } from '$lib/stores/tree.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { waitSign } from '$lib/wait-sign.svelte';

  interface Props {
    noteId: string;
    flat?: boolean;
  }

  let { noteId, flat = false }: Props = $props();
  let relations = $state<NoteRelations>({ backlinks: [], outgoing: [] });
  /** The note `relations` are of. Those of the last note stay up while a quick
   *  load runs, and those of this one while a save has them read again. */
  let loadedFor = $state<string | null>(null);
  const sign = waitSign(() => loadedFor !== noteId);
  let failed = $state(false);

  const notesFingerprint = $derived.by(() => {
    void tree.modifiedVersion;
    return Object.values(tree.notesById)
      .map((note) => `${note.id}:${note.modified}:${note.trashed}`)
      .sort()
      .join('|');
  });

  function notesFor(ids: string[]) {
    return ids
      .map((id) => tree.notesById[id])
      .filter((note) => Boolean(note) && !note.trashed)
      .sort((a, b) => a.title.localeCompare(b.title));
  }

  $effect(() => {
    const id = noteId;
    void notesFingerprint;
    let cancelled = false;
    void loadNoteRelations(id, Object.values(tree.notesById))
      .then((next) => {
        if (cancelled || noteId !== id) return;
        relations = next;
        failed = false;
      })
      .catch((error) => {
        console.warn('[sidebar] failed to load note relations', error);
        if (!cancelled && noteId === id) {
          relations = { backlinks: [], outgoing: [] };
          failed = true;
        }
      })
      .finally(() => {
        if (!cancelled && noteId === id) loadedFor = id;
      });
    return () => {
      cancelled = true;
    };
  });
</script>

{#snippet noteList(ids: string[], emptyLabel: string)}
  {@const notes = notesFor(ids)}
  {#if notes.length === 0}
    <p class="py-1 text-xs text-muted-foreground">{emptyLabel}</p>
  {:else}
    <ul class="space-y-1">
      {#each notes as linkedNote (linkedNote.id)}
        <li>
          <button
            type="button"
            class="flex w-full min-w-0 items-center gap-2 rounded-md px-2 py-1.5 text-left text-xs transition-colors hover:bg-accent hover:text-accent-foreground"
            onclick={() => requestOpenNote(linkedNote.id, { preview: true })}
          >
            <NoteKindIcon
              kind={linkedNote.note_kind}
              class="size-3.5 shrink-0 text-muted-foreground"
            />
            <span class="truncate">{linkedNote.title}</span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
{/snippet}

<Surface
  as="section"
  variant={flat ? 'panel' : 'section'}
  padding={flat ? 'none' : 'lg'}
  class={flat ? 'bg-transparent' : undefined}
>
  <SectionHeader class="mb-3">
    {tUi('sidebar.links')}
  </SectionHeader>

  {#if sign.shown}
    <p class="flex items-center gap-2 py-1 text-xs text-muted-foreground">
      <LoaderCircle class="size-3.5 animate-spin" />
      {tUi('sidebar.links.loading')}
    </p>
  {:else if loadedFor === null}
    <p class="h-6"></p>
  {:else if failed}
    <p class="py-1 text-xs text-muted-foreground">
      {tUi('sidebar.links.failed')}
    </p>
  {:else if notesFor(relations.backlinks).length === 0 && notesFor(relations.outgoing).length === 0}
    <!-- One line instead of two headings that each say "none". -->
    <p class="py-1 text-xs text-muted-foreground">
      {tUi('sidebar.links.none')}
    </p>
  {:else}
    <div>
      <h4
        class="mb-1.5 flex items-center gap-1.5 text-xs font-medium text-muted-foreground"
      >
        <CornerUpLeft class="size-3.5" />
        {tUi('sidebar.backlinks')}
      </h4>
      {@render noteList(relations.backlinks, tUi('sidebar.backlinks.empty'))}
    </div>

    <div class="mt-4">
      <h4
        class="mb-1.5 flex items-center gap-1.5 text-xs font-medium text-muted-foreground"
      >
        <ArrowUpRight class="size-3.5" />
        {tUi('sidebar.outgoingLinks')}
      </h4>
      {@render noteList(relations.outgoing, tUi('sidebar.outgoingLinks.empty'))}
    </div>
  {/if}
</Surface>
