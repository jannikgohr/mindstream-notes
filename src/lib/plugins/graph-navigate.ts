/** Which node an arrow key leads to in a drawn graph. */

const DIRECTIONS: Record<string, [number, number]> = {
  ArrowLeft: [-1, 0],
  ArrowRight: [1, 0],
  ArrowUp: [0, -1],
  ArrowDown: [0, 1]
};

export const isArrow = (key: string) => key in DIRECTIONS;

/** The node nearest to a point, among the first `count`. -1 without one. */
export function nearestTo(
  x: number,
  y: number,
  xs: Float32Array,
  ys: Float32Array,
  count: number
): number {
  let best = -1;
  let bestGap = Infinity;
  for (let i = 0; i < count; i++) {
    const gap = Math.hypot(xs[i] - x, ys[i] - y);
    if (gap < bestGap) [best, bestGap] = [i, gap];
  }
  return best;
}

/**
 * The node nearest to node `from` in the quarter of the plane an arrow key
 * points at, among the first `count`, or `from` when that quarter is empty.
 * The four quarters cover the plane, so no node lies in a blind spot.
 */
export function nextNode(
  from: number,
  arrow: string,
  xs: Float32Array,
  ys: Float32Array,
  count: number
): number {
  const [dx, dy] = DIRECTIONS[arrow];
  let best = from;
  let bestGap = Infinity;
  for (let i = 0; i < count; i++) {
    const x = xs[i] - xs[from];
    const y = ys[i] - ys[from];
    const along = x * dx + y * dy;
    const aside = Math.abs(x * dy) + Math.abs(y * dx);
    const gap = Math.hypot(x, y);
    // Two nodes on one spot have no direction between them, so the later one
    // counts as on the right of the earlier one.
    const there = gap === 0 ? (i - from) * dx > 0 : along >= aside;
    if (there && gap < bestGap) [best, bestGap] = [i, gap];
  }
  return best;
}
