<script lang="ts">
  /**
   * Account & Sync where no server hosts the page. The demo says where sync
   * is found instead: the app, or a server of one's own, which hosts this
   * same web app.
   */
  import { tUi } from '$lib/settings/i18n.svelte';
  import { DEMO_LINKS, isBrowserDemo } from './demo';

  let { class: className = '' }: { class?: string } = $props();
</script>

<div
  class="space-y-2 rounded-md border border-border bg-muted/40 p-3 text-sm {className}"
>
  {#if isBrowserDemo()}
    <p>{tUi('account.demoUnavailable')}</p>
    <p class="flex flex-wrap gap-x-4 gap-y-1">
      <a
        class="font-medium text-accent-brand underline-offset-2 hover:underline"
        href={DEMO_LINKS.download}
        target="_blank"
        rel="noreferrer">{tUi('browser.demo.download')}</a
      >
      <a
        class="font-medium text-accent-brand underline-offset-2 hover:underline"
        href={DEMO_LINKS.selfHosting}
        target="_blank"
        rel="noreferrer">{tUi('browser.demo.selfHost')}</a
      >
    </p>
  {:else}
    <p>{tUi('account.browserUnavailable')}</p>
  {/if}
</div>
