<script lang="ts">
  /** "Getting your notes…", with how many came so far. Shown by `pullSign`. */
  import { LoaderCircle } from '@lucide/svelte';
  import { tUi, tUiCount } from '$lib/settings/i18n.svelte';
  import { cn } from '$lib/utils';
  import { pullProgress } from './pull-progress.svelte';

  let { class: className }: { class?: string } = $props();
</script>

<p
  role="status"
  class={cn(
    'flex shrink-0 items-center gap-2 text-xs text-muted-foreground',
    className
  )}
>
  <LoaderCircle
    class="size-3.5 shrink-0 motion-safe:animate-spin"
    aria-hidden="true"
  />
  <span>{tUi('sync.pull.running')}</span>
  {#if pullProgress.soFar > 0}
    <!-- Read out once, not with every batch. -->
    <span class="tabular-nums" aria-live="off"
      >{tUiCount('sync.pull.soFar', pullProgress.soFar)}</span
    >
  {/if}
</p>
