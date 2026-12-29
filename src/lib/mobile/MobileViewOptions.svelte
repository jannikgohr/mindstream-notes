<script lang="ts">
  /**
   * Sort and tag filter behind one toolbar button, opening a bottom sheet.
   * The button shows the sort order, with the number of filter tags on it.
   *
   * The button, not the sheet, keeps the tag filter control registered:
   * new notes take the filter's tags only while a control is on screen
   * (see tagsForNewNote), and the sheet is closed most of the time. A
   * tablet's hidden list is still mounted, so it passes `hidden`.
   */
  import { Dialog } from 'bits-ui';
  import { Check, X } from '@lucide/svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import SortGlyph from '$lib/components/SortGlyph.svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import { holdAppHeight, keyboardInset } from '$lib/layout/app-height';
  import {
    tUi,
    tUiCount,
    tUiFormat,
    type UiKey
  } from '$lib/settings/i18n.svelte';
  import { SORT_STRATEGIES, type SortDirection } from '$lib/sort';
  import { setSortDirection, setSortStrategy, ui } from '$lib/state.svelte';
  import {
    clearTagFilter,
    showTagFilterControl,
    tagFilter,
    tagFilterOptions,
    toggleTagFilter
  } from '$lib/stores/tag-filter.svelte';
  import { tagsInUse } from '$lib/stores/tree.svelte';
  import { notesUnread } from '$lib/sync/pull-progress.svelte';
  import { useNavOverlay } from './state.svelte';
  import { shortName } from '$lib/utils';

  let { hidden = false }: { hidden?: boolean } = $props();

  $effect(() => {
    if (!hidden) return showTagFilterControl();
  });

  let open = $state(false);
  let query = $state('');
  useNavOverlay(
    () => open,
    () => (open = false)
  );

  const count = $derived(tagFilter.tags.length);
  const label = $derived(
    count > 0
      ? `${tUi('viewOptions.label')}, ${tUiCount('tagFilter.active', count)}`
      : tUi('viewOptions.label')
  );

  // Selected tags stay listed after their last note loses them, so they can
  // still be unchecked.
  const options = $derived(
    tagFilterOptions([...tagsInUse(), ...tagFilter.tags])
  );
  const unread = $derived(notesUnread());
  const needle = $derived(query.trim().toLowerCase());
  const visible = $derived(
    needle
      ? options.filter((o) => o.path.toLowerCase().includes(needle))
      : options
  );

  const DIRECTIONS: { id: SortDirection; labelKey: UiKey }[] = [
    { id: 'asc', labelKey: 'sort.direction.asc' },
    { id: 'desc', labelKey: 'sort.direction.desc' }
  ];

  // The tag search raises the keyboard; edge-to-edge Android leaves the
  // layout viewport full height, so lift the sheet above it.
  let keyboardOffset = $state(0);
  $effect(() => {
    if (!open) return;
    const release = holdAppHeight();
    const sync = () => (keyboardOffset = keyboardInset());
    const vv = window.visualViewport;
    vv?.addEventListener('resize', sync);
    vv?.addEventListener('scroll', sync);
    return () => {
      vv?.removeEventListener('resize', sync);
      vv?.removeEventListener('scroll', sync);
      keyboardOffset = 0;
      query = '';
      release();
    };
  });

  const row =
    'flex min-h-12 w-full items-center gap-3 px-4 text-left text-sm transition-colors hover:bg-accent';
</script>

<button
  type="button"
  class="relative flex size-11 shrink-0 items-center justify-center rounded-md transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring {count >
  0
    ? 'bg-accent-brand/10 text-accent-brand'
    : 'text-muted-foreground hover:bg-accent hover:text-foreground'}"
  onclick={() => (open = true)}
  aria-label={label}
  aria-haspopup="dialog"
  use:tooltip={label}
