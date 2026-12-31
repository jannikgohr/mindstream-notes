<script module lang="ts">
  import type { Component } from 'svelte';

  /** An editor and the note it was opened for. */
  export interface Opened {
    Editor: Component<{
      noteId: string;
      noteKind: string | null | undefined;
    }>;
    noteId: string;
    noteKind: string | null | undefined;
  }
</script>

<script lang="ts">
  import { untrack } from 'svelte';

  let { opened }: { opened: Opened } = $props();
  // Read once: an editor saves when it closes, and a prop would name the
  // next note by then.
  const { Editor, noteId, noteKind } = untrack(() => opened);
</script>

<Editor {noteId} {noteKind} />
