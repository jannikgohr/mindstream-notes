<script lang="ts">
  import type { Snippet } from 'svelte';

  interface Props {
    active: boolean;
    onclick: () => void;
    title?: string;
    /** Accessible name, when the visible text alone is not enough. */
    label?: string;
    children: Snippet;
  }

  let { active, onclick, title, label, children }: Props = $props();
</script>

<button
  type="button"
  class="filter-chip"
  class:active
  aria-pressed={active}
  aria-label={label}
  {title}
  {onclick}
>
  {@render children()}
</button>

<style>
  .filter-chip {
    display: inline-flex;
    flex: 0 0 auto;
    height: 1.625rem;
    align-items: center;
    gap: 0.25rem;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--card);
    color: var(--foreground);
    cursor: pointer;
    padding: 0 0.5rem;
    font-size: 0.6875rem;
    white-space: nowrap;
  }

  .filter-chip:hover {
    background: var(--accent);
    color: var(--accent-foreground);
  }

  .filter-chip:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }

  .filter-chip.active {
    border-color: color-mix(in srgb, var(--primary) 55%, var(--border));
    background: color-mix(in srgb, var(--primary) 16%, transparent);
    color: var(--foreground);
  }

  /* Opt-in: compact strips such as the kanban search keep their size. */
  @media (pointer: coarse) {
    :global(.filter-chips-touch) .filter-chip {
      height: 2.75rem;
      padding: 0 0.75rem;
      font-size: 0.8125rem;
    }
  }

  .filter-chip :global(svg) {
    width: 0.75rem;
    height: 0.75rem;
    flex: 0 0 auto;
  }
</style>