>
  <SortGlyph
    strategy={ui.sortStrategy}
    direction={ui.sortDirection}
    class="size-4"
  />
  {#if count > 0}
    <span
      class="absolute right-0.5 top-0.5 grid h-4 min-w-4 place-items-center rounded-full bg-accent-brand px-1 text-[10px] font-semibold leading-none text-accent-brand-foreground"
      aria-hidden="true">{count}</span
    >
  {/if}
</button>

<Dialog.Root bind:open>
  <Dialog.Portal>
    <Dialog.Overlay class="fixed inset-0 z-50 bg-scrim" />
    <!-- Opening focuses the sheet, not the search, so no keyboard pops up. -->
    <Dialog.Content
      onOpenAutoFocus={(e: Event) => e.preventDefault()}
      style="bottom: {keyboardOffset}px; max-height: calc(85dvh - {keyboardOffset}px);"
      class="mobile-sheet safe-bottom safe-x fixed inset-x-0 z-50 flex flex-col overflow-hidden rounded-t-2xl border border-border bg-surface-1 text-foreground shadow-overlay focus:outline-none"
    >
      <header
        class="flex h-12 shrink-0 items-center justify-between border-b border-border bg-surface-0 pl-5 pr-2"
      >
        <Dialog.Title class="truncate text-sm font-medium">
          {tUi('viewOptions.label')}
        </Dialog.Title>
        <Dialog.Close
          class="flex size-11 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          aria-label={tUi('close')}
        >
          <X class="size-5" />
        </Dialog.Close>
      </header>

      <div class="min-h-0 flex-1 overflow-y-auto overscroll-contain pb-2">
        <h3
          class="px-4 pb-1 pt-4 text-xs font-semibold uppercase tracking-wide text-muted-foreground"
        >
          {tUi('sort.label')}
        </h3>
        <div role="radiogroup" aria-label={tUi('sort.label')}>
          {#each SORT_STRATEGIES as option (option.id)}
            {@const checked = ui.sortStrategy === option.id}
            <button
              type="button"
              role="radio"
              aria-checked={checked}
              class={row}
              onclick={() => setSortStrategy(option.id)}
            >
              <span class="min-w-0 flex-1 truncate">{tUi(option.labelKey)}</span
              >
              {#if checked}<Check class="size-4 text-accent-brand" />{/if}
            </button>
          {/each}
        </div>
        <div
          class="mx-4 mt-2 grid grid-cols-2 gap-1 rounded-lg border border-border bg-surface-0 p-1"
          role="radiogroup"
          aria-label={tUi('sort.direction.label')}
        >
          {#each DIRECTIONS as option (option.id)}
            {@const checked = ui.sortDirection === option.id}
            <button
              type="button"
              role="radio"
              aria-checked={checked}
              class="h-10 rounded-md text-sm transition-colors {checked
                ? 'bg-accent-brand/10 font-medium text-accent-brand'
                : 'text-muted-foreground hover:bg-accent'}"
              onclick={() => setSortDirection(option.id)}
            >
              {tUi(option.labelKey)}
            </button>
          {/each}
        </div>

        <div class="flex items-center justify-between px-4 pb-1 pt-6">
          <h3
            class="text-xs font-semibold uppercase tracking-wide text-muted-foreground"
          >
            {tUi('tagFilter.label')}
          </h3>
          {#if count > 0}
            <button
              type="button"
              class="-my-2 h-11 rounded-md px-2 text-sm text-accent-brand hover:bg-accent"
              onclick={clearTagFilter}
            >
              {tUi('tagFilter.clear')}
            </button>
          {/if}
        </div>
        {#if options.length > 0}
          <div class="px-4 pb-1">
            <input
              bind:value={query}
              type="search"
              placeholder={tUi('tagFilter.search')}
              aria-label={tUi('tagFilter.search')}
              class="h-11 w-full rounded-md border border-input bg-background px-3 text-base placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            />
          </div>
        {/if}
        {#each visible as option (option.path)}
          {@const checked = tagFilter.tags.includes(option.path)}
          <button
            type="button"
            role="checkbox"
            aria-checked={checked}
            class={row}
            onclick={() => toggleTagFilter(option.path)}
          >
            {#if !needle}
              {#each { length: option.depth }, level (level)}
                <span
                  class="-ml-1 w-4 shrink-0 self-stretch border-l border-border"
                  aria-hidden="true"
                ></span>
              {/each}
            {/if}
            <span
              class="grid size-5 shrink-0 place-items-center rounded border {checked
                ? 'border-accent-brand bg-accent-brand text-accent-brand-foreground'
                : 'border-input'}"
            >
              {#if checked}<Check class="size-3.5" />{/if}
            </span>
            <span class="min-w-0 truncate font-mono"
              >{needle ? option.path : option.segment}</span
            >
          </button>
        {:else}
          {#if options.length === 0}
            <EmptyState
              class="px-4 py-3 text-sm"
              title={unread === null ? tUi('tagFilter.empty') : undefined}
              message={unread ?? tUi('tagFilter.empty.hint')}
            />
          {:else}
            <EmptyState
              class="px-4 py-3 text-sm"
              message={tUiFormat('search.suggest.noTags', {
                query: shortName(query.trim())
              })}
              actions={[
                { label: tUi('search.clear'), run: () => (query = '') }
              ]}
            />
          {/if}
        {/each}
      </div>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
