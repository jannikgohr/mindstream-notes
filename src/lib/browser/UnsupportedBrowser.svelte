<script lang="ts">
  /**
   * In place of the app when the browser can't keep a vault: no secure
   * context, no OPFS or no Web Locks, as in some private windows and older
   * browsers. Nothing else on screen would work.
   */
  import { Download } from '@lucide/svelte';
  import { Button } from '$lib/components/ui/button';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { APP_LINKS } from './demo';
</script>

<main
  class="flex h-full items-center justify-center p-6"
  aria-labelledby="unsupported-browser-title"
>
  <div class="max-w-md space-y-4 text-center">
    <h1 id="unsupported-browser-title" class="text-xl font-semibold">
      {tUi('browser.unsupported.title')}
    </h1>
    <p class="text-sm text-muted-foreground">
      {tUi('browser.unsupported.body')}
    </p>
    <Button href={APP_LINKS.download} target="_blank" rel="noreferrer">
      <Download aria-hidden="true" />
      {tUi('browser.demo.download')}
    </Button>
  </div>
</main>
