<script lang="ts">
  /** In the place of an empty list whose notes a sync could not get. */
  import LoadFailed from '$lib/components/LoadFailed.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { pullProgress } from './pull-progress.svelte';
  import { runSync } from './runner';

  let { class: className }: { class?: string } = $props();

  function retry() {
    runSync().catch((err) => console.warn('[sync] retry of a pull', err));
  }
</script>

<LoadFailed
  class={className}
  message={tUi('sync.pull.failed')}
  onRetry={retry}
  busy={pullProgress.syncing}
/>
