<script lang="ts">
  /**
   * Current-folder breadcrumb. Each segment is tappable to drill back
   * out — the trailing segment is rendered as plain text since you
   * can't navigate "to where you already are". The root segment carries
   * the active view's icon so the breadcrumb matches the bottom nav.
   *
   * Lives at the top of the note-view section (no bg-card chrome, no
   * outlined pill) so it reads as inline breadcrumb text floating over
   * the note background, with the sort + display toolbar immediately
   * below it.
   */
  import { ChevronRight, Home, Share2, Star, Trash2 } from '@lucide/svelte';
  import { tree } from '$lib/stores/tree.svelte';
  import type { Collection } from '$lib/api';
  import type { IconComponent } from '$lib/settings/icons';
  import { tUi } from '$lib/settings/i18n.svelte';
  import {
    mobileState,
    setCurrentFolder,
    type MobileView
  } from './state.svelte';

  interface Segment {
    id: string | null;
    label: string;
  }

  function rootLabel(view: MobileView): string {
    return tUi(`breadcrumb.root.${view}`);
  }

  const rootIcon = $derived.by<IconComponent>(() => {
    switch (mobileState.view) {
      case 'shared':
        return Share2 as unknown as IconComponent;
      case 'favourite':
        return Star as unknown as IconComponent;
      case 'trash':
        return Trash2 as unknown as IconComponent;
      default:
        return Home as unknown as IconComponent;
    }
  });

  const segments = $derived.by<Segment[]>(() => {
    const out: Segment[] = [{ id: null, label: rootLabel(mobileState.view) }];

    let id = mobileState.currentFolderId;
    const chain: Collection[] = [];
    const seen = new Set<string>();
    while (id && !seen.has(id)) {
      seen.add(id);
      const c = tree.collectionsById[id];
      if (!c) break;
      chain.unshift(c);
      id = c.parent_collection_id;
    }
    // In the trash view the path starts at the trashed folder.
    const start =
      mobileState.view === 'trash'
        ? Math.max(
            0,
            chain.findIndex((c) => c.trashed)
          )
        : 0;
    for (const c of chain.slice(start)) {
      out.push({ id: c.id, label: c.name });
    }
    return out;
  });

  let chip: HTMLDivElement | undefined = $state();
  const pathKey = $derived(segments.map((s) => s.id).join('/'));

  // A path too long even with ancestors squeezed scrolls; keep the current
  // folder in view rather than the root. Keyed on the path, so a tree reload
  // does not yank a chip the user scrolled.
  $effect(() => {
    void pathKey;
    if (chip) chip.scrollLeft = chip.scrollWidth;
  });
</script>

<!-- The path sits in one chip whose edge lines up with the rows' hover
     background below, so the list and its location read as one column. Only
     ancestors shrink, so the current folder stays whole; once they are at
     their minimum the chip scrolls, kept at its end. -->
<nav class="flex min-w-0 flex-1" aria-label={tUi('breadcrumb.label')}>
  <div
    bind:this={chip}
    class="scrollbar-none inline-flex h-11 min-w-0 max-w-full items-center gap-0.5 overflow-x-auto rounded-full border border-border bg-surface-3 pl-3 pr-3.5 text-sm text-muted-foreground shadow-raised"
  >
    {#each segments as seg, i (i)}
      {@const isLast = i === segments.length - 1}
      {@const isRoot = i === 0}
      {@const RootIcon = rootIcon}
      {#if i > 0}
        <ChevronRight class="size-3 shrink-0 opacity-50" />
      {/if}
      <!-- The last segment's <span> and the ancestors' <button>s share box
           chrome, so a segment does not shift when it turns from current into
           an ancestor. `truncate` lives on the inner text only, so the icon
           is never clipped. -->
      {#if isLast}
        <span
          class="flex min-w-0 max-w-full shrink-0 items-center gap-1.5 h-11 rounded-full font-medium text-foreground {isRoot
            ? 'pr-0.5'
            : 'px-1'}"
          aria-current="page"
        >
          {#if isRoot}
            <RootIcon class="size-3.5 shrink-0" aria-hidden="true" />
          {/if}
          <span class="max-w-40 truncate">{seg.label}</span>
        </span>
      {:else}
        <button
          type="button"
          class="flex items-center gap-1.5 h-11 rounded-full hover:text-foreground {isRoot
            ? 'min-w-5.5 pr-0.5'
            : 'min-w-10 px-1'}"
          onclick={() => setCurrentFolder(seg.id)}
        >
          {#if isRoot}
            <RootIcon class="size-3.5 shrink-0" aria-hidden="true" />
          {/if}
          <span class="max-w-28 truncate">{seg.label}</span>
        </button>
      {/if}
    {/each}
  </div>
</nav>
