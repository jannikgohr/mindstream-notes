<script lang="ts">
  /** A load that failed, in the place of what it would have shown. */
  import { Button } from '$lib/components/ui/button';
  import { isMobile } from '$lib/platform';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { cn } from '$lib/utils';

  interface Props {
    message: string;
    /** Left out where only a reload of the page can help. */
    onRetry?: () => void;
    /** The retry is running. */
    busy?: boolean;
    class?: string;
  }
  let { message, onRetry, busy = false, class: className }: Props = $props();
</script>

<div
  class={cn('flex flex-col items-start gap-2 text-xs', className)}
  role="alert"
>
  <p class="max-w-full text-destructive wrap-anywhere">{message}</p>
  {#if onRetry}
    <Button
      variant="outline"
      size="sm"
      class={isMobile() ? 'h-11 px-4 text-sm' : 'h-7 px-2 text-xs'}
      disabled={busy}
      onclick={onRetry}>{tUi('retry')}</Button
    >
  {/if}
</div>
