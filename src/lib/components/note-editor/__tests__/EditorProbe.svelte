<script module lang="ts">
  /** The note each editor saw as its own when it closed, and after that. */
  export const closedAs: string[] = [];
</script>

<script lang="ts">
  import { onDestroy } from 'svelte';

  let { noteId, noteKind }: { noteId: string; noteKind?: string } = $props();
  onDestroy(() => {
    closedAs.push(`${noteId} ${noteKind}`);
    queueMicrotask(() => closedAs.push(`${noteId} ${noteKind}`));
  });
</script>

<div><input aria-label="Editor input" value={noteId} /></div>
