<script lang="ts">
  import type { Snippet } from 'svelte';

  interface Props {
    label: string;
    /** Wrap onto more rows instead of scrolling sideways. */
    wrap?: boolean;
    children: Snippet;
  }

  let { label, wrap = false, children }: Props = $props();
</script>

<div class="filter-strip" class:wrap aria-label={label}>
  {@render children()}
</div>

<style>
  .filter-strip {
    display: flex;
    min-width: 0;
    align-items: center;
    gap: 0.5rem;
    overflow-x: auto;
    scrollbar-width: thin;
    scrollbar-color: oklch(from var(--foreground) l c h / 0.3) transparent;
  }

  .filter-strip.wrap {
    flex-wrap: wrap;
    row-gap: 0.375rem;
    overflow-x: visible;
  }

  .filter-strip::-webkit-scrollbar {
    width: 12px;
    height: 12px;
  }

  .filter-strip::-webkit-scrollbar-track {
    background: transparent;
  }

  .filter-strip::-webkit-scrollbar-thumb {
    background: oklch(from var(--foreground) l c h / 0.22);
    background-clip: content-box;
    border: 3px solid transparent;
    border-radius: 8px;
  }
</style>
