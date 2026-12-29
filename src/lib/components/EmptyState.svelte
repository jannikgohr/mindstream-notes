<script lang="ts">
  /** What a list shows with nothing in it: why, and the way on. */
  import { Button } from '$lib/components/ui/button';
  import { isMobile } from '$lib/platform';
  import { cn } from '$lib/utils';

  interface Props {
    title?: string;
    message?: string;
    actions?: { label: string; run: () => void }[];
    class?: string;
  }
  let { title, message, actions = [], class: className }: Props = $props();
</script>

<div
  class={cn(
    'flex flex-col items-center gap-3 text-center text-xs text-muted-foreground',
    className
  )}
>
  <div class="flex max-w-full flex-col gap-1">
    {#if title}<p class="font-medium text-foreground">{title}</p>{/if}
    {#if message}
      <p class="line-clamp-4 [overflow-wrap:anywhere]">{message}</p>
    {/if}
  </div>
  {#if actions.length > 0}
    <div class="flex flex-wrap justify-center gap-2">
      {#each actions as action (action.label)}
        <!-- A press keeps the focus in the search field above the list. -->
        <Button
          variant="outline"
          size="sm"
          class={isMobile() ? 'h-11 px-4 text-sm' : 'h-7 px-2 text-xs'}
          onmousedown={(e: MouseEvent) => e.preventDefault()}
          onclick={action.run}>{action.label}</Button
        >
      {/each}
    </div>
  {/if}
</div>
