<script lang="ts">
  import type { Snippet } from 'svelte';

  let { label, children }: { label: string; children: Snippet } = $props();
</script>

<div class="filter-group" role="group" aria-label={label}>
  <span aria-hidden="true">{label}</span>
  {@render children()}
</div>

<style>
  .filter-group {
    display: inline-flex;
    flex: 0 0 auto;
    align-items: center;
    gap: 0.25rem;
  }

  .filter-group > span {
    color: var(--muted-foreground);
    font-size: 0.6875rem;
    font-weight: 600;
  }

  @media (pointer: coarse) {
    :global(.filter-chips-touch) .filter-group > span {
      font-size: 0.8125rem;
    }
  }
</style>
