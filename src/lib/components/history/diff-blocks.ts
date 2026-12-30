import type { Node, ResolvedPos } from '@milkdown/kit/prose/model';

/** A range of the current document and what the other one has in its place. */
export interface DocChange {
  fromA: number;
  toA: number;
  fromB: number;
  toB: number;
}

function codeAround($pos: ResolvedPos) {
  return $pos.parent.type.spec.code
    ? { start: $pos.before(), end: $pos.after() }
    : null;
}

/** The end of a list item's first line, or of the last child a change that
 *  starts with the item reaches into. */
function taskLineEnd(item: Node, from: number, to: number) {
  let end = from + 1;
  for (let i = 0; i < item.childCount && (i === 0 || end < to); i += 1)
    end += item.child(i).nodeSize;
  return end;
}

/** Whether a change ticks, clears, adds or drops the checkbox of a list item
 *  that is in both documents. */
export function isTaskChange(a: Node, b: Node, change: DocChange): boolean {
  if (change.fromA === change.toA || change.fromB === change.toB) return false;
  const itemA = a.nodeAt(change.fromA);
  const itemB = b.nodeAt(change.fromB);
  return (
    itemA?.type.name === 'list_item' &&
    itemB?.type.name === 'list_item' &&
    itemA.attrs.checked !== itemB.attrs.checked &&
    change.toA < change.fromA + itemA.nodeSize &&
    change.toB < change.fromB + itemB.nodeSize
  );
}

/** Whether a change starts with a block that is in both documents with other
 *  attributes, such as the spacing of a list. That shows nowhere, and hides
 *  the ticked task behind it. */
function onlyAttrsDiffer(a: Node, b: Node, change: DocChange): boolean {
  if (change.fromA === change.toA || change.fromB === change.toB) return false;
  const nodeA = a.nodeAt(change.fromA);
  const nodeB = b.nodeAt(change.fromB);
  return (
    !!nodeA &&
    !nodeA.isLeaf &&
    nodeA.type === nodeB?.type &&
    change.toA < change.fromA + nodeA.nodeSize &&
    change.toB < change.fromB + nodeB.nodeSize &&
    !isTaskChange(a, b, change)
  );
}

/**
 * Widens changes inside a code block, which formulas and diagrams are too, to
 * the whole block, and a changed checkbox to its line. An editor draws these
 * itself, so a mark on a part of them would not show.
 *
 * `changes` are in document order. Outside of them both documents are the
 * same, so a change grows by the same length in both.
 */
export function wholeBlockChanges(
  a: Node,
  b: Node,
  changes: readonly DocChange[]
): DocChange[] {
  const whole: DocChange[] = [];
  for (let next = 0; next < changes.length; ) {
    const { fromA, toA, fromB, toB } = changes[next];
    const change = { fromA, toA, fromB, toB };
    while (onlyAttrsDiffer(a, b, change)) {
      change.fromA += 1;
      change.fromB += 1;
    }
    for (;;) {
      const startA = codeAround(a.resolve(change.fromA))?.start;
      const startB = codeAround(b.resolve(change.fromB))?.start;
      const left = Math.max(
        change.fromA - (startA ?? change.fromA),
        change.fromB - (startB ?? change.fromB)
      );
      change.fromA -= left;
      change.fromB -= left;

      let endA = codeAround(a.resolve(change.toA))?.end ?? change.toA;
      let endB = codeAround(b.resolve(change.toB))?.end ?? change.toB;
      if (isTaskChange(a, b, change)) {
        endA = taskLineEnd(a.nodeAt(change.fromA)!, change.fromA, endA);
        endB = taskLineEnd(b.nodeAt(change.fromB)!, change.fromB, endB);
      }
      const right = Math.max(endA - change.toA, endB - change.toB);
      const after = changes[next + 1];
      if (
        after &&
        (after.fromA < change.toA + right || after.fromB < change.toB + right)
      ) {
        change.toA = after.toA;
        change.toB = after.toB;
        next += 1;
        continue;
      }
      if (left === 0 && right === 0) break;
      change.toA += right;
      change.toB += right;
    }
    if (change.fromA !== change.toA || change.fromB !== change.toB)
      whole.push(change);
    next += 1;
  }
  return whole;
}
