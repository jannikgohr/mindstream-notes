<script lang="ts">
  import { X } from '@lucide/svelte';
  import { tooltip } from '$lib/actions/tooltip';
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
  }

  let { notification, onClose }: Props = $props();

  async function handleOpen() {
    await openNotification(notification.id);
    onClose?.();
  }
</script>

<div class="flex items-start gap-1 rounded-md hover:bg-accent">
  <button
    type="button"
    class="block min-w-0 flex-1 rounded-md px-3 py-2 text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    onclick={handleOpen}
  >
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
  </button>
  <button
    type="button"
    class="mr-1 mt-1.5 shrink-0 rounded-md p-1 text-muted-foreground transition-colors hover:bg-background hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    use:tooltip={tUi('notifications.dismiss')}
    aria-label={tUi('notifications.dismiss')}
    onclick={() => dismissNotification(notification.id)}
  >
    <X class="size-3.5" />
  </button>
</div>
