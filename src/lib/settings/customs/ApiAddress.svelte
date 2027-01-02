<script lang="ts">
  /** Where programs find the local API, and whether it answers there. */
  import CopyButton from '$lib/account/CopyButton.svelte';
  import { localApiAnswers } from '$lib/api/local-api';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import { getSettingValue } from '../store.svelte';

  const CHECK_MS = 3_000;

  const port = $derived(Number(getSettingValue('api.port')));
  const address = $derived(`http://127.0.0.1:${port}`);
  let answers = $state<boolean | null>(null);

  $effect(() => {
    const checked = port;
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    answers = null;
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
</script>

<div class="grid gap-1" data-testid="api-address" data-answers={answers}>
  <div class="flex flex-wrap items-center gap-2">
    <code
      class="select-all rounded-md border border-border bg-muted/40 px-2 py-1 font-mono text-xs"
      >{address}</code
    >
    <CopyButton text={address} />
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
