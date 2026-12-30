<script lang="ts">
  /** Says that what the user asked for waits for the running sync. */
  import { untrack } from 'svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { pullProgress } from '$lib/sync/pull-progress.svelte';
  import { waitSign } from '$lib/wait-sign.svelte';

  let { pending }: { pending: boolean } = $props();

  const waits = $derived(
    pending ? untrack(() => pullProgress.behindSync()) : null
  );
  const sign = waitSign(() => waits?.() ?? false);
</script>

{#if sign.shown}
  <p role="status" class="text-xs text-muted-foreground">{tUi('sync.wait')}</p>
{/if}
