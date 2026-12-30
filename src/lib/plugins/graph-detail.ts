/** The share of links to draw, from 0 to 1, by how many ends are on screen. */
export interface LinkShares {
  both: number;
  one: number;
  none: number;
}

export const ALL_LINKS: LinkShares = { both: 1, one: 1, none: 1 };

/** The part of the screen a world point lands on: see GraphFrame. */
export interface GraphView {
  width: number;
  height: number;
  x: number;
  y: number;
  k: number;
}

const SAMPLES = 16384;
// A link that runs off the screen can't be followed to its other end, so it
// is the first to go: at most one is drawn for this many between two nodes in
// view, and for a link that only crosses the screen.
const ONE = 4;
const NONE = 16;

/** How much of the segment lies in the box from 0,0 to width,height. */
function inside(
  ax: number,
  ay: number,
  bx: number,
  by: number,
  width: number,
  height: number
): number {
  const dx = bx - ax;
  const dy = by - ay;
  let from = 0;
  let to = 1;
  if (dx !== 0) {
    const [p, q] = [-ax / dx, (width - ax) / dx];
    from = Math.max(from, Math.min(p, q));
    to = Math.min(to, Math.max(p, q));
  } else if (ax < 0 || ax > width) return 0;
  if (dy !== 0) {
    const [p, q] = [-ay / dy, (height - ay) / dy];
    from = Math.max(from, Math.min(p, q));
    to = Math.min(to, Math.max(p, q));
  } else if (ay < 0 || ay > height) return 0;
  return to > from ? (to - from) * Math.sqrt(dx * dx + dy * dy) : 0;
}

/**
 * The most links to draw so that together they are at most `budget` pixels
 * long on screen, which is what drawing them costs. Measured on a sample of
 * the first `ends` of `pairs`. The shares move smoothly with the view, so
 * links come and go a few at a time.
 */
export function linkShares(
  pairs: Uint32Array,
  ends: number,
  xs: Float32Array,
  ys: Float32Array,
  view: GraphView,
  budget: number
): LinkShares {
  const links = ends / 2;
  const step = Math.max(1, Math.ceil(links / SAMPLES));
  const { width, height, k } = view;
  const left = width / 2 + view.x;
  const top = height / 2 + view.y;
  let [none, one, both] = [0, 0, 0];
  for (let p = 0; p < ends; p += 2 * step) {
    const a = pairs[p];
    const b = pairs[p + 1];
    const ax = left + xs[a] * k;
    const ay = top + ys[a] * k;
    const bx = left + xs[b] * k;
    const by = top + ys[b] * k;
    const aIn = ax > 0 && ax < width && ay > 0 && ay < height;
    const bIn = bx > 0 && bx < width && by > 0 && by < height;
    if (aIn && bIn) both += Math.hypot(bx - ax, by - ay);
    else {
      const length = inside(ax, ay, bx, by, width, height);
      if (aIn || bIn) one += length;
      else none += length;
    }
  }
  both *= step;
  one *= step;
  none *= step;
  // The largest `s` for which s * both + s / ONE * one + s / NONE * none fits
  // the budget, each share stopping at 1.
  let s = 0;
  let rest = budget;
  for (const [until, cost] of [
    [1, both + one / ONE + none / NONE],
    [ONE, one / ONE + none / NONE],
    [NONE, none / NONE]
  ]) {
    const whole = (until - s) * cost;
    if (whole > rest) {
      s += rest / cost;
      break;
    }
    rest -= whole;
    s = until;
  }
  return {
    both: Math.min(1, s),
    one: Math.min(1, s / ONE),
    none: Math.min(1, s / NONE)
  };
}
