<script lang="ts">
  /** Where programs find the local API, and whether it answers there. */
  import { Check, Copy } from '@lucide/svelte';
  import { localApiAnswers } from '$lib/api/local-api';
  import { Button } from '$lib/components/ui/button';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import { getSettingValue } from '../store.svelte';

  const CHECK_MS = 3_000;

  const port = $derived(Number(getSettingValue('api.port')));
  const address = $derived(`http://127.0.0.1:${port}`);
  let answers = $state<boolean | null>(null);
  let copied = $state(false);

  $effect(() => {
    const checked = port;
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    answers = null;
    copied = false;
    async function check() {
      const found = await localApiAnswers(checked).catch(() => false);
      if (stopped) return;
      answers = found;
      timer = setTimeout(() => void check(), CHECK_MS);
    }
    // The setting was saved a moment ago, and the API follows it.
    timer = setTimeout(() => void check(), 500);
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  });

  async function copy() {
    try {
      await navigator.clipboard.writeText(address);
      copied = true;
    } catch (err) {
      console.warn('[settings] could not copy the API address', err);
    }
  }
</script>

<div class="grid gap-1" data-testid="api-address" data-answers={answers}>
  <div class="flex flex-wrap items-center gap-2">
    <code
      class="select-all rounded-md border border-border bg-muted/40 px-2 py-1 font-mono text-xs"
      >{address}</code
    >
    <Button size="sm" variant="ghost" onclick={copy}>
      <span class="inline-flex items-center">
        {#if copied}
          <Check class="mr-1.5 size-3.5" />
        {:else}
          <Copy class="mr-1.5 size-3.5" />
        {/if}
        {tUi(copied ? 'account.reveal.copied' : 'account.reveal.copy')}
      </span>
    </Button>
  </div>
  <p class="text-xs text-muted-foreground" role="status">
    {#if answers === null}
      {tUi('api.address.checking')}
    {:else if answers}
      {tUi('api.address.answers')}
    {:else}
      {tUiFormat('api.address.silent', { port: String(port) })}
    {/if}
  </p>
</div>
