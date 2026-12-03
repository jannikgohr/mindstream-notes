<script lang="ts">
  import { Plus, Star } from '@lucide/svelte';
  import NoteKindIcon from '$lib/components/NoteKindIcon.svelte';
  import FilterChip from '$lib/components/filter-chips/FilterChip.svelte';
  import FilterGroup from '$lib/components/filter-chips/FilterGroup.svelte';
  import FilterStrip from '$lib/components/filter-chips/FilterStrip.svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import type {
    EditedWithin,
    FilterOption,
    NoteSearchFilters
  } from './filters';

  const EDITED_WINDOWS: EditedWithin[] = ['day', 'week', 'month'];

  interface Props {
    filters: NoteSearchFilters;
    kinds: FilterOption[];
    hasTags: boolean;
    onChange: (patch: Partial<NoteSearchFilters>) => void;
    /** Starts a `tag:` word in the search field, which lists the tags. */
    onAddTag: () => void;
  }

  let { filters, kinds, hasTags, onChange, onAddTag }: Props = $props();

  function toggleKind(kind: string) {
    onChange({
      kinds: filters.kinds.includes(kind)
        ? filters.kinds.filter((k) => k !== kind)
        : [...filters.kinds, kind]
    });
  }

  // Chips take clicks without taking focus, so typing carries on.
  function keepInputFocus(e: MouseEvent) {
    if ((e.target as Element).closest('button')) e.preventDefault();
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="shrink-0 border-b border-border px-3 py-1.5"
  onmousedown={keepInputFocus}
>
  <FilterStrip label={tUi('search.filters')} wrap>
    {#if kinds.length > 1}
      <FilterGroup label={tUi('search.filter.type')}>
        {#each kinds as option (option.value)}
          <FilterChip
            active={filters.kinds.includes(option.value)}
            onclick={() => toggleKind(option.value)}
          >
            <NoteKindIcon kind={option.value} />
            {option.label}
          </FilterChip>
        {/each}
      </FilterGroup>
    {/if}
    <FilterGroup label={tUi('search.filter.edited')}>
      {#each EDITED_WINDOWS as span (span)}
        <FilterChip
          active={filters.editedWithin === span}
          onclick={() =>
            onChange({
              editedWithin: filters.editedWithin === span ? null : span
            })}
        >
          {tUi(`search.filter.edited.${span}`)}
        </FilterChip>
      {/each}
    </FilterGroup>
    <FilterChip
      active={filters.favouritesOnly}
      onclick={() => onChange({ favouritesOnly: !filters.favouritesOnly })}
    >
      <Star aria-hidden="true" />
      {tUi('search.filter.favourites')}
    </FilterChip>
    {#if hasTags}
      <FilterGroup label={tUi('search.filter.tags')}>
        <FilterChip active={false} onclick={onAddTag}>
          <Plus aria-hidden="true" />
          {tUi('search.filter.addTag')}
        </FilterChip>
      </FilterGroup>
    {/if}
  </FilterStrip>
</div>
