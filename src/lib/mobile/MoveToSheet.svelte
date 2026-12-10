<script lang="ts">
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  /**
   * Folder picker rendered as a full-bleed bottom sheet. The collection
   * tree is rendered recursively from a synthetic "Root" node so the
   * top-level acts like any other parent. Folders that contain other
   * folders get a chevron toggle; leaf folders show a fixed-width spacer
   * so all rows align. Tapping the body of any folder picks it as the
   * destination — the chevron is the only opt-in for expand/collapse.
   *
   * It lists the folders of the place the items are in: Home, or the one
   * folder shared with you that holds them. A folder there that can't take
   * them (see $lib/stores/move-rules) is disabled with the reason, as is the
   * folder they are in now. A phone can't hover, so the reason shows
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
  import type { Collection, TreeItemRef } from '$lib/api';
  import { tree } from '$lib/stores/tree.svelte';
  import {
    itemSharedRootId,
    sharedRootIdFor
  } from '$lib/stores/note-source.svelte';
  import { moveRefusal, moveRefusalMessage } from '$lib/stores/move-rules';
  import { useNavOverlay, type MobileBatchItem } from './state.svelte';
  import { tooltip } from '$lib/actions/tooltip';

  export type MoveTarget =
    | {
        kind: 'note' | 'folder';
        id: string;
        /** Current parent id of the item being moved — disabled in the tree. */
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

  interface FolderNode {
    id: string;
    name: string;
    children: FolderNode[];
  }

  const items = $derived<TreeItemRef[]>(
    target.kind === 'batch'
      ? target.items
      : [{ kind: target.kind, id: target.id }]
  );
  /** The shared-with-me folder the items are in, null for Home. */
  const place = $derived(
    itemSharedRootId(items[0], tree.notesById, tree.collectionsById)
  );

  /**
   * Build the folder hierarchy as a `FolderNode` tree, sorted by name
   * at every level. Trashed folders are filtered out with what is in them:
   * they aren't a legal destination from this dialog.
   */
  const forest = $derived.by<FolderNode[]>(() => {
    const byParent = new Map<string | null, Collection[]>();
    for (const c of Object.values(tree.collectionsById)) {
      if (c.trashed) continue;
      if (sharedRootIdFor(c.id, tree.collectionsById) !== place) continue;
      const list = byParent.get(c.parent_collection_id) ?? [];
      list.push(c);
      byParent.set(c.parent_collection_id, list);
    }
    for (const list of byParent.values()) {
      list.sort((a, b) =>
        a.name.localeCompare(b.name, undefined, { sensitivity: 'base' })
      );
    }
    function build(parent: string | null): FolderNode[] {
      return (byParent.get(parent) ?? []).map((c) => ({
        id: c.id,
        name: c.name,
        children: build(c.id)
      }));
    }
    return build(null);
  });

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

  function disabledReason(id: string | null): string | null {
    // Root is always selectable — picking it when already at root is a
    // harmless no-op and the alternative (greying it out) makes it look
    // like a section header instead of a destination.
    if (id !== null && target.currentParent === id)
      return tUi('mobile.moveTo.alreadyHere');
    const refusal = moveRefusal(
      items,
      id,
      tree.notesById,
      tree.collectionsById
    );
    return refusal && moveRefusalMessage(refusal);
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
    {#if place === null}
      {@render row({
        id: null,
        name: tUi('metadata.folder.root'),
        depth: 0,
        hasChildren: forest.length > 0,
        isRoot: true,
        open: true
      })}
    {/if}

    {#each forest as node (node.id)}
      {@render folderTree(node, 1)}
    {/each}
  </div>
</div>

{#snippet folderTree(node: FolderNode, depth: number)}
  {@const open = expanded[node.id] === true}
  {@render row({
    id: node.id,
    name: node.name,
    depth,
    hasChildren: node.children.length > 0,
    isRoot: false,
    open
  })}
  {#if open && node.children.length > 0}
    {#each node.children as child (child.id)}
      {@render folderTree(child, depth + 1)}
    {/each}
  {/if}
{/snippet}

{#snippet row(args: {
  id: string | null;
  name: string;
  depth: number;
  hasChildren: boolean;
  isRoot: boolean;
  open: boolean;
})}
  {@const reason = disabledReason(args.id)}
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
