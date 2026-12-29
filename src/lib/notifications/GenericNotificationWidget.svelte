<script lang="ts">
  import { Loader2, X } from '@lucide/svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import CopyDetailsButton from '$lib/components/CopyDetailsButton.svelte';
  import { Button } from '$lib/components/ui/button';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { dismissNotification, openNotification } from './store.svelte';
  import type { AppNotification } from './types';

  interface GenericData {
    title?: string;
    message?: string;
  }

  interface Props {
    notification: AppNotification<GenericData>;
    onClose?: () => void;
    /** On the account page, where the problem stays listed. */
    onAccountPage?: boolean;
  }

  let { notification, onClose, onAccountPage = false }: Props = $props();

  const action = $derived(
    onAccountPage && notification.opensAccount ? undefined : notification.action
  );

  let busy = $state(false);
  let failedAgain = $state(false);

  async function handleOpen() {
    if (busy) return;
    busy = true;
    try {
      await openNotification(notification.id);
    } finally {
      busy = false;
    }
    // What a retry settles takes its notice, and this card, away.
    if (notification.retry) failedAgain = true;
    else onClose?.();
  }
</script>

{#snippet text()}
  <!-- A title or message can hold a name someone else chose, a folder's or
       a server's address, and one without a space in it must not run out of
       the panel. -->
  <span class="block text-sm font-medium break-words">
    {notification.data.title ?? 'Notification'}
  </span>
  {#if notification.data.message}
    <span class="mt-0.5 block text-xs text-muted-foreground break-words">
      {notification.data.message}
    </span>
  {/if}
{/snippet}

<div
  class="flex items-start gap-1 rounded-md {notification.onOpen &&
  !notification.action
    ? 'hover:bg-accent'
    : ''}"
>
  {#if notification.onOpen && !notification.action}
    <button
      type="button"
      class="block min-w-0 flex-1 rounded-md px-3 py-2 text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      onclick={handleOpen}
    >
      {@render text()}
    </button>
  {:else}
    <div class="min-w-0 flex-1 px-3 py-2">
      {@render text()}
      {#if action || notification.problem}
        <div class="mt-2 flex flex-wrap items-center gap-2">
          {#if action}
            <Button
              class="h-7 px-2 text-xs"
              size="sm"
              variant="outline"
              disabled={busy}
              onclick={handleOpen}
            >
              {#if busy}
                <Loader2 class="animate-spin" />
              {/if}
              {action}
            </Button>
          {/if}
          {#if notification.problem}
            <CopyDetailsButton
              class="h-7 px-2 text-xs"
              problem={{
                ...notification.problem,
                message: `${notification.data.title ?? ''}\n${notification.data.message ?? ''}`
              }}
            />
          {/if}
        </div>
        {#if failedAgain && !busy}
          <p role="status" class="mt-1.5 text-xs text-muted-foreground">
            {tUi('notifications.action.failedAgain')}
          </p>
        {/if}
      {/if}
    </div>
  {/if}
  {#if !onAccountPage}
    <button
      type="button"
      class="mr-1 mt-1.5 shrink-0 rounded-md p-1 text-muted-foreground transition-colors hover:bg-background hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      use:tooltip={tUi('notifications.dismiss')}
      aria-label={tUi('notifications.dismiss')}
      onclick={() => dismissNotification(notification.id)}
    >
      <X class="size-3.5" />
    </button>
  {/if}
</div>
