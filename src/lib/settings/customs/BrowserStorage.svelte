<script lang="ts">
  /**
   * Settings → Data in a browser: whether the browser may clear this site's
   * data, the vault included, when the device runs low on space, and the way
   * to ask it not to.
   */
  import { Button } from '$lib/components/ui/button';
  import {
    refreshStoragePersistence,
    requestStoragePersistence,
    storagePersistence
  } from '$lib/browser/storage-persistence.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { isBrowserDemo } from '$lib/browser/demo';

  let busy = $state(false);
  void refreshStoragePersistence();

  function megabytes(bytes: number): string {
    return String(Math.max(1, Math.round(bytes / 1_000_000)));
  }

  async function ask() {
    busy = true;
    try {
      await requestStoragePersistence();
    } finally {
      busy = false;
    }
  }
</script>

<div class="mt-2 space-y-3" data-testid="browser-storage">
  <div class="flex items-center justify-between gap-3">
    <span class="text-sm" data-state={storagePersistence.state}>
      {tUi(
        storagePersistence.state === 'persistent'
          ? 'data.browserStorage.persistent'
          : storagePersistence.state === 'temporary'
            ? 'data.browserStorage.temporary'
            : 'data.browserStorage.unknown'
      )}
    </span>
    {#if storagePersistence.state === 'temporary' && !isBrowserDemo()}
      <Button
        variant="outline"
        size="sm"
        disabled={busy}
        onclick={() => void ask()}
      >
        {tUi('data.browserStorage.keep')}
      </Button>
    {/if}
  </div>
  {#if isBrowserDemo()}
    <p class="text-xs text-muted-foreground">
      {tUi('data.browserStorage.demo')}
    </p>
  {/if}
  {#if storagePersistence.usage !== undefined && storagePersistence.quota}
    <p class="text-xs text-muted-foreground">
      {tUi('data.browserStorage.usage')
        .replace('{used}', megabytes(storagePersistence.usage))
        .replace('{quota}', megabytes(storagePersistence.quota))}
    </p>
  {/if}
</div>
