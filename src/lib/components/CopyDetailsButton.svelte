<script lang="ts">
  import { Button } from '$lib/components/ui/button';
  import { problemDetails, type Problem } from '$lib/error-details';
  import { tUi } from '$lib/settings/i18n.svelte';

  interface Props {
    problem: Problem;
    class?: string;
  }

  let { problem, class: className = '' }: Props = $props();

  let outcome = $state<'copied' | 'failed' | null>(null);

  async function copy() {
    try {
      await navigator.clipboard.writeText(problemDetails(problem));
      outcome = 'copied';
    } catch (err) {
      console.error('[details] copying failed', err);
      outcome = 'failed';
    }
  }
</script>

<Button class={className} size="sm" variant="ghost" onclick={copy}>
  <span aria-live="polite">
    {outcome === 'copied'
      ? tUi('details.copied')
      : outcome === 'failed'
        ? tUi('details.copyFailed')
        : tUi('details.copy')}
  </span>
</Button>
