<script lang="ts">
  import { Hash } from '@lucide/svelte';
  import NoteKindIcon from '$lib/components/NoteKindIcon.svelte';
  import { tUi, formatNumber } from '$lib/settings/i18n.svelte';
  import type { FilterOption } from './filters';
  import type { FilterKey } from './query-tokens';

  interface Props {
    filterKey: FilterKey;
    typed: string;
    options: FilterOption[];
    /** More options match than are listed. */
    truncated: boolean;
    selectedIndex: number;
    onPick: (option: FilterOption) => void;
    onHover: (index: number) => void;
  }

  let {
    filterKey,
    typed,
    options,
    truncated,
    selectedIndex,
    onPick,
    onHover
  }: Props = $props();
</script>

<div class="flex items-center justify-between px-3 pb-1 pt-3">
  <h3
    class="text-[11px] font-medium uppercase tracking-wider text-muted-foreground"
  >
    {tUi(filterKey === 'tag' ? 'search.suggest.tags' : 'search.suggest.types')}
  </h3>
  {#if options.length > 0}
    <span class="hidden text-xs text-muted-foreground sm:inline">
      <kbd
        class="rounded border border-border bg-muted px-1 font-sans text-[10px]"
        >Tab</kbd
      >
      {tUi('search.suggest.complete')}
    </span>
  {/if}
</div>

{#if options.length === 0}
  <p class="px-4 py-6 text-center text-sm text-muted-foreground">
    {tUi(
      filterKey === 'tag' ? 'search.suggest.noTags' : 'search.suggest.noTypes'
    ).replace('{query}', typed)}
  </p>
{:else}
  <ul class="flex flex-col py-1" role="listbox">
    {#each options as option, i (option.value)}
      {@const isActive = i === selectedIndex}
      <li role="option" aria-selected={isActive}>
        <button
          type="button"
          data-suggestion-index={i}
          tabindex="-1"
          onmousedown={(e) => e.preventDefault()}
          onmouseenter={() => onHover(i)}
          onclick={() => onPick(option)}
          class="flex h-8 w-full items-center gap-2 border-l-2 px-3 text-left text-sm transition-colors {isActive
            ? 'border-accent-brand bg-accent-brand/10'
            : 'border-transparent hover:bg-accent/60'}"
        >
          {#if option.key === 'type'}
            <NoteKindIcon kind={option.value} class="size-4 shrink-0" />
            <span class="min-w-0 flex-1 truncate">{option.label}</span>
          {:else}
            <Hash class="size-3.5 shrink-0 text-muted-foreground" />
            <span class="min-w-0 flex-1 truncate font-mono text-[13px]"
              >{option.value}</span
            >
          {/if}
          <span class="shrink-0 text-xs tabular-nums text-muted-foreground"
            >{formatNumber(option.count)}</span
          >
        </button>
      </li>
    {/each}
  </ul>
  {#if truncated}
    <p class="px-3 pb-2 text-xs text-muted-foreground">
      {tUi('search.suggest.more')}
    </p>
  {/if}
{/if}
