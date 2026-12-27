<script lang="ts" module>
  export interface TagNode {
    segment: string;
    fullPath: string;
    /** True when this exact path is a tag in use (vs. a synthesized
     *  intermediate that only exists because some descendant exists). */
    exists: boolean;
    children: TagNode[];
  }
</script>

<script lang="ts">
  /** The tags to pick from. Its own component, mounted with the picker, so a
   *  closed picker lists nothing and an opened one starts at the top. */
  import type { Snippet } from 'svelte';
  import { ChevronRight } from '@lucide/svelte';
  import { tUi } from '$lib/settings/i18n.svelte';
  import { tooltip } from '$lib/actions/tooltip';
  import { rowWindow } from './row-window.svelte';

  interface Props {
    nodes: TagNode[];
    query: string;
    noteTags: string[];
    /** With a query every tag is open and none can be closed. */
    queryActive: boolean;
    isExpanded: (path: string) => boolean;
    onToggle: (path: string) => void;
    onPick: (path: string) => void;
    /** Goes below the last tag. */
    children: Snippet;
  }
  let {
    nodes,
    query,
    noteTags,
    queryActive,
    isExpanded,
    onToggle,
    onPick,
    children
  }: Props = $props();

  interface TagRow {
    id: string;
    node: TagNode;
    depth: number;
  }

  let listEl: HTMLDivElement | null = $state(null);

  const rows = $derived.by(() => {
    const out: TagRow[] = [];
    const walk = (level: TagNode[], depth: number) => {
      for (const node of level) {
        out.push({ id: node.fullPath, node, depth });
        if (isExpanded(node.fullPath)) walk(node.children, depth + 1);
      }
    };
    walk(nodes, 0);
    return out;
  });
  const rowKeys = $derived({
    keys: rows.map((row) => row.id),
    ends: rows.map((_, i) => i + 1),
    indexOf: new Map(rows.map((row, i) => [row.id, i]))
  });
  const pickable = (node: TagNode) =>
    node.exists && !noteTags.includes(node.fullPath);
  const canToggle = (node: TagNode) => node.children.length > 0 && !queryActive;
  const takesFocus = ({ node }: TagRow) => pickable(node) || canToggle(node);
  const drawnRows = rowWindow({
    scroller: () => listEl,
    rows: () => rowKeys,
    view: () => query,
    // Where Tab enters the list, from either side.
    keep: () => [rows.find(takesFocus)?.id, rows.findLast(takesFocus)?.id]
  });
</script>

<div bind:this={listEl} class="max-h-60 overflow-y-auto py-1">
  {#each drawnRows.drawn(rows) as item ('kind' in item ? `gap:${item.id}` : `tag:${item.id}`)}
    {#if 'kind' in item}
      <div role="presentation" style="height: {item.height}px"></div>
    {:else}
      {@render tagRow(item)}
    {/if}
  {/each}
  {@render children()}
</div>

{#snippet tagRow({ id, node, depth }: TagRow)}
  {@const onNote = noteTags.includes(node.fullPath)}
  {@const hasChildren = node.children.length > 0}
  {@const clickable = pickable(node)}
  <!-- Every row has to be this high, see rowWindow. -->
  <div class="flex h-6 items-center gap-0.5 text-xs" data-row={id}>
    <button
      type="button"
      class="flex h-6 w-5 shrink-0 items-center justify-center text-muted-foreground transition-colors hover:text-foreground disabled:opacity-0"
      disabled={!canToggle(node)}
      style="margin-left: {depth * 12}px"
      aria-label={isExpanded(node.fullPath)
        ? tUi('tags.collapse')
        : tUi('tags.expand')}
      onclick={() => onToggle(node.fullPath)}
    >
      {#if hasChildren}
        <ChevronRight
          class="h-3 w-3 transition-transform {isExpanded(node.fullPath)
            ? 'rotate-90'
            : ''}"
        />
      {/if}
    </button>
    <!-- A disabled button gets no hover, so its wrapper carries the tooltip. -->
    <div
      class="flex min-w-0 flex-1"
      use:tooltip={clickable ? null : node.fullPath}
    >
      <button
        type="button"
        class="flex h-6 min-w-0 flex-1 items-center truncate rounded-sm px-2 text-left font-mono leading-none transition-colors hover:bg-accent hover:text-accent-foreground disabled:pointer-events-none"
        disabled={!clickable}
        use:tooltip={clickable ? node.fullPath : null}
        onclick={() => onPick(node.fullPath)}
      >
        <span
          class="truncate leading-normal {onNote
            ? 'text-muted-foreground line-through'
            : !node.exists
              ? 'text-muted-foreground'
              : ''}"
        >
          {node.segment}
        </span>
        {#if onNote}
          <span
            class="ml-2 shrink-0 text-[10px] uppercase tracking-wide text-muted-foreground"
          >
            {tUi('tags.onNote')}
          </span>
        {/if}
      </button>
    </div>
  </div>
{/snippet}
