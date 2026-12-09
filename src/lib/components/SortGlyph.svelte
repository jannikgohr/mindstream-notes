<script lang="ts">
  /** The sort order as one icon: the field and its direction. */
  import {
    ArrowDown01,
    ArrowDown10,
    ArrowDownAZ,
    ArrowDownZA,
    CalendarPlus,
    Clock
  } from '@lucide/svelte';
  import type { SortDirection, SortStrategy } from '$lib/sort';

  let {
    strategy,
    direction,
    class: className = 'size-3.5'
  }: {
    strategy: SortStrategy;
    direction: SortDirection;
    class?: string;
  } = $props();
</script>

{#if strategy === 'alphabetical'}
  {#if direction === 'asc'}
    <ArrowDownAZ class={className} />
  {:else}
    <ArrowDownZA class={className} />
  {/if}
{:else}
  <span class="relative inline-flex">
    {#if direction === 'asc'}
      <ArrowDown01 class={className} />
    {:else}
      <ArrowDown10 class={className} />
    {/if}
    {#if strategy === 'modified'}
      <Clock
        class="absolute -bottom-1 -right-1 size-2.5 rounded-full bg-card"
      />
    {:else}
      <CalendarPlus
        class="absolute -bottom-1 -right-1 size-2.5 rounded-full bg-card"
      />
    {/if}
  </span>
{/if}
