<script lang="ts">
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  /**
   * Folder picker rendered as a full-bleed bottom sheet, from the list in
   * $lib/stores/move-destinations: the top of Home, then each folder under
   * its parent. Folders that contain other folders get a chevron toggle;
   * leaf folders show a fixed-width spacer so all rows align. Tapping the
   * body of any folder picks it as the destination — the chevron is the
   * only opt-in for expand/collapse.
   *
   * A destination that can't take the items, or holds them already, is
   * disabled with the reason. A phone can't hover, so the reason shows
   * under the folder's name.
   */
  import {
    ChevronRight,
    FolderClosed,
    FolderOpen,
    FolderRoot,
    X
  } from '@lucide/svelte';
  import { Button } from '$lib/components/ui/button';
  import type { TreeItemRef } from '$lib/api';
  import { tree } from '$lib/stores/tree.svelte';
  import { moveRefusalMessage } from '$lib/stores/move-rules';
  import {
    moveDestinations,
    type DestinationRefusal,
    type MoveDestination
  } from '$lib/stores/move-destinations';
  import { useNavOverlay, type MobileBatchItem } from './state.svelte';
  import { tooltip } from '$lib/actions/tooltip';

  export type MoveTarget =
    | {
        kind: 'note' | 'folder';
        id: string;
        /** Current parent of the item; the picker opens with it expanded. */
        currentParent: string | null;
      }
    | {
        kind: 'batch';
        items: MobileBatchItem[];
        currentParent: null;
      };

  interface Props {
    target: MoveTarget;
    onPick: (destination: string | null) => void;
    onClose: () => void;
  }
  let { target, onPick, onClose }: Props = $props();
  useNavOverlay(
    () => true,
    () => onClose()
  );
  const uid = $props.id();

  const items = $derived<TreeItemRef[]>(
    target.kind === 'batch'
      ? target.items
      : [{ kind: target.kind, id: target.id }]
  );
  const destinations = $derived(
    moveDestinations(items, tree.notesById, tree.collectionsById)
  );

  /**
   * Per-folder open/closed state. Initialised to expand the chain
   * leading to the current parent so the user can immediately see
   * where the item lives now. The synthetic "root" key is always
   * considered open and isn't stored here.
   */
  function initialExpanded(): Record<string, boolean> {
    const out: Record<string, boolean> = {};
    let id = target.currentParent;
    while (id) {
      out[id] = true;
      const parent = tree.collectionsById[id]?.parent_collection_id ?? null;
      id = parent;
    }
    return out;
  }
  let expanded = $state<Record<string, boolean>>(initialExpanded());

  function toggle(id: string) {
    expanded[id] = !expanded[id];
  }

  /** The destinations whose folders above them are all open. */
  const rows = $derived.by(() => {
    const out: MoveDestination[] = [];
    let closedDepth = Infinity;
    for (const d of destinations) {
      if (d.depth > closedDepth) continue;
      closedDepth = Infinity;
      out.push(d);
      if (d.id !== null && d.hasChildren && !expanded[d.id]) {
        closedDepth = d.depth;
      }
    }
    return out;
  });

  function reasonText(refusal: DestinationRefusal | null): string | null {
    if (!refusal) return null;
    return refusal === 'already_here'
      ? tUi('mobile.moveTo.alreadyHere')
      : moveRefusalMessage(refusal);
  }

  function pick(destination: string | null) {
    onPick(destination);
    onClose();
  }
</script>

<button
  type="button"
  aria-label={tUi('mobile.moveTo.close')}
  class="fixed inset-0 z-40 bg-scrim"
  onclick={onClose}
></button>

<div
  class="mobile-sheet safe-bottom safe-x fixed inset-x-0 bottom-0 z-50 flex max-h-[80vh] flex-col rounded-t-xl border border-border bg-card shadow-2xl"
  role="dialog"
  aria-modal="true"
  aria-label={tUi('mobile.moveTo.title')}
>
  <header
    class="flex h-12 shrink-0 items-center justify-between border-b border-border px-3"
  >
    <span class="text-sm font-semibold">{tUi('mobile.menu.moveTo')}</span>
    <Button
      variant="ghost"
      size="icon"
      onclick={onClose}
      title={tUi('close')}
      aria-label={tUi('close')}
    >
      <X class="size-5" />
    </Button>
  </header>

  <div
    class="flex-1 overflow-y-auto py-2"
    role="tree"
    aria-label={tUi('mobile.moveTo.folders')}
  >
    {#each rows as d (d.id ?? '')}
      {@render row({
        id: d.id,
        name: d.id === null ? tUi('metadata.folder.root') : d.name,
        depth: d.depth,
        hasChildren: d.hasChildren,
        isRoot: d.id === null,
        open: d.id === null || expanded[d.id] === true,
        reason: reasonText(d.refusal)
      })}
    {/each}
  </div>
</div>

{#snippet row(args: {
  id: string | null;
  name: string;
  depth: number;
  hasChildren: boolean;
  isRoot: boolean;
  open: boolean;
  reason: string | null;
})}
  {@const reason = args.reason}
  {@const isDisabled = reason !== null}
  {@const reasonId = `${uid}-${args.id ?? 'root'}-reason`}
  {@const dim = isDisabled ? 'opacity-50' : ''}
  {@const iconClass = `mt-0.5 size-4 shrink-0 text-muted-foreground ${dim}`}
  <div
    class="flex w-full items-stretch"
    style="padding-left: calc({args.depth} * 1rem);"
    role="treeitem"
    aria-selected="false"
    aria-expanded={args.hasChildren ? args.open : undefined}
    aria-disabled={isDisabled}
  >
    {#if args.hasChildren && !args.isRoot}
      <button
        type="button"
        class="flex w-7 shrink-0 items-center justify-center text-muted-foreground hover:text-foreground"
        onclick={() => toggle(args.id as string)}
        aria-label={tUi(
          args.open
            ? 'mobile.moveTo.collapseFolder'
            : 'mobile.moveTo.expandFolder'
        )}
        use:tooltip={tUi(args.open ? 'tags.collapse' : 'tags.expand')}
      >
        <ChevronRight
          class="size-4 transition-transform {args.open ? 'rotate-90' : ''}"
        />
      </button>
    {:else}
      <!-- Spacer so leaf rows align with the icon column of expandable
           siblings. The root node skips the chevron column entirely. -->
      {#if !args.isRoot}
        <div class="w-7 shrink-0" aria-hidden="true"></div>
      {/if}
    {/if}

    <button
      type="button"
      class="flex min-w-0 flex-1 items-start gap-2 rounded-md px-2 py-2 text-left text-sm hover:bg-accent disabled:cursor-not-allowed"
      disabled={isDisabled}
      aria-label={args.name}
      aria-describedby={reason ? reasonId : undefined}
      title={isDisabled
        ? undefined
        : args.isRoot
          ? tUi('fileTree.menu.moveToRoot')
          : tUiFormat('mobile.moveTo.target', { name: args.name })}
      onclick={() => pick(args.id)}
    >
      {#if args.isRoot}
        <FolderRoot class={iconClass} />
      {:else if args.open && args.hasChildren}
        <FolderOpen class={iconClass} />
      {:else}
        <FolderClosed class={iconClass} />
      {/if}
      <span class="flex min-w-0 flex-col">
        <span
          class="truncate {args.isRoot ? 'font-semibold' : 'font-medium'} {dim}"
        >
          {args.name}
        </span>
        {#if reason}
          <span id={reasonId} class="text-xs text-muted-foreground">
            {reason}
          </span>
        {/if}
      </span>
    </button>
  </div>
{/snippet}
