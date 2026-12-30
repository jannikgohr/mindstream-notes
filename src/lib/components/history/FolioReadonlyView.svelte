<script lang="ts">
  /**
   * A Markdown string in a read-only Folio editor, for the history modal's
   * tabs of a Folio note. Like the classic view it only renders, so
   * `asset:` images show as text.
   */
  import { onDestroy, onMount } from 'svelte';
  import {
    createFolioSession,
    type FolioSession
  } from '$lib/editor/folio/session';

  interface Props {
    markdown: string;
    /** The note is on screen. */
    onDrawn?: () => void;
  }
  let { markdown, onDrawn }: Props = $props();

  let host = $state<HTMLDivElement | null>(null);
  let session: FolioSession | null = null;
  let destroyed = false;

  onMount(async () => {
    if (!host) return;
    try {
      const created = await createFolioSession({
        parent: host,
        state: new Uint8Array(),
        markdown,
        readOnly: true
      });
      if (destroyed) {
        created.destroy();
        return;
      }
      session = created;
      onDrawn?.();
    } catch (err) {
      console.error('[history] read-only render failed', err);
    }
  });

  onDestroy(() => {
    destroyed = true;
    session?.destroy();
    session = null;
  });
</script>

<div bind:this={host} class="folio-note h-full overflow-y-auto"></div>
