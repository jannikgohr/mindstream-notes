<script lang="ts">
  import { isMobile } from '$lib/platform';
  import { tUi, tUiCount } from '$lib/settings/i18n.svelte';
  import { openSettings, settingsDialog } from '$lib/settings/store.svelte';
  import { trashNotice } from './notice.svelte';
  import { answerTrashNotice } from './retention.svelte';

  // Above the tab bar, whose Trash tab the notice sends people to.
  const mobile = isMobile();
</script>

{#if trashNotice.days !== null && !settingsDialog.open}
  <div
    role="alert"
    class="fixed left-4 z-300 flex w-[min(26rem,calc(100vw-2rem))] flex-col gap-3 rounded-lg border border-border bg-popover p-4 text-sm text-popover-foreground shadow-lg {mobile
      ? 'bottom-[calc(env(safe-area-inset-bottom)+5.5rem)]'
      : 'bottom-4'}"
  >
    <p>
      {tUiCount(
        trashNotice.account ? 'trash.accountNotice' : 'browser.trashNotice',
        trashNotice.days
      )}
    </p>
    <div class="flex flex-wrap justify-end gap-2">
      <button
        class="rounded border border-border px-2 py-1 hover:bg-accent"
        onclick={() => openSettings('data')}
      >
        {tUi('browser.trashNotice.setting')}
      </button>
      <button
        class="rounded border border-border px-2 py-1 hover:bg-accent"
        onclick={answerTrashNotice}
      >
        {tUi('dialog.ok')}
      </button>
    </div>
  </div>
{/if}
