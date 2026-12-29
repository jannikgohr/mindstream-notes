<script lang="ts">
  /** What is wrong with a field, or why a form was refused. */
  import type { Snippet } from 'svelte';
  import type { HTMLAttributes } from 'svelte/elements';
  import { CircleAlert } from '@lucide/svelte';
  import { cn } from '$lib/utils';

  let {
    class: className,
    children,
    ...rest
  }: HTMLAttributes<HTMLElement> & { children: Snippet } = $props();
</script>

<span
  role="alert"
  class={cn('flex items-start gap-1.5 text-xs text-destructive', className)}
  {...rest}
>
  <CircleAlert class="mt-px size-3.5 shrink-0" aria-hidden="true" /><span
    class="min-w-0 [overflow-wrap:anywhere]">{@render children()}</span
  >
</span>
