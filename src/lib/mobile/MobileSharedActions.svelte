<script lang="ts">
  /**
   * The Shared tab's actions, where Home has the create bar and in the same
   * place: a new shared folder as the main button, joining by link beside it.
   * Sharing needs an account, so signed out it offers sign-in instead.
   */
  import { FolderPlus, Link, LogIn } from '@lucide/svelte';
  import { authSession } from '$lib/api/auth.svelte';
  import { openJoinLinkDialog } from '$lib/components/join-link-dialog.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { openSettings } from '$lib/settings/store.svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import { startCreate } from './create.svelte';
</script>

<div class="pointer-events-none absolute inset-0 z-40">
  <div
    class="pointer-events-none absolute inset-x-4 bottom-4 flex items-center justify-end gap-2"
  >
    {#if authSession.current}
      <div
        class="pointer-events-auto flex h-12 shrink-0 items-center rounded-full border border-border bg-surface-2 px-0.5 shadow-raised"
      >
        <button
          type="button"
          class="grid size-11 shrink-0 place-items-center rounded-full text-muted-foreground hover:bg-accent hover:text-foreground"
          aria-label={tUi('sharing.menu.joinByLink')}
          use:tooltip={tUi('sharing.menu.joinByLink')}
          onclick={() => openJoinLinkDialog()}
        >
          <Link class="size-[18px]" />
        </button>
      </div>
      {@render main(tUi('sharing.newFolder.action'), FolderPlus, () =>
        startCreate('folder', null, { share: true })
      )}
    {:else}
      {@render main(tUi('sharing.signInToShare'), LogIn, () =>
        openSettings('account')
      )}
    {/if}
  </div>
</div>

{#snippet main(label: string, Icon: typeof LogIn, onclick: () => void)}
  <button
    type="button"
    class="pointer-events-auto flex h-12 min-w-0 shrink-0 items-center gap-2 rounded-full bg-accent-brand px-5 text-sm font-medium text-accent-brand-foreground shadow-overlay hover:bg-accent-brand/90"
    {onclick}
  >
    <Icon class="size-4 shrink-0" />
    <span class="max-w-52 truncate">{label}</span>
  </button>
{/snippet}
