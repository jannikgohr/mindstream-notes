<script lang="ts">
  import { Check, Copy } from '@lucide/svelte';
  import { Button } from '$lib/components/ui/button';
  import { tUi } from '$lib/settings/i18n.svelte';

  interface Props {
    text: string;
    label?: string;
    variant?: 'ghost' | 'secondary';
  }

  let {
    text,
    label = tUi('account.reveal.copy'),
    variant = 'ghost'
  }: Props = $props();

  let copied = $state<string | null>(null);

  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      copied = text;
    } catch (err) {
      // No clipboard access. The text is selectable, so nothing is lost.
      console.warn('[settings] copy failed', err);
    }
  }
</script>

<Button type="button" size="sm" {variant} onclick={copy}>
  <span class="inline-flex items-center">
    {#if copied === text}
      <Check class="mr-1.5 size-3.5" />
    {:else}
      <Copy class="mr-1.5 size-3.5" />
    {/if}
    {copied === text ? tUi('account.reveal.copied') : label}
  </span>
</Button>
