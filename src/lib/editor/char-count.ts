import type { Node } from '@milkdown/kit/prose/model';

const counts = new WeakMap<Node, number>();

/**
 * Non-whitespace characters of a document's text. An edit makes new nodes
 * only for the blocks it changed, so the count of every other block is kept.
 */
export function visibleCharCount(doc: Node): number {
  let total = 0;
  doc.forEach((block) => {
    let count = counts.get(block);
    if (count === undefined) {
      count = block.textContent.replace(/\s+/g, '').length;
      counts.set(block, count);
    }
    total += count;
  });
  return total;
}
