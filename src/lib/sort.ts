/**
 * Sort strategies for the file tree. Adding a new strategy is a one-line
 * change: drop a comparator into COMPARATORS and a label into
 * SORT_STRATEGIES — FileExplorer picks them up automatically.
 *
 * Strategy + direction are orthogonal: strategy chooses the field to
 * compare; direction (asc / desc) chooses whether to flip the result.
 * The asc-form of each comparator is the "natural" reading order for
 * the field (A→Z, oldest first, etc.); desc just negates that.
 */

import type { Collection, NoteSummary, TreeNode } from './api';
import { getSettingValue } from '$lib/settings/store.svelte';
import type { UiKey } from '$lib/settings/i18n.svelte';
import { compareLabels } from '$lib/utils';

export type SortStrategy = 'alphabetical' | 'modified' | 'created';
export type SortDirection = 'asc' | 'desc';

export interface SortStrategyOption {
  id: SortStrategy;
  /**
   * i18n key under `ui.*` that resolves to the human-readable label —
   * components pass it through `tUi()` so the picker is localised.
   */
  labelKey: UiKey;
}

export const SORT_STRATEGIES: SortStrategyOption[] = [
  { id: 'alphabetical', labelKey: 'sort.strategy.alphabetical' },
  { id: 'modified', labelKey: 'sort.strategy.modified' },
  { id: 'created', labelKey: 'sort.strategy.created' }
];

interface SortContext {
  notesById: Record<string, NoteSummary>;
  collectionsById: Record<string, Collection>;
}

type Comparator = (a: TreeNode, b: TreeNode, ctx: SortContext) => number;

function labelOf(node: TreeNode): string {
  return node.name;
}

/** A→Z. */
function alphabetical(a: TreeNode, b: TreeNode): number {
  return compareLabels(labelOf(a), labelOf(b));
}

/** The order `load_tree` lists rows in. Rows that compare equal otherwise,
 *  such as two notes of one name, keep it whatever order they come in. */
function listed(a: TreeNode, b: TreeNode): number {
  if (a.kind !== b.kind) return a.kind === 'folder' ? -1 : 1;
  return (
    a.position - b.position ||
    compareStrings(a.name, b.name) ||
    compareStrings(a.id, b.id)
  );
}

function timestamp(
  node: TreeNode,
  field: 'created' | 'modified',
  ctx: SortContext
): string {
  const item =
    node.kind === 'note'
      ? ctx.notesById[node.id]
      : ctx.collectionsById[node.id];
  return item?.[field] ?? '';
}

function compareStrings(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

/**
 * Comparators are written in *ascending* form: smaller comes first.
 * `sortTree` flips the sign when direction === 'desc'. Modified/created
 * compare ISO strings (which sort chronologically as plain strings), so
 * asc = oldest first, desc = newest first. Folders compare by their own
 * timestamps too: mixing in name order for them breaks transitivity.
 */
const COMPARATORS: Record<SortStrategy, Comparator> = {
  alphabetical,
  modified: (a, b, ctx) =>
    compareStrings(
      timestamp(a, 'modified', ctx),
      timestamp(b, 'modified', ctx)
    ) || alphabetical(a, b),
  created: (a, b, ctx) =>
    compareStrings(
      timestamp(a, 'created', ctx),
      timestamp(b, 'created', ctx)
    ) || alphabetical(a, b)
};

/** Changes whenever `sortTree` would order the same nodes in another way. */
export function sortOrderKey(
  strategy: SortStrategy,
  direction: SortDirection
): string {
  const foldersFirst = Boolean(getSettingValue('appearance.foldersFirst'));
  return `${strategy} ${direction} ${foldersFirst}`;
}

export function sortTree(
  tree: TreeNode[],
  strategy: SortStrategy,
  ctx: SortContext,
  direction: SortDirection = 'asc',
  shouldSortChildren?: (folderId: string) => boolean
): TreeNode[] {
  const strategyCompare = COMPARATORS[strategy] ?? COMPARATORS.alphabetical;
  const foldersFirst = Boolean(getSettingValue('appearance.foldersFirst'));
  const factor = direction === 'desc' ? -1 : 1;

  const unifiedCompare = (a: TreeNode, b: TreeNode) => {
    if (foldersFirst && a.kind !== b.kind) {
      return a.kind === 'folder' ? -1 : 1;
    }
    // Folders always sort alphabetically inside their own bucket — the
    // strategy field "recently modified" is meaningless for them.
    if (foldersFirst && a.kind === 'folder' && b.kind === 'folder') {
      return alphabetical(a, b) * factor || listed(a, b);
    }
    return strategyCompare(a, b, ctx) * factor || listed(a, b);
  };

  const sortLevel = (nodes: TreeNode[]): TreeNode[] =>
    [...nodes].sort(unifiedCompare).map((node) => {
      if (
        node.kind === 'folder' &&
        node.children?.length > 0 &&
        (!shouldSortChildren || shouldSortChildren(node.id))
      ) {
        return {
          ...node,
          children: sortLevel(node.children)
        };
      }
      return node;
    });

  return sortLevel(tree);
}
