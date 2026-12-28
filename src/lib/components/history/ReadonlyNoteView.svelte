<script lang="ts">
  /**
   * Renders a markdown string as a read-only Milkdown (Crepe) document — used
   * for the "Current note" and "Note from {date}" tabs of the history modal.
   * A minimal Crepe (no collab / upload / wikilink plumbing): it only has to
   * render. `asset:` image URLs won't resolve here (no AssetBridge), so images
   * in a historical snapshot show as broken — acceptable for a preview.
   */
  import { onDestroy, onMount } from 'svelte';
  import type { Crepe } from '@milkdown/crepe';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { drawnAtOnce, historyCrepe, painted } from './readonly-crepe';

  interface Props {
    markdown: string;
    /** The note is on screen. */
    onDrawn?: () => void;
  }
  let { markdown, onDrawn }: Props = $props();

  let host = $state<HTMLDivElement | null>(null);
  let crepe: Crepe | null = null;
  let closed = false;
  let loading = $state(true);

  onMount(async () => {
    if (!drawnAtOnce(markdown)) await painted();
    if (closed || !host) return;
    try {
      const instance = historyCrepe(host, markdown);
      crepe = instance;
      await instance.create();
      if (closed) return;
      instance.setReadonly(true);
      onDrawn?.();
    } catch (err) {
      if (closed) return;
      console.error('[history] read-only render failed', err);
    }
    loading = false;
  });

  onDestroy(() => {
    closed = true;
    void crepe
      ?.destroy()
      .catch((err: unknown) => console.error('[history] destroy failed', err));
    crepe = null;
  });
</script>

{#if loading}
  <p class="text-sm text-muted-foreground">{tUi('history.loading')}</p>
{/if}
<div bind:this={host} class="milkdown-readonly h-full overflow-y-auto"></div>
