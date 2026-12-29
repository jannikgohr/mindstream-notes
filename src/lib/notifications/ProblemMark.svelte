<script lang="ts">
  import { TriangleAlert } from '@lucide/svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import { tUi } from '$lib/settings/i18n.svelte';

  /** On an icon button: a dot in the corner, with an id for the button's
   *  `aria-describedby`. Else a sign in the row. */
  let { dotId }: { dotId?: string } = $props();
</script>

{#if dotId}
  <span
    id={dotId}
    data-problem-mark
    class="absolute right-1.5 top-1.5 size-2 rounded-full bg-warning ring-2 ring-background"
  >
    <span class="sr-only">{tUi('account.problem')}</span>
  </span>
{:else}
  <span
    data-problem-mark
    class="ml-auto inline-flex shrink-0 text-warning"
    use:tooltip={tUi('account.problem')}
  >
    <TriangleAlert class="size-3.5" aria-hidden="true" />
    <span class="sr-only">{tUi('account.problem')}</span>
  </span>
{/if}
