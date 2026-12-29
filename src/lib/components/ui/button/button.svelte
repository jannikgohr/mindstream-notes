<script lang="ts">
  /**
   * Minimal port of the shadcn-svelte Button. Renders an <a> if href is set,
   * otherwise a <button>. Use the shadcn CLI to overwrite this with the full
   * component when you want icon variants, etc.
   *
   * Variants and types live in ./button-variants.ts so plain `tsc`
   * (which only sees the default export of a `.svelte` file via the
   * ambient shim) can still resolve them.
   */
  import { Loader2 } from '@lucide/svelte';
  import { cn } from '$lib/utils';
  import { tooltip } from '$lib/actions/tooltip';
  import { buttonVariants, type ButtonProps } from './button-variants';

  let {
    class: className,
    variant = 'default',
    size = 'default',
    ref = $bindable(null),
    href = undefined,
    type = 'button',
    title = undefined,
    busy = undefined,
    busyLabel = undefined,
    children,
    ...restProps
  }: ButtonProps = $props();
</script>

{#snippet label()}
  {#if busy === undefined}
    {@render children?.()}
  {:else}
    <span
      class={cn('inline-flex items-center gap-[inherit]', busy && 'opacity-0')}
    >
      {@render children?.()}
    </span>
    {#if busy}
      <span class="absolute inset-0 grid place-items-center">
        <Loader2 class="animate-spin" aria-hidden="true" />
      </span>
    {/if}
  {/if}
{/snippet}

{#if href}
  <a
    bind:this={ref}
    use:tooltip={title}
    class={cn(buttonVariants({ variant, size }), className)}
    {href}
    {...restProps}
  >
    {@render label()}
  </a>
{:else}
  <button
    bind:this={ref}
    use:tooltip={title}
    class={cn(
      buttonVariants({ variant, size }),
      busy !== undefined && 'relative',
      className
    )}
    {type}
    {...restProps}
    aria-busy={busy ?? restProps['aria-busy']}
    aria-label={(busy && busyLabel) || restProps['aria-label']}
  >
    {@render label()}
  </button>
{/if}
