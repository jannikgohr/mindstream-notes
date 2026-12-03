<script lang="ts">
  /**
   * Banner shown above a note that's in (or descended from) the trash
   * collection. The editor is also `setReadonly(true)` from NoteEditor;
   * this is the visible affordance that explains why, and the way out.
   */
  import { RotateCcw, Trash2 } from '@lucide/svelte';
  import type { Snippet } from 'svelte';
  import { toErrorMessage } from '$lib/api/errors';
  import { pushToast } from '$lib/components/toast.svelte';
  import { Button } from '$lib/components/ui/button';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { trashItemWritable } from '$lib/stores/note-source.svelte';
  import { restoreNote, tree } from '$lib/stores/tree.svelte';

  interface Props {
    /** The note shown. Gives the banner a Restore button when this account
     *  may restore it. */
    noteId?: string;
    children?: Snippet;
  }

  let { noteId, children }: Props = $props();

  // A note purged elsewhere while open shows this banner too, with nothing
  // left to restore.
  const canRestore = $derived(
    !!noteId &&
      !!tree.notesById[noteId] &&
      trashItemWritable(
        { kind: 'note', id: noteId },
        tree.notesById,
        tree.collectionsById
      )
  );
  let restoring = $state(false);

  async function restore() {
    if (!noteId || restoring) return;
    restoring = true;
    try {
      await restoreNote(noteId);
    } catch (err) {
      pushToast(toErrorMessage(err), { variant: 'error' });
    } finally {
      restoring = false;
    }
  }
</script>

<div
  class="flex shrink-0 items-center justify-between gap-3 border-b border-destructive/30 bg-destructive/10 px-4 py-2 text-xs text-destructive"
>
  <div class="flex min-w-0 items-center gap-2" role="status">
    <Trash2 class="size-3.5 shrink-0" aria-hidden="true" />
    <span>{tUi('editor.trash.banner')}</span>
  </div>
  {#if canRestore || children}
    <div class="-my-1 ml-auto flex shrink-0 items-center gap-2 text-foreground">
      {#if canRestore}
        <Button
          variant="outline"
          size="sm"
          class="h-7 gap-1.5 px-2.5"
          disabled={restoring}
          onclick={restore}
        >
          <RotateCcw aria-hidden="true" />
          {tUi('fileTree.menu.restore')}
        </Button>
      {/if}
      {@render children?.()}
    </div>
  {/if}
</div>
