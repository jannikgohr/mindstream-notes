import type { Node as ProseNode } from '@milkdown/kit/prose/model';
import { Mapping, StepMap } from '@milkdown/kit/prose/transform';
import { type Decoration, DecorationSet } from '@milkdown/kit/prose/view';

/**
 * `set`, which `build` made for `before`, brought to `after`. Only the
 * top-level blocks that differ are built again, so a key in a large note costs
 * one block. What `build` returns for a block must depend on that block alone.
 *
 * The documents are compared and the transaction is not asked: y-prosemirror
 * replaces the whole document for a remote change, but reuses its nodes.
 */
export function rebuildChangedBlocks(
  set: DecorationSet,
  before: ProseNode,
  after: ProseNode,
  build: (doc: ProseNode, from: number, to: number) => Decoration[]
): DecorationSet {
  const old = before.content;
  const now = after.content;
  const shared = Math.min(old.childCount, now.childCount);
  let first = 0;
  let from = 0;
  while (first < shared && old.child(first).eq(now.child(first))) {
    from += old.child(first).nodeSize;
    first += 1;
  }
  let last = 0;
  let tail = 0;
  while (
    last < shared - first &&
    old
      .child(old.childCount - 1 - last)
      .eq(now.child(now.childCount - 1 - last))
  ) {
    tail += old.child(old.childCount - 1 - last).nodeSize;
    last += 1;
  }
  const oldTo = old.size - tail;
  const to = now.size - tail;
  if (from === oldTo && from === to) return set;
  const moved = new Mapping([new StepMap([from, oldTo - from, to - from])]);
  return set.map(moved, after).add(after, build(after, from, to));
}
