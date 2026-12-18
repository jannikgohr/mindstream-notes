<script lang="ts">
  /** A vault's account and note count, as its summary last recorded them. */
  import { Cloud, FileText, HardDrive } from '@lucide/svelte';
  import type { VaultSummary } from '$lib/api/vault-summary';
  import { i18n, tUi, tUiFormat } from '$lib/settings/i18n.svelte';

  let {
    summary,
    iconClass = 'size-3.5'
  }: { summary: VaultSummary | undefined; iconClass?: string } = $props();

  function host(url: string) {
    try {
      return new URL(url).host || url;
    } catch {
      return url;
    }
  }

  const notes = $derived(
    summary &&
      tUiFormat(
        summary.notes === 1
          ? 'vault.preview.notes.one'
          : 'vault.preview.notes.other',
        { count: new Intl.NumberFormat(i18n.language).format(summary.notes) }
      )
  );
</script>

{#if summary}
  <p class="flex min-w-0 items-center gap-2 text-muted-foreground">
    {#if summary.sync}
      <Cloud class="{iconClass} shrink-0" aria-hidden="true" />
      <span class="min-w-0 [overflow-wrap:anywhere]">
        {tUiFormat('vault.preview.synced', {
          server: host(summary.sync.server_url),
          username: summary.sync.username
        })}
      </span>
    {:else}
      <HardDrive class="{iconClass} shrink-0" aria-hidden="true" />
      <span>{tUi('vault.preview.local')}</span>
    {/if}
  </p>
  <p class="flex items-center gap-2 text-muted-foreground">
    <FileText class="{iconClass} shrink-0" aria-hidden="true" />
    <span>{notes}</span>
  </p>
{:else}
  <p class="text-muted-foreground">{tUi('vault.preview.unknown')}</p>
{/if}
